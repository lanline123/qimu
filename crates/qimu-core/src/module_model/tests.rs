//! Tests for `super`, extracted verbatim from `module_model.rs`
//! (converge batch 5). Indentation is the original `mod tests`
//! body indentation, kept so the move stays byte-pure.

    use super::*;


    #[test]
    fn deleting_versions_never_removes_the_last_active_formal_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",
            []
        ).unwrap();
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('formal-a','m','formal','1.0.0',1,0),
                   ('draft-a','m','draft',NULL,2,1)",
            []
        ).unwrap();

        assert!(delete_version(&mut conn,"formal-a").is_err());
        assert!(get_version(&conn,"formal-a").unwrap().is_some());

        delete_version(&mut conn,"draft-a").unwrap();
        // Deletion is a move into the recycle bin: the row survives,
        // marked trashed, and leaves the active listing.
        let trashed_draft = get_version(&conn,"draft-a").unwrap().unwrap();
        assert!(trashed_draft.trashed_ms.is_some());
        assert!(list_versions(&conn,"m").unwrap().iter().all(|v| v.id!="draft-a"));

        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('formal-b','m','formal','1.1.0',3,1)",
            []
        ).unwrap();
        delete_version(&mut conn,"formal-a").unwrap();
        assert!(get_version(&conn,"formal-a").unwrap().unwrap().trashed_ms.is_some());
        assert!(get_version(&conn,"formal-b").unwrap().unwrap().trashed_ms.is_none());
    }

    #[test]
    fn search_module_model_finds_modules_indexes_and_pages() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "Alpha Deck", "quarterly notes").unwrap();
        let draft = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let page = append_page(
            &mut conn,
            &draft.id,
            "en",
            "hash-a",
            "Budget Overview",
            "",
        )
        .unwrap();
        // Speaker notes live on the entity's content record.
        conn.execute(
            "INSERT INTO module_page_contents(page_id, notes_text)
             VALUES(?1, 'secret needle words')",
            params![page.id],
        )
        .unwrap();
        let formal = formalize_version(&mut conn, &draft.id, Increment::Minor).unwrap();
        create_index(&mut conn, "Alpha Index").unwrap();
        let base = vec!["en".to_string()];

        // Module by name; the cover is the formal resolution.
        let hits = search_module_model(&conn, "alpha deck", "en", &base).unwrap();
        let m = hits.iter().find(|h| h.kind == "module").expect("module hit");
        assert_eq!(m.id, module.id);
        assert_eq!(m.cover_version_id, formal.id);

        // Index by name.
        let hits = search_module_model(&conn, "alpha index", "en", &base).unwrap();
        assert!(hits.iter().any(|h| h.kind == "index"));

        // Page by title, anchored on its formal version.
        let hits = search_module_model(&conn, "budget", "en", &base).unwrap();
        let p = hits.iter().find(|h| h.kind == "page").expect("page hit");
        assert_eq!(p.module_id, module.id);
        assert_eq!(p.version_id, formal.id);
        assert!(p.detail.starts_with("Alpha Deck · v"));

        // Page by speaker notes.
        let hits = search_module_model(&conn, "needle", "en", &base).unwrap();
        assert!(hits.iter().any(|h| h.kind == "page"));

        // No match anywhere.
        assert!(search_module_model(&conn, "zzz", "en", &base).unwrap().is_empty());
    }

    #[test]
    fn batch_delete_is_atomic_and_preserves_a_formal_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('batch-m','M','',1)",
            []
        ).unwrap();
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('batch-f1','batch-m','formal','1.0.0',1,0),
                   ('batch-f2','batch-m','formal','1.1.0',2,1),
                   ('batch-d1','batch-m','draft',NULL,3,2)",
            []
        ).unwrap();

        let invalid = vec!["batch-f1".to_string(),"batch-f2".to_string(),"batch-d1".to_string()];
        assert!(delete_versions(&mut conn, &invalid).is_err());
        assert!(get_version(&conn,"batch-f1").unwrap().is_some());
        assert!(get_version(&conn,"batch-f2").unwrap().is_some());
        assert!(get_version(&conn,"batch-d1").unwrap().is_some());

        let valid = vec!["batch-f1".to_string(),"batch-d1".to_string()];
        delete_versions(&mut conn, &valid).unwrap();
        assert!(get_version(&conn,"batch-f1").unwrap().unwrap().trashed_ms.is_some());
        assert!(get_version(&conn,"batch-d1").unwrap().unwrap().trashed_ms.is_some());
        assert!(get_version(&conn,"batch-f2").unwrap().unwrap().trashed_ms.is_none());
    }

    /// The canonical DDL exactly as schema 13's install wrote
    /// it (extracted verbatim from that version in git
    /// history): the base every historical-library fixture
    /// below is built from.
    const SCHEMA_13_DDL: &str = r#"CREATE TABLE IF NOT EXISTS module_model_meta (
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
            position INTEGER NOT NULL DEFAULT 0,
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
         CREATE TABLE IF NOT EXISTS module_version_trash (
            version_id TEXT PRIMARY KEY REFERENCES module_versions(id) ON DELETE CASCADE,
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
         CREATE TRIGGER IF NOT EXISTS module_versions_unique_active_formal_number_update
         BEFORE UPDATE OF module_id,kind,number ON module_versions
         WHEN NEW.kind='formal'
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
         -- The note column rides schema 13 (line DF4, gap
         -- G4): the index wall shows it as the small text
         -- following the index name, the legacy wall's
         -- note placement. Like every canonical column it
         -- arrives by the development-period rebuild above,
         -- not by an in-place migration.
         CREATE TABLE IF NOT EXISTS module_indexes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            group_id TEXT NOT NULL DEFAULT '',
            folder_id TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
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
            version_id TEXT NOT NULL,
            language TEXT NOT NULL DEFAULT '',
            policy_json TEXT NOT NULL DEFAULT '{}',
            entry_json TEXT NOT NULL DEFAULT '{}',
            PRIMARY KEY(commit_id,position)
         );
         CREATE INDEX IF NOT EXISTS module_index_entries_version
            ON module_index_entries(version_id);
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
         "#;

    /// Build a library as the given historical schema version
    /// left it: schema 13's DDL, then that version's own
    /// increments applied exactly as its bump shipped them
    /// (13→14 the index seat, 14→15 the module seat, 15→16 the
    /// module recycle bin), stamped with the version.
    fn build_historical_library(conn: &Connection, version: i64) {
        conn.execute_batch(SCHEMA_13_DDL).unwrap();
        if version >= 14 {
            conn.execute_batch(
                "ALTER TABLE module_indexes ADD COLUMN seat INTEGER NOT NULL DEFAULT 0;",
            )
            .unwrap();
        }
        if version >= 15 {
            conn.execute_batch("ALTER TABLE modules ADD COLUMN seat INTEGER NOT NULL DEFAULT 0;")
                .unwrap();
        }
        if version >= 16 {
            conn.execute_batch(
                "ALTER TABLE module_version_trash ADD COLUMN batch_id TEXT NOT NULL DEFAULT '';
                 CREATE TABLE module_trash (
                    module_id TEXT PRIMARY KEY REFERENCES modules(id) ON DELETE CASCADE,
                    batch_id TEXT NOT NULL,
                    trashed_ms INTEGER NOT NULL
                 );",
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO module_model_meta(key,value) VALUES('schema_version',?1)",
            params![version.to_string()],
        )
        .unwrap();
    }

    fn historical_library(version: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        build_historical_library(&conn, version);
        conn
    }

    /// One module with a formal version and a trashed draft, a
    /// page in an English group, and an index committed against
    /// the formal version — the shape of a real working
    /// library, written against the columns every historical
    /// version shares; each version's own extras are set after.
    fn seed_historical_library(conn: &Connection, version: i64) {
        conn.execute_batch(
            "INSERT INTO modules(id,name,description,created_ms)
             VALUES('m1','Alpha','first',100);
             INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('v1','m1','formal','1.0.0',100,0),
                   ('v2','m1','draft',NULL,101,1);
             INSERT INTO module_version_trash(version_id,trashed_ms) VALUES('v2',555);
             INSERT INTO module_language_contents(id,version_id,language)
             VALUES('lc1','v1','en');
             INSERT INTO module_page_groups(id,language_content_id) VALUES('g1','lc1');
             INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
             VALUES('p1','hash1','Intro','opening page',100,100);
             INSERT INTO module_page_contents(page_id,content_hash,fingerprint)
             VALUES('p1','hash1','fp1');
             INSERT INTO module_page_references(id,group_id,page_id,position)
             VALUES('r1','g1','p1',0);
             INSERT INTO module_indexes(id,name,note,created_ms)
             VALUES('i1','Roadmap','nb',100);
             INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms)
             VALUES('i1','main','c1',100);
             INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES('c1','i1','main',NULL,'tester','initial',100);
             INSERT INTO module_index_entries(commit_id,position,module_id,version_id)
             VALUES('c1',0,'m1','v1');",
        )
        .unwrap();
        if version >= 14 {
            conn.execute("UPDATE module_indexes SET seat=3 WHERE id='i1'", [])
                .unwrap();
        }
        if version >= 15 {
            conn.execute("UPDATE modules SET seat=7 WHERE id='m1'", [])
                .unwrap();
        }
        if version >= 16 {
            conn.execute_batch(
                "UPDATE module_version_trash SET batch_id='batch-9' WHERE version_id='v2';
                 INSERT INTO modules(id,name,description,created_ms)
                 VALUES('m2','Trashed','gone',102);
                 INSERT INTO module_trash(module_id,batch_id,trashed_ms)
                 VALUES('m2','batch-9',777);",
            )
            .unwrap();
        }
    }

    /// After install(): the stamp is current and every seeded
    /// row survives with its values — including the values the
    /// historical version itself wrote into its own extras.
    fn assert_migrated_library_intact(conn: &Connection, version: i64) {
        let stamped: String = conn
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stamped, SCHEMA_VERSION.to_string());
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            count("SELECT COUNT(*) FROM modules"),
            if version >= 16 { 2 } else { 1 }
        );
        assert_eq!(count("SELECT COUNT(*) FROM module_versions"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM module_pages"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM module_page_references"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM module_indexes"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM module_index_entries"), 1);
        let text = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(text("SELECT name FROM modules WHERE id='m1'"), "Alpha");
        assert_eq!(
            text("SELECT number FROM module_versions WHERE id='v1'"),
            "1.0.0"
        );
        assert_eq!(
            text("SELECT title FROM module_pages WHERE id='p1'"),
            "Intro"
        );
        assert_eq!(text("SELECT note FROM module_indexes WHERE id='i1'"), "nb");
        // Columns the chain added arrive with their defaults;
        // values the historical version wrote itself survive.
        let num = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            num("SELECT seat FROM module_indexes WHERE id='i1'"),
            if version >= 14 { 3 } else { 0 }
        );
        assert_eq!(
            num("SELECT seat FROM modules WHERE id='m1'"),
            if version >= 15 { 7 } else { 0 }
        );
        let pin: Option<String> = conn
            .query_row(
                "SELECT pinned_in_use_version_id FROM modules WHERE id='m1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pin, None);
        assert_eq!(
            text("SELECT batch_id FROM module_version_trash WHERE version_id='v2'"),
            if version >= 16 { "batch-9" } else { "" }
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM module_trash"),
            if version >= 16 { 1 } else { 0 }
        );
    }

    #[test]
    fn schema_13_library_migrates_in_place_preserving_rows() {
        let conn = historical_library(13);
        seed_historical_library(&conn, 13);
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 13);
    }

    #[test]
    fn schema_14_library_migrates_in_place_preserving_rows() {
        let conn = historical_library(14);
        seed_historical_library(&conn, 14);
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 14);
    }

    #[test]
    fn schema_15_library_migrates_in_place_preserving_rows() {
        let conn = historical_library(15);
        seed_historical_library(&conn, 15);
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 15);
    }

    #[test]
    fn schema_16_library_migrates_in_place_preserving_rows() {
        let conn = historical_library(16);
        seed_historical_library(&conn, 16);
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 16);
    }

    #[test]
    fn schema_17_library_migrates_to_18_adding_ledgers_preserving_rows() {
        // A library exactly as schema 17 left it: the full
        // chain through 17 applied, the two schema-18
        // ledgers absent, stamped 17.
        let conn = historical_library(16);
        seed_historical_library(&conn, 16);
        conn.execute_batch(
            "ALTER TABLE modules ADD COLUMN pinned_in_use_version_id TEXT;
             UPDATE module_model_meta SET value='17' WHERE key='schema_version';",
        )
        .unwrap();
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 16);
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
                 AND name IN ('module_index_exports','module_index_lineage')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 2);
    }

    #[test]
    fn schema_18_library_migrates_to_19_adding_assemblies_preserving_rows() {
        // A library exactly as schema 18 left it: the full
        // chain through 18 applied (pin column + the two
        // schema-18 ledgers), the assembly tables absent,
        // stamped 18.
        let conn = historical_library(16);
        seed_historical_library(&conn, 16);
        conn.execute_batch(
            "ALTER TABLE modules ADD COLUMN pinned_in_use_version_id TEXT;
             CREATE TABLE module_index_exports (
                id TEXT PRIMARY KEY,
                index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
                kind TEXT NOT NULL,
                file_name TEXT NOT NULL DEFAULT '',
                byte_count INTEGER NOT NULL DEFAULT 0,
                created_ms INTEGER NOT NULL
             );
             CREATE TABLE module_index_lineage (
                index_id TEXT PRIMARY KEY,
                source_index_id TEXT NOT NULL DEFAULT '',
                source_index_name TEXT NOT NULL DEFAULT '',
                kind TEXT NOT NULL DEFAULT '',
                created_ms INTEGER NOT NULL
             );
             UPDATE module_model_meta SET value='18' WHERE key='schema_version';",
        )
        .unwrap();
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 16);
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
                 AND name IN ('module_assemblies','module_assembly_pages')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 2);
    }

    /// Three bare page entities for the assembly tests:
    /// assemblies reference entities, so rows in
    /// module_pages are all a reference needs to land on.
    fn seed_assembly_pages(conn: &Connection) {
        conn.execute_batch(
            "INSERT INTO module_pages(id,title) VALUES('pa','Page A');
             INSERT INTO module_pages(id,title) VALUES('pb','Page B');
             INSERT INTO module_pages(id,title) VALUES('pc','Page C');",
        )
        .unwrap();
    }

    #[test]
    fn assembly_create_preserves_order_and_allows_duplicate_pages() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        seed_assembly_pages(&conn);
        let order = vec!["pb".to_string(), "pa".to_string(), "pb".to_string()];
        let assembly = create_assembly(&mut conn, " 拼装甲 ", &order).unwrap();
        assert_eq!(assembly.name, "拼装甲");
        assert_eq!(assembly.page_count, 3);
        let detail = get_assembly(&conn, &assembly.id).unwrap().unwrap();
        let ids: Vec<&str> = detail.pages.iter().map(|p| p.page_id.as_str()).collect();
        assert_eq!(ids, ["pb", "pa", "pb"]);
        let titles: Vec<&str> = detail.pages.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Page B", "Page A", "Page B"]);
        let positions: Vec<i64> = detail.pages.iter().map(|p| p.position).collect();
        assert_eq!(positions, [0, 1, 2]);
        let listed = list_assemblies(&conn).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, assembly.id);
        // Refusals: blank name, no pages, a dangling page.
        assert!(create_assembly(&mut conn, "  ", &order).is_err());
        assert!(create_assembly(&mut conn, "x", &[]).is_err());
        assert!(create_assembly(&mut conn, "x", &["nope".to_string()]).is_err());
        assert_eq!(list_assemblies(&conn).unwrap().len(), 1);
    }

    #[test]
    fn assembly_reorder_requires_exactly_the_same_pages() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        seed_assembly_pages(&conn);
        let assembly = create_assembly(
            &mut conn,
            "拼装乙",
            &["pa".to_string(), "pb".to_string(), "pc".to_string()],
        )
        .unwrap();
        let detail = reorder_assembly(
            &mut conn,
            &assembly.id,
            &["pc".to_string(), "pa".to_string(), "pb".to_string()],
        )
        .unwrap();
        let ids: Vec<&str> = detail.pages.iter().map(|p| p.page_id.as_str()).collect();
        assert_eq!(ids, ["pc", "pa", "pb"]);
        // A dropped page, an added page, and an unknown
        // assembly are all refused, leaving the order as-is.
        assert!(reorder_assembly(
            &mut conn,
            &assembly.id,
            &["pa".to_string(), "pb".to_string()],
        )
        .is_err());
        assert!(reorder_assembly(
            &mut conn,
            &assembly.id,
            &["pa".to_string(), "pb".to_string(), "pc".to_string(), "pa".to_string()],
        )
        .is_err());
        assert!(reorder_assembly(&mut conn, "missing", &["pa".to_string()]).is_err());
        let after = get_assembly(&conn, &assembly.id).unwrap().unwrap();
        let ids: Vec<&str> = after.pages.iter().map(|p| p.page_id.as_str()).collect();
        assert_eq!(ids, ["pc", "pa", "pb"]);
        // Rename rides the same record.
        let renamed = rename_assembly(&conn, &assembly.id, "拼装乙改").unwrap();
        assert_eq!(renamed.name, "拼装乙改");
        assert!(rename_assembly(&conn, "missing", "x").is_err());
    }

    #[test]
    fn version_rename_writes_the_card_name_only() {
        // Schema 20 (user ruling 2026-12-11): a version is
        // born unnamed, the rename writes the card name, and
        // neither the id nor the number moves with it.
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let draft = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        assert_eq!(draft.name, "");
        let renamed = rename_version(&conn, &draft.id, "  客户版  ").unwrap();
        assert_eq!(renamed.name, "客户版");
        assert_eq!(renamed.id, draft.id);
        assert_eq!(renamed.number, None);
        let listed = list_versions(&conn, &module.id).unwrap();
        assert_eq!(listed[0].name, "客户版");
        assert!(rename_version(&conn, &draft.id, "   ").is_err());
        assert!(rename_version(&conn, "missing", "x").is_err());
    }

    #[test]
    fn assembly_delete_keeps_page_entities_and_other_references() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        seed_assembly_pages(&conn);
        // The same entity also stands in a version's
        // language group — the reference an assembly delete
        // must never reach.
        conn.execute_batch(
            "INSERT INTO modules(id,name,description,created_ms) VALUES('m1','Alpha','',100);
             INSERT INTO module_versions(id,module_id,kind,number,created_ms)
             VALUES('v1','m1','formal','1.0.0',100);
             INSERT INTO module_language_contents(id,version_id,language)
             VALUES('lc1','v1','en');
             INSERT INTO module_page_groups(id,language_content_id) VALUES('g1','lc1');
             INSERT INTO module_page_references(id,group_id,page_id,position,created_ms)
             VALUES('r1','g1','pa',0,100);",
        )
        .unwrap();
        let assembly = create_assembly(
            &mut conn,
            "拼装丙",
            &["pa".to_string(), "pb".to_string()],
        )
        .unwrap();
        delete_assembly(&conn, &assembly.id).unwrap();
        assert!(get_assembly(&conn, &assembly.id).unwrap().is_none());
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM module_pages"), 3);
        assert_eq!(count("SELECT COUNT(*) FROM module_page_references"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM module_assembly_pages"), 0);
        assert!(delete_assembly(&conn, &assembly.id).is_err());
    }

    #[test]
    fn index_export_ledger_records_and_lists_newest_first() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let index = create_index_in_group(&mut conn, "Roadmap", "g1", "").unwrap();
        let other = create_index_in_group(&mut conn, "Other", "g1", "").unwrap();
        let first = record_index_export(&conn, &index.id, "pptx", "Roadmap.pptx", 1234).unwrap();
        let second = record_index_export(&conn, &index.id, "pdf", "Roadmap.pdf", 987).unwrap();
        record_index_export(&conn, &other.id, "pptx", "Other.pptx", 5).unwrap();
        // Make the second write unambiguously the newer one
        // (the two writes may share a millisecond).
        conn.execute(
            "UPDATE module_index_exports SET created_ms=created_ms+1000 WHERE id=?1",
            params![second.id],
        )
        .unwrap();
        let rows = list_index_exports(&conn, &index.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, second.id);
        assert_eq!(rows[0].kind, "pdf");
        assert_eq!(rows[0].file_name, "Roadmap.pdf");
        assert_eq!(rows[0].byte_count, 987);
        assert_eq!(rows[1].id, first.id);
        assert_eq!(rows[1].kind, "pptx");
        assert_eq!(rows[1].byte_count, 1234);
        // The other index's ledger is its own.
        assert_eq!(list_index_exports(&conn, &other.id).unwrap().len(), 1);
    }

    #[test]
    fn index_lineage_reads_both_directions_with_live_names() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let source = create_index_in_group(&mut conn, "Source", "g1", "").unwrap();
        let child = create_index_in_group(&mut conn, "Child", "g1", "").unwrap();
        record_index_lineage(&conn, &child.id, &source.id, "Source", "frozen").unwrap();
        let from_child = index_lineage(&conn, &child.id).unwrap();
        let src = from_child.source.expect("child names its source");
        assert_eq!(src.index_id, source.id);
        assert_eq!(src.name, "Source");
        assert!(src.exists);
        assert_eq!(src.kind, "frozen");
        assert!(from_child.derived.is_empty());
        let from_source = index_lineage(&conn, &source.id).unwrap();
        assert!(from_source.source.is_none());
        assert_eq!(from_source.derived.len(), 1);
        assert_eq!(from_source.derived[0].index_id, child.id);
        assert_eq!(from_source.derived[0].name, "Child");
        assert!(from_source.derived[0].exists);
        // A rename moves the live name; the recorded name is
        // only the fallback for a source that is gone.
        update_index(&conn, &source.id, "Renamed", "", "").unwrap();
        let again = index_lineage(&conn, &child.id).unwrap();
        assert_eq!(again.source.unwrap().name, "Renamed");
        // Deleting the source leaves the row standing on
        // its recorded name, marked as no longer present.
        conn.execute("DELETE FROM module_indexes WHERE id=?1", params![source.id])
            .unwrap();
        let orphaned = index_lineage(&conn, &child.id).unwrap();
        let src = orphaned.source.unwrap();
        assert_eq!(src.name, "Source");
        assert!(!src.exists);
    }

    #[test]
    fn schema_version_never_outruns_the_migration_chain() {
        // The anti-recurrence gate (line YI): the chain starts
        // at the base version, is continuous, and its top IS
        // SCHEMA_VERSION. Raising SCHEMA_VERSION without
        // appending its migration step turns this test red.
        assert_eq!(
            MIGRATION_STEPS.first().map(|s| s.0),
            Some(MIGRATION_BASE_VERSION)
        );
        for pair in MIGRATION_STEPS.windows(2) {
            assert_eq!(pair[0].1, pair[1].0, "migration chain must be continuous");
        }
        assert_eq!(MIGRATION_STEPS.last().map(|s| s.1), Some(SCHEMA_VERSION));
    }

    #[test]
    fn unmigratable_schema_version_is_refused_and_left_untouched() {
        // A pre-chain stamp (the development-era fixture the
        // old discard test used): install must refuse, and the
        // pre-existing table and row must still be there —
        // nothing is dropped, ever.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE module_model_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
             INSERT INTO module_model_meta(key,value) VALUES('schema_version','1');
             CREATE TABLE module_indexes(id TEXT PRIMARY KEY,name TEXT NOT NULL,created_ms INTEGER NOT NULL);
             INSERT INTO module_indexes(id,name,created_ms) VALUES('i1','Keep me',1);"
        ).unwrap();
        assert!(install(&conn).is_err());
        let name: String = conn
            .query_row("SELECT name FROM module_indexes WHERE id='i1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(name, "Keep me");
        let stamped: String = conn
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stamped, "1");
        // A stamp from a newer build than this one is refused
        // the same way, with the library left exactly as found.
        let conn = historical_library(16);
        seed_historical_library(&conn, 16);
        conn.execute(
            "UPDATE module_model_meta SET value='99' WHERE key='schema_version'",
            [],
        )
        .unwrap();
        assert!(install(&conn).is_err());
        let stamped: String = conn
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stamped, "99");
        let name: String = conn
            .query_row("SELECT name FROM modules WHERE id='m1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "Alpha");
    }

    #[test]
    fn migration_backs_up_the_database_file_before_rewriting_it() {
        let dir = std::env::temp_dir().join(format!(
            "qimu-yi-migration-{}-{}",
            std::process::id(),
            unix_now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("qimu.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            build_historical_library(&conn, 16);
            seed_historical_library(&conn, 16);
        }
        let conn = Connection::open(&db_path).unwrap();
        install(&conn).unwrap();
        assert_migrated_library_intact(&conn, 16);
        drop(conn);
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let backup_name = names
            .iter()
            .find(|n| n.contains(".bak-v16-"))
            .expect("a pre-migration backup file must sit next to the database");
        let log_name = names
            .iter()
            .find(|n| n.ends_with(".migration.log"))
            .expect("a migration log must sit next to the database");
        let log = std::fs::read_to_string(dir.join(log_name)).unwrap();
        assert!(
            log.contains(&format!("16 -> {SCHEMA_VERSION}")),
            "log records the step: {log}"
        );
        assert!(log.contains(": ok;"), "log records the outcome: {log}");
        // The backup is the pre-migration snapshot: still
        // stamped 16, with the seeded rows inside.
        let backup = Connection::open(dir.join(backup_name)).unwrap();
        let stamped: String = backup
            .query_row(
                "SELECT value FROM module_model_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stamped, "16");
        let name: String = backup
            .query_row("SELECT name FROM modules WHERE id='m1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "Alpha");
        drop(backup);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn module_reseat_renumbers_one_group_and_rehome_clears_seat() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        // Three modules in folder fa and one in fb. The
        // group's display sequence is the list read's order
        // (creation time, then id — the ids are random, so
        // the sequence is read, not assumed).
        create_module_in_group(&conn, "A", "", "g", "fa").unwrap();
        create_module_in_group(&conn, "B", "", "g", "fa").unwrap();
        create_module_in_group(&conn, "C", "", "g", "fa").unwrap();
        let other = create_module_in_group(&conn, "X", "", "g", "fb").unwrap();
        let list = list_modules(&conn).unwrap();
        assert!(list.iter().all(|m| m.seat == 0));
        let fa: Vec<String> = list
            .iter()
            .filter(|m| m.folder_id == "fa")
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(fa.len(), 3);
        let (a, b, c) = (fa[0].clone(), fa[1].clone(), fa[2].clone());
        // Drag c in front of a: the whole fa group renumbers.
        reseat_modules(&conn, &[c.clone()], Some(&a)).unwrap();
        let list = list_modules(&conn).unwrap();
        let seat_of = |id: &str| list.iter().find(|m| m.id == id).unwrap().seat;
        assert_eq!(seat_of(&c), 1);
        assert_eq!(seat_of(&a), 2);
        assert_eq!(seat_of(&b), 3);
        // The other group is untouched (still unseated).
        assert_eq!(seat_of(&other.id), 0);
        // A batch spanning two groups is refused whole.
        assert!(reseat_modules(&conn, &[a.clone(), other.id.clone()], None).is_err());
        // A rehome clears the seat: c joins fb unseated.
        set_module_folder(&conn, &c, "fb").unwrap();
        let c_now = get_module(&conn, &c).unwrap().unwrap();
        assert_eq!(c_now.folder_id, "fb");
        assert_eq!(c_now.seat, 0);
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
    fn index_note_round_trips_and_update_writes_the_whole_record() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let index = create_index_in_group(&mut conn, "Roadmap", "group-a", "folder-a").unwrap();
        assert_eq!(index.note, "", "a fresh index carries an empty note");
        // Rename + move + note travel in one write (line DF4,
        // gap G4): each field lands and the others survive.
        update_index(&conn, &index.id, "Roadmap 2027", "folder-b", "季度复盘用").unwrap();
        let loaded = get_index(&conn, &index.id).unwrap().unwrap();
        assert_eq!(loaded.name, "Roadmap 2027");
        assert_eq!(loaded.folder_id, "folder-b");
        assert_eq!(loaded.note, "季度复盘用");
        assert_eq!(list_indexes(&conn).unwrap()[0], loaded);
        // Clearing the note is a write like any other.
        update_index(&conn, &index.id, "Roadmap 2027", "folder-b", "").unwrap();
        assert_eq!(get_index(&conn, &index.id).unwrap().unwrap().note, "");
        assert!(update_index(&conn, "missing", "X", "", "").is_err());
    }

    #[test]
    fn index_seats_follow_the_reseat_order() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let a = create_index_in_group(&mut conn, "A", "group-a", "folder-a").unwrap();
        let b = create_index_in_group(&mut conn, "B", "group-a", "folder-a").unwrap();
        let c = create_index_in_group(&mut conn, "C", "group-a", "folder-a").unwrap();
        // A fresh index is unseated: the wall keeps the
        // incoming list order for seat 0 rows.
        assert_eq!(get_index(&conn, &a.id).unwrap().unwrap().seat, 0);
        // The reseat takes the group's FULL new order and
        // numbers the seats by position (line WJ); an index
        // the order does not name keeps its seat.
        reseat_indexes(&mut conn, &[c.id.clone(), a.id.clone()]).unwrap();
        assert_eq!(get_index(&conn, &c.id).unwrap().unwrap().seat, 1);
        assert_eq!(get_index(&conn, &a.id).unwrap().unwrap().seat, 2);
        assert_eq!(get_index(&conn, &b.id).unwrap().unwrap().seat, 0);
        // A later reseat renumbers the seats it names.
        reseat_indexes(&mut conn, &[b.id.clone(), c.id.clone(), a.id.clone()]).unwrap();
        let listed = list_indexes(&conn).unwrap();
        let seat_of = |id: &str| listed.iter().find(|ix| ix.id == id).unwrap().seat;
        assert_eq!(seat_of(&b.id), 1);
        assert_eq!(seat_of(&c.id), 2);
        assert_eq!(seat_of(&a.id), 3);
        // An id that names no index fails the whole reseat:
        // nothing is written, not even for the valid ids.
        assert!(reseat_indexes(&mut conn, &[a.id.clone(), "missing".to_string()]).is_err());
        assert_eq!(get_index(&conn, &a.id).unwrap().unwrap().seat, 3);
    }

    #[test]
    fn delete_index_removes_its_history_and_leaves_other_indexes_alone() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let doomed = create_index_in_group(&mut conn, "Doomed", "group-a", "").unwrap();
        let spared = create_index_in_group(&mut conn, "Spared", "group-a", "").unwrap();
        // Give both indexes a commit, an entry row and a pin
        // board by direct rows (the shapes the delete cascade
        // walks), then delete one of them (line DF4, gap G4).
        for (index, commit) in [(&doomed, "commit-d"), (&spared, "commit-s")] {
            conn.execute(
                "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
                 VALUES(?1,?2,'main',NULL,'tester','m',1)",
                params![commit, index.id],
            ).unwrap();
            conn.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,0,'m','v','zh','{}','{}')",
                params![commit],
            ).unwrap();
            conn.execute(
                "INSERT INTO module_index_pins(index_id,commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms)
                 VALUES(?1,?2,0,'e','m','v','zh','{}',1)",
                params![index.id, commit],
            ).unwrap();
        }
        delete_index(&mut conn, &doomed.id).unwrap();
        // Final state: no index row, no branches, no commits,
        // no entries, no pins — nothing orphaned.
        assert!(get_index(&conn, &doomed.id).unwrap().is_none());
        assert!(list_index_branches(&conn, &doomed.id).unwrap().is_empty());
        assert!(list_index_commits(&conn, &doomed.id, "main").unwrap().is_empty());
        assert!(list_index_pins(&conn, &doomed.id).unwrap().is_none());
        let entry_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM module_index_entries WHERE commit_id='commit-d'", [], |r| r.get(0)
        ).unwrap();
        assert_eq!(entry_count, 0, "entries hang off commits: the history goes with the index");
        // The other index keeps its full history.
        assert_eq!(list_index_commits(&conn, &spared.id, "main").unwrap().len(), 1);
        assert!(list_index_pins(&conn, &spared.id).unwrap().is_some());
        // A second delete is an error, not a silent no-op.
        assert!(delete_index(&mut conn, &doomed.id).is_err());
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
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions(id,module_id,kind,number,created_ms) VALUES('draft-a','m','draft',NULL,1)", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lang-a','draft-a','zh')", []).unwrap();
        assert!(conn.execute("INSERT INTO module_language_contents VALUES('lang-b','draft-a','zh')", []).is_err());
        conn.execute("INSERT INTO module_page_groups VALUES('group-a','lang-a')", []).unwrap();
        assert!(conn.execute("INSERT INTO module_page_groups VALUES('group-b','lang-a')", []).is_err());
        conn.execute("INSERT INTO module_versions(id,module_id,kind,number,created_ms) VALUES('formal-a','m','formal','1.1',2)", []).unwrap();
        assert!(conn.execute("INSERT INTO module_versions VALUES('formal-b','m','formal','1.1',3,1,'')", []).is_err());
        conn.execute("INSERT INTO module_versions VALUES('draft-b','m','draft',NULL,4,2,'')", []).unwrap();
    }
    #[test]
    fn content_languages_are_the_distinct_sorted_page_group_languages() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions(id,module_id,kind,number,created_ms) VALUES('v1','m','draft',NULL,1)", []).unwrap();
        conn.execute("INSERT INTO module_versions(id,module_id,kind,number,created_ms) VALUES('v2','m','draft',NULL,2)", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lc-1','v1','zh')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lc-2','v1','en')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lc-3','v2','en')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lc-4','v2','ko')", []).unwrap();
        assert_eq!(
            list_content_languages(&conn).unwrap(),
            vec!["en".to_string(), "ko".to_string(), "zh".to_string()]
        );
        // A connection without the canonical schema reads
        // empty, not an error.
        let bare = Connection::open_in_memory().unwrap();
        assert!(list_content_languages(&bare).unwrap().is_empty());
    }

    #[test]
    fn merge_uses_subject_identity_combines_languages_without_language_links() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('module-a','A','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('subject','module-a','formal','2.4',1,0,''),('source','module-a','formal','8.1',2,1,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('subject-zh','subject','zh'),('source-zh','source','zh'),('source-ja','source','ja')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('subject-zh-group','subject-zh'),('source-zh-group','source-zh'),('source-ja-group','source-ja')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,content_hash,title) VALUES('page-a','hash-a','A'),('page-b','hash-b','B'),('page-c','hash-c','C')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES
            ('ref-a','subject-zh-group','page-a',0),('ref-b','source-zh-group','page-b',0),('ref-c','source-ja-group','page-c',0)", []).unwrap();
        let outcome = merge_versions(&mut conn, &VersionMergeRequest {subject_version_id:"subject".into(), consumed_version_ids: vec!["source".into()]}).unwrap();
        assert_eq!(outcome.survivor_version_id,"subject");
        assert_eq!(outcome.merged_language_count, 2);
        assert_eq!(outcome.merged_page_count, 2);
        let subject = get_version(&conn,"subject").unwrap().unwrap();
        assert_eq!(subject.kind, VersionKind::Formal); assert_eq!(subject.number.as_deref(), Some("2.4"));
        assert_eq!(resolve_version_id(&conn,"source").unwrap(),"subject");
        assert!(!list_versions(&conn,"module-a").unwrap().iter().any(|v| v.id=="source"));
        let zh = list_pages(&conn,"subject","zh").unwrap();
        let ja = list_pages(&conn,"subject","ja").unwrap();
        assert_eq!(zh.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["page-a","page-b"]);
        assert_eq!(ja.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["page-c"]);
        let links: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='module_page_group_correspondences'", [], |r| r.get(0)).unwrap();
        assert_eq!(links, 0);
    }

    #[test]
    fn failed_merge_rolls_back_without_consuming_any_source() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('subject','m','formal','2.0',1,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('source','m','formal','1.0',2,1,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('source-zh','source','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('source-group','source-zh')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,title) VALUES('source-page','source')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES('source-ref','source-group','source-page',0)", []).unwrap();
        // The subject is formal so the merge passes planning and fails
        // mid-transaction on the injected trigger: atomic rollback is
        // what this test exercises. (A draft subject consuming the
        // module's only formal version is rejected at plan time by the
        // invariant guard instead; see the dedicated guard test.)
        conn.execute(
            "CREATE TRIGGER reject_source_consumption BEFORE INSERT ON module_version_consumptions
             WHEN NEW.version_id='source' BEGIN SELECT RAISE(ABORT,'injected merge failure'); END", []
        ).unwrap();

        let result = merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id:"subject".into(),
            consumed_version_ids: vec!["source".into()],
        });
        assert!(result.is_err());
        assert!(get_version(&conn,"source").unwrap().is_some());
        assert!(get_version(&conn,"subject").unwrap().is_some());
        let source_page_owner: String=conn.query_row(
            "SELECT group_id FROM module_page_references WHERE page_id='source-page'", [], |r| r.get(0)
        ).unwrap();
        assert_eq!(source_page_owner,"source-group");
    }


    #[test]
    fn module_merge_transfers_every_version_as_draft_and_dissolves_source() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('b-100','mod-b','formal','1.0.0',2,0,''),
            ('b-150','mod-b','formal','1.5.0',3,1,''),
            ('b-draft','mod-b','draft',NULL,4,2,''),
            ('b-110','mod-b','formal','1.1.0',5,3,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES
            ('a-formal-zh','a-formal','zh'),('b-100-zh','b-100','zh'),
            ('b-150-zh','b-150','zh'),('b-110-zh','b-110','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES
            ('a-formal-group','a-formal-zh'),('b-100-group','b-100-zh'),
            ('b-150-group','b-150-zh'),('b-110-group','b-110-zh')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,content_hash,title) VALUES
            ('page-a','hash-a','A'),('page-b100','hash-b100','B100'),
            ('page-b150','hash-b150','B150'),('page-b110','hash-b110','B110')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES
            ('ref-a','a-formal-group','page-a',0),('ref-b100','b-100-group','page-b100',0),
            ('ref-b150','b-150-group','page-b150',0),('ref-b110','b-110-group','page-b110',0)", []).unwrap();
        // Give B a consumed tombstone before the module merge: b-110 is
        // consumed into b-150 inside B.
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id:"b-150".into(), consumed_version_ids: vec!["b-110".into()]
        }).unwrap();
        assert_eq!(resolve_version_id(&conn,"b-110").unwrap(),"b-150");

        let outcome = merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        }).unwrap();
        assert_eq!(outcome.dissolved_module_id,"mod-b");
        assert_eq!(outcome.target_module_id,"mod-a");
        assert_eq!(outcome.transferred_version_ids, vec!["b-100","b-150","b-draft","b-110"]);
        assert_eq!(outcome.demoted_formal_count, 3);
        assert!(get_module(&conn,"mod-b").unwrap().is_none());
        assert!(get_module(&conn,"mod-a").unwrap().is_some());

        // Every transferred version — tombstone included — now belongs
        // to A as a draft with no number.
        for id in ["b-100","b-150","b-draft","b-110"] {
            let version = get_version(&conn, id).unwrap().unwrap();
            assert_eq!(version.module_id,"mod-a", "{id} must belong to the target module");
            assert_eq!(version.kind, VersionKind::Draft, "{id} must become a draft");
            assert_eq!(version.number, None, "{id} must surrender its number");
        }
        // The consumption chain moved with the set and still resolves.
        assert_eq!(resolve_version_id(&conn,"b-110").unwrap(),"b-150");
        // Content moved with the versions.
        assert_eq!(list_pages(&conn,"b-100","zh").unwrap().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["page-b100"]);
        assert_eq!(list_pages(&conn,"b-150","zh").unwrap().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["page-b150","page-b110"]);

        // A is completely untouched: its formal version, its number and
        // its follow-latest target are exactly as before.
        let a_formal = get_version(&conn,"a-formal").unwrap().unwrap();
        assert_eq!(a_formal.kind, VersionKind::Formal);
        assert_eq!(a_formal.number.as_deref(), Some("2.0.0"));
        assert_eq!(latest_active_formal_version(&conn,"mod-a").unwrap().unwrap().id,"a-formal");
        let listed = list_versions(&conn,"mod-a").unwrap();
        assert!(listed.iter().any(|v| v.id=="a-formal"&&v.kind == VersionKind::Formal));
        for id in ["b-100","b-150","b-draft"] {
            assert!(listed.iter().any(|v| v.id == id&&v.kind == VersionKind::Draft), "{id} must be listed as a draft of A");
        }
        assert!(!listed.iter().any(|v| v.id=="b-110"), "consumed tombstones stay unlisted");
    }

    /// Shared fixture for the simple-bind tests (line YO):
    /// target mod-a carries two formals (1.0.0 and 2.0.0, both
    /// zh); source mod-b carries one formal with en (2 pages)
    /// and ja (1 page) groups plus a zh draft.
    fn simple_bind_fixture(conn: &Connection) {
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute(
            "INSERT INTO module_versions VALUES('a-100','mod-a','formal','1.0.0',1,0,''),
                ('a-200','mod-a','formal','2.0.0',2,1,''),
                ('b-formal','mod-b','formal','1.0.0',3,0,''),
                ('b-draft','mod-b','draft',NULL,4,1,'')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_language_contents VALUES
                ('a-100-zh','a-100','zh'),('a-200-zh','a-200','zh'),
                ('b-formal-en','b-formal','en'),('b-formal-ja','b-formal','ja'),
                ('b-draft-zh','b-draft','zh')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_page_groups VALUES
                ('a-100-group','a-100-zh'),('a-200-group','a-200-zh'),
                ('b-en-group','b-formal-en'),('b-ja-group','b-formal-ja'),
                ('b-draft-group','b-draft-zh')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_pages(id,content_hash,title) VALUES
                ('page-a100','hash-a100','A100'),('page-a200','hash-a200','A200'),
                ('page-b-en-1','hash-be1','BE1'),('page-b-en-2','hash-be2','BE2'),
                ('page-b-ja-1','hash-bj1','BJ1'),('page-b-zh-draft','hash-bzd','BZD')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES
                ('ref-a100','a-100-group','page-a100',0),('ref-a200','a-200-group','page-a200',0),
                ('ref-be1','b-en-group','page-b-en-1',0),('ref-be2','b-en-group','page-b-en-2',1),
                ('ref-bj1','b-ja-group','page-b-ja-1',0),('ref-bzd','b-draft-group','page-b-zh-draft',0)", []).unwrap();
    }

    #[test]
    fn simple_bind_moves_groups_into_the_pinned_anchor_and_dissolves_source() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        simple_bind_fixture(&conn);
        // The YC pin stands in front of the keep-latest
        // derivation: a-100 is mod-a's in-use version even
        // though a-200 carries the greater number.
        conn.execute(
            "UPDATE modules SET pinned_in_use_version_id='a-100' WHERE id='mod-a'",
            [],
        )
        .unwrap();

        let probe = simple_bind_probe(&conn, "mod-b", "mod-a").unwrap();
        assert!(probe.eligible, "probe must pass: {probe:?}");
        assert_eq!(probe.blocked_code, None);
        assert_eq!(probe.anchor_version_id.as_deref(), Some("a-100"));
        assert_eq!(probe.source_formal_version_id.as_deref(), Some("b-formal"));
        assert_eq!(
            probe.source_languages,
            vec!["en".to_string(), "ja".to_string()]
        );

        // An index entry follows the source module: it must
        // re-anchor to the target in the same transaction.
        let index = create_index(&mut conn, "Bind index").unwrap();
        let first_commit = commit_index_entries(
            &mut conn,
            &index,
            "main",
            "tester",
            "follow b",
            &[ModuleIndexEntry {
                version_id: "b-formal".into(),
                language: "en".into(),
                policy_json: "{\"mode\":\"latest\"}".into(),
                entry_json: "{}".into(),
            }],
        )
        .unwrap();

        let outcome = merge_modules_simple_bind(
            &mut conn,
            &ModuleMergeRequest {
                source_module_id: "mod-b".into(),
                target_module_id: "mod-a".into(),
            },
        )
        .unwrap();
        assert_eq!(outcome.dissolved_module_id, "mod-b");
        assert_eq!(outcome.target_module_id, "mod-a");
        assert_eq!(outcome.anchor_version_id, "a-100");
        assert_eq!(outcome.source_formal_version_id, "b-formal");
        assert_eq!(outcome.moved_language_count, 2);
        assert_eq!(outcome.moved_page_count, 3);
        assert!(get_module(&conn, "mod-b").unwrap().is_none());

        // The groups landed whole under the anchor, references
        // and order intact; the anchor's own zh group is
        // untouched, and a-200 never participated.
        assert_eq!(
            list_pages(&conn, "a-100", "en")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-b-en-1", "page-b-en-2"]
        );
        assert_eq!(
            list_pages(&conn, "a-100", "ja")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-b-ja-1"]
        );
        assert_eq!(
            list_pages(&conn, "a-100", "zh")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-a100"]
        );
        assert_eq!(
            list_pages(&conn, "a-200", "zh")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-a200"]
        );
        // The emptied formal version resolves to the anchor.
        assert_eq!(resolve_version_id(&conn, "b-formal").unwrap(), "a-100");
        // The source draft transferred as a draft of A with its
        // content; the consumed formal stays unlisted.
        let draft = get_version(&conn, "b-draft").unwrap().unwrap();
        assert_eq!(draft.module_id, "mod-a");
        assert_eq!(draft.kind, VersionKind::Draft);
        assert_eq!(
            list_pages(&conn, "b-draft", "zh")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-b-zh-draft"]
        );
        let listed = list_versions(&conn, "mod-a").unwrap();
        assert!(
            !listed.iter().any(|v| v.id == "b-formal"),
            "consumed formal stays unlisted"
        );
        assert!(listed.iter().any(|v| v.id == "b-draft"));
        // The pin still stands on the anchor.
        assert_eq!(
            latest_active_formal_version(&conn, "mod-a")
                .unwrap()
                .unwrap()
                .id,
            "a-100"
        );

        // The index head re-anchored to the target module and
        // its in-use version; the entry keeps its latest policy.
        let head = get_index_branch_head(&conn, &index, "main")
            .unwrap()
            .unwrap();
        assert_ne!(head, first_commit);
        let stored = read_index_entries(&conn, &head).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].version_id, "a-100");
        assert!(entry_policy_is_latest(&stored[0].policy_json));
        let payload: serde_json::Value = serde_json::from_str(&stored[0].entry_json).unwrap();
        assert_eq!(payload["module_id"], "mod-a");
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        assert_eq!(resolved[0].version_id, "a-100");
    }

    #[test]
    fn simple_bind_probe_derives_the_anchor_from_the_greatest_number_without_a_pin() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        simple_bind_fixture(&conn);
        let probe = simple_bind_probe(&conn, "mod-b", "mod-a").unwrap();
        assert!(probe.eligible, "probe must pass: {probe:?}");
        assert_eq!(
            probe.anchor_version_id.as_deref(),
            Some("a-200"),
            "unpinned, the anchor is the keep-latest derivation: the greatest active formal number"
        );
    }

    #[test]
    fn simple_bind_probe_blocks_a_source_without_exactly_one_active_formal() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        simple_bind_fixture(&conn);
        // A second active formal on the source breaks gate 1.
        conn.execute(
            "INSERT INTO module_versions VALUES('b-formal-2','mod-b','formal','2.0.0',5,2,'')",
            [],
        )
        .unwrap();
        let probe = simple_bind_probe(&conn, "mod-b", "mod-a").unwrap();
        assert!(!probe.eligible);
        assert_eq!(
            probe.blocked_code.as_deref(),
            Some(SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE)
        );
        assert!(merge_modules_simple_bind(
            &mut conn,
            &ModuleMergeRequest {
                source_module_id: "mod-b".into(),
                target_module_id: "mod-a".into(),
            }
        )
        .is_err());
        assert!(
            get_module(&conn, "mod-b").unwrap().is_some(),
            "a refused bind leaves the source standing"
        );

        // Zero formals (drafts only) breaks the same gate.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-c','C','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-100','mod-a','formal','1.0.0',1,0,''),('c-draft','mod-c','draft',NULL,2,0,'')", []).unwrap();
        let probe = simple_bind_probe(&conn, "mod-c", "mod-a").unwrap();
        assert!(!probe.eligible);
        assert_eq!(
            probe.blocked_code.as_deref(),
            Some(SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE)
        );
    }

    #[test]
    fn simple_bind_probe_blocks_a_target_without_an_in_use_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-draft','mod-a','draft',NULL,1,0,''),('b-formal','mod-b','formal','1.0.0',2,0,'')", []).unwrap();
        let probe = simple_bind_probe(&conn, "mod-b", "mod-a").unwrap();
        assert!(!probe.eligible);
        assert_eq!(
            probe.blocked_code.as_deref(),
            Some(SIMPLE_BIND_BLOCK_TARGET_NO_IN_USE)
        );
        assert!(merge_modules_simple_bind(
            &mut conn,
            &ModuleMergeRequest {
                source_module_id: "mod-b".into(),
                target_module_id: "mod-a".into(),
            }
        )
        .is_err());
        assert!(get_module(&conn, "mod-b").unwrap().is_some());
    }

    #[test]
    fn simple_bind_probe_blocks_a_language_the_anchor_already_carries() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        simple_bind_fixture(&conn);
        // Give the source formal a zh group: the anchor a-200
        // already carries zh, so gate 3 refuses.
        conn.execute(
            "INSERT INTO module_language_contents VALUES('b-formal-zh','b-formal','zh')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_page_groups VALUES('b-zh-group','b-formal-zh')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_pages(id,content_hash,title) VALUES('page-b-zh','hash-bzh','BZH')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES('ref-bzh','b-zh-group','page-b-zh',0)", []).unwrap();
        let probe = simple_bind_probe(&conn, "mod-b", "mod-a").unwrap();
        assert!(!probe.eligible);
        assert_eq!(
            probe.blocked_code.as_deref(),
            Some(SIMPLE_BIND_BLOCK_LANGUAGE_OVERLAP)
        );
        assert_eq!(probe.overlap_languages, vec!["zh".to_string()]);
        assert!(merge_modules_simple_bind(
            &mut conn,
            &ModuleMergeRequest {
                source_module_id: "mod-b".into(),
                target_module_id: "mod-a".into(),
            }
        )
        .is_err());
        // Nothing moved: the source keeps its zh group and the
        // source module stands.
        assert_eq!(
            list_pages(&conn, "b-formal", "zh")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-b-zh"]
        );
        assert!(get_module(&conn, "mod-b").unwrap().is_some());
    }

    #[test]
    fn simple_bind_rolls_back_the_group_move_when_a_later_step_fails() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        simple_bind_fixture(&conn);
        // Fail the tombstone insert — after the group move has
        // already run inside the transaction.
        conn.execute(
            "CREATE TRIGGER reject_bind_consumption BEFORE INSERT ON module_version_consumptions
                 WHEN NEW.version_id='b-formal' BEGIN SELECT RAISE(ABORT,'injected bind failure'); END",
            [],
        )
        .unwrap();
        let result = merge_modules_simple_bind(
            &mut conn,
            &ModuleMergeRequest {
                source_module_id: "mod-b".into(),
                target_module_id: "mod-a".into(),
            },
        );
        assert!(result.is_err());
        // The whole combination rolled back: the source module
        // stands, its formal keeps its groups, the anchor
        // gained nothing, no tombstone was written.
        assert!(get_module(&conn, "mod-b").unwrap().is_some());
        let formal = get_version(&conn, "b-formal").unwrap().unwrap();
        assert_eq!(formal.kind, VersionKind::Formal);
        assert_eq!(formal.number.as_deref(), Some("1.0.0"));
        assert_eq!(
            list_pages(&conn, "b-formal", "en")
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec!["page-b-en-1", "page-b-en-2"]
        );
        assert_eq!(
            list_languages(&conn, "a-200")
                .unwrap()
                .iter()
                .map(|l| l.language.as_str())
                .collect::<Vec<_>>(),
            vec!["zh"]
        );
        assert_eq!(resolve_version_id(&conn, "b-formal").unwrap(), "b-formal");
    }
    #[test]
    fn module_merge_converts_fixed_entries_to_latest_and_reanchors_them() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,''),('b-100','mod-b','formal','1.0.0',2,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('b-100-zh','b-100','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('b-100-group','b-100-zh')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,content_hash,title) VALUES('page-b100','hash-b100','B100')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES('ref-b100','b-100-group','page-b100',0)", []).unwrap();
        let index = create_index(&mut conn,"Fixed index").unwrap();
        let first_commit = commit_index_entries(&mut conn, &index,"main","tester","pin b-100", &[
            ModuleIndexEntry {version_id:"b-100".into(), language:"zh".into(), policy_json:"{\"mode\":\"locked\"}".into(), entry_json:"{}".into()},
        ]).unwrap();

        let outcome = merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        }).unwrap();
        assert_eq!(outcome.reanchored_branch_count, 1);
        let head = get_index_branch_head(&conn, &index,"main").unwrap().unwrap();
        assert_ne!(head, first_commit,"the branch head must advance to a re-anchor commit");

        // Ruling 2026-12-06 00:12: a fixed entry may only pin a formal
        // version, and b-100 arrives in A as a draft — so the entry
        // converts to follow-latest in place and re-anchors to A. The
        // entry itself is preserved (same position, same language);
        // only its policy, module and stored version change.
        let stored = read_index_entries(&conn, &head).unwrap();
        assert_eq!(stored.len(), 1);
        assert!(entry_policy_is_latest(&stored[0].policy_json),
            "the fixed entry must convert to a follow-latest policy, got {}", stored[0].policy_json);
        assert_eq!(stored[0].version_id,"a-formal");
        assert_eq!(stored[0].language,"zh");
        let payload: serde_json::Value = serde_json::from_str(&stored[0].entry_json).unwrap();
        assert_eq!(payload["module_id"],"mod-a");
        assert_eq!(payload["version_id"],"a-formal");
        // Read-time resolution agrees: the converted entry now follows
        // A's latest active formal version.
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        assert_eq!(resolved[0].version_id,"a-formal");
        // The transferred version itself kept its identity and content;
        // it is the index entry's policy that changed, not the version.
        assert_eq!(list_pages(&conn,"b-100","zh").unwrap()[0].title,"B100");

        // History is not rewritten: the original commit still stores
        // the fixed entry under the dissolved module, policy intact.
        let historical = read_index_entries(&conn, &first_commit).unwrap();
        assert!(!entry_policy_is_latest(&historical[0].policy_json),
            "the historical commit must keep its fixed policy");
        let historical_payload: serde_json::Value = serde_json::from_str(&historical[0].entry_json).unwrap();
        assert_eq!(historical_payload["module_id"],"mod-b");
        assert_eq!(historical_payload["version_id"],"b-100");
    }

    #[test]
    fn module_merge_reanchors_latest_entries_to_the_target_module() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,''),('b-150','mod-b','formal','1.5.0',2,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('a-formal-zh','a-formal','zh'),('b-150-zh','b-150','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('a-formal-group','a-formal-zh'),('b-150-group','b-150-zh')", []).unwrap();
        let index = create_index(&mut conn,"Latest index").unwrap();
        commit_index_entries(&mut conn, &index,"main","tester","follow b", &[
            ModuleIndexEntry {version_id:"b-150".into(), language:"zh".into(), policy_json:"{\"mode\":\"latest\"}".into(), entry_json:"{}".into()},
        ]).unwrap();

        let outcome = merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        }).unwrap();
        assert_eq!(outcome.reanchored_branch_count, 1);
        let head = get_index_branch_head(&conn, &index,"main").unwrap().unwrap();
        // Stored head is re-anchored to the target module and its
        // current latest formal version; resolution agrees.
        let stored = read_index_entries(&conn, &head).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&stored[0].entry_json).unwrap();
        assert_eq!(payload["module_id"],"mod-a");
        assert_eq!(payload["version_id"],"a-formal");
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        assert_eq!(resolved[0].version_id,"a-formal");
    }

    #[test]
    fn failed_module_merge_rolls_back_everything() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,''),('b-100','mod-b','formal','1.0.0',2,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('b-100-zh','b-100','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('b-100-group','b-100-zh')", []).unwrap();
        let index = create_index(&mut conn,"Rollback index").unwrap();
        commit_index_entries(&mut conn, &index,"main","tester","follow b", &[
            ModuleIndexEntry {version_id:"b-100".into(), language:"zh".into(), policy_json:"{\"mode\":\"latest\"}".into(), entry_json:"{}".into()},
        ]).unwrap();
        let head_before = get_index_branch_head(&conn, &index,"main").unwrap().unwrap();
        // Inject a failure at the final step: dissolving the source
        // module. Demotion, transfer and re-anchoring happen earlier in
        // the same transaction and must all roll back with it.
        conn.execute(
            "CREATE TRIGGER reject_source_module_delete BEFORE DELETE ON modules
             WHEN OLD.id='mod-b' BEGIN SELECT RAISE(ABORT,'injected module merge failure'); END", []
        ).unwrap();

        let result = merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        });
        assert!(result.is_err());
        assert!(get_module(&conn,"mod-b").unwrap().is_some());
        let b100 = get_version(&conn,"b-100").unwrap().unwrap();
        assert_eq!(b100.module_id,"mod-b");
        assert_eq!(b100.kind, VersionKind::Formal);
        assert_eq!(b100.number.as_deref(), Some("1.0.0"));
        assert_eq!(get_index_branch_head(&conn, &index,"main").unwrap().unwrap(), head_before);
        let resolved = read_index_entries_resolved(&conn, &head_before).unwrap();
        assert_eq!(resolved[0].version_id,"b-100");
    }

    #[test]
    fn module_merge_of_empty_source_module_simply_dissolves_it() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,'')", []).unwrap();
        let outcome = merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        }).unwrap();
        assert!(outcome.transferred_version_ids.is_empty());
        assert_eq!(outcome.demoted_formal_count, 0);
        assert_eq!(outcome.reanchored_branch_count, 0);
        assert!(get_module(&conn,"mod-b").unwrap().is_none());
        let a_formal = get_version(&conn,"a-formal").unwrap().unwrap();
        assert_eq!(a_formal.kind, VersionKind::Formal);
        assert_eq!(a_formal.number.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn module_merge_releases_source_numbers_for_reuse_in_target() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,''),('b-100','mod-b','formal','1.0.0',2,0,'')", []).unwrap();
        merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-b".into(), target_module_id:"mod-a".into()
        }).unwrap();
        // B's surrendered number is free again inside A: a brand-new
        // formal version of A may take it (the uniqueness triggers only
        // guard active formal numbers).
        conn.execute("INSERT INTO module_versions VALUES('a-reused','mod-a','formal','1.0.0',9,9,'')", []).unwrap();
        let reused = get_version(&conn,"a-reused").unwrap().unwrap();
        assert_eq!(reused.kind, VersionKind::Formal);
        assert_eq!(reused.number.as_deref(), Some("1.0.0"));
        // Number generation in A still continues from A's own highest
        // active formal number, unaffected by the transfer.
        let draft = create_version(&conn,"mod-a", VersionKind::Draft, None).unwrap();
        let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
        assert_eq!(formal.number.as_deref(), Some("2.0.1"));
    }

    #[test]
    fn module_merge_rejects_self_and_missing_modules() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('a-formal','mod-a','formal','2.0.0',1,0,'')", []).unwrap();
        assert!(merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-a".into(), target_module_id:"mod-a".into()
        }).is_err());
        assert!(merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"missing".into(), target_module_id:"mod-a".into()
        }).is_err());
        assert!(merge_modules(&mut conn, &ModuleMergeRequest {
            source_module_id:"mod-a".into(), target_module_id:"missing".into()
        }).is_err());
        assert!(get_module(&conn,"mod-a").unwrap().is_some());
        assert_eq!(get_version(&conn,"a-formal").unwrap().unwrap().kind, VersionKind::Formal);
    }

    #[test]
    fn draft_formalization_is_explicit_and_numbers_remain_unique() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        assert_eq!(draft.kind, VersionKind::Draft);
        let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
        assert_eq!(formal.kind, VersionKind::Formal);
        assert_eq!(formal.number.as_deref(), Some("1.0.0"));
        let second = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        let second_formal = formalize_version(&mut conn, &second.id, Increment::Patch).unwrap();
        assert_eq!(second_formal.number.as_deref(), Some("1.0.1"));
        assert_ne!(second_formal.id, formal.id);
    }

    #[test]
    fn version_reordering_keeps_identity_and_only_formal_moves_bump_numbers() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let d1 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let formal1 = formalize_version(&mut conn, &d1.id, Increment::Patch).unwrap();
        let d2 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let formal2 = formalize_version(&mut conn, &d2.id, Increment::Patch).unwrap();
        let before_id = formal1.id.clone();
        let order = vec![formal2.id.clone(), formal1.id.clone()];
        let moved = reorder_versions(&mut conn,"m", &formal1.id, &order, Some(Increment::Minor)).unwrap();
        assert_eq!(moved.id, before_id,"moving a formal version must preserve its internal ID");
        assert_eq!(moved.number.as_deref(), Some("1.1.0"));
        let listed = list_versions(&conn,"m").unwrap();
        assert_eq!(listed.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), vec![formal2.id.as_str(), formal1.id.as_str()]);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let draft_order = vec![draft.id.clone(), formal2.id.clone(), formal1.id.clone()];
        let moved_draft = reorder_versions(&mut conn,"m", &draft.id, &draft_order, None).unwrap();
        assert_eq!(moved_draft.kind, VersionKind::Draft);
        assert_eq!(moved_draft.number, None);
        assert!(reorder_versions(&mut conn,"m", &draft.id, &draft_order, Some(Increment::Patch)).is_err());
    }

    #[test]
    fn dropping_a_formal_version_back_into_its_original_slot_does_not_renumber_it() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
        let second_draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let second = formalize_version(&mut conn, &second_draft.id, Increment::Patch).unwrap();
        let before = list_versions(&conn,"m").unwrap();
        let unchanged_order = before.iter().map(|v| v.id.clone()).collect::<Vec<_>>();

        let result = reorder_versions(&mut conn,"m", &formal.id, &unchanged_order, None).unwrap();
        assert_eq!(result.id, formal.id);
        assert_eq!(result.number, formal.number);
        assert_eq!(list_versions(&conn,"m").unwrap().iter().map(|v| v.id.clone()).collect::<Vec<_>>(), unchanged_order);
        assert!(reorder_versions(&mut conn,"m", &formal.id, &unchanged_order, Some(Increment::Major)).unwrap().number == formal.number);
        assert_ne!(result.id, second.id);
    }

    #[test]
    fn version_reorder_rejects_an_order_that_moves_a_different_card() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let a = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let b = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let c = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let order = vec![b.id.clone(), a.id.clone(), c.id.clone()];
        assert!(reorder_versions(&mut conn,"m", &c.id, &order, None).is_err());
        assert_eq!(list_versions(&conn,"m").unwrap().iter().map(|v| v.id.clone()).collect::<Vec<_>>(), vec![a.id, b.id, c.id]);
    }

    #[test]
    fn consumed_formal_version_releases_number_for_generated_reuse() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('subject','m','formal','1.1.0',1,0),('source','m','formal','1.2.0',2,1)", []
        ).unwrap();
        let duplicate = conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES('duplicate','m','formal','1.2.0',3,2)", []
        );
        assert!(duplicate.is_err(),"an active formal number cannot be duplicated");
        conn.execute(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
             VALUES('source','subject',4)", []
        ).unwrap();
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let replacement = formalize_version(&mut conn, &draft.id, Increment::Minor).unwrap();
        assert_eq!(replacement.number.as_deref(), Some("1.2.0"),
            "the released number is available to the normal version-number generator");
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM module_versions WHERE module_id='m' AND number='1.2.0'", [], |r| r.get::<_, i64>(0)).unwrap(),
            2,
            "consumed tombstone and active replacement may retain the same business number"
        );
    }

    #[test]
    fn language_resolution_uses_requested_then_global_base_priority_without_mutation() {
        let conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','formal','1.0',1,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('zh-lc','v','zh'),('ja-lc','v','ja')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('zh-pg','zh-lc'),('ja-pg','ja-lc')", []).unwrap();
        let bases = vec!["zh".to_string(),"ja".to_string()];
        assert_eq!(resolve_language(&conn,"v","ja", &bases).unwrap().unwrap().language,"ja");
        assert_eq!(resolve_language(&conn,"v","en", &bases).unwrap().unwrap().language,"zh");
        assert_eq!(resolve_language(&conn,"v","fr", &["de".into()]).unwrap(), None);
        assert_eq!(list_languages(&conn,"v").unwrap().len(), 2,"fallback must not create or alter language content");
    }

    #[test]
    fn page_entities_are_shared_but_group_order_and_deletion_are_independent() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v1','m','draft',NULL,1,0,''),('v2','m','draft',NULL,2,1,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('lc1','v1','zh'),('lc2','v2','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('g1','lc1'),('g2','lc2')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,content_hash,title) VALUES('p1','h1','one'),('p2','h2','two'),('p3','h3','three')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES
            ('r1','g1','p1',0),('r2','g1','p2',1),('r3','g1','p3',2),('r4','g2','p1',0)", []).unwrap();
        assert!(reorder_pages(&mut conn,"v1","zh", &["r1".into(),"r1".into(),"r3".into()]).is_err());
        reorder_pages(&mut conn,"v1","zh", &["r3".into(),"r1".into(),"r2".into()]).unwrap();
        let ordered = list_pages(&conn,"v1","zh").unwrap();
        assert_eq!(ordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["p3","p1","p2"]);
        assert_eq!(ordered[1].reference_count, 2);
        update_page(&conn,"p1","new-hash","updated","global").unwrap();
        assert_eq!(list_pages(&conn,"v2","zh").unwrap()[0].title,"updated");
        delete_page(&mut conn,"r1").unwrap();
        let remaining = list_pages(&conn,"v1","zh").unwrap();
        assert_eq!(remaining.iter().map(|p| (p.id.as_str(), p.position)).collect::<Vec<_>>(), vec![("p3", 0), ("p2", 1)]);
        assert!(get_module_versions_for_page(&conn,"p1").unwrap().iter().any(|v| v.id=="v2"));
        let p1_exists: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id='p1'", [], |r| r.get(0)).unwrap();
        assert_eq!(p1_exists, 1,"other group still references the shared page");
        delete_page(&mut conn,"r4").unwrap();
        let p1_exists: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id='p1'", [], |r| r.get(0)).unwrap();
        assert_eq!(p1_exists, 1,"last reference removal leaves the entity orphaned (spec §2.6); reclamation is a storage-layer decision, not part of reference deletion");
        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(), 1);
        let p1_exists: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id='p1'", [], |r| r.get(0)).unwrap();
        assert_eq!(p1_exists, 0,"the storage-layer reclamation entry collects the orphan");
    }

    #[test]
    fn duplicate_references_in_one_group_delete_independently() {
        // Handover §15.4 (ruled 2026-12-05): one page may be
        // referenced several times inside a single page group. Deleting
        // one reference removes only that reference. The entity is NOT
        // collected when its last reference disappears: page reference
        // spec §2.6 (2026-12-06) supersedes handover §7.2's synchronous
        // collection - the entity stays orphaned until the storage
        // layer reclaims it through collect_orphaned_pages.
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v1','m','draft',NULL,1,0,''),('v2','m','draft',NULL,2,1,'')", []).unwrap();
        let first = append_page(&mut conn,"v1","en","hash","Shared","").unwrap();
        let duplicate = reference_page(&mut conn,"v1","en", &first.id).unwrap();
        let cross_group = reference_page(&mut conn,"v2","en", &first.id).unwrap();
        assert_ne!(duplicate.reference_id, first.reference_id);
        assert_eq!(duplicate.group_id, first.group_id,"the duplicate reference lives in the same group");
        assert_ne!(cross_group.group_id, first.group_id);
        assert_eq!(list_pages(&conn,"v1","en").unwrap().len(), 2);
        assert_eq!(list_pages(&conn,"v2","en").unwrap().len(), 1);
        assert_eq!(first.reference_count, 1);
        assert_eq!(cross_group.reference_count, 3);

        delete_page(&mut conn, &duplicate.reference_id).unwrap();
        // DB final state: exactly the two sibling references remain and
        // the shared entity is untouched.
        let ref_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_references WHERE page_id=?1", params![first.id], |r| r.get(0)).unwrap();
        assert_eq!(ref_rows, 2,"deleting one reference must not remove its siblings");
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![first.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 1);
        let v1_pages = list_pages(&conn,"v1","en").unwrap();
        assert_eq!(v1_pages.len(), 1);
        assert_eq!(v1_pages[0].reference_id, first.reference_id);
        assert_eq!(v1_pages[0].reference_count, 2);
        assert_eq!(list_pages(&conn,"v2","en").unwrap().len(), 1);

        delete_page(&mut conn, &first.reference_id).unwrap();
        assert_eq!(list_pages(&conn,"v1","en").unwrap().len(), 0);
        assert_eq!(list_pages(&conn,"v2","en").unwrap().len(), 1,"the cross-group reference survives");
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![first.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 1);

        delete_page(&mut conn, &cross_group.reference_id).unwrap();
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![first.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 1,"deleting the final reference leaves the entity orphaned, never collected (spec §2.6)");
        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(), 1);
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![first.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 0,"only the storage-layer reclamation entry collects the orphan");
    }

    #[test]
    fn deleting_the_last_reference_keeps_the_entity_and_its_content_record() {
        // Spec §2.6 + line C cascade alignment: while the entity
        // survives as an orphan, its canonical content record survives
        // with it; both die together only when the storage layer
        // reclaims the entity.
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let v1 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let page = append_page_with_content(&mut conn, &v1.id,"zh","blob-hash","fp-1","T","","").unwrap();
        let second = reference_page(&mut conn, &v2.id,"zh", &page.id).unwrap();
        assert_eq!(page_content_hash(&conn, &page.id).unwrap().as_deref(), Some("blob-hash"));

        delete_page(&mut conn, &page.reference_id).unwrap();
        delete_page(&mut conn, &second.reference_id).unwrap();
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 1,"the orphaned entity survives reference deletion");
        let content_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_contents WHERE page_id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(content_rows, 1,"the content record follows the entity, not the references");
        assert_eq!(page_content_hash(&conn, &page.id).unwrap().as_deref(), Some("blob-hash"));

        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(), 1);
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 0);
        let content_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_contents WHERE page_id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(content_rows, 0,"reclaiming the entity takes its content record in the same transaction");
    }

    #[test]
    fn page_notes_ride_the_canonical_content_record() {
        // Line N1: speaker notes are entity content, recorded on
        // the same canonical content record as the page's bytes;
        // every read of the page carries them, and the notes
        // setter only ever touches an existing record.
        let mut conn=Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",[]).unwrap();
        let v1=create_version(&conn,"m",VersionKind::Draft,None).unwrap();
        let page=append_page_with_content(&mut conn,&v1.id,"zh","blob-hash","fp-1","T","","开场白讲稿").unwrap();
        assert_eq!(page.notes_text,"开场白讲稿");
        assert_eq!(page_notes_text(&conn,&page.id).unwrap().as_deref(),Some("开场白讲稿"));
        let listed=list_pages(&conn,&v1.id,"zh").unwrap();
        assert_eq!(listed[0].notes_text,"开场白讲稿");

        assert!(set_page_notes_text(&conn,&page.id,"改过的讲稿").unwrap());
        assert_eq!(page_notes_text(&conn,&page.id).unwrap().as_deref(),Some("改过的讲稿"));
        // A content replacement must not clobber the notes.
        replace_page_content(&mut conn,&page.id,"blob-hash-2","fp-2","T","").unwrap();
        assert_eq!(page_notes_text(&conn,&page.id).unwrap().as_deref(),Some("改过的讲稿"));

        // A plain append_page entity has no canonical content
        // record: notes read as absent, the setter reports no
        // record, and no empty-hash record is fabricated (a
        // record is never fabricated for a record-less entity).
        let plain=append_page(&mut conn,&v1.id,"zh","plain-hash","P","").unwrap();
        assert_eq!(page_notes_text(&conn,&plain.id).unwrap(),None);
        assert_eq!(plain.notes_text,"");
        assert!(!set_page_notes_text(&conn,&plain.id,"无处落的讲稿").unwrap());
        assert_eq!(page_content_hash(&conn,&plain.id).unwrap(),None);
    }

    #[test]
    fn snapshot_restore_resurrects_the_entity_with_its_notes() {
        // Line N1: the undo snapshot captures the notes with the
        // rest of the content record, so when the storage layer
        // has reclaimed the entity and a restore resurrects it,
        // the notes come back with the record.
        let mut conn=Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)",[]).unwrap();
        let v1=create_version(&conn,"m",VersionKind::Draft,None).unwrap();
        let page=append_page_with_content(&mut conn,&v1.id,"zh","blob-hash","fp-1","T","","不要丢的讲稿").unwrap();
        let snap=snapshot_page_reference(&conn,&page.reference_id).unwrap().unwrap();
        assert_eq!(snap.notes_text,"不要丢的讲稿");

        delete_page(&mut conn,&page.reference_id).unwrap();
        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(),1);
        assert_eq!(page_notes_text(&conn,&page.id).unwrap(),None);

        restore_page_references(&mut conn,&[snap]).unwrap();
        assert_eq!(page_notes_text(&conn,&page.id).unwrap().as_deref(),Some("不要丢的讲稿"));
        let listed=list_pages(&conn,&v1.id,"zh").unwrap();
        assert_eq!(listed[0].notes_text,"不要丢的讲稿");
    }

    #[test]
    fn collect_orphaned_pages_respects_live_and_trashed_references() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let live = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let binned = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let live_page = append_page(&mut conn, &live.id,"zh","h-live","Live","").unwrap();
        let binned_page = append_page(&mut conn, &binned.id,"zh","h-bin","Binned","").unwrap();
        let orphan = append_page(&mut conn, &live.id,"zh","h-orphan","Orphan","").unwrap();
        delete_version(&mut conn, &binned.id).unwrap();
        delete_page(&mut conn, &orphan.reference_id).unwrap();

        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(), 1,"only the truly unreferenced entity is reclaimed");
        let exists = |c: &Connection, id: &str| -> bool {
            c.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)", params![id], |r| r.get(0)).unwrap()
        };
        assert!(exists(&conn, &live_page.id));
        assert!(exists(&conn, &binned_page.id),"a reference held by a trashed version still protects the entity");
        assert!(!exists(&conn, &orphan.id));
    }

    #[test]
    fn purge_reclaims_the_entity_and_its_content_record_together() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let v = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let page = append_page_with_content(&mut conn, &v.id,"zh","blob-hash","fp-1","T","","").unwrap();
        delete_version(&mut conn, &v.id).unwrap();
        purge_version(&mut conn, &v.id).unwrap();
        let entity_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(entity_rows, 0,"purge's reclamation step collects the entity");
        let content_rows: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_contents WHERE page_id=?1", params![page.id], |r| r.get(0)).unwrap();
        assert_eq!(content_rows, 0,"the content record is reclaimed in the same transaction");
    }

    #[test]
    fn copying_a_version_copies_page_references_not_global_page_entities() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES
             ('source-module','Source','',1),('target-module','Target','',2)",
            [],
        ).unwrap();
        let source_draft = create_version(&conn, "source-module", VersionKind::Draft, None).unwrap();
        let source = formalize_version(&mut conn, &source_draft.id, Increment::Patch).unwrap();
        let page_a = append_page(&mut conn, &source.id, "zh", "hash-a", "A", "").unwrap();
        let page_b = append_page(&mut conn, &source.id, "zh", "hash-b", "B", "").unwrap();

        let copied = copy_version(&mut conn, &source.id, "target-module", VersionKind::Draft, None).unwrap();
        let source_pages = list_pages(&conn, &source.id, "zh").unwrap();
        let copied_pages = list_pages(&conn, &copied.id, "zh").unwrap();

        assert_eq!(copied.kind, VersionKind::Draft);
        assert_eq!(
            copied_pages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec![page_a.id.as_str(), page_b.id.as_str()],
            "copying a module version must preserve the shared page entity IDs and order",
        );
        assert_ne!(
            copied_pages[0].reference_id,
            source_pages[0].reference_id,
            "the copied page group must own independent reference identities",
        );
        assert_ne!(
            copied_pages[0].group_id,
            source_pages[0].group_id,
            "the copied version must own its own language page group",
        );
        assert_eq!(copied_pages[0].reference_count, 2);
        update_page(&conn, &page_a.id, "edited-hash", "Edited A", "global").unwrap();
        assert_eq!(list_pages(&conn, &source.id, "zh").unwrap()[0].title, "Edited A");
        assert_eq!(list_pages(&conn, &copied.id, "zh").unwrap()[0].title, "Edited A");
    }

    #[test]
    fn shared_page_ids_are_referenced_across_independent_module_versions() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES
             ('import-a','Import A','',1),('import-b','Import B','',2)",
            [],
        ).unwrap();
        let version_a = create_version(&conn, "import-a", VersionKind::Draft, None).unwrap();
        let version_b = create_version(&conn, "import-b", VersionKind::Draft, None).unwrap();

        let first = append_page_with_content(
            &mut conn, &version_a.id, "zh",
            "blob-sha256", "fp-shared", "Imported page", "Page summary", "",
        ).unwrap();
        let second = reference_page(&mut conn, &version_b.id, "zh", &first.id).unwrap();

        assert_eq!(second.id, first.id, "referencing must preserve the shared page entity id");
        assert_ne!(first.reference_id, second.reference_id);
        assert_ne!(first.group_id, second.group_id);
        assert_eq!(first.content_hash, "blob-sha256");
        assert_eq!(second.reference_count, 2);
    }

    #[test]
    fn deleting_one_language_removes_references_but_never_collects_entities() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','draft',NULL,1,0,''),('other','m','draft',NULL,2,1,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('zh-lc','v','zh'),('ja-lc','v','ja'),('en-lc','v','en'),('other-lc','other','en')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('zh-pg','zh-lc'),('ja-pg','ja-lc'),('en-pg','en-lc'),('other-pg','other-lc')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,title) VALUES('shared','shared'),('ja-only','ja'),('en-only','en')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position) VALUES
            ('zh-ref','zh-pg','shared',0),('ja-ref','ja-pg','shared',0),('ja-only-ref','ja-pg','ja-only',1),
            ('en-ref','en-pg','en-only',0),('other-ref','other-pg','shared',0)", []).unwrap();
        delete_language(&mut conn,"v","ja").unwrap();
        assert_eq!(list_languages(&conn,"v").unwrap().iter().map(|l| l.language.as_str()).collect::<Vec<_>>(), vec!["en","zh"]);
        assert!(conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id='shared')", [], |r| r.get::<_, bool>(0)).unwrap());
        // The ja-only page lost its only reference with the group, but
        // the entity itself is not collected (spec §2.6): it stays as
        // orphaned data until the storage layer reclaims it.
        assert!(conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id='ja-only')", [], |r| r.get::<_, bool>(0)).unwrap());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM module_page_references WHERE page_id='ja-only'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(list_pages(&conn,"other","en").unwrap()[0].id,"shared");
        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(), 1,"only the orphaned ja-only entity is reclaimed");
        assert!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id='ja-only')", [], |r| r.get::<_, bool>(0)).unwrap());
        assert!(conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id='shared')", [], |r| r.get::<_, bool>(0)).unwrap());
        assert!(conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id='en-only')", [], |r| r.get::<_, bool>(0)).unwrap());
    }

    #[test]
    fn revising_language_renames_the_only_group_and_stamps_manual() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','draft',NULL,1,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('zh-lc','v','zh')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('zh-pg','zh-lc')", []).unwrap();
        conn.execute("INSERT INTO module_pages(id,title) VALUES('p1','one'),('p2','two')", []).unwrap();
        conn.execute("INSERT INTO module_page_references(id,group_id,page_id,position,provenance) VALUES
            ('r1','zh-pg','p1',0,'auto'),('r2','zh-pg','p2',1,'explicit')", []).unwrap();

        // Revising to the language the group already wears is
        // a no-op that still succeeds.
        let same = revise_language(&mut conn, "v", "zh").unwrap();
        assert_eq!(same.language, "zh");

        let revised = revise_language(&mut conn, "v", "EN").unwrap();
        assert_eq!(revised.id, "zh-lc");
        assert_eq!(revised.language, "en");
        assert_eq!(revised.page_group_id, "zh-pg");
        // The group and its references did not move: same
        // language content, same group, same pages in the
        // same order — only the attribution changed, and
        // every reference now stands by a human decision.
        let languages = list_languages(&conn, "v").unwrap();
        assert_eq!(languages.len(), 1);
        assert_eq!(languages[0].language, "en");
        let pages = list_pages(&conn, "v", "en").unwrap();
        assert_eq!(pages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["p1", "p2"]);
        let provenances = {
            let mut stmt = conn.prepare("SELECT provenance FROM module_page_references ORDER BY position").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0)).unwrap()
                .collect::<Result<Vec<_>, _>>().unwrap()
        };
        assert_eq!(provenances, vec!["manual", "manual"]);

        // A second version in the module closes the gate.
        conn.execute("INSERT INTO module_versions VALUES('v2','m','draft',NULL,2,1,'')", []).unwrap();
        assert!(revise_language(&mut conn, "v", "ja").is_err());
        assert_eq!(list_languages(&conn, "v").unwrap()[0].language, "en");
    }

    #[test]
    fn revising_language_refuses_a_version_with_two_language_groups() {
        let mut conn = Connection::open_in_memory().unwrap(); install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO module_versions VALUES('v','m','draft',NULL,1,0,'')", []).unwrap();
        conn.execute("INSERT INTO module_language_contents VALUES('zh-lc','v','zh'),('ja-lc','v','ja')", []).unwrap();
        conn.execute("INSERT INTO module_page_groups VALUES('zh-pg','zh-lc'),('ja-pg','ja-lc')", []).unwrap();
        // Two page sets: there is no single set to revise.
        assert!(revise_language(&mut conn, "v", "en").is_err());
        // An empty target language never lands either.
        assert!(revise_language(&mut conn, "v", "  ").is_err());
        assert_eq!(list_languages(&conn, "v").unwrap().len(), 2);
    }

    #[test]
    fn merge_reanchors_all_branch_heads_without_rewriting_history_or_entry_policy() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('ma','A','',1),('mb','B','',2)", []).unwrap();
        // Fixture adjusted for the commit-time rules: a fixed entry
        // may only reference a formal version (fixed-purity), so the
        // consumed entry references a formal version and the
        // unrelated entry belongs to module mb.
        conn.execute("INSERT INTO module_versions VALUES('subject','ma','formal','1.0',1,0,''),('source','ma','formal','1.5',2,1,''),('other','mb','formal','2.0',3,2,'')", []).unwrap();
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
        let old_main = commit_index_entries(&mut conn, &index_id,"main","tester","initial", &initial_entries).unwrap();
        create_index_branch(&conn, &index_id,"release", Some("main")).unwrap();
        let old_main_2 = commit_index_entries(&mut conn, &index_id,"main","tester","second", &initial_entries).unwrap();

        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id:"subject".into(),
            consumed_version_ids: vec!["source".into()],
        }).unwrap();

        let main_head: String = conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name='main'",
            params![index_id], |r| r.get(0)
        ).unwrap();
        let release_head: String = conn.query_row(
            "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name='release'",
            params![index_id], |r| r.get(0)
        ).unwrap();
        assert_ne!(main_head, old_main_2);
        assert_ne!(release_head, old_main);
        for head in [&main_head, &release_head] {
            let entries = read_index_entries(&conn, head).unwrap();
            assert_eq!(entries[0].version_id,"subject");
            assert_eq!(entries[0].policy_json,r#"{"mode":"locked","lock":"keep"}"#);
            let payload: serde_json::Value = serde_json::from_str(&entries[0].entry_json).unwrap();
            assert_eq!(payload["module_id"],"ma");
            assert_eq!(payload["version_id"],"subject");
            assert_eq!(payload["custom"]["keep"], true);
            assert_eq!(entries[1].version_id,"other");
            assert_eq!(entries[1].policy_json,r#"{"mode":"latest"}"#);
        }
        // The original immutable commit remains pinned to the consumed source.
        assert_eq!(read_index_entries(&conn, &old_main).unwrap()[0].version_id,"source");
        assert_eq!(read_index_entries(&conn, &old_main_2).unwrap()[0].version_id,"source");
        assert_eq!(resolve_version_id(&conn,"source").unwrap(),"subject");
    }

    // ---- Line YU: index branch merges ----

    fn yu_entry(version_id: &str, caption: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.into(),
            language: "zh".into(),
            policy_json: r#"{"mode":"locked"}"#.into(),
            entry_json: format!(r#"{{"caption":"{caption}"}}"#),
        }
    }

    fn yu_retitle(stored: &ModuleIndexEntry, caption: &str) -> ModuleIndexEntry {
        let mut payload: serde_json::Value = serde_json::from_str(&stored.entry_json).unwrap();
        payload["caption"] = serde_json::Value::String(caption.into());
        ModuleIndexEntry {
            version_id: stored.version_id.clone(),
            language: stored.language.clone(),
            policy_json: stored.policy_json.clone(),
            entry_json: payload.to_string(),
        }
    }

    fn yu_caption(entry: &ModuleIndexEntry) -> String {
        serde_json::from_str::<serde_json::Value>(&entry.entry_json).unwrap()["caption"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn yu_entry_id(entry: &ModuleIndexEntry) -> String {
        serde_json::from_str::<serde_json::Value>(&entry.entry_json).unwrap()["entry_id"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn yu_fixture(conn: &Connection) {
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('ma','A','',1),('mb','B','',2),('mc','C','',3)", []).unwrap();
        insert_formal_version(conn, "ma", "a1", "1.0", 1, 0);
        insert_formal_version(conn, "ma", "a2", "2.0", 2, 1);
        insert_formal_version(conn, "mb", "b1", "1.0", 1, 0);
        insert_formal_version(conn, "mc", "c1", "1.0", 1, 0);
        for v in ["a1", "a2", "b1", "c1"] {
            add_language_group(conn, v, "zh");
        }
    }

    #[test]
    fn index_branch_merge_auto_settles_add_change_and_move() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        yu_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let base_commit = commit_index_entries(&mut conn, &index_id, "main", "t", "base",
            &[yu_entry("a1", "A"), yu_entry("b1", "B")]).unwrap();
        create_index_branch(&conn, &index_id, "feature", Some("main")).unwrap();
        let stored = read_index_entries(&conn, &base_commit).unwrap();
        let (stored_a, stored_b) = (stored[0].clone(), stored[1].clone());
        // Source: retitle B, append C.
        let feature_head = commit_index_entries(&mut conn, &index_id, "feature", "t", "feature work",
            &[stored_a.clone(), yu_retitle(&stored_b, "B2"), yu_entry("c1", "C")]).unwrap();
        // Target: reorder to [B, A].
        let main_head = commit_index_entries(&mut conn, &index_id, "main", "t", "reorder",
            &[stored_b.clone(), stored_a.clone()]).unwrap();

        let plan = plan_index_branch_merge(&conn, &index_id, "main", "feature").unwrap();
        assert!(!plan.up_to_date);
        assert_eq!(plan.base_commit_id.as_deref(), Some(base_commit.as_str()));
        assert!(plan.conflicts.is_empty(), "conflicts: {:?}", plan.conflicts);
        let planned: Vec<String> = plan.auto_entries.iter().map(|e| {
            serde_json::from_str::<serde_json::Value>(&e.entry_json).unwrap()["caption"]
                .as_str().unwrap_or_default().to_string()
        }).collect();
        assert_eq!(planned, vec!["B2", "C", "A"]);

        let outcome = merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "", &[]).unwrap();
        assert!(!outcome.up_to_date);
        let new_head = outcome.commit_id.clone().unwrap();
        let commit = get_index_commit(&conn, &new_head).unwrap().unwrap();
        assert_eq!(commit.parent_commit_id.as_deref(), Some(main_head.as_str()));
        let entries = read_index_entries(&conn, &new_head).unwrap();
        let captions: Vec<String> = entries.iter().map(yu_caption).collect();
        assert_eq!(captions, vec!["B2", "C", "A"]);
        // Identity survives the crossing: B keeps its base ID,
        // C keeps the ID it was born with on the source branch.
        let feature_entries = read_index_entries(&conn, &feature_head).unwrap();
        assert_eq!(yu_entry_id(&entries[0]), yu_entry_id(&stored_b));
        assert_eq!(yu_entry_id(&entries[1]), yu_entry_id(&feature_entries[2]));
        // The source branch is never written.
        assert_eq!(
            get_index_branch_head(&conn, &index_id, "feature").unwrap().as_deref(),
            Some(feature_head.as_str())
        );
        // Merging again is a no-op: the source is contained now.
        let again = merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "", &[]).unwrap();
        assert!(again.up_to_date);
    }

    #[test]
    fn index_branch_merge_modified_both_needs_a_ruling() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        yu_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let base_commit = commit_index_entries(&mut conn, &index_id, "main", "t", "base",
            &[yu_entry("a1", "A")]).unwrap();
        create_index_branch(&conn, &index_id, "feature", Some("main")).unwrap();
        let stored = read_index_entries(&conn, &base_commit).unwrap();
        let main_head = commit_index_entries(&mut conn, &index_id, "main", "t", "main edit",
            &[yu_retitle(&stored[0], "A-main")]).unwrap();
        commit_index_entries(&mut conn, &index_id, "feature", "t", "feature edit",
            &[yu_retitle(&stored[0], "A-feature")]).unwrap();

        let plan = plan_index_branch_merge(&conn, &index_id, "main", "feature").unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].kind, IndexMergeConflictKind::ModifiedBoth);
        // Unresolved: refused whole, the target head stands.
        assert!(merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "", &[]).is_err());
        assert_eq!(
            get_index_branch_head(&conn, &index_id, "main").unwrap().as_deref(),
            Some(main_head.as_str())
        );
        let entry_id = plan.conflicts[0].entry_id.clone();
        let outcome = merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "",
            &[IndexMergeResolution { entry_id, choice: IndexMergeChoice::Source }]).unwrap();
        let entries = read_index_entries(&conn, &outcome.commit_id.unwrap()).unwrap();
        assert_eq!(yu_caption(&entries[0]), "A-feature");
    }

    #[test]
    fn index_branch_merge_deleted_vs_modified_and_order_conflicts() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        yu_fixture(&conn);
        // Deleted vs modified: target deletes A, source retitles it.
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let base_commit = commit_index_entries(&mut conn, &index_id, "main", "t", "base",
            &[yu_entry("a1", "A"), yu_entry("b1", "B")]).unwrap();
        create_index_branch(&conn, &index_id, "feature", Some("main")).unwrap();
        let stored = read_index_entries(&conn, &base_commit).unwrap();
        commit_index_entries(&mut conn, &index_id, "main", "t", "delete A",
            &[stored[1].clone()]).unwrap();
        commit_index_entries(&mut conn, &index_id, "feature", "t", "retitle A",
            &[yu_retitle(&stored[0], "A2"), stored[1].clone()]).unwrap();
        let plan = plan_index_branch_merge(&conn, &index_id, "main", "feature").unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].kind, IndexMergeConflictKind::DeletedVsModified);
        let outcome = merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "",
            &[IndexMergeResolution {
                entry_id: plan.conflicts[0].entry_id.clone(),
                choice: IndexMergeChoice::Target,
            }]).unwrap();
        let entries = read_index_entries(&conn, &outcome.commit_id.unwrap()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(yu_caption(&entries[0]), "B");

        // Order vs order: both branches moved B to different
        // neighbours; the source placement wins by ruling.
        let index2 = create_index(&mut conn, "Idx2").unwrap();
        let base2 = commit_index_entries(&mut conn, &index2, "main", "t", "base",
            &[yu_entry("a1", "A"), yu_entry("b1", "B"), yu_entry("c1", "C")]).unwrap();
        create_index_branch(&conn, &index2, "feature", Some("main")).unwrap();
        let stored2 = read_index_entries(&conn, &base2).unwrap();
        commit_index_entries(&mut conn, &index2, "main", "t", "main order",
            &[stored2[1].clone(), stored2[0].clone(), stored2[2].clone()]).unwrap();
        commit_index_entries(&mut conn, &index2, "feature", "t", "feature order",
            &[stored2[0].clone(), stored2[2].clone(), stored2[1].clone()]).unwrap();
        let plan2 = plan_index_branch_merge(&conn, &index2, "main", "feature").unwrap();
        assert_eq!(plan2.conflicts.len(), 1, "conflicts: {:?}", plan2.conflicts);
        assert_eq!(plan2.conflicts[0].kind, IndexMergeConflictKind::OrderBoth);
        assert_eq!(plan2.conflicts[0].entry_id, yu_entry_id(&stored2[1]));
        let outcome2 = merge_index_branches(&mut conn, &index2, "main", "feature", "t", "",
            &[IndexMergeResolution {
                entry_id: plan2.conflicts[0].entry_id.clone(),
                choice: IndexMergeChoice::Source,
            }]).unwrap();
        let entries2 = read_index_entries(&conn, &outcome2.commit_id.unwrap()).unwrap();
        let captions2: Vec<String> = entries2.iter().map(yu_caption).collect();
        assert_eq!(captions2, vec!["A", "C", "B"]);
    }

    #[test]
    fn index_branch_merge_slot_collision_is_a_conflict_not_a_refusal() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        yu_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let base_commit = commit_index_entries(&mut conn, &index_id, "main", "t", "base",
            &[yu_entry("b1", "B")]).unwrap();
        create_index_branch(&conn, &index_id, "feature", Some("main")).unwrap();
        let stored = read_index_entries(&conn, &base_commit).unwrap();
        // Both branches pin module ma's a2 in a NEW entry: one
        // slot, two holders — a conflict, not a dead merge.
        commit_index_entries(&mut conn, &index_id, "main", "t", "pin X",
            &[stored[0].clone(), yu_entry("a2", "X")]).unwrap();
        commit_index_entries(&mut conn, &index_id, "feature", "t", "pin Y",
            &[stored[0].clone(), yu_entry("a2", "Y")]).unwrap();
        let plan = plan_index_branch_merge(&conn, &index_id, "main", "feature").unwrap();
        assert_eq!(plan.conflicts.len(), 1, "conflicts: {:?}", plan.conflicts);
        assert_eq!(plan.conflicts[0].kind, IndexMergeConflictKind::SlotCollision);
        let outcome = merge_index_branches(&mut conn, &index_id, "main", "feature", "t", "",
            &[IndexMergeResolution {
                entry_id: plan.conflicts[0].entry_id.clone(),
                choice: IndexMergeChoice::Target,
            }]).unwrap();
        let entries = read_index_entries(&conn, &outcome.commit_id.unwrap()).unwrap();
        let captions: Vec<String> = entries.iter().map(yu_caption).collect();
        assert_eq!(captions, vec!["B", "X"]);
    }

    #[test]
    fn index_branch_merge_rolls_back_when_the_commit_door_refuses() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        yu_fixture(&conn);
        conn.execute("INSERT INTO module_versions VALUES('d1','ma','draft',NULL,9,9,'')", []).unwrap();
        add_language_group(&conn, "d1", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let base_commit = commit_index_entries(&mut conn, &index_id, "main", "t", "base",
            &[yu_entry("a1", "A")]).unwrap();
        create_index_branch(&conn, &index_id, "bad", Some("main")).unwrap();
        let stored = read_index_entries(&conn, &base_commit).unwrap();
        let a_id = yu_entry_id(&stored[0]);
        // A raw-written source head the commit door would
        // never have accepted: a fixed entry on a draft.
        conn.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES('badc1',?1,'bad',?2,'t','raw',99)",
            params![index_id, base_commit],
        ).unwrap();
        conn.execute(
            "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
             VALUES('badc1',0,'ma','d1','zh','{\"mode\":\"locked\"}',?1)",
            params![format!(r#"{{"entry_id":"{a_id}","caption":"A"}}"#)],
        ).unwrap();
        conn.execute(
            "UPDATE module_index_branches SET head_commit_id='badc1' WHERE index_id=?1 AND name='bad'",
            params![index_id],
        ).unwrap();
        assert!(merge_index_branches(&mut conn, &index_id, "main", "bad", "t", "", &[]).is_err());
        // Nothing landed: the target head and its history
        // stand exactly as before the attempt.
        assert_eq!(
            get_index_branch_head(&conn, &index_id, "main").unwrap().as_deref(),
            Some(base_commit.as_str())
        );
        assert_eq!(list_index_commits(&conn, &index_id, "main").unwrap().len(), 1);
    }

    #[test]
    fn draft_subject_merge_converts_fixed_entries_on_consumed_formal_to_latest() {
        // Ruling 2026-12-06 00:13: a draft subject consuming a formal
        // version must not inherit its fixed entries — they convert to
        // the follow-latest policy in place (same conversion form as
        // the deletion path), keeping the entry's identity.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let subject = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &subject.id,"zh");
        // The three entries under test live in three indexes over
        // the same module (a fixture shape from line O's
        // one-entry-per-module era, kept as-is); the merge
        // conversion scans every branch head, so the behavior under
        // test is unchanged.
        let pinned_index = create_index(&mut conn,"Pinned").unwrap();
        let pinned_initial = commit_index_entries(&mut conn, &pinned_index,"main","tester","initial", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked","lock":"keep"}"#.into(), entry_json:r#"{"caption":"pinned"}"#.into()},
        ]).unwrap();
        let floating_index = create_index(&mut conn,"Floating").unwrap();
        commit_index_entries(&mut conn, &floating_index,"main","tester","initial", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"latest"}"#.into(), entry_json:r#"{"caption":"floating"}"#.into()},
        ]).unwrap();
        let untouched_index = create_index(&mut conn,"Untouched").unwrap();
        commit_index_entries(&mut conn, &untouched_index,"main","tester","initial", &[
            ModuleIndexEntry {version_id:"f2".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:r#"{"caption":"untouched"}"#.into()},
        ]).unwrap();

        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: subject.id.clone(),
            consumed_version_ids: vec!["f1".to_string()],
        }).unwrap();

        let head = get_index_branch_head(&conn, &pinned_index,"main").unwrap().unwrap();
        assert_ne!(head, pinned_initial);
        let entries = read_index_entries(&conn, &head).unwrap();
        // Converted in place: same module, stored version_id and
        // payload; only the policy changed to follow-latest.
        assert_eq!(entries[0].version_id,"f1");
        assert_eq!(entries[0].policy_json,r#"{"mode":"latest"}"#);
        let payload: serde_json::Value=serde_json::from_str(&entries[0].entry_json).unwrap();
        assert_eq!(payload["version_id"],"f1");
        assert_eq!(payload["caption"],"pinned");
        // Resolved reads follow the module's latest remaining formal
        // version (f2) for the converted entry — never the draft
        // subject.
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        assert_eq!(resolved[0].version_id,"f2");
        // The pre-existing latest entry keeps its policy and also
        // resolves to f2.
        let floating_head = get_index_branch_head(&conn, &floating_index,"main").unwrap().unwrap();
        let floating = read_index_entries(&conn, &floating_head).unwrap();
        assert_eq!(floating[0].policy_json,r#"{"mode":"latest"}"#);
        let floating_resolved = read_index_entries_resolved(&conn, &floating_head).unwrap();
        assert_eq!(floating_resolved[0].version_id,"f2");
        // The unrelated pin on the surviving formal version is
        // untouched and resolves to f2 by ID.
        let untouched_head = get_index_branch_head(&conn, &untouched_index,"main").unwrap().unwrap();
        let untouched = read_index_entries(&conn, &untouched_head).unwrap();
        assert_eq!(untouched[0].version_id,"f2");
        assert_eq!(untouched[0].policy_json,r#"{"mode":"locked"}"#);
        let untouched_resolved = read_index_entries_resolved(&conn, &untouched_head).unwrap();
        assert_eq!(untouched_resolved[0].version_id,"f2");
        // History is never rewritten: the original commit still stores
        // the locked pin on f1.
        let history = read_index_entries(&conn, &pinned_initial).unwrap();
        assert_eq!(history[0].version_id,"f1");
        assert_eq!(history[0].policy_json,r#"{"mode":"locked","lock":"keep"}"#);
        assert_eq!(resolve_version_id(&conn,"f1").unwrap(), subject.id);
    }

    #[test]
    fn formal_subject_merge_migrates_fixed_entries_on_consumed_formal() {
        // Regression for the split: only a draft subject converts. A
        // formal subject keeps the established behavior — fixed entries
        // migrate to the subject with their policy untouched.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        commit_index_entries(&mut conn, &index_id,"main","tester","initial", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked","lock":"keep"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();

        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id:"f2".to_string(),
            consumed_version_ids: vec!["f1".to_string()],
        }).unwrap();

        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        let entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(entries[0].version_id,"f2");
        assert_eq!(entries[0].policy_json,r#"{"mode":"locked","lock":"keep"}"#);
    }

    #[test]
    fn draft_subject_merge_of_a_draft_still_migrates_fixed_entries() {
        // The conversion fires only when a FORMAL version is consumed.
        // A consumed draft never carried the fixed-to-formal guarantee,
        // so its entries migrate to the subject exactly as before.
        // Such a pin is pre-existing stock only: commit-time validation
        // (line O) refuses to create fixed entries on drafts, so the
        // stock rows are inserted directly, exactly as an old commit
        // would have stored them.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        let subject = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let source = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &source.id,"zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        conn.execute("INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms) VALUES('stock-commit',?1,'main',NULL,'tester','initial',1)", rusqlite::params![index_id]).unwrap();
        let stock_payload = format!("{{\"module_id\":\"m\",\"version_id\":\"{}\",\"language\":\"zh\",\"entry_id\":\"ie-stock\"}}", source.id);
        conn.execute("INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json) VALUES('stock-commit',0,'m',?1,'zh','{\"mode\":\"locked\"}',?2)", rusqlite::params![source.id, stock_payload]).unwrap();
        conn.execute("UPDATE module_index_branches SET head_commit_id='stock-commit' WHERE index_id=?1 AND name='main'", rusqlite::params![index_id]).unwrap();

        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: subject.id.clone(),
            consumed_version_ids: vec![source.id.clone()],
        }).unwrap();

        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        let entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(entries[0].version_id, subject.id);
        assert_eq!(entries[0].policy_json,r#"{"mode":"locked"}"#);
    }

    #[test]
    fn failed_merge_rolls_back_fixed_entry_conversion() {
        // The conversion lives inside the merge transaction: an
        // injected failure after the re-anchor must roll the new head
        // commit, the policy change and the consumption back together.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let subject = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &subject.id,"zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let initial = commit_index_entries(&mut conn, &index_id,"main","tester","initial", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();
        conn.execute(
            "CREATE TRIGGER reject_f1_consumption BEFORE INSERT ON module_version_consumptions
             WHEN NEW.version_id='f1' BEGIN SELECT RAISE(ABORT,'injected merge failure'); END", []
        ).unwrap();

        let result = merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: subject.id.clone(),
            consumed_version_ids: vec!["f1".to_string()],
        });
        assert!(result.is_err());
        assert_eq!(get_index_branch_head(&conn, &index_id,"main").unwrap().as_deref(), Some(initial.as_str()));
        let entries = read_index_entries(&conn, &initial).unwrap();
        assert_eq!(entries[0].policy_json,r#"{"mode":"locked"}"#);
        assert_eq!(resolve_version_id(&conn,"f1").unwrap(),"f1");
        assert_eq!(list_index_commits(&conn, &index_id,"main").unwrap().len(), 1);
    }

    #[test]
    fn latest_entries_are_unaffected_by_every_merge_combination() {
        for (case, subject_formal, source_formal) in [
            ("draft-draft", false, false),
            ("draft-formal", false, true),
            ("formal-draft", true, false),
            ("formal-formal", true, true),
        ] {
            let mut conn = Connection::open_in_memory().unwrap();
            install(&conn).unwrap();
            conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
            // A standing formal version keeps the module stocked and
            // anchors latest resolution whenever the subject is a draft.
            insert_formal_version(&conn,"m","anchor","9.0.0", 1, 0);
            add_language_group(&conn,"anchor","zh");
            let subject_draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
            let subject = if subject_formal {
                formalize_version(&mut conn, &subject_draft.id, Increment::Patch).unwrap().id
            } else { subject_draft.id.clone() };
            let source_draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
            add_language_group(&conn, &source_draft.id,"zh");
            let source = if source_formal {
                formalize_version(&mut conn, &source_draft.id, Increment::Patch).unwrap().id
            } else { source_draft.id.clone() };
            let index_id = create_index(&mut conn,"Idx").unwrap();
            commit_index_entries(&mut conn, &index_id,"main","tester","initial", &[
                ModuleIndexEntry {version_id: source.clone(), language:"zh".into(), policy_json:r#"{"mode":"latest"}"#.into(), entry_json:"{}".into()},
            ]).unwrap();

            merge_versions(&mut conn, &VersionMergeRequest {
                subject_version_id: subject.clone(),
                consumed_version_ids: vec![source.clone()],
            }).unwrap();

            let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
            let entries = read_index_entries(&conn, &head).unwrap();
            assert_eq!(entries[0].policy_json,r#"{"mode":"latest"}"#,"{case}");
            // A follow-latest entry always lands on the module's newest
            // active formal version carrying its language: the formal
            // subject when there is one, otherwise the standing anchor.
            let expected = if subject_formal { subject.as_str() } else { "anchor" };
            let resolved = read_index_entries_resolved(&conn, &head).unwrap();
            assert_eq!(resolved[0].version_id, expected,"{case}");
        }
    }


    #[test]
    fn all_draft_and_formal_merge_combinations_follow_the_subject() {
        for (case, subject_kind, source_kind) in [
            ("draft-draft", VersionKind::Draft, VersionKind::Draft),
            ("draft-formal", VersionKind::Draft, VersionKind::Formal),
            ("formal-draft", VersionKind::Formal, VersionKind::Draft),
            ("formal-formal", VersionKind::Formal, VersionKind::Formal),
        ] {
            let mut conn = Connection::open_in_memory().unwrap();
            install(&conn).unwrap();
            conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
            let subject_draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
            let subject = if subject_kind == VersionKind::Formal {
                formalize_version(&mut conn, &subject_draft.id, Increment::Patch).unwrap().id
            } else { subject_draft.id };
            let source_draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
            let source = if source_kind == VersionKind::Formal {
                formalize_version(&mut conn, &source_draft.id, Increment::Patch).unwrap().id
            } else { source_draft.id };
            if case=="draft-formal" {
                // Invariant guard (ruling 2026-12-05 23:41): a draft
                // subject must not consume the module's ONLY active
                // formal version. Keep a second formal alive so this
                // case still exercises the draft-formal combination.
                let extra = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
                formalize_version(&mut conn, &extra.id, Increment::Patch).unwrap();
            }
            let subject_number = get_version(&conn, &subject).unwrap().unwrap().number;
            merge_versions(&mut conn, &VersionMergeRequest {
                subject_version_id: subject.clone(),
                consumed_version_ids: vec![source.clone()],
            }).unwrap();
            let result = get_version(&conn, &subject).unwrap().unwrap();
            assert_eq!(result.kind, subject_kind,"{case}");
            assert_eq!(result.number, subject_number,"{case}");
            assert_eq!(resolve_version_id(&conn, &source).unwrap(), subject,"{case}");
            assert_eq!(list_versions(&conn,"m").unwrap().len(), if case=="draft-formal" {2} else {1},"{case}");
        }
    }

    #[test]
    fn trashing_the_last_active_formal_version_is_rejected() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","only-formal","1.0.0", 1, 0);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();

        // The bin does not count as active stock: the module's only
        // active formal version cannot be deleted at all.
        assert!(delete_version(&mut conn,"only-formal").is_err());
        assert!(get_version(&conn,"only-formal").unwrap().unwrap().trashed_ms.is_none());

        // Drafts are not protected by the formal-version invariant.
        delete_version(&mut conn, &draft.id).unwrap();
        assert!(get_version(&conn, &draft.id).unwrap().unwrap().trashed_ms.is_some());
        // A version already in the bin cannot be deleted again.
        assert!(delete_version(&mut conn, &draft.id).is_err());
    }

    #[test]
    fn draft_subject_merge_cannot_consume_the_modules_only_formal() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","only-formal","1.0.0", 1, 0);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();

        // Subject type rules would make the result a draft, leaving the
        // module with zero active formal versions: rejected outright.
        let result = merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: draft.id.clone(),
            consumed_version_ids: vec!["only-formal".to_string()],
        });
        assert!(result.is_err());
        assert!(get_version(&conn,"only-formal").unwrap().unwrap().trashed_ms.is_none());
        assert_eq!(resolve_version_id(&conn,"only-formal").unwrap(),"only-formal");

        // With a second active formal present, the same combination is
        // allowed and the module stays stocked.
        insert_formal_version(&conn,"m","second-formal","2.0.0", 2, 1);
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: draft.id.clone(),
            consumed_version_ids: vec!["only-formal".to_string()],
        }).unwrap();
        assert_eq!(resolve_version_id(&conn,"only-formal").unwrap(), draft.id);
    }

    #[test]
    fn trashing_converts_fixed_head_entries_to_latest_and_keeps_history_storage() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:r#"{"id":"entry-1"}"#.into()},
        ]).unwrap();
        let first_entry = read_index_entries(&conn, &first).unwrap()[0].clone();

        delete_version(&mut conn,"f1").unwrap();

        // Ruling 2026-12-06 00:11: the branch head moved to a new
        // system commit where the entry converted to follow-latest.
        // Its stored version ID and its payload (entry ID included)
        // are unchanged - the stored ID is no longer the resolution
        // basis, and the entry ID survives the policy change.
        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        assert_ne!(head, first);
        let head_entry = read_index_entries(&conn, &head).unwrap()[0].clone();
        assert_eq!(head_entry.version_id,"f1");
        assert_eq!(head_entry.policy_json,r#"{"mode":"latest"}"#);
        assert_eq!(head_entry.entry_json, first_entry.entry_json);
        // Resolution follows the module's latest active formal version
        // (A-line global-latest resolution; the per-language rework is
        // line A2 and has not landed yet).
        assert_eq!(read_index_entries_resolved(&conn, &head).unwrap()[0].version_id,"f2");
        let head_commit = get_index_commit(&conn, &head).unwrap().unwrap();
        assert_eq!(head_commit.parent_commit_id.as_deref(), Some(first.as_str()));
        assert_eq!(head_commit.author,"system");
        assert!(head_commit.message.contains("trigger=version_trashed"),"{}", head_commit.message);
        // The original commit's stored entries are never rewritten:
        // conversion happens in the live head only.
        let original = read_index_entries(&conn, &first).unwrap()[0].clone();
        assert_eq!(original.version_id,"f1");
        assert_eq!(original.policy_json,r#"{"mode":"locked"}"#);
        assert_eq!(list_index_commits(&conn, &index_id,"main").unwrap().len(), 2);
    }

    #[test]
    fn trashing_a_module_takes_all_its_versions_and_restores_only_its_batch() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1),('o','O','',2)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        insert_formal_version(&conn,"o","of1","1.0.0", 1, 0);
        add_language_group(&conn,"of1","zh");
        append_page(&mut conn,"f1","zh","hash-a","A","").unwrap();
        let index_id = create_index(&mut conn,"Idx").unwrap();
        commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:r#"{"id":"entry-m"}"#.into()},
            ModuleIndexEntry {version_id:"of1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:r#"{"id":"entry-o"}"#.into()},
        ]).unwrap();

        // f2 goes into the bin on its own first: it is not part
        // of the batch the module move is about to stamp.
        delete_version(&mut conn,"f2").unwrap();

        delete_module(&mut conn,"m").unwrap();
        // The last-formal-version invariant does not apply to a
        // whole-module move: f1 was the module's only remaining
        // active formal version and it went in with the module.
        assert!(is_module_trashed(&conn,"m").unwrap());
        assert!(list_modules(&conn).unwrap().iter().all(|module| module.id!="m"));
        assert!(list_modules(&conn).unwrap().iter().any(|module| module.id=="o"));
        let trashed_modules = list_trashed_modules(&conn).unwrap();
        assert_eq!(trashed_modules.len(), 1);
        assert_eq!(trashed_modules[0].module.id,"m");
        assert!(list_versions(&conn,"m").unwrap().is_empty());
        let binned: Vec<String> = list_trashed_versions(&conn,"m").unwrap().iter().map(|v| v.id.clone()).collect();
        assert!(binned.contains(&"f1".to_string()));
        assert!(binned.contains(&"f2".to_string()));
        assert!(binned.contains(&draft.id));
        // A module already in the bin cannot be trashed again.
        assert!(delete_module(&mut conn,"m").is_err());

        // The fixed head entry pointing at f1 converted to
        // follow-latest in the same transaction; resolution now
        // finds no active formal version in the module, so the
        // unified chain leaves the entry on its stored identity
        // with nothing live behind it, while the other module's
        // entry resolves untouched.
        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        let head_entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(head_entries[0].policy_json,r#"{"mode":"latest"}"#);
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        assert_eq!(resolved[0].version_id,"f1");
        assert!(get_resolved_version(&conn,"f1").unwrap().is_none());
        assert_eq!(resolved[1].version_id,"of1");

        let outcome = restore_module(&mut conn,"m").unwrap();
        assert_eq!(outcome.module.id,"m");
        // Exactly the module batch came back: f1 and the draft.
        // f2 was binned individually beforehand and stays in.
        let restored: Vec<String> = outcome.versions.iter().map(|o| o.version.id.clone()).collect();
        assert!(restored.contains(&"f1".to_string()));
        assert!(restored.contains(&draft.id));
        assert!(!restored.contains(&"f2".to_string()));
        assert!(!is_module_trashed(&conn,"m").unwrap());
        assert!(list_modules(&conn).unwrap().iter().any(|module| module.id=="m"));
        assert!(get_version(&conn,"f1").unwrap().unwrap().trashed_ms.is_none());
        assert_eq!(get_version(&conn,"f1").unwrap().unwrap().number.as_deref(), Some("1.0.0"));
        assert!(get_version(&conn,"f2").unwrap().unwrap().trashed_ms.is_some());
        // A module that is not in the bin cannot be restored.
        assert!(restore_module(&mut conn,"m").is_err());
    }

    #[test]
    fn purging_a_trashed_module_destroys_it_and_collects_only_orphaned_pages() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1),('o','O','',2)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        insert_formal_version(&conn,"o","of1","1.0.0", 1, 0);
        add_language_group(&conn,"of1","zh");
        let own_page = append_page(&mut conn,"f1","zh","hash-own","Own","").unwrap();
        let shared_page = append_page(&mut conn,"f1","zh","hash-shared","Shared","").unwrap();
        // The other module's version references the same page
        // entity: a shared entity is not the purge's to collect.
        conn.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
             VALUES('pref-shared','of1-zh-group',?1,0,1,'manual')",
            params![shared_page.id],
        ).unwrap();

        // A module that is not in the bin cannot be purged.
        assert!(purge_module(&mut conn,"m").is_err());

        delete_module(&mut conn,"m").unwrap();
        purge_module(&mut conn,"m").unwrap();
        assert!(get_module(&conn,"m").unwrap().is_none());
        assert!(get_version(&conn,"f1").unwrap().is_none());
        assert!(get_version(&conn,&draft.id).unwrap().is_none());
        assert!(list_trashed_modules(&conn).unwrap().is_empty());
        let page_exists = |conn: &Connection, page_id: &str| -> bool {
            conn.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)", params![page_id], |r| r.get::<_, bool>(0)).unwrap()
        };
        assert!(!page_exists(&conn, &own_page.id));
        assert!(page_exists(&conn, &shared_page.id));
        // The other module is untouched.
        assert!(get_version(&conn,"of1").unwrap().is_some());
        // A purged module is gone for every module operation.
        assert!(purge_module(&mut conn,"m").is_err());
        assert!(restore_module(&mut conn,"m").is_err());
        assert!(delete_module(&mut conn,"m").is_err());
    }

    #[test]
    fn purging_a_module_refuses_while_it_holds_an_active_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        delete_module(&mut conn,"m").unwrap();
        // The draft comes back out of the bin on its own while
        // the module stays in: the purge must refuse rather
        // than destroy live stock silently.
        restore_version(&mut conn, &draft.id).unwrap();
        assert!(purge_module(&mut conn,"m").is_err());
        delete_version(&mut conn, &draft.id).unwrap();
        purge_module(&mut conn,"m").unwrap();
        assert!(get_module(&conn,"m").unwrap().is_none());
    }

    #[test]
    fn building_modules_from_refs_per_page_follows_source_kind() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let source = create_module(&conn, "源模块", "").unwrap();
        let formal = create_version(&conn, &source.id, VersionKind::Draft, None).unwrap();
        let p1 = append_page(&mut conn, &formal.id, "zh", "h1", "第一页", "").unwrap();
        let p2 = append_page(&mut conn, &formal.id, "zh", "h2", "第二页", "").unwrap();
        formalize_version(&mut conn, &formal.id, Increment::Minor).unwrap();
        let draft = create_version(&conn, &source.id, VersionKind::Draft, None).unwrap();
        let p3 = append_page(&mut conn, &draft.id, "en", "h3", "Third", "").unwrap();

        let refs = vec![
            p1.reference_id.clone(),
            p2.reference_id.clone(),
            p3.reference_id.clone(),
        ];
        let outcome =
            create_modules_from_refs(&mut conn, &refs, RefsModuleMode::PerPage, "", "").unwrap();
        assert_eq!(outcome.modules.len(), 3);
        // Names follow the pages; kinds follow the sources.
        assert_eq!(outcome.modules[0].module.name, "第一页");
        assert_eq!(outcome.modules[0].version.kind, VersionKind::Formal);
        assert_eq!(outcome.modules[0].version.number.as_deref(), Some("1.0.0"));
        assert_eq!(outcome.modules[2].module.name, "Third");
        assert_eq!(outcome.modules[2].version.kind, VersionKind::Draft);
        assert!(outcome.modules[2].version.number.is_none());
        // Each built module holds exactly one reference, to
        // the SAME page entity, in the source language.
        let built_pages = list_pages(&conn, &outcome.modules[0].version.id, "zh").unwrap();
        assert_eq!(built_pages.len(), 1);
        assert_eq!(built_pages[0].id, p1.id);
        assert_eq!(built_pages[0].reference_count, 2);
        let built_en = list_pages(&conn, &outcome.modules[2].version.id, "en").unwrap();
        assert_eq!(built_en.len(), 1);
        assert_eq!(built_en[0].id, p3.id);
        // The source module is untouched.
        assert_eq!(list_pages(&conn, &formal.id, "zh").unwrap().len(), 2);
        assert_eq!(list_versions(&conn, &source.id).unwrap().len(), 2);

        // A bad reference fails the whole build atomically:
        // no half-built modules are left behind.
        let before = list_modules(&conn).unwrap().len();
        let bad = vec![p1.reference_id.clone(), "pref-missing".to_string()];
        assert!(
            create_modules_from_refs(&mut conn, &bad, RefsModuleMode::PerPage, "", "",).is_err()
        );
        assert_eq!(list_modules(&conn).unwrap().len(), before);
    }

    #[test]
    fn building_a_module_from_refs_as_a_group_keeps_each_source_language() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let source = create_module(&conn, "源模块", "").unwrap();
        let formal = create_version(&conn, &source.id, VersionKind::Draft, None).unwrap();
        let pz = append_page(&mut conn, &formal.id, "zh", "hz", "中文页", "").unwrap();
        formalize_version(&mut conn, &formal.id, Increment::Minor).unwrap();
        let draft = create_version(&conn, &source.id, VersionKind::Draft, None).unwrap();
        let pe = append_page(&mut conn, &draft.id, "en", "he", "English page", "").unwrap();

        // Mixed kinds across the selection: the group build
        // is a draft (all-or-nothing formality).
        let outcome = create_modules_from_refs(
            &mut conn,
            &[pz.reference_id.clone(), pe.reference_id.clone()],
            RefsModuleMode::Group,
            "",
            "",
        )
        .unwrap();
        assert_eq!(outcome.modules.len(), 1);
        let built = &outcome.modules[0];
        assert_eq!(built.version.kind, VersionKind::Draft);
        let zh = list_pages(&conn, &built.version.id, "zh").unwrap();
        let en = list_pages(&conn, &built.version.id, "en").unwrap();
        assert_eq!(zh.len(), 1);
        assert_eq!(zh[0].id, pz.id);
        assert_eq!(en.len(), 1);
        assert_eq!(en[0].id, pe.id);

        // All-formal sources build a formal group module.
        let outcome = create_modules_from_refs(
            &mut conn,
            &[pz.reference_id.clone()],
            RefsModuleMode::Group,
            "",
            "",
        )
        .unwrap();
        assert_eq!(outcome.modules[0].version.kind, VersionKind::Formal);
        assert_eq!(outcome.modules[0].version.number.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn combining_modules_builds_a_new_module_and_keeps_the_sources() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let m1 = create_module(&conn, "甲", "").unwrap();
        let v1 = create_version(&conn, &m1.id, VersionKind::Draft, None).unwrap();
        append_page(&mut conn, &v1.id, "zh", "a1", "甲一", "").unwrap();
        append_page(&mut conn, &v1.id, "zh", "a2", "甲二", "").unwrap();
        append_page(&mut conn, &v1.id, "en", "a3", "A3", "").unwrap();
        formalize_version(&mut conn, &v1.id, Increment::Minor).unwrap();
        let m2 = create_module(&conn, "乙", "").unwrap();
        let v2 = create_version(&conn, &m2.id, VersionKind::Draft, None).unwrap();
        append_page(&mut conn, &v2.id, "zh", "b1", "乙一", "").unwrap();

        // One source's seat is a draft: the combination is a
        // draft, named with the original's formula, and the
        // seat versions' groups replay in caller order.
        let outcome = combine_modules_into_new(&mut conn, &[m1.id.clone(), m2.id.clone()]).unwrap();
        assert_eq!(outcome.module.name, "甲 等 2 个模块组合");
        assert_eq!(outcome.version.kind, VersionKind::Draft);
        let zh = list_pages(&conn, &outcome.version.id, "zh").unwrap();
        assert_eq!(
            zh.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
            vec!["甲一", "甲二", "乙一"]
        );
        assert_eq!(
            list_pages(&conn, &outcome.version.id, "en").unwrap().len(),
            1
        );
        // Sources survive untouched — the opposite of a merge.
        assert_eq!(list_versions(&conn, &m1.id).unwrap().len(), 1);
        assert_eq!(list_versions(&conn, &m2.id).unwrap().len(), 1);
        assert!(get_module(&conn, &m1.id).unwrap().is_some());
        assert!(get_module(&conn, &m2.id).unwrap().is_some());

        // All-formal sources combine into a formal 1.0.0.
        let m3 = create_module(&conn, "丙", "").unwrap();
        let v3 = create_version(&conn, &m3.id, VersionKind::Draft, None).unwrap();
        append_page(&mut conn, &v3.id, "zh", "c1", "丙一", "").unwrap();
        formalize_version(&mut conn, &v3.id, Increment::Minor).unwrap();
        let outcome = combine_modules_into_new(&mut conn, &[m1.id.clone(), m3.id.clone()]).unwrap();
        assert_eq!(outcome.version.kind, VersionKind::Formal);
        assert_eq!(outcome.version.number.as_deref(), Some("1.0.0"));

        // Fewer than two sources, and a trashed source, are
        // refused whole.
        assert!(combine_modules_into_new(&mut conn, &[m1.id.clone()]).is_err());
        delete_module(&mut conn, &m2.id).unwrap();
        assert!(combine_modules_into_new(&mut conn, &[m1.id.clone(), m2.id.clone()]).is_err());
    }

    #[test]
    fn history_resolution_falls_through_a_trashed_version_to_latest() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();

        delete_version(&mut conn,"f1").unwrap();
        // The stored history still says f1, but f1 sits in the bin and
        // counts as gone: resolution lands on the latest active formal.
        assert_eq!(read_index_entries(&conn, &first).unwrap()[0].version_id,"f1");
        assert_eq!(read_index_entries_resolved(&conn, &first).unwrap()[0].version_id,"f2");

        // Restoring f1 does not pull the converted live head back:
        // the entry stays follow-latest with its stored version ID
        // intact, and resolution keeps landing on the latest formal.
        restore_version(&mut conn,"f1").unwrap();
        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        let head_entry = read_index_entries(&conn, &head).unwrap()[0].clone();
        assert_eq!(head_entry.version_id,"f1");
        assert_eq!(head_entry.policy_json,r#"{"mode":"latest"}"#);
        assert_eq!(read_index_entries_resolved(&conn, &head).unwrap()[0].version_id,"f2");
    }

    #[test]
    fn trashing_converts_only_fixed_entries_pointing_at_the_trashed_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        // Fixture adjusted for the one-module-per-index rule (line O):
        // the three entries now belong to three different modules; the
        // behavior under test — only the fixed entry pointing at the
        // trashed version converts — is unchanged. Module m1 keeps a
        // second formal (f1b) so f1 may be trashed at all.
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m1','M1','',1),('m2','M2','',2),('m3','M3','',3)", []).unwrap();
        insert_formal_version(&conn,"m1","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m1","f1b","1.1.0", 2, 1);
        insert_formal_version(&conn,"m2","f2","2.0.0", 3, 2);
        add_language_group(&conn,"f2","zh");
        insert_formal_version(&conn,"m3","f3","3.0.0", 4, 3);
        add_language_group(&conn,"f3","zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:"{}".into()},
            ModuleIndexEntry {version_id:"f2".into(), language:"zh".into(), policy_json:r#"{"mode":"locked","lock":"keep"}"#.into(), entry_json:"{}".into()},
            ModuleIndexEntry {version_id:"f3".into(), language:"zh".into(), policy_json:r#"{"mode":"latest"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();

        delete_version(&mut conn,"f1").unwrap();

        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        assert_ne!(head, first);
        let entries = read_index_entries(&conn, &head).unwrap();
        // Only the fixed entry pointing at the trashed version converted.
        assert_eq!(entries[0].policy_json,r#"{"mode":"latest"}"#);
        assert_eq!(entries[0].version_id,"f1");
        // The fixed entry for the surviving version is untouched.
        assert_eq!(entries[1].policy_json,r#"{"mode":"locked","lock":"keep"}"#);
        assert_eq!(entries[1].version_id,"f2");
        // An already-latest entry is copied byte for byte.
        assert_eq!(entries[2].policy_json,r#"{"mode":"latest"}"#);
        assert_eq!(entries[2].version_id,"f3");
        assert_eq!(entries[2].entry_json, read_index_entries(&conn, &first).unwrap()[2].entry_json);
    }

    #[test]
    fn trashing_without_fixed_pointers_leaves_branch_heads_untouched() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f2".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();

        // Nothing in the head points at f1 or at the draft: trashing
        // them creates no conversion commit at all.
        delete_version(&mut conn,"f1").unwrap();
        delete_version(&mut conn, &draft.id).unwrap();
        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        assert_eq!(head, first);
        assert_eq!(list_index_commits(&conn, &index_id,"main").unwrap().len(), 1);
    }

    #[test]
    fn history_resolution_falls_through_a_trashed_chain_end_to_latest() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f1","1.0.0", 1, 0);
        add_language_group(&conn,"f1","zh");
        insert_formal_version(&conn,"m","f2","2.0.0", 2, 1);
        add_language_group(&conn,"f2","zh");
        insert_formal_version(&conn,"m","f3","3.0.0", 3, 2);
        add_language_group(&conn,"f3","zh");
        let index_id = create_index(&mut conn,"Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id,"main","tester","c1", &[
            ModuleIndexEntry {version_id:"f1".into(), language:"zh".into(), policy_json:r#"{"mode":"locked"}"#.into(), entry_json:"{}".into()},
        ]).unwrap();
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id:"f2".into(),
            consumed_version_ids: vec!["f1".into()],
        }).unwrap();

        delete_version(&mut conn,"f2").unwrap();
        // Chain f1 -> f2 ends on a trashed version: fall to latest (f3).
        assert_eq!(read_index_entries_resolved(&conn, &first).unwrap()[0].version_id,"f3");
        let head = get_index_branch_head(&conn, &index_id,"main").unwrap().unwrap();
        assert_eq!(read_index_entries_resolved(&conn, &head).unwrap()[0].version_id,"f3");
    }

    #[test]
    fn restore_keeps_free_number_and_renumbers_on_collision() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f-old","1.0.0", 1, 0);
        insert_formal_version(&conn,"m","f-keep","2.0.0", 2, 1);

        delete_version(&mut conn,"f-old").unwrap();
        let outcome = restore_version(&mut conn,"f-old").unwrap();
        assert!(!outcome.renumbered);
        assert_eq!(outcome.original_number.as_deref(), Some("1.0.0"));
        assert_eq!(outcome.version.number.as_deref(), Some("1.0.0"));
        assert!(outcome.version.trashed_ms.is_none());

        // Trash it again; while it sits in the bin another formal takes
        // the released 1.0.0 (the uniqueness guard ignores trashed rows).
        delete_version(&mut conn,"f-old").unwrap();
        insert_formal_version(&conn,"m","f-new","1.0.0", 3, 2);
        let outcome = restore_version(&mut conn,"f-old").unwrap();
        assert!(outcome.renumbered);
        assert_eq!(outcome.original_number.as_deref(), Some("1.0.0"));
        // Fresh number: greatest active formal (2.0.0) + smallest bump.
        assert_eq!(outcome.version.number.as_deref(), Some("2.0.1"));
        assert_eq!(latest_active_formal_version(&conn,"m").unwrap().unwrap().id,"f-old");
    }

    #[test]
    fn trashed_formal_number_is_released_for_reuse() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn,"m","f-big","9.9.9", 1, 0);
        insert_formal_version(&conn,"m","f-small","1.0.0", 2, 1);
        delete_version(&mut conn,"f-big").unwrap();

        // Number generation ignores the trashed 9.9.9: formalization
        // continues from the greatest ACTIVE formal number.
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let formal = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
        assert_eq!(formal.number.as_deref(), Some("1.0.1"));

        // The uniqueness guard ignores the trashed row as well.
        insert_formal_version(&conn,"m","f-reuse","9.9.9", 5, 4);
        assert_eq!(get_version(&conn,"f-reuse").unwrap().unwrap().number.as_deref(), Some("9.9.9"));
    }

    #[test]
    fn purge_collects_entities_only_after_the_last_reference_anywhere() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let v1 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn,"m", VersionKind::Draft, None).unwrap();
        let page = append_page(&mut conn, &v1.id,"zh","hash","T","").unwrap();
        reference_page(&mut conn, &v2.id,"zh", &page.id).unwrap();
        let page_exists = |c: &Connection| -> bool {
            c.query_row("SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)", params![page.id], |r| r.get(0)).unwrap()
        };

        // Purge is only possible from the recycle bin.
        assert!(purge_version(&mut conn, &v1.id).is_err());
        delete_version(&mut conn, &v1.id).unwrap();
        delete_version(&mut conn, &v2.id).unwrap();
        purge_version(&mut conn, &v1.id).unwrap();
        assert!(get_version(&conn, &v1.id).unwrap().is_none());
        // v2 is in the bin but still references the page: no GC yet,
        // because trash references count toward the entity's lifetime.
        assert!(page_exists(&conn));
        // Purging the last referencing version runs purge's distinct
        // storage-layer reclamation step (spec §2.6): only now is the
        // entity collected. Reference deletion alone never does this.
        purge_version(&mut conn, &v2.id).unwrap();
        assert!(!page_exists(&conn));
    }

    #[test]
    fn draft_trash_restore_and_purge_cycle_is_unrestricted() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        let draft = create_version(&conn,"m", VersionKind::Draft, None).unwrap();

        delete_version(&mut conn, &draft.id).unwrap();
        assert!(list_versions(&conn,"m").unwrap().is_empty());
        let trashed = list_trashed_versions(&conn,"m").unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].id, draft.id);

        let outcome = restore_version(&mut conn, &draft.id).unwrap();
        assert!(!outcome.renumbered);
        assert_eq!(list_versions(&conn,"m").unwrap().len(), 1);
        assert!(list_trashed_versions(&conn,"m").unwrap().is_empty());

        delete_version(&mut conn, &draft.id).unwrap();
        purge_version(&mut conn, &draft.id).unwrap();
        assert!(get_version(&conn, &draft.id).unwrap().is_none());
    }

    fn insert_formal_version(conn: &Connection, module_id: &str, version_id: &str, number: &str, created_ms: i64, position: i64) {
        conn.execute(
            "INSERT INTO module_versions VALUES(?1,?2,'formal',?3,?4,?5,'')",
            params![version_id, module_id, number, created_ms, position],
        ).unwrap();
    }

    fn add_language_group(conn: &Connection, version_id: &str, language: &str) {
        conn.execute(
            "INSERT INTO module_language_contents VALUES(?1,?2,?3)",
            params![format!("{version_id}-{language}"), version_id, language],
        ).unwrap();
        conn.execute(
            "INSERT INTO module_page_groups VALUES(?1,?2)",
            params![format!("{version_id}-{language}-group"), format!("{version_id}-{language}")],
        ).unwrap();
    }

    #[test]
    fn latest_entries_resolve_to_the_greatest_number_in_their_language() {
        // Renamed under ruling 2026-12-06 00:09: every version here
        // carries only Chinese, so the per-language greatest number
        // and the old global reading coincide. Divergence between
        // languages is covered by
        // `latest_resolution_picks_the_latest_version_per_language`.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "zh");
        insert_formal_version(&conn, "m", "v150", "1.5.0", 3, 2);
        add_language_group(&conn, "v150", "zh");
        // A malformed stored number is skipped, never fatal to resolution.
        insert_formal_version(&conn, "m", "vbad", "not-a-version", 4, 3);
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v200");

        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v100".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "v200");
        let payload: serde_json::Value = serde_json::from_str(&resolved[0].entry_json).unwrap();
        assert_eq!(payload["version_id"], "v200");
        // The stored commit itself is never rewritten.
        assert_eq!(read_index_entries(&conn, &commit).unwrap()[0].version_id, "v100");

        // Consume 2.0.0 into the 1.5.0 subject: the greatest *active* formal
        // number is now 1.5.0, for the current head and the old commit alike.
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "v150".into(),
            consumed_version_ids: vec!["v200".into()],
        }).unwrap();
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v150");
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        assert_eq!(read_index_entries_resolved(&conn, &head).unwrap()[0].version_id, "v150");
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "v150");
        assert_eq!(read_index_entries(&conn, &commit).unwrap()[0].version_id, "v100");
    }

    #[test]
    fn in_use_pin_overrides_the_derived_latest_and_clearing_restores_it() {
        // Line YC (user ruling 2026-12-07 12:37): the pin is
        // a stored state in front of the §15.6 derivation.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "zh");
        insert_formal_version(&conn, "m", "v300", "3.0.0", 3, 2);
        add_language_group(&conn, "v300", "zh");

        // Unpinned: the derivation answers, as before.
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v300");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v300".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "v300");

        // Pinned at 1.0.0: every in-use read follows the pin,
        // the language-free form and the follow-latest entry
        // resolution alike.
        let module = set_module_in_use_pin(&mut conn, "m", "v100").unwrap();
        assert_eq!(module.pinned_in_use_version_id.as_deref(), Some("v100"));
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v100");
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "v100");

        // 保持最新 (clear): the derivation answers again.
        let module = clear_module_in_use_pin(&mut conn, "m").unwrap();
        assert_eq!(module.pinned_in_use_version_id, None);
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v300");
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "v300");
    }

    #[test]
    fn in_use_pin_clears_when_the_pinned_version_is_trashed() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        set_module_in_use_pin(&mut conn, "m", "v100").unwrap();

        // Trashing the pinned version clears the pin in the
        // same transaction; resolution falls back to the
        // greatest remaining formal.
        delete_version(&mut conn, "v100").unwrap();
        assert_eq!(get_module(&conn, "m").unwrap().unwrap().pinned_in_use_version_id, None);
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v200");

        // Restoring the version does NOT pull the pin back.
        restore_version(&mut conn, "v100").unwrap();
        assert_eq!(get_module(&conn, "m").unwrap().unwrap().pinned_in_use_version_id, None);
    }

    #[test]
    fn in_use_pin_follows_a_formal_survivor_and_clears_under_a_draft_subject() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        insert_formal_version(&conn, "m", "v300", "3.0.0", 3, 2);
        set_module_in_use_pin(&mut conn, "m", "v100").unwrap();

        // The formal 2.0.0 subject consumes the pinned
        // 1.0.0: the pin follows the consumption chain onto
        // the survivor — it does NOT fall back to the
        // greatest number (3.0.0) and does NOT clear.
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "v200".into(),
            consumed_version_ids: vec!["v100".into()],
        }).unwrap();
        assert_eq!(
            get_module(&conn, "m").unwrap().unwrap().pinned_in_use_version_id.as_deref(),
            Some("v200")
        );
        assert_eq!(latest_active_formal_version(&conn, "m").unwrap().unwrap().id, "v200");

        // A draft subject consuming the pinned version
        // clears the pin (pin purity, the fixed entries'
        // conversion of the same merge).
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m2','M2','',1)", []).unwrap();
        insert_formal_version(&conn, "m2", "f100", "1.0.0", 1, 0);
        insert_formal_version(&conn, "m2", "f200", "2.0.0", 2, 1);
        let draft = create_version(&conn, "m2", VersionKind::Draft, None).unwrap();
        set_module_in_use_pin(&mut conn, "m2", "f100").unwrap();
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: draft.id.clone(),
            consumed_version_ids: vec!["f100".into()],
        }).unwrap();
        assert_eq!(get_module(&conn, "m2").unwrap().unwrap().pinned_in_use_version_id, None);
        assert_eq!(latest_active_formal_version(&conn, "m2").unwrap().unwrap().id, "f200");
    }

    #[test]
    fn in_use_pin_wins_in_every_language_with_fallback_reporting() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "en100", "1.0.0", 1, 0);
        add_language_group(&conn, "en100", "en");
        insert_formal_version(&conn, "m", "zh200", "2.0.0", 2, 1);
        add_language_group(&conn, "zh200", "zh");
        let base = vec!["zh".to_string(), "en".to_string()];

        // Unpinned, the per-language derivation splits the
        // module across versions (ruling 2026-12-06 00:09).
        let en = latest_active_formal_version_for_language(&conn, "m", "en", &base).unwrap().unwrap();
        assert_eq!(en.version.id, "en100");
        assert!(!en.fell_back);
        let zh = latest_active_formal_version_for_language(&conn, "m", "zh", &base).unwrap().unwrap();
        assert_eq!(zh.version.id, "zh200");
        assert!(!zh.fell_back);

        // Pinned at the English 1.0.0: a Chinese read lands
        // on the pinned version too, reported in the
        // language the pinned version actually carries,
        // with the fallback flag set.
        set_module_in_use_pin(&mut conn, "m", "en100").unwrap();
        let zh = latest_active_formal_version_for_language(&conn, "m", "zh", &base).unwrap().unwrap();
        assert_eq!(zh.version.id, "en100");
        assert_eq!(zh.language, "en");
        assert!(zh.fell_back);
        let en = latest_active_formal_version_for_language(&conn, "m", "en", &base).unwrap().unwrap();
        assert_eq!(en.version.id, "en100");
        assert_eq!(en.language, "en");
        assert!(!en.fell_back);

        // Re-pinned at the Chinese 2.0.0: the mirror image.
        set_module_in_use_pin(&mut conn, "m", "zh200").unwrap();
        let en = latest_active_formal_version_for_language(&conn, "m", "en", &base).unwrap().unwrap();
        assert_eq!(en.version.id, "zh200");
        assert_eq!(en.language, "zh");
        assert!(en.fell_back);
    }

    #[test]
    fn in_use_pin_refuses_drafts_trashed_and_foreign_versions() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('other','O','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        insert_formal_version(&conn, "other", "o100", "1.0.0", 1, 0);
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();

        // A draft can never be pinned (the #31 使用 seat
        // stands greyed on drafts for the same reason).
        assert!(set_module_in_use_pin(&mut conn, "m", &draft.id).is_err());
        // Another module's version is refused.
        assert!(set_module_in_use_pin(&mut conn, "m", "o100").is_err());
        // A trashed version is refused.
        delete_version(&mut conn, "v100").unwrap();
        assert!(set_module_in_use_pin(&mut conn, "m", "v100").is_err());
        // Unknown identities are refused.
        assert!(set_module_in_use_pin(&mut conn, "m", "nope").is_err());
        assert!(set_module_in_use_pin(&mut conn, "nope", "v200").is_err());
        assert!(clear_module_in_use_pin(&mut conn, "nope").is_err());
        // The standing formal pins fine.
        assert!(set_module_in_use_pin(&mut conn, "m", "v200").is_ok());
    }

    #[test]
    fn resolved_reads_follow_consumption_chains_for_fixed_entries() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "va", "1.0.0", 1, 0);
        add_language_group(&conn, "va", "zh");
        insert_formal_version(&conn, "m", "vb", "2.0.0", 2, 1);
        add_language_group(&conn, "vb", "zh");
        insert_formal_version(&conn, "m", "vc", "3.0.0", 3, 2);
        add_language_group(&conn, "vc", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "va".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "vb".into(),
            consumed_version_ids: vec!["va".into()],
        }).unwrap();
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "vc".into(),
            consumed_version_ids: vec!["vb".into()],
        }).unwrap();
        // Two consumption hops: va -> vb -> vc.
        assert_eq!(resolve_version_id(&conn, "va").unwrap(), "vc");
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "vc");
        let payload: serde_json::Value = serde_json::from_str(&resolved[0].entry_json).unwrap();
        assert_eq!(payload["version_id"], "vc");
        assert_eq!(payload["module_id"], "m");
        // Stored history is immutable: the raw read still returns the original ID.
        assert_eq!(read_index_entries(&conn, &commit).unwrap()[0].version_id, "va");
    }

    #[test]
    fn fixed_entries_keep_resolving_by_id_after_a_formal_move_renumbers() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "vx", "1.0.0", 1, 0);
        add_language_group(&conn, "vx", "zh");
        insert_formal_version(&conn, "m", "vy", "2.0.0", 2, 1);
        add_language_group(&conn, "vy", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "vx".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        // A formal move renumbers the version but keeps its stable ID.
        let moved = reorder_versions(&mut conn, "m", "vx",
            &["vy".to_string(), "vx".to_string()], Some(Increment::Patch)).unwrap();
        assert_eq!(moved.id, "vx");
        assert_ne!(moved.number.as_deref(), Some("1.0.0"));
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "vx");
        assert_eq!(
            get_resolved_version(&conn, "vx").unwrap().unwrap().number,
            moved.number,
        );
    }

    #[test]
    fn latest_resolution_picks_the_latest_version_per_language() {
        // Rewritten under ruling 2026-12-06 00:09. The A-line original
        // (`latest_resolution_selects_language_groups_inside_the_resolved_version`)
        // asserted the handover \§8.2 / \§15.6 reading: pick the globally
        // greatest version first, then take language groups from
        // inside it. That reading is superseded — latest is picked
        // per language, so a newer Chinese-only version must not
        // shadow the newest English-carrying version for an English
        // read.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v210", "2.1.0", 1, 0);
        add_language_group(&conn, "v210", "zh");
        add_language_group(&conn, "v210", "en");
        insert_formal_version(&conn, "m", "v300", "3.0.0", 2, 1);
        add_language_group(&conn, "v300", "zh");
        append_page(&mut conn, "v210", "zh", "h-zh-210", "ZH 2.1", "").unwrap();
        append_page(&mut conn, "v210", "en", "h-en-1", "EN 1", "").unwrap();
        append_page(&mut conn, "v210", "en", "h-en-2", "EN 2", "").unwrap();
        append_page(&mut conn, "v300", "zh", "h-zh-300", "ZH 3.0", "").unwrap();

        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v210".into(),
                language: "en".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        // Stored-language read: English latest is 2.1.0, the newest
        // English carrier — not the globally greatest 3.0.0.
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "v210");
        assert_eq!(resolved[0].language, "en");
        // A Chinese read of the same entry lands on 3.0.0 instead:
        // different languages resolve to different versions.
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, Some("zh"), &[]).unwrap();
        assert_eq!(resolved[0].version_id, "v300");
        assert_eq!(resolved[0].language, "zh");
        // The pages served for the English entry come from v210's own
        // English group (two pages), not from the Chinese winner.
        assert_eq!(list_pages(&conn, "v210", "en").unwrap().len(), 2);
        assert_eq!(list_pages(&conn, "v210", "zh").unwrap().len(), 1);
        // Within one already-chosen version, display-language
        // fallback still applies (F-line semantics, unchanged).
        let fallback = resolve_language(&conn, "v210", "fr", &["zh".to_string()]).unwrap().unwrap();
        assert_eq!(fallback.language, "zh");
        assert_eq!(fallback.version_id, "v210");
    }

    #[test]
    fn latest_for_language_falls_back_through_the_base_order() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "ja");

        // Japanese has its own latest and never falls back.
        let direct = latest_active_formal_version_for_language(&conn, "m", "ja", &["zh".to_string(), "ja".to_string()]).unwrap().unwrap();
        assert_eq!(direct.version.id, "v200");
        assert_eq!(direct.language, "ja");
        assert!(!direct.fell_back);

        // English exists in no formal version: the base order
        // decides which language's latest wins, and the resolution
        // reports itself as a fallback.
        let fell = latest_active_formal_version_for_language(&conn, "m", "en", &["zh".to_string(), "ja".to_string()]).unwrap().unwrap();
        assert_eq!(fell.version.id, "v100");
        assert_eq!(fell.language, "zh");
        assert!(fell.fell_back);
        // Reordering the base order retargets the fallback.
        let reordered = latest_active_formal_version_for_language(&conn, "m", "en", &["ja".to_string(), "zh".to_string()]).unwrap().unwrap();
        assert_eq!(reordered.version.id, "v200");
        assert_eq!(reordered.language, "ja");
        assert!(reordered.fell_back);

        // The same walk drives resolved index reads end to end. The
        // entry is stored against a draft carrying English (commit
        // validation requires the stored pair to exist); its latest
        // policy still resolves among formal versions only.
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &draft.id, "en");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: draft.id.clone(),
                language: "en".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, None, &["zh".to_string(), "ja".to_string()]).unwrap();
        assert_eq!(resolved[0].version_id, "v100");
        assert_eq!(resolved[0].language, "zh");
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, None, &["ja".to_string(), "zh".to_string()]).unwrap();
        assert_eq!(resolved[0].version_id, "v200");
        assert_eq!(resolved[0].language, "ja");
    }

    #[test]
    fn stored_language_does_not_steer_resolved_reads_when_a_base_order_exists() {
        // Line L2 / audit G-07: once a requested language or a
        // base order names the read's language, the entry's
        // stored language is not a resolution source.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        add_language_group(&conn, "v100", "ja");
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v100".into(),
                language: "ja".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        // No requested language, base order headed by Chinese:
        // the read resolves the Chinese latest (2.0.0) — the
        // stored Japanese must not steer it to the Japanese
        // carrier (1.0.0).
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, None, &["zh".to_string()]).unwrap();
        assert_eq!(resolved[0].version_id, "v200");
        assert_eq!(resolved[0].language, "zh");
        // An explicit request still wins over the base order.
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, Some("ja"), &["zh".to_string()]).unwrap();
        assert_eq!(resolved[0].version_id, "v100");
        assert_eq!(resolved[0].language, "ja");
    }

    #[test]
    fn fixed_entries_report_the_language_the_presentation_lands_in() {
        // Line L2 / audit G-07: a fixed entry's reported language
        // is the `resolve_language` landing for its pinned version
        // under the requested language — the same report the pin
        // board read gives — not the stored language verbatim.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        add_language_group(&conn, "v100", "en");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v100".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        // Stored Chinese, requested English: the pinned version
        // carries English, so the entry reports English (before
        // line L2 it reported the stored Chinese).
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, Some("en"), &[]).unwrap();
        assert_eq!(resolved[0].version_id, "v100");
        assert_eq!(resolved[0].language, "en");
        // Requested Japanese exists nowhere on the version: the
        // base order lands the report on Chinese, exactly as the
        // pin board read of the same index reports it.
        let resolved = read_index_entries_resolved_for_language(&conn, &commit, Some("ja"), &["zh".to_string()]).unwrap();
        assert_eq!(resolved[0].language, "zh");
        set_index_pins(&mut conn, &index_id, &commit, &["zh".to_string()]).unwrap();
        let pins = read_index_pins_resolved_for_language(&conn, &index_id, Some("ja"), &["zh".to_string()]).unwrap();
        assert_eq!(pins[0].language, "zh");
        let pins = read_index_pins_resolved_for_language(&conn, &index_id, Some("en"), &[]).unwrap();
        assert_eq!(pins[0].language, "en");
    }

    #[test]
    fn latest_for_language_ignores_drafts_and_trashed_versions() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        insert_formal_version(&conn, "m", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "zh");
        // A draft carrying the language never participates: drafts
        // have no number and are not formal stock.
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &draft.id, "zh");
        let before = latest_active_formal_version_for_language(&conn, "m", "zh", &[]).unwrap().unwrap();
        assert_eq!(before.version.id, "v200");
        assert!(!before.fell_back);
        // A trashed formal leaves the candidate set entirely.
        delete_version(&mut conn, "v200").unwrap();
        let after = latest_active_formal_version_for_language(&conn, "m", "zh", &[]).unwrap().unwrap();
        assert_eq!(after.version.id, "v100");
    }

    #[test]
    fn latest_for_language_follows_new_formals_per_language() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "v210", "2.1.0", 1, 0);
        add_language_group(&conn, "v210", "zh");
        add_language_group(&conn, "v210", "en");
        insert_formal_version(&conn, "m", "v300", "3.0.0", 2, 1);
        add_language_group(&conn, "v300", "zh");

        let latest_index = create_index(&mut conn, "Latest").unwrap();
        let latest_commit = commit_index_entries(&mut conn, &latest_index, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v210".into(),
                language: "en".into(),
                policy_json: r#"{"mode":"latest"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        let fixed_index = create_index(&mut conn, "Fixed").unwrap();
        let fixed_commit = commit_index_entries(&mut conn, &fixed_index, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "v210".into(),
                language: "en".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();

        // Before the new formal: English latest is 2.1.0, Chinese
        // latest is 3.0.0.
        assert_eq!(read_index_entries_resolved_for_language(&conn, &latest_commit, Some("en"), &[]).unwrap()[0].version_id, "v210");
        assert_eq!(read_index_entries_resolved_for_language(&conn, &latest_commit, Some("zh"), &[]).unwrap()[0].version_id, "v300");

        // Publish a new formal carrying English only: the patch rule
        // over the greatest active number (3.0.0) makes it 3.0.1.
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &draft.id, "en");
        let published = formalize_version(&mut conn, &draft.id, Increment::Patch).unwrap();
        assert_eq!(published.number.as_deref(), Some("3.0.1"));

        // English latest follows the new formal automatically;
        // Chinese latest is untouched because the new version
        // carries no Chinese group.
        assert_eq!(read_index_entries_resolved_for_language(&conn, &latest_commit, Some("en"), &[]).unwrap()[0].version_id, published.id);
        assert_eq!(read_index_entries_resolved_for_language(&conn, &latest_commit, Some("zh"), &[]).unwrap()[0].version_id, "v300");
        // Regression: a fixed entry pinned to 2.1.0 does not move
        // when new formals appear.
        assert_eq!(read_index_entries_resolved_for_language(&conn, &fixed_commit, Some("en"), &[]).unwrap()[0].version_id, "v210");
        assert_eq!(read_index_entries_resolved(&conn, &fixed_commit).unwrap()[0].version_id, "v210");
    }

    fn payload_entry_id(entry: &ModuleIndexEntry) -> String {
        let payload: serde_json::Value = serde_json::from_str(&entry.entry_json).unwrap();
        payload["entry_id"].as_str().expect("stored entries carry an entry_id").to_string()
    }

    // Entry uniqueness is per version slot (rulings 2026-12-06
    // 02:15/02:19), superseding line O's one-entry-per-module rule
    // and its former test `commit_rejects_a_second_entry_for_the_
    // same_module`: that test's exact entry set (a follow-latest
    // entry plus a fixed entry on another version of the same
    // module) is legal now and is asserted to succeed below.

    fn slot_fixture(conn: &Connection) {
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-slot','M','',1)", []).unwrap();
        insert_formal_version(conn, "mod-slot", "v100", "1.0.0", 1, 0);
        add_language_group(conn, "v100", "zh");
        insert_formal_version(conn, "mod-slot", "v200", "2.0.0", 2, 1);
        add_language_group(conn, "v200", "zh");
    }

    fn slot_entry(version_id: &str, policy_json: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.into(),
            language: "zh".into(),
            policy_json: policy_json.into(),
            entry_json: "{}".into(),
        }
    }

    #[test]
    fn commit_allows_one_entry_per_version_slot_of_a_module() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        slot_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        // Acceptance 5: fixed:1.0 + fixed:2.0 of one module coexist.
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"locked"}"#),
        ]).unwrap();
        assert_eq!(read_index_entries(&conn, &c1).unwrap().len(), 2);
        // Acceptance 1: latest + fixed:1.0 coexist.
        let index_b = create_index(&mut conn, "IdxB").unwrap();
        let c2 = commit_index_entries(&mut conn, &index_b, "main", "tester", "c1", &[
            slot_entry("v200", r#"{"mode":"latest"}"#),
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap();
        assert_eq!(read_index_entries(&conn, &c2).unwrap().len(), 2);
        // Acceptance 2: latest + fixed:1.0 + fixed:2.0 coexist.
        let stored = read_index_entries(&conn, &c1).unwrap();
        let c3 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[
            stored[0].clone(),
            stored[1].clone(),
            slot_entry("v200", r#"{"mode":"latest"}"#),
        ]).unwrap();
        let entries = read_index_entries(&conn, &c3).unwrap();
        assert_eq!(entries.len(), 3);
        // The pre-existing entries keep their stable IDs.
        assert_eq!(payload_entry_id(&entries[0]), payload_entry_id(&stored[0]));
        assert_eq!(payload_entry_id(&entries[1]), payload_entry_id(&stored[1]));
    }

    fn diff_fixture(conn: &Connection) {
        slot_fixture(conn);
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-two','T','',1)", []).unwrap();
        insert_formal_version(conn, "mod-two", "w100", "1.0.0", 1, 0);
        add_language_group(conn, "w100", "zh");
    }

    #[test]
    fn diff_reports_added_and_removed_entries() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        diff_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"latest"}"#),
        ]).unwrap();
        let stored = read_index_entries(&conn, &c1).unwrap();
        // Keep the first entry (the stored row carried back,
        // its stable ID honoured), drop the second, and add a
        // fresh entry of the other module.
        let c2 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[
            stored[0].clone(),
            ModuleIndexEntry {
                version_id: "w100".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        let diff = diff_index_commits(&conn, &c1, &c2).unwrap();
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.added[0].module_id, "mod-two");
        assert_eq!(diff.added[0].version_id, "w100");
        assert!(!diff.added[0].latest);
        assert_eq!(diff.added[0].position_from, None);
        assert_eq!(diff.added[0].position_to, Some(1));
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].entry_id, payload_entry_id(&stored[1]));
        assert_eq!(diff.removed[0].version_id, "v200");
        assert!(diff.removed[0].latest);
        assert_eq!(diff.removed[0].position_from, Some(1));
        assert_eq!(diff.removed[0].position_to, None);
        assert!(diff.slot_changes.is_empty());
        assert!(diff.moved.is_empty());
    }

    #[test]
    fn diff_reports_slot_changes_latest_fixed_and_repin() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        diff_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v200", r#"{"mode":"latest"}"#),
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap();
        let stored = read_index_entries(&conn, &c1).unwrap();
        // First entry: follow-latest -> fixed on 1.0.0.
        // Second entry: fixed 1.0.0 -> re-pinned to 2.0.0.
        let mut e1 = stored[0].clone();
        e1.version_id = "v100".into();
        e1.policy_json = r#"{"mode":"locked"}"#.into();
        let mut e2 = stored[1].clone();
        e2.version_id = "v200".into();
        let c2 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[e1, e2]).unwrap();
        let diff = diff_index_commits(&conn, &c1, &c2).unwrap();
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert!(diff.moved.is_empty());
        assert_eq!(diff.slot_changes.len(), 2);
        let first = diff.slot_changes.iter()
            .find(|change| change.entry_id == payload_entry_id(&stored[0]))
            .expect("the latest->fixed entry is reported");
        assert!(first.from_latest);
        assert!(!first.to_latest);
        assert_eq!(first.from_version_id, "v200");
        assert_eq!(first.to_version_id, "v100");
        assert_eq!(first.position_from, 0);
        assert_eq!(first.position_to, 0);
        let second = diff.slot_changes.iter()
            .find(|change| change.entry_id == payload_entry_id(&stored[1]))
            .expect("the re-pinned entry is reported");
        assert!(!second.from_latest);
        assert!(!second.to_latest);
        assert_eq!(second.from_version_id, "v100");
        assert_eq!(second.to_version_id, "v200");
        assert_eq!(second.position_from, 1);
        assert_eq!(second.position_to, 1);
    }

    #[test]
    fn diff_reports_order_changes_by_rank_not_absolute_position() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        diff_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"latest"}"#),
        ]).unwrap();
        let stored = read_index_entries(&conn, &c1).unwrap();
        // A pure reorder of the same three entries: all three
        // change rank among the shared set, so all three move.
        let c2 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[
            stored[2].clone(),
            stored[0].clone(),
            stored[1].clone(),
        ]).unwrap();
        let diff = diff_index_commits(&conn, &c1, &c2).unwrap();
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert!(diff.slot_changes.is_empty());
        assert_eq!(diff.moved.len(), 3);
        let moved_a = diff.moved.iter()
            .find(|delta| delta.entry_id == payload_entry_id(&stored[0]))
            .expect("the first entry is reported moved");
        assert_eq!(moved_a.position_from, Some(0));
        assert_eq!(moved_a.position_to, Some(1));
        let moved_c = diff.moved.iter()
            .find(|delta| delta.entry_id == payload_entry_id(&stored[2]))
            .expect("the last entry is reported moved");
        assert_eq!(moved_c.position_from, Some(2));
        assert_eq!(moved_c.position_to, Some(0));
        // An insertion at the head shifts every absolute
        // position but no rank among the shared entries: the
        // diff reports the addition and NO moves.
        let c3 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c3", &[
            ModuleIndexEntry {
                version_id: "w100".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
            stored[2].clone(),
            stored[0].clone(),
            stored[1].clone(),
        ]).unwrap();
        let diff = diff_index_commits(&conn, &c2, &c3).unwrap();
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.added[0].module_id, "mod-two");
        assert!(diff.removed.is_empty());
        assert!(diff.slot_changes.is_empty());
        assert!(diff.moved.is_empty());
    }

    #[test]
    fn diff_of_a_commit_with_itself_is_empty_and_foreign_commits_are_rejected() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        diff_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap();
        let diff = diff_index_commits(&conn, &c1, &c1).unwrap();
        assert_eq!(diff.from_commit_id, c1);
        assert_eq!(diff.to_commit_id, c1);
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert!(diff.slot_changes.is_empty());
        assert!(diff.moved.is_empty());
        // A commit of another index, and a missing commit,
        // are both rejected rather than compared.
        let other = create_index(&mut conn, "Other").unwrap();
        let foreign = commit_index_entries(&mut conn, &other, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap();
        assert!(diff_index_commits(&conn, &c1, &foreign).is_err());
        assert!(diff_index_commits(&conn, &c1, "no-such-commit").is_err());
    }

    #[test]
    fn commit_rejects_a_second_latest_entry_for_the_same_module() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        slot_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        // Acceptance 3: two follow-latest entries of one module —
        // different stored anchors do not help; the latest slot is
        // one per module.
        let err = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"latest"}"#),
            slot_entry("v200", r#"{"mode":"latest"}"#),
        ]).unwrap_err();
        assert!(err.to_string().contains("mod-slot"), "{err}");
        assert!(err.to_string().contains("more than one"), "{err}");
        // The whole commit is rejected: no head, no stored commit.
        assert_eq!(get_index_branch_head(&conn, &index_id, "main").unwrap(), None);
        assert!(list_index_commits(&conn, &index_id, "main").unwrap().is_empty());
    }

    #[test]
    fn commit_rejects_a_second_fixed_entry_for_the_same_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        slot_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        // Acceptance 4: the same version pinned twice is a
        // duplicate entry, rejected whole — never silently
        // overwritten or merged.
        let err = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap_err();
        assert!(err.to_string().contains("mod-slot"), "{err}");
        assert!(err.to_string().contains("v100"), "{err}");
        assert!(err.to_string().contains("more than once"), "{err}");
        assert_eq!(get_index_branch_head(&conn, &index_id, "main").unwrap(), None);
        assert!(list_index_commits(&conn, &index_id, "main").unwrap().is_empty());
    }

    #[test]
    fn latest_entry_coexists_with_a_fixed_entry_on_its_resolved_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-follow','M','',1)", []).unwrap();
        insert_formal_version(&conn, "mod-follow", "v100", "1.0.0", 1, 0);
        add_language_group(&conn, "v100", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        // Acceptance 8, first half: with 1.0.0 the only formal, the
        // follow-latest entry resolves to v100 — the very version
        // the fixed entry pins. Different strategies, different
        // slots: both entries are admitted.
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"latest"}"#),
            slot_entry("v100", r#"{"mode":"locked"}"#),
        ]).unwrap();
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "v100");
        assert_eq!(resolved[1].version_id, "v100");
        // Second half: a new formal appears; the latest entry's
        // resolution follows it, the fixed entry does not move.
        insert_formal_version(&conn, "mod-follow", "v200", "2.0.0", 2, 1);
        add_language_group(&conn, "v200", "zh");
        let resolved = read_index_entries_resolved(&conn, &commit).unwrap();
        assert_eq!(resolved[0].version_id, "v200", "the latest entry follows the new formal");
        assert_eq!(resolved[1].version_id, "v100", "the fixed entry stays pinned");
    }

    #[test]
    fn deleting_or_moving_one_entry_leaves_the_modules_other_entries_untouched() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        slot_fixture(&conn);
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let c1 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"latest"}"#),
        ]).unwrap();
        let stored = read_index_entries(&conn, &c1).unwrap();
        let id_fixed_100 = payload_entry_id(&stored[0]);
        let id_fixed_200 = payload_entry_id(&stored[1]);
        let id_latest = payload_entry_id(&stored[2]);
        // Delete the fixed:2.0 entry: the module's other two
        // entries survive with their IDs, policies and pins.
        let c2 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[
            stored[0].clone(),
            stored[2].clone(),
        ]).unwrap();
        let after_delete = read_index_entries(&conn, &c2).unwrap();
        assert_eq!(after_delete.len(), 2);
        assert_eq!(payload_entry_id(&after_delete[0]), id_fixed_100);
        assert_eq!(after_delete[0].version_id, "v100");
        assert_eq!(after_delete[0].policy_json, r#"{"mode":"locked"}"#);
        assert_eq!(payload_entry_id(&after_delete[1]), id_latest);
        assert_eq!(after_delete[1].policy_json, r#"{"mode":"latest"}"#);
        // Reorder the survivors: IDs stay attached to their own
        // entries; the deleted entry does not come back.
        let c3 = commit_index_entries(&mut conn, &index_id, "main", "tester", "c3", &[
            after_delete[1].clone(),
            after_delete[0].clone(),
        ]).unwrap();
        let after_move = read_index_entries(&conn, &c3).unwrap();
        assert_eq!(after_move.len(), 2);
        assert_eq!(payload_entry_id(&after_move[0]), id_latest);
        assert_eq!(payload_entry_id(&after_move[1]), id_fixed_100);
        assert!(after_move.iter().all(|e| payload_entry_id(e) != id_fixed_200));
    }

    #[test]
    fn system_created_same_slot_pairs_stay_committable_but_cannot_be_extended() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        slot_fixture(&conn);
        // A merge re-anchors two pinned versions onto one survivor:
        // the system head ends up holding two fixed entries for
        // the survivor's slot. That pair was not "added" by any
        // commit, so resubmitting the head verbatim stays valid.
        let index_id = create_index(&mut conn, "Idx").unwrap();
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            slot_entry("v100", r#"{"mode":"locked"}"#),
            slot_entry("v200", r#"{"mode":"locked"}"#),
        ]).unwrap();
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "v200".into(),
            consumed_version_ids: vec!["v100".into()],
        }).unwrap();
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        let head_entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(head_entries.len(), 2);
        assert!(head_entries.iter().all(|e| e.version_id == "v200"));
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &head_entries).unwrap();
        // But the pair cannot be extended: a third entry for the
        // same slot is a fresh addition and is rejected.
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        let mut extended = read_index_entries(&conn, &head).unwrap();
        extended.push(slot_entry("v200", r#"{"mode":"locked"}"#));
        let err = commit_index_entries(&mut conn, &index_id, "main", "tester", "c3", &extended).unwrap_err();
        assert!(err.to_string().contains("more than once"), "{err}");
        // And removing one of the pair is always possible.
        let head_entries = read_index_entries(&conn, &head).unwrap();
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c4", &head_entries[..1]).unwrap();

        // The trash-time conversion is the other system writer of
        // same-slot pairs: a fixed entry converts to follow-latest
        // beside a pre-existing follow-latest entry of its module.
        // (A fresh module: v100 above is already consumed.)
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-trash-pair','T','',2)", []).unwrap();
        insert_formal_version(&conn, "mod-trash-pair", "t100", "1.0.0", 3, 0);
        add_language_group(&conn, "t100", "zh");
        insert_formal_version(&conn, "mod-trash-pair", "t200", "2.0.0", 4, 1);
        add_language_group(&conn, "t200", "zh");
        let index_c = create_index(&mut conn, "IdxC").unwrap();
        commit_index_entries(&mut conn, &index_c, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "t200".into(), language: "zh".into(), policy_json: r#"{"mode":"latest"}"#.into(), entry_json: "{}".into() },
            ModuleIndexEntry { version_id: "t100".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        delete_version(&mut conn, "t100").unwrap();
        let head = get_index_branch_head(&conn, &index_c, "main").unwrap().unwrap();
        let head_entries = read_index_entries(&conn, &head).unwrap();
        assert_eq!(head_entries.len(), 2);
        assert!(head_entries.iter().all(|e| e.policy_json == r#"{"mode":"latest"}"#),
            "the trashed pin converted to follow-latest beside the existing one");
        commit_index_entries(&mut conn, &index_c, "main", "tester", "c2", &head_entries).unwrap();
    }

    #[test]
    fn the_same_module_may_appear_in_different_indexes() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        let index_a = create_index(&mut conn, "A").unwrap();
        let index_b = create_index(&mut conn, "B").unwrap();
        let entry = ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() };
        let commit_a = commit_index_entries(&mut conn, &index_a, "main", "tester", "c1", &[entry]).unwrap();
        // Even re-submitting index A's stored entry (entry ID included)
        // into index B starts a new entry there: an ID is honored only
        // inside the head lineage that issued it.
        let stored_a = read_index_entries(&conn, &commit_a).unwrap()[0].clone();
        let commit_b = commit_index_entries(&mut conn, &index_b, "main", "tester", "c1", &[stored_a]).unwrap();
        let id_a = payload_entry_id(&read_index_entries(&conn, &commit_a).unwrap()[0]);
        let id_b = payload_entry_id(&read_index_entries(&conn, &commit_b).unwrap()[0]);
        assert_ne!(id_a, id_b);
    }

    #[test]
    fn entry_ids_survive_reorder_trash_conversion_and_merge_reanchor() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m1','M1','',1),('m2','M2','',2)", []).unwrap();
        insert_formal_version(&conn, "m1", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        insert_formal_version(&conn, "m1", "f2", "2.0.0", 2, 1);
        add_language_group(&conn, "f2", "zh");
        insert_formal_version(&conn, "m2", "g1", "1.0.0", 3, 2);
        add_language_group(&conn, "g1", "zh");
        insert_formal_version(&conn, "m2", "g2", "2.0.0", 4, 3);
        add_language_group(&conn, "g2", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
            ModuleIndexEntry { version_id: "g1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        let first_entries = read_index_entries(&conn, &first).unwrap();
        let id_m1 = payload_entry_id(&first_entries[0]);
        let id_m2 = payload_entry_id(&first_entries[1]);
        assert_ne!(id_m1, id_m2);

        // Reorder: resubmitting the read-back entries in reverse order
        // keeps each entry's ID attached to its own module.
        let reordered = vec![first_entries[1].clone(), first_entries[0].clone()];
        let second = commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &reordered).unwrap();
        let second_entries = read_index_entries(&conn, &second).unwrap();
        assert_eq!(second_entries[0].version_id, "g1");
        assert_eq!(payload_entry_id(&second_entries[0]), id_m2);
        assert_eq!(payload_entry_id(&second_entries[1]), id_m1);

        // Trash conversion (line K2): the m1 entry converts to
        // follow-latest in a system head commit; its ID survives in the
        // raw read and in the resolved read alike.
        delete_version(&mut conn, "f1").unwrap();
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        let head_entries = read_index_entries(&conn, &head).unwrap();
        let m1_entry = head_entries.iter().find(|e| e.version_id == "f1").unwrap();
        assert_eq!(m1_entry.policy_json, r#"{"mode":"latest"}"#);
        assert_eq!(payload_entry_id(m1_entry), id_m1);
        let resolved = read_index_entries_resolved(&conn, &head).unwrap();
        let m1_resolved = resolved.iter().find(|e| {
            let payload: serde_json::Value = serde_json::from_str(&e.entry_json).unwrap();
            payload["module_id"] == "m1"
        }).unwrap();
        assert_eq!(m1_resolved.version_id, "f2");
        assert_eq!(payload_entry_id(m1_resolved), id_m1);

        // Merge re-anchoring: g1 is consumed by g2; the m2 entry moves
        // to the survivor with its ID intact.
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "g2".into(),
            consumed_version_ids: vec!["g1".into()],
        }).unwrap();
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        let head_entries = read_index_entries(&conn, &head).unwrap();
        let m2_entry = head_entries.iter().find(|e| e.version_id == "g2").unwrap();
        assert_eq!(payload_entry_id(m2_entry), id_m2);
    }

    #[test]
    fn pin_board_freezes_the_presented_identity_and_ignores_later_formals() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        insert_formal_version(&conn, "m", "f2", "2.0.0", 2, 1);
        add_language_group(&conn, "f2", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"latest"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        // The entry follows latest (f2 today); the board freezes
        // the identity the publish presented: f2, with the entry's
        // stable ID and stored policy carried along.
        let set = set_index_pins(&mut conn, &index_id, &commit, &[]).unwrap();
        assert_eq!(set.commit_id, commit);
        assert_eq!(set.pins.len(), 1);
        assert_eq!(set.pins[0].version_id, "f2");
        assert_eq!(set.pins[0].module_id, "m");
        assert_eq!(set.pins[0].policy_json, r#"{"mode":"latest"}"#);
        assert!(!set.pins[0].entry_id.is_empty());
        let entry_id = set.pins[0].entry_id.clone();

        // A newer formal appears: the working face follows it,
        // the published board does not drift.
        insert_formal_version(&conn, "m", "f3", "3.0.0", 3, 2);
        add_language_group(&conn, "f3", "zh");
        let head = get_index_branch_head(&conn, &index_id, "main").unwrap().unwrap();
        assert_eq!(read_index_entries_resolved(&conn, &head).unwrap()[0].version_id, "f3");
        let pinned = read_index_pins_resolved_for_language(&conn, &index_id, Some("zh"), &[]).unwrap();
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].version_id, "f2");
        let payload: serde_json::Value = serde_json::from_str(&pinned[0].entry_json).unwrap();
        assert_eq!(payload["entry_id"], entry_id);
        assert_eq!(payload["pinned_version_id"], "f2");
    }

    #[test]
    fn pin_board_survives_a_formal_move_renumber() {
        // T27: the pin references the version object, not its
        // number — a formal move renumbers in place (same ID)
        // and the board still lands on the same version.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "vx", "1.0.0", 1, 0);
        add_language_group(&conn, "vx", "zh");
        insert_formal_version(&conn, "m", "vy", "2.0.0", 2, 1);
        add_language_group(&conn, "vy", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "vx".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        set_index_pins(&mut conn, &index_id, &commit, &[]).unwrap();
        let moved = reorder_versions(&mut conn, "m", "vx",
            &["vy".to_string(), "vx".to_string()], Some(Increment::Patch)).unwrap();
        assert_eq!(moved.id, "vx");
        assert_ne!(moved.number.as_deref(), Some("1.0.0"));
        let pinned = read_index_pins_resolved_for_language(&conn, &index_id, Some("zh"), &[]).unwrap();
        assert_eq!(pinned[0].version_id, "vx");
        assert_eq!(
            get_resolved_version(&conn, &pinned[0].version_id).unwrap().unwrap().number,
            moved.number,
        );
    }

    #[test]
    fn pin_board_and_history_share_the_chain_through_consumption_and_trash() {
        // Ruling 2026-12-06 00:16: the published face and the
        // working face resolve through ONE chain. A pinned fixed
        // version that is consumed follows its survivor on both
        // faces; when the survivor is trashed, both faces land on
        // the module's latest active formal version.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        insert_formal_version(&conn, "m", "f2", "2.0.0", 2, 1);
        add_language_group(&conn, "f2", "zh");
        insert_formal_version(&conn, "m", "f3", "3.0.0", 3, 2);
        add_language_group(&conn, "f3", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        set_index_pins(&mut conn, &index_id, &commit, &[]).unwrap();

        // f1 is consumed by the f2 subject: the board follows the
        // consumption chain to the survivor, like the history
        // read of the original commit does.
        merge_versions(&mut conn, &VersionMergeRequest {
            subject_version_id: "f2".into(),
            consumed_version_ids: vec!["f1".into()],
        }).unwrap();
        assert_eq!(read_index_pins_resolved_for_language(&conn, &index_id, Some("zh"), &[]).unwrap()[0].version_id, "f2");
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "f2");

        // The survivor is trashed: both faces land on the latest
        // active formal (f3) — the published content drifts
        // with the deletion, by the same chain.
        delete_version(&mut conn, "f2").unwrap();
        assert_eq!(read_index_pins_resolved_for_language(&conn, &index_id, Some("zh"), &[]).unwrap()[0].version_id, "f3");
        assert_eq!(read_index_entries_resolved(&conn, &commit).unwrap()[0].version_id, "f3");

        // The frozen board itself was never rewritten by any of
        // this: it still records the f1 identity and the original
        // commit; clearing it empties the published face.
        let set = list_index_pins(&conn, &index_id).unwrap().unwrap();
        assert_eq!(set.pins[0].version_id, "f1");
        assert_eq!(set.commit_id, commit);
        clear_index_pins(&conn, &index_id).unwrap();
        assert!(list_index_pins(&conn, &index_id).unwrap().is_none());
        assert!(read_index_pins_resolved_for_language(&conn, &index_id, Some("zh"), &[]).unwrap().is_empty());
    }

    #[test]
    fn pin_board_rejects_a_commit_of_another_index() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        let index_a = create_index(&mut conn, "A").unwrap();
        let index_b = create_index(&mut conn, "B").unwrap();
        let commit = commit_index_entries(&mut conn, &index_a, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        let err = set_index_pins(&mut conn, &index_b, &commit, &[]).unwrap_err();
        assert!(err.to_string().contains("another index"), "{err}");
        assert!(list_index_pins(&conn, &index_b).unwrap().is_none());
    }

    #[test]
    fn a_readded_entry_gets_a_fresh_id() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let first = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry { version_id: "f1".into(), language: "zh".into(), policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into() },
        ]).unwrap();
        let id_first = payload_entry_id(&read_index_entries(&conn, &first).unwrap()[0]);
        // Remove the entry entirely, then re-add the same module: even
        // resubmitting the old stored entry verbatim cannot resurrect
        // its ID, because the parent head no longer holds it.
        let stored = read_index_entries(&conn, &first).unwrap()[0].clone();
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[]).unwrap();
        let third = commit_index_entries(&mut conn, &index_id, "main", "tester", "c3", &[stored]).unwrap();
        let id_third = payload_entry_id(&read_index_entries(&conn, &third).unwrap()[0]);
        assert_ne!(id_first, id_third);
    }

    #[test]
    fn fixed_entries_must_reference_an_active_formal_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        insert_formal_version(&conn, "m", "f2", "2.0.0", 2, 1);
        add_language_group(&conn, "f2", "zh");
        let draft = create_version(&conn, "m", VersionKind::Draft, None).unwrap();
        add_language_group(&conn, &draft.id, "zh");
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let fixed = |version_id: &str| ModuleIndexEntry {
            version_id: version_id.into(), language: "zh".into(),
            policy_json: r#"{"mode":"locked"}"#.into(), entry_json: "{}".into(),
        };
        // A draft cannot be pinned.
        let err = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[fixed(&draft.id)]).unwrap_err();
        assert!(err.to_string().contains("formal"), "{err}");
        // An active formal version can.
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c2", &[fixed("f1")]).unwrap();
        // Once f1 sits in the recycle bin it can no longer be pinned.
        delete_version(&mut conn, "f1").unwrap();
        let err = commit_index_entries(&mut conn, &index_id, "main", "tester", "c3", &[fixed("f1")]).unwrap_err();
        assert!(err.to_string().contains("recycle bin"), "{err}");
        // Follow-latest entries are not kind-checked: one may be stored
        // against a draft, because resolution only needs the module.
        let mut latest = fixed(&draft.id);
        latest.policy_json = r#"{"mode":"latest"}"#.into();
        commit_index_entries(&mut conn, &index_id, "main", "tester", "c4", &[latest]).unwrap();
    }


    #[test]
    fn page_merge_repoints_every_loser_reference_keeping_ids_and_order() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let other = create_module(&conn, "N", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn, &other.id, VersionKind::Draft, None).unwrap();
        // Winner W in v1; loser L in v1 (twice -- duplicate
        // references are legal, §15.4) and once in v2 of a
        // second module: a merge crosses modules and groups.
        let w = append_page(&mut conn, &v1.id, "zh", "hash-w", "W", "").unwrap();
        let l = append_page(&mut conn, &v1.id, "zh", "hash-l", "L", "").unwrap();
        let l_again = reference_page(&mut conn, &v1.id, "zh", &l.id).unwrap();
        let l_other = reference_page(&mut conn, &v2.id, "zh", &l.id).unwrap();
        let w_other = reference_page(&mut conn, &v2.id, "zh", &w.id).unwrap();

        let affected = page_merge_affected_module_ids(&conn, &w.id, &l.id).unwrap();
        let mut expected_modules = vec![module.id.clone(), other.id.clone()];
        expected_modules.sort();
        assert_eq!(affected, expected_modules);

        let outcome = merge_pages(&mut conn, &w.id, &l.id, "tester", &[]).unwrap();
        assert_eq!(outcome.record.winner_id, w.id);
        assert_eq!(outcome.record.loser_id, l.id);
        assert_eq!(outcome.affected_module_ids, affected);
        let mut recorded = outcome.record.reference_ids.clone();
        recorded.sort();
        let mut expected = vec![l.reference_id.clone(), l_again.reference_id.clone(), l_other.reference_id.clone()];
        expected.sort();
        assert_eq!(recorded, expected);

        // Final DB state: every former loser reference now
        // points at the winner, with its own ID and position
        // untouched; the winner's own references never moved.
        let pages1 = list_pages(&conn, &v1.id, "zh").unwrap();
        assert_eq!(
            pages1.iter().map(|p| (p.reference_id.clone(), p.id.clone(), p.position)).collect::<Vec<_>>(),
            vec![
                (w.reference_id.clone(), w.id.clone(), 0),
                (l.reference_id.clone(), w.id.clone(), 1),
                (l_again.reference_id.clone(), w.id.clone(), 2),
            ]
        );
        let pages2 = list_pages(&conn, &v2.id, "zh").unwrap();
        assert_eq!(
            pages2.iter().map(|p| (p.reference_id.clone(), p.id.clone(), p.position)).collect::<Vec<_>>(),
            vec![
                (l_other.reference_id.clone(), w.id.clone(), 0),
                (w_other.reference_id.clone(), w.id.clone(), 1),
            ]
        );
        // The loser entity and its content record survive as
        // the traceable variant; the merge record reads back.
        let loser_rows: i64 = conn.query_row(
            "SELECT COUNT(*) FROM module_pages WHERE id=?1", params![l.id], |r| r.get(0),
        ).unwrap();
        assert_eq!(loser_rows, 1);
        let stored = get_page_merge(&conn, &outcome.record.id).unwrap().unwrap();
        assert_eq!(stored, outcome.record);
        // The fingerprint lookup follows the loser to the
        // winner (P5-1's embedded following, end to end at the
        // core layer).
        set_page_content(&conn, &l.id, "hash-l", "fp-loser").unwrap();
        assert_eq!(find_page_id_by_fingerprint(&conn, "fp-loser").unwrap(), Some(w.id.clone()));
    }

    #[test]
    fn page_merge_preview_and_suspected_pairs_read_the_canonical_model() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let other = create_module(&conn, "N", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn, &other.id, VersionKind::Draft, None).unwrap();
        // X and Y: different exact fingerprints, one shared
        // loose signal (a re-save of the same slide) — the
        // suspected pair. Z shares nothing and never pairs.
        let x = append_page_with_content_full(
            &mut conn, &v1.id, "zh", "hash-x", "fp-x", "text-1", "loose-1", "X", "", "",
        )
        .unwrap();
        let y = append_page_with_content_full(
            &mut conn, &v1.id, "zh", "hash-y", "fp-y", "text-2", "loose-1", "Y", "", "",
        )
        .unwrap();
        let _z = append_page_with_content_full(
            &mut conn, &v1.id, "zh", "hash-z", "fp-z", "text-3", "loose-3", "Z", "", "",
        )
        .unwrap();
        // Y is referenced from a second module too: it is the
        // more-referenced side, so the preview recommends it.
        let _y_other = reference_page(&mut conn, &v2.id, "zh", &y.id).unwrap();

        let pairs = suspected_module_page_pairs(&conn).unwrap();
        assert_eq!(pairs.len(), 1);
        let mut pair_ids = vec![pairs[0].a.page_id.clone(), pairs[0].b.page_id.clone()];
        pair_ids.sort();
        let mut expected_ids = vec![x.id.clone(), y.id.clone()];
        expected_ids.sort();
        assert_eq!(pair_ids, expected_ids);
        for side in [&pairs[0].a, &pairs[0].b] {
            assert!(side.module_id == module.id || side.module_id == other.id);
            assert!(side.thumb_version_id == v1.id || side.thumb_version_id == v2.id);
        }
        let y_side = [&pairs[0].a, &pairs[0].b]
            .into_iter()
            .find(|s| s.page_id == y.id)
            .unwrap();
        assert_eq!(y_side.title, "Y");

        let preview = module_page_merge_preview(&conn, &x.id, &y.id, &[]).unwrap();
        assert_eq!(preview.a.id, x.id);
        assert_eq!(preview.b.id, y.id);
        assert_eq!(preview.a.ref_count, 1);
        assert_eq!(preview.b.ref_count, 2);
        assert_eq!(preview.b.containers, vec!["M".to_string(), "N".to_string()]);
        // The thumbnail anchor is the first referencing version
        // in version-id order (module_page_anchor's definition);
        // version ids are random, so either of Y's two
        // referencing versions may hold the anchor — the same
        // disjunction the suspected-pair sides above assert.
        assert!(preview.b.thumb_version_id == v1.id || preview.b.thumb_version_id == v2.id);
        assert_eq!(preview.default_winner, y.id);
        assert_eq!(preview.pinned_by, None);

        // After the merge the pair is consumed: the suspected
        // list no longer offers it, and a preview pointed at
        // the loser resolves to the winner — the same pair is
        // refused as already one page.
        merge_pages(&mut conn, &y.id, &x.id, "tester", &[]).unwrap();
        assert!(suspected_module_page_pairs(&conn).unwrap().is_empty());
        let err = module_page_merge_preview(&conn, &x.id, &y.id, &[]).unwrap_err();
        assert!(err.to_string().contains("already resolve to one"), "{err}");
    }

    #[test]
    fn page_merge_admission_rules() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let a = append_page_with_content(&mut conn, &v1.id, "zh", "hash-a", "fp-same", "A", "", "").unwrap();
        let b = append_page_with_content(&mut conn, &v1.id, "zh", "hash-b", "fp-same", "B", "", "").unwrap();
        let c = append_page_with_content(&mut conn, &v1.id, "zh", "hash-c", "fp-other", "C", "", "").unwrap();
        // Same page_id: already the same entity, refused.
        assert!(merge_pages(&mut conn, &a.id, &a.id, "tester", &[]).is_err());
        // Missing entity: refused.
        assert!(merge_pages(&mut conn, &a.id, "no-such-page", "tester", &[]).is_err());
        // Equal fingerprints do NOT auto-merge (no record, no
        // repoint until a human calls it) -- and do not block
        // the manual merge either; different fingerprints do
        // not block it (V2 §2.1: fingerprint is a hint,
        // never a gate).
        let merges: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0)).unwrap();
        assert_eq!(merges, 0);
        let first = merge_pages(&mut conn, &a.id, &b.id, "tester", &[]).unwrap();
        assert_eq!(first.record.winner_id, a.id);
        let second = merge_pages(&mut conn, &a.id, &c.id, "tester", &[]).unwrap();
        assert_eq!(second.record.winner_id, a.id);
        // An already-consumed loser cannot be merged again.
        assert!(merge_pages(&mut conn, &a.id, &b.id, "tester", &[]).is_err());
        // A winner named through a loser resolves to the live
        // survivor: merging D into B (a loser of A) lands on A.
        let d = append_page(&mut conn, &v1.id, "zh", "hash-d", "D", "").unwrap();
        let third = merge_pages(&mut conn, &b.id, &d.id, "tester", &[]).unwrap();
        assert_eq!(third.record.winner_id, a.id);
        assert_eq!(third.record.loser_id, d.id);
    }

    #[test]
    fn page_merge_refused_for_pinned_pages() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('m','M','',1)", []).unwrap();
        insert_formal_version(&conn, "m", "f1", "1.0.0", 1, 0);
        add_language_group(&conn, "f1", "zh");
        let winner = append_page(&mut conn, "f1", "zh", "hash-w", "W", "").unwrap();
        let loser = append_page(&mut conn, "f1", "zh", "hash-l", "L", "").unwrap();
        let free = append_page(&mut conn, "f1", "zh", "hash-f", "F", "").unwrap();
        let index_id = create_index(&mut conn, "Idx").unwrap();
        let commit = commit_index_entries(&mut conn, &index_id, "main", "tester", "c1", &[
            ModuleIndexEntry {
                version_id: "f1".into(),
                language: "zh".into(),
                policy_json: r#"{"mode":"locked"}"#.into(),
                entry_json: "{}".into(),
            },
        ]).unwrap();
        set_index_pins(&mut conn, &index_id, &commit, &["zh".to_string()]).unwrap();
        // Both directions are refused while either side is on
        // the published board (V2 §2.4): the guard reads the
        // resolved pin page set, which covers every page of
        // the pinned version.
        assert!(merge_pages(&mut conn, &winner.id, &loser.id, "tester", &["zh".to_string()]).is_err());
        assert!(merge_pages(&mut conn, &free.id, &loser.id, "tester", &["zh".to_string()]).is_err());
        let merges: i64 = conn.query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0)).unwrap();
        assert_eq!(merges, 0);
        // Unpublishing frees the same merge.
        clear_index_pins(&mut conn, &index_id).unwrap();
        merge_pages(&mut conn, &winner.id, &loser.id, "tester", &["zh".to_string()]).unwrap();
    }

    #[test]
    fn page_unmerge_restores_references_and_spares_winner_edits() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let w = append_page(&mut conn, &v1.id, "zh", "hash-w", "W", "").unwrap();
        let l = append_page(&mut conn, &v1.id, "zh", "hash-l", "L", "").unwrap();
        let outcome = merge_pages(&mut conn, &w.id, &l.id, "tester", &[]).unwrap();
        // The user edits the winner AFTER the merge.
        update_page(&conn, &w.id, "hash-w2", "W edited", "after").unwrap();
        let undone = unmerge_pages(&mut conn, &outcome.record.id).unwrap();
        assert_eq!(undone.restored_reference_ids, outcome.record.reference_ids);
        let pages = list_pages(&conn, &v1.id, "zh").unwrap();
        assert_eq!(
            pages.iter().map(|p| (p.reference_id.clone(), p.id.clone())).collect::<Vec<_>>(),
            vec![(w.reference_id.clone(), w.id.clone()), (l.reference_id.clone(), l.id.clone())]
        );
        // The winner's post-merge edit is NOT rolled back
        // (V2 §2.5): the undo touches references and the
        // merge record only.
        assert_eq!(pages[0].title, "W edited");
        assert_eq!(pages[0].content_hash, "hash-w2");
        // The record is gone; a second undo finds nothing.
        assert!(get_page_merge(&conn, &outcome.record.id).unwrap().is_none());
        assert!(unmerge_pages(&mut conn, &outcome.record.id).is_err());
    }

    #[test]
    fn page_unmerge_conflict_refuses_the_whole_undo() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let w = append_page(&mut conn, &v1.id, "zh", "hash-w", "W", "").unwrap();
        let l = append_page(&mut conn, &v1.id, "zh", "hash-l", "L", "").unwrap();
        let l2 = reference_page(&mut conn, &v1.id, "zh", &l.id).unwrap();
        let third = append_page(&mut conn, &v1.id, "zh", "hash-t", "T", "").unwrap();
        let outcome = merge_pages(&mut conn, &w.id, &l.id, "tester", &[]).unwrap();
        // A later user operation repoints ONE recorded
        // reference to a third entity (the page_ref_ops move
        // shape: the reference row itself changes target).
        conn.execute(
            "UPDATE module_page_references SET page_id=?1 WHERE id=?2",
            params![third.id, l2.reference_id],
        ).unwrap();
        let err = unmerge_pages(&mut conn, &outcome.record.id).unwrap_err();
        assert!(err.to_string().contains("conflict"), "unexpected error: {err}");
        // Nothing was partially undone: the untouched recorded
        // reference still points at the winner and the record
        // still stands.
        let pages = list_pages(&conn, &v1.id, "zh").unwrap();
        let by_ref: std::collections::HashMap<String, String> =
            pages.iter().map(|p| (p.reference_id.clone(), p.id.clone())).collect();
        assert_eq!(by_ref[&l.reference_id], w.id);
        assert_eq!(by_ref[&l2.reference_id], third.id);
        assert!(get_page_merge(&conn, &outcome.record.id).unwrap().is_some());
    }

    #[test]
    fn restore_follows_the_merge_mapping_to_the_winner() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let w = append_page(&mut conn, &v1.id, "zh", "hash-w", "W", "").unwrap();
        let l = append_page(&mut conn, &v1.id, "zh", "hash-l", "L", "").unwrap();
        // Snapshot the loser reference BEFORE the merge, then
        // merge, then delete the (now winner-pointing)
        // reference: restoring the stale snapshot must land
        // on the winner through the mapping (design §8),
        // not abort on the identity check and not resurrect
        // a reference to the loser.
        let snap = snapshot_page_reference(&conn, &l.reference_id).unwrap().unwrap();
        assert_eq!(snap.page_id, l.id);
        let outcome = merge_pages(&mut conn, &w.id, &l.id, "tester", &[]).unwrap();
        delete_page(&mut conn, &l.reference_id).unwrap();
        restore_page_references(&mut conn, &[snap.clone()]).unwrap();
        let pages = list_pages(&conn, &v1.id, "zh").unwrap();
        let restored = pages.iter().find(|p| p.reference_id == l.reference_id).unwrap();
        assert_eq!(restored.id, w.id);
        // Undo the merge first and the same snapshot restores
        // to the loser again (§8: only an explicit undo
        // reopens the loser).
        delete_page(&mut conn, &l.reference_id).unwrap();
        unmerge_pages(&mut conn, &outcome.record.id).unwrap();
        restore_page_references(&mut conn, &[snap]).unwrap();
        let pages = list_pages(&conn, &v1.id, "zh").unwrap();
        let restored = pages.iter().find(|p| p.reference_id == l.reference_id).unwrap();
        assert_eq!(restored.id, l.id);
    }

    #[test]
    fn orphan_collection_spares_merge_losers() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module = create_module(&conn, "M", "").unwrap();
        let v1 = create_version(&conn, &module.id, VersionKind::Draft, None).unwrap();
        let w = append_page(&mut conn, &v1.id, "zh", "hash-w", "W", "").unwrap();
        let l = append_page(&mut conn, &v1.id, "zh", "hash-l", "L", "").unwrap();
        let orphan = append_page(&mut conn, &v1.id, "zh", "hash-o", "O", "").unwrap();
        merge_pages(&mut conn, &w.id, &l.id, "tester", &[]).unwrap();
        delete_page(&mut conn, &orphan.reference_id).unwrap();
        // The loser now has zero references, exactly like the
        // plain orphan -- but the merge record protects it
        // (V2 §2.2), while the true orphan is collected.
        let collected = collect_orphaned_pages(&mut conn).unwrap();
        assert_eq!(collected, 1);
        let rows: i64 = conn.query_row(
            "SELECT COUNT(*) FROM module_pages WHERE id IN (?1,?2)",
            params![l.id, orphan.id], |r| r.get(0),
        ).unwrap();
        assert_eq!(rows, 1);
        let loser_alive: i64 = conn.query_row(
            "SELECT COUNT(*) FROM module_pages WHERE id=?1", params![l.id], |r| r.get(0),
        ).unwrap();
        assert_eq!(loser_alive, 1);
    }

    #[test]
    fn restore_page_references_round_trips_a_deleted_reference_with_its_identity() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();

        let snap=snapshot_page_reference(&conn,&b.reference_id).unwrap().unwrap();
        assert_eq!(snap.page_id,b.id);
        assert_eq!(snap.position,1);
        delete_page(&mut conn,&b.reference_id).unwrap();
        let after_delete=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(after_delete.iter().map(|p|p.id.clone()).collect::<Vec<_>>(),vec![a.id.clone(),c.id.clone()]);
        // B's entity has no other reference, but reference deletion
        // never collects entities (page reference spec §2.6,
        // 2026-12-06): the row survives as an orphan, so the restore
        // below resurrects only the reference - its entity/content
        // resurrection inserts are no-ops for a surviving entity.
        let entity_rows:i64=conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1",params![b.id],|r|r.get(0)).unwrap();
        assert_eq!(entity_rows,1);

        restore_page_references(&mut conn,&[snap]).unwrap();
        let restored=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(restored.iter().map(|p|p.id.clone()).collect::<Vec<_>>(),vec![a.id.clone(),b.id.clone(),c.id.clone()]);
        assert_eq!(restored[1].reference_id,b.reference_id);
        assert_eq!(restored[1].position,1);
        assert_eq!(restored[1].content_hash,"hash-b");
        assert_eq!(restored[1].title,"B");
        // Restoring the same snapshot again is a no-op, not a duplicate.
        let snap_again=snapshot_page_reference(&conn,&b.reference_id).unwrap().unwrap();
        restore_page_references(&mut conn,&[snap_again]).unwrap();
        assert_eq!(list_pages(&conn,&version.id,"zh").unwrap().len(),3);
    }

    #[test]
    fn restore_page_references_restores_a_batch_and_leaves_sibling_references_alone() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let v1=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let v2=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&v1.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&v1.id,"zh","hash-b","B","").unwrap();
        // The same entity is also referenced from v2; deleting v1's
        // references must not touch it, and the restore must not
        // either.
        let a_in_v2=reference_page(&mut conn,&v2.id,"zh",&a.id).unwrap();

        let snap_a=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        let snap_b=snapshot_page_reference(&conn,&b.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&a.reference_id).unwrap();
        delete_page(&mut conn,&b.reference_id).unwrap();
        assert!(list_pages(&conn,&v1.id,"zh").unwrap().is_empty());
        assert_eq!(list_pages(&conn,&v2.id,"zh").unwrap().len(),1);

        restore_page_references(&mut conn,&[snap_a,snap_b]).unwrap();
        let restored=list_pages(&conn,&v1.id,"zh").unwrap();
        assert_eq!(restored.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),vec![a.reference_id.clone(),b.reference_id.clone()]);
        assert_eq!(restored[0].reference_count,2);
        let v2_pages=list_pages(&conn,&v2.id,"zh").unwrap();
        assert_eq!(v2_pages.len(),1);
        assert_eq!(v2_pages[0].reference_id,a_in_v2.reference_id);
    }

    #[test]
    fn restore_page_references_splices_at_the_original_position_after_later_appends() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();
        let snap_b=snapshot_page_reference(&conn,&b.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&b.reference_id).unwrap();
        let d=append_page(&mut conn,&version.id,"zh","hash-d","D","").unwrap();

        restore_page_references(&mut conn,&[snap_b]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.id.clone()).collect::<Vec<_>>(),vec![a.id.clone(),b.id.clone(),c.id.clone(),d.id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1,2,3]);
    }

    #[test]
    fn restore_page_references_restores_the_head_with_many_references_remaining() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();
        let d=append_page(&mut conn,&version.id,"zh","hash-d","D","").unwrap();
        let snap_a=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&a.reference_id).unwrap();
        assert_eq!(list_pages(&conn,&version.id,"zh").unwrap().len(),3);

        restore_page_references(&mut conn,&[snap_a]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),
            vec![a.reference_id.clone(),b.reference_id.clone(),c.reference_id.clone(),d.reference_id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1,2,3]);
    }

    #[test]
    fn restore_page_references_restores_the_tail_with_many_references_remaining() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();
        let d=append_page(&mut conn,&version.id,"zh","hash-d","D","").unwrap();
        let e=append_page(&mut conn,&version.id,"zh","hash-e","E","").unwrap();
        let snap_e=snapshot_page_reference(&conn,&e.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&e.reference_id).unwrap();
        assert_eq!(list_pages(&conn,&version.id,"zh").unwrap().len(),4);

        restore_page_references(&mut conn,&[snap_e]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),
            vec![a.reference_id.clone(),b.reference_id.clone(),c.reference_id.clone(),d.reference_id.clone(),e.reference_id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1,2,3,4]);
    }

    #[test]
    fn restore_page_references_restores_a_batch_with_one_reference_remaining() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();
        let snap_a=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        let snap_c=snapshot_page_reference(&conn,&c.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&a.reference_id).unwrap();
        delete_page(&mut conn,&c.reference_id).unwrap();
        let remaining=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(remaining.len(),1);
        assert_eq!(remaining[0].reference_id,b.reference_id);

        restore_page_references(&mut conn,&[snap_a,snap_c]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),
            vec![a.reference_id.clone(),b.reference_id.clone(),c.reference_id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1,2]);
    }

    #[test]
    fn restore_page_references_interleaves_a_batch_into_references_remaining() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let c=append_page(&mut conn,&version.id,"zh","hash-c","C","").unwrap();
        let d=append_page(&mut conn,&version.id,"zh","hash-d","D","").unwrap();
        let e=append_page(&mut conn,&version.id,"zh","hash-e","E","").unwrap();
        let snap_b=snapshot_page_reference(&conn,&b.reference_id).unwrap().unwrap();
        let snap_d=snapshot_page_reference(&conn,&d.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&b.reference_id).unwrap();
        delete_page(&mut conn,&d.reference_id).unwrap();
        assert_eq!(list_pages(&conn,&version.id,"zh").unwrap().len(),3);

        restore_page_references(&mut conn,&[snap_b,snap_d]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),
            vec![a.reference_id.clone(),b.reference_id.clone(),c.reference_id.clone(),d.reference_id.clone(),e.reference_id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1,2,3,4]);
    }

    #[test]
    fn restore_page_references_keeps_a_surviving_entity_recordless_when_it_had_no_content_record() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        // Plain append_page creates an entity with no canonical
        // content record (the record-less shape); an undo must not
        // fabricate one for it.
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        assert!(page_content_hash(&conn,&a.id).unwrap().is_none());
        let snap=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&a.reference_id).unwrap();

        restore_page_references(&mut conn,&[snap]).unwrap();
        assert!(page_content_hash(&conn,&a.id).unwrap().is_none());
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.len(),1);
        assert_eq!(pages[0].reference_id,a.reference_id);
        assert_eq!(pages[0].position,0);
    }

    #[test]
    fn restore_page_references_resurrects_an_entity_reclaimed_by_the_storage_layer() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page_with_content(&mut conn,&version.id,"zh","hash-a","fp-a","A","","").unwrap();
        let b=append_page(&mut conn,&version.id,"zh","hash-b","B","").unwrap();
        let snap=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        delete_page(&mut conn,&a.reference_id).unwrap();
        // Reference deletion leaves the entity orphaned; only the
        // storage layer's explicit reclamation removes it (and, by
        // cascade, its content record).
        assert_eq!(collect_orphaned_pages(&mut conn).unwrap(),1);
        assert!(page_content_hash(&conn,&a.id).unwrap().is_none());
        let entity_rows:i64=conn.query_row("SELECT COUNT(*) FROM module_pages WHERE id=?1",params![a.id],|r|r.get(0)).unwrap();
        assert_eq!(entity_rows,0);

        restore_page_references(&mut conn,&[snap]).unwrap();
        let pages=list_pages(&conn,&version.id,"zh").unwrap();
        assert_eq!(pages.iter().map(|p|p.reference_id.clone()).collect::<Vec<_>>(),
            vec![a.reference_id.clone(),b.reference_id.clone()]);
        assert_eq!(pages.iter().map(|p|p.position).collect::<Vec<_>>(),vec![0,1]);
        assert_eq!(pages[0].content_hash,"hash-a");
        // The resurrected entity regains a canonical content record
        // carrying the snapshot's hash AND its recorded fingerprint
        // (fingerprint port design §8): the snapshot carries the
        // fingerprints, so the resurrected entity re-enters exact
        // fingerprint reuse instead of dropping out of it.
        assert_eq!(page_content_hash(&conn,&a.id).unwrap().as_deref(),Some("hash-a"));
        let fingerprint:String=conn.query_row("SELECT fingerprint FROM module_page_contents WHERE page_id=?1",params![a.id],|r|r.get(0)).unwrap();
        assert_eq!(fingerprint,"fp-a");
    }

    #[test]
    fn restore_page_references_fails_atomically_when_the_group_is_gone() {
        let mut conn=Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let module=create_module(&conn,"M","").unwrap();
        let version=create_version(&conn,&module.id,VersionKind::Draft,None).unwrap();
        let a=append_page(&mut conn,&version.id,"zh","hash-a","A","").unwrap();
        let snap=snapshot_page_reference(&conn,&a.reference_id).unwrap().unwrap();
        delete_language(&mut conn,&version.id,"zh").unwrap();

        let err=restore_page_references(&mut conn,&[snap]).unwrap_err();
        assert!(err.to_string().contains("no longer exists"),"{err}");
        assert!(snapshot_page_reference(&conn,&a.reference_id).unwrap().is_none());
    }

    /// Build one version with language groups and fingerprinted
    /// pages for the whole-deck duplicate tests: `groups` is
    /// (language, fingerprints in reference order). Every page
    /// gets its own entity and content record — the sequence
    /// comparison reads fingerprints, never identities.
    fn deck_fixture_version(
        conn: &Connection,
        version_id: &str,
        module_id: &str,
        kind: &str,
        number: Option<&str>,
        groups: &[(&str, &[&str])],
    ) {
        conn.execute(
            "INSERT INTO module_versions VALUES(?1,?2,?3,?4,1,0,'')",
            params![version_id, module_id, kind, number],
        ).unwrap();
        for (language, fingerprints) in groups {
            let lang_id = format!("{version_id}-{language}");
            let group_id = format!("{lang_id}-group");
            conn.execute(
                "INSERT INTO module_language_contents VALUES(?1,?2,?3)",
                params![lang_id, version_id, language],
            ).unwrap();
            conn.execute(
                "INSERT INTO module_page_groups VALUES(?1,?2)",
                params![group_id, lang_id],
            ).unwrap();
            for (position, fingerprint) in fingerprints.iter().enumerate() {
                let page_id = format!("{lang_id}-p{position}");
                conn.execute(
                    "INSERT INTO module_pages(id,content_hash,title) VALUES(?1,?2,?3)",
                    params![page_id, format!("hash-{fingerprint}"), fingerprint],
                ).unwrap();
                conn.execute(
                    "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                     VALUES(?1,?2,?3,'','', '',1)",
                    params![page_id, format!("hash-{fingerprint}"), fingerprint],
                ).unwrap();
                conn.execute(
                    "INSERT INTO module_page_references(id,group_id,page_id,position) VALUES(?1,?2,?3,?4)",
                    params![format!("{page_id}-ref"), group_id, page_id, position as i64],
                ).unwrap();
            }
        }
    }

    fn deck_pages(spec: &[(&str, usize, &str)]) -> Vec<DeckSequencePage> {
        spec.iter()
            .map(|(language, block, fingerprint)| DeckSequencePage {
                fingerprint: fingerprint.to_string(),
                language: language.to_string(),
                block: *block,
            })
            .collect()
    }

    fn locked_entry(version_id: &str, language: &str) -> ModuleIndexEntry {
        ModuleIndexEntry {
            version_id: version_id.into(),
            language: language.into(),
            policy_json: "{\"mode\":\"locked\"}".into(),
            entry_json: "{}".into(),
        }
    }

    #[test]
    fn deck_duplicate_hits_the_same_sequence_in_the_same_language() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[("zh", &["fp-1", "fp-2", "fp-3"])]);
        let index = create_index(&mut conn, "既有索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "pin v1", &[locked_entry("v1", "zh")]).unwrap();

        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-2"), ("zh", 0, "fp-3"),
        ])).unwrap();
        let matched = report.matched.expect("the identical deck must hit its index");
        assert_eq!(matched.index_id, index);
        assert_eq!(matched.index_name, "既有索引");
        assert_eq!(matched.page_count, 3);
        assert_eq!(matched.branch, "main");
        assert!(!matched.published);
        assert_eq!(report.incomparable_indexes, 0);
    }

    #[test]
    fn deck_duplicate_misses_when_a_page_differs_or_order_changes() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[("zh", &["fp-1", "fp-2", "fp-3"])]);
        let index = create_index(&mut conn, "既有索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "pin v1", &[locked_entry("v1", "zh")]).unwrap();

        // One page differs: no hit, and page-level reuse is a
        // separate mechanism that this check must not disturb.
        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-x"), ("zh", 0, "fp-3"),
        ])).unwrap();
        assert!(report.matched.is_none());
        // Same pages in a different in-group order: no hit.
        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-2"), ("zh", 0, "fp-1"), ("zh", 0, "fp-3"),
        ])).unwrap();
        assert!(report.matched.is_none());
        // A page missing: no hit.
        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-2"),
        ])).unwrap();
        assert!(report.matched.is_none());
    }

    #[test]
    fn deck_duplicate_global_sort_is_isomorphic_across_blocks_and_languages() {
        // The review counterexample form (design V2 §3.2): two
        // blocks, each bilingual, pages interleaved in deck
        // order. A per-entry local language sort would flatten
        // the index side differently from the deck side; the
        // one global sort must land both on the same sequence,
        // so an index built from a deck is hit by that deck.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',2)", []).unwrap();
        deck_fixture_version(&conn, "va", "mod-a", "formal", Some("1.0.0"), &[
            ("zh", &["a-zh-1", "a-zh-2"]),
            ("en", &["a-en-1"]),
        ]);
        deck_fixture_version(&conn, "vb", "mod-b", "formal", Some("1.0.0"), &[
            ("zh", &["b-zh-1"]),
            ("en", &["b-en-1", "b-en-2"]),
        ]);
        let index = create_index(&mut conn, "双语双块索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "two blocks", &[
            locked_entry("va", "zh"),
            locked_entry("vb", "zh"),
        ]).unwrap();

        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "a-zh-1"), ("en", 0, "a-en-1"), ("zh", 0, "a-zh-2"),
            ("en", 1, "b-en-1"), ("zh", 1, "b-zh-1"), ("en", 1, "b-en-2"),
        ])).unwrap();
        let matched = report.matched.expect("the global sort must make both sides identical");
        assert_eq!(matched.index_id, index);
        assert_eq!(matched.page_count, 6);
    }

    #[test]
    fn deck_duplicate_compares_all_groups_of_the_resolved_version() {
        // The comparison domain is the resolved version's
        // actual groups — every one of them — never just the
        // group of the entry's stored language (amendment
        // note 3: compare over what the entry set resolves
        // to). The entry is stored for zh, but the version
        // also carries an en group; a deck spanning both
        // groups must hit, where a stored-language-only
        // domain would silently drop fp-3 and miss. (An
        // entry whose stored language the stored version
        // does not carry at all cannot be committed in the
        // first place — commit validates it — so the
        // language-fallback case reaches this comparison
        // only through resolution, whose output is exactly
        // these groups.)
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[
            ("zh", &["fp-1", "fp-2"]),
            ("en", &["fp-3"]),
        ]);
        let index = create_index(&mut conn, "全组索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "pin v1", &[locked_entry("v1", "zh")]).unwrap();

        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-2"), ("en", 0, "fp-3"),
        ])).unwrap();
        let matched = report.matched.expect("all groups of the resolved version form the domain");
        assert_eq!(matched.index_id, index);
        assert_eq!(matched.page_count, 3);
    }

    #[test]
    fn deck_duplicate_skips_an_index_with_a_fingerprintless_page() {
        // A resolved page with no canonical content record
        // carries no fingerprint: the index is incomparable
        // as a whole (design V2 §3.1) — it must not match, and
        // the skip must be counted, not silent.
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[("zh", &["fp-1"])]);
        conn.execute("INSERT INTO module_pages(id,content_hash,title) VALUES('bridged','hash-bridged','B')", []).unwrap();
        conn.execute(
            "INSERT INTO module_page_references(id,group_id,page_id,position) VALUES('bridged-ref','v1-zh-group','bridged',1)",
            [],
        ).unwrap();
        let index = create_index(&mut conn, "桥接索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "pin v1", &[locked_entry("v1", "zh")]).unwrap();

        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-2"),
        ])).unwrap();
        assert!(report.matched.is_none());
        assert_eq!(report.incomparable_indexes, 1);
    }

    #[test]
    fn deck_duplicate_pin_board_hit_reports_published_after_the_head_moves() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1),('mod-b','B','',2)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[("zh", &["fp-1", "fp-2"])]);
        deck_fixture_version(&conn, "v2", "mod-b", "formal", Some("1.0.0"), &[("zh", &["fp-9"])]);
        let index = create_index(&mut conn, "发布索引").unwrap();
        let first = commit_index_entries(&mut conn, &index, "main", "tester", "pin v1", &[locked_entry("v1", "zh")]).unwrap();
        set_index_pins(&mut conn, &index, &first, &[]).unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "move to v2", &[locked_entry("v2", "zh")]).unwrap();

        // The published board still presents v1's sequence.
        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-1"), ("zh", 0, "fp-2"),
        ])).unwrap();
        let matched = report.matched.expect("the pin board must still hit");
        assert_eq!(matched.index_id, index);
        assert!(matched.published);

        // The moved head presents v2's sequence, unpublished.
        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[
            ("zh", 0, "fp-9"),
        ])).unwrap();
        let matched = report.matched.expect("the moved head must hit");
        assert_eq!(matched.index_id, index);
        assert!(!matched.published);
    }

    #[test]
    fn deck_duplicate_never_matches_an_empty_sequence() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        conn.execute("INSERT INTO modules(id,name,description,created_ms) VALUES('mod-a','A','',1)", []).unwrap();
        deck_fixture_version(&conn, "v1", "mod-a", "formal", Some("1.0.0"), &[("zh", &[])]);
        let index = create_index(&mut conn, "空索引").unwrap();
        commit_index_entries(&mut conn, &index, "main", "tester", "pin empty", &[locked_entry("v1", "zh")]).unwrap();

        let report = find_duplicate_index_for_deck(&conn, &deck_pages(&[("zh", 0, "fp-1")])).unwrap();
        assert!(report.matched.is_none());
        let report = find_duplicate_index_for_deck(&conn, &[]).unwrap();
        assert!(report.matched.is_none());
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
        increment: Increment,
    ) -> Result<ModuleVersion, String> {
        formalize_version(&mut self.conn, version_id, increment).map_err(|e| e.to_string())
    }

    pub fn reorder_module_versions(
        &mut self,
        module_id: &str,
        moved_version_id: &str,
        ordered_version_ids: &[String],
        increment: Option<Increment>,
    ) -> Result<ModuleVersion, String> {
        reorder_versions(&mut self.conn, module_id, moved_version_id, ordered_version_ids, increment)
            .map_err(|e| e.to_string())
    }

    pub fn append_module_page(
        &mut self, version_id: &str, language: &str, content_hash: &str, title: &str, description: &str
    ) -> Result<Page, String> {
        append_page(&mut self.conn, version_id, language, content_hash, title, description).map_err(|e| e.to_string())
    }

    pub fn reference_module_page(&mut self, version_id: &str, language: &str, page_id: &str) -> Result<Page, String> {
        reference_page(&mut self.conn, version_id, language, page_id).map_err(|e| e.to_string())
    }

    /// Canonical page content, write entry (audit S5, line C): store
    /// the content bytes through the shared content-addressed file
    /// store primitive and create a page entity whose content record
    /// the canonical model itself owns. No legacy page row is created;
    /// the returned entity's content is served by
    /// `get_module_page_content` without touching the legacy store.
    pub fn append_module_page_content(&mut self, version_id: &str, language: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str) -> Result<Page, String> {
        let hash = self.file_put(bytes)?;
        let text_fp = crate::store::page_text_fp(bytes);
        let loose_fp = crate::store::page_loose_fp(bytes);
        append_page_with_content_full(&mut self.conn, version_id, language, &hash, fingerprint, &text_fp, &loose_fp, title, description, "").map_err(|e| e.to_string())
    }

    /// Canonical page content, write entry with speaker notes
    /// (line N1): like `append_module_page_content`, and the
    /// slide's speaker notes (讲稿) are recorded on the new
    /// entity's canonical content record in the same transaction.
    pub fn append_module_page_content_with_notes(&mut self, version_id: &str, language: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str, notes_text: &str) -> Result<Page, String> {
        let hash = self.file_put(bytes)?;
        let text_fp = crate::store::page_text_fp(bytes);
        let loose_fp = crate::store::page_loose_fp(bytes);
        append_page_with_content_full(&mut self.conn, version_id, language, &hash, fingerprint, &text_fp, &loose_fp, title, description, notes_text).map_err(|e| e.to_string())
    }

    /// Speaker notes (讲稿) on a page entity's canonical content
    /// record; None when the entity has no canonical record
    /// (record-less stock).
    pub fn get_module_page_notes_text(&self, page_id: &str) -> Result<Option<String>, String> {
        page_notes_text(&self.conn, page_id).map_err(|e| e.to_string())
    }

    /// Replace the speaker notes (讲稿) on a page entity's
    /// canonical content record (design V2 §1.4: the notes are
    /// part of the page's content identity -- the fingerprint
    /// hashes the notesSlide relationship target). The edit
    /// therefore rebuilds the stored content package with the
    /// new notes and recomputes all three fingerprints from
    /// the rebuilt bytes; the entity row's content pointer,
    /// the content record and the notes column move together.
    /// When the stored bytes cannot be rebuilt into a package
    /// carrying the new notes (unparseable stock, or a package
    /// shape the notes writer cannot extend), the notes are
    /// still recorded, but the fingerprints are blanked --
    /// marked pending recompute, and thereby excluded from
    /// exact fingerprint reuse -- instead of silently
    /// describing the old notes (§1.4's second option).
    /// Record-less entities keep having no record; the
    /// returned bool reports whether a record was updated.
    pub fn set_module_page_notes_text(&mut self, page_id: &str, notes_text: &str) -> Result<bool, String> {
        let Some(hash) = page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? else {
            return Ok(false);
        };
        let bytes = self.file_get(&hash)?;
        // The rebuild attempt: parse the stored package, and
        // when its slide does not already carry these notes,
        // write them in (creating the notes page when the
        // slide has none). Anything that does not survive this
        // round trip falls back to the pending mark below.
        enum Rebuilt {
            Unchanged,
            Package(Vec<u8>, String),
            Failed,
        }
        let rebuilt = (|| {
            let mut package = match crate::pptx::Package::load(&bytes) {
                Ok(p) => p,
                Err(_) => return Rebuilt::Failed,
            };
            let slides = match crate::pptx::slides(&package) {
                Ok(s) => s,
                Err(_) => return Rebuilt::Failed,
            };
            if slides.len() != 1 {
                return Rebuilt::Failed;
            }
            if crate::text::notes_text(&package, &slides[0].part) == notes_text {
                return Rebuilt::Unchanged;
            }
            if !crate::pptx::set_notes_text_or_create(&mut package, 0, notes_text) {
                return Rebuilt::Failed;
            }
            let new_slides = match crate::pptx::slides(&package) {
                Ok(s) => s,
                Err(_) => return Rebuilt::Failed,
            };
            if new_slides.len() != 1 {
                return Rebuilt::Failed;
            }
            let fingerprint = new_slides[0].fingerprint.clone();
            match package.to_bytes() {
                Ok(new_bytes) => Rebuilt::Package(new_bytes, fingerprint),
                Err(_) => Rebuilt::Failed,
            }
        })();
        match rebuilt {
            Rebuilt::Package(new_bytes, fingerprint) => {
                let text_fp = crate::store::page_text_fp(&new_bytes);
                let loose_fp = crate::store::page_loose_fp(&new_bytes);
                let new_hash = self.file_put(&new_bytes)?;
                replace_page_notes(
                    &mut self.conn, page_id, &new_hash, &fingerprint, &text_fp, &loose_fp, notes_text,
                ).map_err(|e| e.to_string())?;
            }
            Rebuilt::Unchanged => {
                // The package already carries these notes, so
                // its recorded fingerprint already describes
                // them; only the recorded column can be behind.
                set_page_notes_text(&self.conn, page_id, notes_text).map_err(|e| e.to_string())?;
            }
            Rebuilt::Failed => {
                mark_page_fingerprint_pending(&self.conn, page_id, notes_text)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(true)
    }

    /// Canonical page content, edit entry: replace the shared
    /// entity's content bytes. The entity keeps its identity and every
    /// referencing version observes the new content (handover §6.3);
    /// after this call the entity's content is canonical-owned even
    /// when it was born through the retired legacy bridge. Returns
    /// the new content hash.
    ///
    /// The fingerprint is NEVER taken from the caller
    /// (fingerprint freshness, design V2 §1.3 + review item
    /// 1-2): the constraint lives here, on the
    /// replace_page_content chain, because `set_page_content`
    /// is the content record's sole writer and sits on this
    /// very chain -- what must not happen is a content change
    /// flowing through with a stale or empty fingerprint, and
    /// this entry is where that is decided. All three
    /// fingerprints are recomputed from the very bytes being
    /// stored (the `fingerprint` parameter remains in the
    /// signature for wire compatibility and is ignored), and
    /// the recorded speaker notes re-project from the new
    /// package in the same edit, so the notes column cannot
    /// keep describing the previous package. Bytes that do not
    /// parse as a single-slide package are rejected: their
    /// fingerprint cannot be recomputed, and silently keeping
    /// the old one is exactly the divergence the rule forbids.
    pub fn update_module_page_content(&mut self, page_id: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str) -> Result<String, String> {
        let _ = fingerprint;
        let package = crate::pptx::Package::load(bytes).map_err(|e| e.to_string())?;
        let slides = crate::pptx::slides(&package).map_err(|e| e.to_string())?;
        if slides.len() != 1 {
            return Err(format!(
                "页面内容包必须恰好包含一页（实际 {} 页），拒绝写入",
                slides.len()
            ));
        }
        let fingerprint = slides[0].fingerprint.clone();
        let text_fp = crate::store::page_text_fp(bytes);
        let loose_fp = crate::store::page_loose_fp(bytes);
        let notes = crate::text::notes_text(&package, &slides[0].part);
        let hash = self.file_put(bytes)?;
        replace_page_content_full(
            &mut self.conn, page_id, &hash, &fingerprint, &text_fp, &loose_fp, title, description,
        ).map_err(|e| e.to_string())?;
        // The stored package is the content truth: the
        // recorded notes re-project from it in the same edit.
        // A route-level notes field, when also sent, is
        // applied afterwards by set_module_page_notes_text and
        // wins over this projection.
        set_page_notes_text(&self.conn, page_id, &notes).map_err(|e| e.to_string())?;
        Ok(hash)
    }

    /// Canonical whole-deck editor save (#106 canonical trio,
    /// line VN): land one full editor deck back onto ONE
    /// language group of a DRAFT module version, in one
    /// transaction. This is the whole-deck counterpart of
    /// `update_module_page_content` — the editor's changes are
    /// deck-shaped (slides added, deleted, reordered, edited
    /// anywhere), so the landing reconciles the edited deck
    /// against the group the session opened on:
    ///
    /// - `base` is that opening stamp: the group's
    ///   (reference_id, page_id, content_hash) sequence as the
    ///   editor loaded it. The group's current sequence must
    ///   still equal it, or the save refuses — the stamp gate,
    ///   the same protection the legacy editor's overwrite
    ///   landing runs, here enforced in core so no caller can
    ///   skip it.
    /// - A slide whose exact fingerprint matches a base page
    ///   (in order, duplicates included) keeps that page
    ///   entity untouched — content AND notes are unchanged
    ///   by construction, the fingerprint hashing the
    ///   notesSlide with the slide (design V2 §1.4).
    /// - A changed slide pairs with the still-unmatched base
    ///   page AT THE SAME POSITION and replaces that entity's
    ///   content in place (handover §6.3: the entity keeps its
    ///   identity, every referencing version observes the new
    ///   content — the single-page content replace's own
    ///   semantics). Pairing never crosses positions: a slide
    ///   whose position shifted is NOT guessed onto a
    ///   different entity; it lands as a new entity and the
    ///   shifted base references are removed, so a shared
    ///   entity elsewhere can never silently receive another
    ///   slide's content.
    /// - Remaining edited slides are born as new page
    ///   entities (the import landing's title/description
    ///   extraction); remaining base references are deleted —
    ///   references only, never the entities (§2.6).
    ///
    /// Every content write recomputes all three fingerprints
    /// from the very bytes being stored and re-projects the
    /// recorded notes from the stored package, through the
    /// same primitives `update_module_page_content` uses —
    /// the fingerprint freshness rule (design V2 §1.3) holds
    /// for deck saves exactly as for single-page edits.
    /// Formal versions refuse: editing one is save-as-new-
    /// draft at the client, never an in-place rewrite.
    pub fn save_module_version_editor_deck(
        &mut self,
        version_id: &str,
        language: &str,
        deck_bytes: &[u8],
        base: &[(String, String, String)],
    ) -> Result<EditorDeckSaveOutcome, String> {
        let version = self
            .get_module_version(version_id)?
            .ok_or_else(|| "版本不存在".to_string())?;
        if version.kind != VersionKind::Draft {
            return Err("正式版本不能整稿覆盖保存".to_string());
        }
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty() {
            return Err("language 参数不能为空".to_string());
        }
        // The edited deck, split into the single-page packages
        // the canonical content channel stores.
        let deck = crate::pptx::Package::load(deck_bytes).map_err(|e| e.to_string())?;
        let deck_slides = crate::pptx::slides(&deck).map_err(|e| e.to_string())?;
        if deck_slides.is_empty() {
            return Err("编辑器交回了空稿，拒绝保存".to_string());
        }
        let singles = crate::pptx::split(&deck).map_err(|e| e.to_string())?;
        if singles.len() != deck_slides.len() {
            return Err("编辑器交回的稿件拆页数不一致，拒绝保存".to_string());
        }
        // Per-slide write payloads, computed from the singles
        // themselves (the fingerprint is the single's own, as
        // `update_module_page_content` computes it).
        struct SlideWrite {
            bytes: Vec<u8>,
            fingerprint: String,
            text_fp: String,
            loose_fp: String,
            notes: String,
            title: String,
            description: String,
        }
        let mut writes: Vec<SlideWrite> = Vec::with_capacity(singles.len());
        for single in &singles {
            let bytes = single.to_bytes().map_err(|e| e.to_string())?;
            let slides = crate::pptx::slides(single).map_err(|e| e.to_string())?;
            let slide = slides
                .first()
                .ok_or_else(|| "拆页结果缺页，拒绝保存".to_string())?;
            let xml = single.get_text(&slide.part).map_err(|e| e.to_string())?;
            writes.push(SlideWrite {
                text_fp: crate::store::page_text_fp(&bytes),
                loose_fp: crate::store::page_loose_fp(&bytes),
                notes: crate::text::notes_text(single, &slide.part),
                title: crate::text::slide_title(&xml),
                description: crate::text::slide_desc(&xml),
                fingerprint: slide.fingerprint.clone(),
                bytes,
            });
        }
        // The stamp gate: the group as it stands must still be
        // the group the editor opened on.
        let current = self.list_module_pages(version_id, &language)?;
        let stamp_ok = current.len() == base.len()
            && current.iter().zip(base.iter()).all(|(page, stamp)| {
                page.reference_id == stamp.0
                    && page.id == stamp.1
                    && page.content_hash == stamp.2
            });
        if !stamp_ok {
            return Err(
                "这一版本在你编辑期间已被其他窗口修改，覆盖保存已拒绝；请另存为新草稿"
                    .to_string(),
            );
        }
        // Reconciliation plan (pure): fingerprint pass first,
        // then same-position pairing of what is left.
        let mut base_used = vec![false; current.len()];
        let mut assignment: Vec<Option<usize>> = vec![None; writes.len()];
        let mut kept = 0usize;
        {
            let mut by_fp: std::collections::HashMap<
                &str,
                std::collections::VecDeque<usize>,
            > = std::collections::HashMap::new();
            for (j, page) in current.iter().enumerate() {
                if !page.fingerprint.is_empty() {
                    by_fp.entry(page.fingerprint.as_str()).or_default().push_back(j);
                }
            }
            for (i, w) in writes.iter().enumerate() {
                if w.fingerprint.is_empty() {
                    continue;
                }
                if let Some(queue) = by_fp.get_mut(w.fingerprint.as_str()) {
                    if let Some(j) = queue.pop_front() {
                        assignment[i] = Some(j);
                        base_used[j] = true;
                        kept += 1;
                    }
                }
            }
        }
        // Same-position pairing for what the fingerprint pass
        // left: a slide pairs with the base page at its own
        // index ONLY when their fingerprints differ (a changed
        // slide). An equal-fingerprint slide the pass did not
        // claim is a surplus copy (the user duplicated a
        // slide): it must land as a new entity, never as a
        // rewrite of the page that happens to stand at its
        // index. An empty fingerprint on either side (the
        // pending-recompute stock) counts as differing — the
        // pairing heals it, the write recomputing all three
        // fingerprints from the stored bytes.
        let mut modified = 0usize;
        for i in 0..writes.len() {
            if assignment[i].is_none()
                && i < current.len()
                && !base_used[i]
                && writes[i].fingerprint != current[i].fingerprint
            {
                assignment[i] = Some(i);
                base_used[i] = true;
                modified += 1;
            }
        }
        let added = assignment.iter().filter(|a| a.is_none()).count();
        let removed = base_used.iter().filter(|u| !**u).count();
        // Which slides the fingerprint pass claimed (their
        // content stands; nothing is written for them).
        let kept_slide: Vec<bool> = writes
            .iter()
            .enumerate()
            .map(|(i, w)| {
                assignment[i].is_some_and(|j| {
                    !w.fingerprint.is_empty() && current[j].fingerprint == w.fingerprint
                })
            })
            .collect();
        // Content-addressed writes land before the transaction
        // opens (the import landing's order): a failed save
        // leaves at worst orphaned blobs for the storage GC,
        // never a half-written group.
        let mut hashes: Vec<String> = Vec::with_capacity(writes.len());
        for (i, w) in writes.iter().enumerate() {
            if kept_slide[i] {
                hashes.push(String::new());
            } else {
                hashes.push(self.file_put(&w.bytes)?);
            }
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let (_, group) = ensure_language_group(&tx, version_id, &language)
            .map_err(|e| e.to_string())?;
        let mut final_refs: Vec<String> = Vec::with_capacity(writes.len());
        for (i, w) in writes.iter().enumerate() {
            match assignment[i] {
                Some(j) if kept_slide[i] => {
                    // Kept: entity and reference stand untouched.
                    final_refs.push(current[j].reference_id.clone());
                }
                Some(j) => {
                    // Modified in place: the entity keeps its
                    // identity and its recorded titles (the
                    // editor edits content, not the entity's
                    // metadata); content, fingerprints and the
                    // notes projection move together, exactly
                    // as `update_module_page_content` moves
                    // them.
                    let page = &current[j];
                    update_page(&tx, &page.id, &hashes[i], &page.title, &page.description)
                        .map_err(|e| e.to_string())?;
                    set_page_content_full(
                        &tx,
                        &page.id,
                        &hashes[i],
                        &w.fingerprint,
                        &w.text_fp,
                        &w.loose_fp,
                    )
                    .map_err(|e| e.to_string())?;
                    set_page_notes_text(&tx, &page.id, &w.notes)
                        .map_err(|e| e.to_string())?;
                    final_refs.push(page.reference_id.clone());
                }
                None => {
                    let page = append_page_with_content_tx(
                        &tx,
                        version_id,
                        &language,
                        &hashes[i],
                        &w.fingerprint,
                        &w.text_fp,
                        &w.loose_fp,
                        &w.title,
                        &w.description,
                        &w.notes,
                    )
                    .map_err(|e| e.to_string())?;
                    final_refs.push(page.reference_id);
                }
            }
        }
        for (j, page) in current.iter().enumerate() {
            if !base_used[j] {
                tx.execute(
                    "DELETE FROM module_page_references WHERE id=?1",
                    rusqlite::params![page.reference_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        // Final order = the edited deck's order (the same
        // two-phase offset rewrite `reorder_pages` performs,
        // on this transaction).
        let offset = final_refs.len() as i64 + 1;
        tx.execute(
            "UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",
            rusqlite::params![group.id, offset],
        )
        .map_err(|e| e.to_string())?;
        for (position, reference_id) in final_refs.iter().enumerate() {
            tx.execute(
                "UPDATE module_page_references SET position=?2 WHERE id=?1 AND group_id=?3",
                rusqlite::params![reference_id, position as i64, group.id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        let pages = self.list_module_pages(version_id, &language)?;
        Ok(EditorDeckSaveOutcome {
            version_id: version_id.to_string(),
            language,
            page_count: pages.len(),
            kept,
            modified,
            added,
            removed,
            pages,
        })
    }

    /// Canonical page content, read entry: bytes come from the
    /// entity's canonical content record, and from nowhere else.
    /// An entity without a record has no readable content through
    /// this entry. Stock entities born through the retired legacy
    /// bridge kept their content in a legacy `pages` row under the
    /// same id and were served by a read fallback here; the bridge
    /// was demolished in phase 6 (line R13, ruling D8: the bridged
    /// stock is abandoned, not materialized), so no fallback
    /// remains. An edit through `update_module_page_content`
    /// gives such an entity a canonical record, after which it
    /// reads normally.
    pub fn get_module_page_content(&self, page_id: &str) -> Result<Option<Vec<u8>>, String> {
        match page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? {
            Some(hash) => Ok(Some(self.file_get(&hash)?)),
            None => Ok(None),
        }
    }

    pub fn copy_module_version(&mut self, source_version_id: &str, target_module_id: &str, kind: VersionKind, number: Option<&str>) -> Result<ModuleVersion, String> {
        copy_version(&mut self.conn, source_version_id, target_module_id, kind, number).map_err(|e| e.to_string())
    }

    pub fn reorder_module_pages(
        &mut self,
        version_id: &str,
        language: &str,
        ordered_reference_ids: &[String],
    ) -> Result<(), String> {
        reorder_pages(&mut self.conn, version_id, language, ordered_reference_ids)
            .map_err(|e| e.to_string())
    }

    pub fn merge_module_versions(
        &mut self,
        request: &VersionMergeRequest,
    ) -> Result<VersionMergeOutcome, String> {
        merge_versions(&mut self.conn, request).map_err(|e| e.to_string())
    }

    pub fn merge_module(
        &mut self,
        request: &ModuleMergeRequest,
    ) -> Result<ModuleMergeOutcome, String> {
        merge_modules(&mut self.conn, request).map_err(|e| e.to_string())
    }

    /// Read-only simple-bind probe (line YO): the #30 drop's
    /// eligibility check — writes nothing.
    pub fn simple_bind_check(
        &self,
        source_module_id: &str,
        target_module_id: &str,
    ) -> Result<SimpleBindProbe, String> {
        simple_bind_probe(&self.conn, source_module_id, target_module_id).map_err(|e| e.to_string())
    }

    pub fn merge_module_simple_bind(
        &mut self,
        request: &ModuleMergeRequest,
    ) -> Result<SimpleBindOutcome, String> {
        merge_modules_simple_bind(&mut self.conn, request).map_err(|e| e.to_string())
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

    /// Append one canonical export to the index's ledger
    /// (line YQ): called by the export seat only after the
    /// file has actually been written.
    pub fn record_module_index_export(
        &self,
        index_id: &str,
        kind: &str,
        file_name: &str,
        byte_count: i64,
    ) -> Result<ModuleIndexExport, String> {
        record_index_export(&self.conn, index_id, kind, file_name, byte_count)
            .map_err(|e| e.to_string())
    }

    pub fn list_module_index_exports(
        &self,
        index_id: &str,
    ) -> Result<Vec<ModuleIndexExport>, String> {
        list_index_exports(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Create a lightweight assembly (line ZC) from page
    /// entities in the given order.
    pub fn create_module_assembly(
        &mut self,
        name: &str,
        page_ids: &[String],
    ) -> Result<ModuleAssembly, String> {
        create_assembly(&mut self.conn, name, page_ids).map_err(|e| e.to_string())
    }

    pub fn list_module_assemblies(&self) -> Result<Vec<ModuleAssembly>, String> {
        list_assemblies(&self.conn).map_err(|e| e.to_string())
    }

    pub fn get_module_assembly(
        &self,
        assembly_id: &str,
    ) -> Result<Option<ModuleAssemblyDetail>, String> {
        get_assembly(&self.conn, assembly_id).map_err(|e| e.to_string())
    }

    pub fn rename_module_version(
        &self,
        version_id: &str,
        name: &str,
    ) -> Result<ModuleVersion, String> {
        rename_version(&self.conn, version_id, name).map_err(|e| e.to_string())
    }

    pub fn rename_module_assembly(
        &self,
        assembly_id: &str,
        name: &str,
    ) -> Result<ModuleAssembly, String> {
        rename_assembly(&self.conn, assembly_id, name).map_err(|e| e.to_string())
    }

    pub fn reorder_module_assembly(
        &mut self,
        assembly_id: &str,
        ordered_page_ids: &[String],
    ) -> Result<ModuleAssemblyDetail, String> {
        reorder_assembly(&mut self.conn, assembly_id, ordered_page_ids)
            .map_err(|e| e.to_string())
    }

    pub fn delete_module_assembly(&self, assembly_id: &str) -> Result<(), String> {
        delete_assembly(&self.conn, assembly_id).map_err(|e| e.to_string())
    }

    /// The assembly as one deck (line ZC): each reference's
    /// page package in reference order through the standing
    /// assembly engine — the same material caliber the
    /// canonical export seats spend (one single-page package
    /// per page, notes riding each page's own package). A
    /// reference whose content is gone fails the whole
    /// export, as an unresolvable entry fails an index
    /// materialization.
    pub fn module_assembly_deck_bytes(&self, assembly_id: &str) -> Result<Vec<u8>, String> {
        let detail = self
            .get_module_assembly(assembly_id)?
            .ok_or_else(|| "拼装不存在".to_string())?;
        if detail.pages.is_empty() {
            return Err("拼装里没有页面".to_string());
        }
        let mut pkgs = Vec::with_capacity(detail.pages.len());
        for page in &detail.pages {
            let bytes = self
                .get_module_page_content(&page.page_id)?
                .ok_or_else(|| format!("页面内容不存在：{}", page.page_id))?;
            pkgs.push(crate::pptx::Package::load(&bytes).map_err(|e| e.to_string())?);
        }
        let assembled = crate::assemble::assemble(&pkgs).map_err(|e| e.to_string())?;
        assembled.to_bytes().map_err(|e| e.to_string())
    }

    /// The index's lineage in both directions (line YQ).
    pub fn module_index_lineage(
        &self,
        index_id: &str,
    ) -> Result<ModuleIndexLineage, String> {
        index_lineage(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Record that `index_id` was derived from another
    /// index of this library (line YW: the create-from-
    /// template finish writes kind "template" through
    /// here; the frozen-copy landing writes its own kind
    /// inside its landing transaction). The source's name
    /// is recorded verbatim, so the provenance survives
    /// the source's rename or deletion.
    pub fn record_module_index_lineage(
        &self,
        index_id: &str,
        source_index_id: &str,
        source_index_name: &str,
        kind: &str,
    ) -> Result<(), String> {
        record_index_lineage(
            &self.conn,
            index_id,
            source_index_id,
            source_index_name,
            kind,
        )
        .map_err(|e| e.to_string())
    }

    /// The canonical search (line VL): modules, indexes
    /// and page entities of the canonical model as
    /// first-class hits. The base-language order is the
    /// persisted one — the same store the settings card
    /// writes — and only resolves module covers.
    pub fn search_module_model(
        &self,
        query: &str,
        requested_language: &str,
    ) -> Result<Vec<ModuleSearchHit>, String> {
        let order = self.base_lang_order();
        search_module_model(&self.conn, query, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    pub fn update_module_index(&self, index_id: &str, name: &str, folder_id: &str, note: &str) -> Result<(), String> {
        update_index(&self.conn, index_id, name, folder_id, note).map_err(|e| e.to_string())
    }

    pub fn reseat_module_indexes(&mut self, ordered_ids: &[String]) -> Result<(), String> {
        reseat_indexes(&mut self.conn, ordered_ids).map_err(|e| e.to_string())
    }

    pub fn delete_module_index(&mut self, index_id: &str) -> Result<(), String> {
        delete_index(&mut self.conn, index_id).map_err(|e| e.to_string())
    }


    pub fn update_module_record(&self, module_id: &str, name: &str, description: &str) -> Result<(), String> {
        update_module(&self.conn, module_id, name, description).map_err(|e| e.to_string())
    }

    pub fn update_module_folder(&self, module_id: &str, folder_id: &str) -> Result<(), String> {
        set_module_folder(&self.conn, module_id, folder_id).map_err(|e| e.to_string())
    }

    pub fn reseat_modules(&self, ids: &[String], before_id: Option<&str>) -> Result<(), String> {
        reseat_modules(&self.conn, ids, before_id).map_err(|e| e.to_string())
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

    /// Every language present as canonical content (see
    /// `list_content_languages`): the settings base card's
    /// not-yet-ranked source. A read failure reads as no
    /// content languages — the card simply shows no
    /// not-yet-ranked section.
    pub fn module_content_languages(&self) -> Vec<String> {
        list_content_languages(&self.conn).unwrap_or_default()
    }

    pub fn resolve_module_language(
        &self,
        version_id: &str,
        requested_language: &str,
        base_languages: &[String],
    ) -> Result<Option<LanguageContent>, String> {
        resolve_language(&self.conn, version_id, requested_language, base_languages)
            .map_err(|e| e.to_string())
    }

    /// Unified display-language resolution for canonical page reads
    /// (handover §3.3): the requested language wins when the version
    /// has it; otherwise the global base-language order is walked in
    /// order — the caller's explicit `base_languages` when supplied,
    /// else the persisted `base_languages` setting (the same store
    /// the settings card writes, read through `base_lang_order`, so
    /// the canonical model and the settings UI share one ranking).
    /// Only when neither yields a language the version actually has
    /// is the result None (missing). Read-only: resolution never
    /// creates language content or page groups.
    pub fn resolve_module_language_with_fallback(
        &self,
        version_id: &str,
        requested_language: &str,
        base_languages: Option<&[String]>,
    ) -> Result<Option<LanguageContent>, String> {
        match base_languages {
            Some(order) => {
                self.resolve_module_language(version_id, requested_language, order)
            }
            None => {
                let order = self.base_lang_order();
                self.resolve_module_language(version_id, requested_language, &order)
            }
        }
    }

    pub fn ensure_module_language(&self, version_id: &str, language: &str) -> Result<(LanguageContent, PageGroup), String> {
        ensure_language_group(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn get_module_version_for_page(&self, page_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_module_version_for_page(&self.conn, page_id).map_err(|e| e.to_string())
    }
    pub fn get_module_versions_for_page(&self, page_id: &str) -> Result<Vec<ModuleVersion>, String> {
        get_module_versions_for_page(&self.conn, page_id).map_err(|e| e.to_string())
    }
    pub fn get_module_version_for_page_reference(&self, reference_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_module_version_for_reference(&self.conn, reference_id).map_err(|e| e.to_string())
    }

    pub fn update_module_page(
        &self,
        page_id: &str,
        content_hash: &str,
        title: &str,
        description: &str,
    ) -> Result<(), String> {
        // Metadata edit entry (fingerprint freshness, line
        // P5-1): the caller asserts the entity's content
        // pointer without sending bytes. When the entity owns
        // a canonical content record, the asserted hash must
        // be the record's own -- anything else would fork the
        // entity row from its content record (their hashes
        // would diverge with no fingerprint able to say which
        // is current). Moving the pointer at new bytes is the
        // content-edit chain's job (update_module_page_content),
        // never this entry's. Entities without a record
        // (record-less stock) carry no second hash to
        // diverge from and pass unchecked.
        if let Some(recorded) = page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? {
            if recorded != content_hash {
                return Err(
                    "内容哈希与页面现有内容记录不一致：更换内容请走内容编辑入口".to_string(),
                );
            }
        }
        update_page(&self.conn, page_id, content_hash, title, description).map_err(|e| e.to_string())
    }

    pub fn delete_module_page_reference(&mut self, reference_id: &str) -> Result<(), String> {
        delete_page(&mut self.conn, reference_id).map_err(|e| e.to_string())
    }

    /// Capture one page reference (identity, group, position and
    /// entity fields) for operation accounting / undo snapshots.
    pub fn snapshot_module_page_reference(&self,reference_id:&str)->Result<Option<PageReferenceSnapshot>,String>{
        snapshot_page_reference(&self.conn,reference_id).map_err(|e|e.to_string())
    }

    /// Restore page references captured earlier, with their original
    /// IDs, groups and positions, in one transaction (history
    /// undo/redo primitive). See `restore_page_references`.
    pub fn restore_module_page_references(&mut self,snapshots:&[PageReferenceSnapshot])->Result<(),String>{
        restore_page_references(&mut self.conn,snapshots).map_err(|e|e.to_string())
    }

    pub fn delete_module_language(&mut self, version_id: &str, language: &str) -> Result<(), String> {
        delete_language(&mut self.conn, version_id, language).map_err(|e| e.to_string())
    }

    /// Revise the language of a module's only page group
    /// (user ruling 2026-12-06 23:35). See `revise_language`.
    pub fn revise_module_language(
        &mut self,
        version_id: &str,
        new_language: &str,
    ) -> Result<LanguageContent, String> {
        revise_language(&mut self.conn, version_id, new_language).map_err(|e| e.to_string())
    }



    pub fn delete_module_version(&mut self, version_id: &str) -> Result<(), String> {
        delete_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    /// Move selected versions into the recycle bin atomically after
    /// validating all invariants (deletion is a state change, not
    /// physical removal).
    pub fn delete_module_versions(&mut self, version_ids: &[String]) -> Result<(), String> {
        delete_versions(&mut self.conn, version_ids).map_err(|e| e.to_string())
    }

    pub fn list_trashed_module_versions(&self, module_id: &str) -> Result<Vec<ModuleVersion>, String> {
        list_trashed_versions(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn restore_module_version(&mut self, version_id: &str) -> Result<VersionRestoreOutcome, String> {
        restore_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn purge_module_version(&mut self, version_id: &str) -> Result<(), String> {
        purge_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn purge_module_versions(&mut self, version_ids: &[String]) -> Result<(), String> {
        purge_versions(&mut self.conn, version_ids).map_err(|e| e.to_string())
    }

    /// Move a whole module into the recycle bin atomically:
    /// every active version goes into the version bin under
    /// one batch stamp, exempt from the last-formal-version
    /// invariant that constrains version deletion inside a
    /// living module (line XT-1, gap G5). See `delete_module`.
    pub fn delete_module_record(&mut self, module_id: &str) -> Result<(), String> {
        delete_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// List the modules currently in the recycle bin, most
    /// recently trashed first.
    pub fn list_trashed_module_records(&self) -> Result<Vec<TrashedModule>, String> {
        list_trashed_modules(&self.conn).map_err(|e| e.to_string())
    }

    /// Restore a whole module from the recycle bin: exactly
    /// the versions its trash batch carried in come back.
    pub fn restore_module_record(&mut self, module_id: &str) -> Result<ModuleRestoreOutcome, String> {
        restore_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Permanently remove a module in the recycle bin, with
    /// all its versions, groups and references; page entities
    /// left without any reference anywhere are collected.
    pub fn purge_module_record(&mut self, module_id: &str) -> Result<(), String> {
        purge_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Build new modules out of existing page references
    /// (line XT-2, gaps G1/G2): PerPage builds one
    /// single-page module per reference, Group builds one
    /// module holding every selected page in its own source
    /// language's group. Built versions follow their source
    /// versions' kind. See `create_modules_from_refs`.
    pub fn create_modules_from_refs(
        &mut self,
        reference_ids: &[String],
        mode: RefsModuleMode,
        group_id: &str,
        folder_id: &str,
    ) -> Result<CreateModulesFromRefsOutcome, String> {
        create_modules_from_refs(&mut self.conn, reference_ids, mode, group_id, folder_id)
            .map_err(|e| e.to_string())
    }

    /// Combine whole modules into one new module, sources
    /// preserved (line XT-2, gap G3). See
    /// `combine_modules_into_new` — the opposite of
    /// `merge_modules`, never a substitute for it.
    pub fn combine_modules_into_new(
        &mut self,
        source_module_ids: &[String],
    ) -> Result<CombineModulesOutcome, String> {
        combine_modules_into_new(&mut self.conn, source_module_ids).map_err(|e| e.to_string())
    }

    /// Storage-layer orphan reclamation (page reference spec §2.6):
    /// collect page entities that no longer have any reference
    /// anywhere. Reference deletion itself never collects entities.
    pub fn collect_orphaned_module_pages(&mut self) -> Result<usize, String> {
        collect_orphaned_pages(&mut self.conn).map_err(|e| e.to_string())
    }

    /// The modules a manual page merge touches: every module
    /// with a version referencing the winner or the loser
    /// (design V2 §2.3). The server route checks publish on
    /// each of these before calling `merge_module_pages`; the
    /// local dispatch is the operator's own library and calls
    /// the merge directly (main-chat amendment note 2 on V2
    /// §2.3: one decision logic, permission evaluated where
    /// an identity exists).
    pub fn page_merge_affected_module_ids(&self, winner_id: &str, loser_id: &str) -> Result<Vec<String>, String> {
        page_merge_affected_module_ids(&self.conn, winner_id, loser_id).map_err(|e| e.to_string())
    }

    /// Manually merge one page entity into another (design V2
    /// §2): references repoint, a merge record is written,
    /// the loser entity is kept. See `merge_pages`.
    pub fn merge_module_pages(&mut self, winner_id: &str, loser_id: &str, author: &str) -> Result<PageMergeOutcome, String> {
        let order = self.base_lang_order();
        merge_pages(&mut self.conn, winner_id, loser_id, author, &order).map_err(|e| e.to_string())
    }

    /// Undo one recorded page merge (design V2 §2.5). See
    /// `unmerge_pages`.
    pub fn unmerge_module_pages(&mut self, merge_id: &str) -> Result<PageUnmergeOutcome, String> {
        unmerge_pages(&mut self.conn, merge_id).map_err(|e| e.to_string())
    }

    /// Read one recorded page merge by its record ID.
    pub fn get_module_page_merge(&self, merge_id: &str) -> Result<Option<PageMergeRecord>, String> {
        get_page_merge(&self.conn, merge_id).map_err(|e| e.to_string())
    }

    /// The canonical page-merge confirmation's data for two
    /// page entities (line VI): both sides resolved through
    /// the merge chain, the recommended winner, and the
    /// published-pin verdict. See `module_page_merge_preview`.
    pub fn module_page_merge_preview(
        &self,
        a_id: &str,
        b_id: &str,
    ) -> Result<ModulePageMergePreview, String> {
        let order = self.base_lang_order();
        module_page_merge_preview(&self.conn, a_id, b_id, &order).map_err(|e| e.to_string())
    }

    /// Suspected same-page pairs over canonical page
    /// entities (line VI): different content fingerprints
    /// sharing a loose signal. Hint only. See
    /// `suspected_module_page_pairs`.
    pub fn suspected_module_page_pairs(&self) -> Result<Vec<ModuleSuspectedPair>, String> {
        suspected_module_page_pairs(&self.conn).map_err(|e| e.to_string())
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

    pub fn read_module_index_entries_resolved(&self, commit_id: &str) -> Result<Vec<ModuleIndexEntry>, String> {
        self.read_module_index_entries_resolved_for_language(commit_id, None)
    }

    /// Resolved index read for one display language (ruling
    /// 2026-12-06 00:09): follow-latest entries pick the latest
    /// formal version per language, falling back through the
    /// persisted global base-language order — `base_lang_order`, the
    /// same setting the settings card writes and the unified page
    /// read (`resolve_module_language_with_fallback`) reads.
    pub fn read_module_index_entries_resolved_for_language(
        &self,
        commit_id: &str,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        let order = self.base_lang_order();
        read_index_entries_resolved_for_language(&self.conn, commit_id, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    pub fn latest_active_formal_module_version(&self, module_id: &str) -> Result<Option<ModuleVersion>, String> {
        latest_active_formal_version(&self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Pin a formal version as the module's in-use version
    /// (line YC); see `set_module_in_use_pin`.
    pub fn set_module_in_use_pin(
        &mut self,
        module_id: &str,
        version_id: &str,
    ) -> Result<Module, String> {
        set_module_in_use_pin(&mut self.conn, module_id, version_id).map_err(|e| e.to_string())
    }

    /// Clear the module's in-use pin, back to the automatic
    /// 保持最新 derivation (line YC); see
    /// `clear_module_in_use_pin`.
    pub fn clear_module_in_use_pin(&mut self, module_id: &str) -> Result<Module, String> {
        clear_module_in_use_pin(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn latest_active_formal_module_version_for_language(
        &self,
        module_id: &str,
        requested_language: &str,
    ) -> Result<Option<LanguageLatestResolution>, String> {
        let order = self.base_lang_order();
        latest_active_formal_version_for_language(&self.conn, module_id, requested_language, &order)
            .map_err(|e| e.to_string())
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

    /// The read-only two-commit comparison behind the
    /// history face's 对比 view (line YV); see
    /// `diff_index_commits`.
    pub fn diff_module_index_commits(&self, from_commit_id: &str, to_commit_id: &str) -> Result<IndexCommitDiff, String> {
        diff_index_commits(&self.conn, from_commit_id, to_commit_id).map_err(|e| e.to_string())
    }

    pub fn list_module_index_branches(&self, index_id: &str) -> Result<Vec<(String, Option<String>)>, String> {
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

    /// Plan a branch merge without writing (line YU): see
    /// `plan_index_branch_merge`.
    pub fn plan_module_index_branch_merge(
        &self,
        index_id: &str,
        target_branch: &str,
        source_branch: &str,
    ) -> Result<IndexBranchMergePlan, String> {
        plan_index_branch_merge(&self.conn, index_id, target_branch, source_branch)
            .map_err(|e| e.to_string())
    }

    /// Merge one branch into another at entry granularity
    /// (line YU): see `merge_index_branches`. All-or-nothing:
    /// an unresolved conflict or a refused commit leaves
    /// both heads untouched.
    pub fn merge_module_index_branches(
        &mut self,
        index_id: &str,
        target_branch: &str,
        source_branch: &str,
        author: &str,
        message: &str,
        resolutions: &[IndexMergeResolution],
    ) -> Result<IndexBranchMergeOutcome, String> {
        merge_index_branches(&mut self.conn, index_id, target_branch, source_branch, author, message, resolutions)
            .map_err(|e| e.to_string())
    }

    /// History restore of index entry sets (line G9): see
    /// `restore_index_entry_sets`. All sets land in one
    /// transaction, with their recorded entry IDs honoured.
    pub fn restore_module_index_entry_sets(
        &mut self,
        author: &str,
        message: &str,
        sets: &[IndexEntrySetRestore],
    ) -> Result<Vec<String>, String> {
        restore_index_entry_sets(&mut self.conn, author, message, sets)
            .map_err(|e| e.to_string())
    }

    /// Whole-deck duplicate check for an import (design V2
    /// §3): pure query, writes nothing. See
    /// `find_duplicate_index_for_deck`.
    pub fn find_duplicate_index_for_deck(
        &self,
        deck_pages: &[DeckSequencePage],
    ) -> Result<DeckDuplicateReport, String> {
        find_duplicate_index_for_deck(&self.conn, deck_pages).map_err(|e| e.to_string())
    }

    /// Freeze a commit's resolved versions as the index's pin
    /// board (publish). See `set_index_pins`.
    pub fn set_module_index_pins(&mut self, index_id: &str, commit_id: &str) -> Result<ModuleIndexPinSet, String> {
        let order = self.base_lang_order();
        set_index_pins(&mut self.conn, index_id, commit_id, &order).map_err(|e| e.to_string())
    }

    pub fn list_module_index_pins(&self, index_id: &str) -> Result<Option<ModuleIndexPinSet>, String> {
        list_index_pins(&self.conn, index_id).map_err(|e| e.to_string())
    }

    pub fn clear_module_index_pins(&mut self, index_id: &str) -> Result<(), String> {
        clear_index_pins(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// The pin board read through the unified resolution chain,
    /// for the published face; the board itself is never
    /// rewritten by reads.
    pub fn read_module_index_pins_resolved_for_language(
        &self,
        index_id: &str,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        let order = self.base_lang_order();
        read_index_pins_resolved_for_language(&self.conn, index_id, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    /// The canonical presentation of a showroom item anchored
    /// on a module index (line SR1-a): the index's pin board
    /// read through the unified resolution chain — literally
    /// the same read the #20.1.3 published face serves
    /// (`read_module_index_pins_resolved_for_language`), so a
    /// published deck and the published index face can never
    /// disagree. When the index carries no pin board (an
    /// anchor written without a publish freeze), the anchored
    /// commit's resolved read stands in — the same chain, one
    /// rung down — and with neither board nor commit the
    /// presentation is empty.
    pub fn read_showroom_canon_entries(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        if self.list_module_index_pins(index_id)?.is_some() {
            return self.read_module_index_pins_resolved_for_language(index_id, requested_language);
        }
        match commit_id {
            Some(commit_id) => {
                self.read_module_index_entries_resolved_for_language(commit_id, requested_language)
            }
            None => Ok(Vec::new()),
        }
    }

    /// Materialize resolved canonical entries for export
    /// assembly (line SR1-c): the snapshot segment the export
    /// funnels consume, in exactly the shape the legacy
    /// funnel's snapshot produces from old entries — one
    /// single-page package per page, one manifest binding per
    /// entry, one speaker-script list per entry. Each entry
    /// contributes the pages of its resolved version's group
    /// in the entry's landed language, in reference order —
    /// the very sequence the presentation reads — with the
    /// page bytes taken from the canonical content channel
    /// (`get_module_page_content`, line C's ownership), never
    /// from a legacy version fragment. The binding names the
    /// canonical identities in the legacy binding's fields
    /// (module in both id slots, the resolved version and its
    /// formal number), so an exported deck's manifest stays
    /// traceable to the versions it was assembled from.
    ///
    /// An entry whose version carries no group in its landed
    /// language contributes no pages (its binding still
    /// records the entry, with an empty page list — the same
    /// shape a pageless legacy version produces). A version
    /// identity that no longer resolves at all fails the
    /// whole materialization, as the legacy funnel fails on
    /// an unresolvable entry.
    pub fn canon_export_material(
        &self,
        entries: &[ModuleIndexEntry],
    ) -> Result<
        (
            Vec<crate::pptx::Package>,
            Vec<crate::manifest::Binding>,
            Vec<Vec<String>>,
        ),
        String,
    > {
        let mut pkgs: Vec<crate::pptx::Package> = Vec::new();
        let mut bindings: Vec<crate::manifest::Binding> = Vec::new();
        let mut binding_scripts: Vec<Vec<String>> = Vec::new();
        for entry in entries {
            let version = get_resolved_version(&self.conn, &entry.version_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "有条目无法解析到版本（内容块尚无已发布版本）".to_string())?;
            let pages =
                list_pages(&self.conn, &version.id, &entry.language).map_err(|e| e.to_string())?;
            let mut fps = Vec::with_capacity(pages.len());
            let mut scripts = Vec::with_capacity(pages.len());
            for page in &pages {
                let bytes = self
                    .get_module_page_content(&page.id)?
                    .ok_or_else(|| format!("页面内容不存在：{}", page.id))?;
                pkgs.push(crate::pptx::Package::load(&bytes)?);
                fps.push(page.fingerprint.clone());
                scripts.push(page.notes_text.clone());
            }
            binding_scripts.push(scripts);
            bindings.push(crate::manifest::Binding {
                unit_id: version.module_id.clone(),
                rendition_id: version.module_id.clone(),
                version_id: version.id.clone(),
                version_semver: version.number.clone().unwrap_or_default(),
                page_fps: fps,
            });
        }
        Ok((pkgs, bindings, binding_scripts))
    }
