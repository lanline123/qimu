//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

pub const SCHEMA_VERSION: i64 = 24;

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
    /// same channel as a single-page content replace), or —
    /// when the paired entity was also claimed by a kept or
    /// divergently changed slide in the same deck, or is
    /// referenced by a formal version — forked onto a new
    /// entity with only this reference repointed (line A2).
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
    /// Identities and kinds never change; only ownership does
    /// (a colliding formal number renumbers, ruling 2026-12-20).
    pub transferred_version_ids: Vec<String>,
    /// Index branch heads that received a re-anchor commit.
    pub reanchored_branch_count: usize,
}

/// Stable reasons returned by the explicit merge review.
pub const SIMPLE_BIND_BLOCK_SOURCE_FORMAL_NOT_UNIQUE: &str = "source_formal_not_unique";
/// The target module has no in-use version to anchor the bind.
pub const SIMPLE_BIND_BLOCK_TARGET_NO_IN_USE: &str = "target_has_no_in_use_version";
/// The anchor version already carries a page group in one of
/// the source formal version's languages.
pub const SIMPLE_BIND_BLOCK_LANGUAGE_OVERLAP: &str = "language_overlap";

/// The merge review offers language binding when the source's one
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
    pub reanchored_branch_count: usize,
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

/// One index sitting in the recycle bin (user ruling
/// 2026-12-21): the index's own card fields exactly as
/// `ModuleIndex` carries them, plus when it was binned.
/// The bin listing (`list_trashed_indexes`) is a separate
/// face from `list_indexes`, exactly as the module bin is
/// from `list_modules`; restoring drops the bin row and
/// the index reappears with history and pin board intact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashedModuleIndex {
    pub id: String,
    pub name: String,
    pub group_id: String,
    pub folder_id: String,
    pub note: String,
    pub created_ms: i64,
    pub seat: i64,
    pub trashed_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMoveRequest {
    pub source: String,
    pub source_branch: String,
    pub target: String,
    pub target_branch: String,
    pub source_before: Vec<ModuleIndexEntry>,
    pub target_before: Vec<ModuleIndexEntry>,
    pub positions: Vec<usize>,
    pub at: usize,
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
