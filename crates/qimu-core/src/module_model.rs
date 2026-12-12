//! Canonical module/version/page-group model.
//!
//! This is the replacement domain model. A module version is a first-class
//! object; language content is a member of that version, and each language
//! member owns exactly one ordered page group. No legacy unit/rendition/version compatibility model is maintained.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use crate::semver::{Increment, SemVer};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const SCHEMA_VERSION: i64 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub description: String,
    pub group_id: String,
    pub folder_id: String,
    pub created_ms: i64,
    /// The module's manual seat inside its home folder group
    /// (line WK): within a group, seated modules present by
    /// seat ahead of the unseated, which keep creation order —
    /// 0 is "unseated". `reseat_modules` renumbers only the
    /// dragged batch's group, and a rehome clears the seat
    /// (the module joins its new group unseated, at its end) —
    /// the index overview's seat caliber
    /// (Store::reseat_indexes) carried to modules.
    pub seat: i64,
    /// The module's pinned in-use version (line YC, user
    /// ruling 2026-12-07 12:37): `Some` while the user has
    /// pinned one formal version as the module's in-use
    /// version through the #31 version cards' 使用 button;
    /// `None` is the standing automatic mode （保持最新）,
    /// where the in-use version is derived as the greatest
    /// active formal number. The pin names a version by
    /// stable ID and is kept honest by
    /// `refresh_in_use_pin_tx`: the moment the named
    /// version stops being an active formal version of
    /// this module (trashed, consumed by a draft subject,
    /// dissolved with its module), the pin clears in the
    /// same transaction and resolution falls back to the
    /// derivation. Restoring a version never restores a
    /// cleared pin.
    pub pinned_in_use_version_id: Option<String>,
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
    /// The version's user-given name (schema 20, user ruling
    /// 2026-12-11: the #31 version card's first line is the
    /// card's name, not the version number). Empty means
    /// unnamed — the face falls back to the number/draft
    /// label, and the number keeps its own seat in the card's
    /// tag row. The name is a display label only: identity is
    /// the id, the business label is the number, and neither
    /// moves when the name changes.
    #[serde(default)]
    pub name: String,
    pub created_ms: i64,
    /// User-managed ordering within this module.
    pub position: i64,
    /// Set while the version sits in the recycle bin (rulings 2026-12-05
    /// 23:46-23:48). A trashed version keeps its content, but it is not
    /// active stock: it leaves version listings, releases its formal
    /// number, and index resolution treats it as gone.
    pub trashed_ms: Option<i64>,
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
    /// Stable global page-entity identity. It is generated independently of
    /// content and remains unchanged when the page is edited.
    pub id: String,
    /// Identity of this page's use in one language page group.
    pub reference_id: String,
    pub group_id: String,
    /// Position belongs to the reference, never to the page entity.
    pub position: i64,
    pub content_hash: String,
    pub title: String,
    pub description: String,
    /// Speaker notes (讲稿) on the entity's canonical content
    /// record; empty when the entity has no canonical content
    /// record (record-less stock) or carries no notes.
    pub notes_text: String,
    /// The entity's exact content fingerprint as recorded on
    /// its canonical content record (empty when the entity has
    /// no record, or when the fingerprint is pending recompute
    /// after an edit that could not rebuild the content
    /// package). Import reuse keys on this value; it is a
    /// content feature, never the entity's identity (design
    /// V2 §1.1).
    pub fingerprint: String,
    /// Auxiliary suspected-duplicate signals recorded with the
    /// fingerprint (text / loose). Hints only, never identity.
    pub text_fp: String,
    pub loose_fp: String,
    /// How this reference's landing in its language group was
    /// decided (design V2 §5, line P5-6): 'explicit' / 'auto' /
    /// 'manual'. A property of the reference, not the entity.
    pub provenance: String,
    /// Number of live references across all modules and versions.
    pub reference_count: i64,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionRestoreOutcome {
    pub version: ModuleVersion,
    /// True when the original number had been taken by another active
    /// formal version while this version sat in the recycle bin, so a
    /// fresh number was generated on restore.
    pub renumbered: bool,
    /// The number the version carried before the restore.
    pub original_number: Option<String>,
}

/// The landed result of one canonical whole-deck editor save
/// (#106 canonical trio, line VN): how the edited deck's slides
/// were reconciled against the group the editor opened on.
/// `pages` is the group as it stands after the save, in
/// reference order — the client's re-base stamp source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorDeckSaveOutcome {
    pub version_id: String,
    pub language: String,
    pub page_count: usize,
    /// Slides whose fingerprint matched a base page exactly:
    /// the entity and its reference stand untouched.
    pub kept: usize,
    /// Slides paired with the base page at the same position
    /// whose content changed: the entity's content was replaced
    /// in place (the §6.3 shared-entity edit semantics, the
    /// same channel as a single-page content replace).
    pub modified: usize,
    /// Slides with no base counterpart: new page entities.
    pub added: usize,
    /// Base references the edited deck no longer holds: only
    /// the references are removed (§2.6 — the entities' own
    /// lifecycle belongs to the storage layer).
    pub removed: usize,
    pub pages: Vec<Page>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleMergeRequest {
    /// The module that is dissolved; every one of its versions moves.
    pub source_module_id: String,
    /// The module that survives and absorbs the source's versions.
    pub target_module_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleMergeOutcome {
    pub target_module_id: String,
    pub dissolved_module_id: String,
    /// Every transferred version identity, in the source's version order.
    /// Identities never change; only ownership and kind do.
    pub transferred_version_ids: Vec<String>,
    /// Source formal versions that surrendered their number and became
    /// drafts during the transfer.
    pub demoted_formal_count: usize,
    /// Index branch heads that received a re-anchor commit.
    pub reanchored_branch_count: usize,
}

/// Why the simple-bind probe refused the combination (line YO):
/// the drop falls through to the ordinary module merge, and the
/// receipt names the reason. The codes are machine-stable; the
/// faces render the wording.
pub const SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE: &str = "source_formal_not_unique";
/// The target module has no in-use version to anchor the bind.
pub const SIMPLE_BIND_BLOCK_TARGET_NO_IN_USE: &str = "target_has_no_in_use_version";
/// The anchor version already carries a page group in one of
/// the source formal version's languages.
pub const SIMPLE_BIND_BLOCK_LANGUAGE_OVERLAP: &str = "language_overlap";

/// The read-only verdict of the simple-bind probe (line YO,
/// rebuilding the retired old-model combination on the
/// canonical model per the user rulings of 2026-12-07 13:45):
/// dropping module A onto module B binds simply when A's one
/// active formal version can move every one of its language
/// page groups into B's in-use version — the page groups change
/// home, nothing binds language to language. `blocked_code` is
/// one of the SIMPLE_BIND_BLOCK_* constants when the probe
/// refuses; `overlap_languages` names the colliding languages
/// for the overlap refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleBindProbe {
    pub eligible: bool,
    pub blocked_code: Option<String>,
    pub overlap_languages: Vec<String>,
    pub source_formal_version_id: Option<String>,
    pub anchor_version_id: Option<String>,
    /// The source formal version's languages, in the model's
    /// language order — the page groups the bind would move.
    pub source_languages: Vec<String>,
}

/// The landed result of a simple bind (line YO): the source
/// formal version's page groups moved into the target's
/// in-use version, the emptied formal version was consumed by
/// that anchor, and the rest of the source module dissolved
/// exactly as an ordinary module merge dissolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleBindOutcome {
    pub target_module_id: String,
    pub dissolved_module_id: String,
    /// The target's in-use version that received the groups.
    pub anchor_version_id: String,
    /// The source's one active formal version, consumed by the
    /// anchor after its groups moved.
    pub source_formal_version_id: String,
    pub moved_language_count: usize,
    pub moved_page_count: usize,
    /// Every source version identity transferred to the target
    /// (the dissolve half), in the source's version order.
    pub transferred_version_ids: Vec<String>,
    pub demoted_formal_count: usize,
    pub reanchored_branch_count: usize,
}
/// The oldest canonical schema this build can migrate in place.
/// Every library a delivered package has ever written is at
/// this version or newer (the first delivered package already
/// carried schema 13), so the chain below covers every real
/// library there is.
const MIGRATION_BASE_VERSION: i64 = 13;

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
const MIGRATION_STEPS: &[(i64, i64)] = &[(13, 14), (14, 15), (15, 16), (16, 17), (17, 18), (18, 19), (19, 20)];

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
         "
    )?;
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
/// card name. Every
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
    let backup = PathBuf::from(format!("{db_path}.bak-v{from}-{compact}"));
    let target = backup.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{target}'"))?;
    Ok(Some(backup))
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
fn unix_now_ms() -> i64 {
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
fn civil_from_days(z: i64) -> (i64, u32, u32) {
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





#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndex {
    pub id: String,
    pub name: String,
    pub group_id: String,
    pub folder_id: String,
    /// Free-text note shown after the index's name on the
    /// wall (line DF4, gap G4); empty when never written.
    pub note: String,
    pub created_ms: i64,
    /// The wall seat inside the index's folder group
    /// (line WJ): 1-based in the order the last reseat
    /// submitted, 0 when the index was never seated — the
    /// wall's section sort seats seated rows first, in
    /// seat order, and keeps the list order for the rest.
    pub seat: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexEntry {
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
    pub entry_json: String,
}

/// One frozen entry of an index's pin board: the version
/// identity a resolved read presented for this entry position at
/// publish time, plus the entry's stable ID and stored policy, so
/// the published face renders the same card facts as the working
/// face while its resolution runs through the unified chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexPin {
    pub position: i64,
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
}

/// An index's whole pin board: the commit it was frozen from and
/// when. One board per index; re-publishing replaces it whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexPinSet {
    pub index_id: String,
    pub commit_id: String,
    pub created_ms: i64,
    pub pins: Vec<ModuleIndexPin>,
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
        seat: 0,
        pinned_in_use_version_id: None,
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id, module.name, module.description, module.group_id, module.folder_id, module.created_ms],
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
        seat: 0,
        pinned_in_use_version_id: None,
    };
    conn.execute(
        "INSERT INTO modules(id,name,description,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![module.id, module.name, module.description, module.group_id, module.folder_id, module.created_ms],
    )?;
    Ok(module)
}

/// Load a module by its stable identity.
pub fn get_module(conn: &Connection, module_id: &str) -> rusqlite::Result<Option<Module>> {
    conn.query_row(
        "SELECT id,name,description,group_id,folder_id,created_ms,seat,pinned_in_use_version_id FROM modules WHERE id=?1",
        params![module_id],
        |r| Ok(Module {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            group_id: r.get(3)?,
            folder_id: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
            pinned_in_use_version_id: r.get(7)?,
        }),
    ).optional()
}

/// List modules by creation order. Modules sitting in the
/// recycle bin (line XT-1, gap G5) are not listed: every wall
/// and the canonical search read through this list, and a
/// trashed module counts as gone for all of them — it is read
/// back through `list_trashed_modules` instead.
pub fn list_modules(conn: &Connection) -> rusqlite::Result<Vec<Module>> {
    let mut stmt = conn.prepare(
        "SELECT id,name,description,group_id,folder_id,created_ms,seat,pinned_in_use_version_id FROM modules
         WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=modules.id)
         ORDER BY created_ms,id"
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Module {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            group_id: r.get(3)?,
            folder_id: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
            pinned_in_use_version_id: r.get(7)?,
        })
    })?;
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
        params![module_id, name, description],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Re-file a module under another folder (line UF: the #30
/// wall's card drop onto a folder section, and the card menu's
/// move-to-folder). Folder filing is pure placement: the
/// module's identity, versions and index references do not
/// move with it (move ≠ merge). An empty folder id files the
/// module under 未分类. The seat clears with the home change
/// (line WK): a seat is only meaningful inside the group it
/// was numbered in, so the module joins its new group
/// unseated, at its end — the index side's caliber
/// (Store::move_index).
pub fn set_module_folder(
    conn: &Connection,
    module_id: &str,
    folder_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE modules SET folder_id=?2, seat=0 WHERE id=?1",
        params![module_id, folder_id.trim()],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Pin one of the module's formal versions as its in-use
/// version (line YC, user ruling 2026-12-07 12:37: the #31
/// version cards' 使用 button). The pin is a stored state,
/// not a derivation: while it stands, the unified in-use
/// resolution (`latest_active_formal_version` and its
/// per-language sibling) returns the pinned version on
/// every face. Pin purity mirrors the fixed-entry purity
/// (ruling 2026-12-06 00:12, no exceptions): only an active
/// formal version of this module can be pinned — a draft,
/// a trashed version, a consumed version or another
/// module's version is refused whole.
pub fn set_module_in_use_pin(
    conn: &mut Connection,
    module_id: &str,
    version_id: &str,
) -> rusqlite::Result<Module> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let version = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.module_id != module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "the pinned version belongs to another module".into(),
        ));
    }
    if version.kind != VersionKind::Formal
        || version.trashed_ms.is_some()
        || resolve_version_id(&tx, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active formal version can be pinned as in use".into(),
        ));
    }
    tx.execute(
        "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
        params![module_id, version_id],
    )?;
    let module = get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(module)
}

/// Return the module to the automatic mode （保持最新）:
/// clear the in-use pin so the resolution derives the
/// greatest active formal number again (line YC, the #31
/// version section's 保持最新 button). Clearing a module
/// that stands unpinned is a no-op success — the button
/// stands greyed in that state, but the road does not
/// depend on the face's gating.
pub fn clear_module_in_use_pin(conn: &mut Connection, module_id: &str) -> rusqlite::Result<Module> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.execute(
        "UPDATE modules SET pinned_in_use_version_id=NULL WHERE id=?1",
        params![module_id],
    )?;
    let module = get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(module)
}

/// Keep a module's in-use pin honest inside a mutation
/// that changed its version set (line YC): the pin follows
/// the consumption chain to its surviving end — the same
/// identity walk fixed index entries read through — and
/// stands only while that end is an active formal version
/// of the module. A pin whose target was trashed, consumed
/// by a draft subject, demoted or removed outright clears
/// here, in the caller's transaction, so resolution falls
/// back to the derived 保持最新 from the same commit
/// onward. Restores never call this: a cleared pin is not
/// pulled back, exactly as trash-time fixed-entry
/// conversions are not pulled back (ruling 2026-12-05
/// 23:47).
fn refresh_in_use_pin_tx(conn: &Connection, module_id: &str) -> rusqlite::Result<()> {
    let pinned: Option<String> = conn
        .query_row(
            "SELECT pinned_in_use_version_id FROM modules WHERE id=?1",
            params![module_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(pinned) = pinned else {
        return Ok(());
    };
    let resolved = resolve_version_id(conn, &pinned)?;
    let stands = active_formal_versions(conn, module_id)?
        .iter()
        .any(|v| v.id == resolved);
    if stands {
        if resolved != pinned {
            conn.execute(
                "UPDATE modules SET pinned_in_use_version_id=?2 WHERE id=?1",
                params![module_id, resolved],
            )?;
        }
    } else {
        conn.execute(
            "UPDATE modules SET pinned_in_use_version_id=NULL WHERE id=?1",
            params![module_id],
        )?;
    }
    Ok(())
}

/// Reseat a batch of modules inside their shared home folder
/// group (the #30 wall's in-wall drag sort, line WK —
/// `Store::reseat_indexes`' surgery carried to the canonical
/// module table): the batch, taken in the group's current
/// display sequence, is lifted out and reinserted in front of
/// `before_id` (None = the group's end; a before_id inside
/// the batch or outside the group seats the batch at the
/// end). The group's members are then renumbered 1..n along
/// the new order; no other group's seats are touched, because
/// the wall reads seats only within a folder partition.
/// Every id must exist and share one home group — a
/// cross-folder batch is a rehome, not a reseat, and is
/// refused whole rather than half-applied. The group's
/// display sequence is seated members by seat, the unseated
/// in creation order behind them — the sequence the wall's
/// section partition preserves from `list_modules`.
pub fn reseat_modules(
    conn: &Connection,
    ids: &[String],
    before_id: Option<&str>,
) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let all = list_modules(conn)?;
    let want: std::collections::HashSet<&String> = ids.iter().collect();
    if all.iter().filter(|m| want.contains(&m.id)).count() != want.len() {
        return Err(rusqlite::Error::InvalidParameterName(
            "要重排的模块不存在".into(),
        ));
    }
    let first = all
        .iter()
        .find(|m| want.contains(&m.id))
        .ok_or_else(|| {
            rusqlite::Error::InvalidParameterName("要重排的模块不存在".into())
        })?;
    let group = first.folder_id.clone();
    // The group's current display sequence.
    let mut members: Vec<&Module> =
        all.iter().filter(|m| m.folder_id == group).collect();
    members.sort_by_key(|m| (m.seat == 0, m.seat));
    // The batch in that same sequence (the caller's id order
    // is not trusted — move_units' discipline).
    let batch: Vec<String> = members
        .iter()
        .filter(|m| want.contains(&m.id))
        .map(|m| m.id.clone())
        .collect();
    if batch.len() != want.len() {
        // Every named module exists (checked above) but some
        // live in another group: a cross-folder batch is a
        // rehome, not a reseat.
        return Err(rusqlite::Error::InvalidParameterName(
            "只能在同一文件夹内重排模块".into(),
        ));
    }
    let mut seq: Vec<String> = members.iter().map(|m| m.id.clone()).collect();
    seq.retain(|x| !batch.contains(x));
    let pos = before_id
        .and_then(|b| seq.iter().position(|x| x == b))
        .unwrap_or(seq.len());
    for (off, id) in batch.iter().enumerate() {
        seq.insert(pos + off, id.clone());
    }
    let tx = conn.unchecked_transaction()?;
    for (idx, mid) in seq.iter().enumerate() {
        tx.execute(
            "UPDATE modules SET seat=?2 WHERE id=?1",
            params![mid, (idx + 1) as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Create an independent draft or formal module version.
pub fn create_version(
    conn: &Connection,
    module_id: &str,
    kind: VersionKind,
    number: Option<&str>,
) -> rusqlite::Result<ModuleVersion> {
    if kind != VersionKind::Draft || number.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("module versions must be created as drafts; formal numbers are system-generated".into()));
    }
    let id = crate::auth::new_id("mv");
    let created_ms = crate::auth::now_ms();
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        params![module_id], |r| r.get(0)
    )?;
    conn.execute(
        "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position) VALUES(?1,?2,'draft',NULL,?3,?4)",
        params![id, module_id, created_ms, position]
    )?;
    Ok(ModuleVersion { id, module_id: module_id.to_string(), kind: VersionKind::Draft, number: None, name: String::new(), created_ms, position, trashed_ms: None })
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

/// Every language that exists as canonical content: the distinct
/// languages of all module language contents (one per version and
/// language — the page groups' languages), normalized with the
/// base table's own rule (`lang_code_of`, the normalization
/// `stored_base_lang_order` applies) so the two sets compare like
/// with like, deduplicated and sorted for a deterministic
/// listing. This is the content-side language universe the
/// settings base-language card ranks alongside the configured
/// list: a language born inside a canonical import lives here
/// even when it was never registered in the `languages` setting.
/// A connection whose canonical schema was never installed
/// reads as empty, not an error.
pub fn list_content_languages(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let installed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='module_language_contents')",
        [],
        |r| r.get::<_, i64>(0),
    )? != 0;
    if !installed {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT DISTINCT language FROM module_language_contents")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out: Vec<String> = Vec::new();
    for raw in rows {
        let code = crate::store::lang_code_of(&raw?);
        if !code.is_empty() && !out.contains(&code) {
            out.push(code);
        }
    }
    out.sort();
    Ok(out)
}

/// Resolve the language to display without changing the requested language
/// or the version. The requested language wins when present; otherwise the
/// caller-supplied global base-language order is applied.
pub fn resolve_language(
    conn: &Connection,
    version_id: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<LanguageContent>> {
    let available = list_languages(conn, version_id)?;
    let requested = requested_language.trim().to_ascii_lowercase();
    if let Some(found) = available.iter().find(|item| item.language == requested) {
        return Ok(Some(found.clone()));
    }
    for base in base_languages {
        let code = base.trim().to_ascii_lowercase();
        if code.is_empty() || code == requested {
            continue;
        }
        if let Some(found) = available.iter().find(|item| item.language == code) {
            return Ok(Some(found.clone()));
        }
    }
    Ok(None)
}


/// Ensure the one and only language content/page group for this version.
pub fn ensure_language_group(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<(LanguageContent, PageGroup)> {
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
        params![proposed_language_id, version_id, language],
    )?;
    let language_id: String = conn.query_row(
        "SELECT id FROM module_language_contents WHERE version_id=?1 AND language=?2",
        params![version_id, language],
        |r| r.get(0),
    )?;
    let proposed_group_id = crate::auth::new_id("pg");
    conn.execute(
        "INSERT INTO module_page_groups(id,language_content_id) VALUES(?1,?2)
         ON CONFLICT(language_content_id) DO NOTHING",
        params![proposed_group_id, language_id],
    )?;
    let group_id: String = conn.query_row(
        "SELECT id FROM module_page_groups WHERE language_content_id=?1",
        params![language_id],
        |r| r.get(0),
    )?;
    Ok((
        LanguageContent {id: language_id.clone(), version_id: version_id.to_string(), language, page_group_id: group_id.clone()},
        PageGroup {id: group_id, language_content_id: language_id}
    ))
}

/// Append a page to the unique page group for one version language.
/// Create a new global page entity for a first-time external import and
/// append a reference to it in the requested language page group. This
/// operation never deduplicates by content hash.
pub fn append_page(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let (_, group) = ensure_language_group(&tx, version_id, language)?;
    let position: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
    let page_id = crate::auth::new_id("page");
    let reference_id = crate::auth::new_id("pref");
    let now = crate::auth::now_ms();
    tx.execute(
        "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![page_id, content_hash, title, description, now],
    )?;
    // The caller of this append names the target language
    // group: an explicit landing (design V2 §5).
    tx.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,'explicit')",
        params![reference_id, group.id, page_id, position, now],
    )?;
    let page = page_by_reference(&tx, &reference_id)?;
    tx.commit()?;
    Ok(page)
}

/// Append a page whose content is owned by the canonical model itself
/// (audit S5, line C): the caller has already stored the content bytes
/// in the shared content-addressed file store and hands over the blob
/// hash; the entity row, its canonical content record
/// (module_page_contents) and the group reference are created in one
/// transaction, so a canonical page is never born borrowing content
/// from the legacy page store. This primitive never deduplicates
/// and never creates a legacy page row: deduplication is the
/// import path's fingerprint-hit decision, taken before it calls
/// here (fingerprint port design §1.3) -- the absence of a lookup
/// in this function is not a model rule. The
/// slide's speaker notes (讲稿) are recorded on the same
/// content record: notes belong to the page entity, exactly
/// like its content bytes (line N1).
pub fn append_page_with_content(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    title: &str,
    description: &str,
    notes_text: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_page_with_content_tx(
        &tx, version_id, language, content_hash, fingerprint, "", "", title, description, notes_text,
    )?;
    tx.commit()?;
    Ok(page)
}

/// [`append_page_with_content`] with the auxiliary
/// suspected-duplicate signals (text / loose fingerprints)
/// recorded alongside the exact fingerprint (fingerprint port
/// design §1.2: the signals are pre-embedded for the manual
/// merge line's pairing queries; empty signals never pair).
pub fn append_page_with_content_full(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_page_with_content_tx(
        &tx, version_id, language, content_hash, fingerprint, text_fp, loose_fp, title, description, notes_text,
    )?;
    tx.commit()?;
    Ok(page)
}

/// The transaction body of [`append_page_with_content`]: the
/// entity row, its canonical content record and the group
/// reference, created on the caller's transaction. The import
/// commit phase lands a whole deck through here -- one
/// transaction for the draft and all its pages, so a failed
/// page rolls the whole import back instead of leaving a
/// compensated half-draft behind.
pub fn append_page_with_content_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
) -> rusqlite::Result<Page> {
    // The established callers of this primitive hand over a
    // caller-chosen language group: an explicit landing
    // (design V2 §5). The import commit, whose landing may be
    // detection-decided, calls the provenance variant below.
    append_page_with_content_prov_tx(
        conn, version_id, language, content_hash, fingerprint, text_fp, loose_fp, title,
        description, notes_text, "explicit",
    )
}

/// [`append_page_with_content_tx`] with the landing provenance
/// recorded on the new reference (design V2 §5, line P5-6):
/// 'explicit' when the caller named the language, 'auto' when
/// import detection decided the landing.
pub fn append_page_with_content_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
    provenance: &str,
) -> rusqlite::Result<Page> {
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
    let page_id = crate::auth::new_id("page");
    let reference_id = crate::auth::new_id("pref");
    let now = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![page_id, content_hash, title, description, now],
    )?;
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![page_id, content_hash, fingerprint, text_fp, loose_fp, notes_text, now],
    )?;
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![reference_id, group.id, page_id, position, now, provenance],
    )?;
    page_by_reference(conn, &reference_id)
}

/// Record (or replace) the canonical content record of an existing
/// page entity. An empty fingerprint keeps the recorded one, so a
/// content-only edit does not erase provenance the writer lacks.
pub fn set_page_content(
    conn: &Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,updated_ms)
         VALUES(?1,?2,?3,?4)
         ON CONFLICT(page_id) DO UPDATE SET content_hash=excluded.content_hash,
             fingerprint=CASE WHEN excluded.fingerprint='' THEN module_page_contents.fingerprint ELSE excluded.fingerprint END,
             updated_ms=excluded.updated_ms",
        params![page_id, content_hash, fingerprint, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// The blob hash in a page entity's canonical content record, when the
/// canonical model owns the entity's content. Entities without a
/// record (plain `append_page` births, or stock born through the
/// retired legacy bridge) have no canonical content to read.
pub fn page_content_hash(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT content_hash FROM module_page_contents WHERE page_id=?1",
        params![page_id], |r| r.get(0),
    ).optional()
}

/// Follow the page-merge records (`module_page_merges`) from
/// a page entity to the survivor a merge left in its place.
/// Merges are recorded by line P5-7; the chain is followed
/// defensively (bounded, cycle-safe) so a malformed record set
/// can never loop a reader.
pub fn resolve_page_merge_winner(conn: &Connection, page_id: &str) -> rusqlite::Result<String> {
    let mut current = page_id.to_string();
    for _ in 0..32 {
        let winner: Option<String> = conn.query_row(
            "SELECT winner_id FROM module_page_merges WHERE loser_id=?1",
            params![current], |r| r.get(0),
        ).optional()?;
        match winner {
            Some(w) if w != current => current = w,
            _ => break,
        }
    }
    Ok(current)
}

/// The import path's fingerprint reuse lookup (fingerprint
/// port design §1.3/§1.4): the earliest-created live entity
/// whose canonical content record carries this exact
/// fingerprint, merge-followed -- a hit on a merge loser
/// resolves to its winner, so a loser is never a reuse target.
/// An empty fingerprint never matches: it marks a record whose
/// fingerprint is pending recompute (§1.4), not a page
/// identity. Read-only; creating entities is the caller's
/// decision, and no other path consults this lookup --
/// fingerprint reuse is an import strategy, not a global
/// auto-merge (design V2 §1.1).
pub fn find_page_id_by_fingerprint(conn: &Connection, fingerprint: &str) -> rusqlite::Result<Option<String>> {
    if fingerprint.is_empty() {
        return Ok(None);
    }
    let hit: Option<String> = conn.query_row(
        "SELECT p.id FROM module_page_contents c JOIN module_pages p ON p.id=c.page_id
         WHERE c.fingerprint=?1 ORDER BY p.created_ms ASC, p.id ASC LIMIT 1",
        params![fingerprint], |r| r.get(0),
    ).optional()?;
    match hit {
        Some(id) => Ok(Some(resolve_page_merge_winner(conn, &id)?)),
        None => Ok(None),
    }
}

/// One recorded page-entity merge: the row of
/// `module_page_merges` written by [`merge_pages`] (fingerprint
/// port design V2 §2.2). The record is the undo and audit
/// handle: it names the survivor, the consumed entity and the
/// exact references the merge repointed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMergeRecord {
    pub id: String,
    pub winner_id: String,
    pub loser_id: String,
    /// The references the merge repointed from the loser to
    /// the winner, in (group, position) order at merge time.
    pub reference_ids: Vec<String>,
    pub author: String,
    pub created_ms: i64,
}

/// The result of [`merge_pages`]: the recorded merge plus the
/// modules the merge touched (every module with a version
/// referencing the winner or the loser) -- the set the
/// caller's publish-permission check must cover (design V2
/// §2.3, ruling 2026-12-05 23:31 §15.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMergeOutcome {
    pub record: PageMergeRecord,
    pub affected_module_ids: Vec<String>,
}

/// The result of [`unmerge_pages`]: the references the undo
/// actually restored to the loser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageUnmergeOutcome {
    pub merge_id: String,
    pub winner_id: String,
    pub loser_id: String,
    pub restored_reference_ids: Vec<String>,
}

fn page_entity_exists(conn: &Connection, page_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id], |r| r.get(0),
    )
}

/// Every module that has at least one version referencing the
/// winner or the loser page entity -- the affected set of a
/// page merge (design V2 §2.3). Sorted for a stable report.
pub fn page_merge_affected_module_ids(
    conn: &Connection,
    winner_id: &str,
    loser_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    for page_id in [winner_id, loser_id] {
        for version in get_module_versions_for_page(conn, page_id)? {
            if !ids.contains(&version.module_id) {
                ids.push(version.module_id);
            }
        }
    }
    ids.sort();
    Ok(ids)
}

/// The page entities a published face can present: every page
/// referenced by the versions the indexes' pin boards resolve
/// to, resolved through the same unified chain the pin board
/// read uses (design V2 §2.4 -- the guard must be based on the
/// actually resolved pin page set, not on the page's current
/// group). Any page of a resolved pinned version counts, in
/// any of its language groups: the published face presents the
/// version, not one group.
pub fn pinned_page_ids(
    conn: &Connection,
    base_languages: &[String],
) -> rusqlite::Result<std::collections::HashSet<String>> {
    let index_ids: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM module_indexes ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut version_ids: Vec<String> = Vec::new();
    for index_id in &index_ids {
        for entry in read_index_pins_resolved_for_language(conn, index_id, None, base_languages)? {
            if !version_ids.contains(&entry.version_id) {
                version_ids.push(entry.version_id);
            }
        }
    }
    let mut pages = std::collections::HashSet::new();
    for version_id in &version_ids {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1",
        )?;
        let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
        for page_id in rows {
            pages.insert(page_id?);
        }
    }
    Ok(pages)
}

/// Read one recorded page merge by its record ID.
pub fn get_page_merge(conn: &Connection, merge_id: &str) -> rusqlite::Result<Option<PageMergeRecord>> {
    conn.query_row(
        "SELECT id,winner_id,loser_id,reference_ids_json,author,created_ms
         FROM module_page_merges WHERE id=?1",
        params![merge_id], |r| {
            let ids_json: String = r.get(3)?;
            let reference_ids: Vec<String> =
                serde_json::from_str(&ids_json).map_err(|e| rusqlite::Error::FromSqlConversionFailure(
                    3, rusqlite::types::Type::Text, Box::new(e),
                ))?;
            Ok(PageMergeRecord {
                id: r.get(0)?, winner_id: r.get(1)?, loser_id: r.get(2)?,
                reference_ids, author: r.get(4)?, created_ms: r.get(5)?,
            })
        },
    ).optional()
}

/// Manually merge one page entity into another (fingerprint
/// port design V2 §2): the loser's every reference is
/// repointed to the winner -- reference IDs and positions do
/// not move -- and a merge record is written, all in one
/// transaction. The loser entity and its content record stay
/// as the traceable merged variant; nothing is deleted.
///
/// Admission (V2 §2.1): the two page IDs must differ -- the
/// same ID is already the same entity, and fingerprint is a
/// hint, never a gate: equal fingerprints do not merge on
/// their own and different ones do not block a manual merge.
/// A winner that is itself a merge loser is first resolved
/// through the merge chain, so records always name a live
/// survivor; a loser that has already been merged is refused
/// (undo that merge first). If either entity sits on a
/// published pin board (the actually resolved pin page set,
/// §2.4) the merge is refused: published faces must not be
/// rewritten through a page-level repoint.
///
/// Permission (§2.3 / §15.9) is the caller's layer: the
/// routes check publish on every module in
/// [`page_merge_affected_module_ids`] before calling here;
/// the outcome reports the same set.
pub fn merge_pages(
    conn: &mut Connection,
    winner_id: &str,
    loser_id: &str,
    author: &str,
    base_languages: &[String],
) -> rusqlite::Result<PageMergeOutcome> {
    if winner_id == loser_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a page cannot be merged into itself: identical page_id is already the same entity".into(),
        ));
    }
    let tx = conn.transaction()?;
    let winner = resolve_page_merge_winner(&tx, winner_id)?;
    if winner == loser_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "the winner already resolves to the loser through an earlier merge".into(),
        ));
    }
    if !page_entity_exists(&tx, &winner)? || !page_entity_exists(&tx, loser_id)? {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let loser_consumed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
        params![loser_id], |r| r.get(0),
    )?;
    if loser_consumed {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "page {loser_id} has already been merged; undo that merge before merging it again"
        )));
    }
    let pinned = pinned_page_ids(&tx, base_languages)?;
    if pinned.contains(&winner) || pinned.contains(loser_id) {
        return Err(rusqlite::Error::InvalidParameterName(
            "a page on a published pin board cannot be merged".into(),
        ));
    }
    let affected_module_ids = page_merge_affected_module_ids(&tx, &winner, loser_id)?;
    let reference_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM module_page_references WHERE page_id=?1 ORDER BY group_id, position, id",
        )?;
        let rows = stmt.query_map(params![loser_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    tx.execute(
        "UPDATE module_page_references SET page_id=?1 WHERE page_id=?2",
        params![winner, loser_id],
    )?;
    let record = PageMergeRecord {
        id: crate::auth::new_id("pmerge"),
        winner_id: winner,
        loser_id: loser_id.to_string(),
        reference_ids,
        author: author.to_string(),
        created_ms: crate::auth::now_ms(),
    };
    tx.execute(
        "INSERT INTO module_page_merges(id,winner_id,loser_id,reference_ids_json,author,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            record.id, record.winner_id, record.loser_id,
            serde_json::to_string(&record.reference_ids).unwrap_or_else(|_| "[]".to_string()),
            record.author, record.created_ms,
        ],
    )?;
    tx.commit()?;
    Ok(PageMergeOutcome { record, affected_module_ids })
}

/// Undo one recorded page merge (design V2 §2.5): a recorded
/// reference is restored to the loser ONLY where it still
/// points at this merge's winner. A recorded reference that a
/// later user operation repointed to another entity is a
/// conflict: the whole undo is refused with the conflicting
/// reference IDs named, and nothing is partially restored --
/// the undo never overrides a later change. A recorded
/// reference that has since been deleted is simply not
/// restored (the deletion is itself the later user decision;
/// the undo leaves it deleted). The winner entity itself is
/// never written, so edits made to the winner after the
/// merge are never rolled back by an undo. On success the
/// merge record is deleted in the same transaction; the
/// loser entity, which the merge kept, becomes referenced
/// again wherever its references were restored.
pub fn unmerge_pages(conn: &mut Connection, merge_id: &str) -> rusqlite::Result<PageUnmergeOutcome> {
    let tx = conn.transaction()?;
    let record = get_page_merge(&tx, merge_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut conflicts: Vec<String> = Vec::new();
    let mut restorable: Vec<String> = Vec::new();
    for reference_id in &record.reference_ids {
        let current: Option<String> = tx.query_row(
            "SELECT page_id FROM module_page_references WHERE id=?1",
            params![reference_id], |r| r.get(0),
        ).optional()?;
        match current {
            Some(page_id) if page_id == record.winner_id => restorable.push(reference_id.clone()),
            Some(_) => conflicts.push(reference_id.clone()),
            None => {}
        }
    }
    if !conflicts.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "undo merge conflicts: {} recorded reference(s) no longer point at the winner: {}",
            conflicts.len(),
            conflicts.join(", ")
        )));
    }
    for reference_id in &restorable {
        tx.execute(
            "UPDATE module_page_references SET page_id=?1 WHERE id=?2",
            params![record.loser_id, reference_id],
        )?;
    }
    tx.execute("DELETE FROM module_page_merges WHERE id=?1", params![record.id])?;
    let outcome = PageUnmergeOutcome {
        merge_id: record.id.clone(),
        winner_id: record.winner_id.clone(),
        loser_id: record.loser_id.clone(),
        restored_reference_ids: restorable,
    };
    tx.commit()?;
    Ok(outcome)
}

/// One side of the canonical manual page-merge confirmation
/// (line VI, VG item 24): the entity's label, its first
/// registration, its live reference count, the modules that
/// reference it, and a thumbnail anchor — one referencing
/// module version plus the page's slot in that version's
/// language group, the address the UA thumbnail channel
/// resolves. Serialized in the shape the client's merge
/// dialog was written against, so the dialog body carries
/// over unchanged from the legacy store's preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePageMergeSide {
    pub id: String,
    pub title: String,
    pub desc: String,
    pub created_ms: i64,
    pub ref_count: i64,
    pub containers: Vec<String>,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub unit_name: String,
}

/// The canonical merge confirmation's data: both sides (each
/// id first resolved through the merge chain — pointing at
/// an already-merged page means pointing at its winner),
/// the recommended winner (the standing rule from the legacy
/// preview: the more-referenced page; ties go to the
/// earlier registration; a full tie keeps the first page),
/// and the published-pin guard's verdict — the name of an
/// index whose resolved pin board presents either page,
/// when one does (the merge itself refuses those pages; see
/// `merge_pages`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePageMergePreview {
    pub a: ModulePageMergeSide,
    pub b: ModulePageMergeSide,
    pub default_winner: String,
    pub pinned_by: Option<String>,
}

/// One side of a suspected same-page pair in the canonical
/// model: the entity plus the module anchor the client's
/// after-import filter matches on (the module of the side's
/// thumbnail-anchor version).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSuspectedPairSide {
    pub page_id: String,
    pub title: String,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub module_id: String,
}

/// A suspected same-page pair in the canonical model (line
/// VI): two distinct live page entities carrying different
/// content fingerprints that share a loose signal. A hint
/// only — the pair becomes one page only through the manual
/// merge and its own guards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSuspectedPair {
    pub a: ModuleSuspectedPairSide,
    pub b: ModuleSuspectedPairSide,
}

/// One page entity's thumbnail anchor: the first referencing
/// (module version, group slot, module) in version-id order
/// — the address the UA thumbnail channel resolves a
/// canonical page through. `None` when nothing references
/// the page.
fn module_page_anchor(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<(String, i64, String, String)>> {
    conn.query_row(
        "SELECT l.version_id, r.position, v.module_id, m.name FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         JOIN modules m ON m.id=v.module_id
         WHERE r.page_id=?1 ORDER BY l.version_id, r.position, r.id LIMIT 1",
        params![page_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    )
    .optional()
}

/// The merge-confirmation facts of one canonical page
/// entity. `None` when the entity does not exist.
fn module_page_merge_side(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Option<ModulePageMergeSide>> {
    let row = conn
        .query_row(
            "SELECT title, description, created_ms FROM module_pages WHERE id=?1",
            params![page_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((title, desc, created_ms)) = row else {
        return Ok(None);
    };
    let ref_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM module_page_references WHERE page_id=?1",
        params![page_id],
        |r| r.get(0),
    )?;
    let mut containers: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT m.name FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             JOIN module_versions v ON v.id=l.version_id
             JOIN modules m ON m.id=v.module_id
             WHERE r.page_id=?1 ORDER BY m.name",
        )?;
        let rows = stmt.query_map(params![page_id], |r| r.get::<_, String>(0))?;
        for name in rows {
            containers.push(name?);
        }
    }
    containers.truncate(3);
    let (thumb_version_id, thumb_pos, unit_name) = match module_page_anchor(conn, page_id)? {
        Some((version_id, position, _module_id, module_name)) => {
            (version_id, position.max(0) as usize, module_name)
        }
        None => (String::new(), 0, String::new()),
    };
    Ok(Some(ModulePageMergeSide {
        id: page_id.to_string(),
        title,
        desc,
        created_ms,
        ref_count,
        containers,
        thumb_version_id,
        thumb_pos,
        unit_name,
    }))
}

/// The name of an index whose resolved pin board presents
/// this page entity, when one does — the canonical form of
/// the merge preview's live-pin verdict. Mirrors
/// `pinned_page_ids`' resolution walk, per index, so the
/// verdict can name its source; the merge's own guard uses
/// the set form and stays the authority.
fn module_page_pin_source(
    conn: &Connection,
    page_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<String>> {
    let indexes: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, name FROM module_indexes ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for (index_id, name) in &indexes {
        let mut version_ids: Vec<String> = Vec::new();
        for entry in read_index_pins_resolved_for_language(conn, index_id, None, base_languages)? {
            if !version_ids.contains(&entry.version_id) {
                version_ids.push(entry.version_id);
            }
        }
        for version_id in &version_ids {
            let hit: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_references r
                 JOIN module_page_groups g ON g.id=r.group_id
                 JOIN module_language_contents l ON l.id=g.language_content_id
                 WHERE l.version_id=?1 AND r.page_id=?2)",
                params![version_id, page_id],
                |r| r.get(0),
            )?;
            if hit {
                return Ok(Some(name.clone()));
            }
        }
    }
    Ok(None)
}

/// The canonical page-merge confirmation's data (line VI):
/// both ids resolve through the merge chain first, and two
/// ids resolving to the same entity are refused here with
/// the reason the dialog would have shown.
pub fn module_page_merge_preview(
    conn: &Connection,
    a_id: &str,
    b_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<ModulePageMergePreview> {
    let a_resolved = resolve_page_merge_winner(conn, a_id)?;
    let b_resolved = resolve_page_merge_winner(conn, b_id)?;
    if a_resolved == b_resolved {
        return Err(rusqlite::Error::InvalidParameterName(
            "the two pages already resolve to one page entity".into(),
        ));
    }
    let a =
        module_page_merge_side(conn, &a_resolved)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let b =
        module_page_merge_side(conn, &b_resolved)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let default_winner = if a.ref_count != b.ref_count {
        if a.ref_count > b.ref_count {
            a.id.clone()
        } else {
            b.id.clone()
        }
    } else if a.created_ms != b.created_ms {
        if a.created_ms < b.created_ms {
            a.id.clone()
        } else {
            b.id.clone()
        }
    } else {
        a.id.clone()
    };
    let pinned_by = match module_page_pin_source(conn, &a.id, base_languages)? {
        Some(name) => Some(name),
        None => module_page_pin_source(conn, &b.id, base_languages)?,
    };
    Ok(ModulePageMergePreview {
        a,
        b,
        default_winner,
        pinned_by,
    })
}

/// Suspected same-page pairs over canonical page entities
/// (line VI, the loose-signal derivation of VG item 24):
/// entities with different content fingerprints sharing a
/// loose signal — the same normalized text fingerprint, or
/// the same loose fingerprint (the same slide modulo
/// serialization drift: a re-save). The legacy store's third
/// signal, thumbnail perceptual hashes, has no canonical
/// counterpart (no such column exists on canonical content
/// records) and is not carried over. A hint only — nothing
/// here merges or rewrites anything. Pairs are offered only
/// for live, unconsumed entities: a merge loser keeps its
/// content record, so the signal join alone would keep
/// offering already-merged pairs, and an entity with no
/// reference has no thumbnail anchor to show.
pub fn suspected_module_page_pairs(
    conn: &Connection,
) -> rusqlite::Result<Vec<ModuleSuspectedPair>> {
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let mut candidates: Vec<(String, String)> = Vec::new();
    // Equality on a stored loose-signal column (normalized
    // text, loose content). The column names come from this
    // fixed list, never from input.
    for col in ["text_fp", "loose_fp"] {
        let mut stmt = conn.prepare(&format!(
            "SELECT a.page_id, b.page_id FROM module_page_contents a
             JOIN module_page_contents b ON a.{col} = b.{col} AND a.page_id < b.page_id
             WHERE a.{col} <> '' AND a.fingerprint <> b.fingerprint
             ORDER BY a.page_id, b.page_id LIMIT 200"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (x, y) = row?;
            if seen.insert((x.clone(), y.clone())) {
                candidates.push((x, y));
            }
        }
    }
    let mut out = Vec::new();
    for (x, y) in candidates {
        let mut sides = Vec::new();
        for page_id in [&x, &y] {
            let consumed: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
                params![page_id],
                |r| r.get(0),
            )?;
            if consumed {
                sides.clear();
                break;
            }
            let title: Option<String> = conn
                .query_row(
                    "SELECT title FROM module_pages WHERE id=?1",
                    params![page_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(title) = title else {
                sides.clear();
                break;
            };
            let Some((version_id, position, module_id, _module_name)) =
                module_page_anchor(conn, page_id)?
            else {
                sides.clear();
                break;
            };
            sides.push(ModuleSuspectedPairSide {
                page_id: page_id.clone(),
                title,
                thumb_version_id: version_id,
                thumb_pos: position.max(0) as usize,
                module_id,
            });
        }
        if sides.len() == 2 {
            let b = sides.pop().unwrap();
            let a = sides.pop().unwrap();
            out.push(ModuleSuspectedPair { a, b });
        }
        if out.len() >= 50 {
            break;
        }
    }
    Ok(out)
}

/// The speaker notes (讲稿) recorded on a page entity's canonical
/// content record. `None` when the entity has no canonical content
/// record at all (record-less stock); `Some("")` when a record
/// exists but carries no notes.
pub fn page_notes_text(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT notes_text FROM module_page_contents WHERE page_id=?1",
        params![page_id], |r| r.get(0),
    ).optional()
}

/// Replace the speaker notes on a page entity's canonical content
/// record. Only an existing record is updated: a record is never
/// fabricated for a record-less entity. Returns whether a record
/// existed.
pub fn set_page_notes_text(conn: &Connection, page_id: &str, notes_text: &str) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE module_page_contents SET notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    Ok(changed > 0)
}

/// Move a page entity to a rebuilt content package after a
/// speaker-notes edit (design V2 §1.4): the entity row's
/// content pointer, the content record's three fingerprints
/// and the recorded notes move in one transaction, so no
/// reader can observe the new notes under the old fingerprint.
pub fn replace_page_notes(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    notes_text: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE module_pages SET content_hash=?2, updated_ms=?3 WHERE id=?1",
        params![page_id, content_hash, crate::auth::now_ms()],
    )?;
    set_page_content_full(&tx, page_id, content_hash, fingerprint, text_fp, loose_fp)?;
    tx.execute(
        "UPDATE module_page_contents SET notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    tx.commit()
}

/// Mark a page entity's fingerprints pending recompute (design
/// V2 §1.4, second option): an edit changed the content (the
/// speaker notes) but the stored package could not be rebuilt
/// to carry it, so the recorded fingerprints no longer
/// describe the content. They are blanked -- an empty
/// fingerprint never participates in exact reuse or in
/// whole-deck comparison -- while the edited notes are still
/// recorded. The next content edit through the canonical
/// chain recomputes all three from real bytes.
pub fn mark_page_fingerprint_pending(
    conn: &Connection,
    page_id: &str,
    notes_text: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE module_page_contents SET fingerprint='', text_fp='', loose_fp='',
            notes_text=?2, updated_ms=?3 WHERE page_id=?1",
        params![page_id, notes_text, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Replace a page entity's content and metadata in one transaction:
/// the shared entity row and its canonical content record move
/// together, so every reference observes the same new content.
pub fn replace_page_content(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    update_page(&tx, page_id, content_hash, title, description)?;
    set_page_content(&tx, page_id, content_hash, fingerprint)?;
    tx.commit()
}

/// Record a page entity's canonical content record with all
/// three content fingerprints written unconditionally. This
/// is the content-edit chain's writer (design V2 §1.3): the
/// caller recomputed every fingerprint from the very bytes
/// being stored, so there is nothing to preserve -- unlike
/// `set_page_content`, whose keep-on-empty fingerprint
/// semantic exists for writers that replace content bytes
/// without holding a recomputed fingerprint, and which must
/// therefore never be fed a content change that DID recompute
/// one (the stale-value divergence §1.3 forbids enters
/// through exactly that mix-up).
pub fn set_page_content_full(
    conn: &Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(page_id) DO UPDATE SET content_hash=excluded.content_hash,
             fingerprint=excluded.fingerprint, text_fp=excluded.text_fp,
             loose_fp=excluded.loose_fp, updated_ms=excluded.updated_ms",
        params![page_id, content_hash, fingerprint, text_fp, loose_fp, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// [`replace_page_content`] with the auxiliary signals: the
/// shared entity row and its canonical content record (all
/// three fingerprints) move together in one transaction.
/// This is the variant the Store content-edit entry uses,
/// because it recomputes every fingerprint from the stored
/// bytes (design V2 §1.3).
pub fn replace_page_content_full(
    conn: &mut Connection,
    page_id: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    update_page(&tx, page_id, content_hash, title, description)?;
    set_page_content_full(&tx, page_id, content_hash, fingerprint, text_fp, loose_fp)?;
    tx.commit()
}

/// Add another use of an existing global page entity. Ordinary drag/drop and
/// module-version copying use this path; the source page is never cloned.
pub fn reference_page(
    conn: &mut Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
) -> rusqlite::Result<Page> {
    let tx = conn.transaction()?;
    let page = append_reference_tx(&tx, version_id, language, page_id)?;
    tx.commit()?;
    Ok(page)
}

/// The transaction body of [`reference_page`]: one more use of
/// an existing global page entity, created on the caller's
/// transaction. Its established callers place the page by a
/// user gesture (drag/drop onto a group), so the reference is
/// born 'manual' (design V2 §5, amendment note 4). The import
/// commit phase, whose landing is caller-named or
/// detection-decided, calls the provenance variant below.
pub fn append_reference_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
) -> rusqlite::Result<Page> {
    append_reference_prov_tx(conn, version_id, language, page_id, "manual")
}

/// [`append_reference_tx`] with the landing provenance recorded
/// on the new reference (design V2 §5, line P5-6).
pub fn append_reference_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
    provenance: &str,
) -> rusqlite::Result<Page> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id], |r| r.get(0),
    )?;
    if !exists { return Err(rusqlite::Error::QueryReturnedNoRows); }
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group.id], |r| r.get(0),
    )?;
    let reference_id = crate::auth::new_id("pref");
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![reference_id, group.id, page_id, position, crate::auth::now_ms(), provenance],
    )?;
    page_by_reference(conn, &reference_id)
}

/// Every live reference of one page entity, as (group language,
/// provenance) pairs in landing order: the fact base the import
/// language recheck reads (fingerprint port design §6.2, line
/// P5-6). Group language is the language the reference actually
/// stands in; provenance is how that landing was decided.
pub fn reference_group_languages(
    conn: &Connection,
    page_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT l.language, r.provenance FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE r.page_id=?1
         ORDER BY r.created_ms, r.id",
    )?;
    let rows = stmt.query_map(params![page_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    rows.collect()
}

fn page_by_reference(conn: &Connection, reference_id: &str) -> rusqlite::Result<Page> {
    conn.query_row(
        "SELECT p.id,r.id,r.group_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance,
                (SELECT COUNT(*) FROM module_page_references x WHERE x.page_id=p.id)
         FROM module_pages p JOIN module_page_references r ON r.page_id=p.id
         LEFT JOIN module_page_contents c ON c.page_id=p.id
         WHERE r.id=?1",
        params![reference_id],
        |r| Ok(Page {
            id: r.get(0)?, reference_id: r.get(1)?, group_id: r.get(2)?, position: r.get(3)?,
            content_hash: r.get(4)?, title: r.get(5)?, description: r.get(6)?, notes_text: r.get(7)?,
            fingerprint: r.get(8)?, text_fp: r.get(9)?, loose_fp: r.get(10)?, provenance: r.get(11)?,
            reference_count: r.get(12)?,
        }),
    )
}

/// Copy a version into another module while preserving page-entity identity.
/// Only language groups and page references are copied; page entities are shared.
pub fn copy_version(
    conn: &mut Connection,
    source_version_id: &str,
    target_module_id: &str,
    kind: VersionKind,
    number: Option<&str>,
) -> rusqlite::Result<ModuleVersion> {
    if kind != VersionKind::Draft || number.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("copying a module version creates a draft; formalize it separately".into()));
    }
    let tx = conn.transaction()?;
    if resolve_version_id(&tx, source_version_id)? != source_version_id {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a consumed version".into()));
    }
    let source = get_version(&tx, source_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if source.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a version in the recycle bin".into()));
    }
    let copied = create_version(&tx, target_module_id, kind, number)?;
    for language in list_languages(&tx, &source.id)? {
        let (_, target_group) = ensure_language_group(&tx, &copied.id, &language.language)?;
        let refs = {
            let mut stmt = tx.prepare("SELECT page_id FROM module_page_references WHERE group_id=?1 ORDER BY position")?;
            { let rows = stmt.query_map(params![language.page_group_id], |r| r.get::<_, String>(0))?; rows.collect::<Result<Vec<_>, _>>()? }
        };
        for page_id in refs {
            let position: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
                params![target_group.id], |r| r.get(0)
            )?;
            // A version copy is a user gesture: the copied
            // references are born 'manual' (design V2 §5,
            // amendment note 4).
            tx.execute(
                "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
                 VALUES(?1,?2,?3,?4,?5,'manual')",
                params![crate::auth::new_id("pref"), target_group.id, page_id, position, crate::auth::now_ms()]
            )?;
        }
    }
    tx.commit()?;
    Ok(copied)
}

/// Load a module version and reject malformed legacy-style combinations.
pub fn get_version(conn: &Connection, id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.id=?1",
        params![id],
        |r| {
            let kind: String = r.get(2)?;
            Ok(ModuleVersion {
                id: r.get(0)?,
                module_id: r.get(1)?,
                kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
                number: r.get(3)?,
                created_ms: r.get(4)?,
                position: r.get(5)?,
                trashed_ms: r.get(6)?,
                name: r.get(7)?,
            })
        },
    ).optional()
}

/// Rename a version: write its card name (schema 20, user
/// ruling 2026-12-11). The name is a display label only —
/// the id stays the identity and the number stays the
/// business label; formalizing, moving, merging and the
/// recycle bin never touch it. An empty name is refused
/// (the assembly rename's caliber): unnamed is the state a
/// version is born in, not a rename target.
pub fn rename_version(
    conn: &Connection,
    version_id: &str,
    name: &str,
) -> rusqlite::Result<ModuleVersion> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "version name is required".into(),
        ));
    }
    let changed = conn.execute(
        "UPDATE module_versions SET name=?2 WHERE id=?1",
        params![version_id, name],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "version not found: {version_id}"
        )));
    }
    get_version(conn, version_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("version not found: {version_id}"))
    })
}

/// Whether a version currently sits in the recycle bin. Trashed versions
/// keep their content but are not active stock (rulings 2026-12-05
/// 23:46-23:48).
pub fn is_version_trashed(conn: &Connection, version_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_version_trash WHERE version_id=?1)",
        params![version_id],
        |r| r.get(0),
    )
}

/// Count a module's active formal versions: formal kind, not consumed by
/// a merge, and not in the recycle bin.
fn active_formal_count(conn: &Connection, module_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM module_versions
         WHERE module_id=?1 AND kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)",
        params![module_id],
        |r| r.get(0),
    )
}

fn active_formal_ids(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM module_versions
         WHERE module_id=?1 AND kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)"
    )?;
    let rows = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?;
    rows.collect()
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
/// A chain that ends on a trashed version lands on the module's latest
/// active formal version instead: trashed versions count as gone for
/// resolution (rulings 2026-12-05 23:43/23:47).
pub fn get_resolved_version(conn: &Connection, version_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    let resolved = resolve_version_id(conn, version_id)?;
    match get_version(conn, &resolved)? {
        Some(version) if version.trashed_ms.is_none() => Ok(Some(version)),
        Some(version) => latest_active_formal_version(conn, &version.module_id),
        None => Ok(None),
    }
}

/// Lenient version-number parse used only for read-time resolution. Missing
/// trailing segments count as zero ("2.0" == 2.0.0, "3" == 3.0.0); a number
/// that cannot be understood at all yields None, so one malformed stored
/// number can never fail an entire resolution pass (ruling 2026-12-05
/// 23:26). Number *generation* keeps using the strict parser in
/// `next_module_number`.
fn parse_version_number_lenient(number: &str) -> Option<SemVer> {
    let trimmed = number.trim();
    let body = trimmed
        .strip_prefix('V')
        .or_else(|| trimmed.strip_prefix('v'))
        .unwrap_or(trimmed);
    let mut parts = [0u64; 3];
    let mut count = 0usize;
    for segment in body.split('.') {
        if count >= 3 { return None; }
        parts[count] = segment.trim().parse::<u64>().ok()?;
        count += 1;
    }
    if count == 0 { return None; }
    Some(SemVer::new(parts[0], parts[1], parts[2]))
}

/// All active formal versions of a module: formal, not consumed
/// (tombstoned), and not in the recycle bin (rulings 2026-12-05
/// 23:26/23:47).
fn active_formal_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1 AND v.kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
           AND t.version_id IS NULL"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
            position: r.get(5)?,
            trashed_ms: r.get(6)?,
            name: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// The greatest-numbered version in a set under the lenient parse:
/// versions whose stored number cannot be parsed are skipped rather
/// than failing the lookup, and ties break by creation time, then
/// id, so the answer is deterministic (ruling 2026-12-05 23:26).
fn greatest_numbered_version(versions: &[ModuleVersion]) -> Option<ModuleVersion> {
    let mut best: Option<(SemVer, &ModuleVersion)> = None;
    for version in versions {
        let Some(parsed) = version.number.as_deref().and_then(parse_version_number_lenient) else { continue };
        let replace = match &best {
            None => true,
            Some((best_number, best_version)) => {
                parsed > *best_number
                    || (parsed == *best_number
                        && (version.created_ms, version.id.as_str())
                            > (best_version.created_ms, best_version.id.as_str()))
            }
        };
        if replace { best = Some((parsed, version)); }
    }
    best.map(|(_, version)| version.clone())
}

/// Whether one version carries a page group in one language —
/// the carrier test the per-language resolution walks with.
fn version_carries_language(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_language_contents l
         JOIN module_page_groups g ON g.language_content_id=l.id
         WHERE l.version_id=?1 AND l.language=?2)",
        params![version_id, language],
        |r| r.get(0),
    )
}

/// The module's pinned in-use version, resolved against the
/// module's active formal set (line YC): the pin stands only
/// while the version it names is in that set — formal,
/// unconsumed, untrashed, and this module's own (the set is
/// queried per module, so membership proves all four). Every
/// mutation that can break the pin refreshes it in its own
/// transaction (`refresh_in_use_pin_tx`), so a stale pin
/// should never be observed; if one somehow is, it reads as
/// no pin here rather than failing the resolution — this
/// function is the single road every in-use read travels,
/// and it never fails on a pin.
fn pinned_in_use_version(
    conn: &Connection,
    module_id: &str,
    formals: &[ModuleVersion],
) -> rusqlite::Result<Option<ModuleVersion>> {
    let pinned: Option<String> = conn
        .query_row(
            "SELECT pinned_in_use_version_id FROM modules WHERE id=?1",
            params![module_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(pinned) = pinned else {
        return Ok(None);
    };
    Ok(formals.iter().find(|v| v.id == pinned).cloned())
}

/// The module's in-use version, language aside — THE single
/// resolution point every language-free "current version"
/// read travels (line YC, user ruling 2026-12-07 12:37,
/// the dual mode): the pinned version while a pin stands
/// (`set_module_in_use_pin`), otherwise the derived
/// 保持最新 — the active formal version with the greatest
/// version number (§15.6). Index follow-latest entries no
/// longer use this global form — they resolve per language
/// (`latest_active_formal_version_for_language`, ruling
/// 2026-12-06 00:09), whose pin interaction is defined
/// there. This form serves the language-free callers:
/// trash-time re-anchoring of live index heads (K line),
/// the resolved-read fallbacks, the wall seat. Number
/// *generation* never reads here (`next_module_number`
/// computes from the active formal set directly), so a
/// pin can never skew a fresh number.
pub fn latest_active_formal_version(conn: &Connection, module_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    let versions = active_formal_versions(conn, module_id)?;
    if let Some(pinned) = pinned_in_use_version(conn, module_id, &versions)? {
        return Ok(Some(pinned));
    }
    Ok(greatest_numbered_version(&versions))
}

/// The outcome of resolving follow-latest for one display language:
/// the winning version, the language it was actually resolved in,
/// and whether that language is a fallback rather than the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageLatestResolution {
    pub version: ModuleVersion,
    pub language: String,
    pub fell_back: bool,
}

/// Follow-latest resolved per language (ruling 2026-12-06 00:09,
/// superseding the \§15.6 "globally greatest number first" reading
/// for index entries): among the module's active formal versions
/// that carry a page group in the requested language, the greatest
/// version number wins — the greatest-number rule applies *inside*
/// each language. Only when no active formal version carries the
/// requested language is the base-language order walked, one
/// language at a time, repeating the same rule; the first language
/// with any candidate wins and is reported with `fell_back` set.
/// Drafts never participate (they carry no number), and neither do
/// consumed or trashed versions. Different languages may land on
/// different versions of the same module.
///
/// The in-use pin (line YC, ruling 2026-12-07 12:37) stands in
/// front of the walk: while a pin stands, the pinned version IS
/// the module's in-use version in every language, so this
/// resolution returns it unconditionally. The reported language
/// is the first candidate the pinned version carries; when it
/// carries none of the candidates, its own first language (the
/// `list_languages` order) is reported with `fell_back` set —
/// the presentation lands on the pinned version and the
/// mismatch surfaces as the standing missing-translation mark,
/// exactly as a fixed entry whose version lacks the requested
/// language presents (ruling 2026-12-06 00:18: one mark for both
/// fallback kinds). A pinned version carrying no language group
/// at all has nothing to present in any language and falls
/// through to the derived walk below.
pub fn latest_active_formal_version_for_language(
    conn: &Connection,
    module_id: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<LanguageLatestResolution>> {
    let requested = requested_language.trim().to_ascii_lowercase();
    let mut candidates: Vec<String> = Vec::new();
    if !requested.is_empty() {
        candidates.push(requested.clone());
    }
    for base in base_languages {
        let code = base.trim().to_ascii_lowercase();
        if !code.is_empty() && !candidates.contains(&code) {
            candidates.push(code);
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let versions = active_formal_versions(conn, module_id)?;
    if versions.is_empty() {
        return Ok(None);
    }
    if let Some(pinned) = pinned_in_use_version(conn, module_id, &versions)? {
        for candidate in &candidates {
            if version_carries_language(conn, &pinned.id, candidate)? {
                return Ok(Some(LanguageLatestResolution {
                    version: pinned,
                    language: candidate.clone(),
                    fell_back: *candidate != requested,
                }));
            }
        }
        let own = list_languages(conn, &pinned.id)?;
        if let Some(first) = own.first() {
            return Ok(Some(LanguageLatestResolution {
                version: pinned,
                language: first.language.clone(),
                fell_back: true,
            }));
        }
    }
    for candidate in &candidates {
        let mut carriers: Vec<ModuleVersion> = Vec::new();
        for version in &versions {
            if version_carries_language(conn, &version.id, candidate)? {
                carriers.push(version.clone());
            }
        }
        if let Some(version) = greatest_numbered_version(&carriers) {
            return Ok(Some(LanguageLatestResolution {
                version,
                language: candidate.clone(),
                fell_back: *candidate != requested,
            }));
        }
    }
    Ok(None)
}

/// Interpret an index entry's stored policy. Only an explicit latest policy
/// ({"mode":"latest"}) follows the module's latest formal version; every
/// other shape ({"mode":"locked"}, a missing mode, malformed JSON) is a
/// fixed reference resolved by stable version ID (handover §8.1/§8.2).
/// The version slot an index entry occupies for its module
/// (rulings 2026-12-06 02:15/02:19): the follow-latest policy
/// takes the module's single latest slot; a fixed entry takes
/// the slot of the version it pins, keyed by the stable version
/// ID — never the display number string.
fn entry_slot_key(is_latest: bool, version_id: &str) -> String {
    if is_latest { "latest".to_string() } else { format!("fixed:{version_id}") }
}

pub fn entry_policy_is_latest(policy_json: &str) -> bool {
    if policy_json.trim() == "latest" { return true; }
    serde_json::from_str::<serde_json::Value>(policy_json)
        .ok()
        .and_then(|value| {
            value.get("mode")
                .and_then(|mode| mode.as_str())
                .map(|mode| mode.trim().eq_ignore_ascii_case("latest"))
        })
        .unwrap_or(false)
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
        if source.module_id != subject.module_id {
            return Err(rusqlite::Error::InvalidParameterName("versions can only be merged within the same module".into()));
        }
        if resolve_version_id(conn, &source.id)? != source.id {
            return Err(rusqlite::Error::InvalidParameterName("a consumed version cannot be merged again".into()));
        }
        consumed.push(id.clone());
    }
    if subject.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("a version in the recycle bin cannot be a merge subject".into()));
    }
    for id in &consumed {
        if is_version_trashed(conn, id)? {
            return Err(rusqlite::Error::InvalidParameterName("a version in the recycle bin cannot be merged".into()));
        }
    }
    if subject.kind == VersionKind::Draft {
        // Invariant (ruling 2026-12-05 23:40/23:41): a merge must not
        // leave a module with zero active formal versions. Only a draft
        // subject can do that, by consuming every active formal version
        // (a formal subject keeps the module stocked by surviving).
        let active_formals = active_formal_ids(conn, &subject.module_id)?;
        if !active_formals.is_empty()
            && active_formals.iter().all(|id| consumed.contains(id)) {
            return Err(rusqlite::Error::InvalidParameterName(
                "merge would leave the module without an active formal version".into()
            ));
        }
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
/// Atomically merge language groups into the explicit subject version.
/// Source references append in request order; global page entities are never
/// copied or deduplicated. A language absent from the subject is moved intact.
pub fn merge_versions(
    conn: &mut Connection,
    request: &VersionMergeRequest,
) -> rusqlite::Result<VersionMergeOutcome> {
    let tx = conn.transaction()?;
    let plan = plan_merge(&tx, request)?;
    let mut languages = 0usize;
    let mut pages = 0usize;
    for source_id in &plan.consumed_version_ids {
        let source_langs = {
            let mut stmt = tx.prepare("SELECT id,language FROM module_language_contents WHERE version_id=?1 ORDER BY language")?;
            { let rows = stmt.query_map(params![source_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?; rows.collect::<Result<Vec<_>, _>>()? }
        };
        for (source_language_id, language) in source_langs {
            languages+=1;
            let source_group: String = tx.query_row(
                "SELECT id FROM module_page_groups WHERE language_content_id=?1",
                params![source_language_id], |r| r.get(0)
            )?;
            let target: Option<(String, String) >= tx.query_row(
                "SELECT l.id,g.id FROM module_language_contents l
                 JOIN module_page_groups g ON g.language_content_id=l.id
                 WHERE l.version_id=?1 AND l.language=?2",
                params![plan.survivor_version_id, language], |r| Ok((r.get(0)?, r.get(1)?))
            ).optional()?;
            if let Some((_target_language_id, target_group)) = target {
                let start: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
                    params![target_group], |r| r.get(0)
                )?;
                let refs = {
                    let mut stmt = tx.prepare("SELECT id FROM module_page_references WHERE group_id=?1 ORDER BY position")?;
                    { let rows = stmt.query_map(params![source_group], |r| r.get::<_, String>(0))?; rows.collect::<Result<Vec<_>, _>>()? }
                };
                for (offset, reference_id) in refs.iter().enumerate() {
                    tx.execute(
                        "UPDATE module_page_references SET group_id=?2,position=?3 WHERE id=?1",
                        params![reference_id, target_group, start + offset as i64]
                    )?;
                }
                pages+=refs.len();
                tx.execute("DELETE FROM module_language_contents WHERE id=?1", params![source_language_id])?;
            } else {
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM module_page_references WHERE group_id=?1",
                    params![source_group], |r| r.get(0)
                )?;
                tx.execute(
                    "UPDATE module_language_contents SET version_id=?2 WHERE id=?1",
                    params![source_language_id, plan.survivor_version_id]
                )?;
                pages+=count as usize;
            }
        }
    }
    // Fixed-entry purity (ruling 2026-12-06 00:13, no exceptions): a
    // fixed entry may only point at a formal version. When a draft
    // subject consumes a formal version, fixed entries pinned to that
    // formal version are NOT migrated onto the draft subject; the
    // re-anchor converts them to the follow-latest policy instead, in
    // the exact conversion form the deletion path uses
    // (convert_fixed_head_entries_to_latest_on_trash, line K2). A
    // formal subject migrates every entry as before, so the
    // conversion set stays empty in that case.
    let mut convert_fixed_from: Vec<String> = Vec::new();
    if plan.result_kind == VersionKind::Draft {
        for source_id in &plan.consumed_version_ids {
            if get_version(&tx, source_id)?.map(|version| version.kind) == Some(VersionKind::Formal) {
                convert_fixed_from.push(source_id.clone());
            }
        }
    }
    reanchor_index_branch_heads(&tx, &plan.survivor_version_id, &plan.module_id, &plan.consumed_version_ids, &convert_fixed_from)?;
    for source_id in &plan.consumed_version_ids {
        tx.execute(
            "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
             VALUES(?1,?2,?3)",
            params![source_id, plan.survivor_version_id, crate::auth::now_ms()]
        )?;
    }
    // The in-use pin follows the consumption chain like a
    // fixed entry does (line YC): onto a formal survivor it
    // moves; under a draft subject it clears with the fixed
    // entries' conversion above.
    refresh_in_use_pin_tx(&tx, &plan.module_id)?;
    tx.commit()?;
    Ok(VersionMergeOutcome {
        survivor_version_id: plan.survivor_version_id,
        consumed_version_ids: plan.consumed_version_ids,
        merged_language_count: languages,
        merged_page_count: pages,
    })
}

/// Module-merge counterpart of `reanchor_index_branch_heads`: every
/// active branch head carrying an entry for the dissolved source module
/// receives a replacement commit in which those entries belong to the
/// target module. Follow-latest entries re-anchor to the target module:
/// their stored version ID becomes the target's current latest active
/// formal version when one exists, so the stored head matches what
/// read-time resolution yields; when the target has no active formal
/// version the transferred version ID is kept and resolution falls back
/// to it. Fixed entries convert to follow-latest in place (ruling
/// 2026-12-06 00:12): a fixed entry may only pin a formal version, and
/// the transferred version arrives as a draft, so the entry keeps its
/// identity and position but switches policy and anchors exactly like a
/// follow-latest entry — the same conversion deletion applies when a
/// pinned version stops being formal. Historical commits are never
/// rewritten.
fn reanchor_index_branch_heads_for_module(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<usize> {
    let target_latest_id = latest_active_formal_version(tx, target_module_id)?.map(|version| version.id);
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL ORDER BY index_id,name"
    )?;
    let branches = stmt.query_map([], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut changed_branches = 0usize;
    for (index_id, branch, head_id) in branches {
        let mut entry_stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position"
        )?;
        let rows = entry_stmt.query_map(params![head_id], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(entry_stmt);

        if !rows.iter().any(|row| row.1 == source_module_id) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','模块合并：引用重锚定',?5)",
            params![commit_id, index_id, branch, head_id, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let (new_module, new_version, new_policy, new_payload) = if module_id != source_module_id {
                (module_id, version_id, policy_json, entry_json)
            } else {
                let mut payload: serde_json::Value = serde_json::from_str(&entry_json)
                    .map_err(|_| rusqlite::Error::InvalidParameterName("stored index entry JSON is invalid".into()))?;
                let object = payload.as_object_mut()
                    .ok_or_else(|| rusqlite::Error::InvalidParameterName("stored index entry must be an object".into()))?;
                object.insert("module_id".into(), serde_json::Value::String(target_module_id.to_string()));
                let anchored = target_latest_id.clone().unwrap_or_else(|| version_id.clone());
                object.insert("version_id".into(), serde_json::Value::String(anchored.clone()));
                // A fixed entry may only pin a formal version. The
                // transferred version arrives as a draft, so a fixed
                // entry anchored at the source module converts to
                // follow-latest in place — same entry, same position —
                // and anchors exactly like a native follow-latest entry
                // (ruling 2026-12-06 00:12). Follow-latest entries keep
                // their stored policy untouched.
                let new_policy = if entry_policy_is_latest(&policy_json) {
                    policy_json
                } else {
                    "{\"mode\":\"latest\"}".to_string()
                };
                (target_module_id.to_string(), anchored, new_policy, payload.to_string())
            };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, new_module, new_version, language, new_policy, new_payload],
            )?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id, branch, commit_id],
        )?;
        changed_branches += 1;
    }
    Ok(changed_branches)
}

/// Atomically merge a whole module into another module (rulings
/// 2026-12-05 23:30 and 23:52). Every version of the source module —
/// drafts, active formal versions and consumed tombstones alike —
/// changes ownership to the target module with its identity unchanged,
/// and every transferred version becomes a draft: formal versions
/// surrender their numbers (the numbers are released, never carried
/// over and never renumbered), so the target module's own versions,
/// numbers, active formal set and follow-latest target are completely
/// untouched and no number collision can arise. Consumption mappings
/// reference version IDs only, so they transfer implicitly with the
/// version set — both endpoints move together and no chain breaks.
/// Language contents, page groups and page references are keyed by
/// version ID and move with their versions. Index branch heads that
/// reference the source module are re-anchored in the same transaction
/// (see `reanchor_index_branch_heads_for_module`); historical commits
/// keep resolving by version ID. The source module row is dissolved
/// last. The "at least one active formal version" invariant governs
/// versions inside a living module; a module that ceases to exist is
/// not subject to it, and the target's formal set never shrinks here.
pub fn merge_modules(
    conn: &mut Connection,
    request: &ModuleMergeRequest,
) -> rusqlite::Result<ModuleMergeOutcome> {
    if request.source_module_id == request.target_module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a module cannot be merged into itself".into(),
        ));
    }
    let tx = conn.transaction()?;
    get_module(&tx, &request.target_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    get_module(&tx, &request.source_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let (transferred_version_ids, demoted_formal_count, reanchored_branch_count) =
        dissolve_module_into_tx(&tx, &request.source_module_id, &request.target_module_id)?;
    tx.commit()?;
    Ok(ModuleMergeOutcome {
        target_module_id: request.target_module_id.clone(),
        dissolved_module_id: request.source_module_id.clone(),
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    })
}

/// The dissolve half of a module merge, on the caller's
/// transaction (shared by `merge_modules` and the simple
/// bind): every version of the source module changes ownership
/// to the target as a draft, index branch heads re-anchor, and
/// the source module row is deleted. Both modules must already
/// be known to exist. Returns the transferred version IDs in
/// the source's version order, the demoted formal count and
/// the re-anchored branch count.
fn dissolve_module_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<(Vec<String>, usize, usize)> {
    // Snapshot the source version set in its established order. The set
    // includes consumed tombstones: they are versions of the source
    // module and transfer with everything else.
    let transferred_version_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM module_versions WHERE module_id=?1 ORDER BY position,created_ms,id",
        )?;
        let rows = stmt.query_map(params![source_module_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    // Demote before moving: once every source version is a draft, the
    // active-formal-number uniqueness triggers have nothing to conflict
    // with in the target module.
    let demoted_formal_count = tx.execute(
        "UPDATE module_versions SET kind='draft', number=NULL
         WHERE module_id=?1 AND kind='formal'",
        params![source_module_id],
    )?;

    // Append the transferred set after the target's existing versions,
    // preserving the source's relative order.
    let position_base: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        params![target_module_id],
        |r| r.get(0),
    )?;
    for (offset, version_id) in transferred_version_ids.iter().enumerate() {
        tx.execute(
            "UPDATE module_versions SET module_id=?2, position=?3 WHERE id=?1",
            params![version_id, target_module_id, position_base + offset as i64],
        )?;
    }

    let reanchored_branch_count =
        reanchor_index_branch_heads_for_module(tx, source_module_id, target_module_id)?;

    tx.execute("DELETE FROM modules WHERE id=?1", params![source_module_id])?;
    Ok((
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    ))
}

/// The simple-bind probe, shared by the read-only check and
/// the combination's in-transaction re-check (line YO). The
/// three gates, in order: (1) the source module carries
/// exactly one active formal version — drafts alongside do not
/// block; (2) the target module has an in-use version under
/// the unified resolution (the YC pin stands in front of the
/// keep-latest derivation), which anchors the bind without
/// ambiguity; (3) every language page group of the source
/// formal version is absent from that anchor version — one
/// group per language per version, so a shared language can
/// never land.
fn simple_bind_probe_on(
    conn: &Connection,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<SimpleBindProbe> {
    if source_module_id == target_module_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a module cannot be merged into itself".into(),
        ));
    }
    get_module(conn, target_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    get_module(conn, source_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut probe = SimpleBindProbe {
        eligible: false,
        blocked_code: None,
        overlap_languages: Vec::new(),
        source_formal_version_id: None,
        anchor_version_id: None,
        source_languages: Vec::new(),
    };
    let formals = active_formal_versions(conn, source_module_id)?;
    if formals.len() != 1 {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE.to_string());
        return Ok(probe);
    }
    let formal = formals
        .into_iter()
        .next()
        .expect("one active formal version");
    probe.source_formal_version_id = Some(formal.id.clone());
    probe.source_languages = list_languages(conn, &formal.id)?
        .into_iter()
        .map(|content| content.language)
        .collect();
    let Some(anchor) = latest_active_formal_version(conn, target_module_id)? else {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_TARGET_NO_IN_USE.to_string());
        return Ok(probe);
    };
    probe.anchor_version_id = Some(anchor.id.clone());
    let anchor_languages: std::collections::HashSet<String> = list_languages(conn, &anchor.id)?
        .into_iter()
        .map(|content| content.language)
        .collect();
    probe.overlap_languages = probe
        .source_languages
        .iter()
        .filter(|language| anchor_languages.contains(*language))
        .cloned()
        .collect();
    if !probe.overlap_languages.is_empty() {
        probe.blocked_code = Some(SIMPLE_BIND_BLOCK_LANGUAGE_OVERLAP.to_string());
        return Ok(probe);
    }
    probe.eligible = true;
    Ok(probe)
}

/// Read-only simple-bind check (line YO): would dropping the
/// source module onto the target module bind simply, and if
/// not, why not. Writes nothing.
pub fn simple_bind_probe(
    conn: &Connection,
    source_module_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<SimpleBindProbe> {
    simple_bind_probe_on(conn, source_module_id, target_module_id)
}

/// Atomically simple-bind a whole module into another module
/// (line YO; the old model's drag combination rebuilt on the
/// canonical model, user rulings 2026-12-07 13:45/13:46). One
/// transaction, all-or-nothing: the probe is re-checked inside
/// the transaction, then the source's one active formal
/// version gives up every language page group it carries —
/// group rows move intact, page references keep their identity
/// and order, the shared page entities are never copied — into
/// the target module's in-use version, where each group lands
/// under its own language. The emptied formal version is
/// consumed by that anchor (the `merge_versions` tombstone),
/// so identities that pointed at it resolve to the anchor that
/// now carries its pages. Everything else the source module
/// owns dissolves exactly as an ordinary module merge
/// dissolves it (`dissolve_module_into_tx`): versions transfer
/// as drafts, index branch heads re-anchor under the standing
/// fixed-purity and slot rules, the source module row is
/// deleted last.
pub fn merge_modules_simple_bind(
    conn: &mut Connection,
    request: &ModuleMergeRequest,
) -> rusqlite::Result<SimpleBindOutcome> {
    let tx = conn.transaction()?;
    let probe = simple_bind_probe_on(&tx, &request.source_module_id, &request.target_module_id)?;
    if !probe.eligible {
        return Err(rusqlite::Error::InvalidParameterName(
            "不满足简单绑定条件".into(),
        ));
    }
    let source_formal_version_id = probe
        .source_formal_version_id
        .clone()
        .expect("an eligible probe names the source formal version");
    let anchor_version_id = probe
        .anchor_version_id
        .clone()
        .expect("an eligible probe names the anchor version");

    // Move the page groups: a language content row carries its
    // page group and every reference with it, so re-homing the
    // row lands the whole group under the anchor version.
    let contents = list_languages(&tx, &source_formal_version_id)?;
    let mut moved_page_count = 0usize;
    for content in &contents {
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM module_page_references WHERE group_id=?1",
            params![content.page_group_id],
            |r| r.get(0),
        )?;
        moved_page_count += count as usize;
        tx.execute(
            "UPDATE module_language_contents SET version_id=?2 WHERE id=?1",
            params![content.id, anchor_version_id],
        )?;
    }
    let moved_language_count = contents.len();

    // The emptied formal version is consumed by the anchor.
    tx.execute(
        "INSERT INTO module_version_consumptions(version_id,survivor_version_id,consumed_ms)
         VALUES(?1,?2,?3)",
        params![
            source_formal_version_id,
            anchor_version_id,
            crate::auth::now_ms()
        ],
    )?;

    let (transferred_version_ids, demoted_formal_count, reanchored_branch_count) =
        dissolve_module_into_tx(&tx, &request.source_module_id, &request.target_module_id)?;
    tx.commit()?;
    Ok(SimpleBindOutcome {
        target_module_id: request.target_module_id.clone(),
        dissolved_module_id: request.source_module_id.clone(),
        anchor_version_id,
        source_formal_version_id,
        moved_language_count,
        moved_page_count,
        transferred_version_ids,
        demoted_formal_count,
        reanchored_branch_count,
    })
}
pub fn create_index(conn: &mut Connection, name: &str) -> rusqlite::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    let tx = conn.transaction()?;
    let id = crate::auth::new_id("idx");
    let now = crate::auth::now_ms();
    tx.execute("INSERT INTO module_indexes(id,name,created_ms) VALUES(?1,?2,?3)", params![id, name, now])?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![id, now],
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
        note: String::new(),
        created_ms: crate::auth::now_ms(),
        seat: 0,
    };
    tx.execute(
        "INSERT INTO module_indexes(id,name,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5)",
        params![index.id, index.name, index.group_id, index.folder_id, index.created_ms],
    )?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![index.id, index.created_ms],
    )?;
    tx.commit()?;
    Ok(index)
}

pub fn get_index(conn: &Connection, index_id: &str) -> rusqlite::Result<Option<ModuleIndex>> {
    conn.query_row(
        "SELECT id,name,group_id,folder_id,note,created_ms,seat FROM module_indexes WHERE id=?1",
        params![index_id],
        |r| {
            Ok(ModuleIndex {
                id: r.get(0)?,
                name: r.get(1)?,
                group_id: r.get(2)?,
                folder_id: r.get(3)?,
                note: r.get(4)?,
                created_ms: r.get(5)?,
                seat: r.get(6)?,
            })
        },
    )
    .optional()
}

pub fn list_indexes(conn: &Connection) -> rusqlite::Result<Vec<ModuleIndex>> {
    let mut stmt = conn.prepare("SELECT id,name,group_id,folder_id,note,created_ms,seat FROM module_indexes ORDER BY created_ms DESC,id")?;
    let rows = stmt.query_map([], |r| {
        Ok(ModuleIndex {
            id: r.get(0)?,
            name: r.get(1)?,
            group_id: r.get(2)?,
            folder_id: r.get(3)?,
            note: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// One row of the canonical export ledger (line YQ, schema
/// 18): a canonical export of an index that actually
/// produced a file, recorded by the export seat after the
/// write. The index detail header's 导出记录 tab reads this
/// table and nothing else — there is no legacy export
/// ledger to consult.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexExport {
    pub id: String,
    pub index_id: String,
    /// "pptx" / "pdf".
    pub kind: String,
    pub file_name: String,
    pub byte_count: i64,
    pub created_ms: i64,
}

/// Append one export to the index's ledger. The caller is
/// the canonical export seat, which calls only after the
/// file has been written (PPTX) or the render job accepted
/// (PDF) — a cancelled save dialog leaves no row.
pub fn record_index_export(
    conn: &Connection,
    index_id: &str,
    kind: &str,
    file_name: &str,
    byte_count: i64,
) -> rusqlite::Result<ModuleIndexExport> {
    let row = ModuleIndexExport {
        id: crate::auth::new_id("exp"),
        index_id: index_id.to_string(),
        kind: kind.to_string(),
        file_name: file_name.to_string(),
        byte_count,
        created_ms: crate::auth::now_ms(),
    };
    conn.execute(
        "INSERT INTO module_index_exports(id,index_id,kind,file_name,byte_count,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            row.id,
            row.index_id,
            row.kind,
            row.file_name,
            row.byte_count,
            row.created_ms
        ],
    )?;
    Ok(row)
}

/// The index's export ledger, newest first.
pub fn list_index_exports(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Vec<ModuleIndexExport>> {
    let mut stmt = conn.prepare(
        "SELECT id,index_id,kind,file_name,byte_count,created_ms
         FROM module_index_exports WHERE index_id=?1
         ORDER BY created_ms DESC,id DESC",
    )?;
    let rows = stmt.query_map(params![index_id], |r| {
        Ok(ModuleIndexExport {
            id: r.get(0)?,
            index_id: r.get(1)?,
            kind: r.get(2)?,
            file_name: r.get(3)?,
            byte_count: r.get(4)?,
            created_ms: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// One lightweight assembly (line ZC, schema 19): an
/// ordered handful of page-entity references saved under a
/// name — the 手工拼装 the retired library wall carried,
/// rebuilt on the canonical model. An assembly is NOT an
/// index: it holds no version slots, takes no part in
/// commits or branches, and is never submitted or landed.
/// Its whole life is build → view → reorder → export, and
/// its rows are pure references (§2.2): the same entity may
/// stand twice, and deleting the assembly deletes only the
/// reference rows — the entities live on (§2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssembly {
    pub id: String,
    pub name: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub page_count: i64,
}

/// One reference row of an assembly, in presentation
/// order: the entity's identity and its current title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssemblyPage {
    pub page_id: String,
    pub title: String,
    pub position: i64,
}

/// An assembly with its ordered references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssemblyDetail {
    pub assembly: ModuleAssembly,
    pub pages: Vec<ModuleAssemblyPage>,
}

fn read_assembly(conn: &Connection, assembly_id: &str) -> rusqlite::Result<Option<ModuleAssembly>> {
    conn.query_row(
        "SELECT a.id,a.name,a.created_ms,a.updated_ms,
                (SELECT COUNT(*) FROM module_assembly_pages p WHERE p.assembly_id=a.id)
         FROM module_assemblies a WHERE a.id=?1",
        params![assembly_id],
        |r| {
            Ok(ModuleAssembly {
                id: r.get(0)?,
                name: r.get(1)?,
                created_ms: r.get(2)?,
                updated_ms: r.get(3)?,
                page_count: r.get(4)?,
            })
        },
    )
    .optional()
}

/// Every assembly in the library, most recently touched
/// first.
pub fn list_assemblies(conn: &Connection) -> rusqlite::Result<Vec<ModuleAssembly>> {
    let mut stmt = conn.prepare(
        "SELECT a.id,a.name,a.created_ms,a.updated_ms,
                (SELECT COUNT(*) FROM module_assembly_pages p WHERE p.assembly_id=a.id)
         FROM module_assemblies a ORDER BY a.updated_ms DESC,a.id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ModuleAssembly {
            id: r.get(0)?,
            name: r.get(1)?,
            created_ms: r.get(2)?,
            updated_ms: r.get(3)?,
            page_count: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// One assembly with its references in saved order.
pub fn get_assembly(
    conn: &Connection,
    assembly_id: &str,
) -> rusqlite::Result<Option<ModuleAssemblyDetail>> {
    let Some(assembly) = read_assembly(conn, assembly_id)? else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT p.page_id,pg.title,p.position
         FROM module_assembly_pages p
         JOIN module_pages pg ON pg.id=p.page_id
         WHERE p.assembly_id=?1 ORDER BY p.position",
    )?;
    let rows = stmt.query_map(params![assembly_id], |r| {
        Ok(ModuleAssemblyPage {
            page_id: r.get(0)?,
            title: r.get(1)?,
            position: r.get(2)?,
        })
    })?;
    Ok(Some(ModuleAssemblyDetail {
        assembly,
        pages: rows.collect::<Result<_, _>>()?,
    }))
}

/// Create an assembly from page entities in the given
/// order. Every named page must exist — a dangling
/// reference is refused whole, never silently dropped —
/// and the same entity may stand more than once, exactly
/// as a language group may reference one entity twice
/// (§15.4). One transaction: the assembly and all its
/// reference rows land together or not at all.
pub fn create_assembly(
    conn: &mut Connection,
    name: &str,
    page_ids: &[String],
) -> rusqlite::Result<ModuleAssembly> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "assembly name is required".into(),
        ));
    }
    if page_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "an assembly needs at least one page".into(),
        ));
    }
    let tx = conn.transaction()?;
    for page_id in page_ids {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
            params![page_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "page not found: {page_id}"
            )));
        }
    }
    let now = crate::auth::now_ms();
    let assembly = ModuleAssembly {
        id: crate::auth::new_id("asm"),
        name: name.to_string(),
        created_ms: now,
        updated_ms: now,
        page_count: page_ids.len() as i64,
    };
    tx.execute(
        "INSERT INTO module_assemblies(id,name,created_ms,updated_ms) VALUES(?1,?2,?3,?4)",
        params![assembly.id, assembly.name, assembly.created_ms, assembly.updated_ms],
    )?;
    for (position, page_id) in page_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO module_assembly_pages(id,assembly_id,page_id,position,created_ms)
             VALUES(?1,?2,?3,?4,?5)",
            params![
                crate::auth::new_id("asp"),
                assembly.id,
                page_id,
                position as i64,
                now
            ],
        )?;
    }
    tx.commit()?;
    Ok(assembly)
}

/// Rename an assembly; the references are untouched.
pub fn rename_assembly(
    conn: &Connection,
    assembly_id: &str,
    name: &str,
) -> rusqlite::Result<ModuleAssembly> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "assembly name is required".into(),
        ));
    }
    let changed = conn.execute(
        "UPDATE module_assemblies SET name=?2,updated_ms=?3 WHERE id=?1",
        params![assembly_id, name, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    read_assembly(conn, assembly_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("assembly not found: {assembly_id}"))
    })
}

/// Rewrite an assembly's order. The given sequence must be
/// exactly the assembly's current references as a
/// multiset — a reorder moves references, it never adds or
/// drops them (membership changes are a new assembly or a
/// future edit surface, not a reorder).
pub fn reorder_assembly(
    conn: &mut Connection,
    assembly_id: &str,
    ordered_page_ids: &[String],
) -> rusqlite::Result<ModuleAssemblyDetail> {
    let tx = conn.transaction()?;
    let mut current: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT page_id FROM module_assembly_pages WHERE assembly_id=?1 ORDER BY position",
        )?;
        let rows = stmt.query_map(params![assembly_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    if current.is_empty() && read_assembly(&tx, assembly_id)?.is_none() {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    let mut given: Vec<String> = ordered_page_ids.to_vec();
    current.sort();
    given.sort();
    if current != given {
        return Err(rusqlite::Error::InvalidParameterName(
            "reorder must name exactly the assembly's current pages".into(),
        ));
    }
    let now = crate::auth::now_ms();
    tx.execute(
        "DELETE FROM module_assembly_pages WHERE assembly_id=?1",
        params![assembly_id],
    )?;
    for (position, page_id) in ordered_page_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO module_assembly_pages(id,assembly_id,page_id,position,created_ms)
             VALUES(?1,?2,?3,?4,?5)",
            params![
                crate::auth::new_id("asp"),
                assembly_id,
                page_id,
                position as i64,
                now
            ],
        )?;
    }
    tx.execute(
        "UPDATE module_assemblies SET updated_ms=?2 WHERE id=?1",
        params![assembly_id, now],
    )?;
    tx.commit()?;
    get_assembly(conn, assembly_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("assembly not found: {assembly_id}"))
    })
}

/// Delete an assembly and its reference rows. The page
/// entities are never touched (§2.6): the rows go away by
/// cascade, the entities and every other reference to them
/// stand.
pub fn delete_assembly(conn: &Connection, assembly_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_assemblies WHERE id=?1",
        params![assembly_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    Ok(())
}

/// One end of an index lineage relation, as the 派生关系
/// tab presents it (line YQ, schema 18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexLineageEntry {
    /// The OTHER index's id: the source for `source`, the
    /// derived index for `derived` rows.
    pub index_id: String,
    /// The other index's CURRENT name when it still lives
    /// in this library, else the name recorded at
    /// derivation time.
    pub name: String,
    /// True when the other index still lives in this
    /// library (the tab may offer to open it).
    pub exists: bool,
    /// The derivation kind: "frozen" (the local
    /// 固定到演示 copy) or "template" (line YW's
    /// create-from-template copy).
    pub kind: String,
    pub created_ms: i64,
}

/// An index's lineage, both directions (line YQ).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexLineage {
    /// The index this one was derived FROM, when a lineage
    /// row names one.
    pub source: Option<ModuleIndexLineageEntry>,
    /// The indexes derived FROM this one, oldest first.
    pub derived: Vec<ModuleIndexLineageEntry>,
}

/// Record that `index_id` was derived from
/// `source_index_id` (one row per derived index; a
/// re-derivation replaces the row). The source's name is
/// recorded verbatim so the provenance survives the
/// source's rename or deletion.
pub fn record_index_lineage(
    conn: &Connection,
    index_id: &str,
    source_index_id: &str,
    source_index_name: &str,
    kind: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO module_index_lineage(index_id,source_index_id,source_index_name,kind,created_ms)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(index_id) DO UPDATE SET
            source_index_id=excluded.source_index_id,
            source_index_name=excluded.source_index_name,
            kind=excluded.kind,
            created_ms=excluded.created_ms",
        params![
            index_id,
            source_index_id,
            source_index_name,
            kind,
            crate::auth::now_ms()
        ],
    )?;
    Ok(())
}

/// Read an index's lineage in both directions, resolving
/// the other end's current name against the live index
/// table when it is still there.
pub fn index_lineage(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<ModuleIndexLineage> {
    let source = conn
        .query_row(
            "SELECT source_index_id,source_index_name,kind,created_ms
             FROM module_index_lineage WHERE index_id=?1",
            params![index_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?
        .map(|(source_id, recorded_name, kind, created_ms)| {
            let live = get_index(conn, &source_id)?;
            Ok::<_, rusqlite::Error>(ModuleIndexLineageEntry {
                name: live
                    .as_ref()
                    .map(|i| i.name.clone())
                    .unwrap_or(recorded_name),
                exists: live.is_some(),
                index_id: source_id,
                kind,
                created_ms,
            })
        })
        .transpose()?;
    let mut stmt = conn.prepare(
        "SELECT index_id,source_index_name,kind,created_ms
         FROM module_index_lineage WHERE source_index_id=?1
         ORDER BY created_ms ASC,index_id ASC",
    )?;
    let rows = stmt.query_map(params![index_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut derived = Vec::new();
    for row in rows {
        let (child_id, _recorded_name, kind, created_ms) = row?;
        let live = get_index(conn, &child_id)?;
        derived.push(ModuleIndexLineageEntry {
            name: live
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_default(),
            exists: live.is_some(),
            index_id: child_id,
            kind,
            created_ms,
        });
    }
    Ok(ModuleIndexLineage { source, derived })
}

/// One hit of the canonical search (line VL, VG item 23):
/// a module, an index, or a page entity of the canonical
/// model, as a first-class search result. The legacy store
/// search (`Store::search` over old units) is a different
/// funnel for a different model and is not consulted here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSearchHit {
    /// "module" / "index" / "page".
    pub kind: String,
    /// The hit object's own stable id (module / index /
    /// page entity).
    pub id: String,
    /// Display title: the module's name, the index's name,
    /// or the page entity's title.
    pub title: String,
    /// The secondary line: the module's description, the
    /// index's note, or — for a page — the owning module's
    /// name plus the descriptor of the version the chosen
    /// reference stands in ("{module} · v{number}" /
    /// "{module} · 草稿").
    pub detail: String,
    /// Page hits only: the module the chosen live
    /// reference's version belongs to (the drill target).
    /// Empty for module and index hits.
    pub module_id: String,
    /// Page hits only: the version the chosen reference
    /// stands in. Empty otherwise.
    pub version_id: String,
    /// The language the hit presents in: for a module, the
    /// language its cover version was resolved in; for a
    /// page, the language of the group the chosen
    /// reference stands in. Empty when nothing resolves.
    pub language: String,
    /// The version whose first page paints the hit card's
    /// cover: for a module, its follow-latest resolution
    /// for the requested language, or — with no formal
    /// resolution — its newest draft's resolution (the
    /// #30 wall's cover rule, lines A2/UH); for a page,
    /// the version the chosen reference stands in. Index
    /// hits carry none: an index cover is its first
    /// entry's resolution, which the #20 wall's own
    /// snapshot chain computes; the search does not
    /// re-derive it. Empty when nothing resolves.
    pub cover_version_id: String,
}

/// The canonical search (line VL): modules and indexes
/// match on name (and description / note) by
/// case-insensitive substring, page entities match on the
/// text the canonical model persists for them — title,
/// description and speaker notes (`module_page_contents.
/// notes_text`). Full slide-body text is NOT persisted
/// for canonical pages (only its fingerprints are), so
/// body text is not searchable here; that is a named
/// gap, not a silent one (line VL report).
///
/// A page hit stands on ONE of the entity's live
/// references — a formal version's reference preferred,
/// then the newest version's — because a hit must have
/// somewhere to drill to: entities with no live reference
/// (in an active, unconsumed, untrashed version) do not
/// surface. `requested_language` / `base_languages` only
/// resolve module covers (the follow-latest rule); they
/// never filter hits. Each kind is capped at 50 hits.
pub fn search_module_model(
    conn: &Connection,
    query: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleSearchHit>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let contains = |text: &str| text.to_lowercase().contains(&needle);
    let mut hits: Vec<ModuleSearchHit> = Vec::new();

    for module in list_modules(conn)? {
        if hits.len() >= 50 {
            break;
        }
        if !contains(&module.name) && !contains(&module.description) {
            continue;
        }
        let (cover_version_id, language) = match latest_active_formal_version_for_language(
            conn,
            &module.id,
            requested_language,
            base_languages,
        )? {
            Some(res) => (res.version.id, res.language),
            None => {
                // Draft-cover rule (line UH): the newest
                // draft lends the card its cover when it
                // resolves in a language.
                let versions = list_versions(conn, &module.id)?;
                let newest_draft = versions
                    .iter()
                    .filter(|v| v.kind == VersionKind::Draft)
                    .max_by(|a, b| {
                        (a.created_ms, a.position, a.id.as_str()).cmp(&(
                            b.created_ms,
                            b.position,
                            b.id.as_str(),
                        ))
                    });
                match newest_draft {
                    Some(draft) => {
                        match resolve_language(conn, &draft.id, requested_language, base_languages)?
                        {
                            Some(lc) => (draft.id.clone(), lc.language),
                            None => (String::new(), String::new()),
                        }
                    }
                    None => (String::new(), String::new()),
                }
            }
        };
        hits.push(ModuleSearchHit {
            kind: "module".to_string(),
            id: module.id.clone(),
            title: module.name.clone(),
            detail: module.description.clone(),
            module_id: String::new(),
            version_id: String::new(),
            language,
            cover_version_id,
        });
    }

    let mut index_hits = 0;
    for index in list_indexes(conn)? {
        if index_hits >= 50 {
            break;
        }
        if !contains(&index.name) && !contains(&index.note) {
            continue;
        }
        index_hits += 1;
        hits.push(ModuleSearchHit {
            kind: "index".to_string(),
            id: index.id.clone(),
            title: index.name.clone(),
            detail: index.note.clone(),
            module_id: String::new(),
            version_id: String::new(),
            language: String::new(),
            cover_version_id: String::new(),
        });
    }

    // Page entities: SQL LIKE over the persisted text
    // (the legacy search's escaping discipline), then one
    // live reference per entity as the drill anchor.
    let escaped = needle
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let like = format!("%{escaped}%");
    let mut stmt = conn.prepare(
        "SELECT p.id, p.title, p.description FROM module_pages p
         LEFT JOIN module_page_contents c ON c.page_id = p.id
         WHERE p.title LIKE ?1 ESCAPE '\\'
            OR p.description LIKE ?1 ESCAPE '\\'
            OR COALESCE(c.notes_text, '') LIKE ?1 ESCAPE '\\'
         ORDER BY p.created_ms DESC, p.id",
    )?;
    let pages = stmt
        .query_map(params![like], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut page_hits = 0;
    for (page_id, title, _description) in pages {
        if page_hits >= 50 {
            break;
        }
        let anchor = conn.query_row(
            "SELECT m.id, m.name, v.id, v.kind, v.number, lc.language
             FROM module_page_references r
             JOIN module_page_groups g ON g.id = r.group_id
             JOIN module_language_contents lc ON lc.id = g.language_content_id
             JOIN module_versions v ON v.id = lc.version_id
             JOIN modules m ON m.id = v.module_id
             WHERE r.page_id = ?1
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c
                               WHERE c.version_id = v.id)
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t
                               WHERE t.version_id = v.id)
             ORDER BY (v.kind = 'formal') DESC, v.created_ms DESC, r.position ASC
             LIMIT 1",
            params![page_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        );
        let (module_id, module_name, version_id, kind, number, language) = match anchor {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(e) => return Err(e),
        };
        let version_label = match kind.as_str() {
            "formal" => format!("v{}", number.unwrap_or_default()),
            _ => "草稿".to_string(),
        };
        page_hits += 1;
        hits.push(ModuleSearchHit {
            kind: "page".to_string(),
            id: page_id,
            title,
            detail: format!("{module_name} · {version_label}"),
            module_id: module_id.clone(),
            version_id: version_id.clone(),
            language,
            cover_version_id: version_id,
        });
    }

    Ok(hits)
}

/// Write an index's management fields (rename / move /
/// note, line DF4 gap G4). The three travel together: both
/// route faces treat an absent field as empty, so every
/// caller passes the index's full current record with the
/// one field it means to change.
pub fn update_index(
    conn: &Connection,
    index_id: &str,
    name: &str,
    folder_id: &str,
    note: &str,
) -> rusqlite::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    let changed = conn.execute(
        "UPDATE module_indexes SET name=?2,folder_id=?3,note=?4 WHERE id=?1",
        params![index_id, name, folder_id.trim(), note],
    )?;
    if changed == 0 { return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Reseat indexes in one transaction (line WJ): the #20
/// wall's drag order, submitted as the folder group's FULL
/// new order — each listed index takes the seat of its
/// position in the list (1-based), and indexes the list
/// does not name keep the seat they had. The full-order
/// shape is the point: a partial or relative write would
/// let two drags interleave into an order neither user
/// made, the same reason the entries commit takes whole
/// rows. An id that names no index fails the whole reseat
/// — the caller's read and the store have drifted apart,
/// and nothing is written.
pub fn reseat_indexes(conn: &mut Connection, ordered_ids: &[String]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for (at, id) in ordered_ids.iter().enumerate() {
        let changed = tx.execute(
            "UPDATE module_indexes SET seat=?2 WHERE id=?1",
            params![id, (at + 1) as i64],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
    }
    tx.commit()?;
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
            params![index_id, from],
            |r| r.get(0),
        )?
    } else { None };
    conn.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,?2,?3,?4)",
        params![index_id, branch, head, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Write an immutable commit and atomically move the branch head.
///
/// Commit-time validation (task book §索引, rulings 2026-12-06):
/// entry uniqueness is per version slot, not per module (ruling
/// 2026-12-06 02:15, refined 02:19, superseding line O's
/// one-entry-per-module rule): within one commit, a module may hold
/// at most one follow-latest entry (its latest slot) and at most one
/// fixed entry per pinned version (its fixed:<version_id> slot,
/// keyed by the stable version ID, never the display number). A
/// latest entry and fixed entries of the same module coexist freely
/// — the latest slot never collides with a fixed slot, not even when
/// the latest entry currently resolves to the very version a fixed
/// entry pins. System head rewrites (merge re-anchoring, the
/// trash-time conversion) can leave a head holding a same-slot pair
/// they created; a commit that carries such an inherited pair
/// unchanged is not "adding" it and stays valid, but a commit may
/// never create a new same-slot pair or extend an inherited one.
/// A fixed (non-latest) entry may only reference an active formal
/// version — never a draft and never a version in the recycle bin.
/// Every entry also receives a stable entry ID (see the payload
/// handling below).
pub fn commit_index_entries(
    conn: &mut Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    let tx = conn.transaction()?;
    let commit_id = commit_index_entries_tx(&tx, index_id, branch, author, message, entries)?;
    tx.commit()?;
    Ok(commit_id)
}

/// The commit body of [`commit_index_entries`] without its
/// transaction management, for callers that already hold a
/// transaction on the connection (the submission landing,
/// line SR3-a): every validation above applies unchanged --
/// version slots, fixed purity, stable entry IDs -- only the
/// BEGIN/COMMIT shell belongs to the caller.
pub fn commit_index_entries_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, false, &std::collections::HashSet::new())
}

/// The branch-merge form of [`commit_index_entries_tx`]
/// (line YU): identical validations, but an incoming entry
/// ID is also honoured when it stands in `honored_ids` — the
/// entry IDs of the SOURCE branch's head, whose entries keep
/// their identity as they cross into the target branch (an
/// entry's ID is its identity across the whole index, and a
/// merge is precisely the act of two heads becoming one).
/// Only [`merge_index_branches`] may use this form, with the
/// source head it just merged from; ordinary commits keep
/// the parent-head rule.
pub fn commit_index_entries_merging_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
    honored_ids: &std::collections::HashSet<String>,
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, false, honored_ids)
}

/// The history-restore form of [`commit_index_entries_tx`]
/// (line G9): identical validations, but an incoming entry ID
/// is honoured even when the parent head no longer holds it --
/// the entry left the head (it was deleted, or moved out) and
/// a history replay is bringing it back with its own ID, the
/// index-entry analogue of `restore_module_page_references`.
/// Only the history layer's restore entry point
/// ([`restore_index_entry_sets`]) may use this form; ordinary
/// commits keep the parent-head rule, so a hand-written or
/// foreign ID still earns a fresh one there.
pub fn commit_index_entries_restoring_tx(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<String> {
    commit_index_entries_tx_impl(conn, index_id, branch, author, message, entries, true, &std::collections::HashSet::new())
}

fn commit_index_entries_tx_impl(
    conn: &Connection,
    index_id: &str,
    branch: &str,
    author: &str,
    message: &str,
    entries: &[ModuleIndexEntry],
    honor_restored_ids: bool,
    extra_honored_ids: &std::collections::HashSet<String>,
) -> rusqlite::Result<String> {
    let parent: Option<String> = conn.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id, branch],
        |r| r.get(0),
    )?;
    let commit_id = crate::auth::new_id("ic");
    let created_ms = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![commit_id, index_id, branch, parent, author, message, created_ms],
    )?;
    // Stable entry IDs: an entry is born with an ID in the first commit
    // that contains it and keeps that ID in every later head commit
    // (reorder, policy conversion, re-anchoring) for as long as it
    // survives. The ID lives in the entry payload next to the other
    // embedded identity fields (module_id/version_id/language), so the
    // head-rewriting paths that copy the payload — merge re-anchoring
    // and the trash-time conversion — carry it without knowing about
    // it. An incoming ID is honored only when the parent head contains
    // it and no earlier entry in this commit claimed it; anything else
    // (a re-added entry, an entry copied in from another index, a
    // hand-written ID) is a new entry and receives a fresh ID, so an
    // entry's ID ends when the entry leaves the head.
    // The parent head's entries, by their stable IDs: the set of
    // honor-able IDs, plus each ID's version slot — the slot map is
    // what lets the uniqueness check below tell a pair a commit
    // *inherits unchanged* from a system-written head apart from a
    // pair the commit itself would create.
    let mut parent_entry_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut parent_slots: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    if let Some(parent_id) = &parent {
        let mut stmt = conn.prepare(
            "SELECT module_id,version_id,policy_json,entry_json FROM module_index_entries WHERE commit_id=?1"
        )?;
        let rows = stmt.query_map(params![parent_id], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, String>(1)?,
            r.get::<_, String>(2)?, r.get::<_, String>(3)?,
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for (module_id, version_id, policy_json, entry_json) in &rows {
            let entry_id = serde_json::from_str::<serde_json::Value>(entry_json).ok()
                .and_then(|value| value.get("entry_id")
                    .and_then(|id| id.as_str()).map(str::to_string));
            if let Some(entry_id) = entry_id {
                parent_slots.insert(entry_id.clone(), (
                    module_id.clone(),
                    entry_slot_key(entry_policy_is_latest(policy_json), version_id),
                ));
                parent_entry_ids.insert(entry_id);
            }
        }
    }
    let mut claimed_entry_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut committed_slots: Vec<(String, String, String)> = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let version = get_version(conn, &entry.version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if resolve_version_id(conn, &entry.version_id)? != entry.version_id {
            return Err(rusqlite::Error::InvalidParameterName("new commits cannot add a consumed version".into()));
        }
        let is_latest = entry_policy_is_latest(&entry.policy_json);
        if !is_latest {
            // A fixed entry may only reference an active formal version
            // (rulings 2026-12-06 00:12/00:13): never a draft, never a
            // version sitting in the recycle bin. (Consumed versions
            // are rejected above for every entry.) Follow-latest entries
            // only need their module to exist, which the version lookup
            // above already establishes.
            if version.kind != VersionKind::Formal {
                return Err(rusqlite::Error::InvalidParameterName("fixed index entries must reference a formal version".into()));
            }
            if version.trashed_ms.is_some() {
                return Err(rusqlite::Error::InvalidParameterName("fixed index entries cannot reference a version in the recycle bin".into()));
            }
        }
        let language = entry.language.trim().to_ascii_lowercase();
        if language.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName("index entries require an explicit language".into()));
        }
        let has_language: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_language_contents WHERE version_id=?1 AND language=?2)",
            params![entry.version_id, language],
            |r| r.get(0),
        )?;
        if !has_language {
            return Err(rusqlite::Error::InvalidParameterName("index entry language does not exist in the referenced version".into()));
        }
        let mut payload: serde_json::Value = serde_json::from_str(&entry.entry_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("entry_json must be valid JSON".into()))?;
        let object = payload.as_object_mut()
            .ok_or_else(|| rusqlite::Error::InvalidParameterName("entry_json must be a JSON object".into()))?;
        object.insert("module_id".into(), serde_json::Value::String(version.module_id.clone()));
        object.insert("version_id".into(), serde_json::Value::String(entry.version_id.clone()));
        object.insert("language".into(), serde_json::Value::String(language.clone()));
        let entry_id = object.get("entry_id")
            .and_then(|value| value.as_str()).map(str::to_string)
            // Ordinary commits honour an incoming ID only when
            // the parent head holds it; a history restore
            // (honor_restored_ids) also honours an ID the head
            // no longer holds -- that is precisely the deleted
            // or moved-out entry coming back. An ID claimed by
            // an earlier entry of this same commit is never
            // honoured in either mode.
            .filter(|id| !claimed_entry_ids.contains(id)
                && (honor_restored_ids || parent_entry_ids.contains(id)
                    || extra_honored_ids.contains(id)))
            .unwrap_or_else(|| crate::auth::new_id("ie"));
        claimed_entry_ids.insert(entry_id.clone());
        committed_slots.push((entry_id.clone(), version.module_id.clone(),
            entry_slot_key(is_latest, &entry.version_id)));
        object.insert("entry_id".into(), serde_json::Value::String(entry_id));
        let _policy: serde_json::Value = serde_json::from_str(&entry.policy_json)
            .map_err(|_| rusqlite::Error::InvalidParameterName("policy_json must be valid JSON".into()))?;
        conn.execute(
            "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![commit_id, position as i64, version.module_id, entry.version_id, language, entry.policy_json, payload.to_string()],
        )?;
    }
    // Version-slot uniqueness (rulings 2026-12-06 02:15/02:19):
    // a slot may be held by more than one entry only when every
    // holder inherited it unchanged from the parent head — a state
    // only system head rewrites create (a merge re-anchoring two
    // pinned versions onto one survivor, a trash-time conversion
    // landing beside a pre-existing follow-latest entry). Any
    // holder that is new, or whose slot changed in this commit,
    // makes the pair a duplicate *addition*: reject the whole
    // commit, naming the module and the slot. Nothing is silently
    // overwritten, re-policied or merged.
    let mut slot_holders: std::collections::HashMap<(String, String), Vec<bool>> =
        std::collections::HashMap::new();
    for (entry_id, module_id, slot) in &committed_slots {
        let inherited = parent_slots.get(entry_id)
            .is_some_and(|(m, s)| m == module_id && s == slot);
        slot_holders
            .entry((module_id.clone(), slot.clone()))
            .or_default()
            .push(inherited);
    }
    for ((module_id, slot), holders) in &slot_holders {
        if holders.len() > 1 && holders.iter().any(|inherited| !*inherited) {
            return Err(rusqlite::Error::InvalidParameterName(if slot == "latest" {
                format!("index entries contain more than one follow-latest entry for module {module_id}")
            } else {
                format!(
                    "index entries contain module {module_id} version {} more than once",
                    slot.strip_prefix("fixed:").unwrap_or(slot)
                )
            }));
        }
    }
    conn.execute(
        "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
        params![index_id, branch, commit_id],
    )?;
    Ok(commit_id)
}

/// One index head a history restore rewrites (line G9): the
/// branch's full stored entry set, recorded entry IDs included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntrySetRestore {
    pub index_id: String,
    pub branch: String,
    pub entries: Vec<ModuleIndexEntry>,
}

/// History restore of index entry sets (line G9): rewrite
/// every named branch head to its recorded entry set in ONE
/// transaction -- a cross-index move therefore undoes (and
/// redoes) atomically, all sets or none. Each set goes through
/// the restoring commit form: recorded entry IDs are honoured
/// verbatim, while every other commit-time validation applies
/// unchanged (version slots, fixed purity, language existence),
/// so a restore whose set would collide with the head state a
/// later change produced fails whole, exactly as a forward
/// commit of the same set would. Returns the new commit IDs,
/// in set order.
pub fn restore_index_entry_sets(
    conn: &mut Connection,
    author: &str,
    message: &str,
    sets: &[IndexEntrySetRestore],
) -> rusqlite::Result<Vec<String>> {
    let tx = conn.transaction()?;
    let mut commit_ids = Vec::with_capacity(sets.len());
    for set in sets {
        commit_ids.push(commit_index_entries_restoring_tx(
            &tx,
            &set.index_id,
            &set.branch,
            author,
            message,
            &set.entries,
        )?);
    }
    tx.commit()?;
    Ok(commit_ids)
}

/// One entry of an index commit as the branch merge sees it
/// (line YU): the stored row plus the stable entry ID its
/// payload carries. Entry identity across branches IS the
/// entry ID — a branch is born by copying a head, so the
/// same entry stands in both heads under the same ID, and
/// the three-way comparison keys on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeEntryView {
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
    pub entry_json: String,
}

/// How one entry of a branch merge could not be settled
/// automatically (line YU). `ModifiedBoth`: both branches
/// changed the entry's content (module / version slot /
/// language / policy / payload) in different ways.
/// `DeletedVsModified`: one branch deleted the entry while
/// the other changed it. `OrderBoth`: both branches moved
/// the entry to different neighbours (its content merged
/// cleanly; the conflict is over placement alone).
/// `SlotCollision`: the two branches' clean changes are
/// individually valid but together would put two entries
/// on one version slot of a module — the merged commit
/// would be refused whole, so the pair is presented as a
/// conflict instead of failing the merge at the door.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexMergeConflictKind {
    ModifiedBoth,
    DeletedVsModified,
    OrderBoth,
    SlotCollision,
}

/// One unsettled entry of a branch merge (line YU). The
/// three views are the entry as the merge base / the target
/// branch / the source branch holds it (None where a side
/// does not hold it). For a `SlotCollision`, `entry_id` is
/// the source-side contender and `other_entry_id` the
/// target-side one; the target/source views carry the two
/// contenders. For an `OrderBoth`, `auto_entry` carries the
/// cleanly merged content whose placement is in dispute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeConflict {
    pub entry_id: String,
    pub other_entry_id: Option<String>,
    pub kind: IndexMergeConflictKind,
    pub base: Option<IndexMergeEntryView>,
    pub target: Option<IndexMergeEntryView>,
    pub source: Option<IndexMergeEntryView>,
    pub auto_entry: Option<IndexMergeEntryView>,
}

/// A branch merge readied (line YU): the two heads, their
/// merge base, the entries that settle automatically (in
/// merged order), and the conflicts a user must rule on.
/// `up_to_date` means the source head already stands in the
/// target's history — there is nothing to merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexBranchMergePlan {
    pub index_id: String,
    pub target_branch: String,
    pub source_branch: String,
    pub target_head: Option<String>,
    pub source_head: Option<String>,
    pub base_commit_id: Option<String>,
    pub up_to_date: bool,
    pub auto_entries: Vec<IndexMergeEntryView>,
    pub conflicts: Vec<IndexMergeConflict>,
}

/// The user's ruling on one merge conflict (line YU):
/// take the target branch's side, take the source branch's
/// side, or drop the entry from the merged result entirely
/// （都不要）. For a `SlotCollision`, Target keeps the
/// target contender and drops the source one, Source the
/// reverse, Drop drops both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexMergeChoice {
    Target,
    Source,
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMergeResolution {
    pub entry_id: String,
    pub choice: IndexMergeChoice,
}

/// What a branch merge landed (line YU): the new commit on
/// the target branch — or, when the merged result equals
/// the standing target head (or the source was already
/// contained), no new commit at all and `up_to_date` set,
/// with `commit_id` naming the standing head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexBranchMergeOutcome {
    pub commit_id: Option<String>,
    pub up_to_date: bool,
    pub entry_count: usize,
}

/// The stored entries of one commit as merge views, in
/// stored order (line YU).
fn read_commit_entry_views(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Vec<IndexMergeEntryView>> {
    let mut stmt = conn.prepare(
        "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![commit_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut views = Vec::new();
    for row in rows {
        let (module_id, version_id, language, policy_json, entry_json) = row?;
        let entry_id = serde_json::from_str::<serde_json::Value>(&entry_json)
            .ok()
            .and_then(|value| {
                value
                    .get("entry_id")
                    .and_then(|id| id.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        views.push(IndexMergeEntryView {
            entry_id,
            module_id,
            version_id,
            language,
            policy_json,
            entry_json,
        });
    }
    Ok(views)
}

/// Content equality of two merge views (line YU): every
/// stored field, with both JSON payloads compared as values
/// so key order never fakes a change. The entry ID itself
/// is the comparison key and is not compared.
fn index_merge_views_equal(a: &IndexMergeEntryView, b: &IndexMergeEntryView) -> bool {
    fn as_value(raw: &str) -> serde_json::Value {
        serde_json::from_str(raw).unwrap_or(serde_json::Value::String(raw.to_string()))
    }
    a.module_id == b.module_id
        && a.version_id == b.version_id
        && a.language == b.language
        && as_value(&a.policy_json) == as_value(&b.policy_json)
        && as_value(&a.entry_json) == as_value(&b.entry_json)
}

/// The ancestor chain of one commit, head first (line YU).
/// Commit parents form a single chain (every commit names
/// the head it was written on), so ancestry is a walk, not
/// a graph search; the visited set only guards against a
/// corrupt cycle.
fn index_commit_ancestor_chain(
    conn: &Connection,
    head: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut chain = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cursor = Some(head.to_string());
    while let Some(id) = cursor {
        if !seen.insert(id.clone()) {
            break;
        }
        chain.push(id.clone());
        cursor = match get_index_commit(conn, &id)? {
            Some(commit) => commit.parent_commit_id,
            None => None,
        };
    }
    Ok(chain)
}

/// The merge base of two branch heads (line YU): the
/// youngest commit standing in both chains, or None when
/// the branches share no history (or a head is empty).
fn index_merge_base(
    conn: &Connection,
    target_head: Option<&str>,
    source_head: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    let (Some(target), Some(source)) = (target_head, source_head) else {
        return Ok(None);
    };
    let target_chain = index_commit_ancestor_chain(conn, target)?;
    let target_set: std::collections::HashSet<&str> =
        target_chain.iter().map(String::as_str).collect();
    for id in index_commit_ancestor_chain(conn, source)? {
        if target_set.contains(id.as_str()) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// The shared computation of [`plan_index_branch_merge`]
/// and [`merge_index_branches`] (line YU): the plan plus,
/// for the entries that settle automatically, which of them
/// take the SOURCE branch's placement (source-only moves
/// and source additions) when the merged order is built.
struct IndexMergeComputation {
    plan: IndexBranchMergePlan,
    auto_source_placed: std::collections::HashSet<String>,
}

fn compute_index_branch_merge(
    conn: &Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
) -> rusqlite::Result<IndexMergeComputation> {
    let target_head = get_index_branch_head(conn, index_id, target_branch)?;
    let source_head = get_index_branch_head(conn, index_id, source_branch)?;
    // Already contained: the source head stands in the
    // target's own history (or there is no source head at
    // all) — nothing to merge, whoever asks.
    let up_to_date = match (&target_head, &source_head) {
        (_, None) => true,
        (Some(target), Some(source)) => {
            index_commit_ancestor_chain(conn, target)?.iter().any(|id| id == source)
        }
        (None, Some(_)) => false,
    };
    let base_commit_id = if up_to_date {
        source_head.clone()
    } else {
        index_merge_base(conn, target_head.as_deref(), source_head.as_deref())?
    };
    let read_views = |head: &Option<String>| -> rusqlite::Result<Vec<IndexMergeEntryView>> {
        match head {
            Some(id) => read_commit_entry_views(conn, id),
            None => Ok(Vec::new()),
        }
    };
    let base_entries = read_views(&base_commit_id)?;
    let target_entries = read_views(&target_head)?;
    let source_entries = read_views(&source_head)?;
    let by_id = |entries: &[IndexMergeEntryView]| -> std::collections::HashMap<String, IndexMergeEntryView> {
        entries
            .iter()
            .enumerate()
            .map(|(at, e)| {
                // Committed entries always carry an ID; a
                // row without one (pre-identity history) is
                // keyed by its position so it can only ever
                // compare as itself on its own side.
                let key = if e.entry_id.is_empty() {
                    format!("\u{0}noid:{at}:{}", e.module_id)
                } else {
                    e.entry_id.clone()
                };
                (key, e.clone())
            })
            .collect()
    };
    let base_map = by_id(&base_entries);
    let target_map = by_id(&target_entries);
    let source_map = by_id(&source_entries);
    let seq_of = |entries: &[IndexMergeEntryView]| -> Vec<String> {
        entries
            .iter()
            .enumerate()
            .map(|(at, e)| {
                if e.entry_id.is_empty() {
                    format!("\u{0}noid:{at}:{}", e.module_id)
                } else {
                    e.entry_id.clone()
                }
            })
            .collect()
    };
    let base_seq = seq_of(&base_entries);
    let target_seq = seq_of(&target_entries);
    let source_seq = seq_of(&source_entries);

    let mut merged: std::collections::HashMap<String, IndexMergeEntryView> =
        std::collections::HashMap::new();
    let mut conflicts: Vec<IndexMergeConflict> = Vec::new();
    let mut all_ids: Vec<String> = Vec::new();
    for id in base_seq.iter().chain(target_seq.iter()).chain(source_seq.iter()) {
        if !all_ids.contains(id) {
            all_ids.push(id.clone());
        }
    }
    for id in &all_ids {
        let b = base_map.get(id);
        let t = target_map.get(id);
        let s = source_map.get(id);
        match (b, t, s) {
            (Some(bv), Some(tv), Some(sv)) => {
                let t_changed = !index_merge_views_equal(tv, bv);
                let s_changed = !index_merge_views_equal(sv, bv);
                if !t_changed && !s_changed {
                    merged.insert(id.clone(), bv.clone());
                } else if !t_changed {
                    merged.insert(id.clone(), sv.clone());
                } else if !s_changed {
                    merged.insert(id.clone(), tv.clone());
                } else if index_merge_views_equal(tv, sv) {
                    merged.insert(id.clone(), tv.clone());
                } else {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::ModifiedBoth,
                        base: Some(bv.clone()),
                        target: Some(tv.clone()),
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (Some(bv), Some(tv), None) => {
                // Deleted on the source side: settles only
                // when the target side left it untouched.
                if !index_merge_views_equal(tv, bv) {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::DeletedVsModified,
                        base: Some(bv.clone()),
                        target: Some(tv.clone()),
                        source: None,
                        auto_entry: None,
                    });
                }
            }
            (Some(bv), None, Some(sv)) => {
                if !index_merge_views_equal(sv, bv) {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::DeletedVsModified,
                        base: Some(bv.clone()),
                        target: None,
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (Some(_), None, None) => {}
            (None, Some(tv), Some(sv)) => {
                if index_merge_views_equal(tv, sv) {
                    merged.insert(id.clone(), tv.clone());
                } else {
                    conflicts.push(IndexMergeConflict {
                        entry_id: id.clone(),
                        other_entry_id: None,
                        kind: IndexMergeConflictKind::ModifiedBoth,
                        base: None,
                        target: Some(tv.clone()),
                        source: Some(sv.clone()),
                        auto_entry: None,
                    });
                }
            }
            (None, Some(tv), None) => {
                merged.insert(id.clone(), tv.clone());
            }
            (None, None, Some(sv)) => {
                merged.insert(id.clone(), sv.clone());
            }
            (None, None, None) => {}
        }
    }

    // Placement (line YU): an entry's anchor is its
    // predecessor among the entries standing in all three
    // heads — additions and deletions around it never fake
    // a move. Both sides moving one entry to different
    // anchors is a conflict over placement alone; a
    // one-sided move is adopted from the side that made it.
    let common: std::collections::HashSet<String> = base_map
        .keys()
        .filter(|id| target_map.contains_key(*id) && source_map.contains_key(*id))
        .cloned()
        .collect();
    let anchor_of = |seq: &[String], id: &str| -> String {
        let restricted: Vec<&String> = seq.iter().filter(|x| common.contains(*x)).collect();
        match restricted.iter().position(|x| *x == id) {
            Some(0) | None => String::new(),
            Some(at) => restricted[at - 1].clone(),
        }
    };
    let mut source_placed: std::collections::HashSet<String> = std::collections::HashSet::new();
    for id in &common {
        if !merged.contains_key(id) {
            continue; // content already in conflict
        }
        let base_anchor = anchor_of(&base_seq, id);
        let target_anchor = anchor_of(&target_seq, id);
        let source_anchor = anchor_of(&source_seq, id);
        let target_moved = target_anchor != base_anchor;
        let source_moved = source_anchor != base_anchor;
        if target_moved && source_moved && target_anchor != source_anchor {
            let auto = merged.remove(id);
            conflicts.push(IndexMergeConflict {
                entry_id: id.clone(),
                other_entry_id: None,
                kind: IndexMergeConflictKind::OrderBoth,
                base: base_map.get(id).cloned(),
                target: target_map.get(id).cloned(),
                source: source_map.get(id).cloned(),
                auto_entry: auto,
            });
        } else if source_moved && !target_moved {
            source_placed.insert(id.clone());
        }
    }
    // Source additions take the source placement by
    // construction (they stand nowhere else).
    for id in merged.keys() {
        if !target_map.contains_key(id) {
            source_placed.insert(id.clone());
        }
    }

    // Slot collisions (line YU): two clean changes can be
    // individually valid and still collide on one version
    // slot — the merged commit would be refused whole. A
    // pair the TARGET head itself already holds unchanged
    // is the standing inheritance case and stays legal.
    let mut slot_groups: std::collections::HashMap<(String, String), Vec<String>> =
        std::collections::HashMap::new();
    for (id, view) in &merged {
        let slot = entry_slot_key(entry_policy_is_latest(&view.policy_json), &view.version_id);
        slot_groups
            .entry((view.module_id.clone(), slot))
            .or_default()
            .push(id.clone());
    }
    let mut collision_pairs: Vec<(String, String)> = Vec::new();
    for ((module_id, slot), holders) in &slot_groups {
        if holders.len() < 2 {
            continue;
        }
        let all_inherited = holders.iter().all(|id| {
            target_map.get(id).is_some_and(|tv| {
                entry_slot_key(entry_policy_is_latest(&tv.policy_json), &tv.version_id) == *slot
                    && tv.module_id == *module_id
            })
        });
        if all_inherited {
            continue;
        }
        // The contenders: prefer a source-side holder as
        // the primary and a target-side holder as the
        // counterpart; same-side pairs (both inherited on
        // the source side) pair off in sequence order.
        let mut sorted = holders.clone();
        sorted.sort();
        let primary = sorted
            .iter()
            .find(|id| !target_map.contains_key(*id))
            .cloned()
            .unwrap_or_else(|| sorted[0].clone());
        let counterpart = sorted
            .iter()
            .find(|id| *id != &primary && target_map.contains_key(*id))
            .cloned()
            .or_else(|| sorted.iter().find(|id| *id != &primary).cloned());
        if let Some(other) = counterpart {
            collision_pairs.push((primary, other));
        }
    }
    for (primary, other) in collision_pairs {
        let primary_view = merged.remove(&primary);
        let other_view = merged.remove(&other);
        source_placed.remove(&primary);
        source_placed.remove(&other);
        let _ = (primary_view, other_view);
        conflicts.push(IndexMergeConflict {
            entry_id: primary.clone(),
            other_entry_id: Some(other.clone()),
            kind: IndexMergeConflictKind::SlotCollision,
            base: base_map.get(&primary).cloned(),
            target: target_map.get(&other).cloned().or_else(|| target_map.get(&primary).cloned()),
            source: source_map.get(&primary).cloned().or_else(|| source_map.get(&other).cloned()),
            auto_entry: None,
        });
    }

    let auto_entries = build_index_merge_order(&target_seq, &source_seq, &merged, &source_placed);
    Ok(IndexMergeComputation {
        plan: IndexBranchMergePlan {
            index_id: index_id.to_string(),
            target_branch: target_branch.to_string(),
            source_branch: source_branch.to_string(),
            target_head,
            source_head,
            base_commit_id,
            up_to_date,
            auto_entries,
            conflicts,
        },
        auto_source_placed: source_placed,
    })
}

/// Build the merged order (line YU): start from the target
/// branch's order over the merged set, then re-seat every
/// source-placed entry — in source order, so chains of
/// source additions land in their source sequence — right
/// after its nearest source predecessor that stands in the
/// merged set (the front when it has none).
fn build_index_merge_order(
    target_seq: &[String],
    source_seq: &[String],
    merged: &std::collections::HashMap<String, IndexMergeEntryView>,
    source_placed: &std::collections::HashSet<String>,
) -> Vec<IndexMergeEntryView> {
    let mut seq: Vec<String> = target_seq
        .iter()
        .filter(|id| merged.contains_key(*id))
        .cloned()
        .collect();
    for id in source_seq.iter().filter(|id| source_placed.contains(*id)) {
        seq.retain(|x| x != id);
        let at = source_seq.iter().position(|x| x == id).unwrap_or(0);
        let anchor = source_seq[..at]
            .iter()
            .rev()
            .find(|x| *x != id && seq.contains(*x));
        match anchor {
            Some(anchor) => {
                let pos = seq.iter().position(|x| x == anchor).unwrap_or(0);
                seq.insert(pos + 1, id.clone());
            }
            None => seq.insert(0, id.clone()),
        }
    }
    seq.iter().filter_map(|id| merged.get(id).cloned()).collect()
}

/// Plan a branch merge without writing anything (line YU):
/// the three-way comparison of two branch heads against
/// their merge base — what settles automatically, and what
/// needs the user's ruling. See [`IndexBranchMergePlan`].
pub fn plan_index_branch_merge(
    conn: &Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
) -> rusqlite::Result<IndexBranchMergePlan> {
    Ok(compute_index_branch_merge(conn, index_id, target_branch, source_branch)?.plan)
}

/// Merge one branch into another at entry granularity
/// (line YU): recompute the three-way plan inside the
/// transaction, apply the user's rulings to its conflicts,
/// and land the result as ONE new commit on the target
/// branch through the standing commit door — every
/// commit-time validation (version slots, fixed purity,
/// language existence) applies unchanged, and any failure
/// (an unresolved conflict, a refused commit) rolls the
/// whole merge back: both heads stand exactly as they did.
/// The source branch is never written.
pub fn merge_index_branches(
    conn: &mut Connection,
    index_id: &str,
    target_branch: &str,
    source_branch: &str,
    author: &str,
    message: &str,
    resolutions: &[IndexMergeResolution],
) -> rusqlite::Result<IndexBranchMergeOutcome> {
    let tx = conn.transaction()?;
    let computation = compute_index_branch_merge(&tx, index_id, target_branch, source_branch)?;
    let plan = computation.plan;
    if plan.up_to_date {
        return Ok(IndexBranchMergeOutcome {
            commit_id: plan.target_head.clone(),
            up_to_date: true,
            entry_count: plan.auto_entries.len(),
        });
    }
    let mut merged: std::collections::HashMap<String, IndexMergeEntryView> = plan
        .auto_entries
        .iter()
        .map(|e| (e.entry_id.clone(), e.clone()))
        .collect();
    let mut source_placed = computation.auto_source_placed;
    for conflict in &plan.conflicts {
        let Some(resolution) = resolutions
            .iter()
            .find(|r| r.entry_id == conflict.entry_id)
        else {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "index merge conflict for entry {} is unresolved",
                conflict.entry_id
            )));
        };
        match conflict.kind {
            IndexMergeConflictKind::ModifiedBoth => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.target {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.source {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::DeletedVsModified => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.target {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.source {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::OrderBoth => match resolution.choice {
                IndexMergeChoice::Target => {
                    if let Some(view) = &conflict.auto_entry {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.remove(&conflict.entry_id);
                    }
                }
                IndexMergeChoice::Source => {
                    if let Some(view) = &conflict.auto_entry {
                        merged.insert(conflict.entry_id.clone(), view.clone());
                        source_placed.insert(conflict.entry_id.clone());
                    }
                }
                IndexMergeChoice::Drop => {}
            },
            IndexMergeConflictKind::SlotCollision => {
                let other = conflict.other_entry_id.clone().unwrap_or_default();
                match resolution.choice {
                    IndexMergeChoice::Target => {
                        if let Some(view) = &conflict.target {
                            merged.insert(other.clone(), view.clone());
                            source_placed.remove(&other);
                        }
                    }
                    IndexMergeChoice::Source => {
                        if let Some(view) = &conflict.source {
                            merged.insert(conflict.entry_id.clone(), view.clone());
                            source_placed.insert(conflict.entry_id.clone());
                        }
                    }
                    IndexMergeChoice::Drop => {}
                }
            }
        }
    }
    // Rebuild the side sequences for the final order from
    // the two heads as computed (the plan's auto order used
    // the same builder; the resolved set needs a fresh run).
    let target_entries = match &plan.target_head {
        Some(head) => read_commit_entry_views(&tx, head)?,
        None => Vec::new(),
    };
    let source_entries = match &plan.source_head {
        Some(head) => read_commit_entry_views(&tx, head)?,
        None => Vec::new(),
    };
    let seq_of = |entries: &[IndexMergeEntryView]| -> Vec<String> {
        entries.iter().map(|e| e.entry_id.clone()).collect()
    };
    let ordered = build_index_merge_order(
        &seq_of(&target_entries),
        &seq_of(&source_entries),
        &merged,
        &source_placed,
    );
    // A merge whose result is the target head verbatim
    // writes no commit (the rulings chose the standing side
    // everywhere it mattered).
    let target_views = read_commit_entry_views(
        &tx,
        plan.target_head.as_deref().unwrap_or_default(),
    )
    .unwrap_or_default();
    let same_as_target = plan.target_head.is_some()
        && ordered.len() == target_views.len()
        && ordered
            .iter()
            .zip(target_views.iter())
            .all(|(a, b)| a.entry_id == b.entry_id && index_merge_views_equal(a, b));
    if same_as_target {
        return Ok(IndexBranchMergeOutcome {
            commit_id: plan.target_head.clone(),
            up_to_date: true,
            entry_count: ordered.len(),
        });
    }
    let entries: Vec<ModuleIndexEntry> = ordered
        .iter()
        .map(|view| ModuleIndexEntry {
            version_id: view.version_id.clone(),
            language: view.language.clone(),
            policy_json: view.policy_json.clone(),
            entry_json: view.entry_json.clone(),
        })
        .collect();
    let honored: std::collections::HashSet<String> =
        ordered.iter().map(|view| view.entry_id.clone()).collect();
    let message = if message.trim().is_empty() {
        format!("merge {source_branch} into {target_branch}")
    } else {
        message.to_string()
    };
    let commit_id = commit_index_entries_merging_tx(
        &tx,
        index_id,
        target_branch,
        author,
        &message,
        &entries,
        &honored,
    )?;
    tx.commit()?;
    Ok(IndexBranchMergeOutcome {
        commit_id: Some(commit_id),
        up_to_date: false,
        entry_count: ordered.len(),
    })
}
/// §5.2): the module a plan block created, the fresh draft the
/// block landed as (the entry's anchor), and the language the
/// block's first page actually landed in. The entry follows the
/// module's latest formal version (policy latest); the anchor is
/// the fallback the resolution presents while the module has no
/// formal version yet, so the index shows the imported draft
/// until the module is first formalized, and follows it from
/// then on. A fixed entry is never minted here: fixed entries
/// may only reference formal versions (fixed-purity ruling,
/// 2026-12-06 00:12) and an import product is a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportAutoIndexBlock {
    pub module_id: String,
    pub version_id: String,
    pub language: String,
}

/// Build the index a finished new-modules import leaves behind
/// (design §5.2): one follow-latest entry per block, in block
/// order, committed through the standing commit path so every
/// commit-time validation (version slots included) applies
/// unchanged. The name is the file stem; a name another index
/// already holds defers to "stem（2）", "stem（3）"… — the
/// legacy naming rule, minus the legacy adoption shortcut: the
/// whole-deck duplicate prompt (§2) already offered the
/// existing index, so a caller that reaches this point has
/// chosen a new one, and there is no adopt path. Zero blocks
/// build nothing. When the entry commit fails, the half-created
/// index shell is removed again, so a failed build never leaves
/// an empty index behind.
pub fn create_import_auto_index(
    conn: &mut Connection,
    stem: &str,
    filename: &str,
    author: &str,
    group_id: &str,
    index_folder_id: &str,
    blocks: &[ImportAutoIndexBlock],
) -> rusqlite::Result<Option<String>> {
    if blocks.is_empty() {
        return Ok(None);
    }
    let stem = stem.trim();
    if stem.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "auto-index name is required".into(),
        ));
    }
    let existing = list_indexes(conn)?;
    let mut n = 1usize;
    let name = loop {
        let candidate = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem}（{n}）")
        };
        if !existing.iter().any(|index| index.name == candidate) {
            break candidate;
        }
        n += 1;
    };
    let index = if group_id.trim().is_empty() {
        let id = create_index(conn, &name)?;
        if !index_folder_id.trim().is_empty() {
            update_index(conn, &id, &name, index_folder_id, "")?;
        }
        get_index(conn, &id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?
    } else {
        create_index_in_group(conn, &name, group_id, index_folder_id)?
    };
    let entries: Vec<ModuleIndexEntry> = blocks
        .iter()
        .map(|block| ModuleIndexEntry {
            version_id: block.version_id.clone(),
            language: block.language.clone(),
            policy_json: r#"{"mode":"latest"}"#.to_string(),
            entry_json: serde_json::json!({
                "origin": "import",
                "filename": filename,
            })
            .to_string(),
        })
        .collect();
    let message = format!("导入自 {filename}");
    if let Err(error) = commit_index_entries(conn, &index.id, "main", author, &message, &entries) {
        // The build is best-effort (design §5.2): the caller
        // reports the failure and keeps a retry record; the
        // empty shell must not stay behind as a phantom index.
        let _ = delete_index_rows(conn, &index.id);
        return Err(error);
    }
    Ok(Some(index.id))
}

/// Remove an index and everything that hangs off it, in
/// cascade order: the entries (they hang off commits), the
/// pin board, the commits themselves, the branches, and
/// finally the index row. The cascade is shared by the
/// auto-index failure cleanup (its shell was created moments
/// earlier by the same build and never carried user content)
/// and the public `delete_index` below.
fn delete_index_rows(conn: &mut Connection, index_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    delete_index_rows_in_tx(&tx, index_id)?;
    tx.commit()
}

/// The cascade itself, inside the caller's transaction —
/// `delete_folder`'s trash arm deletes canonical indexes in
/// the same transaction as the folder rows (retire batch 5).
pub(crate) fn delete_index_rows_in_tx(
    tx: &Connection,
    index_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM module_index_entries WHERE commit_id IN
         (SELECT id FROM module_index_commits WHERE index_id=?1)",
        params![index_id],
    )?;
    tx.execute(
        "DELETE FROM module_index_pins WHERE index_id=?1",
        params![index_id],
    )?;
    tx.execute(
        "DELETE FROM module_index_commits WHERE index_id=?1",
        params![index_id],
    )?;
    tx.execute(
        "DELETE FROM module_index_branches WHERE index_id=?1",
        params![index_id],
    )?;
    tx.execute("DELETE FROM module_indexes WHERE id=?1", params![index_id])?;
    Ok(())
}

/// Delete an index outright (line DF4, gap G4): the public
/// delete door over the cascade above. Canonical indexes
/// have no recycle bin — the trash tables cover module
/// VERSIONS, not indexes — so this is a hard delete, taken
/// behind the face's confirmation: the index row, its
/// branches, its whole commit history (entries hang off
/// commits), and its pin board go together, leaving no
/// orphan rows behind. What is NOT touched: the modules and
/// versions the entries referenced (an index is a
/// referencing view, never an owner of content), and
/// `module_pending_imports.index_id` — that loose column is
/// written only by an import's completion step immediately
/// before the pending row itself is deleted, so no live
/// record resolves through it. Deleting a missing index is
/// an error, so a caller never mistakes a no-op for a
/// delete.
pub fn delete_index(conn: &mut Connection, index_id: &str) -> rusqlite::Result<()> {
    if get_index(conn, index_id)?.is_none() {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    delete_index_rows(conn, index_id)
}

/// A durable record of an import whose content landed but
/// whose auto-index build failed (design V2 §4.3, main-chat
/// amendment note 5): the one-shot path's index_failed state.
/// The record survives until a retry builds the index or the
/// user dismisses it, so a failed build is never silently lost
/// with the import that produced it. `blocks` is everything a
/// retry needs — the same anchors the original build would
/// have committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleImportIndexFailure {
    pub id: String,
    pub filename: String,
    pub stem: String,
    pub group_id: String,
    pub index_folder_id: String,
    pub blocks: Vec<ImportAutoIndexBlock>,
    pub error: String,
    pub created_ms: i64,
    pub updated_ms: i64,
}

fn import_index_failure_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<ModuleImportIndexFailure> {
    let blocks_json: String = row.get(5)?;
    let blocks: Vec<ImportAutoIndexBlock> = serde_json::from_str(&blocks_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ModuleImportIndexFailure {
        id: row.get(0)?,
        filename: row.get(1)?,
        stem: row.get(2)?,
        group_id: row.get(3)?,
        index_folder_id: row.get(4)?,
        blocks,
        error: row.get(6)?,
        created_ms: row.get(7)?,
        updated_ms: row.get(8)?,
    })
}

pub fn record_import_index_failure(
    conn: &Connection,
    failure: &ModuleImportIndexFailure,
) -> rusqlite::Result<()> {
    let blocks_json = serde_json::to_string(&failure.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("index failure blocks: {e}"))
    })?;
    conn.execute(
        "INSERT INTO module_import_index_failures
         (id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            failure.id,
            failure.filename,
            failure.stem,
            failure.group_id,
            failure.index_folder_id,
            blocks_json,
            failure.error,
            failure.created_ms,
            failure.updated_ms
        ],
    )?;
    Ok(())
}

pub fn list_import_index_failures(
    conn: &Connection,
) -> rusqlite::Result<Vec<ModuleImportIndexFailure>> {
    let mut stmt = conn.prepare(
        "SELECT id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms
         FROM module_import_index_failures ORDER BY created_ms,id",
    )?;
    let rows = stmt.query_map([], import_index_failure_from_row)?;
    rows.collect()
}

pub fn get_import_index_failure(
    conn: &Connection,
    failure_id: &str,
) -> rusqlite::Result<Option<ModuleImportIndexFailure>> {
    conn.query_row(
        "SELECT id,filename,stem,group_id,index_folder_id,blocks_json,error,created_ms,updated_ms
         FROM module_import_index_failures WHERE id=?1",
        params![failure_id],
        import_index_failure_from_row,
    )
    .optional()
}

pub fn update_import_index_failure_error(
    conn: &Connection,
    failure_id: &str,
    error: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_import_index_failures SET error=?2,updated_ms=?3 WHERE id=?1",
        params![failure_id, error, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

pub fn delete_import_index_failure(conn: &Connection, failure_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_import_index_failures WHERE id=?1",
        params![failure_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Insert one reference row into a group at its RANK among
/// the group's references (the lazy import's landing, design
/// §4.2): pages land out of deck order, so an absolute splice
/// index is meaningless mid-flight — what orders the group is
/// each page's deck rank (its slide index). `rank_peers` maps
/// the references already in the group to their ranks (the
/// caller reads them off the pending record's landed marks,
/// keyed by the exact reference ids the landings created);
/// references without a known rank keep their current relative
/// order after the ranked ones. The row is born above the
/// current maximum and the group's positions are then
/// rewritten to the merged rank order, using the same
/// shift-above-then-rewrite trick as the page reference
/// operation service, so the UNIQUE(group_id, position)
/// constraint is never violated mid-rewrite. Runs on the
/// caller's transaction: the reference and the position
/// rewrite commit or roll back with everything else in it.
fn insert_reference_row_at(
    conn: &Connection,
    group_id: &str,
    reference_id: &str,
    page_id: &str,
    new_rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT id FROM module_page_references WHERE group_id=?1 ORDER BY position,id",
    )?;
    let order: Vec<String> = stmt
        .query_map(params![group_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    drop(stmt);
    let above: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
        params![group_id],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            reference_id,
            group_id,
            page_id,
            above,
            crate::auth::now_ms(),
            provenance
        ],
    )?;
    let rank_of = |id: &str| -> i64 {
        rank_peers
            .iter()
            .find(|(peer, _)| peer == id)
            .map(|(_, rank)| *rank)
            .unwrap_or(i64::MAX)
    };
    let mut ranked: Vec<(i64, usize, &str)> = order
        .iter()
        .enumerate()
        .map(|(index, id)| (rank_of(id), index, id.as_str()))
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut merged: Vec<&str> = Vec::with_capacity(ranked.len() + 1);
    let mut inserted = false;
    for (rank, _, id) in &ranked {
        if !inserted && *rank > new_rank {
            merged.push(reference_id);
            inserted = true;
        }
        merged.push(id);
    }
    if !inserted {
        merged.push(reference_id);
    }
    let offset = merged.len() as i64 + 1;
    conn.execute(
        "UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",
        params![group_id, offset],
    )?;
    for (position, id) in merged.iter().enumerate() {
        conn.execute(
            "UPDATE module_page_references SET position=?2 WHERE id=?1 AND group_id=?3",
            params![id, position as i64, group_id],
        )?;
    }
    Ok(())
}

/// [`append_reference_prov_tx`] at a planned group position:
/// the lazy import lands a page where the open phase planned
/// it (design §4.2's target_position), not wherever the group
/// happens to end — pages may land out of deck order (a resume
/// picking up mid-deck, a caller choosing its own order) and
/// the group's final order must still be the deck's.
pub fn insert_reference_at_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    page_id: &str,
    rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<Page> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
        params![page_id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let reference_id = crate::auth::new_id("pref");
    insert_reference_row_at(
        conn,
        &group.id,
        &reference_id,
        page_id,
        rank,
        rank_peers,
        provenance,
    )?;
    page_by_reference(conn, &reference_id)
}

/// [`append_page_with_content_prov_tx`] at a planned group
/// position (the lazy import's new-entity landing): the entity,
/// its content record and its reference are created on the
/// caller's transaction, the reference spliced into the group
/// at `position`.
pub fn insert_page_with_content_at_prov_tx(
    conn: &Connection,
    version_id: &str,
    language: &str,
    content_hash: &str,
    fingerprint: &str,
    text_fp: &str,
    loose_fp: &str,
    title: &str,
    description: &str,
    notes_text: &str,
    rank: i64,
    rank_peers: &[(String, i64)],
    provenance: &str,
) -> rusqlite::Result<Page> {
    let (_, group) = ensure_language_group(conn, version_id, language)?;
    let page_id = crate::auth::new_id("page");
    let reference_id = crate::auth::new_id("pref");
    let now = crate::auth::now_ms();
    conn.execute(
        "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![page_id, content_hash, title, description, now],
    )?;
    conn.execute(
        "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![page_id, content_hash, fingerprint, text_fp, loose_fp, notes_text, now],
    )?;
    insert_reference_row_at(
        conn,
        &group.id,
        &reference_id,
        &page_id,
        rank,
        rank_peers,
        provenance,
    )?;
    page_by_reference(conn, &reference_id)
}

/// One plan block of a lazy pending import: the module and the
/// placeholder draft the open created for it, whether the
/// module itself is the import's own creation (a duplicate
/// abandon deletes only what the import created), and the
/// language the block's first page actually landed in — None
/// until a page lands; the completion step's auto-index entry
/// language (design §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImportBlock {
    pub module_id: String,
    pub version_id: String,
    #[serde(default)]
    pub created_module: bool,
    #[serde(default)]
    pub first_language: Option<String>,
}

/// One page of a lazy pending import (design §4.2): what the
/// open phase planned for the slide — its fingerprint, its
/// planned landing (block, group position, placeholder draft)
/// — and where the split pipeline stands with it. `page_id` is
/// filled when the page lands: the entity the landing created
/// or reused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImportPage {
    pub slide_index: i64,
    pub fingerprint: String,
    pub title: String,
    pub description: String,
    /// The language the open phase planned this page to land
    /// in. The split re-decides the actual landing through the
    /// standing landing logic (recheck included); this is the
    /// plan the target position was computed from.
    pub language: String,
    pub block_ordinal: i64,
    /// The position this page's reference takes in its
    /// (block, planned language) group, counted in plan order
    /// at open: out-of-order landings splice in here so the
    /// group's final order is the deck's.
    pub target_position: i64,
    /// The placeholder draft this page lands into.
    pub version_id: String,
    /// pending / landed / failed / gone.
    pub state: String,
    pub page_id: String,
    /// The reference the landing created (landed pages only):
    /// the exact handle the group-order repair reads back, so
    /// ranking stays unambiguous even when one deck repeats a
    /// page.
    #[serde(default)]
    pub reference_id: String,
}

/// A lazy import's durable record (design §4.2): the deck in
/// the file store (deck_hash), the plan it executes, the
/// placeholder blocks it created, and its state machine —
/// splitting (pages landing), dup_hold (the whole-deck
/// duplicate gate holds it before any page lands), failed
/// (terminal; the record and everything landed stay until the
/// user dismisses it). Completion deletes the row; see the
/// table's comment for how the index outcome survives that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulePendingImport {
    pub id: String,
    pub filename: String,
    pub stem: String,
    pub deck_hash: String,
    /// The module the import lands into, for the
    /// into-existing-module carrier; empty when the import
    /// creates one module per block.
    pub target_module_id: String,
    pub group_id: String,
    pub folder_id: String,
    pub index_folder_id: String,
    /// The confirmed plan, serialized (the record must be able
    /// to re-derive everything a resume needs after the
    /// process that opened it is gone).
    pub plan_json: String,
    /// The opened state, serialized: a resume re-derives each
    /// page's landing (title, notes, language standing) from
    /// it, exactly as the process that opened the deck saw it.
    pub opened_json: String,
    pub blocks: Vec<ModulePendingImportBlock>,
    /// The whole-deck duplicate match (serialized
    /// ModuleIndexSeqMatch), when the open hit one.
    pub duplicate_json: String,
    pub state: String,
    pub error: String,
    pub index_id: String,
    pub index_failure_id: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub pages: Vec<ModulePendingImportPage>,
}

fn pending_import_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModulePendingImport> {
    let blocks_json: String = row.get(11)?;
    let blocks: Vec<ModulePendingImportBlock> = serde_json::from_str(&blocks_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(11, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ModulePendingImport {
        id: row.get(0)?,
        filename: row.get(1)?,
        stem: row.get(2)?,
        deck_hash: row.get(3)?,
        target_module_id: row.get(4)?,
        group_id: row.get(5)?,
        folder_id: row.get(6)?,
        index_folder_id: row.get(7)?,
        plan_json: row.get(8)?,
        opened_json: row.get(9)?,
        blocks,
        duplicate_json: row.get(12)?,
        state: row.get(10)?,
        error: row.get(13)?,
        index_id: row.get(14)?,
        index_failure_id: row.get(15)?,
        created_ms: row.get(16)?,
        updated_ms: row.get(17)?,
        pages: Vec::new(),
    })
}

const PENDING_IMPORT_COLUMNS: &str = "id,filename,stem,deck_hash,target_module_id,group_id,\
    folder_id,index_folder_id,plan_json,opened_json,state,blocks_json,duplicate_json,error,\
    index_id,index_failure_id,created_ms,updated_ms";

fn load_pending_import_pages(
    conn: &Connection,
    pending_id: &str,
) -> rusqlite::Result<Vec<ModulePendingImportPage>> {
    let mut stmt = conn.prepare(
        "SELECT slide_index,fingerprint,title,description,language,block_ordinal,\
         target_position,version_id,state,page_id,reference_id FROM module_pending_import_pages \
         WHERE pending_id=?1 ORDER BY slide_index",
    )?;
    let rows = stmt.query_map(params![pending_id], |r| {
        Ok(ModulePendingImportPage {
            slide_index: r.get(0)?,
            fingerprint: r.get(1)?,
            title: r.get(2)?,
            description: r.get(3)?,
            language: r.get(4)?,
            block_ordinal: r.get(5)?,
            target_position: r.get(6)?,
            version_id: r.get(7)?,
            state: r.get(8)?,
            page_id: r.get(9)?,
            reference_id: r.get(10)?,
        })
    })?;
    rows.collect()
}

pub fn get_pending_import(
    conn: &Connection,
    pending_id: &str,
) -> rusqlite::Result<Option<ModulePendingImport>> {
    let found = conn
        .query_row(
            &format!("SELECT {PENDING_IMPORT_COLUMNS} FROM module_pending_imports WHERE id=?1"),
            params![pending_id],
            pending_import_from_row,
        )
        .optional()?;
    match found {
        None => Ok(None),
        Some(mut rec) => {
            rec.pages = load_pending_import_pages(conn, pending_id)?;
            Ok(Some(rec))
        }
    }
}

pub fn list_pending_imports(conn: &Connection) -> rusqlite::Result<Vec<ModulePendingImport>> {
    let mut stmt =
        conn.prepare(&format!("SELECT {PENDING_IMPORT_COLUMNS} FROM module_pending_imports ORDER BY created_ms,id"))?;
    let rows = stmt.query_map([], pending_import_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        let mut rec = row?;
        rec.pages = load_pending_import_pages(conn, &rec.id)?;
        out.push(rec);
    }
    Ok(out)
}

/// Insert a pending import record with its page rows, on the
/// caller's transaction (the lazy open creates the placeholder
/// modules/drafts and this record atomically — design V2
/// §4.2: no placeholder without a record, no record without
/// its placeholders).
pub fn insert_pending_import(
    conn: &Connection,
    rec: &ModulePendingImport,
) -> rusqlite::Result<()> {
    let blocks_json = serde_json::to_string(&rec.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("pending import blocks: {e}"))
    })?;
    conn.execute(
        "INSERT INTO module_pending_imports
         (id,filename,stem,deck_hash,target_module_id,group_id,folder_id,index_folder_id,\
          plan_json,opened_json,blocks_json,duplicate_json,state,error,index_id,\
          index_failure_id,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
        params![
            rec.id,
            rec.filename,
            rec.stem,
            rec.deck_hash,
            rec.target_module_id,
            rec.group_id,
            rec.folder_id,
            rec.index_folder_id,
            rec.plan_json,
            rec.opened_json,
            blocks_json,
            rec.duplicate_json,
            rec.state,
            rec.error,
            rec.index_id,
            rec.index_failure_id,
            rec.created_ms,
            rec.updated_ms
        ],
    )?;
    for page in &rec.pages {
        conn.execute(
            "INSERT INTO module_pending_import_pages
             (pending_id,slide_index,fingerprint,title,description,language,block_ordinal,\
              target_position,version_id,state,page_id,reference_id)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                rec.id,
                page.slide_index,
                page.fingerprint,
                page.title,
                page.description,
                page.language,
                page.block_ordinal,
                page.target_position,
                page.version_id,
                page.state,
                page.page_id,
                page.reference_id
            ],
        )?;
    }
    Ok(())
}

/// Mark one pending page landed, with the entity it landed as
/// — called INSIDE the landing transaction (design V2 §4.1:
/// the entity, the reference and this mark commit or roll back
/// together, so a landed mark never exists without the landing
/// and a landing never exists without its mark).
pub fn mark_pending_page_landed(
    conn: &Connection,
    pending_id: &str,
    slide_index: i64,
    page_id: &str,
    reference_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_import_pages SET state='landed',page_id=?3,reference_id=?4 \
         WHERE pending_id=?1 AND slide_index=?2",
        params![pending_id, slide_index, page_id, reference_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Set one pending page's state (failed / gone), outside any
/// landing: these marks record that a landing will NOT happen
/// for the page, so they carry no atomicity duty toward one.
pub fn set_pending_page_state(
    conn: &Connection,
    pending_id: &str,
    slide_index: i64,
    state: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_import_pages SET state=?3 \
         WHERE pending_id=?1 AND slide_index=?2",
        params![pending_id, slide_index, state],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Move the main record's state machine (splitting / dup_hold
/// / failed) and its error text.
pub fn set_pending_import_state(
    conn: &Connection,
    pending_id: &str,
    state: &str,
    error: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_imports SET state=?2,error=?3,updated_ms=?4 WHERE id=?1",
        params![pending_id, state, error, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Record the language a block's first page actually landed
/// in (the completion step's auto-index entry language).
pub fn set_pending_import_block_language(
    conn: &Connection,
    pending_id: &str,
    block_ordinal: usize,
    language: &str,
) -> rusqlite::Result<()> {
    let mut rec = get_pending_import(conn, pending_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let block = rec
        .blocks
        .get_mut(block_ordinal)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if block.first_language.is_some() {
        return Ok(());
    }
    block.first_language = Some(language.to_string());
    let blocks_json = serde_json::to_string(&rec.blocks).map_err(|e| {
        rusqlite::Error::InvalidParameterName(format!("pending import blocks: {e}"))
    })?;
    conn.execute(
        "UPDATE module_pending_imports SET blocks_json=?2,updated_ms=?3 WHERE id=?1",
        params![pending_id, blocks_json, crate::auth::now_ms()],
    )?;
    Ok(())
}

/// Record the completion step's index outcome on the pending
/// record BEFORE the record is deleted (legacy discipline:
/// the id is durable the moment the index exists, so a crash
/// between the build and the deletion cannot build twice).
pub fn set_pending_import_index_outcome(
    conn: &Connection,
    pending_id: &str,
    index_id: &str,
    index_failure_id: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pending_imports SET index_id=?2,index_failure_id=?3,updated_ms=?4 \
         WHERE id=?1",
        params![pending_id, index_id, index_failure_id, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

/// Delete a pending import record and its page rows (the
/// import completed, or the user dismissed it — dismissal
/// touches nothing else: placeholders and landed pages are the
/// user's content by then).
pub fn delete_pending_import(conn: &mut Connection, pending_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM module_pending_import_pages WHERE pending_id=?1",
        params![pending_id],
    )?;
    let changed = tx.execute(
        "DELETE FROM module_pending_imports WHERE id=?1",
        params![pending_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.commit()
}

/// Delete a pending import's PLACEHOLDER drafts (and the
/// modules the import itself created, once their only version
/// is gone): the duplicate-abandon path of design §4.4. The
/// placeholders are guaranteed empty — the dup_hold gate holds
/// the import before any page lands, so no reference can exist
/// in them yet. A module the import did not create (the
/// into-existing-module carrier's target) is never deleted;
/// only its placeholder draft is.
pub fn delete_pending_import_placeholders(
    conn: &mut Connection,
    rec: &ModulePendingImport,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for block in &rec.blocks {
        tx.execute(
            "DELETE FROM module_page_references WHERE group_id IN \
             (SELECT g.id FROM module_page_groups g \
              JOIN module_language_contents l ON l.id=g.language_content_id \
              WHERE l.version_id=?1)",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_page_groups WHERE language_content_id IN \
             (SELECT id FROM module_language_contents WHERE version_id=?1)",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_language_contents WHERE version_id=?1",
            params![block.version_id],
        )?;
        tx.execute(
            "DELETE FROM module_versions WHERE id=?1",
            params![block.version_id],
        )?;
        if block.created_module {
            tx.execute(
                "DELETE FROM modules WHERE id=?1 AND NOT EXISTS \
                 (SELECT 1 FROM module_versions WHERE module_id=?1)",
                params![block.module_id],
            )?;
        }
    }
    tx.commit()
}

/// Read the current branch head. A branch without a commit returns None.
pub fn get_index_branch_head(
    conn: &Connection,
    index_id: &str,
    branch: &str,
) -> rusqlite::Result<Option<String>> {
    let head: Option<Option<String>> = conn.query_row(
        "SELECT head_commit_id FROM module_index_branches WHERE index_id=?1 AND name=?2",
        params![index_id, branch],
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
    let mut stmt = conn.prepare(
        "SELECT id,index_id,branch,parent_commit_id,author,message,created_ms
         FROM module_index_commits WHERE index_id=?1 AND branch=?2
         ORDER BY created_ms DESC,id DESC"
    )?;
    let rows = stmt.query_map(params![index_id, branch], |r| Ok(ModuleIndexCommit {
        id: r.get(0)?, index_id: r.get(1)?, branch: r.get(2)?, parent_commit_id: r.get(3)?,
        author: r.get(4)?, message: r.get(5)?, created_ms: r.get(6)?
    }))?;
    rows.collect()
}

/// List branch names and their current heads for an index.
pub fn list_index_branches(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT name,head_commit_id FROM module_index_branches
         WHERE index_id=?1 ORDER BY name"
    )?;
    let rows = stmt.query_map(params![index_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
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

/// One stored entry of a commit, in the shape the commit
/// comparison aligns on (line YV): the entry's stable ID
/// (carried in its payload since line O), the module and
/// version its row names, the slot it occupies — follow-latest,
/// or fixed on the stored version ID (`entry_policy_is_latest`)
/// — and its position in the commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitEntryFact {
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub latest: bool,
    pub position: i64,
}

/// One entry present on only one side of a comparison, or
/// present on both sides at a different order rank (line YV).
/// `position_from` is the entry's position in the source
/// commit (None for an addition), `position_to` its position
/// in the target commit (None for a removal); a moved entry
/// carries both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitEntryDelta {
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub latest: bool,
    pub position_from: Option<i64>,
    pub position_to: Option<i64>,
}

/// One entry present in both commits whose version slot
/// changed (line YV): follow-latest <-> fixed, a fixed entry
/// re-pinned to another version, or the entry re-pointed at
/// another module's version. The positions ride along so the
/// presentation can show where the entry stood and stands;
/// a slot-changed entry is never also reported as moved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitSlotChange {
    pub entry_id: String,
    pub from_module_id: String,
    pub to_module_id: String,
    pub from_version_id: String,
    pub to_version_id: String,
    pub from_latest: bool,
    pub to_latest: bool,
    pub language: String,
    pub position_from: i64,
    pub position_to: i64,
}

/// The read-only comparison of two commits of one index
/// (line YV): what the target commit changed relative to the
/// source commit, aligned by the entries' stable IDs — never
/// by position, so an insertion at the head does not read as
/// every later entry having moved. `moved` is decided by an
/// entry's rank among the entries both commits share, for
/// the same reason; the positions reported are the absolute
/// ones. Pure read: nothing is written, resolved or repaired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCommitDiff {
    pub from_commit_id: String,
    pub to_commit_id: String,
    pub added: Vec<IndexCommitEntryDelta>,
    pub removed: Vec<IndexCommitEntryDelta>,
    pub slot_changes: Vec<IndexCommitSlotChange>,
    pub moved: Vec<IndexCommitEntryDelta>,
}

fn read_index_entry_facts(
    conn: &Connection,
    commit_id: &str,
) -> rusqlite::Result<Vec<IndexCommitEntryFact>> {
    let mut stmt = conn.prepare(
        "SELECT position,module_id,version_id,language,policy_json,entry_json
         FROM module_index_entries WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![commit_id], |r| {
        let policy_json: String = r.get(4)?;
        let entry_json: String = r.get(5)?;
        Ok(IndexCommitEntryFact {
            entry_id: serde_json::from_str::<serde_json::Value>(&entry_json)
                .ok()
                .and_then(|value| {
                    value
                        .get("entry_id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default(),
            module_id: r.get(1)?,
            version_id: r.get(2)?,
            language: r.get(3)?,
            latest: entry_policy_is_latest(&policy_json),
            position: r.get(0)?,
        })
    })?;
    rows.collect()
}

/// Compare two commits of one index (line YV). Both commits
/// must exist and belong to the same index. The comparison
/// reads the stored entry sets exactly as committed — the
/// resolved read is deliberately NOT used: what is being
/// compared is what each commit itself says, not what its
/// references happen to resolve to today.
pub fn diff_index_commits(
    conn: &Connection,
    from_commit_id: &str,
    to_commit_id: &str,
) -> rusqlite::Result<IndexCommitDiff> {
    let from_commit = get_index_commit(conn, from_commit_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let to_commit = get_index_commit(conn, to_commit_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if from_commit.index_id != to_commit.index_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "index commits belong to different indexes".into(),
        ));
    }
    let from = read_index_entry_facts(conn, from_commit_id)?;
    let to = read_index_entry_facts(conn, to_commit_id)?;
    // The alignment key: the stable entry ID. A stored row
    // whose payload carries no ID — nothing the commit path
    // writes looks like that; every commit mints or honours
    // an ID — keys on its own position instead, so it can
    // only ever read as a removal plus an addition, never as
    // a false match against another ID-less row.
    let key = |fact: &IndexCommitEntryFact| -> String {
        if fact.entry_id.is_empty() {
            format!("position:{}", fact.position)
        } else {
            format!("entry:{}", fact.entry_id)
        }
    };
    let from_by_key: std::collections::HashMap<String, &IndexCommitEntryFact> =
        from.iter().map(|fact| (key(fact), fact)).collect();
    let to_by_key: std::collections::HashMap<String, &IndexCommitEntryFact> =
        to.iter().map(|fact| (key(fact), fact)).collect();
    // Ranks among the entries both commits share, per side:
    // the order-change test. An entry whose neighbours were
    // inserted or removed around it keeps its rank and is
    // not reported as moved.
    let from_rank: std::collections::HashMap<String, usize> = from
        .iter()
        .filter(|fact| to_by_key.contains_key(&key(fact)))
        .enumerate()
        .map(|(rank, fact)| (key(fact), rank))
        .collect();
    let to_rank: std::collections::HashMap<String, usize> = to
        .iter()
        .filter(|fact| from_by_key.contains_key(&key(fact)))
        .enumerate()
        .map(|(rank, fact)| (key(fact), rank))
        .collect();
    let delta = |fact: &IndexCommitEntryFact,
                 position_from: Option<i64>,
                 position_to: Option<i64>|
     -> IndexCommitEntryDelta {
        IndexCommitEntryDelta {
            entry_id: fact.entry_id.clone(),
            module_id: fact.module_id.clone(),
            version_id: fact.version_id.clone(),
            language: fact.language.clone(),
            latest: fact.latest,
            position_from,
            position_to,
        }
    };
    let mut diff = IndexCommitDiff {
        from_commit_id: from_commit_id.to_string(),
        to_commit_id: to_commit_id.to_string(),
        added: Vec::new(),
        removed: Vec::new(),
        slot_changes: Vec::new(),
        moved: Vec::new(),
    };
    for fact in &to {
        let fact_key = key(fact);
        let Some(before) = from_by_key.get(&fact_key) else {
            diff.added.push(delta(fact, None, Some(fact.position)));
            continue;
        };
        let slot_changed = before.module_id != fact.module_id
            || before.latest != fact.latest
            || (!fact.latest && before.version_id != fact.version_id);
        if slot_changed {
            diff.slot_changes.push(IndexCommitSlotChange {
                entry_id: fact.entry_id.clone(),
                from_module_id: before.module_id.clone(),
                to_module_id: fact.module_id.clone(),
                from_version_id: before.version_id.clone(),
                to_version_id: fact.version_id.clone(),
                from_latest: before.latest,
                to_latest: fact.latest,
                language: fact.language.clone(),
                position_from: before.position,
                position_to: fact.position,
            });
        } else if from_rank.get(&fact_key) != to_rank.get(&fact_key) {
            diff.moved.push(delta(fact, Some(before.position), Some(fact.position)));
        }
    }
    for fact in &from {
        if !to_by_key.contains_key(&key(fact)) {
            diff.removed.push(delta(fact, Some(fact.position), None));
        }
    }
    Ok(diff)
}

/// Read a commit's entries with every version reference resolved to
/// the version that is live *now* (handover \§8), for both branch-head
/// reads and historical-commit reads. This form requests no display
/// language and supplies no base-language order, so the resolved
/// read's last-resort tiebreak (the entry's stored language) is what
/// steers it; callers reading for a display language use
/// `read_index_entries_resolved_for_language`, whose chain is
/// requested language, then the base-language order (line L2).
pub fn read_index_entries_resolved(conn: &Connection, commit_id: &str) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    read_index_entries_resolved_for_language(conn, commit_id, None, &[])
}

/// Language-parameterized resolved read:
/// - fixed entries resolve their stored version ID through the
///   consumption tombstone chain (`resolve_version_id`), so a
///   historical commit stays fully resolvable after merges without
///   rewriting stored history;
/// - follow-latest entries resolve per language
///   (`latest_active_formal_version_for_language`, ruling 2026-12-06
///   00:09). The language a read is for is the caller's
///   `requested_language` when given, else the head of
///   `base_languages` (language spec 2026-12-06 \§三; line L2 /
///   audit G-07: the entry's stored language is NOT a resolution
///   source — it is consulted only when neither a requested
///   language nor any base order exists, the order-less read form,
///   and otherwise survives only as the reported language when no
///   language group resolves at all); the returned entry's language
///   reports the language the resolution actually landed in. Fixed
///   entries report through the same `resolve_language` walk the
///   pin board read performs, so the two faces agree. If no active
///   formal version carries any candidate language, the entry falls
///   back to the stored ID's tombstone chain, so the reference
///   still lands on a live version instead of dangling;
/// - a chain that ends on a version in the recycle bin (or one
///   already purged from it) lands on the module's latest active
///   formal version: trashed versions count as gone for resolution
///   (rulings 2026-12-05 23:43/23:47). Fixed entries in live branch
///   heads are additionally converted to follow-latest in storage
///   at trash time (ruling 2026-12-06 00:11), so this read-time
///   fallback is what serves historical commits and any head
///   written before the trash existed.
/// The returned payload mirrors the stored entry_json with its
/// embedded identity (module_id/version_id, and language when the
/// payload carries one) updated to the resolved identity — the same
/// shape the re-anchored head commits written by `merge_versions`
/// carry. The stored commit is never modified; `read_index_entries`
/// keeps returning it exactly as written.
pub fn read_index_entries_resolved_for_language(
    conn: &Connection,
    commit_id: &str,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let mut stmt = conn.prepare(
        "SELECT module_id,version_id,language,policy_json,entry_json FROM module_index_entries
         WHERE commit_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![commit_id], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
        r.get::<_, String>(3)?, r.get::<_, String>(4)?,
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut resolved_entries = Vec::with_capacity(rows.len());
    for (module_id, version_id, language, policy_json, entry_json) in rows {
        let is_latest = entry_policy_is_latest(&policy_json);
        // The language this read is for (language spec \§三;
        // line L2 / audit G-07): the caller's request first, then
        // the head of the base-language order. The entry's stored
        // language is not a resolution source — it remains only
        // as the tiebreak of the order-less read form (no request
        // and no base order at all), where nothing else can steer.
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages.first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = language.trim().to_ascii_lowercase();
                if stored.is_empty() { None } else { Some(stored) }
            })
            .unwrap_or_default();
        let mut resolved_language: Option<String> = None;
        let chained_id = if is_latest {
            match latest_active_formal_version_for_language(conn, &module_id, &effective_language, base_languages)? {
                Some(resolution) => {
                    resolved_language = Some(resolution.language);
                    resolution.version.id
                }
                None => resolve_version_id(conn, &version_id)?,
            }
        } else {
            resolve_version_id(conn, &version_id)?
        };
        let chained_version = get_version(conn, &chained_id)?;
        let resolved_id = match &chained_version {
            Some(version) if version.trashed_ms.is_none() => chained_id,
            _ => match latest_active_formal_version(conn, &module_id)? {
                Some(version) => version.id,
                None => chained_id,
            },
        };
        // A per-language winner is an active formal version, so the
        // trash fallback above can only override the chain path,
        // never a per-language hit; `resolved_language` is still
        // exact whenever it is set.
        let out_language = if is_latest {
            match resolved_language {
                Some(actual) => actual,
                None => resolve_language(conn, &resolved_id, &effective_language, base_languages)?
                    .map(|content| content.language)
                    .unwrap_or_else(|| language.clone()),
            }
        } else {
            // A fixed entry reports the language the presentation
            // actually lands in for its resolved version — the
            // same `resolve_language` walk the pin board read
            // performs (line L2 / audit G-07), never the stored
            // language verbatim. The stored language remains only
            // as the report when the version carries no resolvable
            // group at all.
            resolve_language(conn, &resolved_id, &effective_language, base_languages)?
                .map(|content| content.language)
                .unwrap_or_else(|| language.clone())
        };
        let resolved_entry_json = if resolved_id == version_id && out_language == language {
            entry_json
        } else {
            let resolved_module_id = get_version(conn, &resolved_id)?
                .map(|version| version.module_id)
                .unwrap_or(module_id);
            match serde_json::from_str::<serde_json::Value>(&entry_json) {
                Ok(mut payload) if payload.is_object() => {
                    let object = payload.as_object_mut().expect("payload checked as object");
                    object.insert("module_id".into(), serde_json::Value::String(resolved_module_id));
                    object.insert("version_id".into(), serde_json::Value::String(resolved_id.clone()));
                    if object.contains_key("language") {
                        object.insert("language".into(), serde_json::Value::String(out_language.clone()));
                    }
                    payload.to_string()
                }
                // Non-object payloads carry no embedded identity; the
                // entry's own version_id field above is authoritative.
                _ => entry_json,
            }
        };
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: out_language,
            policy_json,
            entry_json: resolved_entry_json,
        });
    }
    Ok(resolved_entries)
}

/// Freeze a commit's resolved versions as the index's pin board
/// (the canonical counterpart of the legacy showroom publish pins
/// in `store_show.rs`): one pin per entry position, holding the
/// version identity the resolved read presents now — for a
/// follow-latest entry, the version it currently follows; for a
/// fixed entry, its pinned version after the consumption chain.
/// Re-pinning replaces the whole board in one transaction.
///
/// The board freezes identities, not content. Reading it back
/// (`read_index_pins_resolved_for_language`) runs every identity
/// through the same unified resolution chain as index entries
/// (handover §8.4; ruling 2026-12-06 00:16: the published face
/// shares the working face's chain), so a formal move that
/// renumbers keeps the pin (the ID never moved, T27), a merge
/// consumption follows the survivor, and a trashed or purged
/// version lands on the module's latest active formal version
/// instead of dangling.
pub fn set_index_pins(
    conn: &mut Connection,
    index_id: &str,
    commit_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<ModuleIndexPinSet> {
    let tx = conn.transaction()?;
    set_index_pins_tx(&tx, index_id, commit_id, base_languages)?;
    tx.commit()?;
    list_index_pins(conn, index_id).map(|set| set.expect("pin board was just written"))
}

/// The board freeze of [`set_index_pins`] without its
/// transaction management, for callers that already hold a
/// transaction on the connection (the submission landing,
/// line SR3-a): the board is computed and written exactly as
/// the standalone freeze computes it; only the BEGIN/COMMIT
/// shell belongs to the caller.
pub fn set_index_pins_tx(
    conn: &Connection,
    index_id: &str,
    commit_id: &str,
    base_languages: &[String],
) -> rusqlite::Result<()> {
    let commit = get_index_commit(conn, commit_id)?
        .ok_or_else(|| rusqlite::Error::InvalidParameterName("index commit does not exist".into()))?;
    if commit.index_id != index_id {
        return Err(rusqlite::Error::InvalidParameterName("index commit belongs to another index".into()));
    }
    let resolved = read_index_entries_resolved_for_language(conn, commit_id, None, base_languages)?;
    let stored = read_index_entries(conn, commit_id)?;
    let created_ms = crate::auth::now_ms();
    conn.execute("DELETE FROM module_index_pins WHERE index_id=?1", params![index_id])?;
    for (position, (resolved_entry, stored_entry)) in resolved.iter().zip(stored.iter()).enumerate() {
        let payload: serde_json::Value = serde_json::from_str(&resolved_entry.entry_json)
            .unwrap_or(serde_json::Value::Null);
        let entry_id = payload.get("entry_id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let module_id = match get_version(conn, &resolved_entry.version_id)? {
            Some(version) => version.module_id,
            None => payload.get("module_id").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        };
        conn.execute(
            "INSERT INTO module_index_pins(index_id,commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![index_id, commit_id, position as i64, entry_id, module_id,
                    resolved_entry.version_id, stored_entry.language, stored_entry.policy_json, created_ms],
        )?;
    }
    Ok(())
}

/// The index's pin board as frozen, or None when the index was
/// never published to the board.
pub fn list_index_pins(conn: &Connection, index_id: &str) -> rusqlite::Result<Option<ModuleIndexPinSet>> {
    let mut stmt = conn.prepare(
        "SELECT commit_id,position,entry_id,module_id,version_id,language,policy_json,created_ms
         FROM module_index_pins WHERE index_id=?1 ORDER BY position"
    )?;
    let rows = stmt.query_map(params![index_id], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?,
        r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, i64>(7)?,
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    if rows.is_empty() { return Ok(None); }
    let commit_id = rows[0].0.clone();
    let created_ms = rows[0].7;
    let pins = rows.into_iter().map(|row| ModuleIndexPin {
        position: row.1,
        entry_id: row.2,
        module_id: row.3,
        version_id: row.4,
        language: row.5,
        policy_json: row.6,
    }).collect();
    Ok(Some(ModuleIndexPinSet { index_id: index_id.to_string(), commit_id, created_ms, pins }))
}

/// Remove the index's pin board (unpublish). The index itself and
/// its commits are untouched.
pub fn clear_index_pins(conn: &Connection, index_id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM module_index_pins WHERE index_id=?1", params![index_id])?;
    Ok(())
}

/// Read the pin board with every pinned identity resolved through
/// the unified chain, in the same entry shape as
/// `read_index_entries_resolved_for_language`: a pinned identity
/// follows its consumption tombstone to the survivor; a chain end
/// in the recycle bin (or already purged) lands on the module's
/// latest active formal version; the returned language is the one
/// the presentation actually lands in for the resolved version,
/// so the caller marks a translation gap exactly as it does for
/// working-face entries (ruling 2026-12-06 00:19: one shared
/// missing-translation mark). The frozen board is never modified.
pub fn read_index_pins_resolved_for_language(
    conn: &Connection,
    index_id: &str,
    requested_language: Option<&str>,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleIndexEntry>> {
    let Some(set) = list_index_pins(conn, index_id)? else { return Ok(Vec::new()); };
    let mut resolved_entries = Vec::with_capacity(set.pins.len());
    for pin in &set.pins {
        // The same chain as the working face's resolved read
        // (line L2 / audit G-07): the caller's request, then the
        // base-language order's head; the pin's frozen language is
        // only the order-less tiebreak, and the report below still
        // falls back to it when nothing resolves.
        let effective_language = requested_language
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                base_languages.first()
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty())
            })
            .or_else(|| {
                let stored = pin.language.trim().to_ascii_lowercase();
                if stored.is_empty() { None } else { Some(stored) }
            })
            .unwrap_or_default();
        let chained_id = resolve_version_id(conn, &pin.version_id)?;
        let chained_version = get_version(conn, &chained_id)?;
        let resolved_id = match &chained_version {
            Some(version) if version.trashed_ms.is_none() => chained_id,
            _ => match latest_active_formal_version(conn, &pin.module_id)? {
                Some(version) => version.id,
                None => chained_id,
            },
        };
        let resolved_language = resolve_language(conn, &resolved_id, &effective_language, base_languages)?
            .map(|content| content.language)
            .unwrap_or_else(|| pin.language.clone());
        let resolved_module_id = get_version(conn, &resolved_id)?
            .map(|version| version.module_id)
            .unwrap_or_else(|| pin.module_id.clone());
        let payload = serde_json::json!({
            "module_id": resolved_module_id,
            "version_id": resolved_id,
            "entry_id": pin.entry_id,
            "language": resolved_language,
            "pinned_version_id": pin.version_id,
            "pin_commit_id": set.commit_id,
        });
        resolved_entries.push(ModuleIndexEntry {
            version_id: resolved_id,
            language: resolved_language,
            policy_json: pin.policy_json.clone(),
            entry_json: payload.to_string(),
        });
    }
    Ok(resolved_entries)
}

/// One page of a deck being whole-deck duplicate-checked
/// (fingerprint port design V2 §3): the page's exact content
/// fingerprint, the language group it will land in, and the
/// ordinal of the chapter block it belongs to. Today's import
/// lands one block per deck, so callers pass block 0; the
/// chunking port (line P5-3) will fill real block ordinals
/// from the deck's sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSequencePage {
    pub fingerprint: String,
    pub language: String,
    pub block: usize,
}

/// One whole-deck duplicate hit: an existing canonical index
/// whose resolved page sequence — its default branch head's,
/// or its published pin board's — is identical to the deck's.
/// The match is a prompt, never a veto (design V2 §3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexSeqMatch {
    pub index_id: String,
    pub index_name: String,
    pub created_ms: i64,
    pub page_count: usize,
    /// The branch whose head produced the match; for a pin
    /// board hit, the branch the board was frozen from.
    pub branch: String,
    /// True when the match came from the index's published
    /// pin board rather than its working head.
    pub published: bool,
}

/// The outcome of a whole-deck duplicate check: the earliest
/// matching index, if any, plus how many candidate indexes
/// had to be skipped as incomparable (design V2 §3.1: an
/// index with a fingerprint-less resolved page cannot take
/// part in an exact comparison — it is never treated as an
/// empty sequence, and the skip is reported, not silent).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckDuplicateReport {
    pub matched: Option<ModuleIndexSeqMatch>,
    pub incomparable_indexes: usize,
}

/// One cell of a whole-deck sequence: a page placed by the
/// one global sort both sides share (design V2 §3.2).
struct SequenceCell {
    language: String,
    block: usize,
    position: i64,
    fingerprint: String,
}

/// The one flattening definition of design V2 §3.2, used for
/// the deck side and the index side alike: collect every
/// page first, then sort globally by (language code,
/// block ordinal, position inside the block's group of that
/// language). Never sort per entry and concatenate.
fn sorted_sequence_fingerprints(mut cells: Vec<SequenceCell>) -> Vec<String> {
    cells.sort_by(|a, b| {
        a.language
            .cmp(&b.language)
            .then_with(|| a.block.cmp(&b.block))
            .then_with(|| a.position.cmp(&b.position))
    });
    cells.into_iter().map(|cell| cell.fingerprint).collect()
}

/// Deck-side cells: a page's position is its ordinal among
/// the pages of its own block and language, counted in deck
/// order (design V2 §3.2 as scoped by amendment note 3).
fn deck_sequence_cells(pages: &[DeckSequencePage]) -> Vec<SequenceCell> {
    let mut counters: Vec<((usize, String), i64)> = Vec::new();
    pages
        .iter()
        .map(|page| {
            let language = page.language.trim().to_ascii_lowercase();
            let key = (page.block, language.clone());
            let position = match counters.iter_mut().find(|(k, _)| *k == key) {
                Some((_, next)) => {
                    let position = *next;
                    *next += 1;
                    position
                }
                None => {
                    counters.push((key, 1));
                    0
                }
            };
            SequenceCell {
                language,
                block: page.block,
                position,
                fingerprint: page.fingerprint.clone(),
            }
        })
        .collect()
}

/// Index-side cells for one resolved entry set (a branch
/// head's entries, or a pin board's): the entry's position
/// in the set is its block ordinal, and every language group
/// of every resolved version contributes its references at
/// their stored positions. Returns None when any resolved
/// page carries no fingerprint — such an index is
/// incomparable as a whole (design V2 §3.1). The comparison
/// domain is the entry set as it actually stands (amendment
/// note 3): hand-built indexes and indexes whose entries
/// were re-anchored are compared over what they resolve to
/// now, never over an assumed import shape. An entry's
/// stored language plays no part here — the resolved
/// version's real groups are the domain, so an entry that
/// resolves through a language fallback still contributes
/// the pages it actually presents.
fn index_sequence_cells(
    conn: &Connection,
    entries: &[ModuleIndexEntry],
) -> rusqlite::Result<Option<Vec<SequenceCell>>> {
    let mut cells = Vec::new();
    for (block, entry) in entries.iter().enumerate() {
        for language in list_languages(conn, &entry.version_id)? {
            let language_code = language.language.trim().to_ascii_lowercase();
            for page in list_pages(conn, &entry.version_id, &language.language)? {
                if page.fingerprint.trim().is_empty() {
                    return Ok(None);
                }
                cells.push(SequenceCell {
                    language: language_code.clone(),
                    block,
                    position: page.position,
                    fingerprint: page.fingerprint,
                });
            }
        }
    }
    Ok(Some(cells))
}

/// Whole-deck duplicate check (design V2 §3, ruling
/// 2026-12-06 01:38: the pre-import whole-deck prompt is
/// kept): compare the deck's page sequence against every
/// canonical index's current resolved page sequence — the
/// default branch head's and the published pin board's —
/// computed on the spot, never stored (design §2.2: a
/// stored sequence would silently go stale, because
/// read-time resolution drifts when versions are trashed,
/// consumed or converted without any new commit). Both
/// sides flatten through the one global sort above and
/// hash through the legacy chain's own `seq_fp_of_fps`, so
/// an index the import itself produced is hit by the same
/// deck that produced it. Pure query: writes nothing.
pub fn find_duplicate_index_for_deck(
    conn: &Connection,
    deck_pages: &[DeckSequencePage],
) -> rusqlite::Result<DeckDuplicateReport> {
    let mut report = DeckDuplicateReport::default();
    if deck_pages.is_empty()
        || deck_pages
            .iter()
            .any(|page| page.fingerprint.trim().is_empty())
    {
        return Ok(report);
    }
    let deck_sequence = sorted_sequence_fingerprints(deck_sequence_cells(deck_pages));
    let deck_hash = crate::store::seq_fp_of_fps(&deck_sequence);
    let mut best: Option<ModuleIndexSeqMatch> = None;
    for index in list_indexes(conn)? {
        // The published pin board is a candidate in its own
        // right (design V2 §3.1): it is the canonical
        // counterpart of the legacy chain's published-tag
        // hit, and it keeps matching after the working head
        // moves on.
        let mut candidates: Vec<(Vec<ModuleIndexEntry>, String, bool)> = Vec::new();
        if let Some(pin_set) = list_index_pins(conn, &index.id)? {
            let entries =
                read_index_pins_resolved_for_language(conn, &index.id, None, &[])?;
            if !entries.is_empty() {
                let branch = get_index_commit(conn, &pin_set.commit_id)?
                    .map(|commit| commit.branch)
                    .unwrap_or_default();
                candidates.push((entries, branch, true));
            }
        }
        let branches = list_index_branches(conn, &index.id)?;
        let default_branch = branches
            .iter()
            .find(|(name, _)| name == "main")
            .or_else(|| branches.first());
        if let Some((branch_name, Some(head_commit_id))) = default_branch {
            let entries = read_index_entries_resolved(conn, head_commit_id)?;
            if !entries.is_empty() {
                candidates.push((entries, branch_name.clone(), false));
            }
        }
        for (entries, branch, published) in candidates {
            let Some(cells) = index_sequence_cells(conn, &entries)? else {
                report.incomparable_indexes += 1;
                continue;
            };
            let sequence = sorted_sequence_fingerprints(cells);
            if sequence.len() == deck_sequence.len()
                && !sequence.is_empty()
                && crate::store::seq_fp_of_fps(&sequence) == deck_hash
            {
                let matched = ModuleIndexSeqMatch {
                    index_id: index.id.clone(),
                    index_name: index.name.clone(),
                    created_ms: index.created_ms,
                    page_count: sequence.len(),
                    branch,
                    published,
                };
                if best
                    .as_ref()
                    .map_or(true, |held| matched.created_ms < held.created_ms)
                {
                    best = Some(matched);
                }
            }
        }
    }
    report.matched = best;
    Ok(report)
}

/// For every active branch head containing a consumed version, create a
/// replacement commit. Old commits and unrelated entry payloads stay intact.
///
/// Entries listed in `convert_fixed_from` (formal versions consumed by a
/// draft subject) split off from the plain migration: a fixed entry pinned
/// to such a version keeps its identity — position, module, stored
/// version_id and payload — and only its policy is rewritten to the
/// follow-latest form, so it follows the module's latest formal version
/// instead of landing on the draft subject (ruling 2026-12-06 00:13). The
/// conversion predicate and stored policy form are identical to the
/// deletion path's `convert_fixed_head_entries_to_latest_on_trash`.
fn reanchor_index_branch_heads(
    tx: &rusqlite::Transaction<'_>,
    survivor_version_id: &str,
    survivor_module_id: &str,
    consumed_version_ids: &[String],
    convert_fixed_from: &[String],
) -> rusqlite::Result<usize> {
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL ORDER BY index_id,name"
    )?;
    let branches = stmt.query_map([], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut changed_branches = 0usize;
    for (index_id, branch, head_id) in branches {
        let mut entry_stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position"
        )?;
        let rows = entry_stmt.query_map(params![head_id], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(entry_stmt);

        if !rows.iter().any(|row| consumed_version_ids.contains(&row.2)) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','版本合并：引用重锚定',?5)",
            params![commit_id, index_id, branch, head_id, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let converts = |version_id: &str, policy_json: &str| {
                convert_fixed_from.iter().any(|id| id == version_id)
                    && !entry_policy_is_latest(policy_json)
            };
            let (new_module, new_version, new_policy, new_payload) = if converts(&version_id, &policy_json) {
                // Fixed entry pinned to a formal version that a draft
                // subject is consuming: convert it to the follow-latest
                // policy in place instead of migrating it onto the draft.
                (module_id, version_id,"{\"mode\":\"latest\"}".to_string(), entry_json)
            } else if consumed_version_ids.contains(&version_id) {
                let mut payload: serde_json::Value = serde_json::from_str(&entry_json)
                    .map_err(|_| rusqlite::Error::InvalidParameterName("stored index entry JSON is invalid".into()))?;
                let object = payload.as_object_mut()
                    .ok_or_else(|| rusqlite::Error::InvalidParameterName("stored index entry must be an object".into()))?;
                object.insert("module_id".into(), serde_json::Value::String(survivor_module_id.to_string()));
                object.insert("version_id".into(), serde_json::Value::String(survivor_version_id.to_string()));
                (survivor_module_id.to_string(), survivor_version_id.to_string(), policy_json, payload.to_string())
            } else { (module_id, version_id, policy_json, entry_json) };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, new_module, new_version, language, new_policy, new_payload],
            )?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id, branch, commit_id],
        )?;
        changed_branches += 1;
    }
    Ok(changed_branches)
}

/// Return all active versions for a module, with drafts and formal
/// versions kept together as peers. Consumed versions and versions in
/// the recycle bin are not active stock and are excluded (the bin has
/// its own listing, `list_trashed_versions`). Formal versions sort by
/// their creation time only for presentation; callers must not infer
/// merge-subject identity from this order.
pub fn list_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
           AND t.version_id IS NULL
         ORDER BY v.position,v.created_ms,v.id"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
            position: r.get(5)?,
            trashed_ms: r.get(6)?,
            name: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// Compute the next module-wide number using the established X.Y.Z bump rules.
/// The first formal version starts at 1.0.0; subsequent numbers bump the
/// highest active formal version in this module.
fn next_module_number(conn: &Connection, module_id: &str, increment: Increment) -> rusqlite::Result<String> {
    let mut stmt = conn.prepare(
        "SELECT number FROM module_versions WHERE module_id=?1 AND kind='formal'
         AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
         AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)"
    )?;
    let rows = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?;
    let mut highest: Option<SemVer> = None;
    for row in rows {
        let parsed = SemVer::parse(&row?).map_err(|_| rusqlite::Error::InvalidParameterName("stored formal version number is invalid".into()))?;
        highest = Some(highest.map_or(parsed, |current| current.max(parsed)));
    }
    Ok(match highest { Some(current) => current.bumped(increment).to_string(), None => SemVer::new(1, 0, 0).to_string() })
}

/// Formalize a draft. The system assigns the number; callers choose only the increment.
pub fn formalize_version(conn: &mut Connection, version_id: &str, increment: Increment) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    let current = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft || resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName("only an active draft can be formalized".into()));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("a draft in the recycle bin cannot be formalized; restore it first".into()));
    }
    let number = next_module_number(&tx, &current.module_id, increment)?;
    tx.execute("UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1", params![version_id, number])?;
    tx.commit()?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Formalize a draft under an exact caller-supplied number,
/// inside the caller's transaction (no transaction management
/// here). [`formalize_version`] is the standing path -- the
/// system assigns the number and callers choose only the
/// increment -- but a caller that must reproduce a number
/// another library already published and reviewed (the
/// submission landing, line SR3-a: the landed version has to
/// carry the exact number the reviewers saw) cannot take an
/// increment. The guards mirror formalize_version's (an active,
/// unconsumed, untrashed draft), the number must parse, and no
/// other active formal version of the module may already carry
/// it (the standing active-formal uniqueness, judged with the
/// same consumption / trash exclusions `next_module_number`
/// uses).
pub fn formalize_version_with_number(
    conn: &Connection,
    version_id: &str,
    number: &str,
) -> rusqlite::Result<ModuleVersion> {
    let current = get_version(conn, version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft
        || resolve_version_id(conn, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active draft can be formalized".into(),
        ));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "a draft in the recycle bin cannot be formalized; restore it first".into(),
        ));
    }
    let number = match SemVer::parse(number) {
        Ok(v) => v,
        Err(_) => {
            // Submission packages carry the legacy world's
            // business numbers, which allow the two-component
            // form ("1.0"); the canonical model stores full
            // SemVer, so a two-component number pads its patch
            // ("1.0" lands as 1.0.0, the same version identity
            // under SemVer comparison). Anything else malformed
            // stays refused.
            let trimmed = number.trim();
            let core = trimmed
                .strip_prefix('V')
                .or_else(|| trimmed.strip_prefix('v'))
                .unwrap_or(trimmed);
            if core.split('.').count() == 2 {
                SemVer::parse(&format!("{core}.0")).map_err(|_| {
                    rusqlite::Error::InvalidParameterName(
                        "formal version number is invalid".into(),
                    )
                })?
            } else {
                return Err(rusqlite::Error::InvalidParameterName(
                    "formal version number is invalid".into(),
                ));
            }
        }
    }
    .to_string();
    let clash: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_versions
         WHERE module_id=?1 AND kind='formal' AND number=?2 AND id<>?3
         AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
         AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id))",
        params![current.module_id, number, version_id],
        |r| r.get(0),
    )?;
    if clash {
        return Err(rusqlite::Error::InvalidParameterName(
            "module already has an active formal version with this number".into(),
        ));
    }
    conn.execute(
        "UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1",
        params![version_id, number],
    )?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Formalize a draft inside the caller's transaction, with
/// the number assigned by the standing generator
/// ([`next_module_number`] — the same entry
/// [`formalize_version`] uses; no transaction management
/// here). The caller that needs this shape is a commit that
/// must be born formal atomically with its content: the
/// canonical import carriers (line UJ, ruling 2026-12-06:
/// an import's split landing is a formal version, never a
/// draft) create the version and land its pages inside one
/// transaction they already hold, so the standalone path's
/// own transaction cannot nest. The guards mirror
/// formalize_version's (an active, unconsumed, untrashed
/// draft).
pub fn formalize_version_in_tx(
    conn: &Connection,
    version_id: &str,
    increment: Increment,
) -> rusqlite::Result<ModuleVersion> {
    let current = get_version(conn, version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if current.kind != VersionKind::Draft
        || resolve_version_id(conn, version_id)? != version_id
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "only an active draft can be formalized".into(),
        ));
    }
    if current.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "a draft in the recycle bin cannot be formalized; restore it first".into(),
        ));
    }
    let number = next_module_number(conn, &current.module_id, increment)?;
    conn.execute(
        "UPDATE module_versions SET kind='formal',number=?2 WHERE id=?1",
        params![version_id, number],
    )?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Reorder a module's active versions. Draft moves have no number side effect;
/// moving a formal version requires an increment and retains its stable ID.
pub fn reorder_versions(conn: &mut Connection, module_id: &str, moved_version_id: &str, ordered_version_ids: &[String], increment: Option<Increment>) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    let versions = list_versions(&tx, module_id)?;
    let moved = versions.iter().find(|v| v.id == moved_version_id).cloned().ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let current_order = versions.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
    let mut requested = ordered_version_ids.to_vec();
    requested.sort();
    let mut expected = current_order.clone();
    expected.sort();
    if requested != expected || requested.len() != ordered_version_ids.len() {
        return Err(rusqlite::Error::InvalidParameterName("version order must be a complete permutation of this module".into()));
    }

    // A drag is one moved card, not an arbitrary rewrite of the whole
    // version list. This also distinguishes a real move from a pointer
    // release that lands back at the card's original position.
    let old_index = current_order.iter().position(|id| id == moved_version_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let new_index = ordered_version_ids.iter().position(|id| id == moved_version_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let mut expected_after_move = current_order.clone();
    expected_after_move.remove(old_index);
    expected_after_move.insert(new_index, moved_version_id.to_string());
    if expected_after_move != ordered_version_ids {
        return Err(rusqlite::Error::InvalidParameterName("version reorder must represent moving only the selected version".into()));
    }
    let did_move = old_index != new_index;

    match (moved.kind, did_move, increment) {
        (VersionKind::Draft, _, None) => {}
        (VersionKind::Draft, _, Some(_)) => return Err(rusqlite::Error::InvalidParameterName("draft versions do not receive a version-number increment".into())),
        (VersionKind::Formal, false, _) => {
            // Dropping a card back into its original slot is not a move:
            // neither its stable ID nor its formal number changes.
            tx.rollback()?;
            return get_version(conn, moved_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows);
        }
        (VersionKind::Formal, true, None) => return Err(rusqlite::Error::InvalidParameterName("moving a formal version requires an increment".into())),
        (VersionKind::Formal, true, Some(inc)) => {
            let number = next_module_number(&tx, module_id, inc)?;
            tx.execute("UPDATE module_versions SET number=?2 WHERE id=?1", params![moved_version_id, number])?;
        }
    }
    if did_move {
        let offset = versions.len() as i64 + 1;
        tx.execute("UPDATE module_versions SET position=position+?2 WHERE module_id=?1", params![module_id, offset])?;
        for (position, id) in ordered_version_ids.iter().enumerate() {
            tx.execute("UPDATE module_versions SET position=?2 WHERE id=?1 AND module_id=?3", params![id, position as i64, module_id])?;
        }
    }
    tx.commit()?;
    get_version(conn, moved_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Load the ordered pages belonging to one version-language pair.
/// List one language group as page entities joined to local references.
pub fn list_pages(conn: &Connection, version_id: &str, language: &str) -> rusqlite::Result<Vec<Page>> {
    let normalized = language.trim().to_ascii_lowercase();
    let mut stmt = conn.prepare(
        "SELECT p.id,r.id,r.group_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance,
                (SELECT COUNT(*) FROM module_page_references x WHERE x.page_id=p.id)
         FROM module_page_references r
         JOIN module_pages p ON p.id=r.page_id
         LEFT JOIN module_page_contents c ON c.page_id=p.id
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2
         ORDER BY r.position,r.id"
    )?;
    let rows = stmt.query_map(params![version_id, normalized], |r| Ok(Page {
        id: r.get(0)?, reference_id: r.get(1)?, group_id: r.get(2)?, position: r.get(3)?,
        content_hash: r.get(4)?, title: r.get(5)?, description: r.get(6)?, notes_text: r.get(7)?,
        fingerprint: r.get(8)?, text_fp: r.get(9)?, loose_fp: r.get(10)?, provenance: r.get(11)?,
        reference_count: r.get(12)?,
    }))?;
    rows.collect()
}

/// All active module versions that use this shared page entity. Authorization
/// for a global edit must cover every returned module, not merely one location.
pub fn get_module_versions_for_page(conn: &Connection, page_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         JOIN module_language_contents l ON l.version_id=v.id
         JOIN module_page_groups g ON g.language_content_id=l.id
         JOIN module_page_references r ON r.group_id=g.id
         WHERE r.page_id=?1 ORDER BY v.created_ms,v.id"
    )?;
    let rows = stmt.query_map(params![page_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {id: r.get(0)?, module_id: r.get(1)?, kind: if kind=="draft"{VersionKind::Draft} else {VersionKind::Formal}, number: r.get(3)?, created_ms: r.get(4)?, position: r.get(5)?, trashed_ms: r.get(6)?, name: r.get(7)?})
    })?;
    rows.collect()
}

pub fn get_module_version_for_page(conn: &Connection, page_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    Ok(get_module_versions_for_page(conn, page_id)?.into_iter().next())
}

pub fn get_module_version_for_reference(conn: &Connection, reference_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_page_references r
         JOIN module_page_groups g ON g.id=r.group_id
         JOIN module_language_contents l ON l.id=g.language_content_id
         JOIN module_versions v ON v.id=l.version_id
         LEFT JOIN module_version_trash t ON t.version_id=v.id WHERE r.id=?1",
        params![reference_id], |r| {
            let kind: String = r.get(2)?;
            Ok(ModuleVersion {id: r.get(0)?, module_id: r.get(1)?, kind: if kind=="draft"{VersionKind::Draft} else {VersionKind::Formal}, number: r.get(3)?, created_ms: r.get(4)?, position: r.get(5)?, trashed_ms: r.get(6)?, name: r.get(7)?})
        }
    ).optional()
}

/// Edit the one shared page entity. No history or per-reference copy is made.
///
/// The entity row's `content_hash` writers, classified
/// (fingerprint freshness, line P5-1): exactly three paths
/// write it -- creation (`append_page` /
/// `append_page_with_content*`, where row and content record
/// are born together), the
/// content-edit chain (`replace_page_content*`, same
/// transaction as the content record, both hashes from the
/// same bytes), and this metadata entry. A metadata caller
/// must pass the hash the entity already carries;
/// `Store::update_module_page` enforces that against the
/// canonical content record when one exists, so the entity
/// row and the content record cannot silently diverge. A
/// caller that wants to point the entity at new bytes goes
/// through the content-edit chain, never through here.
pub fn update_page(conn: &Connection, page_id: &str, content_hash: &str, title: &str, description: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE module_pages SET content_hash=?2,title=?3,description=?4,updated_ms=?5 WHERE id=?1",
        params![page_id, content_hash, title, description, crate::auth::now_ms()]
    )?;
    if changed == 0 {return Err(rusqlite::Error::QueryReturnedNoRows); }
    Ok(())
}

/// Version+language addressed reorder: an adapter over the
/// page-reference operation service (line WT, converging WP
/// audit item O1). The S2 service
/// (`crate::page_ref_ops::reorder_refs`) is the one
/// implementation of group reorder -- complete-permutation
/// validation, position rewrite and the history-facing
/// outcome all live there; this entry only resolves the
/// caller's (version, language) address to its page group.
/// A version/language pair with no page group fails with
/// QueryReturnedNoRows, exactly as the former inline group
/// lookup did.
pub fn reorder_pages(conn: &mut Connection, version_id: &str, language: &str, ordered_reference_ids: &[String]) -> rusqlite::Result<()> {
    let group_id = crate::page_ref_ops::page_group_id(conn, version_id, language)?
        .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows)?;
    crate::page_ref_ops::reorder_refs(conn, &group_id, ordered_reference_ids)?;
    Ok(())
}

/// Remove one local reference: a single-item adapter over
/// the page-reference operation service (line WT, converging
/// WP audit item O2). `crate::page_ref_ops::delete_refs` is
/// the one implementation of reference deletion; its
/// compaction (the group's surviving references rewritten
/// to 0..n-1 in `position, id` order) is the discipline the
/// former inline body applied, and its outcome is what the
/// history layer rolls back with. Only the reference is
/// removed: the global page entity is never collected here,
/// not even when this was its last reference anywhere. An
/// unreferenced entity stays as orphaned data whose
/// lifecycle belongs to the storage layer (page reference
/// spec §2.6, 2026-12-06, superseding handover §7.2's
/// synchronous collection); `collect_orphaned_pages` is the
/// explicit reclamation entry. Other module/version
/// positions remain independent.
pub fn delete_page(conn: &mut Connection, reference_id: &str) -> rusqlite::Result<()> {
    crate::page_ref_ops::delete_refs(conn, &[reference_id.to_string()])?;
    Ok(())
}

/// Point-in-time capture of one page reference plus the page-entity
/// fields a later restore needs. This is the accounting shape the
/// page-reference operation service (page-reference spec §12.3)
/// returns for created/deleted references and the history layer
/// (§9.4) stores: reference identity, owning page group, original
/// position, and the entity's content pointer and titles at capture
/// time. Restoring never rolls the shared entity's content back
/// (§2.2); these fields only resurrect an entity row after the
/// storage layer has reclaimed it (`collect_orphaned_pages` or the
/// recycle-bin purge's reclamation step) - reference deletion
/// itself never collects an entity (§2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageReferenceSnapshot {
    pub reference_id: String,
    pub group_id: String,
    pub page_id: String,
    pub position: i64,
    pub content_hash: String,
    pub title: String,
    pub description: String,
    /// Speaker notes on the entity's canonical content record at
    /// capture time (empty when the entity has no record), so a
    /// restore that resurrects the entity does not drop them.
    pub notes_text: String,
    /// The entity's content fingerprints at capture time
    /// (fingerprint port design §8, review item 3-3): a restore
    /// that resurrects the entity writes them back verbatim, so
    /// the resurrected entity re-enters exact fingerprint reuse
    /// instead of silently dropping out of it. Empty when the
    /// entity had no canonical content record, or its
    /// fingerprint was pending recompute at capture time.
    pub fingerprint: String,
    pub text_fp: String,
    pub loose_fp: String,
    /// The reference's landing provenance at capture time
    /// (design V2 §5, line P5-6), written back verbatim by a
    /// restore: an undo must not silently downgrade a 'manual'
    /// reference to 'auto' on its way through the history
    /// layer.
    pub provenance: String,
}

/// Capture the current state of one page reference for operation
/// accounting / undo snapshots. Returns None when the reference no
/// longer exists.
pub fn snapshot_page_reference(conn:&Connection,reference_id:&str)->rusqlite::Result<Option<PageReferenceSnapshot>>{
    conn.query_row(
        "SELECT r.id,r.group_id,r.page_id,r.position,p.content_hash,p.title,p.description,COALESCE(c.notes_text,''),
                COALESCE(c.fingerprint,''),COALESCE(c.text_fp,''),COALESCE(c.loose_fp,''),r.provenance
         FROM module_page_references r JOIN module_pages p ON p.id=r.page_id
         LEFT JOIN module_page_contents c ON c.page_id=p.id WHERE r.id=?1",
        params![reference_id],|r|Ok(PageReferenceSnapshot{
            reference_id:r.get(0)?,group_id:r.get(1)?,page_id:r.get(2)?,position:r.get(3)?,
            content_hash:r.get(4)?,title:r.get(5)?,description:r.get(6)?,notes_text:r.get(7)?,
            fingerprint:r.get(8)?,text_fp:r.get(9)?,loose_fp:r.get(10)?,provenance:r.get(11)?,
        })
    ).optional()
}

/// Restore previously captured page references with their original
/// IDs, groups and positions, in one transaction (history undo/redo
/// primitive, page-reference spec §9.2). Semantics:
///
/// - A snapshot whose reference is already live with the same group
///   and page is a no-op; a live reference reusing the ID for a
///   different target aborts the whole restore.
/// - A page entity the storage layer has since reclaimed
///   (`collect_orphaned_pages` or the purge reclamation step -
///   reference deletion itself never collects, §2.6) is resurrected
///   from the snapshot: row plus its canonical content record,
///   carrying the fingerprints the snapshot recorded verbatim
///   (fingerprint port design §8) -- a resurrected entity
///   re-enters exact fingerprint reuse instead of dropping out
///   of it with an empty fingerprint. An entity that still
///   exists is never modified, including its content-record state:
///   an entity without a canonical content record (e.g. created
///   by plain `append_page`) keeps having none.
/// - Restored references are spliced into their group's current
///   order at their original positions, clamped to the group's
///   current length, keeping their snapshot relative order; the
///   group's positions are then rewritten compactly.
/// - A snapshot whose page group no longer exists aborts the whole
///   restore; nothing is partially applied.
/// - A snapshot naming a page entity a merge has since consumed
///   is rewritten through the merge mapping to the winner before
///   any check (fingerprint port design §8): the restore
///   lands on the winner and never resurrects a reference to
///   the loser. Undoing the merge first (which deletes the
///   record) is the only way a snapshot restores to the loser.
pub fn restore_page_references(conn:&mut Connection,snapshots:&[PageReferenceSnapshot])->rusqlite::Result<()>{
    if snapshots.is_empty(){return Ok(());}
    let tx=conn.transaction()?;
    // Merge mapping first (fingerprint port design §8, review
    // item 3-4): a snapshot naming a merge loser is rewritten
    // to the merge's winner BEFORE any identity comparison or
    // entity resurrection below. After a merge, the live
    // reference with the snapshot's ID points at the winner --
    // without this rewrite the identity check would abort the
    // whole restore, and the resurrection inserts would
    // rebuild a reference to the consumed loser. When the
    // merge has been undone first, no record remains and the
    // snapshot restores to the loser exactly as captured.
    let effective:Vec<PageReferenceSnapshot>=snapshots.iter().map(|snap|{
        let winner=resolve_page_merge_winner(&tx,&snap.page_id)?;
        if winner==snap.page_id {Ok(snap.clone())} else {
            Ok(PageReferenceSnapshot{page_id:winner,..snap.clone()})
        }
    }).collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups:Vec<(String,Vec<&PageReferenceSnapshot>)>=Vec::new();
    for snap in &effective{
        match groups.iter_mut().find(|(g,_)|*g==snap.group_id){
            Some((_,v))=>v.push(snap),
            None=>groups.push((snap.group_id.clone(),vec![snap])),
        }
    }
    let now=crate::auth::now_ms();
    for (group_id,mut snaps) in groups{
        snaps.sort_by_key(|s|s.position);
        let group_exists:bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_page_groups WHERE id=?1)",
            params![group_id],|r|r.get(0)
        )?;
        if !group_exists{
            return Err(rusqlite::Error::InvalidParameterName(format!("page group {group_id} no longer exists")));
        }
        for snap in &snaps{
            let entity_inserted=tx.execute(
                "INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
                 VALUES(?1,?2,?3,?4,?5,?5) ON CONFLICT(id) DO NOTHING",
                params![snap.page_id,snap.content_hash,snap.title,snap.description,now]
            )?;
            // The canonical content record is recreated only when
            // this restore actually resurrects the entity row. A
            // surviving entity keeps its content-record state
            // exactly as it was: one without a record (e.g.
            // created by plain append_page) must not gain a
            // fabricated record as a side effect of an undo.
            if entity_inserted>0{
                tx.execute(
                    "INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                     VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(page_id) DO NOTHING",
                    params![snap.page_id,snap.content_hash,snap.fingerprint,snap.text_fp,snap.loose_fp,snap.notes_text,now]
                )?;
            }
            let existing:Option<(String,String)>=tx.query_row(
                "SELECT group_id,page_id FROM module_page_references WHERE id=?1",
                params![snap.reference_id],|r|Ok((r.get(0)?,r.get(1)?))
            ).optional()?;
            if let Some((g,p))=existing{
                if g!=group_id||p!=snap.page_id{
                    return Err(rusqlite::Error::InvalidParameterName(format!("reference {} already exists with a different target",snap.reference_id)));
                }
            }
        }
        let existing:Vec<(String,i64)>={
            let mut stmt=tx.prepare("SELECT id,position FROM module_page_references WHERE group_id=?1 ORDER BY position,id")?;
            let rows=stmt.query_map(params![group_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?;
            rows.collect::<Result<Vec<_>,_>>()?
        };
        let existing_ids:Vec<String>=existing.iter().map(|(id,_)|id.clone()).collect();
        let pending:Vec<&PageReferenceSnapshot>=snaps.iter().copied().filter(|s|!existing_ids.contains(&s.reference_id)).collect();
        let mut merged:Vec<String>=existing_ids.clone();
        for snap in &pending{
            let at=(snap.position.max(0) as usize).min(merged.len());
            merged.insert(at,snap.reference_id.clone());
        }
        // Insert the restored rows first at temporary positions
        // above the group's current maximum, then shift the whole
        // group through an offset window and assign the compact
        // final positions, so the UNIQUE(group_id, position)
        // constraint never sees a clash at any step.
        let mut next_temp=existing.iter().map(|(_,p)|*p).max().unwrap_or(-1)+1;
        for snap in &pending{
            tx.execute(
                "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![snap.reference_id,group_id,snap.page_id,next_temp,now,snap.provenance]
            )?;
            next_temp+=1;
        }
        let offset=merged.len() as i64+1;
        tx.execute("UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",params![group_id,offset])?;
        for (position,id) in merged.iter().enumerate(){
            tx.execute("UPDATE module_page_references SET position=?2 WHERE id=?1",params![id,position as i64])?;
        }
    }
    tx.commit()
}

/// Remove one language of a version: its language content, page group
/// and that group's references go away (FK cascade). Page entities
/// are never collected here (page reference spec §2.6, 2026-12-06):
/// an entity whose last reference lived in this group stays as
/// orphaned data for the storage layer to reclaim through
/// `collect_orphaned_pages`.
pub fn delete_language(conn: &mut Connection, version_id: &str, language: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let normalized = language.trim().to_ascii_lowercase();
    let group_id: Option<String >= tx.query_row(
        "SELECT g.id FROM module_page_groups g JOIN module_language_contents l ON l.id=g.language_content_id
         WHERE l.version_id=?1 AND l.language=?2", params![version_id, normalized], |r| r.get(0)
    ).optional()?;
    let _group_id = group_id.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.execute("DELETE FROM module_language_contents WHERE version_id=?1 AND language=?2", params![version_id, normalized])?;
    tx.commit()
}

/// Revise the language of a module's only page group (user
/// ruling 2026-12-06 23:35): a manual correction of a page
/// set's language attribution, gated on the module holding
/// exactly ONE active version and that version holding
/// exactly ONE language page group — with two or more groups
/// there is no single "the page set" whose language could be
/// revised, and with several versions the correction is a
/// per-version matter, not a module-card one. Both counts
/// are re-validated here, inside the one transaction, so no
/// caller-side gate can widen the rule. The revision renames
/// the language content in place: the group, its references
/// and their positions do not move, page entities and their
/// fingerprints are untouched, and every reference in the
/// group is stamped 'manual' provenance — the group's
/// language now stands by a human decision, so no automatic
/// recheck may route placements over it (the V2 §5 caliber
/// the unified move service stamps on its landings).
/// Renaming to the language the group already wears is a
/// no-op. Index entries are not rewritten: their stored
/// language is not a resolution source (see
/// `read_index_entries_resolved_for_language`), so
/// resolution simply lands on the renamed group.
pub fn revise_language(
    conn: &mut Connection,
    version_id: &str,
    new_language: &str,
) -> rusqlite::Result<LanguageContent> {
    let normalized = new_language.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("language is required".into()));
    }
    let tx = conn.transaction()?;
    let version = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot revise the language of a consumed version".into(),
        ));
    }
    if version.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot revise the language of a version in the recycle bin".into(),
        ));
    }
    if list_versions(&tx, &version.module_id)?.len() != 1 {
        return Err(rusqlite::Error::InvalidParameterName(
            "language revision requires a module with exactly one version".into(),
        ));
    }
    let languages = list_languages(&tx, version_id)?;
    if languages.len() != 1 {
        return Err(rusqlite::Error::InvalidParameterName(
            "language revision requires a version with exactly one language page group".into(),
        ));
    }
    let current = languages.into_iter().next().expect("one language checked above");
    if current.language == normalized {
        tx.commit()?;
        return Ok(current);
    }
    tx.execute(
        "UPDATE module_language_contents SET language=?2 WHERE id=?1",
        params![current.id, normalized],
    )?;
    tx.execute(
        "UPDATE module_page_references SET provenance='manual' WHERE group_id=?1",
        params![current.page_group_id],
    )?;
    tx.commit()?;
    Ok(LanguageContent { language: normalized, ..current })
}

/// When versions move into the recycle bin, every fixed (non-latest)
/// entry in an active branch head that points at one of them converts
/// to the follow-latest policy inside the same transaction (ruling
/// 2026-12-06 00:11, replacing the 2026-12-05 23:38 repoint rule): a
/// fixed entry may only point at a live formal version, so the entry
/// keeps its payload (and with it its entry ID), its module and its
/// stored version ID - only the policy changes, and the stored version
/// ID stops being the resolution basis. Follow-latest entries and
/// entries pointing at other versions are copied unchanged, and a
/// branch head only advances when at least one entry converts. The
/// new head is a system commit whose message records the conversion
/// (trigger=version_trashed); stored history commits are never
/// rewritten.
fn convert_fixed_head_entries_to_latest_on_trash(
    tx: &rusqlite::Transaction<'_>,
    trashed_version_ids: &[String],
) -> rusqlite::Result<usize> {
    let mut stmt = tx.prepare(
        "SELECT index_id,name,head_commit_id FROM module_index_branches
         WHERE head_commit_id IS NOT NULL ORDER BY index_id,name"
    )?;
    let branches = stmt.query_map([], |r| Ok((
        r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?
    )))?.collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut changed_branches = 0usize;
    for (index_id, branch, head_id) in branches {
        let mut entry_stmt = tx.prepare(
            "SELECT position,module_id,version_id,language,policy_json,entry_json
             FROM module_index_entries WHERE commit_id=?1 ORDER BY position"
        )?;
        let rows = entry_stmt.query_map(params![head_id], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?
        )))?.collect::<Result<Vec<_>, _>>()?;
        drop(entry_stmt);

        let converts = |version_id: &str, policy_json: &str| {
            trashed_version_ids.iter().any(|id| id == version_id)
                && !entry_policy_is_latest(policy_json)
        };
        if !rows.iter().any(|row| converts(&row.2, &row.4)) { continue; }
        let commit_id = crate::auth::new_id("ic");
        tx.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,parent_commit_id,author,message,created_ms)
             VALUES(?1,?2,?3,?4,'system','版本移入回收站：固定条目转为保持最新（trigger=version_trashed）',?5)",
            params![commit_id, index_id, branch, head_id, crate::auth::now_ms()],
        )?;
        for (position, module_id, version_id, language, policy_json, entry_json) in rows {
            let new_policy = if converts(&version_id, &policy_json) {
                "{\"mode\":\"latest\"}".to_string()
            } else { policy_json };
            tx.execute(
                "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![commit_id, position, module_id, version_id, language, new_policy, entry_json],
            )?;
        }
        tx.execute(
            "UPDATE module_index_branches SET head_commit_id=?3 WHERE index_id=?1 AND name=?2",
            params![index_id, branch, commit_id],
        )?;
        changed_branches += 1;
    }
    Ok(changed_branches)
}

/// Move a set of active versions into the recycle bin as one atomic
/// operation (rulings 2026-12-05 23:37-23:48). Deletion is a state
/// change, not physical removal: the version rows, their language
/// groups and page references all stay intact so the versions can be
/// restored later. The request must belong to one module, contain no
/// duplicate IDs, and must not remove the module's last active formal
/// version (versions in the bin do not count as active stock). Fixed
/// index entries in live branch heads that point at a trashed version
/// convert to the follow-latest policy in the same transaction, with
/// a system commit as the trace (ruling 2026-12-06 00:11); stored
/// history commits are never rewritten.
pub fn delete_versions(conn: &mut Connection, version_ids: &[String]) -> rusqlite::Result<()> {
    if version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("version deletion requires at least one version".into()));
    }
    let tx = conn.transaction()?;
    let mut unique = std::collections::HashSet::new();
    let mut versions = Vec::with_capacity(version_ids.len());
    let mut module_id: Option<String >= None;
    for id in version_ids {
        if !unique.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate version in deletion request".into()));
        }
        if resolve_version_id(&tx, id)? != id.as_str() {
            return Err(rusqlite::Error::InvalidParameterName("consumed versions cannot be deleted independently".into()));
        }
        let version = get_version(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if version.trashed_ms.is_some() {
            return Err(rusqlite::Error::InvalidParameterName("version is already in the recycle bin".into()));
        }
        if module_id.as_deref().is_some_and(|module| module != version.module_id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("versions from different modules cannot be deleted together".into()));
        }
        module_id=Some(version.module_id.clone());
        versions.push(version);
    }
    let module_id = module_id.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let deleting_formal = versions.iter().filter(|v| v.kind == VersionKind::Formal).count() as i64;
    if deleting_formal>0 {
        let active_formal = active_formal_count(&tx, &module_id)?;
        if active_formal-deleting_formal<1 {
            return Err(rusqlite::Error::InvalidParameterName(
                "cannot delete the last formal version of a module".into()
            ));
        }
    }
    let trashed_ms = crate::auth::now_ms();
    for version in &versions {
        tx.execute(
            "INSERT INTO module_version_trash(version_id,trashed_ms) VALUES(?1,?2)",
            params![version.id, trashed_ms]
        )?;
    }
    let from = versions.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
    convert_fixed_head_entries_to_latest_on_trash(&tx, &from)?;
    // A trashed pinned version ends the pin in the same
    // transaction (line YC pin purity).
    refresh_in_use_pin_tx(&tx, &module_id)?;
    tx.commit()
}

/// Single-version deletion shares the exact same invariants and
/// transaction path as batch deletion.
pub fn delete_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<()> {
    delete_versions(conn, &[version_id.to_string()])
}

/// List a module's versions currently in the recycle bin, most recently
/// trashed first. The bin is a separate listing from `list_versions`
/// (ruling 2026-12-05 23:46).
pub fn list_trashed_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1
         ORDER BY t.trashed_ms DESC,v.created_ms,v.id"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
            position: r.get(5)?,
            trashed_ms: r.get(6)?,
            name: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// Restore a version from the recycle bin (rulings 2026-12-05
/// 23:46-23:48). Index entries that were converted to follow-latest
/// when the version was trashed are NOT pulled back. A formal version keeps its
/// original number unless another active formal version took that
/// number while it was in the bin; then a fresh number is generated
/// from the module's current greatest active formal number with the
/// smallest (patch) increment, and the outcome reports the change.
pub fn restore_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<VersionRestoreOutcome> {
    let tx = conn.transaction()?;
    let outcome = restore_version_in_tx(&tx, version_id)?;
    tx.commit()?;
    Ok(outcome)
}

/// The restore of one binned version inside a transaction the
/// caller owns — the single road both `restore_version` and the
/// whole-module restore (`restore_module`) travel, so the
/// number-conflict rule can never drift between them.
fn restore_version_in_tx(conn: &Connection, version_id: &str) -> rusqlite::Result<VersionRestoreOutcome> {
    let version = get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.trashed_ms.is_none() {
        return Err(rusqlite::Error::InvalidParameterName("version is not in the recycle bin".into()));
    }
    let original_number = version.number.clone();
    let mut renumbered = false;
    if version.kind == VersionKind::Formal {
        let number = original_number.clone().unwrap_or_default();
        let taken: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_versions v
             WHERE v.module_id=?1 AND v.kind='formal' AND v.number=?2 AND v.id<>?3
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id))",
            params![version.module_id, number, version_id],
            |r| r.get(0),
        )?;
        if taken {
            let new_number = next_module_number(conn, &version.module_id, Increment::Patch)?;
            conn.execute(
                "UPDATE module_versions SET number=?2 WHERE id=?1",
                params![version_id, new_number],
            )?;
            renumbered = true;
        }
    }
    conn.execute("DELETE FROM module_version_trash WHERE version_id=?1", params![version_id])?;
    let restored = get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(VersionRestoreOutcome { version: restored, renumbered, original_number })
}

/// Storage-layer reclamation step (page reference spec §2.6,
/// 2026-12-06): delete the candidate page entities that no longer
/// have any reference anywhere in the database. References held by
/// versions in the recycle bin are still rows in
/// module_page_references, so they count and protect the entity.
/// A reclaimed entity's canonical content record
/// (module_page_contents) dies with it in the same transaction via
/// the ON DELETE CASCADE foreign key. This step is deliberately
/// decoupled from reference deletion: `delete_page` and
/// `delete_language` never call it.
fn collect_unreferenced_pages(
    tx: &rusqlite::Transaction<'_>,
    candidate_page_ids: &std::collections::HashSet<String>,
) -> rusqlite::Result<usize> {
    let mut collected = 0usize;
    for page_id in candidate_page_ids {
        collected += tx.execute(
            "DELETE FROM module_pages WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM module_page_references WHERE page_id=?1)
             AND NOT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
            params![page_id],
        )?;
    }
    Ok(collected)
}

/// The storage layer's explicit orphan-reclamation entry (page
/// reference spec §2.6, 2026-12-06): page entities that lost their
/// last reference - through single or batch reference deletion, or
/// through language removal - stay in the database as orphaned data
/// until this entry runs. It reclaims every entity with zero
/// references anywhere (references held by trashed versions count),
/// together with its canonical content record, in one transaction,
/// and returns how many entities were reclaimed. A merge loser is
/// not an orphan while its merge record stands (design V2 §2.2):
/// the merge kept it as the traceable variant, and undoing the
/// merge must be able to point its references back at it, so
/// collection skips recorded losers. Nothing else in the
/// canonical model calls this implicitly; the recycle-bin purge runs
/// the same reclamation step scoped to its own affected entities.
pub fn collect_orphaned_pages(conn: &mut Connection) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let collected = tx.execute(
        "DELETE FROM module_pages
         WHERE NOT EXISTS(SELECT 1 FROM module_page_references WHERE page_id=module_pages.id)
           AND NOT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=module_pages.id)",
        [],
    )?;
    tx.commit()?;
    Ok(collected)
}

/// Permanently remove trashed versions (recycle-bin purge). There is
/// no automatic expiry: only this explicit operation destroys content
/// (ruling 2026-12-05 23:48). The operation has two distinct steps:
/// first the version rows are removed (cascading their language
/// groups and page references); then, as a separate storage-layer
/// reclamation step, page entities the purge left without any
/// reference anywhere are collected - references held by other
/// trashed versions still count, so a shared page survives until its
/// last referencing version is purged too (page reference spec §2.6,
/// 2026-12-06: reference deletion alone never collects an entity).
/// Index history commits and version consumption rows keep the
/// removed version's ID on purpose; read-time resolution falls back
/// to the module's latest active formal version.
pub fn purge_versions(conn: &mut Connection, version_ids: &[String]) -> rusqlite::Result<()> {
    if version_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("version purge requires at least one version".into()));
    }
    let tx = conn.transaction()?;
    let mut unique = std::collections::HashSet::new();
    let mut versions = Vec::with_capacity(version_ids.len());
    let mut module_id: Option<String >= None;
    for id in version_ids {
        if !unique.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("duplicate version in purge request".into()));
        }
        let version = get_version(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if version.trashed_ms.is_none() {
            return Err(rusqlite::Error::InvalidParameterName("only versions in the recycle bin can be purged".into()));
        }
        if module_id.as_deref().is_some_and(|module| module != version.module_id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName("versions from different modules cannot be purged together".into()));
        }
        module_id=Some(version.module_id.clone());
        versions.push(version);
    }
    let mut page_ids = std::collections::HashSet::new();
    for version in &versions {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1"
        )?;
        let rows = stmt.query_map(params![version.id], |r| r.get::<_, String>(0))?;
        for page_id in rows { page_ids.insert(page_id?); }
    }
    for version in &versions {
        let changed = tx.execute("DELETE FROM module_versions WHERE id=?1", params![version.id])?;
        if changed == 0 {return Err(rusqlite::Error::QueryReturnedNoRows); }
    }
    // Storage-layer reclamation step, distinct from the version
    // removal above: collect the entities this purge orphaned.
    collect_unreferenced_pages(&tx, &page_ids)?;
    // The pin was already cleared when the version was
    // trashed; refresh anyway so the purge road keeps the
    // same invariant as every other version-set mutation
    // (line YC).
    if let Some(module_id) = &module_id {
        refresh_in_use_pin_tx(&tx, module_id)?;
    }
    tx.commit()
}

/// Single-version purge shares the batch path.
pub fn purge_version(conn: &mut Connection, version_id: &str) -> rusqlite::Result<()> {
    purge_versions(conn, &[version_id.to_string()])
}

/// One module sitting in the recycle bin (line XT-1, gap G5):
/// the module record itself, flattened, plus the moment it
/// went in. The recycle-bin face reads these rows; the module
/// record's own fields are unchanged by the stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashedModule {
    #[serde(flatten)]
    pub module: Module,
    pub trashed_ms: i64,
}

/// The outcome of restoring a whole module from the recycle
/// bin: the module record plus the per-version outcomes of
/// exactly the versions its trash batch carried in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleRestoreOutcome {
    pub module: Module,
    pub versions: Vec<VersionRestoreOutcome>,
}

/// Whether a module currently sits in the recycle bin. A
/// trashed module keeps its row and all its versions, but it
/// is not active stock: it leaves module listings, and its
/// versions are all in the version bin, so index resolution
/// treats it as gone.
pub fn is_module_trashed(conn: &Connection, module_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_trash WHERE module_id=?1)",
        params![module_id],
        |r| r.get(0),
    )
}

/// List the modules currently in the recycle bin, most
/// recently trashed first. The bin is a separate listing from
/// `list_modules`, exactly as the version bin is from
/// `list_versions`.
pub fn list_trashed_modules(conn: &Connection) -> rusqlite::Result<Vec<TrashedModule>> {
    let mut stmt = conn.prepare(
        "SELECT m.id,m.name,m.description,m.group_id,m.folder_id,m.created_ms,m.seat,m.pinned_in_use_version_id,t.trashed_ms
         FROM modules m
         JOIN module_trash t ON t.module_id=m.id
         ORDER BY t.trashed_ms DESC,m.created_ms,m.id"
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TrashedModule {
            module: Module {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                group_id: r.get(3)?,
                folder_id: r.get(4)?,
                created_ms: r.get(5)?,
                seat: r.get(6)?,
                pinned_in_use_version_id: r.get(7)?,
            },
            trashed_ms: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// Move a whole module into the recycle bin as one atomic
/// operation (line XT-1, gap G5; the module-level counterpart
/// of `delete_versions`). The module row stays; every active
/// version of the module moves into the version bin in the
/// same transaction, stamped with this move's batch ID, and
/// fixed index entries pointing at those versions convert to
/// follow-latest with the usual system-commit trace. The
/// "never remove a module's last active formal version"
/// invariant of `delete_versions` deliberately does NOT apply
/// here: the module as a whole is leaving, and the invariant
/// constrains version deletion inside a living module only.
/// Versions already in the bin on their own keep their empty
/// batch stamp and are not the module batch's to restore;
/// consumed version identities are historical tombstones and
/// stay untouched, as everywhere else. Index entries are not
/// rewritten: read-time resolution runs them through the
/// unified chain, where a module whose versions are all in
/// the bin resolves exactly like a module whose versions were
/// trashed one by one.
pub fn delete_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    delete_module_in_tx(&tx, module_id)?;
    tx.commit()
}

/// The module-bin move itself, inside the caller's
/// transaction — `delete_folder`'s trash arm bins canonical
/// modules in the same transaction as the folder rows
/// (retire batch 5). The caller decides the already-binned
/// case: this refuses it, exactly as `delete_module` does.
pub(crate) fn delete_module_in_tx(
    tx: &Connection,
    module_id: &str,
) -> rusqlite::Result<()> {
    get_module(tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(tx, module_id)? {
        return Err(rusqlite::Error::InvalidParameterName("module is already in the recycle bin".into()));
    }
    let mut stmt = tx.prepare(
        "SELECT id FROM module_versions
         WHERE module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)
         ORDER BY position,created_ms,id"
    )?;
    let version_ids = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let batch_id = crate::auth::new_id("mtb");
    let trashed_ms = crate::auth::now_ms();
    tx.execute(
        "INSERT INTO module_trash(module_id,batch_id,trashed_ms) VALUES(?1,?2,?3)",
        params![module_id, batch_id, trashed_ms],
    )?;
    for version_id in &version_ids {
        tx.execute(
            "INSERT INTO module_version_trash(version_id,trashed_ms,batch_id) VALUES(?1,?2,?3)",
            params![version_id, trashed_ms, batch_id],
        )?;
    }
    convert_fixed_head_entries_to_latest_on_trash(tx, &version_ids)?;
    // Every version of the module just went into the bin,
    // the pinned one with them: the pin clears here (line
    // YC), and a later module restore does not pull it
    // back.
    refresh_in_use_pin_tx(tx, module_id)?;
    Ok(())
}

/// Restore a whole module from the recycle bin. Exactly the
/// versions the module's own trash batch carried in come
/// back, each through the same in-transaction restore road
/// (and the same number-conflict rule) as a single-version
/// restore; versions that were binned individually before the
/// module went in stay in the bin. The module record itself
/// never changed, so it returns exactly as it left.
pub fn restore_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<ModuleRestoreOutcome> {
    let tx = conn.transaction()?;
    let outcome = restore_module_in_tx(&tx, module_id)?;
    tx.commit()?;
    Ok(outcome)
}

/// The module-bin restore itself, inside the caller's
/// transaction — the folder-delete undo restores binned
/// modules in the same transaction as the folder rows
/// (retire batch 5).
pub(crate) fn restore_module_in_tx(
    tx: &Connection,
    module_id: &str,
) -> rusqlite::Result<ModuleRestoreOutcome> {
    let batch_id: Option<String> = tx.query_row(
        "SELECT batch_id FROM module_trash WHERE module_id=?1",
        params![module_id],
        |r| r.get(0),
    ).optional()?;
    let batch_id = match batch_id {
        Some(batch_id) => batch_id,
        None => return Err(rusqlite::Error::InvalidParameterName("module is not in the recycle bin".into())),
    };
    let mut stmt = tx.prepare(
        "SELECT t.version_id FROM module_version_trash t
         JOIN module_versions v ON v.id=t.version_id
         WHERE t.batch_id=?1 AND v.module_id=?2
         ORDER BY v.position,v.created_ms,v.id"
    )?;
    let version_ids = stmt.query_map(params![batch_id, module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut versions = Vec::with_capacity(version_ids.len());
    for version_id in &version_ids {
        versions.push(restore_version_in_tx(tx, version_id)?);
    }
    tx.execute("DELETE FROM module_trash WHERE module_id=?1", params![module_id])?;
    let module = get_module(tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(ModuleRestoreOutcome { module, versions })
}

/// Permanently remove a module that sits in the recycle bin,
/// with everything it owns. There is no automatic expiry:
/// only this explicit operation destroys content (ruling
/// 2026-12-05 23:48). Every version row of the module is
/// removed — binned versions exactly as `purge_versions`
/// removes them, and consumed tombstone rows with them (a
/// consumed identity carries no content of its own: the merge
/// that consumed it deleted its language contents, and the
/// consumption record keeps the identity resolvable to its
/// survivor) — cascading their language groups and page
/// references; then, as the same distinct storage-layer
/// reclamation step the version purge runs, page entities the
/// removal left without any reference anywhere are collected
/// (references held by other modules' versions, binned or
/// not, still count). A module holding an active version —
/// one restored out of the bin individually while the module
/// stayed in — refuses the purge whole rather than destroying
/// live stock silently. Index history commits keep the
/// removed versions' IDs on purpose; read-time resolution
/// falls back through the unified chain.
pub fn purge_module(conn: &mut Connection, module_id: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    get_module(&tx, module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if !is_module_trashed(&tx, module_id)? {
        return Err(rusqlite::Error::InvalidParameterName("only a module in the recycle bin can be purged".into()));
    }
    let active: i64 = tx.query_row(
        "SELECT COUNT(*) FROM module_versions
         WHERE module_id=?1
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)",
        params![module_id],
        |r| r.get(0),
    )?;
    if active > 0 {
        return Err(rusqlite::Error::InvalidParameterName(
            "module has active versions; restore the module before purging it".into()
        ));
    }
    let mut stmt = tx.prepare("SELECT id FROM module_versions WHERE module_id=?1")?;
    let version_ids = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut page_ids = std::collections::HashSet::new();
    for version_id in &version_ids {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT r.page_id FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             WHERE l.version_id=?1"
        )?;
        let rows = stmt.query_map(params![version_id], |r| r.get::<_, String>(0))?;
        for page_id in rows { page_ids.insert(page_id?); }
    }
    for version_id in &version_ids {
        tx.execute("DELETE FROM module_versions WHERE id=?1", params![version_id])?;
    }
    // Storage-layer reclamation step, distinct from the
    // version removal above: collect the entities this purge
    // orphaned.
    collect_unreferenced_pages(&tx, &page_ids)?;
    tx.execute("DELETE FROM module_trash WHERE module_id=?1", params![module_id])?;
    tx.execute("DELETE FROM modules WHERE id=?1", params![module_id])?;
    tx.commit()
}

/// How [`create_modules_from_refs`] shapes its output
/// (line XT-2, gaps G1/G2): one single-page module per
/// selected reference, or one module whose version holds
/// every selected page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefsModuleMode {
    PerPage,
    Group,
}

/// One module built by [`create_modules_from_refs`]: the
/// module record plus the version that carries the built
/// content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltModule {
    pub module: Module,
    pub version: ModuleVersion,
}

/// The outcome of [`create_modules_from_refs`]: the built
/// modules in build order — the caller's selection order in
/// PerPage mode, exactly one entry in Group mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateModulesFromRefsOutcome {
    pub modules: Vec<BuiltModule>,
}

/// The outcome of [`combine_modules_into_new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombineModulesOutcome {
    pub module: Module,
    pub version: ModuleVersion,
    /// The source modules, in the caller's order. Every one
    /// of them survives the combination untouched.
    pub source_module_ids: Vec<String>,
}

/// Where one page reference stands: the entity it uses, the
/// language group it sits in, and the version and module
/// that own that group. The build-from-references operations
/// resolve every source through this one lookup before any
/// mutation happens, so a bad source fails the whole build
/// with the database untouched.
struct RefSource {
    page_id: String,
    page_title: String,
    language: String,
    version: ModuleVersion,
    module_name: String,
}

fn ref_source(conn: &Connection, reference_id: &str) -> rusqlite::Result<RefSource> {
    let (page_id, page_title, language, version_id): (String, String, String, String) = conn
        .query_row(
            "SELECT r.page_id, p.title, l.language, l.version_id
             FROM module_page_references r
             JOIN module_pages p ON p.id = r.page_id
             JOIN module_page_groups g ON g.id = r.group_id
             JOIN module_language_contents l ON l.id = g.language_content_id
             WHERE r.id = ?1",
            params![reference_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let version = get_version(conn, &version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose version is in the recycle bin".into(),
        ));
    }
    if resolve_version_id(conn, &version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose version was consumed".into(),
        ));
    }
    let module =
        get_module(conn, &version.module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(conn, &version.module_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot build from a reference whose module is in the recycle bin".into(),
        ));
    }
    Ok(RefSource {
        page_id,
        page_title,
        language,
        version,
        module_name: module.name,
    })
}

/// Create a module inside the caller's transaction, in the
/// caller's authorization group when one is named — the
/// same branching the import landing chains use for their
/// fresh modules.
fn create_module_tx(
    conn: &Connection,
    name: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<Module> {
    if group_id.trim().is_empty() {
        create_module(conn, name, "")
    } else {
        create_module_in_group(conn, name, "", group_id, folder_id)
    }
}

/// Build new modules out of existing page references
/// (line XT-2, gaps G1/G2 — the canonical landing of the
/// bottom bar's per-page-block and whole-group-block seats).
/// The references are addressed by reference ID and consumed
/// in the caller's order; every source is validated before
/// anything is created, and the whole build is one
/// transaction.
///
/// PerPage mode builds one module per reference: the module
/// is named after the page (falling back to the source
/// module's name for an untitled page), and its version
/// holds exactly one new reference to the same page entity,
/// in the group of the page's source language. Group mode
/// builds a single module whose version holds one new
/// reference per selected page, each landing in the group
/// of its own source language, in selection order within
/// the group (the canonical grouped landing; the legacy
/// byte-spliced original could only ever carry one
/// language — original feature, our landing differs).
///
/// No page entity is ever created or copied: the build is
/// references all the way down, so there is nothing to
/// deduplicate — one entity may stand in any number of
/// modules, which is the reference model's nature (the same
/// stance as `copy_version`). The byte-carrying paste path
/// keeps its own fingerprint reuse inside
/// `land_paste_fragment`.
///
/// A built version's kind follows its source (the standing
/// paste-kind ruling of 2026-12-07): a page out of a formal
/// version lands in a formal version — the fresh module's
/// first formal number, 1.0.0 — and a page out of a draft
/// lands in a draft. In Group mode the built version is
/// formal only when every source version is formal, the
/// all-or-nothing rule `combine_modules_into_new` also
/// applies. New references are born 'manual': the build is
/// a user gesture (design V2 section 5).
pub fn create_modules_from_refs(
    conn: &mut Connection,
    reference_ids: &[String],
    mode: RefsModuleMode,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<CreateModulesFromRefsOutcome> {
    if reference_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "no page references selected".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for id in reference_ids {
        if !seen.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName(
                "duplicate page reference in selection".into(),
            ));
        }
    }
    let tx = conn.transaction()?;
    let mut sources = Vec::with_capacity(reference_ids.len());
    for id in reference_ids {
        sources.push(ref_source(&tx, id)?);
    }
    let mut built: Vec<BuiltModule> = Vec::new();
    match mode {
        RefsModuleMode::PerPage => {
            for source in &sources {
                let name = if source.page_title.trim().is_empty() {
                    source.module_name.clone()
                } else {
                    source.page_title.clone()
                };
                let module = create_module_tx(&tx, &name, group_id, folder_id)?;
                let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
                append_reference_prov_tx(
                    &tx,
                    &draft.id,
                    &source.language,
                    &source.page_id,
                    "manual",
                )?;
                let version = if source.version.kind == VersionKind::Formal {
                    formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
                } else {
                    draft
                };
                built.push(BuiltModule { module, version });
            }
        }
        RefsModuleMode::Group => {
            let first = &sources[0];
            let name = if first.page_title.trim().is_empty() {
                first.module_name.clone()
            } else {
                first.page_title.clone()
            };
            let module = create_module_tx(&tx, &name, group_id, folder_id)?;
            let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
            for source in &sources {
                append_reference_prov_tx(
                    &tx,
                    &draft.id,
                    &source.language,
                    &source.page_id,
                    "manual",
                )?;
            }
            let all_formal = sources
                .iter()
                .all(|s| s.version.kind == VersionKind::Formal);
            let version = if all_formal {
                formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
            } else {
                draft
            };
            built.push(BuiltModule { module, version });
        }
    }
    tx.commit()?;
    Ok(CreateModulesFromRefsOutcome { modules: built })
}

/// The version a module's wall card presents — the seat a
/// combination reads: the latest active formal version, or,
/// for a module with no formal version yet, its last active
/// draft in version order. `None` when the module holds no
/// active version at all.
fn wall_seat_version(
    conn: &Connection,
    module_id: &str,
) -> rusqlite::Result<Option<ModuleVersion>> {
    if let Some(formal) = latest_active_formal_version(conn, module_id)? {
        return Ok(Some(formal));
    }
    let versions = list_versions(conn, module_id)?;
    Ok(versions
        .into_iter()
        .filter(|v| v.kind == VersionKind::Draft)
        .last())
}

/// Combine whole modules into one NEW module (line XT-2,
/// gap G3 — the canonical landing of the bottom bar's
/// combine-into-module seat). Each source contributes the
/// version its wall card presents (see `wall_seat_version`),
/// in the caller's order: every language group of that
/// version is replayed into the new version's group of the
/// same language, page references in group order, all
/// pointing at the same page entities. The new module is
/// named after the first source with the original's
/// "{first} and N modules combined" formula and is filed
/// where the first source lives.
///
/// The sources survive untouched. This is the exact
/// opposite of `merge_modules`, which dissolves the source
/// module into the target; the two operations must never
/// be substituted for one another. The new version is
/// formal (1.0.0) when every contributing version is
/// formal, and a draft when any of them is a draft (the
/// standing kind-follows-source ruling of 2026-12-07).
pub fn combine_modules_into_new(
    conn: &mut Connection,
    source_module_ids: &[String],
) -> rusqlite::Result<CombineModulesOutcome> {
    if source_module_ids.len() < 2 {
        return Err(rusqlite::Error::InvalidParameterName(
            "combining modules takes at least two source modules".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for id in source_module_ids {
        if !seen.insert(id.as_str()) {
            return Err(rusqlite::Error::InvalidParameterName(
                "duplicate source module in combination".into(),
            ));
        }
    }
    let tx = conn.transaction()?;
    let mut modules = Vec::with_capacity(source_module_ids.len());
    let mut seats = Vec::with_capacity(source_module_ids.len());
    for id in source_module_ids {
        let module = get_module(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if is_module_trashed(&tx, id)? {
            return Err(rusqlite::Error::InvalidParameterName(
                "cannot combine a module in the recycle bin".into(),
            ));
        }
        let seat = wall_seat_version(&tx, id)?.ok_or_else(|| {
            rusqlite::Error::InvalidParameterName(
                "a source module holds no active version to combine".into(),
            )
        })?;
        modules.push(module);
        seats.push(seat);
    }
    let first = modules[0].clone();
    let name = format!("{} 等 {} 个模块组合", first.name, modules.len());
    let module = create_module_tx(&tx, &name, &first.group_id, &first.folder_id)?;
    let draft = create_version(&tx, &module.id, VersionKind::Draft, None)?;
    for seat in &seats {
        for language in list_languages(&tx, &seat.id)? {
            for page in list_pages(&tx, &seat.id, &language.language)? {
                append_reference_prov_tx(&tx, &draft.id, &language.language, &page.id, "manual")?;
            }
        }
    }
    let all_formal = seats.iter().all(|v| v.kind == VersionKind::Formal);
    let version = if all_formal {
        formalize_version_in_tx(&tx, &draft.id, Increment::Minor)?
    } else {
        draft
    };
    tx.commit()?;
    Ok(CombineModulesOutcome {
        module,
        version,
        source_module_ids: source_module_ids.to_vec(),
    })
}

#[cfg(test)]
mod tests {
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



}

