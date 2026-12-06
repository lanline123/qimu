//! Storage layer: SQLite metadata + content-hash file store, in one
//! portable data directory (spec §8: backup = copy the directory).
//!
//! Visibility rule (spec §7): a non-admin user only ever sees content whose
//! group they hold at least one capability on; everything else does not
//! exist as far as queries are concerned.

use crate::auth::{hash_password, new_id, new_share_code, new_token, now_ms, verify_password};
use crate::model::{EntryPolicy, IndexEntry};
use crate::pptx::Package;
use crate::semver::SemVer;
use crate::text::{slide_desc, slide_full_text, slide_title};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub type SResult<T> = Result<T, String>;

/// The six sidebar folder trees (sidebar isolation, user ruling
/// 2026-11-24; the products tree joined the shared table under
/// the left-sidebar convergence, user ruling 2026-12-05). A root
/// folder's scope must be one of these; anything else is refused
/// instead of minting a folder that no sidebar lists (audit
/// round-2 N4).
pub const FOLDER_SCOPES: [&str; 6] = [
    "showroom",
    "library",
    "inbox",
    "content",
    "index",
    "products",
];

pub(crate) fn validate_folder_scope(scope: &str) -> SResult<String> {
    if FOLDER_SCOPES.contains(&scope) {
        Ok(scope.to_string())
    } else {
        Err(format!("未知的文件夹作用域：{scope}"))
    }
}

/// Attachment filenames are display names that clients save back
/// to disk on download (audit L7): keep only the final path
/// component, drop control characters, and never let the stored
/// name be empty or a traversal spelling.
pub(crate) fn sanitize_attachment_filename(name: &str) -> String {
    let base = name
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let trimmed = base.trim().trim_start_matches('.');
    let mut out: String = trimmed.chars().take(200).collect();
    if out.is_empty() {
        out = "未命名附件".to_string();
    }
    out
}

/// The generic wording a SQLite busy/locked failure carries
/// (multi-open §4.1): `db_err` keeps contention distinct from
/// every other database failure. It names no table, column or
/// constraint — the F-N8 rule below still holds — but the
/// client's dispatch throat matches on it to retry with backoff
/// when two windows write one library at once and the loser's
/// wait outlasts even the 30s busy timeout.
pub const DB_BUSY_MESSAGE: &str = "数据库忙，请稍后重试";

pub(crate) fn db_err(e: rusqlite::Error) -> String {
    // Audit2 F-N8: rusqlite's raw messages name tables, columns and
    // constraints — schema internals that API responses used to carry
    // verbatim to any connected client. Callers get a generic
    // database-error message; the original text stays available in
    // the process log (stderr) for diagnosis.
    eprintln!("[qimu] db error: {e}");
    let text = e.to_string();
    if text.contains("database is locked") || text.contains("database table is locked") {
        return DB_BUSY_MESSAGE.to_string();
    }
    "数据库操作失败".to_string()
}

pub(crate) fn parse_increment(value: &str) -> SResult<crate::semver::Increment> {
    match value {
        "major" => Ok(crate::semver::Increment::Major),
        "minor" => Ok(crate::semver::Increment::Minor),
        "patch" => Ok(crate::semver::Increment::Patch),
        _ => Err("未知的发布版本类型".into()),
    }
}

/// A real Argon2 hash of a throwaway password, computed once per
/// process, so `login_with_ip` can spend the same verification
/// cost on unknown usernames as on wrong passwords (audit M7
/// timing equalization).
pub(crate) fn dummy_hash() -> &'static str {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_password("qimu-timing-equalizer")
            .unwrap_or_else(|_| "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string())
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRec {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub dept_id: Option<String>,
    pub role: String, // super | dept_admin | member
    pub disabled: bool,
    /// First-login forced password change (audit round-2 H6):
    /// set on the seeded super admin when its password came from
    /// the built-in default. While set, the server refuses every
    /// named endpoint except password change, logout and `me`
    /// (see qimu-server's auth gate). Defaults to false so rows
    /// and payloads from before the flag existed read cleanly.
    #[serde(default)]
    pub must_change_password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeptRec {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderRec {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort: i64,
    /// The folder's designated main index (主索引 = repo + main branch),
    /// spec §3.10. Points at an index whose home folder is this folder.
    #[serde(default)]
    pub main_index_id: Option<String>,
    /// Sidebar scope: which surface's folder tree this folder
    /// belongs to (showroom | library | inbox | content | index).
    /// Sidebar trees are isolated per surface (user ruling
    /// 2026-11-24): a folder is listed, created under, moved and
    /// renumbered only inside its own scope. Empty in rows from
    /// before scoping; Store::open assigns those a scope from
    /// homing evidence (see backfill_folder_scopes).
    #[serde(default)]
    pub scope: String,
    /// Sidebar folder color (user ruling 2026-11-24): a "#RRGGBB"
    /// hex string from the client's preset palette, or None for
    /// the default icon tint. The client dyes the folder's icon
    /// with it; the folder name keeps its normal color.
    #[serde(default)]
    pub color: Option<String>,
    /// The folder's free-text note （备注）: shown in small type
    /// beside the folder name on the content page's folder-flow
    /// view (user ruling 2026-11-24) and edited there in place.
    /// Empty when the folder carries no note.
    #[serde(default)]
    pub note: String,
    /// Where this folder row was born: "" for a folder created in
    /// this library, "server" for one pulled down from a server
    /// through the folder sync (user ruling 2026-11-25). A synced
    /// folder is a local copy from the moment it lands: it keeps
    /// the server's id (a folder's identity is its id — the name
    /// is just a detail on the id card and may repeat), it can be
    /// renamed and deleted locally without touching the server,
    /// and it survives disconnects and server-side deletions.
    /// The sidebar marks "server" rows with a small globe badge.
    #[serde(default)]
    pub origin: String,
    /// The department this folder belongs to, in the relay
    /// model: folder deletion on the server face is scoped by
    /// this stamp — a dept_admin reaches only folders stamped
    /// inside their own department subtree (see
    /// `Store::actor_can_delete_folder`). None is an
    /// organisation-level folder: only a super may delete it.
    /// Children inherit their parent's stamp at creation;
    /// the server face stamps a dept_admin's unstamped
    /// creations with the creator's department. Local
    /// libraries never stamp (there are no departments
    /// there), so the column simply stays NULL. Defaults so
    /// payloads from before the stamp existed read cleanly.
    #[serde(default)]
    pub dept_id: Option<String>,
}

/// How `Store::delete_folder` treats a folder's contents (user
/// ruling 2026-11-24: deleting a folder always offers the user
/// this exact choice).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FolderDeleteMode {
    /// Delete only the folder row: child folders, content units
    /// and indexes homed in it are lifted to the folder's parent
    /// (contents of a root folder land at the root — folder-less,
    /// which the index page shows as 未分类).
    Lift,
    /// Delete the folder and its whole subtree: every content
    /// unit, index and showroom item homed in the subtree goes
    /// behind the trash overlay, then the folder rows are removed.
    Trash,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupRec {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrantRec {
    pub id: String,
    pub group_id: String,
    pub subject_type: String, // dept | user
    pub subject_id: String,
    pub capability: String, // view | use | publish | manage
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitRec {
    pub id: String,
    pub name: String,
    pub folder_id: Option<String>,
    pub group_id: String,
    pub maintainer: String,
    pub lead_lang: String,
    pub description: String,
    pub current_revision: i64,
    pub created_ms: i64,
    /// Wall order within the unit's home folder — the folders'
    /// `sort` caliber applied to units (card drag-and-drop,
    /// user ruling 2026-11-25): `list_units` orders by it and
    /// `move_units` renumbers it over the whole library, so a
    /// folder's cards keep exactly the order the wall shows.
    /// Rows from before the column existed all carry 0 and fall
    /// back to the historical name order until the first move.
    #[serde(default)]
    pub sort: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenditionRec {
    pub id: String,
    pub unit_id: String,
    pub form: String,
    pub lang: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageInfo {
    /// Page entity id: the page's stable identity, shared by every
    /// version whose reference sequence includes this page. Derived
    /// from the content fingerprint (see `page_id_for_fp`), so the
    /// same page content is the same entity in every version, block
    /// and store — inserting or deleting sibling pages never shifts
    /// it. Empty in version rows written before page entity-ization;
    /// Store::open's migration fills those in.
    #[serde(default)]
    pub id: String,
    pub fp: String,
    pub title: String,
    /// The page's one-line content summary (the prototype's
    /// per-page `d`): the first visible-text paragraph after
    /// the title, extracted at import / version creation (see
    /// `crate::text::slide_desc`). Empty when the page carries
    /// no body text — and on every row written before this
    /// field existed (serde default), which the UI presents
    /// as the prototype's empty state rather than a stand-in.
    #[serde(default)]
    pub desc: String,
}

/// The page entity id for a content fingerprint. Pages are content,
/// so identity derives from content: `pg_` + the fingerprint's
/// first 32 hex chars (128 bits of the SHA-256 the fingerprint
/// already is). The prefix keeps page ids unmistakably distinct
/// from legacy numeric excerpt tokens and from other id families.
pub fn page_id_for_fp(fp: &str) -> String {
    let take = fp.len().min(32);
    format!("pg_{}", &fp[..take])
}

/// The phase-3 suspected-duplicate signal for one page
/// (design §6): SHA-256 over the slide's normalized visible
/// text — alphanumeric characters only, case folded — so two
/// saves of the same page whose bytes drifted (attribute
/// order, revision marks) still produce the same text
/// fingerprint while any wording change produces another.
/// Empty when the package yields no text at all: such pages
/// never take part in suspected pairing. This is a hint
/// signal only, never an identity (identities are the exact
/// content fingerprint's business).
pub fn page_text_fp(single: &[u8]) -> String {
    let Ok(pkg) = Package::load(single) else {
        return String::new();
    };
    let Ok(slides) = crate::pptx::slides(&pkg) else {
        return String::new();
    };
    let Some(first) = slides.first() else {
        return String::new();
    };
    let Ok(xml) = pkg.get_text(&first.part) else {
        return String::new();
    };
    let text = crate::text::slide_full_text(&xml);
    let normalized: String = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if normalized.is_empty() {
        return String::new();
    }
    let mut h = Sha256::new();
    h.update(normalized.as_bytes());
    format!("{:x}", h.finalize())
}

/// The loose content fingerprint of one page (fingerprint
/// dedup, suspected-duplicate signals): the canonical-XML
/// fingerprint of the slide and everything it references
/// (see `pptx::page_loose_fingerprint`), so serialization
/// drift from a re-save — attribute order, rsid revision
/// marks, re-indentation — washes out while real content
/// changes (wording, geometry, media) still separate pages.
/// Where the text fingerprint only sees extractable wording,
/// this one also sees the media: the walk hashes every
/// referenced part's content. A hint signal only, never an
/// identity. Empty when the package yields no parseable
/// slide: such pages never take part in loose pairing.
pub fn page_loose_fp(single: &[u8]) -> String {
    let Ok(pkg) = Package::load(single) else {
        return String::new();
    };
    let Ok(slides) = crate::pptx::slides(&pkg) else {
        return String::new();
    };
    let Some(first) = slides.first() else {
        return String::new();
    };
    crate::pptx::page_loose_fingerprint(&pkg, &first.part)
}

/// Hamming distance between two thumbnail perceptual hashes
/// (16-hex dHash-64 strings, produced by the render layer
/// when a page's thumbnail is rendered — the one suspected
/// signal that sees pages with no extractable text and
/// re-encoded media). None when either side is not a
/// well-formed hash: an unknown hash never pairs.
pub fn phash_distance(a: &str, b: &str) -> Option<u32> {
    if a.len() != 16 || b.len() != 16 {
        return None;
    }
    let (Ok(x), Ok(y)) = (u64::from_str_radix(a, 16), u64::from_str_radix(b, 16)) else {
        return None;
    };
    Some((x ^ y).count_ones())
}

/// One page entity: a single slide as an independently stored,
/// independently referenceable unit of content. The entity's bytes
/// are a single-page PPTX package in the file store (`hash`); the
/// first package registered for a fingerprint is canonical — later
/// packages with the same fingerprint are the same page by the
/// system's own change-detection definition (page_fingerprint) and
/// do not replace it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRec {
    pub id: String,
    pub fp: String,
    pub hash: String,
    pub title: String,
    /// The page's one-line content summary as first registered
    /// (see PageInfo::desc). First registration is canonical,
    /// so a stock page keeps the empty desc it was born with.
    pub desc: String,
}

/// One historical variant of a page entity (fingerprint dedup
/// phase 2, design §5.2): when two page entities are merged by
/// hand, the loser is not deleted — its record moves here under
/// the winner's id, viewable in the page detail and restorable
/// as an independent page (Store::undo_page_merge). `loser_id`
/// is the merged-away page's entity id, re-derived from `fp`
/// (page ids derive from fingerprints, so it is never stored).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageVariantRec {
    pub id: String,
    /// The surviving page entity this variant hangs under.
    pub page_id: String,
    /// The merged-away page's entity id (derived from `fp`).
    pub loser_id: String,
    pub fp: String,
    pub hash: String,
    pub title: String,
    pub desc: String,
    /// Where the loser lived when it was merged (its first
    /// containing unit's name), snapshotted at merge time.
    pub origin: String,
    /// When the merge happened (ms).
    pub created_ms: i64,
}

/// One side of the page-merge confirmation (design §5.5): the
/// page entity plus everything the dialog shows about it —
/// when it was first registered, how many version slots
/// reference it, which units contain it, and where its
/// thumbnail comes from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageMergeSide {
    #[serde(flatten)]
    pub page: PageRec,
    /// First-registration time (ms); 0 on rows registered
    /// before the column existed (presented as unknown).
    pub created_ms: i64,
    /// Version slots whose reference sequence includes this
    /// page (the merge dialog's "referenced in N places").
    pub ref_count: i64,
    /// Names of units containing this page, first few.
    pub containers: Vec<String>,
    /// A version + slot whose resolved package is this page,
    /// for thumbnail rendering; empty when unreferenced.
    pub thumb_version_id: String,
    pub thumb_pos: i64,
    /// The single-page wrapper unit presenting this page, if
    /// one exists (the page wall's own presentation of it).
    pub unit_id: Option<String>,
    pub unit_name: String,
}

/// The merge confirmation's data (design §5.5): both sides,
/// the recommended winner (more references wins; ties go to
/// the earlier-registered page), and the live-showroom pin
/// guard's verdict — the title of a live showroom whose
/// pinned version references either page, when blocked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageMergePreview {
    pub a: PageMergeSide,
    pub b: PageMergeSide,
    pub default_winner: String,
    pub pinned_by: Option<String>,
}

/// One page of a suspected near-duplicate pair (phase 3,
/// design §6), shaped for the pair list: identity, label and
/// thumbnail source, plus its single-page wrapper unit when
/// it has one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageBrief {
    pub page_id: String,
    pub title: String,
    pub desc: String,
    pub thumb_version_id: String,
    pub thumb_pos: i64,
    pub unit_id: Option<String>,
    pub unit_name: String,
}

/// One version slot referencing a page entity: the row
/// shape of Store::page_ref_slots' scan (merge surface
/// bookkeeping — reference counts, containers, thumbnails).
#[derive(Debug, Clone)]
pub struct PageRefSlot {
    pub version_id: String,
    pub page_count: i64,
    pub first_pos: usize,
    pub occurrences: i64,
    pub unit_id: String,
    pub unit_name: String,
    pub unit_group_id: String,
}

/// Which jump family a duplicate-page container belongs to
/// (paste dedup, user rulings 2026-12-02). `A`: the slot sits
/// in its line's in-use version, so the message jump lands on
/// the #30 wall and activates the unit's card. `B`: the slot
/// sits in a version that is not in use (an older numbered
/// version, a numbered draft, or the working draft), so the
/// jump lands on #31 and activates that version card — the
/// working card when the slot is the working draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageDupClass {
    A,
    B,
}

/// One live container of a page entity, classified for the
/// paste-dedup guard and its message jump: the public,
/// widened face of the `page_ref_slots` scan, produced only
/// by `Store::page_containers` (the one shared classifier —
/// the paste check and the message click both read their
/// target from it). Containers behind the trash overlay (a
/// trashed unit, or a trashed version of a live unit) never
/// appear here: a page referenced only from the trash has no
/// containers and counts as not in the library (user ruling
/// 2026-12-02).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageContainer {
    pub unit_id: String,
    pub unit_name: String,
    /// The unit's home folder — the wall folder context an
    /// A-class jump must restore. `None` is uncategorized.
    pub unit_folder_id: Option<String>,
    pub unit_group_id: String,
    pub rendition_id: String,
    pub rendition_lang: String,
    pub version_id: String,
    /// normal | recalled | draft | working | rejected.
    pub version_status: String,
    /// The version's display number; '' for the working draft.
    pub version_semver: String,
    pub version_created_ms: i64,
    pub page_count: i64,
    /// First position of the page in the version's sequence.
    pub first_pos: usize,
    pub occurrences: i64,
    /// The slot's version is its (unit, rendition) line's
    /// in-use version (`version_use_sel` when set, else the
    /// line's latest version).
    pub is_use_version: bool,
    /// The slot's version is its line's unnumbered working
    /// draft — a jump to it activates the #31 working card.
    pub is_working: bool,
    pub class: PageDupClass,
}

/// A suspected same-page-different-version pair (phase 3):
/// different content fingerprints, the same slide aspect
/// ratio, and at least one shared loose signal — the same
/// normalized text fingerprint, the same loose (canonical
/// content) fingerprint, or thumbnail perceptual hashes
/// within a few bits. A hint only — the pair becomes one
/// page only through the manual merge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuspectedPair {
    pub a: PageBrief,
    pub b: PageBrief,
}

/// The standing home of a page the library already held
/// when an import arrived (import index pinning, user
/// rulings 2026-12-03): the version — in the block the page
/// already lives in — that contains this page, resolved at
/// open time against the pre-import library (single-page
/// wrapper versions first, then the earliest created
/// containing version; blocks deleted or in the trash do
/// not count). The import's auto-built index pins THIS
/// version for the page instead of the import's own fresh
/// wrapper, so the entry survives the wrapper later being
/// deleted or merged away as a duplicate; a language
/// re-check upgrade lands on this version too, so the
/// index and the page wall never read the same page at two
/// languages. Resolved once and carried on the open's page
/// records: re-deriving it after the fact could name a
/// version this very import created.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PageHome {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub semver: String,
    pub page_count: i64,
}

/// One item of a whole-index / whole-showroom language
/// switch resolution (langswitch line A, user ruling
/// 2026-12-03): an entry's page set, named by the version
/// the entry currently resolves or is pinned to. `pages`
/// carries the entry's page entity ids in view order when
/// the entry excerpts a subset of the version (the caller
/// resolves excerpt tokens to page ids first, via
/// `excerpt_positions`); None means the version's full page
/// list, in version order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LangSwitchItem {
    pub version_id: String,
    #[serde(default)]
    pub pages: Option<Vec<String>>,
    /// Whether the entry this item speaks for follows
    /// the latest version (pin-by-number model, user
    /// ruling 2026-12-05 13:51): a follow-latest entry
    /// presents, in any language, THAT language's own
    /// newest numbered version of the module — bindings
    /// neither grant nor gate it, and the counterpart
    /// walk below never runs for such an item. Callers
    /// that hold the entry set it; absent / false keeps
    /// the pinned caliber: the fed version is the
    /// anchor and only its binding set speaks.
    #[serde(default)]
    pub follow_latest: bool,
}

/// One source page's fate in a language switch: the
/// counterpart page entity the page's bindings name for
/// the target language (empty when the page has none),
/// the counterpart's slot in the landing version (the
/// entry's shared home when the entry switched; the
/// counterpart's own home version in the informative
/// non-switched states; -1 when it has no published home),
/// and whether the page carries an explicit
/// missing-translation mark for the target language (a
/// kind = "missing" binding row) as opposed to simply
/// never having been bound. A pair can also be satisfied
/// by the version-history backtrack (line A2, user ruling
/// 2026-12-03 14:41): the page itself carries no binding
/// into the target language, but an earlier state of the
/// same slot / page lineage was bound, and that state's
/// counterpart stands in — `backtracked` says so and
/// `via_page_id` names the ancestor page entity whose
/// binding was used (both inert on a direct hit). Whether
/// a face presents a backtracked pair differently (e.g.
/// as "the counterpart of an older version") is the
/// face's call; the resolution downstream is identical.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LangSwitchPair {
    pub from_page_id: String,
    #[serde(default)]
    pub to_page_id: String,
    pub to_slot: i64,
    pub marked_missing: bool,
    #[serde(default)]
    pub backtracked: bool,
    #[serde(default)]
    pub via_page_id: String,
}

/// One item's switch verdict. `state`:
/// * "bound" — every page resolved and all counterpart
///   pages cohabit one published home version: `entry`
///   carries the switched entry (Locked on the home
///   version, excerpt = the counterpart page ids in
///   source order) and `home` that version.
/// * "missing" — the entry cannot switch as a whole: it
///   stays in its own language, in place (plan A's
///   standing disposition). `missing_pages` names the
///   source pages with no usable counterpart (never
///   bound, or bound to a page with no published home);
///   `scattered` is true instead when every page HAS a
///   counterpart but they do not cohabit one version.
/// * "kept" — the target is the entry's own language (or
///   no target was named): nothing to switch; `home` is
///   the source version itself and the pairs are the
///   identity mapping.
/// * "unavailable" — the source version is not in this
///   library at all (an organization showroom's pages):
///   the local face cannot resolve it, honestly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LangSwitchEntryResult {
    pub state: String,
    #[serde(default)]
    pub entry: Option<crate::model::IndexEntry>,
    #[serde(default)]
    pub home: Option<PageHome>,
    pub pairs: Vec<LangSwitchPair>,
    pub missing_pages: Vec<String>,
    pub scattered: bool,
}

/// The batch outcome of `Store::lang_switch_resolve`:
/// one result per input item, in input order, plus the
/// languages this item set can switch between — every
/// item's own language and every language any of its
/// pages is actually bound into (a language some page is
/// merely MARKED missing in does not count: it has no
/// counterpart to show). Discovery order; the caller
/// sorts by the global language priority.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LangSwitchOutcome {
    pub lang: String,
    pub entries: Vec<LangSwitchEntryResult>,
    pub available_langs: Vec<String>,
}

/// One page of a deck whose import is still splitting (lazy
/// import, user ruling 2026-11-25): the wrapper unit presenting
/// the page from the moment the deck was opened, and whether the
/// background split has turned the page into a registered entity
/// yet (`split`) or the wrapper vanished mid-split (`gone` — the
/// page is then skipped by grouping and counts as resolved for
/// progress).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingPage {
    pub index: usize,
    pub fp: String,
    pub title: String,
    /// The page's one-line summary (PageInfo::desc), extracted
    /// in the open pass; serde-defaulted so pending rows written
    /// before this field existed still parse (desc stays empty).
    #[serde(default)]
    pub desc: String,
    pub text: String,
    pub script: String,
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub semver: String,
    pub split: bool,
    pub gone: bool,
    /// The page entity was NEWLY registered by this record's
    /// open (import language auto-detection, user ruling
    /// 2026-12-02). Serde-defaulted so pending rows written
    /// before this field existed still parse (fresh reads
    /// false: no detection, the standing behavior).
    #[serde(default)]
    pub fresh: bool,
    /// The language mark THIS record's open applied to the
    /// page, when it applied one (import language
    /// auto-detection, user rulings 2026-12-02 + 2026-12-03):
    /// a fresh page's detection verdict, or a known page's
    /// re-check upgrade — the page still stood at the
    /// default language and detection confidently named a
    /// configured foreign one. Stored on the record rather
    /// than re-derived at fold time: an upgrade is not
    /// re-derivable after the fact, because landing it
    /// restamps the very wrapper whose standing the
    /// re-check gate read. Serde-defaulted: rows written
    /// before this field existed read None, and the fold
    /// falls back to the fresh-page re-derivation.
    #[serde(default)]
    pub detected_lang: Option<String>,
    /// The page's standing home, resolved at open when the
    /// library already held the page (see `PageHome`): the
    /// auto-built index pins it for this page, and a
    /// re-check upgrade restamps it alongside the wrapper.
    /// Serde-defaulted: rows written before this field
    /// existed read None and pin the wrapper, the standing
    /// behavior before this ruling.
    #[serde(default)]
    pub home: Option<PageHome>,
}

/// A deck that has been opened but not fully split (lazy import):
/// the whole deck file sits in the file store under `deck_hash`
/// as the pages' backing, and this row is the split's durable
/// state — it survives restarts, so an interrupted split resumes
/// where it stopped. The row is deleted when the split completes
/// (`state` only ever reads "splitting" or "failed" on disk).
/// `verified` records the deck-level half of the §3.1 gate (the
/// split–reassemble equivalence over all pages), run when the
/// last page splits; the per-page half runs inside each page's
/// split. `grouped` holds the positions (in the effective block
/// spec list) whose blocks have already been folded.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingImportRec {
    pub id: String,
    pub filename: String,
    pub stem: String,
    pub deck_hash: String,
    pub folder_id: Option<String>,
    /// The INDEX folder the completed import's auto-built
    /// index lands in (drag-and-drop import, user ruling
    /// 2026-12-02): recorded at lazy_open from the drop's
    /// index-side landing, so the split's completion files
    /// the index there instead of 未分类. The content side
    /// keeps using `folder_id` above — the two scopes never
    /// share a folder. Backed by its own pending_imports
    /// column (the row mapping in store_pages.rs); NULL on
    /// every record written before the column existed, and
    /// on every non-drop import.
    #[serde(default)]
    pub index_folder_id: Option<String>,
    /// The per-page plan (paste / drop gesture on the page
    /// wall, user ruling 2026-12-02): every page of this
    /// import becomes its own one-page block — no section
    /// folding at grouping, and no same-home wrapper
    /// adoption at open. Recorded at lazy_open from the
    /// gesture's entry point; the import button never sets
    /// it, so its decks keep the standing section / adoption
    /// behavior. Backed by its own pending_imports column
    /// (the row mapping in store_pages.rs); false on every
    /// record written before the column existed.
    #[serde(default)]
    pub per_page: bool,
    pub group_id: String,
    pub author: String,
    pub slide_count: usize,
    pub sections: Option<Vec<crate::pptx::SectionSpan>>,
    pub pages: Vec<PendingPage>,
    pub blocks: Option<Vec<crate::import::ImportBlockSpec>>,
    /// The deck-level import language (user ruling 2026-12-01:
    /// the import button's right-click「导入为{语言}」), recorded
    /// at lazy_open so the split's folds land on the same
    /// language the wrappers were opened with. Absent on every
    /// record written before the field existed, and on every
    /// default (single-click) import.
    #[serde(default)]
    pub lang: Option<String>,
    pub grouped: Vec<usize>,
    pub verified: Option<bool>,
    pub state: String,
    pub error: String,
    pub created_ms: i64,
    /// The index the completed import built for its deck
    /// (fingerprint dedup phase 1): written the moment the
    /// index exists, so a repeated open / resumed split never
    /// builds a second one.
    pub index_id: Option<String>,
    /// The split lease (multi-open line 2/3): which client
    /// instance is working this record — its process id and
    /// per-process boot token — and when it last claimed or
    /// heartbeated, in ms. Zero / empty = unleased (every row
    /// written before the lease existed). Written ONLY by the
    /// lease statements in store_pages.rs; the ordinary state
    /// rewrite (`update_pending_import`) never touches them,
    /// so a worker's read–modify–write of the split state
    /// cannot clobber a fresher lease.
    #[serde(default)]
    pub lease_pid: i64,
    #[serde(default)]
    pub lease_boot: String,
    #[serde(default)]
    pub lease_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionRec {
    pub id: String,
    pub rendition_id: String,
    pub semver: String,
    pub basis_revision: i64,
    pub author: String,
    pub note: String,
    pub created_ms: i64,
    pub fragment_hash: String,
    pub page_count: i64,
    pub pages: Vec<PageInfo>,
    /// normal | recalled | draft | working | rejected. `working`
    /// is the publish-governance UNNUMBERED draft (user ruling
    /// 2026-11-25): semver '' with major/minor/patch = -1, at most
    /// one per rendition, converted in place to a numbered normal
    /// version when published or insert-numbered. `rejected` is
    /// the governance not-passed state; its reason rides the
    /// pub_* fields below.
    pub status: String,
    /// Per-page speaker scripts (讲稿), aligned with `pages`. Imported
    /// from the fragment's notes; editable without bumping the version.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// Position in the rendition's version line when the user
    /// has arranged the line by dragging history cards (display
    /// order only — resolution never reads it). None while the
    /// line has never been arranged.
    #[serde(default)]
    pub line_pos: Option<i64>,
    /// Not-passed (未通过) record for status = "rejected": the
    /// reason, who rejected, and when (ms). Empty/0 otherwise.
    #[serde(default)]
    pub pub_reason: String,
    #[serde(default)]
    pub pub_by: String,
    #[serde(default)]
    pub pub_at: i64,
    /// The version's own language (per-version language
    /// model, user ruling 2026-12-03): the language truth
    /// lives on the version row — every derivation reads
    /// this field. The rendition's `lang` survives only as
    /// the birth default a brand-new version is stamped
    /// with and the fallback for an empty stamp. Stamped at
    /// birth (a derived version inherits its source's lang,
    /// a brand-new one its rendition's) and backfilled from
    /// the rendition at `Store::open` for stock rows, so a
    /// persisted empty value is transient, never semantic.
    #[serde(default)]
    pub lang: String,
}

/// One row of the `edit_locks` table (page edit lock,
/// phase 1 — design ~/workspace/qimu-pagelock/DESIGN.md
/// §5.2): the cross-instance occupation of one version
/// working surface. `lock_key` is `ver:{version_id}` for
/// draft-shaped surfaces and `work:{rendition_id}` for a
/// published version (whose contested surface is the
/// rendition's one working-draft slot); the entry page is
/// registration information only — the lock's force is the
/// version, because the editor's save lands whole-version
/// bytes. The holder identity is the (pid, boot) pair the
/// split lease uses: a restarted process mints a fresh
/// boot token, so a dead instance's lock is never mistaken
/// for its successor's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditLockRec {
    pub lock_key: String,
    /// The version the holder opened (for a `work:` key,
    /// the published base version).
    pub version_id: String,
    pub unit_id: String,
    pub rendition_id: String,
    /// The page slot the holder entered through (-1 when
    /// unknown) and that slot's page entity id.
    pub entry_slot: i64,
    pub entry_page_id: String,
    pub holder_pid: i64,
    pub holder_boot: String,
    /// First claim time (a self-refresh never moves it).
    pub started_ms: i64,
    /// Most recent claim / heartbeat time.
    pub beat_ms: i64,
}

/// One entry of the renumber ledger (`version_renumbers`):
/// every governance renumber — a super admin's manual renumber,
/// a 定号插入 and each cascade shift it causes — leaves one of
/// these, so a version's number history is auditable even
/// though its identity (the row id) never changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenumberRec {
    pub id: String,
    pub version_id: String,
    pub from_semver: String,
    pub to_semver: String,
    pub reason: String,
    pub by: String,
    pub at_ms: i64,
}

/// One explicit history language mount (`version_lang_mounts`):
/// the state a user cycled a history card's language chip to.
/// Absence of a row means the state is derived at render time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LangMountRec {
    pub unit_id: String,
    pub version_id: String,
    pub lang: String,
    pub state: String, // synced | stale | missing
}

/// One version review mark (`version_review_marks`, user
/// ruling 2026-12-04): ONE flag per version with two source
/// wordings — `machine` for a version born from AI
/// translation (shown as 「机翻」), `manual` for a mark a
/// human put on it (shown as 「需复核」). A pure reminder
/// bit: it gates no publish, no export, no action anywhere.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewMarkRec {
    pub version_id: String,
    pub source: String, // machine | manual
    pub marked_ms: i64,
}

/// Display name of a language for the header status badges.
/// Language-code normalization for language values that may
/// have been entered as display names （中文/英语/…） — the same
/// table import.rs keeps privately and store_units.rs mirrors
/// inline for the configured list; this shared copy serves
/// the page-binding attribution writes and backfill. An
/// already-code value passes through untouched (trimmed).
pub(crate) fn lang_code_of(raw: &str) -> String {
    match raw.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn badge_lang_name(code: &str) -> String {
    match code {
        "en" => "英语".to_string(),
        "ja" => "日语".to_string(),
        "zh" => "中文".to_string(),
        "ko" => "韩语".to_string(),
        other => other.to_uppercase(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexRec {
    pub id: String,
    pub name: String,
    pub folder_id: Option<String>,
    pub group_id: String,
    pub maintainer: String,
    pub lifecycle: String, // active | history | void
    pub scope: String,     // company | parent_org | dept_sub | dept | private
    pub created_ms: i64,
    /// Free-text note （备注）, edited in place in the index
    /// detail page's backbar (user ruling 2026-11-27: the index
    /// name and note are both double-click editable there, the
    /// same treatment folders got for the content page flow).
    pub note: String,
    /// The index's manual seat inside its home folder group
    /// (index overview drag reorder, user ruling 2026-12-02):
    /// the overview sorts a folder partition main-index first,
    /// then by seat, then by list order — 0 is "unseated" and
    /// sinks to the partition's end in list order, so a
    /// library that has never been reordered (every seat 0)
    /// displays exactly as before. Seats are per-group:
    /// `reseat_indexes` renumbers only the dragged batch's
    /// group, and a rehome clears the seat (the index joins
    /// its new group unseated, at its end).
    pub seat: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MergeAutoChange {
    /// Entry key: "{unit_id}:{rendition_id}#{occurrence}".
    pub key: String,
    pub unit_id: String,
    pub rendition_id: String,
    /// `"theirs"` (source branch change auto-merged into target),
    /// `"ours"` (target branch change kept), or
    /// `"both"` (both sides converged to the same change).
    pub side: String,
    /// `"added"` | `"updated"` | `"removed"`
    pub kind: String,
    pub base: Option<IndexEntry>,
    pub ours: Option<IndexEntry>,
    pub theirs: Option<IndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MergeResolution {
    /// `"ours"` or `"theirs"`
    Side(String),
    /// Manual selection of form (`rendition_id`) and version policy.
    Entry(IndexEntry),
}

#[derive(Debug, Clone, Serialize)]
pub struct MergeConflict {
    /// Entry key: "{unit_id}:{rendition_id}#{occurrence}".
    pub key: String,
    pub unit_id: String,
    pub rendition_id: String,
    pub base: Option<IndexEntry>,
    pub ours: Option<IndexEntry>,
    pub theirs: Option<IndexEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MergePreview {
    pub base_commit: Option<String>,
    pub from_head: String,
    pub into_head: String,
    pub clean: bool,
    /// Auto-merged entries (conflicts excluded until adjudicated).
    pub merged: Vec<IndexEntry>,
    pub auto_changes: Vec<MergeAutoChange>,
    pub conflicts: Vec<MergeConflict>,
    pub unit_names: std::collections::HashMap<String, String>,
    pub rendition_labels: std::collections::HashMap<String, String>,
}

/// In-memory commit overlay used by the batch merge preview: virtual
/// commit id -> its parents / its entries. A serial merge queue's
/// intermediate states are commits that will never exist until the
/// queue is executed, but the next step still has to trace them to
/// find a true common base. Nothing here is ever persisted.
#[derive(Default)]
struct SimGraph {
    parents: std::collections::HashMap<String, Vec<String>>,
    entries: std::collections::HashMap<String, Vec<IndexEntry>>,
}

/// One branch in a merge queue that was not merged, with the reason
/// (already merged, same head as the target, queue stopped earlier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeBatchSkip {
    pub branch: String,
    pub reason: String,
}

/// One step of a serial merge queue. `into_head` is the target head
/// this step merged into: the real target head for the first step, the
/// previous step's simulated commit afterwards.
#[derive(Debug, Clone, Serialize)]
pub struct MergeBatchStep {
    pub from_branch: String,
    pub from_head: String,
    pub into_head: String,
    pub base_commit: Option<String>,
    pub clean: bool,
    /// The target branch's entries after this step (conflict entries
    /// excluded — they still await adjudication).
    pub merged: Vec<IndexEntry>,
    pub auto_changes: Vec<MergeAutoChange>,
    pub conflicts: Vec<MergeConflict>,
}

/// Preview of a whole merge queue (§3.3 batch merge). `blocked_at` is
/// the 0-based index of the first step that conflicts; the queue stops
/// there, because every later step would be merging into a state that
/// does not exist until the blocked one is adjudicated.
#[derive(Debug, Clone, Serialize)]
pub struct MergeBatchPreview {
    pub into_branch: String,
    pub into_head: String,
    pub steps: Vec<MergeBatchStep>,
    pub blocked_at: Option<usize>,
    pub clean: bool,
    pub skipped: Vec<MergeBatchSkip>,
    pub unit_names: std::collections::HashMap<String, String>,
    pub rendition_labels: std::collections::HashMap<String, String>,
}

/// Result of executing a merge queue: the merge commits created, in
/// queue order, plus the branches that were skipped.
#[derive(Debug, Clone, Serialize)]
pub struct MergeBatchOutcome {
    pub commits: Vec<CommitRec>,
    pub into_head: String,
    pub skipped: Vec<MergeBatchSkip>,
}

/// Resolve an index entry's excerpt selection to page positions
/// in its resolved version. Excerpt tokens are page entity ids
/// (current writes); pre-entity commits carry decimal slot indices,
/// which keep resolving positionally — the compat read. A token
/// carrying the `pg_` prefix only ever matches page ids; a numeric
/// token only ever matches a position (page ids are never numeric),
/// so the two generations can never be confused. Positions come
/// back in token order, deduplicated; tokens that resolve to
/// nothing (a followed version whose page was edited into a new
/// entity, an out-of-range legacy index) select nothing — an
/// excerpt pins exact pages, not positions, once it is written
/// with ids.
/// SemVer components are u64 in the model but i64 columns in
/// storage (audit L7): saturate instead of wrapping to a
/// negative, which would corrupt every ordering over versions.
pub(crate) fn semver_part(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Whether a stored SHA-256 hex digest has exactly the shape
/// `file_put` produces (64 lowercase hex chars). Paths built
/// from a hash are only ever safe to touch when this holds
/// (audit H1/M1).
pub(crate) fn is_sha256_hex(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn excerpt_positions(version: &VersionRec, tokens: &[String]) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    for tok in tokens {
        if tok.starts_with("pg_") {
            for (i, p) in version.pages.iter().enumerate() {
                if p.id == *tok && !chosen.contains(&i) {
                    chosen.push(i);
                }
            }
        } else if let Ok(n) = tok.parse::<usize>() {
            if n < version.pages.len() && !chosen.contains(&n) {
                chosen.push(n);
            }
        }
    }
    chosen
}

/// Occurrence-suffixed keys so the same block used twice in one index
/// merges instance by instance.
fn entry_keys(entries: &[IndexEntry]) -> Vec<String> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    entries
        .iter()
        .map(|e| {
            let base = format!("{}:{}", e.unit_id.0, e.rendition_id.0);
            let n = counts.entry(base.clone()).or_default();
            let key = format!("{base}#{n}");
            *n += 1;
            key
        })
        .collect()
}

fn split_entry_key(key: &str) -> (String, String) {
    key.split_once(':')
        .map(|(u, rest)| {
            (
                u.to_string(),
                rest.split('#').next().unwrap_or("").to_string(),
            )
        })
        .unwrap_or_default()
}

fn change_kind(before: Option<&IndexEntry>, after: Option<&IndexEntry>) -> &'static str {
    match (before, after) {
        (None, Some(_)) => "added",
        (Some(_), None) => "removed",
        _ => "updated",
    }
}

/// The three-way merge itself. `resolutions` maps a conflict key to
/// `"ours"`, `"theirs"`, or a manually chosen `IndexEntry`; without a
/// valid resolution the entry stays a conflict.
fn compute_merge(
    base: &[IndexEntry],
    ours: &[IndexEntry],
    theirs: &[IndexEntry],
    resolutions: Option<&std::collections::HashMap<String, MergeResolution>>,
) -> (Vec<IndexEntry>, Vec<MergeAutoChange>, Vec<MergeConflict>) {
    use std::collections::HashMap;
    let (bk, ok, tk) = (entry_keys(base), entry_keys(ours), entry_keys(theirs));
    let bmap: HashMap<&str, &IndexEntry> = bk.iter().map(|k| k.as_str()).zip(base.iter()).collect();
    let omap: HashMap<&str, &IndexEntry> = ok.iter().map(|k| k.as_str()).zip(ours.iter()).collect();
    let tmap: HashMap<&str, &IndexEntry> =
        tk.iter().map(|k| k.as_str()).zip(theirs.iter()).collect();

    let mut decided: HashMap<String, Option<IndexEntry>> = HashMap::new();
    let mut auto_changes: Vec<MergeAutoChange> = Vec::new();
    let mut conflicts: Vec<MergeConflict> = Vec::new();
    let mut all_keys: Vec<String> = ok.clone();
    // Hash-based dedup: a merge queue replays this per branch, and the
    // linear `contains` scan made a large index quadratic per step.
    let mut seen_keys: HashSet<&str> = ok.iter().map(String::as_str).collect();
    for k in tk.iter().chain(bk.iter()) {
        if seen_keys.insert(k.as_str()) {
            all_keys.push(k.clone());
        }
    }
    for key in &all_keys {
        let (b, o, t) = (
            bmap.get(key.as_str()).copied(),
            omap.get(key.as_str()).copied(),
            tmap.get(key.as_str()).copied(),
        );
        let (unit_id, rendition_id) = split_entry_key(key);
        let decision = if o == t {
            if b != o {
                auto_changes.push(MergeAutoChange {
                    key: key.clone(),
                    unit_id,
                    rendition_id,
                    side: "both".into(),
                    kind: change_kind(b, o).into(),
                    base: b.cloned(),
                    ours: o.cloned(),
                    theirs: t.cloned(),
                });
            }
            o.cloned()
        } else if b == o {
            auto_changes.push(MergeAutoChange {
                key: key.clone(),
                unit_id,
                rendition_id,
                side: "theirs".into(),
                kind: change_kind(b, t).into(),
                base: b.cloned(),
                ours: o.cloned(),
                theirs: t.cloned(),
            });
            t.cloned()
        } else if b == t {
            auto_changes.push(MergeAutoChange {
                key: key.clone(),
                unit_id,
                rendition_id,
                side: "ours".into(),
                kind: change_kind(b, o).into(),
                base: b.cloned(),
                ours: o.cloned(),
                theirs: t.cloned(),
            });
            o.cloned()
        } else {
            match resolutions.and_then(|r| r.get(key.as_str())) {
                Some(MergeResolution::Side(s)) if s == "ours" => o.cloned(),
                Some(MergeResolution::Side(s)) if s == "theirs" => t.cloned(),
                Some(MergeResolution::Entry(entry)) if entry.unit_id.0 == unit_id => {
                    Some(entry.clone())
                }
                _ => {
                    conflicts.push(MergeConflict {
                        key: key.clone(),
                        unit_id,
                        rendition_id,
                        base: b.cloned(),
                        ours: o.cloned(),
                        theirs: t.cloned(),
                    });
                    continue;
                }
            }
        };
        decided.insert(key.clone(), decision);
    }
    // Result order: the target branch's order first, then entries that
    // only exist on the source branch, in source order.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut ordered = Vec::new();
    for k in ok.iter().chain(tk.iter()) {
        if seen.insert(k.to_string()) {
            if let Some(Some(e)) = decided.get(k.as_str()) {
                ordered.push(e.clone());
            }
        }
    }
    (ordered, auto_changes, conflicts)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitRec {
    pub id: String,
    pub index_id: String,
    pub branch: String,
    pub parent_id: Option<String>,
    #[serde(default)]
    pub merge_parent_id: Option<String>,
    pub author: String,
    pub message: String,
    pub created_ms: i64,
    pub entries: Vec<IndexEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexBranchLineage {
    pub name: String,
    pub head_commit: Option<String>,
    pub source_index_id: Option<String>,
    pub source_branch: Option<String>,
    pub fork_commit_id: Option<String>,
    /// When this branch row was created, and the deriving
    /// operator's display name. Zero / empty on rows written
    /// before the fields existed — readers treat that as
    /// "not recorded" and show nothing, never a guess.
    #[serde(default)]
    pub created_ms: i64,
    #[serde(default)]
    pub created_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexGraphCommit {
    pub id: String,
    pub branch: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexGraph {
    pub branches: Vec<IndexBranchLineage>,
    pub commits: Vec<IndexGraphCommit>,
    pub tags: Vec<IndexTagRec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexTagRec {
    pub id: String,
    pub index_id: String,
    pub branch: String,
    pub name: String,
    pub commit_id: String,
}

/// The sequence fingerprint of an ordered page-fingerprint
/// list (fingerprint dedup phase 1, design §4.1): SHA-256 of
/// the fingerprints joined by '\n'. Page count, order and
/// every page's fingerprint all feed it, so any difference
/// yields a different sequence fingerprint. The empty
/// sequence has no fingerprint (empty string) and never
/// matches anything.
pub fn seq_fp_of_fps(fps: &[String]) -> String {
    if fps.is_empty() {
        return String::new();
    }
    let mut h = Sha256::new();
    h.update(fps.join("\n").as_bytes());
    format!("{:x}", h.finalize())
}

/// One whole-deck duplicate hit (fingerprint dedup phase 1):
/// an existing index whose branch head — or one of its
/// published tags, when `tag_name` is set — resolves to
/// exactly the page sequence an import is bringing in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexSeqMatch {
    pub index_id: String,
    pub index_name: String,
    pub created_ms: i64,
    pub page_count: i64,
    /// The branch whose head matched, or the branch the
    /// matching tag sits on.
    pub branch: String,
    /// Some(tag name) when a published tag matched instead of
    /// the branch head (the head has since moved on).
    pub tag_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRec {
    pub id: String,
    pub index_id: String,
    pub branch: String,
    pub commit_id: String,
    pub tag: Option<String>,
    pub user_id: String,
    pub created_ms: i64,
    pub deck_hash: String,
    pub page_count: i64,
    pub kind: String, // personal | public
    /// The manifest's deck_id + full manifest JSON, kept server-side so a
    /// deck whose embedded manifest was stripped by an editor can be
    /// recovered from the surviving deck-id token.
    #[serde(default)]
    pub deck_id: String,
    #[serde(default)]
    pub manifest_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentRec {
    pub id: String,
    pub parent_type: String, // unit | index
    pub parent_id: String,
    pub filename: String,
    pub hash: String,
    pub size: i64,
    pub uploader: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerTagRec {
    pub id: String,
    pub version_id: String,
    pub dim: String, // customer | scenario | free
    pub value: String,
    pub strength: String, // fits | exclusive (customer dim)
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageBindingRec {
    pub id: String,
    pub unit_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub to_slot: i64,
    /// manual | import_auto | ai
    pub kind: String,
    pub author: String,
    pub created_ms: i64,
    /// Page entity ids the slots address: the binding's addressing
    /// of record. Versions are immutable, so (version, slot) and
    /// (version, page id) name the same page forever; the ids are
    /// what survives as the addressing scheme (excerpt tokens made
    /// the same move). Filled at write time and by Store::open's
    /// migration for pre-entity rows; empty only when the bound
    /// version's page could not be resolved at migration time.
    #[serde(default)]
    pub from_page_id: String,
    #[serde(default)]
    pub to_page_id: String,
    /// The binding's language attribution (user ruling
    /// 2026-12-02, merge-by-language foundation): the language
    /// module this binding is FILED under — #105's grouping
    /// key. A code (see `lang_code_of`). Written at creation
    /// as the bound (to-side) page's own language; a rebind
    /// in #105 rewrites ONLY this field (the row's pages and
    /// the pages' own language marks never move with it).
    /// Empty only on rows the Store::open backfill could not
    /// resolve (both endpoint versions gone); readers treat
    /// an empty attribution as "derive from the bound page",
    /// the pre-attribution behavior.
    #[serde(default)]
    pub lang: String,
    /// Module-internal order of this row among the bindings
    /// of the same anchor page in the same group (#105
    /// drag-sort, user ruling 2026-12-02): ascending, ties
    /// and unset rows (0) fall back to created_ms order.
    #[serde(default)]
    pub sort: i64,
}

/// One row of the trash (soft-delete overlay). `kind` is the client
/// filter vocabulary: index | unit | showroom. `origin` is the
/// human-readable place the object lived (folder / source view),
/// shown in the trash as 「原位置」.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashRec {
    pub id: String,
    pub kind: String,
    pub object_id: String,
    pub title: String,
    pub origin: String,
    pub deleted_by: String,
    pub deleted_ms: i64,
}

/// One unit's position in the wall order (undo support): its
/// home folder and its global `sort` seat. `move_units`
/// renumbers the whole library, so undoing a move restores a
/// full-library snapshot of these triples — restoring only the
/// dragged batch would leave every other card's seat at its
/// post-move value and scramble the groups the batch crossed.
#[derive(Debug, Clone)]
pub struct UnitPosition {
    pub id: String,
    pub folder_id: Option<String>,
    pub sort: i64,
}

/// One index's overview seat (undo support). Seat-only,
/// where UnitPosition carries home + seat: a reseat
/// (`reseat_indexes`) renumbers the dragged batch's whole
/// folder group but never rehomes, so the snapshot a reseat
/// undo restores is exactly the seats — and a rehome another
/// window performs in between (which itself clears the
/// seat) is never rolled back by a seat restore.
#[derive(Debug, Clone)]
pub struct IndexPosition {
    pub id: String,
    pub seat: i64,
}

/// One version row, verbatim (undo support): every column of
/// the versions table, with `pages_json` / `scripts_json` kept
/// as the stored strings so a snapshot compares byte-for-byte
/// with the row it was taken from (a VersionRec round-trip
/// would re-serialize the page list and could differ in
/// whitespace or field order from what an earlier writer left).
/// Serialize/Deserialize ride along for the split-out record
/// (module language-line split, user ruling 2026-12-03): the
/// record crosses the local dispatch as JSON so the client's
/// undo entry can hold it verbatim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionRowSnap {
    pub id: String,
    pub rendition_id: String,
    pub semver: String,
    pub major: i64,
    pub minor: i64,
    pub patch: i64,
    pub basis_revision: i64,
    pub author: String,
    pub note: String,
    pub created_ms: i64,
    pub fragment_hash: String,
    pub page_count: i64,
    pub pages_json: String,
    pub text_all: String,
    pub status: String,
    pub scripts_json: String,
    /// The row's own language stamp (per-version language
    /// model, user ruling 2026-12-03): carried verbatim so a
    /// resurrection restores the language the row had, which
    /// may differ from its rendition's birth language.
    pub lang: String,
}

/// One version row of a rendition line plus its display
/// position (undo support for the seam-born version insert):
/// the row snapshot above deliberately carries no `line_pos`
/// — its consumers restore content, not arrangement — but
/// undoing an insertion into the line must restore BOTH the
/// numbers the cascade shifted and the arrangement it wrote,
/// so the line snapshot pairs each row with its position
/// (None = the line is unarranged).
#[derive(Debug, Clone)]
pub struct VersionLineSnap {
    pub row: VersionRowSnap,
    pub line_pos: Option<i64>,
}

/// Everything `delete_unit_rows` would remove for one unit
/// (undo support): the snapshot a merge-into-draft takes of its
/// source before the source dissolves, so the undo can
/// resurrect the unit exactly — same ids, same versions, same
/// bindings — instead of rebuilding an approximation. Page
/// entities and CAS files are not part of it: a dissolve never
/// touches them, so there is nothing to restore. Trash overlay
/// rows naming the unit or its versions ride along for the
/// same reason (a version trashed before the merge keeps its
/// row across the dissolve, and the resurrection restores it).
#[derive(Debug, Clone)]
pub struct UnitSnapshot {
    pub unit: UnitRec,
    pub renditions: Vec<RenditionRec>,
    pub versions: Vec<VersionRowSnap>,
    pub version_tags: Vec<VerTagRec>,
    pub bindings: Vec<PageBindingRec>,
    pub attachments: Vec<AttachmentRec>,
    pub trash_rows: Vec<TrashRec>,
}

/// One index entry a whole-unit merge
/// re-pointed at the surviving module (merge reference
/// rebind, user model ruling 2026-12-03): when a module is
/// merged away, references pinned to its versions must release
/// the dissolved module and re-bind to the survivor
/// explicitly — never dangle, never merely fall back at
/// resolution time. The migration lands as a NEW commit on
/// the entry's branch (the index's own write discipline);
/// the record names the branch heads on both sides of the
/// migration plus the entry verbatim before / after, so the
/// merge's composite undo can roll the head back and the
/// redo can point it forward again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexEntryRebind {
    pub index_id: String,
    pub branch: String,
    /// The branch head the migration commit was built on.
    pub old_head: String,
    /// The commit the migration created.
    pub new_commit: String,
    /// The entry's position in the branch head's entry list.
    pub position: usize,
    pub old_entry: IndexEntry,
    pub new_entry: IndexEntry,
}

/// One saved-assembly entry the absorb route re-pointed at
/// the surviving module: assemblies hold their entry list
/// as one JSON column (no commit history), so the record is
/// the position plus the entry verbatim before / after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssemblyEntryRebind {
    pub assembly_id: String,
    pub position: usize,
    pub old_entry: IndexEntry,
    pub new_entry: IndexEntry,
}

/// One showroom pin the absorb route re-pointed at the
/// absorbed version's born row: the pin keeps its item and
/// position; only the version it pins changes. (A pin a
/// LIVE item holds refuses the merge outright — the
/// publish-pin guard — so only non-live pins ever migrate.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowroomPinRebind {
    pub showroom_id: String,
    pub pos: i64,
    pub old_version_id: String,
    pub new_version_id: String,
}

/// Every reference ONE whole-unit merge
/// (`merge_unit_into_target`) re-pointed at the
/// surviving module — the merge's return beside the
/// moved versions / created renditions, and the
/// composite undo / redo's rebind image: undoing the
/// merge rolls each of these back to its old target, the
/// redo re-points them, under the same snapshot guards as
/// the version rows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeRebinds {
    pub index_entries: Vec<IndexEntryRebind>,
    pub assembly_entries: Vec<AssemblyEntryRebind>,
    pub showroom_pins: Vec<ShowroomPinRebind>,
    /// Page-binding rows whose FILING unit the merge
    /// model rework (user ruling 2026-12-05) moved from
    /// the dissolved source to the surviving target:
    /// every binding filed under the source follows its
    /// versions into the target (the rows themselves and
    /// their endpoints never change — versions keep their
    /// ids under the move model), and the composite undo
    /// files them back. Same record shape the split-out
    /// uses for the same fact.
    #[serde(default)]
    pub bindings_moved: Vec<BindingUnitMove>,
    /// Renditions the merge re-homed whole from the
    /// dissolved source into the target (unit_id flipped,
    /// rendition id unchanged — the reason historical
    /// entries standing on them keep resolving), in their
    /// after state. The undo flips exactly these back.
    #[serde(default)]
    pub moved_renditions: Vec<RenditionRec>,
    /// The use-selection rows naming the moved versions,
    /// before / after the merge (split-out image shapes):
    /// a moved version's manual in-use selection travels
    /// with it, and the undo / redo restore the recorded
    /// side exactly.
    #[serde(default)]
    pub use_sel_before: Vec<UseSelSnap>,
    #[serde(default)]
    pub use_sel_after: Vec<UseSelSnap>,
    /// The language-mount rows naming the moved versions,
    /// before / after (their filing unit follows the
    /// versions into the target).
    #[serde(default)]
    pub mounts_before: Vec<LangMountSnap>,
    #[serde(default)]
    pub mounts_after: Vec<LangMountSnap>,
}

/// Simple-bind eligibility (user ruling 2026-12-05
/// 16:19): the #30 combo action merge + formalize +
/// set-join is offered only when the source module
/// holds exactly ONE version, the target module's
/// published versions carry exactly ONE number (one
/// version set), and that set holds no member yet in
/// the source version's language. The check names the
/// version that would move, the set's anchor member
/// (whose number the formalized version takes) and
/// the number itself, so the combo runs on exactly
/// the facts the offer was made on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimpleBindInfo {
    pub source_version_id: String,
    pub source_lang: String,
    pub anchor_version_id: String,
    pub number: String,
}

impl MergeRebinds {
    pub fn is_empty(&self) -> bool {
        self.index_entries.is_empty()
            && self.assembly_entries.is_empty()
            && self.showroom_pins.is_empty()
            && self.bindings_moved.is_empty()
            && self.moved_renditions.is_empty()
            && self.use_sel_before.is_empty()
            && self.use_sel_after.is_empty()
            && self.mounts_before.is_empty()
            && self.mounts_after.is_empty()
    }
}

/// One `version_use_sel` row image (module language-line
/// split-out, user ruling 2026-12-03): the manual in-use
/// selection is a version-level record, so it travels with
/// the version row it names when a language line moves to
/// its own module — the split record keeps both images so
/// the undo can restore the selection exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseSelSnap {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
}

/// One `version_lang_mounts` row image (split-out): the
/// missing-translation marks are keyed by unit AND version,
/// so a mark naming a moved version must be re-pointed at
/// the new module or the split-out module loses the mark
/// and the source keeps a mark for a version it no longer
/// holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LangMountSnap {
    pub unit_id: String,
    pub version_id: String,
    pub lang: String,
    pub state: String,
    pub updated_ms: i64,
}

/// One index commit's entries image (split-out): entries
/// live only inside `index_commits.entries_json`, so the
/// entries the split re-points are recorded as the whole
/// stored string, before and after — the undo compares the
/// live string against the after image and restores the
/// before string verbatim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexEntriesSnap {
    pub commit_id: String,
    pub before: String,
    pub after: String,
}

/// One page-binding row whose filing unit changed
/// (split-out): a binding whose BOTH endpoint versions move
/// is re-filed under the new module. Bindings with only one
/// endpoint moving keep the source's filing — they become
/// cross-module bindings, which the version-id-based
/// resolution already reads — and are not recorded here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BindingUnitMove {
    pub binding_id: String,
    pub from_unit_id: String,
    pub to_unit_id: String,
}

/// One version row the split moved, as its before / after
/// snapshots. The rows themselves are never rewritten — a
/// moved version keeps its id, number, language stamp and
/// pages; only `rendition_id` changes (and not even that
/// when its whole rendition is re-homed, where the before
/// and after images are identical).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitVersionMove {
    pub before: VersionRowSnap,
    pub after: VersionRowSnap,
}

/// The whole product of one language-line split-out (user
/// ruling 2026-12-03, the mirror of the #30 whole-unit
/// merge): the new module's row, every version row that
/// moved with its before / after image, the renditions the
/// split created for mixed renditions, the renditions it
/// re-homed whole, and the before / after images of every
/// small record the split re-pointed (use_sel, language
/// mounts, binding filings, index entries). One composite
/// undo consumes exactly this record under the whole-unit
/// merge undo's guard discipline: every recorded after
/// image must still match the live row, or the undo
/// refuses rather than rolling back over newer work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitOutRecord {
    pub source_unit_id: String,
    /// The leaving line's language code (the
    /// `binding_lang_of` caliber: version stamp, else
    /// rendition birth language, else Chinese).
    pub lang: String,
    pub new_unit: UnitRec,
    pub moved_versions: Vec<SplitVersionMove>,
    /// Renditions created in the new module for source
    /// renditions that kept some versions behind (same
    /// form / birth language as their source row).
    pub created_renditions: Vec<RenditionRec>,
    /// Renditions whose every version left, re-homed whole
    /// (`unit_id` flipped to the new module), recorded in
    /// their after state.
    pub rehomed_renditions: Vec<RenditionRec>,
    pub use_sel_before: Vec<UseSelSnap>,
    pub use_sel_after: Vec<UseSelSnap>,
    pub mounts_before: Vec<LangMountSnap>,
    pub mounts_after: Vec<LangMountSnap>,
    pub bindings_moved: Vec<BindingUnitMove>,
    /// Index commits whose entries the split re-pointed.
    pub entries: Vec<IndexEntriesSnap>,
    /// Saved assemblies whose entries the split re-pointed
    /// (same snap shape; `commit_id` holds the assembly id).
    /// Assemblies resolve through the same entry path, so
    /// they follow the same rule as index entries.
    pub assemblies: Vec<IndexEntriesSnap>,
}

/// One folder's tree position (undo support): parent and
/// `sort` seat within its sidebar scope. `move_folder`
/// renumbers only its own scope, so a scope-wide snapshot of
/// these triples is the exact inverse image of a folder move.
#[derive(Debug, Clone)]
pub struct FolderPosition {
    pub id: String,
    pub parent_id: Option<String>,
    pub sort: i64,
}

/// One object a folder delete's trash mode sends behind the
/// trash overlay (undo support): its kind and id, its title
/// (for refusal messages), and whether it already had a trash
/// row before the delete — those rows are the object's own
/// earlier delete, not this one's, and the undo must leave
/// them in place.
#[derive(Debug, Clone)]
pub struct FolderTrashContent {
    pub kind: String,
    pub object_id: String,
    pub title: String,
    pub had_trash_row: bool,
}

/// The pre-image of a `delete_folder` call (undo support):
/// everything the delete rewrites, captured before it runs.
/// Lift mode records the folder row plus the direct children /
/// units / indexes whose home the delete rewrites to the
/// folder's parent. Trash mode records the whole subtree's
/// folder rows plus the contents the delete trashes (the
/// contents themselves keep their rows — only the folder rows
/// and the new trash overlay rows change).
#[derive(Debug, Clone)]
pub struct FolderDeleteSnapshot {
    pub trash_mode: bool,
    pub root: FolderRec,
    pub subtree: Vec<FolderRec>,
    pub lifted_children: Vec<String>,
    pub lifted_units: Vec<String>,
    pub lifted_indexes: Vec<String>,
    pub contents: Vec<FolderTrashContent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowroomRec {
    pub id: String,
    pub title: String,
    pub intro: String,
    pub source_index_id: Option<String>,
    pub commit_id: Option<String>,
    pub submitted_by: String,
    pub state: String, // pending | live | rejected
    pub created_ms: i64,
    /// Review outcome (approval queue): the reason recorded when the
    /// item was rejected (empty for approvals / not yet reviewed),
    /// who reviewed it and when. Defaults keep old rows readable.
    #[serde(default)]
    pub review_note: String,
    #[serde(default)]
    pub reviewed_by: String,
    #[serde(default)]
    pub reviewed_ms: i64,
    /// Visibility scope (org-model DESIGN §2.1). One of the §7.8
    /// publication tiers — `org_public` (whole company),
    /// `parent_org`, `dept_sub`, `dept` — the explicit
    /// `private` (only the source group / submitter, the
    /// pre-scope behavior), or `group:<custom_group_id>` for a
    /// self-built group.
    pub scope: String,
    /// The showroom folder the item is filed under (folders with
    /// scope `showroom`), as chosen in the publish dialog. Empty
    /// / absent for rows that predate folders — the client groups
    /// those under 「未分类」.
    #[serde(default)]
    pub folder_id: Option<String>,
    /// Canonical anchor (line SR1-a): the module index this
    /// item publishes, when the item was pushed from a
    /// canonical index. Rows carrying it present through the
    /// canonical pin board + unified resolution chain; the
    /// legacy `source_index_id` / `commit_id` pair stays empty
    /// for them, and legacy rows keep this pair empty. New
    /// publishes write exactly one anchor kind.
    #[serde(default)]
    pub canon_index_id: Option<String>,
    /// The module-index commit the canonical anchor froze at
    /// publish time (the commit the item's pin board was set
    /// from). Read-time presentation prefers the pin board;
    /// this commit is the anchor's fallback read source.
    #[serde(default)]
    pub canon_commit_id: Option<String>,
}

/// One recorded publication decision for a module (relay-model
/// convergence DESIGN §1.3, gap G1): the source fact that the
/// module-visibility derivation reads for the "published on its
/// own" arm. This is a record of a decision, NOT a visibility
/// mark — the visible set itself is never stored; it is derived
/// at read time from these rows plus live showroom items and
/// index tags (decks and indexes do NOT get rows here; their
/// source facts are the showroom row and the tag themselves).
///
/// Granularity: an empty `version_id` publishes the whole module
/// (every published version); a `page_id` on top of a version
/// publishes exactly that one page of that version. `state` is
/// `live` while the decision stands and `withdrawn` after a
/// retraction — the row stays for the record, the derivation
/// skips it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitPublicationRec {
    pub id: String,
    pub unit_id: String,
    /// Empty = the whole module (all published versions).
    #[serde(default)]
    pub version_id: String,
    /// Non-empty = exactly this page (page entity id) of
    /// `version_id`.
    #[serde(default)]
    pub page_id: String,
    /// Publication tier (§7.8 vocabulary), anchored on
    /// `owner_id`'s departments exactly like a showroom scope.
    pub scope: String,
    /// The user whose departments anchor the scope (the
    /// publisher / applicant).
    pub owner_id: String,
    /// Who made the decision (reviewer or direct publisher).
    pub decided_by: String,
    pub decided_ms: i64,
    /// live | withdrawn
    pub state: String,
}

/// The derived visible set of modules for one viewer
/// (relay-model convergence DESIGN §1.3): computed at read time
/// from the source facts (unit_publications rows, live showroom
/// items, index tags), never persisted. `versions` maps a unit
/// to its visible version ids; `pages` maps a version to its
/// visible page entity ids, where a `None` page set means the
/// whole version is visible (only excerpt-derived sources
/// produce a restricted set; a restricted set unioned with a
/// whole-version source collapses to whole).
#[derive(Debug, Clone, Default)]
pub struct DerivedModuleVis {
    pub versions: std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub pages:
        std::collections::HashMap<String, Option<std::collections::HashSet<String>>>,
}

/// The tier every connection of the organization — named or
/// anonymous — may read.
pub const SCOPE_ORG_PUBLIC: &str = "org_public";

/// The §7.8 publication tiers a showroom item may carry, using the
/// same vocabulary the index scope already speaks (so one set of
/// card colors and one set of approval routes covers both):
///
/// - `org_public` — 全公司
/// - `parent_org` — 提交人组织链上的上级组织（含该节点及子部门）
/// - `dept_sub`  — 本部门及子部门
/// - `dept`      — 本部门（仅直属成员）
/// - `private`   — 不公开，退回分组 / 提交人可见（发布前行为）
///
/// A sixth form, `group:<custom_group_id>`, names a self-built group
/// and is validated against the membership table, so it cannot be a
/// constant here.
pub const SHOWROOM_SCOPE_TIERS: [&str; 5] =
    ["org_public", "parent_org", "dept_sub", "dept", "private"];

/// The custom-group scope prefix (`group:<id>`).
pub const SCOPE_GROUP_PREFIX: &str = "group:";

/// Serde default for `SubmissionRec::scope`: rows written before the
/// column existed were all org_public, so a missing value means
/// exactly that rather than an empty scope no consumer understands.
pub(crate) fn default_org_public_scope() -> String {
    SCOPE_ORG_PUBLIC.to_string()
}

/// Whether an anonymous (guest) session may read content carrying
/// this scope. Only the explicit org_public tier — a guest's
/// visible set is never derived from any position in the org tree
/// (DESIGN §2.3: the root-node reading would dissolve every
/// scoped tier).
/// Total byte size of a directory tree (0 when the path does not
/// exist). Used by the submission staging quota: the staging
/// directories are the staged truth, so usage is measured on disk
/// rather than trusted from manifests.
pub(crate) fn dir_tree_bytes(path: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(md) = entry.metadata() {
                total += md.len();
            }
        }
    }
    total
}

/// Whether a share row (as serialized by `list_shares`) is
/// past its expiry instant. Expired shares stay in the table
/// for the record but are closed (share-code ruling
/// 2026-11-30): invisible on every read path, no longer an
/// access grant, and no longer acceptable. An `expires_ms`
/// of 0 (or a row predating the column) never expires.
pub fn share_expired(share: &serde_json::Value) -> bool {
    let exp = share["expires_ms"].as_i64().unwrap_or(0);
    exp > 0 && now_ms() >= exp
}

pub fn scope_allows_guest(scope: &str) -> bool {
    scope == SCOPE_ORG_PUBLIC
}

/// Session lifetimes (org-model DESIGN §4.2; user-ruled
/// 2026-11-23): guest sessions live 24h from issue (the client
/// silently re-issues); named sessions expire after 30 days
/// idle, sliding — activity pushes the window forward.
pub const GUEST_TTL_MS: i64 = 24 * 3600 * 1000;
pub const USER_IDLE_TTL_MS: i64 = 30 * 24 * 3600 * 1000;
pub(crate) const SESSION_TOUCH_MS: i64 = 60 * 1000;

/// One row of the submissions table (local-first P3, design §6.3):
/// a real-byte submission waiting in the server's staging zone.
/// The package's content files live outside the landed store, in
/// `<data root>/staging/<id>/`; the manifest rides in the row
/// (read back via `submission_manifest`, deliberately not part of
/// this record so list responses stay small). A submission is NOT
/// landed content: no units / indexes / versions / showroom rows
/// exist for it until `land_submission` runs at approval time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmissionRec {
    pub id: String,
    pub title: String,
    pub intro: String,
    pub submitter_id: String,
    pub submitter_name: String,
    pub state: String, // pending | landed | rejected | expired
    /// The submitter's own note riding with the package.
    pub note: String,
    /// Rejection reason, returned to the submitter verbatim.
    #[serde(default)]
    pub review_note: String,
    #[serde(default)]
    pub reviewed_by: String,
    #[serde(default)]
    pub reviewed_ms: i64,
    pub created_ms: i64,
    /// The rejected submission this one replaces (resubmission).
    pub supersedes: Option<String>,
    /// The submitter-side (local library) index id — provenance
    /// for the submitter's own client only; the server never
    /// resolves it against its own indexes.
    pub source_index_id: Option<String>,
    pub landed_index_id: Option<String>,
    pub landed_showroom_id: Option<String>,
    pub entry_count: i64,
    pub page_count: i64,
    /// Last landing failure, recorded when an approval's landing
    /// transaction rolled back (the submission stays pending).
    #[serde(default)]
    pub land_error: String,
    /// The showroom folder the submitter pointed at. Carried through
    /// approval so the landed item files where they aimed, not in
    /// 「未分类」.
    #[serde(default)]
    pub folder_id: Option<String>,
    /// The folder NAME the content lived under on the
    /// submitter's side (relay-model filing, user ruling
    /// 2026-12-04): when no folder id was pointed at, the
    /// landing resolves this name against the server's own
    /// trees — the showroom tree for the landed item, the
    /// index tree for the landed index — and a name no server
    /// folder carries leaves the content in 「未分类」 for the
    /// admin to sort out. Empty when the submitter's client
    /// named nothing.
    #[serde(default)]
    pub folder_name: String,
    /// The publication scope (§7.8) chosen at submit time; lands with
    /// the item so approval does not silently downgrade it.
    #[serde(default = "default_org_public_scope")]
    pub scope: String,
}

/// One append-only review-trail row (relay-model chain,
/// DESIGN §2.4): every gate decision on a review subject —
/// a showroom item, a submission package, later a unit
/// publication — writes exactly one of these and never
/// rewrites it. The subject row's own `reviewed_by /
/// reviewed_ms / review_note` slot keeps carrying the LAST
/// decision for the existing list faces (double-write; this
/// table is the authoritative trail). `versions_json` is the
/// decision-moment snapshot of the version set that was
/// reviewed （演示 = its pins, 提交包 = the manifest's
/// versions), so a later re-pin never rewrites what a
/// reviewer actually saw.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewEvent {
    pub id: String,
    /// showroom | submission | unit_publication
    pub subject_kind: String,
    pub subject_id: String,
    /// dept | admin | direct
    pub gate: String,
    /// The deciding user's id (never a display name).
    pub actor_id: String,
    /// The deciding user's display name at decision time.
    pub actor_name: String,
    /// approved | rejected | published | withdrawn
    pub decision: String,
    #[serde(default)]
    pub note: String,
    /// The publication scope in force at decision time.
    #[serde(default)]
    pub scope: String,
    /// JSON array snapshot of the reviewed version set.
    #[serde(default)]
    pub versions_json: String,
    pub at_ms: i64,
}

/// The two pending states of the two-gate review chain
/// (relay-model DESIGN §2.3): a subject waiting on its
/// department gate (`pending_dept`) or on the admin publish
/// gate (`pending_admin`). Before the chain existed there
/// was a single `pending`, which always meant "waiting on
/// super" — `Store::open` migrates those rows to
/// `pending_admin`, so no live row keeps the old word.
pub fn review_is_pending(state: &str) -> bool {
    matches!(state, "pending_dept" | "pending_admin")
}

/// Which review chain a publication scope (§7.8) travels
/// (relay-model PLAN §4.2):
///
/// - `"dept"` — the department tiers (`dept`, `dept_sub`):
///   the department head's approval is the only gate and
///   ends the chain;
/// - `"org"` — the tiers that reach beyond the submitter's
///   department (`org_public`, `parent_org`): department
///   gate first, then the admin publish gate — neither may
///   be skipped;
/// - `"legacy"` — `private` and `group:<id>`: not org
///   publications in the two-tier model; they keep the
///   historical single super gate.
pub fn scope_review_tier(scope: &str) -> &'static str {
    match scope {
        "dept" | "dept_sub" => "dept",
        "org_public" | "parent_org" => "org",
        _ => "legacy",
    }
}

/// One message-center row (full version, user ruling 2026-11-25).
/// The same table shape serves both stores: on the SERVER it is
/// the notification stream written at workflow transition points
/// (`source = 'server'`, `read` unused — always 0); in a client's
/// LOCAL library it is the mirror the message center renders —
/// pulled server rows copied in with their server ids, plus
/// `source = 'local'` rows for this machine's own operation
/// feedback (kind `system`). `read` is managed only on the local
/// side (C3: read state never leaves the machine).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRec {
    pub id: String,
    /// Recipient user id (server rows). Local system rows carry
    /// the signed-in user id at creation time, or "" when the
    /// action ran logged-out; the local list face shows local
    /// rows regardless of this field.
    pub user_id: String,
    /// rejected | approved | pending_review | expired | offline
    /// | system
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// The business object the message is about ("" when none):
    /// ref_kind is "submission" | "showroom" | "".
    #[serde(default)]
    pub ref_kind: String,
    #[serde(default)]
    pub ref_id: String,
    pub created_ms: i64,
    #[serde(default)]
    pub read: i64,
    /// server | local
    #[serde(default)]
    pub source: String,
}

fn default_product_status() -> String {
    "on".to_string()
}

/// One row of the products table (product module phase 1,
/// 2026-11-30): a product is a named bundle of related
/// materials (decks / indexes / PDF documents / links). The
/// `origin` stamp is load-bearing from day one: `personal`
/// products belong to their `owner_id`; `admin` products are
/// the server-dispatched catalog (phase 2 writes them; the
/// read funnel already treats them as org-readable). Products
/// are working data — the same Store backs the client's local
/// library and the organization server, so a product lives in
/// whichever store serves it and sharing only ever carries a
/// reference, never a copy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductRec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub intro: String,
    /// Cover version id: the cover paints that version's first
    /// page through the existing thumbnail pipeline. Empty =
    /// placeholder cover.
    #[serde(default)]
    pub cover_ref: String,
    /// personal | admin (server-dispatched)
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub owner_id: String,
    pub folder_id: Option<String>,
    pub created_ms: i64,
    #[serde(default)]
    pub updated_ms: i64,
    #[serde(default)]
    pub sort: i64,
    /// Shelf state of a dispatched (admin-origin) product
    /// (product module phase 2): 'on' = in the dispatch
    /// catalog, 'off' = withdrawn by an administrator. Only
    /// the dispatch face consults it; personal products
    /// ignore the field.
    #[serde(default = "default_product_status")]
    pub status: String,
}

/// One row of the product_folders table: a per-owner
/// organization device for the product wall (the showroom's
/// folder-tree posture, scoped to products).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductFolderRec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub created_ms: i64,
}

/// One row of the product_materials table: one related
/// material of a product. `kind` says what it is and which
/// reference field carries it: ppt -> ref_kind (deck | index)
/// + ref_id; pdf -> path (a local file path, reference only —
/// the file itself is never copied into the store); link ->
/// url.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductMaterialRec {
    pub id: String,
    pub product_id: String,
    pub kind: String, // ppt | pdf | link
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub ref_kind: String,
    #[serde(default)]
    pub ref_id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub created_ms: i64,
}

/// The content manifest of a submission package, format 2
/// (line SR3-a manifest refactor): the canonical-native form.
/// One local canonical index at one commit, expressed entirely
/// in the canonical vocabulary — modules, formal module
/// versions with per-language page groups, pages named by
/// fingerprint + content hash, and entries in the canonical
/// `ModuleIndexEntry` shape. Page bytes travel separately,
/// keyed by SHA-256 content hash (the `files` map of the
/// upload), so the manifest itself stays small and reviewable.
/// All ids are the *submitter's local* ids; landing re-mints
/// server ids and records the mapping on the submission row
/// (design §9 R4).
///
/// Format history: format 1 spoke the legacy unit / rendition
/// / version vocabulary and the landing translated it into
/// canonical objects. Format 2 is assembled in canonical
/// vocabulary at packaging time and consumed natively.
/// Staged format-1 packages are NOT migrated and NOT read
/// compatibly: the review/landing endpoints refuse them with
/// an explicit re-submit error (test-environment ruling — no
/// production staging exists, and keeping the legacy
/// translation alive in the landing path would defeat the
/// refactor; the refusal is loud, never a silent drop).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionManifest {
    pub format: u32,
    pub index_name: String,
    pub commit: CanonSubmissionCommit,
    pub modules: Vec<CanonSubmissionModule>,
    pub versions: Vec<CanonSubmissionVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionCommit {
    pub branch: String,
    pub message: String,
    pub entries: Vec<CanonSubmissionEntry>,
}

/// One commit entry in canonical shape: the entry the
/// submitter's index resolved, with `version_id` naming a
/// manifest version in the submitter's local id space (landing
/// re-mints it), `language` the language the entry's
/// resolution presented in, and the entry's stored policy /
/// payload carried verbatim (`policy_json` / `entry_json` are
/// the canonical entry's own fields, so a landing commits them
/// unchanged).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionEntry {
    #[serde(flatten)]
    pub entry: crate::module_model::ModuleIndexEntry,
}

/// A module the package carries: the landing mints one
/// canonical module per manifest module, in the landing group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionModule {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// One formal module version of the package: a multi-language
/// bundle under one formal number — the canonical counterpart
/// of what the legacy model spread over one rendition per
/// language. Only formal versions travel in a package: an
/// entry's resolution result is formal by construction, and
/// packaging refuses anything else, so no status field exists
/// here; landing re-checks the number's validity when it
/// formalizes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionVersion {
    pub id: String,
    pub module_id: String,
    /// The formal number exactly as reviewed (the canonical
    /// formalization path pads a two-component business
    /// number, "1.0" → "1.0.0", as before).
    pub number: String,
    pub created_ms: i64,
    pub groups: Vec<CanonSubmissionGroup>,
}

/// One language group of a manifest version: the version's
/// pages in that language, in presentation order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionGroup {
    pub language: String,
    pub pages: Vec<CanonSubmissionPage>,
}

/// One page of a manifest group. Identity is the exact
/// content fingerprint (the import kernel's reuse key);
/// `content_hash` is the SHA-256 of the page's single-page
/// package bytes and the key under which those bytes travel
/// in the package's `files` map (hash-verified at staging).
/// `notes_text` is the page's effective speaker notes as
/// reviewed — the packaging applied the standing rule (the
/// version's script wins over the notes embedded in the page
/// package), so landing takes this text verbatim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonSubmissionPage {
    pub fingerprint: String,
    pub content_hash: String,
    #[serde(default)]
    pub notes_text: String,
}

/// The content group submission landings rebuild into. Created on
/// first landing with view/use grants for every root department
/// (so landed content is visible in the org's material faces, not
/// only through the showroom); grants are issued only at creation
/// time and never re-asserted afterwards.
pub const LANDING_GROUP_NAME: &str = "演示厅落地";

/// One row of the sessions table (org-model G1): named user
/// sessions and anonymous guest sessions share the table and the
/// opaque-token form; `kind` is the only distinction, and a guest
/// row's user_id is NULL — never a fake user row, which would
/// poison every authorization walk over the users table (§4.2).
#[derive(Debug, Clone)]
pub struct SessionRec {
    pub kind: String, // user | guest
    pub user_id: Option<String>,
    pub client_ip: Option<String>,
    pub created_ms: i64,
    pub last_seen_ms: i64,
}

/// One row of client_installs (install statistics, contract §6.1):
/// one row per client installation this server has seen over a
/// named connection. Statistics only — no authorization meaning
/// attaches to a row here (contract ★: authorization never gates
/// function, and licenses exist only at the license center).
#[derive(Debug, Clone)]
pub struct ClientInstallRec {
    pub install_id: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub last_ip: String,
    pub app_version: String,
    pub os: String,
    pub last_username: String,
}

/// One row of client_install_ips (contract §6.2): the full IP
/// history of one installation on this server — every distinct
/// peer IP it was ever seen from, with first/last sighting and a
/// sighting count.
#[derive(Debug, Clone)]
pub struct ClientInstallIpRec {
    pub install_id: String,
    pub ip: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub seen_count: i64,
}

/// The local-face summary of client_installs (contract §6.4,
/// this-server scope): cumulative total, 180-day stock, 30-day
/// new arrivals, the three activity tiers and the version
/// distribution.
#[derive(Debug, Clone, Default)]
pub struct ClientStatsSummary {
    pub total: i64,
    pub stock180: i64,
    pub new30: i64,
    pub active30: i64,
    pub dormant31_90: i64,
    pub inactive90: i64,
    pub by_version: Vec<(String, i64)>,
}

/// The install fields a named-connection request carries
/// (contract §4.2): the client's install identity, riding an
/// existing login or hello request — never a connection of its
/// own, and never an authorization claim of any kind (§2).
#[derive(Debug, Clone, Copy)]
pub struct InstallCarry<'a> {
    pub install_id: &'a str,
    pub app_version: &'a str,
    pub os: &'a str,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS departments(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT);
CREATE TABLE IF NOT EXISTS users(id TEXT PRIMARY KEY, username TEXT UNIQUE NOT NULL, display_name TEXT NOT NULL, password_hash TEXT NOT NULL, dept_id TEXT, role TEXT NOT NULL DEFAULT 'member', disabled INTEGER NOT NULL DEFAULT 0, must_change_password INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS user_depts(user_id TEXT NOT NULL, dept_id TEXT NOT NULL, PRIMARY KEY(user_id, dept_id));
CREATE TABLE IF NOT EXISTS org_audit(id TEXT PRIMARY KEY, actor_id TEXT NOT NULL, actor_name TEXT NOT NULL DEFAULT '', action TEXT NOT NULL, target_id TEXT NOT NULL DEFAULT '', detail TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY, user_id TEXT, created_ms INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'user', client_ip TEXT, last_seen_ms INTEGER NOT NULL DEFAULT 0, install_id TEXT);
CREATE TABLE IF NOT EXISTS folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort INTEGER NOT NULL DEFAULT 0, main_index_id TEXT, scope TEXT NOT NULL DEFAULT '', color TEXT, note TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '', dept_id TEXT, owner_id TEXT);
CREATE TABLE IF NOT EXISTS groups_tbl(id TEXT PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS group_grants(id TEXT PRIMARY KEY, group_id TEXT NOT NULL, subject_type TEXT NOT NULL, subject_id TEXT NOT NULL, capability TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS units(id TEXT PRIMARY KEY, name TEXT NOT NULL, folder_id TEXT, group_id TEXT NOT NULL, maintainer TEXT NOT NULL, lead_lang TEXT NOT NULL DEFAULT 'zh', description TEXT NOT NULL DEFAULT '', current_revision INTEGER NOT NULL DEFAULT 1, created_ms INTEGER NOT NULL, sort INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS renditions(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, form TEXT NOT NULL, lang TEXT NOT NULL, UNIQUE(unit_id, form, lang));
CREATE TABLE IF NOT EXISTS versions(id TEXT PRIMARY KEY, rendition_id TEXT NOT NULL, semver TEXT NOT NULL, major INTEGER NOT NULL, minor INTEGER NOT NULL, patch INTEGER NOT NULL, basis_revision INTEGER NOT NULL, author TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, published_ms INTEGER NOT NULL DEFAULT 0, fragment_hash TEXT NOT NULL, page_count INTEGER NOT NULL, pages_json TEXT NOT NULL, text_all TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'normal', scripts_json TEXT NOT NULL DEFAULT '[]', line_pos INTEGER, pub_reason TEXT NOT NULL DEFAULT '', pub_by TEXT NOT NULL DEFAULT '', pub_at INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS version_renumbers(id TEXT PRIMARY KEY, version_id TEXT NOT NULL, from_semver TEXT NOT NULL DEFAULT '', to_semver TEXT NOT NULL, reason TEXT NOT NULL DEFAULT '', by TEXT NOT NULL DEFAULT '', at_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS version_use_sel(unit_id TEXT NOT NULL, rendition_id TEXT NOT NULL, version_id TEXT NOT NULL, PRIMARY KEY(unit_id, rendition_id));
CREATE TABLE IF NOT EXISTS version_lang_mounts(unit_id TEXT NOT NULL, version_id TEXT NOT NULL, lang TEXT NOT NULL, state TEXT NOT NULL, updated_ms INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(unit_id, version_id, lang));
CREATE TABLE IF NOT EXISTS version_review_marks(version_id TEXT PRIMARY KEY, source TEXT NOT NULL DEFAULT 'manual', marked_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS indexes_tbl(id TEXT PRIMARY KEY, name TEXT NOT NULL, folder_id TEXT, group_id TEXT NOT NULL, maintainer TEXT NOT NULL, lifecycle TEXT NOT NULL DEFAULT 'active', scope TEXT NOT NULL DEFAULT 'company', created_ms INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '', seat INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS index_branches(index_id TEXT NOT NULL, name TEXT NOT NULL, head_commit TEXT, seq_fp TEXT NOT NULL DEFAULT '', seq_page_count INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0, created_by TEXT NOT NULL DEFAULT '', PRIMARY KEY(index_id, name));
CREATE TABLE IF NOT EXISTS index_commits(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, parent_id TEXT, merge_parent_id TEXT, author TEXT NOT NULL, message TEXT NOT NULL, created_ms INTEGER NOT NULL, entries_json TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS index_tags(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL, commit_id TEXT NOT NULL, seq_fp TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS exports(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, commit_id TEXT NOT NULL, tag TEXT, user_id TEXT NOT NULL, created_ms INTEGER NOT NULL, deck_hash TEXT NOT NULL, page_count INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'personal', deck_id TEXT NOT NULL DEFAULT '', manifest_json TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS attachments(id TEXT PRIMARY KEY, parent_type TEXT NOT NULL, parent_id TEXT NOT NULL, filename TEXT NOT NULL, hash TEXT NOT NULL, size INTEGER NOT NULL, uploader TEXT NOT NULL, created_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS version_tags(id TEXT PRIMARY KEY, version_id TEXT NOT NULL, dim TEXT NOT NULL, value TEXT NOT NULL, strength TEXT NOT NULL DEFAULT 'fits', author TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS showroom(id TEXT PRIMARY KEY, title TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', source_index_id TEXT, commit_id TEXT, submitted_by TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'pending', created_ms INTEGER NOT NULL, scope TEXT NOT NULL DEFAULT 'org_public', folder_id TEXT, canon_index_id TEXT, canon_commit_id TEXT);
CREATE TABLE IF NOT EXISTS showroom_pins(showroom_id TEXT NOT NULL, pos INTEGER NOT NULL, version_id TEXT NOT NULL, commit_id TEXT NOT NULL DEFAULT '', PRIMARY KEY(showroom_id, pos));
CREATE TABLE IF NOT EXISTS unit_publications(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, version_id TEXT NOT NULL DEFAULT '', page_id TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL, owner_id TEXT NOT NULL, decided_by TEXT NOT NULL, decided_ms INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL DEFAULT 'live');
CREATE TABLE IF NOT EXISTS submissions(id TEXT PRIMARY KEY, title TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', submitter_id TEXT NOT NULL, submitter_name TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'pending', note TEXT NOT NULL DEFAULT '', review_note TEXT NOT NULL DEFAULT '', reviewed_by TEXT NOT NULL DEFAULT '', reviewed_ms INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL, supersedes TEXT, source_index_id TEXT, landed_index_id TEXT, landed_showroom_id TEXT, entry_count INTEGER NOT NULL DEFAULT 0, page_count INTEGER NOT NULL DEFAULT 0, land_error TEXT NOT NULL DEFAULT '', manifest_json TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS review_events(id TEXT PRIMARY KEY, subject_kind TEXT NOT NULL, subject_id TEXT NOT NULL, gate TEXT NOT NULL, actor_id TEXT NOT NULL, actor_name TEXT NOT NULL, decision TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', versions_json TEXT NOT NULL DEFAULT '[]', at_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS trash_items(id TEXT PRIMARY KEY, kind TEXT NOT NULL, object_id TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '', deleted_by TEXT NOT NULL DEFAULT '', deleted_ms INTEGER NOT NULL DEFAULT 0, UNIQUE(kind, object_id));
CREATE TABLE IF NOT EXISTS assemblies(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL, entries_json TEXT NOT NULL, created_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS page_bindings(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, from_version_id TEXT NOT NULL, from_slot INTEGER NOT NULL, to_version_id TEXT NOT NULL, to_slot INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'manual', author TEXT NOT NULL, created_ms INTEGER NOT NULL, lang TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS pages(id TEXT PRIMARY KEY, fp TEXT NOT NULL, hash TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', desc TEXT NOT NULL DEFAULT '', text_fp TEXT NOT NULL DEFAULT '', loose_fp TEXT NOT NULL DEFAULT '', thumb_phash TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS page_aliases(loser_id TEXT PRIMARY KEY, winner_id TEXT NOT NULL, author TEXT NOT NULL, created_ms INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS page_variants(id TEXT PRIMARY KEY, page_id TEXT NOT NULL, fp TEXT NOT NULL, hash TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', desc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, text_fp TEXT NOT NULL DEFAULT '', loose_fp TEXT NOT NULL DEFAULT '', orig_created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS custom_groups(id TEXT PRIMARY KEY, name TEXT NOT NULL, owner_id TEXT NOT NULL, created_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS custom_group_members(group_id TEXT NOT NULL, user_id TEXT NOT NULL, PRIMARY KEY(group_id, user_id));
CREATE TABLE IF NOT EXISTS shares(id TEXT PRIMARY KEY, item_kind TEXT NOT NULL, item_id TEXT NOT NULL, title TEXT NOT NULL, from_user TEXT NOT NULL, target_kind TEXT NOT NULL, target_id TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, code TEXT NOT NULL DEFAULT '', expires_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS share_claims(share_id TEXT NOT NULL, user_id TEXT NOT NULL, claimed_ms INTEGER NOT NULL, PRIMARY KEY(share_id, user_id));
CREATE TABLE IF NOT EXISTS link_shares(token_hash TEXT PRIMARY KEY, title TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'deck', note TEXT NOT NULL DEFAULT '', from_user TEXT NOT NULL, file_hash TEXT NOT NULL, file_name TEXT NOT NULL DEFAULT '', size INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS library_entries(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, item_kind TEXT NOT NULL, item_id TEXT NOT NULL, title TEXT NOT NULL, folder TEXT NOT NULL DEFAULT '', added_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS profile_fields(user_id TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY(user_id, field));
CREATE TABLE IF NOT EXISTS company_profile(field TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pending_imports(id TEXT PRIMARY KEY, filename TEXT NOT NULL, stem TEXT NOT NULL DEFAULT '', deck_hash TEXT NOT NULL, folder_id TEXT, group_id TEXT NOT NULL DEFAULT '', author TEXT NOT NULL DEFAULT '', slide_count INTEGER NOT NULL DEFAULT 0, sections_json TEXT NOT NULL DEFAULT '', pages_json TEXT NOT NULL DEFAULT '[]', blocks_json TEXT NOT NULL DEFAULT '', grouped_json TEXT NOT NULL DEFAULT '[]', verified INTEGER, state TEXT NOT NULL DEFAULT 'splitting', error TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL DEFAULT 0, index_id TEXT, lease_pid INTEGER NOT NULL DEFAULT 0, lease_boot TEXT NOT NULL DEFAULT '', lease_ms INTEGER NOT NULL DEFAULT 0, index_folder_id TEXT, per_page INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS edit_locks(lock_key TEXT PRIMARY KEY, version_id TEXT NOT NULL, unit_id TEXT NOT NULL, rendition_id TEXT NOT NULL, entry_slot INTEGER NOT NULL DEFAULT -1, entry_page_id TEXT NOT NULL DEFAULT '', holder_pid INTEGER NOT NULL, holder_boot TEXT NOT NULL, started_ms INTEGER NOT NULL, beat_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS notifications(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, read INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT 'server');
CREATE TABLE IF NOT EXISTS notification_tombstones(server_id TEXT PRIMARY KEY, deleted_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS products(id TEXT PRIMARY KEY, name TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', cover_ref TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT 'personal', owner_id TEXT NOT NULL DEFAULT '', folder_id TEXT, created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL DEFAULT 0, sort INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'on');
CREATE TABLE IF NOT EXISTS product_folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, owner_id TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT 'personal', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS product_materials(id TEXT PRIMARY KEY, product_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '', url TEXT NOT NULL DEFAULT '', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS fragment_media(fragment_hash TEXT NOT NULL, media_hash TEXT NOT NULL, part_name TEXT NOT NULL, format TEXT NOT NULL, bytes INTEGER NOT NULL, width INTEGER NOT NULL DEFAULT 0, height INTEGER NOT NULL DEFAULT 0, max_disp_w_emu INTEGER NOT NULL DEFAULT 0, max_disp_h_emu INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(fragment_hash, media_hash, part_name));
CREATE TABLE IF NOT EXISTS media_derivatives(orig_hash TEXT NOT NULL, tier TEXT NOT NULL, derived_hash TEXT NOT NULL, format TEXT NOT NULL, quality INTEGER NOT NULL DEFAULT 0, orig_bytes INTEGER NOT NULL, derived_bytes INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY(orig_hash, tier));
CREATE TABLE IF NOT EXISTS media_inplace_log(orig_hash TEXT NOT NULL, new_hash TEXT NOT NULL, tier TEXT NOT NULL, quality INTEGER NOT NULL DEFAULT 0, orig_bytes INTEGER NOT NULL, new_bytes INTEGER NOT NULL, created_ms INTEGER NOT NULL, author TEXT NOT NULL DEFAULT '', PRIMARY KEY(orig_hash, new_hash));
CREATE INDEX IF NOT EXISTS idx_media_inplace_new ON media_inplace_log(new_hash);
CREATE TABLE IF NOT EXISTS client_installs(install_id TEXT PRIMARY KEY, first_seen_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL, last_ip TEXT NOT NULL DEFAULT '', app_version TEXT NOT NULL DEFAULT '', os TEXT NOT NULL DEFAULT '', last_username TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_client_installs_last_seen ON client_installs(last_seen_ms);
CREATE TABLE IF NOT EXISTS client_install_ips(install_id TEXT NOT NULL, ip TEXT NOT NULL, first_seen_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL, seen_count INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (install_id, ip));
CREATE TABLE IF NOT EXISTS object_names(kind TEXT NOT NULL, object_id TEXT NOT NULL, lang TEXT NOT NULL, name TEXT NOT NULL, updated_ms INTEGER NOT NULL, PRIMARY KEY(kind, object_id, lang));
";

pub struct Store {
    pub(crate) conn: Connection,
    pub(crate) root: PathBuf,
    /// The content-blob backend behind `file_put`/`file_get`
    /// (object-storage design, 2026-12-04): per-instance by
    /// design — `open` always installs the local backend and
    /// only the organization server swaps its own instance
    /// for a cloud one (`Store::replace_blob_backend`). The
    /// lock exists only for that swap; steady state is Arc
    /// clones under a read lock.
    pub(crate) blob: std::sync::RwLock<std::sync::Arc<dyn crate::blob::BlobStore>>,
}

impl Store {
    pub fn open(root: &Path) -> SResult<Store> {
        std::fs::create_dir_all(root.join("files")).map_err(|e| e.to_string())?;
        let conn = Connection::open(root.join("qimu.db")).map_err(db_err)?;
        // Concurrency posture (audit L5): several processes may
        // legitimately open one data directory (the server, the
        // CLI, a second Store in-process). Without a busy timeout
        // every write contention failed instantly with "database
        // is locked"; WAL lets readers and one writer coexist.
        // Multi-open §4.1: the wait is 30s, not 5 — with two
        // client windows on one library, a long write transaction
        // (import grouping, an index merge) on one side must not
        // fail the other side's ordinary edit; contention that
        // still outlasts 30s surfaces as DB_BUSY_MESSAGE and the
        // client throat retries it with backoff.
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(db_err)?;
        // WAL is load-bearing, not best-effort (dataconsist
        // audit F7): the concurrency posture above — readers
        // never waiting for a writer, the #106 read-only
        // assembly seat, the 30s busy window's sizing — all
        // assume WAL is actually in effect. This pragma used
        // to be fired with `let _ =`, so a failed switch
        // (another process holding the write lock at the exact
        // moment a fresh database needs its exclusive instant,
        // or a data directory on media without shared-memory
        // support) silently degraded the whole library to
        // DELETE rollback mode and surfaced later as random
        // DB_BUSY stalls with no log line naming the cause.
        // Set it, read it back, and refuse to open when the
        // database does not report WAL: a loud, explained
        // failure at startup beats a silent downgrade.
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_err)?;
        let journal_mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .map_err(db_err)?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "本地数据库无法启用 WAL 日志模式（当前为 {journal_mode}），已拒绝打开：请确认数据目录不在网络盘/同步盘等不支持共享内存的介质上，且没有其他进程独占该数据库，然后重试。"
            ));
        }
        // Durability posture, chosen deliberately (dataconsist
        // audit F7): synchronous=FULL. Under WAL the SQLite
        // default is NORMAL, which can lose the last committed
        // transactions on power loss / OS crash (the database
        // itself stays intact). This library is the user's own
        // work data in a local-first product, so every
        // committed transaction surviving a power cut beats
        // the write throughput NORMAL would buy; the slower
        // commits are the accepted cost.
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(db_err)?;
        conn.execute_batch(SCHEMA).map_err(db_err)?;
        crate::module_model::install(&conn).map_err(db_err)?;

        // Retired one-language trigger pair (user ruling
        // 2026-12-06, ahead of the phase-6 old-model cleanup):
        // versions_one_language_per_module_version_insert /
        // _update guarded the old model's version-set invariant
        // -- one member per language inside one numbered set.
        // The canonical model has no such set; it keeps one
        // page group per (version, language) by construction,
        // so the pair is no longer installed. Stock libraries
        // still carry the triggers in their schema (removing
        // the CREATE code alone would leave them firing), so
        // open drops them here, before any version-row write
        // below could trip them.
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS versions_one_language_per_module_version_insert;
             DROP TRIGGER IF EXISTS versions_one_language_per_module_version_update;",
        )
        .map_err(db_err)?;
        // Version-number uniqueness (audit L1), relaxed by
        // the binding same-number ruling (user, 2026-12-03):
        // bound counterpart versions SHARE one number, and a
        // bound pair can live inside ONE rendition (versions
        // of several languages under one form), so the old
        // UNIQUE index on (rendition, semver) would reject a
        // lawful matched publish outright. The index is
        // therefore dropped wherever the L1 round created it
        // and kept only as a plain lookup index. Uniqueness
        // is still enforced in code on every numbering path —
        // check_semver_free refuses duplicates at insert,
        // renumber and bump publish; the matched publish in
        // publish_working_draft is the single sanctioned
        // exception, gated on the holder being the binding
        // counterpart itself.
        let _ = conn.execute_batch(
            "DROP INDEX IF EXISTS idx_versions_rendition_semver;",
        );
        let _ = conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_versions_rendition_semver ON versions(rendition_id, major, minor, patch);",
        );
        // Drafts carry no number (user ruling 2026-12-03):
        // stock rows born under the old model — drafts that
        // reserved a number at birth — are stripped to the
        // empty-number encoding (semver '', parts -1, the
        // working draft's shape) in place; status, line_pos
        // and every other field stay. The strip is safe
        // because nothing references a draft BY number:
        // index/showroom pins hold version ids and only ever
        // land on published rows (status never regresses to
        // draft), follow-latest and the in-use derivation are
        // status-gated to normal rows, and the renumber
        // ledger is a by-id history that keeps its old
        // from/to strings as the audit trail of the old
        // model. Idempotent: rows already unnumbered do not
        // match the WHERE.
        let _ = conn.execute_batch(
            "UPDATE versions SET semver='', major=-1, minor=-1, patch=-1 WHERE status='draft' AND (semver<>'' OR major<>-1 OR minor<>-1 OR patch<>-1);",
        );
        // Sessions rebuild (org-model G1): guest sessions carry a
        // NULL user_id, which the original `user_id TEXT NOT NULL`
        // shape forbids, so a pre-G1 sessions table is rebuilt in
        // the new shape. Rows are preserved as kind='user';
        // last_seen_ms starts at the migration moment, so no
        // existing login is cut off by the new 30-day idle expiry
        // the day it lands — the window simply starts at upgrade.
        {
            let user_id_notnull: i64 = conn
                .query_row(
                    "SELECT \"notnull\" FROM pragma_table_info('sessions') WHERE name='user_id'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if user_id_notnull == 1 {
                // One transaction (audit L9): the previous
                // batch-by-batch rebuild could lose the whole
                // sessions table to a crash between DROP and
                // RENAME.
                let tx = conn.unchecked_transaction().map_err(db_err)?;
                tx.execute_batch(
                    "CREATE TABLE sessions_new(token TEXT PRIMARY KEY, user_id TEXT, created_ms INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'user', client_ip TEXT, last_seen_ms INTEGER NOT NULL DEFAULT 0);",
                )
                .map_err(db_err)?;
                tx.execute(
                    "INSERT INTO sessions_new(token, user_id, created_ms, kind, client_ip, last_seen_ms) SELECT token, user_id, created_ms, 'user', NULL, ?1 FROM sessions",
                    params![now_ms()],
                )
                .map_err(db_err)?;
                tx.execute_batch(
                    "DROP TABLE sessions; ALTER TABLE sessions_new RENAME TO sessions;",
                )
                .map_err(db_err)?;
                tx.commit().map_err(db_err)?;
            }
        }
        // migrations for databases created before these columns existed
        for (table, col, decl) in [
            ("exports", "deck_id", "TEXT NOT NULL DEFAULT ''"),
            ("exports", "manifest_json", "TEXT NOT NULL DEFAULT ''"),
            ("versions", "scripts_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("folders", "main_index_id", "TEXT"),
            ("folders", "scope", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "color", "TEXT"),
            ("folders", "note", "TEXT NOT NULL DEFAULT ''"),
            ("indexes_tbl", "note", "TEXT NOT NULL DEFAULT ''"),
            ("indexes_tbl", "seat", "INTEGER NOT NULL DEFAULT 0"),
            ("folders", "origin", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "owner_id", "TEXT"),
            ("index_branches", "source_index_id", "TEXT"),
            ("index_branches", "source_branch", "TEXT"),
            ("index_branches", "fork_commit_id", "TEXT"),
            ("showroom", "scope", "TEXT NOT NULL DEFAULT 'org_public'"),
            ("sessions", "kind", "TEXT NOT NULL DEFAULT 'user'"),
            ("sessions", "client_ip", "TEXT"),
            ("sessions", "last_seen_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("sessions", "install_id", "TEXT"),
            ("showroom", "review_note", "TEXT NOT NULL DEFAULT ''"),
            ("showroom", "reviewed_by", "TEXT NOT NULL DEFAULT ''"),
            ("showroom", "reviewed_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("shares", "note", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "code", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "expires_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("page_bindings", "from_page_id", "TEXT NOT NULL DEFAULT ''"),
            ("page_bindings", "to_page_id", "TEXT NOT NULL DEFAULT ''"),
            ("page_bindings", "lang", "TEXT NOT NULL DEFAULT ''"),
            ("page_bindings", "sort", "INTEGER NOT NULL DEFAULT 0"),
            ("showroom_pins", "commit_id", "TEXT NOT NULL DEFAULT ''"),
            ("users", "must_change_password", "INTEGER NOT NULL DEFAULT 0"),
            ("pages", "desc", "TEXT NOT NULL DEFAULT ''"),
            ("pages", "text_fp", "TEXT NOT NULL DEFAULT ''"),
            ("pages", "loose_fp", "TEXT NOT NULL DEFAULT ''"),
            ("pages", "thumb_phash", "TEXT NOT NULL DEFAULT ''"),
            ("page_variants", "loose_fp", "TEXT NOT NULL DEFAULT ''"),
            ("pages", "created_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("products", "status", "TEXT NOT NULL DEFAULT 'on'"),
            ("units", "sort", "INTEGER NOT NULL DEFAULT 0"),
            ("versions", "line_pos", "INTEGER"),
            ("versions", "pub_reason", "TEXT NOT NULL DEFAULT ''"),
            ("versions", "pub_by", "TEXT NOT NULL DEFAULT ''"),
            ("versions", "pub_at", "INTEGER NOT NULL DEFAULT 0"),
            ("versions", "published_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("versions", "lang", "TEXT NOT NULL DEFAULT ''"),
            ("index_branches", "seq_fp", "TEXT NOT NULL DEFAULT ''"),
            ("index_branches", "seq_page_count", "INTEGER NOT NULL DEFAULT 0"),
            ("index_branches", "created_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("index_branches", "created_by", "TEXT NOT NULL DEFAULT ''"),
            ("index_tags", "seq_fp", "TEXT NOT NULL DEFAULT ''"),
            ("index_commits", "merge_parent_id", "TEXT"),
            ("showroom", "folder_id", "TEXT"),
            ("showroom", "canon_index_id", "TEXT"),
            ("showroom", "canon_commit_id", "TEXT"),
            ("folders", "dept_id", "TEXT"),
            ("submissions", "folder_id", "TEXT"),
            ("submissions", "folder_name", "TEXT NOT NULL DEFAULT ''"),
            ("submissions", "scope", "TEXT NOT NULL DEFAULT 'org_public'"),
            ("pending_imports", "index_id", "TEXT"),
            ("pending_imports", "lease_pid", "INTEGER NOT NULL DEFAULT 0"),
            ("pending_imports", "lease_boot", "TEXT NOT NULL DEFAULT ''"),
            ("pending_imports", "lease_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("pending_imports", "index_folder_id", "TEXT"),
            ("pending_imports", "per_page", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let has: bool = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .and_then(|mut s| {
                    let rows = s.query_map([], |r| r.get::<_, String>(1))?;
                    Ok(rows
                        .collect::<Result<Vec<_>, _>>()?
                        .iter()
                        .any(|n| n == col))
                })
                .unwrap_or(false);
            if !has {
                conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {decl}"))
                    .map_err(db_err)?;
            }
        }
        // Two-gate review chain (relay-model DESIGN §2.3):
        // the single historical `pending` state word splits
        // into pending_dept / pending_admin. Every stock row
        // in `pending` was waiting on a super admin — which
        // is exactly the admin gate — so the rename is
        // lossless: no row changes queue, reviewer or
        // meaning. Idempotent: renamed rows no longer match.
        conn.execute(
            "UPDATE submissions SET state='pending_admin' WHERE state='pending'",
            [],
        )
        .map_err(db_err)?;
        conn.execute(
            "UPDATE showroom SET state='pending_admin' WHERE state='pending'",
            [],
        )
        .map_err(db_err)?;
        // published_ms backfill (snapshot design §1.5-A, closed
        // by this column): rows that were already published
        // before the column existed carry no stamp; the best
        // possible approximation is the row creation time —
        // exactly the key the as-of resolution used before the
        // column — so no historical snapshot result changes.
        // 'normal' and 'recalled' are the states the as-of
        // resolution treats as published; a 'rejected' row's
        // publish history is not asserted here (restore_version
        // stamps it if it ever returns to normal). Idempotent:
        // stamped rows no longer match, so later opens no-op.
        conn.execute(
            "UPDATE versions SET published_ms = created_ms WHERE published_ms = 0 AND status IN ('normal', 'recalled')",
            [],
        )
        .map_err(db_err)?;
        // Version-language inheritance (per-version language
        // model, user ruling 2026-12-03): the language truth
        // moves from the rendition row to the version row, so
        // stock versions inherit the language their rendition
        // currently carries — under the old model that was
        // the whole line's language, so no visible behavior
        // changes at the move. The same UPDATE is the birth-
        // stamp safety net: a version row any insert path
        // forgot to stamp heals here instead of staying
        // permanently empty. Idempotent: only empty rows
        // match, so later opens no-op.
        conn.execute(
            "UPDATE versions SET lang = (SELECT lang FROM renditions WHERE renditions.id = versions.rendition_id) WHERE lang = ''",
            [],
        )
        .map_err(db_err)?;

        let store = Store {
            conn,
            root: root.to_path_buf(),
            blob: std::sync::RwLock::new(std::sync::Arc::new(crate::blob::LocalBlobStore::new(
                root,
            ))),
        };
        store.backfill_folder_scopes()?;
        // Product folders move into the shared folders table
        // (left-sidebar convergence, user ruling 2026-12-05):
        // idempotent — the legacy table is drained by the move,
        // so later opens find nothing to carry over.
        store.migrate_product_folders()?;
        // The page-entity migration is best-effort by design
        // (audit N6): a content-layer failure in one version, or
        // a transient DB error inside the migration, must never
        // make the whole library unopenable — un-migrated
        // versions keep reading through the fragment fallback.
        if let Err(e) = store.migrate_page_entities() {
            eprintln!("page entity migration skipped: {e}");
        }
        // Index sequence fingerprints (fingerprint dedup phase
        // 1): the same best-effort posture — a library whose old
        // indexes cannot be resolved yet must still open; an
        // unresolvable head/tag keeps an empty seq_fp and
        // simply never matches an import.
        if let Err(e) = store.backfill_index_seq_fps() {
            eprintln!("index seq_fp backfill skipped: {e}");
        }
        // Page loose-signal backfill (fingerprint dedup,
        // suspected duplicates): the same best-effort posture —
        // pages whose stored packages cannot be read keep
        // empty signals and simply stay out of pairing.
        if let Err(e) = store.backfill_page_loose_signals() {
            eprintln!("page loose-signal backfill skipped: {e}");
        }
        // Legacy provisional-mark migration (merge model
        // rework, user ruling 2026-12-05 01:32): entries a
        // pre-rework draft-route merge left FOLLOWING a
        // survivor under a ProvisionalWait mark are
        // converted to identity following — each now pins
        // the very draft it waited for (or, when that draft
        // is gone, simply loses the mark) — because the
        // provisional mechanism itself is retired and
        // nothing else will ever settle a mark again. The
        // same best-effort posture as the passes around it:
        // a library whose migration cannot run must still
        // open; the migration is idempotent, so a later
        // open finishes it.
        if let Err(e) = store.migrate_legacy_provisional_marks("系统") {
            eprintln!("legacy provisional migration skipped: {e}");
        }
        // Base-language table baseline (user ruling
        // 2026-12-05 01:37): a library with no stored table
        // yet gets its initial one generated from the
        // content list's standing order, silently (the initial
        // build is not a round of new languages and raises
        // no notice). Best-effort like its neighbours.
        if let Err(e) = store.sync_base_languages() {
            eprintln!("base language sync skipped: {e}");
        }
        // Submission staging orphan sweep (data-consistency
        // audit F10, 2026-12-04): staging directories whose
        // submission row never existed (crash between stage
        // and insert) or whose row is already terminal are
        // invisible to every row-driven cleanup. The sweep
        // is filesystem-only, grace-gated and best-effort by
        // contract (it logs and never fails), so it sits in
        // this tier as a plain call; on stores that never
        // staged a submission the staging root simply does
        // not exist and the call is a no-op.
        store.sweep_orphan_submission_staging(now_ms());
        // Orphan file sweep (data-consistency audit F9):
        // the file store's reclamation pass, throttled to
        // once a day per library and best-effort in the
        // same posture — a library whose sweep cannot run
        // must still open; the files simply wait for the
        // next open.
        if let Err(e) = store.maybe_sweep_orphan_files() {
            eprintln!("file gc skipped: {e}");
        }
        Ok(store)
    }

    /// Open the same library on an independent READ-ONLY
    /// connection (106 freeze fix, 2026-12-02; diagnosis
    /// qimu-106hang2): the seat for pure-read assembly that must
    /// not queue behind the process's serializing store Mutex —
    /// under WAL a reader never waits for a writer, so an
    /// editor open stops inheriting the lock holder's worst
    /// step (a contended lazy-split step can hold the main
    /// connection's transaction for the full busy window).
    ///
    /// Deliberately NOT `Store::open`: no schema batch and no
    /// migrations run here (both write), and no journal_mode
    /// pragma is issued — WAL is a persistent property of the
    /// database file, already set by the main open. The busy
    /// timeout matches the main connection's 30s, so a read
    /// that does meet a checkpoint waits on the same terms as
    /// every other call. Read-only also means exactly that:
    /// SQLite refuses any write on this connection, so an
    /// assembly path can never mutate through it.
    ///
    /// Standing assumption: the main connection in the same
    /// process holds the database open (a LocalStore exists
    /// before any reader is opened), so the WAL shared-memory
    /// file is present and current for this connection to
    /// attach to.
    pub fn open_readonly(root: &Path) -> SResult<Store> {
        let conn = Connection::open_with_flags(
            root.join("qimu.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(db_err)?;
        Ok(Store {
            conn,
            root: root.to_path_buf(),
            blob: std::sync::RwLock::new(std::sync::Arc::new(crate::blob::LocalBlobStore::new(
                root,
            ))),
        })
    }

    /// One-time scope assignment for folder rows that predate
    /// sidebar isolation (scope = ''). Evidence first, over the
    /// folder's whole subtree: a subtree homing indexes belongs
    /// to the index tree, one homing content units to the
    /// content tree; a subtree homing both follows its folder's
    /// own weight (a designated main index or the majority kind,
    /// ties to index). A subtree homing nothing is assigned to
    /// the showroom tree — an empty folder holds no content, so
    /// nothing is lost whichever tree lists it. Rows are never
    /// deleted and only '' rows are touched, so a folder ends up
    /// in exactly one tree.
    fn backfill_folder_scopes(&self) -> SResult<()> {
        let folders = self.list_folders()?;
        if !folders.iter().any(|f| f.scope.is_empty()) {
            return Ok(());
        }
        let homes = |sql: &str| -> SResult<std::collections::HashMap<String, i64>> {
            let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows.into_iter().collect())
        };
        let idx_homes = homes(
            "SELECT folder_id, COUNT(*) FROM indexes_tbl WHERE folder_id IS NOT NULL GROUP BY folder_id",
        )?;
        let unit_homes = homes(
            "SELECT folder_id, COUNT(*) FROM units WHERE folder_id IS NOT NULL GROUP BY folder_id",
        )?;
        let mut children: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for f in &folders {
            if let Some(p) = &f.parent_id {
                children.entry(p.clone()).or_default().push(f.id.clone());
            }
        }
        // Subtree homing totals (indexes, units); the depth cap
        // keeps a broken parent cycle from looping forever.
        fn subtree_totals(
            id: &str,
            children: &std::collections::HashMap<String, Vec<String>>,
            idx_homes: &std::collections::HashMap<String, i64>,
            unit_homes: &std::collections::HashMap<String, i64>,
            depth: usize,
        ) -> (i64, i64) {
            let mut totals = (
                idx_homes.get(id).copied().unwrap_or(0),
                unit_homes.get(id).copied().unwrap_or(0),
            );
            if depth >= 64 {
                return totals;
            }
            if let Some(kids) = children.get(id) {
                for kid in kids {
                    let (i, u) =
                        subtree_totals(kid, children, idx_homes, unit_homes, depth + 1);
                    totals.0 += i;
                    totals.1 += u;
                }
            }
            totals
        }
        for f in &folders {
            if !f.scope.is_empty() {
                continue;
            }
            let (i, u) = subtree_totals(&f.id, &children, &idx_homes, &unit_homes, 0);
            let scope = match (i > 0, u > 0) {
                (true, false) => "index",
                (false, true) => "content",
                (true, true) => {
                    if f.main_index_id.is_some() || i >= u {
                        "index"
                    } else {
                        "content"
                    }
                }
                (false, false) => "showroom",
            };
            self.conn
                .execute(
                    "UPDATE folders SET scope=?2 WHERE id=?1 AND scope=''",
                    params![f.id, scope],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

// ==================== indexes (Git-like repos) ====================

impl Store {
    fn row_to_index(r: &rusqlite::Row) -> rusqlite::Result<IndexRec> {
        Ok(IndexRec {
            id: r.get(0)?,
            name: r.get(1)?,
            folder_id: r.get(2)?,
            group_id: r.get(3)?,
            maintainer: r.get(4)?,
            lifecycle: r.get(5)?,
            scope: r.get(6)?,
            created_ms: r.get(7)?,
            note: r.get(8)?,
            seat: r.get(9)?,
        })
    }

    const INDEX_COLS: &'static str =
        "id, name, folder_id, group_id, maintainer, lifecycle, scope, created_ms, note, seat";

    pub fn rename_index(&self, id: &str, name: &str, lang: Option<&str>) -> SResult<()> {
        if self.object_base_name("index", id)?.is_none() {
            return Err("索引不存在".into());
        }
        self.set_object_name("index", id, name, lang)
    }

    /// Set (or clear, with an empty string) the index's note
    /// （备注）, edited in place in the detail page's backbar.
    pub fn set_index_note(&self, id: &str, note: &str) -> SResult<()> {
        let n = self
            .conn
            .execute("UPDATE indexes_tbl SET note=?2 WHERE id=?1", params![id, note])
            .map_err(db_err)?;
        if n == 0 {
            return Err("索引不存在".into());
        }
        Ok(())
    }

    /// Create an index. `folder_id` None means the index's home is
    /// 未分类 — the system collection of folder-less indexes
    /// (indexes_tbl.folder_id IS NULL), and it is the default home
    /// of every new index: the server handler and the client's
    /// local dispatch both funnel into this function, so the
    /// default is identical on both paths. Callers pass an explicit
    /// folder only when the user created the index from inside
    /// that folder.
    pub fn create_index(
        &self,
        name: &str,
        folder_id: Option<&str>,
        group_id: &str,
        maintainer: &str,
        scope: &str,
        entries: Vec<IndexEntry>,
    ) -> SResult<IndexRec> {
        self.create_index_with_message(
            name,
            folder_id,
            group_id,
            maintainer,
            scope,
            "创建索引",
            entries,
        )
    }

    /// create_index with a caller-chosen initial commit
    /// message (the import flow labels the index it builds
    /// for a deck 「导入自 {文件名}」; every other caller
    /// keeps 「创建索引」 via create_index).
    pub fn create_index_with_message(
        &self,
        name: &str,
        folder_id: Option<&str>,
        group_id: &str,
        maintainer: &str,
        scope: &str,
        message: &str,
        entries: Vec<IndexEntry>,
    ) -> SResult<IndexRec> {
        self.check_home_folder(folder_id, "index", "索引")?;
        let id = new_id("idx");
        self.conn
            .execute(
                "INSERT INTO indexes_tbl(id, name, folder_id, group_id, maintainer, lifecycle, scope, created_ms) VALUES(?1,?2,?3,?4,?5,'active',?6,?7)",
                params![id, name, folder_id, group_id, maintainer, scope, now_ms()],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO index_branches(index_id, name, head_commit, created_ms, created_by) VALUES(?1,'main',NULL,?2,?3)",
                params![id, now_ms(), maintainer],
            )
            .map_err(db_err)?;
        self.create_commit(&id, "main", maintainer, message, entries)?;
        self.get_index(&id)
    }

    pub fn get_index(&self, id: &str) -> SResult<IndexRec> {
        self.conn
            .query_row(
                &format!("SELECT {} FROM indexes_tbl WHERE id=?1", Self::INDEX_COLS),
                params![id],
                Self::row_to_index,
            )
            .map_err(db_err)
    }

    pub fn list_indexes(&self, visible: Option<&HashSet<String>>) -> SResult<Vec<IndexRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {} FROM indexes_tbl ORDER BY name",
                Self::INDEX_COLS
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_index)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let trashed = self.trashed_ids("index")?;
        let rows: Vec<IndexRec> = rows
            .into_iter()
            .filter(|i| !trashed.contains(&i.id))
            .collect();
        Ok(match visible {
            None => rows,
            Some(set) => rows
                .into_iter()
                .filter(|i| set.contains(&i.group_id))
                .collect(),
        })
    }

    pub fn set_index_lifecycle(&self, id: &str, lifecycle: &str) -> SResult<()> {
        // Lifecycle is a closed vocabulary (audit L2): anything
        // else would strand the index outside the state machine
        // its readers match on.
        if !matches!(lifecycle, "active" | "history" | "void") {
            return Err(format!("未知的索引生命周期：{lifecycle}"));
        }
        let n = self
            .conn
            .execute(
                "UPDATE indexes_tbl SET lifecycle=?2 WHERE id=?1",
                params![id, lifecycle],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("索引不存在".into());
        }
        Ok(())
    }

    pub fn branch_head(&self, index_id: &str, branch: &str) -> SResult<Option<String>> {
        // A missing branch row is a legitimate None (the branch
        // has no commits yet — or does not exist; callers that
        // must tell the two apart, like create_commit, check
        // existence separately). A database error is NOT
        // (audit M6): the old `.ok()` folded both into None,
        // which let create_commit report success for a commit
        // no branch head would ever point at.
        let head: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT head_commit FROM index_branches WHERE index_id=?1 AND name=?2",
                params![index_id, branch],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(head.flatten())
    }

    pub fn list_branches(&self, index_id: &str) -> SResult<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM index_branches WHERE index_id=?1 ORDER BY name")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![index_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Create a branch off `from_branch`, recording the
    /// derivation time and the operator (`author` follows
    /// the same display-name convention as create_commit's
    /// author) so the lineage face can show who derived
    /// what, when.
    pub fn create_branch(
        &self,
        index_id: &str,
        name: &str,
        from_branch: &str,
        author: &str,
    ) -> SResult<()> {
        let inserted = self.conn.execute(
            "INSERT INTO index_branches(index_id, name, head_commit, source_index_id, source_branch, fork_commit_id, seq_fp, seq_page_count, created_ms, created_by)
             SELECT index_id, ?2, head_commit, index_id, name, head_commit, seq_fp, seq_page_count, ?4, ?5
             FROM index_branches WHERE index_id=?1 AND name=?3",
            params![index_id, name, from_branch, now_ms(), author],
        ).map_err(db_err)?;
        if inserted == 0 {
            return Err("来源分支不存在".into());
        }
        Ok(())
    }

    /// `create_branch` with an explicit fork point (the
    /// lineage face's 「从此派生」 on a version node): the new
    /// branch's head is the given commit instead of the
    /// source branch's current head, and the recorded fork
    /// point is that commit, so the relationship graph groups
    /// the branch under the version it forked from. The
    /// commit must belong to the source branch. Without a
    /// commit this is exactly `create_branch`. The stored
    /// seq_fp is recomputed for the new head (refresh absorbs
    /// its own failures, as after a commit).
    pub fn create_branch_at(
        &self,
        index_id: &str,
        name: &str,
        from_branch: &str,
        from_commit: Option<&str>,
        author: &str,
    ) -> SResult<()> {
        let Some(commit) = from_commit else {
            return self.create_branch(index_id, name, from_branch, author);
        };
        let belongs = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM index_commits WHERE id=?1 AND index_id=?2 AND branch=?3",
                params![commit, index_id, from_branch],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)?
            > 0;
        if !belongs {
            return Err("分叉提交不存在或不属于来源分支".into());
        }
        let inserted = self.conn.execute(
            "INSERT INTO index_branches(index_id, name, head_commit, source_index_id, source_branch, fork_commit_id, seq_fp, seq_page_count, created_ms, created_by)
             SELECT index_id, ?2, ?4, index_id, name, ?4, '', 0, ?5, ?6
             FROM index_branches WHERE index_id=?1 AND name=?3",
            params![index_id, name, from_branch, commit, now_ms(), author],
        ).map_err(db_err)?;
        if inserted == 0 {
            return Err("来源分支不存在".into());
        }
        let _ = self.refresh_branch_seq(index_id, name);
        Ok(())
    }

    pub fn index_graph(&self, index_id: &str) -> SResult<IndexGraph> {
        let mut branches = self
            .conn
            .prepare(
                "SELECT name, head_commit, source_index_id, source_branch, fork_commit_id, created_ms, created_by
             FROM index_branches WHERE index_id=?1 ORDER BY name <> 'main', rowid",
            )
            .map_err(db_err)?;
        let branches = branches
            .query_map(params![index_id], |row| {
                Ok(IndexBranchLineage {
                    name: row.get(0)?,
                    head_commit: row.get(1)?,
                    source_index_id: row.get(2)?,
                    source_branch: row.get(3)?,
                    fork_commit_id: row.get(4)?,
                    created_ms: row.get(5)?,
                    created_by: row.get(6)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut commits = self
            .conn
            .prepare(
                "SELECT id, branch, message FROM index_commits WHERE index_id=?1 ORDER BY rowid",
            )
            .map_err(db_err)?;
        let commits = commits
            .query_map(params![index_id], |row| {
                Ok(IndexGraphCommit {
                    id: row.get(0)?,
                    branch: row.get(1)?,
                    message: row.get(2)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(IndexGraph {
            branches,
            commits,
            tags: self.list_tags(index_id)?,
        })
    }

    /// Move an index into a folder; `folder_id` None moves it into
    /// 未分类 (folder_id set to NULL).
    pub fn move_index_to_folder(&self, id: &str, folder_id: Option<&str>) -> SResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        if let Some(folder_id) = folder_id {
            // Existence AND scope (audit N3): create_index gates
            // the home folder through check_home_folder; moving
            // an index is the same home change and must hold the
            // same line, or the index lands in another surface's
            // tree and vanishes from the index walls.
            let scope: Option<String> = tx
                .query_row(
                    "SELECT scope FROM folders WHERE id=?1",
                    params![folder_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(db_err)?;
            match scope {
                None => return Err("目标文件夹不存在".into()),
                Some(s) if s == "index" => {}
                Some(s) => {
                    let area = match s.as_str() {
                        "showroom" => "演示·公共",
                        "library" => "演示·我的",
                        "inbox" => "演示·分享",
                        "content" => "页面",
                        _ => "其他",
                    };
                    return Err(format!(
                        "索引不能移到这个文件夹下：该文件夹属于「{area}」目录"
                    ));
                }
            }
        }
        if tx
            .execute(
                // The seat clears with the home change: a seat
                // is only meaningful inside the group it was
                // numbered in, so the index joins its new group
                // unseated (at its end) until that group's next
                // reseat renumbers it in.
                "UPDATE indexes_tbl SET folder_id=?2, seat=0 WHERE id=?1",
                params![id, folder_id],
            )
            .map_err(db_err)?
            == 0
        {
            return Err("索引不存在".into());
        }
        tx.execute(
            "UPDATE folders SET main_index_id=NULL WHERE main_index_id=?1 AND id IS NOT ?2",
            params![id, folder_id],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)
    }

    /// Reseat a batch of indexes inside their shared home
    /// folder group (index overview drag reorder, user ruling
    /// 2026-12-02 — `move_units`' surgery narrowed to one
    /// group, with no rehome): the batch, taken in the group's
    /// current display sequence, is lifted out and reinserted
    /// in front of `before_id` (None = the group's end; a
    /// before_id inside the batch or outside the group seats
    /// the batch at the end, move_units' caliber). The group's
    /// members are then renumbered 1..n along the new order;
    /// no other group's seats are touched, because the
    /// overview reads seats only within a folder partition.
    /// Every id must exist and share one home group — a
    /// cross-folder batch is a rehome, not a reseat, and is
    /// refused whole rather than half-applied.
    ///
    /// The group's display sequence is the overview's own
    /// within-group order — seated members by seat, the
    /// unseated in list order behind them — except the
    /// main-index-first rule, which is a display overlay the
    /// wall reapplies on every render and seats never encode:
    /// dragging the main index records a seat like any other,
    /// and the overlay still pins it to its group's head.
    pub fn reseat_indexes(&self, ids: &[String], before_id: Option<&str>) -> SResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let all = self.list_indexes(None)?;
        // Group key of an index: its home folder's id, "" for
        // the folder-less root group (a dangling folder id is
        // its own key — the overview partition groups it the
        // same way).
        let key_of = |i: &IndexRec| -> String { i.folder_id.clone().unwrap_or_default() };
        let want: HashSet<&String> = ids.iter().collect();
        if all.iter().filter(|i| want.contains(&i.id)).count() != want.len() {
            return Err("要重排的索引不存在".into());
        }
        let first = all
            .iter()
            .find(|i| want.contains(&i.id))
            .ok_or_else(|| "要重排的索引不存在".to_string())?;
        let group = key_of(first);
        // The group's current display sequence.
        let mut members: Vec<&IndexRec> =
            all.iter().filter(|i| key_of(i) == group).collect();
        members.sort_by_key(|i| (i.seat == 0, i.seat));
        // The batch in that same sequence (the caller's id
        // order is not trusted — move_units' discipline).
        let batch: Vec<String> = members
            .iter()
            .filter(|i| want.contains(&i.id))
            .map(|i| i.id.clone())
            .collect();
        if batch.len() != want.len() {
            // Every named index exists (checked above) but
            // some live in another group: a cross-folder batch
            // is a rehome, not a reseat.
            return Err("只能在同一文件夹内重排索引".into());
        }
        let mut seq: Vec<String> = members.iter().map(|i| i.id.clone()).collect();
        seq.retain(|x| !batch.contains(x));
        let pos = before_id
            .and_then(|b| seq.iter().position(|x| x == b))
            .unwrap_or(seq.len());
        for (off, id) in batch.iter().enumerate() {
            seq.insert(pos + off, id.clone());
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for (idx, iid) in seq.iter().enumerate() {
            tx.execute(
                "UPDATE indexes_tbl SET seat=?2 WHERE id=?1",
                params![iid, (idx + 1) as i64],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn create_english_index(
        &self,
        source: &IndexRec,
        source_branch: &str,
        source_commit: &str,
        name: &str,
        maintainer: &str,
        entries: Vec<IndexEntry>,
    ) -> SResult<IndexRec> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let derived = self.create_index(
            name,
            source.folder_id.as_deref(),
            &source.group_id,
            maintainer,
            &source.scope,
            entries,
        )?;
        tx.execute(
            "UPDATE index_branches SET source_index_id=?2, source_branch=?3, fork_commit_id=?4
             WHERE index_id=?1 AND name='main'",
            params![derived.id, source.id, source_branch, source_commit],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(derived)
    }

    pub fn create_commit(
        &self,
        index_id: &str,
        branch: &str,
        author: &str,
        message: &str,
        entries: Vec<IndexEntry>,
    ) -> SResult<CommitRec> {
        // Creation-time language stamps (user ruling
        // 2026-12-03): entries entering a commit without a
        // stamp are stamped from the version they are
        // created against, so follow-latest anchors on the
        // line the entry was born on. The merge plumbing
        // (`create_commit_with_merge_parent`) deliberately
        // does NOT stamp: merged entries keep the stamps
        // they were written with, and stock entries keep
        // the birth-language fallback.
        let mut entries = entries;
        for entry in &mut entries {
            self.stamp_entry_lang(entry);
        }
        self.create_commit_with_merge_parent(index_id, branch, author, message, entries, None)
    }

    fn create_commit_with_merge_parent(
        &self,
        index_id: &str,
        branch: &str,
        author: &str,
        message: &str,
        entries: Vec<IndexEntry>,
        merge_parent_id: Option<&str>,
    ) -> SResult<CommitRec> {
        // Existence first (audit M6): committing to an index or
        // branch that does not exist used to insert an orphan
        // commit, update zero branch rows and still report
        // success — the save looked done and was unreachable.
        if self.get_index(index_id).is_err() {
            return Err("索引不存在".into());
        }
        let branch_exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_branches WHERE index_id=?1 AND name=?2)",
                params![index_id, branch],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if !branch_exists {
            return Err("分支不存在".into());
        }
        let parent = self.branch_head(index_id, branch)?;
        let id = new_id("cmt");
        let rec = CommitRec {
            id: id.clone(),
            index_id: index_id.into(),
            branch: branch.into(),
            parent_id: parent.clone(),
            merge_parent_id: merge_parent_id.map(str::to_string),
            author: author.into(),
            message: message.into(),
            created_ms: now_ms(),
            entries,
        };
        // Insert + head update atomically: a crash between
        // them used to leave the same orphan commit. When the
        // caller already runs inside a transaction
        // (land_submission, create_english_index), join it —
        // a nested BEGIN would fail outright.
        let write = |conn: &Connection| -> SResult<()> {
            conn.execute(
                "INSERT INTO index_commits(id, index_id, branch, parent_id, merge_parent_id, author, message, created_ms, entries_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    rec.id,
                    rec.index_id,
                    rec.branch,
                    rec.parent_id,
                    rec.merge_parent_id,
                    rec.author,
                    rec.message,
                    rec.created_ms,
                    serde_json::to_string(&rec.entries).unwrap_or_default()
                ],
            )
            .map_err(db_err)?;
            let n = conn
                .execute(
                    "UPDATE index_branches SET head_commit=?3 WHERE index_id=?1 AND name=?2",
                    params![index_id, branch, id],
                )
                .map_err(db_err)?;
            if n == 0 {
                return Err("分支不存在".into());
            }
            Ok(())
        };
        if self.conn.is_autocommit() {
            let tx = self.conn.unchecked_transaction().map_err(db_err)?;
            write(&tx)?;
            tx.commit().map_err(db_err)?;
        } else {
            write(&self.conn)?;
        }
        // Sequence fingerprint maintenance (fingerprint dedup
        // phase 1): the branch head just moved, so its stored
        // seq_fp follows. Pure bookkeeping — refresh absorbs
        // its own failures (an unresolvable sequence stores
        // empty and never matches), so this cannot fail the
        // commit.
        let _ = self.refresh_branch_seq(index_id, branch);
        Ok(rec)
    }

    pub fn get_commit(&self, id: &str) -> SResult<CommitRec> {
        self.conn
            .query_row(
                "SELECT id, index_id, branch, parent_id, merge_parent_id, author, message, created_ms, entries_json FROM index_commits WHERE id=?1",
                params![id],
                |r| {
                    let entries_json: String = r.get(8)?;
                    Ok(CommitRec {
                        id: r.get(0)?,
                        index_id: r.get(1)?,
                        branch: r.get(2)?,
                        parent_id: r.get(3)?,
                        merge_parent_id: r.get(4)?,
                        author: r.get(5)?,
                        message: r.get(6)?,
                        created_ms: r.get(7)?,
                        entries: serde_json::from_str(&entries_json).unwrap_or_default(),
                    })
                },
            )
            .map_err(db_err)
    }

    /// Ancestor commit IDs of `commit_id` in BFS DAG order (following both
    /// `parent_id` and `merge_parent_id`), starting with `commit_id` itself.
    pub fn ancestors(&self, commit_id: &str) -> SResult<Vec<String>> {
        self.ancestors_with_amends(commit_id, &SimGraph::default())
    }

    /// `ancestors`, but commit ids unknown to the store may be answered
    /// from `sim`. The batch merge preview replays a serial merge queue
    /// in memory before anything is written, so the target head after
    /// step N is a commit that does not exist yet; without this the
    /// next step could not trace its way back to a real common base
    /// and would fall back to the fork point of the whole queue,
    /// re-raising conflicts already adjudicated one step earlier.
    fn ancestors_with_amends(&self, commit_id: &str, sim: &SimGraph) -> SResult<Vec<String>> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        seen.insert(commit_id.to_string());
        queue.push_back(commit_id.to_string());
        while let Some(cid) = queue.pop_front() {
            let parents: Vec<String> = match sim.parents.get(&cid) {
                Some(ps) => ps.clone(),
                None => {
                    let c = self.get_commit(&cid)?;
                    [c.parent_id, c.merge_parent_id].into_iter().flatten().collect()
                }
            };
            out.push(cid);
            for next in parents {
                if seen.insert(next.clone()) {
                    queue.push_back(next);
                }
            }
            if out.len() > 2000 {
                // Silent truncation made merge_base quietly
                // miss the true common ancestor and report a
                // wall of phantom conflicts (audit L4); an
                // explicit error is the honest failure mode.
                return Err("提交祖先链超过 2000 层，无法完整遍历".into());
            }
        }
        Ok(out)
    }

    /// Nearest common ancestor of two commits (the fork point), if any.
    pub fn merge_base(&self, a: &str, b: &str) -> SResult<Option<String>> {
        self.merge_base_with_amends(a, b, &SimGraph::default())
    }

    fn merge_base_with_amends(
        &self,
        a: &str,
        b: &str,
        sim: &SimGraph,
    ) -> SResult<Option<String>> {
        let b_set: std::collections::HashSet<String> =
            self.ancestors_with_amends(b, sim)?.into_iter().collect();
        for cand in self.ancestors_with_amends(a, sim)? {
            if b_set.contains(&cand) {
                return Ok(Some(cand));
            }
        }
        Ok(None)
    }

    /// Entry-level three-way merge preview (§3.10): `ours` = the target
    /// branch head, `theirs` = the source branch head, base = fork point.
    /// Entries are keyed by (unit, rendition, occurrence) so a block used
    /// twice merges instance by instance. One-sided changes merge
    /// automatically; two-sided changes to the same entry are conflicts
    /// for a human to adjudicate — slide content is never merged.
    pub fn preview_merge(
        &self,
        index_id: &str,
        from_branch: &str,
        into_branch: &str,
    ) -> SResult<MergePreview> {
        let from_head = self
            .branch_head(index_id, from_branch)?
            .ok_or_else(|| format!("分支 {from_branch} 尚无提交"))?;
        let into_head = self
            .branch_head(index_id, into_branch)?
            .ok_or_else(|| format!("分支 {into_branch} 尚无提交"))?;
        let base_id = self.merge_base(&from_head, &into_head)?;
        let base_entries = match &base_id {
            Some(b) => self.get_commit(b)?.entries,
            None => Vec::new(),
        };
        let ours = self.get_commit(&into_head)?.entries;
        let theirs = self.get_commit(&from_head)?.entries;
        let (merged, auto_changes, conflicts) = compute_merge(&base_entries, &ours, &theirs, None);
        let mut unit_names = std::collections::HashMap::new();
        let mut rendition_labels = std::collections::HashMap::new();
        for entry in base_entries.iter().chain(ours.iter()).chain(theirs.iter()) {
            if !unit_names.contains_key(&entry.unit_id.0) {
                if let Ok(u) = self.get_unit(&entry.unit_id.0) {
                    unit_names.insert(entry.unit_id.0.clone(), u.name);
                }
            }
            if !rendition_labels.contains_key(&entry.rendition_id.0) {
                if let Ok(r) = self.get_rendition(&entry.rendition_id.0) {
                    let label = if r.lang.is_empty() {
                        r.form
                    } else {
                        format!("{} · {}", r.form, r.lang)
                    };
                    rendition_labels.insert(entry.rendition_id.0.clone(), label);
                }
            }
        }
        Ok(MergePreview {
            base_commit: base_id,
            from_head,
            into_head,
            clean: conflicts.is_empty(),
            merged,
            auto_changes,
            conflicts,
            unit_names,
            rendition_labels,
        })
    }

    /// Execute a merge: applies the three-way merge, filling conflicts
    /// from `resolutions` (key -> `"ours"` | `"theirs"`).
    pub fn execute_merge(
        &self,
        index_id: &str,
        from_branch: &str,
        into_branch: &str,
        author: &str,
        resolutions: &std::collections::HashMap<String, String>,
    ) -> SResult<CommitRec> {
        let mapped: std::collections::HashMap<String, MergeResolution> = resolutions
            .iter()
            .map(|(k, v)| (k.clone(), MergeResolution::Side(v.clone())))
            .collect();
        self.execute_merge_resolved(index_id, from_branch, into_branch, author, &mapped)
    }

    /// Execute a merge supporting `"ours"`, `"theirs"`, or manual
    /// per-entry `IndexEntry` resolutions. Fails listing any conflict
    /// left unresolved or invalid. Creates the merge commit on the target
    /// branch; the source head is recorded in the commit message.
    pub fn execute_merge_resolved(
        &self,
        index_id: &str,
        from_branch: &str,
        into_branch: &str,
        author: &str,
        resolutions: &std::collections::HashMap<String, MergeResolution>,
    ) -> SResult<CommitRec> {
        let preview = self.preview_merge(index_id, from_branch, into_branch)?;
        if preview.from_head == preview.into_head {
            return Err("两个分支指向同一提交，无需合并".into());
        }
        if preview.base_commit.as_deref() == Some(preview.from_head.as_str()) {
            return Err("来源分支的提交已全部合入目标分支，无需重复合并".into());
        }
        let mut normalized = resolutions.clone();
        for (key, res) in &mut normalized {
            if let MergeResolution::Entry(entry) = res {
                let rend = self.get_rendition(&entry.rendition_id.0)?;
                if rend.unit_id != entry.unit_id.0 {
                    return Err(format!("冲突条目 {key} 所选形态不属于该内容块"));
                }
                if let EntryPolicy::Locked { version_id } = &entry.policy {
                    let ver = self.get_version(&version_id.0)?;
                    if ver.rendition_id != entry.rendition_id.0 {
                        return Err(format!("冲突条目 {key} 所选版本不属于所选形态"));
                    }
                    if entry
                        .locked_semver
                        .as_deref()
                        .is_none_or(|s| s.is_empty())
                    {
                        entry.locked_semver = Some(ver.semver.clone());
                    }
                }
            }
        }
        let base_entries = match &preview.base_commit {
            Some(b) => self.get_commit(b)?.entries,
            None => Vec::new(),
        };
        let ours = self.get_commit(&preview.into_head)?.entries;
        let theirs = self.get_commit(&preview.from_head)?.entries;
        let (merged, _, conflicts) =
            compute_merge(&base_entries, &ours, &theirs, Some(&normalized));
        if !conflicts.is_empty() {
            let keys: Vec<&str> = conflicts.iter().map(|c| c.key.as_str()).collect();
            return Err(format!("仍有未裁决的冲突条目：{}", keys.join("、")));
        }
        self.create_commit_with_merge_parent(
            index_id,
            into_branch,
            author,
            &format!(
                "合并分支 {from_branch}（源提交 {}）",
                &preview.from_head[..preview.from_head.len().min(12)]
            ),
            merged,
            Some(&preview.from_head),
        )
    }

    /// Entries of a commit id that may live only in the batch preview's
    /// `sim` overlay.
    fn entries_of_sim(&self, commit_id: &str, sim: &SimGraph) -> SResult<Vec<IndexEntry>> {
        match sim.entries.get(commit_id) {
            Some(e) => Ok(e.clone()),
            None => Ok(self.get_commit(commit_id)?.entries),
        }
    }

    /// Preview merging a queue of source branches into `into_branch`,
    /// replayed serially (§3.3 batch merge): step N merges into the
    /// result of step N−1, exactly like Git's serial merge queue. Two
    /// branches touching different entries therefore merge clean one
    /// after another; two branches touching the same entry stop the
    /// queue at the later one instead of letting it silently overwrite
    /// the earlier, already-accepted merge.
    ///
    /// Nothing is written: steps are simulated in memory, so the whole
    /// queue can be shown ("branch 1 clean, branch 2 conflicts on X")
    /// before a single commit exists.
    pub fn preview_merge_batch(
        &self,
        index_id: &str,
        from_branches: &[String],
        into_branch: &str,
    ) -> SResult<MergeBatchPreview> {
        let into_head = self
            .branch_head(index_id, into_branch)?
            .ok_or_else(|| format!("分支 {into_branch} 尚无提交"))?;
        let mut sim = SimGraph::default();
        let mut sim_head = into_head.clone();
        let mut sim_entries = self.get_commit(&into_head)?.entries;
        let mut steps: Vec<MergeBatchStep> = Vec::new();
        let mut skipped: Vec<MergeBatchSkip> = Vec::new();
        let mut blocked_at: Option<usize> = None;
        let mut broken = false;

        for from in from_branches {
            if broken {
                let at = blocked_at.map(|i| i + 1).unwrap_or(0);
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: format!("队列在第 {at} 个分支处中断，尚未预览"),
                });
                continue;
            }
            if from == into_branch {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "与目标分支相同".into(),
                });
                continue;
            }
            let Some(from_head) = self.branch_head(index_id, from)? else {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "源分支尚无提交".into(),
                });
                continue;
            };
            if from_head == sim_head {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "与目标分支当前提交相同".into(),
                });
                continue;
            }
            let base_id = self.merge_base_with_amends(&from_head, &sim_head, &sim)?;
            if base_id.as_deref() == Some(from_head.as_str()) {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "提交已全部合入目标分支".into(),
                });
                continue;
            }
            let base_entries = match &base_id {
                Some(b) => self.entries_of_sim(b, &sim)?,
                None => Vec::new(),
            };
            let theirs = self.get_commit(&from_head)?.entries;
            let (merged, auto_changes, conflicts) =
                compute_merge(&base_entries, &sim_entries, &theirs, None);
            let clean = conflicts.is_empty();
            steps.push(MergeBatchStep {
                from_branch: from.clone(),
                from_head: from_head.clone(),
                into_head: sim_head.clone(),
                base_commit: base_id,
                clean,
                merged: merged.clone(),
                auto_changes,
                conflicts,
            });
            if !clean {
                blocked_at = Some(steps.len() - 1);
                broken = true;
                continue;
            }
            // The state a later step merges into: a virtual two-parent
            // commit, so its ancestors stay traceable for merge_base.
            let vid = format!("sim-merge-{}", steps.len());
            sim.parents
                .insert(vid.clone(), vec![sim_head.clone(), from_head.clone()]);
            sim.entries.insert(vid.clone(), merged.clone());
            sim_head = vid;
            sim_entries = merged;
        }

        let mut unit_names = std::collections::HashMap::new();
        let mut rendition_labels = std::collections::HashMap::new();
        for step in &steps {
            for entry in step
                .merged
                .iter()
                .chain(step.auto_changes.iter().flat_map(|c| {
                    [c.base.as_ref(), c.ours.as_ref(), c.theirs.as_ref()].into_iter().flatten()
                }))
                .chain(step.conflicts.iter().flat_map(|c| {
                    [c.base.as_ref(), c.ours.as_ref(), c.theirs.as_ref()].into_iter().flatten()
                }))
            {
                if !unit_names.contains_key(&entry.unit_id.0) {
                    if let Ok(u) = self.get_unit(&entry.unit_id.0) {
                        unit_names.insert(entry.unit_id.0.clone(), u.name);
                    }
                }
                if !rendition_labels.contains_key(&entry.rendition_id.0) {
                    if let Ok(r) = self.get_rendition(&entry.rendition_id.0) {
                        let label = if r.lang.is_empty() {
                            r.form
                        } else {
                            format!("{} · {}", r.form, r.lang)
                        };
                        rendition_labels.insert(entry.rendition_id.0.clone(), label);
                    }
                }
            }
        }

        Ok(MergeBatchPreview {
            into_branch: into_branch.to_string(),
            into_head,
            clean: blocked_at.is_none(),
            steps,
            blocked_at,
            skipped,
            unit_names,
            rendition_labels,
        })
    }

    /// Execute a serial merge queue: every source branch merges into the
    /// result of the previous one, all inside a single transaction. A
    /// conflict anywhere rolls the whole queue back — the target branch
    /// either receives every clean merge or none of them, never a
    /// half-landed queue whose base assumptions no longer hold.
    ///
    /// `resolutions` is keyed by source branch, then by conflict entry
    /// key, so two branches conflicting on the same entry can be
    /// adjudicated independently.
    pub fn execute_merge_batch(
        &self,
        index_id: &str,
        from_branches: &[String],
        into_branch: &str,
        author: &str,
        resolutions: &std::collections::HashMap<
            String,
            std::collections::HashMap<String, MergeResolution>,
        >,
    ) -> SResult<MergeBatchOutcome> {
        if from_branches.is_empty() {
            return Err("合并队列为空".into());
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let mut commits = Vec::new();
        let mut skipped = Vec::new();
        for from in from_branches {
            if from == into_branch {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "与目标分支相同".into(),
                });
                continue;
            }
            let Some(from_head) = self.branch_head(index_id, from)? else {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "源分支尚无提交".into(),
                });
                continue;
            };
            // Re-read the target head every step: the previous merge
            // advanced it, and that is exactly the state this step must
            // merge into (serial queue, not parallel overlays).
            let into_head = self
                .branch_head(index_id, into_branch)?
                .ok_or_else(|| format!("分支 {into_branch} 尚无提交"))?;
            if from_head == into_head {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "与目标分支当前提交相同".into(),
                });
                continue;
            }
            if self.merge_base(&from_head, &into_head)?.as_deref() == Some(from_head.as_str()) {
                skipped.push(MergeBatchSkip {
                    branch: from.clone(),
                    reason: "提交已全部合入目标分支".into(),
                });
                continue;
            }
            let empty = std::collections::HashMap::new();
            let res = resolutions.get(from).unwrap_or(&empty);
            let c = self
                .execute_merge_resolved(index_id, from, into_branch, author, res)
                .map_err(|e| format!("合入「{from}」失败：{e}"))?;
            commits.push(c);
        }
        let into_head = self.branch_head(index_id, into_branch)?.unwrap_or_default();
        tx.commit().map_err(db_err)?;
        Ok(MergeBatchOutcome {
            commits,
            into_head,
            skipped,
        })
    }

    /// Commit history of a branch, newest first (walks the parent chain).
    pub fn list_commits(&self, index_id: &str, branch: &str) -> SResult<Vec<CommitRec>> {
        let mut out = Vec::new();
        let mut cur = self.branch_head(index_id, branch)?;
        while let Some(cid) = cur {
            let c = self.get_commit(&cid)?;
            cur = c.parent_id.clone();
            out.push(c);
            if out.len() > 500 {
                break;
            }
        }
        Ok(out)
    }

    pub fn create_tag(&self, index_id: &str, branch: &str, name: &str) -> SResult<IndexTagRec> {
        // One name, one tag (audit L8): a duplicate (index,
        // branch, name) would let a publisher silently re-point
        // what "the published version" means, since readers pick
        // among same-named tags by list order.
        let dup: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM index_tags WHERE index_id=?1 AND branch=?2 AND name=?3",
                params![index_id, branch, name],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if dup > 0 {
            return Err(format!("标签「{name}」已存在"));
        }
        let head = self.branch_head(index_id, branch)?.ok_or("分支尚无提交")?;
        let id = new_id("tag");
        self.conn
            .execute(
                "INSERT INTO index_tags(id, index_id, branch, name, commit_id) VALUES(?1,?2,?3,?4,?5)",
                params![id, index_id, branch, name, head],
            )
            .map_err(db_err)?;
        // Sequence fingerprint maintenance (fingerprint dedup
        // phase 1): the tag pins this head, so it carries the
        // head's sequence fingerprint from birth.
        let _ = self.refresh_tag_seq(&id);
        Ok(IndexTagRec {
            id,
            index_id: index_id.into(),
            branch: branch.into(),
            name: name.into(),
            commit_id: head,
        })
    }

    pub fn list_tags(&self, index_id: &str) -> SResult<Vec<IndexTagRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, index_id, branch, name, commit_id FROM index_tags WHERE index_id=?1 ORDER BY rowid DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![index_id], |r| {
                Ok(IndexTagRec {
                    id: r.get(0)?,
                    index_id: r.get(1)?,
                    branch: r.get(2)?,
                    name: r.get(3)?,
                    commit_id: r.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The resolved page-fingerprint sequence of one commit
    /// (fingerprint dedup phase 1, design §4.1): entries in
    /// order, each resolved through the same path the export
    /// funnel uses (`resolve_entry_version` +
    /// `excerpt_positions`), page fingerprints in resolved
    /// order. An entry that resolves to no version fails the
    /// whole computation — callers treat that as "no
    /// sequence": the stored seq_fp stays empty and the index
    /// never matches an import (missed reports over false
    /// alarms).
    pub fn commit_page_fps(&self, commit_id: &str) -> SResult<Vec<String>> {
        let commit = self.get_commit(commit_id)?;
        let mut fps = Vec::new();
        for e in &commit.entries {
            let version = self
                .resolve_entry_version(e)?
                .ok_or_else(|| "条目无法解析到版本".to_string())?;
            match &e.excerpt_slots {
                Some(slots) => {
                    for pos in excerpt_positions(&version, slots) {
                        if let Some(p) = version.pages.get(pos) {
                            fps.push(p.fp.clone());
                        }
                    }
                }
                None => fps.extend(version.pages.iter().map(|p| p.fp.clone())),
            }
        }
        Ok(fps)
    }

    /// Recompute and store one branch head's sequence
    /// fingerprint. Any failure (no head yet, an unresolvable
    /// entry) stores the empty fingerprint instead of
    /// propagating: seq bookkeeping must never fail the write
    /// that moved the head.
    // pub(crate): the merge-rebind undo / redo (store_misc)
    // moves a branch head in place inside its own
    // transaction and refreshes the fingerprint once the
    // transaction has committed and the world it resolves
    // against stands restored.
    pub(crate) fn refresh_branch_seq(&self, index_id: &str, branch: &str) -> SResult<()> {
        let (seq_fp, count) = match self.branch_head(index_id, branch)? {
            Some(head) => match self.commit_page_fps(&head) {
                Ok(fps) => (seq_fp_of_fps(&fps), fps.len() as i64),
                Err(_) => (String::new(), 0),
            },
            None => (String::new(), 0),
        };
        self.conn
            .execute(
                "UPDATE index_branches SET seq_fp=?3, seq_page_count=?4 WHERE index_id=?1 AND name=?2",
                params![index_id, branch, seq_fp, count],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// refresh_branch_seq for one tag row (tags store only
    /// the fingerprint; a hit's page count is recomputed on
    /// read).
    fn refresh_tag_seq(&self, tag_id: &str) -> SResult<()> {
        let commit_id: Option<String> = self
            .conn
            .query_row(
                "SELECT commit_id FROM index_tags WHERE id=?1",
                params![tag_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        let seq_fp = match commit_id {
            Some(cid) => match self.commit_page_fps(&cid) {
                Ok(fps) => seq_fp_of_fps(&fps),
                Err(_) => String::new(),
            },
            None => String::new(),
        };
        self.conn
            .execute(
                "UPDATE index_tags SET seq_fp=?2 WHERE id=?1",
                params![tag_id, seq_fp],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Store::open backfill: every branch head / tag whose
    /// seq_fp is still empty gets one recomputation pass.
    /// Per-row failures are absorbed by the refresh helpers
    /// (they store empty), so one unresolvable old index can
    /// block neither the rest nor the open itself.
    fn backfill_index_seq_fps(&self) -> SResult<()> {
        let branches: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT index_id, name FROM index_branches WHERE seq_fp='' AND head_commit IS NOT NULL")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        for (index_id, branch) in &branches {
            let _ = self.refresh_branch_seq(index_id, branch);
        }
        let tag_ids: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM index_tags WHERE seq_fp=''")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        for tag_id in &tag_ids {
            let _ = self.refresh_tag_seq(tag_id);
        }
        Ok(())
    }

    /// Whole-deck duplicate lookup (fingerprint dedup phase
    /// 1, design §4.2): active, non-trashed indexes whose
    /// branch head or any published tag carries exactly this
    /// page-sequence fingerprint. Heads are reported before
    /// tags (the head is what a re-import collides with
    /// today; a tag hit means the released version is the
    /// same deck), each group oldest first — the caller
    /// presents the first hit.
    pub fn find_indexes_by_seq_fp(&self, seq_fp: &str) -> SResult<Vec<IndexSeqMatch>> {
        if seq_fp.is_empty() {
            return Ok(Vec::new());
        }
        let trashed = self.trashed_ids("index")?;
        let mut out = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT i.id, i.name, i.created_ms, b.name, b.seq_page_count FROM index_branches b JOIN indexes_tbl i ON i.id = b.index_id WHERE b.seq_fp=?1 AND i.lifecycle='active' ORDER BY i.created_ms, i.id")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![seq_fp], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (index_id, name, created_ms, branch, count) in rows {
                if trashed.contains(&index_id) {
                    continue;
                }
                out.push(IndexSeqMatch {
                    index_id,
                    index_name: name,
                    created_ms,
                    page_count: count,
                    branch,
                    tag_name: None,
                });
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare("SELECT i.id, i.name, i.created_ms, t.branch, t.name, t.commit_id FROM index_tags t JOIN indexes_tbl i ON i.id = t.index_id WHERE t.seq_fp=?1 AND i.lifecycle='active' ORDER BY i.created_ms, i.id")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![seq_fp], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (index_id, name, created_ms, branch, tag_name, commit_id) in rows {
                if trashed.contains(&index_id) {
                    continue;
                }
                let page_count = self
                    .commit_page_fps(&commit_id)
                    .map(|fps| fps.len() as i64)
                    .unwrap_or(0);
                out.push(IndexSeqMatch {
                    index_id,
                    index_name: name,
                    created_ms,
                    page_count,
                    branch,
                    tag_name: Some(tag_name),
                });
            }
        }
        Ok(out)
    }

    /// The rendition's birth language, code-normalized,
    /// Chinese when unset: the language-line identity the
    /// per-version language model kept for a rendition —
    /// the value a brand-new version is stamped with and
    /// the value an empty version stamp falls back to. It
    /// anchors follow-latest resolution for entries that
    /// carry no language stamp of their own (everything
    /// written before `IndexEntry.lang` existed); stamped
    /// entries anchor on their stamp instead
    /// (`resolve_entry_version`).
    pub(crate) fn entry_line_lang(&self, rendition_id: &str) -> String {
        let code = lang_code_of(
            &self
                .get_rendition(rendition_id)
                .map(|r| r.lang)
                .unwrap_or_default(),
        );
        if code.is_empty() {
            "zh".to_string()
        } else {
            code
        }
    }

    /// Fill an entry's language stamp if it does not carry
    /// one yet (creation-time stamping, user ruling
    /// 2026-12-03): the stamp records the language of the
    /// version the entry is created against — for a locked
    /// entry its pinned version; for a follow-latest entry
    /// the rendition's newest published version, the version
    /// follow-latest would show at creation time (falling
    /// back to the rendition's birth language while nothing
    /// is published). An entry that already carries a stamp
    /// keeps it verbatim: re-committing an existing entry
    /// never re-anchors it. Runs on every non-merge commit
    /// ingestion (`create_commit`); the merge plumbing
    /// deliberately bypasses it, so merged history keeps
    /// the stamps it was written with.
    pub(crate) fn stamp_entry_lang(&self, entry: &mut IndexEntry) {
        if !entry.lang.trim().is_empty() {
            return;
        }
        entry.lang = match &entry.policy {
            crate::model::EntryPolicy::Locked { version_id } => {
                self.binding_lang_of(&version_id.0)
            }
            crate::model::EntryPolicy::FollowLatest => self
                .list_versions(&entry.rendition_id.0)
                .ok()
                .and_then(|versions| {
                    versions
                        .into_iter()
                        .find(|v| v.status == "normal")
                        .map(|v| self.binding_lang_of(&v.id))
                })
                .unwrap_or_else(|| self.entry_line_lang(&entry.rendition_id.0)),
        };
    }

    /// Resolve an index entry to the version it currently points at.
    /// Follow-latest → newest PUBLISHED version of the entry's
    /// language line; locked → the locked one,
    /// with deletion substitution (nearest surviving version of the same
    /// rendition, searching upward from the locked number).
    /// Substitution candidates are formally published (normal)
    /// versions only (pin audit N1): a draft never substitutes
    /// for a locked or pinned version — when no published
    /// candidate exists the entry resolves to nothing rather than
    /// drifting onto unreviewed content.
    pub fn resolve_entry_version(&self, entry: &IndexEntry) -> SResult<Option<VersionRec>> {
        let versions = self.list_versions(&entry.rendition_id.0)?;
        let surviving: Vec<VersionRec> = versions
            .into_iter()
            .filter(|v| v.status != "recalled")
            .collect();
        match &entry.policy {
            // Follow-latest follows PUBLISHED versions only
            // (audit M2): a draft is by definition "not yet
            // formally published", so a newer draft must never
            // become what an entry, an export or a guest sees
            // merely by existing. (The locked arm's deletion
            // substitution is likewise restricted to published
            // versions — see below; the direct locked hit is an
            // explicit pin and keeps resolving as pinned.)
            crate::model::EntryPolicy::FollowLatest => {
                // Language narrowing (user ruling 2026-12-03,
                // the #20.1.1 two-layer fix): follow-latest
                // stays on the entry's own language line — the
                // newest published version whose effective
                // language matches the entry's line anchor.
                // The anchor is the entry's own language stamp
                // when it carries one (entries are stamped at
                // creation with the language of the version
                // they were created against, so an entry born
                // on a non-birth line follows THAT line); an
                // unstamped entry — everything written before
                // the stamp existed — anchors on the
                // rendition's birth language
                // (`entry_line_lang`), the standing fallback.
                // Candidates compare by effective language,
                // the `binding_lang_of` caliber: the version's
                // own stamp, the rendition's birth language
                // while the stamp is empty, Chinese when
                // unset — so an empty stamp on stock data
                // never pushes a version off its own line.
                // When no same-language published version
                // survives, the entry resolves to nothing,
                // exactly as a rendition with no published
                // version at all does today — never a silent
                // cross-language landing.
                //
                // One caliber with the presentation layer
                // (pin-by-number model, user ruling
                // 2026-12-05 13:51): the head is read off
                // `language_line_head` — the module-wide
                // (form-scoped) line head the switch
                // resolution calls for ANY presented
                // language — with the entry's own language
                // as the presentation. Home consumers never
                // see a substitute: the marked fallback to
                // another language's head is a presentation
                // act (the switch layer's), and a module
                // holding nothing in the anchor language
                // resolves to nothing here, as above.
                let stamped = lang_code_of(&entry.lang);
                let anchor = if stamped.is_empty() {
                    self.entry_line_lang(&entry.rendition_id.0)
                } else {
                    stamped
                };
                let head = self
                    .get_rendition(&entry.rendition_id.0)
                    .ok()
                    .and_then(|r| {
                        self.language_line_head(&r.unit_id, &r.form, &anchor)
                    });
                Ok(head)
            }
            crate::model::EntryPolicy::Locked { version_id } => {
                if let Some(v) = surviving.iter().find(|v| v.id == version_id.0) {
                    return Ok(Some(v.clone()));
                }
                // Identity fallback (merge model, user
                // ruling 2026-12-05 01:29 — the as-of
                // resolver's standing rule, now the current
                // resolver's too): a pin names a version ID,
                // and the row may stand outside the entry's
                // rendition — moved into a twin rendition by
                // a merge, or named across renditions by a
                // switched view's quick-strip pick, which
                // pins the NUMBER the pick stands in (user
                // ruling 2026-12-05 13:51) and lands on
                // whichever row of the number's set the user
                // clicked. While the row itself survives,
                // the pin resolves to it — never to a
                // substitute inside a rendition the row no
                // longer stands in. A trashed row reads as
                // gone (get_version is trash-blind, so the
                // overlay is checked explicitly, as the
                // as-of resolver does), and a recalled row
                // does not land a pin on the current face —
                // the as-of face is the one that shows
                // recalled pins as they were.
                if let Ok(v) = self.get_version(&version_id.0) {
                    let trashed = self.trashed_ids("version")?;
                    if v.status != "recalled" && !trashed.contains(&v.id) {
                        return Ok(Some(v));
                    }
                }
                // deletion substitution over published versions
                // only: nearest normal version at or above the
                // locked display number, else the latest normal
                // one, else nothing.
                let published: Vec<VersionRec> = surviving
                    .into_iter()
                    .filter(|v| v.status == "normal")
                    .collect();
                if let Some(ls) = &entry.locked_semver {
                    if let Ok(want) = SemVer::parse(ls) {
                        let mut above: Vec<(SemVer, &VersionRec)> = published
                            .iter()
                            .filter_map(|v| {
                                SemVer::parse(&v.semver)
                                    .ok()
                                    .filter(|s| *s >= want)
                                    .map(|s| (s, v))
                            })
                            .collect();
                        above.sort_by_key(|(s, _)| *s);
                        if let Some((_, v)) = above.first() {
                            return Ok(Some((*v).clone()));
                        }
                    }
                }
                Ok(published.into_iter().next())
            }
        }
    }

    /// As-of resolution for the historical snapshot wall
    /// (snapshot design §1.3): what `resolve_entry_version`
    /// would have returned at `as_of_ms` (a commit's creation
    /// time), computed from what survives today.
    ///
    /// Follow-latest → the newest published version that
    /// already existed at `as_of_ms`, in the same list order
    /// that defines "latest" for the current resolution. A
    /// version published by then but recalled since still
    /// counts — it WAS the live one at that moment (the
    /// snapshot face badges it 已撤回 from its current
    /// status). Drafts / working / rejected never count:
    /// they were never published content.
    ///
    /// Locked → the pinned version itself while its row
    /// survives (a pin is explicit; no time filter applies).
    /// A pin recalled since still resolves — the face badges
    /// it 已撤回 — where the current resolution substitutes
    /// on recall: the snapshot shows the moment as it was.
    /// Once the row is gone (delete_version, trash purge,
    /// unit dissolve), deletion substitution runs over the
    /// versions that existed at `as_of_ms` — the same rule
    /// as the current resolution (nearest published at or
    /// above the locked display number, else the latest
    /// published), restricted to the as-of candidate set.
    ///
    /// The as-of key is the version's `published_ms` stamp
    /// (design §1.5-A, closed): every transition into a
    /// published state stamps the moment it happened, so a
    /// draft created before `as_of_ms` but published after it
    /// no longer counts as existing. Rows that predate the
    /// column were backfilled at Store::open with their
    /// `created_ms` (the best approximation that exists for
    /// them, and exactly the old key, so their snapshot
    /// results are unchanged). A stamp of 0 means the row has
    /// never been published and never counts here.
    pub fn resolve_entry_version_at(
        &self,
        entry: &IndexEntry,
        as_of_ms: i64,
    ) -> SResult<Option<VersionRec>> {
        let versions = self.list_versions(&entry.rendition_id.0)?;
        // The publish stamps ride along in a side map: the
        // VersionRec row shape stays untouched, only this
        // as-of resolution keys on the stamp.
        let stamps: std::collections::HashMap<String, i64> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, published_ms FROM versions WHERE rendition_id=?1",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![entry.rendition_id.0], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(db_err)?;
            rows.collect::<Result<_, _>>().map_err(db_err)?
        };
        let pub_at = |v: &VersionRec| stamps.get(&v.id).copied().unwrap_or(0);
        match &entry.policy {
            crate::model::EntryPolicy::FollowLatest => Ok(versions
                .into_iter()
                .find(|v| {
                    let p = pub_at(v);
                    p > 0
                        && p <= as_of_ms
                        && (v.status == "normal" || v.status == "recalled")
                })),
            crate::model::EntryPolicy::Locked { version_id } => {
                if let Some(v) = versions.iter().find(|v| v.id == version_id.0) {
                    return Ok(Some(v.clone()));
                }
                // Identity fallback (merge model rework,
                // user ruling 2026-12-05 01:29): a pin names
                // a version ID, and a merge may have moved
                // that row out of the entry's rendition —
                // re-homed into the surviving module under
                // a twin rendition when its (form, language)
                // pair collided there. While the row itself
                // survives ANYWHERE, the historical pin
                // resolves to it — in particular to the
                // DRAFT a merged source version became,
                // never to nothing merely because the row
                // now stands unpublished in another
                // rendition (the presenting face badges it
                // 草稿 from its current status). Only a
                // truly gone row falls through to the as-of
                // substitution below. A trashed row reads
                // as gone here, exactly as it does in the
                // rendition list above (get_version is
                // trash-blind, so the overlay is checked
                // explicitly).
                if let Ok(v) = self.get_version(&version_id.0) {
                    let trashed = self.trashed_ids("version")?;
                    if !trashed.contains(&v.id) {
                        return Ok(Some(v));
                    }
                }
                let published: Vec<VersionRec> = versions
                    .into_iter()
                    .filter(|v| {
                        let p = pub_at(v);
                        p > 0 && p <= as_of_ms && v.status == "normal"
                    })
                    .collect();
                if let Some(ls) = &entry.locked_semver {
                    if let Ok(want) = SemVer::parse(ls) {
                        let mut above: Vec<(SemVer, &VersionRec)> = published
                            .iter()
                            .filter_map(|v| {
                                SemVer::parse(&v.semver)
                                    .ok()
                                    .filter(|s| *s >= want)
                                    .map(|s| (s, v))
                            })
                            .collect();
                        above.sort_by_key(|(s, _)| *s);
                        if let Some((_, v)) = above.first() {
                            return Ok(Some((*v).clone()));
                        }
                    }
                }
                Ok(published.into_iter().next())
            }
        }
    }

    /// The as-of version line of one rendition (snapshot
    /// design §1.3): the versions that stood as published
    /// content at `as_of_ms`, in `list_versions` order
    /// (number descending — newest first). The candidate
    /// rule is `resolve_entry_version_at`'s own: the
    /// version's `published_ms` stamp is set and not
    /// after the moment, and its status is normal or
    /// recalled (a version published by then but recalled
    /// since WAS live at that moment). Drafts / working /
    /// rejected never count — they were never published
    /// content — and a version first published after the
    /// moment never counts either: the line is the
    /// rendition's past, never its present, so a caller
    /// filling a historical face from it cannot leak a
    /// later version into an earlier moment.
    ///
    /// `present_id` names the one version the caller is
    /// presenting from this line (a locked pin — which
    /// the as-of resolution itself returns regardless of
    /// the time filter — or a language counterpart picked
    /// by the standing-number rule, whose line may have
    /// been added after the moment): it rides the line
    /// even when its own stamp falls outside the window,
    /// so the presenting face can always mark what is on
    /// screen. It only ever admits a row of this very
    /// rendition (the list it filters), never a stranger.
    pub fn version_line_at(
        &self,
        rendition_id: &str,
        as_of_ms: i64,
        present_id: Option<&str>,
    ) -> SResult<Vec<VersionRec>> {
        let versions = self.list_versions(rendition_id)?;
        // The publish stamps ride along in a side map, as
        // in `resolve_entry_version_at`: the VersionRec
        // row shape stays untouched.
        let stamps: std::collections::HashMap<String, i64> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, published_ms FROM versions WHERE rendition_id=?1",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![rendition_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(db_err)?;
            rows.collect::<Result<_, _>>().map_err(db_err)?
        };
        Ok(versions
            .into_iter()
            .filter(|v| {
                if present_id == Some(v.id.as_str()) {
                    return true;
                }
                let p = stamps.get(&v.id).copied().unwrap_or(0);
                p > 0 && p <= as_of_ms && (v.status == "normal" || v.status == "recalled")
            })
            .collect())
    }
}

#[cfg(test)]
mod version_management_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-version-management-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', '标准版', 'zh');",
            )
            .unwrap();
        (store, root)
    }

    fn insert_version(store: &Store, id: &str, rendition_id: &str, semver: &str, status: &str) {
        let parts = SemVer::parse(semver)
            .ok()
            .map(|parsed| {
                (
                    semver_part(parsed.major),
                    semver_part(parsed.minor),
                    semver_part(parsed.patch),
                )
            })
            .unwrap_or((-1, 0, 0));
        store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES(?1,?2,?3,?4,?5,?6,1,'tester','original',1,'',0,'[]',?7,'zh')",
                params![id, rendition_id, semver, parts.0, parts.1, parts.2, status],
            )
            .unwrap();
    }

    /// An unnumbered draft row in the canonical encoding
    /// (semver '', parts -1/-1/-1) — the only shape a draft
    /// is born in since the 2026-12-03 ruling.
    fn insert_unnumbered(store: &Store, id: &str, rendition_id: &str) {
        store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES(?1,?2,'',-1,-1,-1,1,'tester','original',1,'',0,'[]','draft','zh')",
                params![id, rendition_id],
            )
            .unwrap();
    }

    #[test]
    fn working_publish_uses_selected_segment_and_removes_the_draft() {
        for (bump, expected) in [
            ("major", "3.0.0"),
            ("minor", "2.4.0"),
            ("patch", "2.3.5"),
        ] {
            let (store, root) = store();
            insert_version(&store, "head", "r1", "2.3.4", "normal");
            insert_version(&store, "working", "r1", "", "working");
            let published = store
                .publish_working_draft("working", "", "tester", Some(bump), None)
                .unwrap();
            assert_eq!(published.id, "working");
            assert_eq!(published.semver, expected);
            assert_eq!(published.status, "normal");
            assert!(store.working_version("r1").unwrap().is_none());
            drop(store);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    // Drafts take their number at publish (user ruling
    // 2026-12-03): the fixture's draft row still carries a
    // legacy reserved number (9.0.0, inserted directly, as
    // pre-migration stock inside an already-open store) —
    // the publish must IGNORE it and number by the bump
    // rule over the normal head, and a publish-time
    // assignment writes NO renumber ledger row (it is not
    // a renumber; the old keep-number path and its ledger
    // row are gone with the reservation itself).
    #[test]
    fn draft_publishes_above_the_normal_head_numbered_at_publish() {
        let (store, root) = store();
        insert_version(&store, "head", "r1", "2.3.4", "normal");
        insert_version(&store, "draft", "r1", "9.0.0", "draft");
        let published = store
            .publish_draft("draft", Some(""), "tester", Some("patch"), None)
            .unwrap();
        assert_eq!(published.id, "draft");
        assert_eq!(published.semver, "2.3.5");
        assert_eq!(published.status, "normal");
        let ledger = store.list_renumbers("draft").unwrap();
        assert_eq!(ledger.len(), 0);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Migration (Store::open): a stock draft row carrying a
    // reserved number is stripped to the empty-number
    // encoding in place — status and identity untouched —
    // and afterwards publishes by the ordinary bump rule.
    #[test]
    fn legacy_numbered_draft_is_stripped_on_open_and_publishes() {
        let (store, root) = store();
        insert_version(&store, "head", "r1", "2.3.4", "normal");
        insert_version(&store, "draft", "r1", "9.0.0", "draft");
        drop(store);
        let store = Store::open(&root).unwrap();
        let draft = store.get_version("draft").unwrap();
        assert_eq!(draft.status, "draft");
        assert_eq!(draft.semver, "");
        let published = store
            .publish_draft("draft", Some(""), "tester", Some("minor"), None)
            .unwrap();
        assert_eq!(published.semver, "2.4.0");
        assert_eq!(published.status, "normal");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Two unnumbered drafts coexist on one line (no number
    // to collide at birth), and each takes its number only
    // at publish — sequentially, never colliding.
    #[test]
    fn two_unnumbered_drafts_coexist_and_publish_in_turn() {
        let (store, root) = store();
        insert_version(&store, "head", "r1", "2.3.4", "normal");
        insert_unnumbered(&store, "draft-a", "r1");
        insert_unnumbered(&store, "draft-b", "r1");
        let drafts: Vec<_> = store
            .list_versions("r1")
            .unwrap()
            .into_iter()
            .filter(|v| v.status == "draft")
            .collect();
        assert_eq!(drafts.len(), 2);
        assert!(drafts.iter().all(|v| v.semver.is_empty()));
        let first = store
            .publish_draft("draft-a", Some(""), "tester", Some("minor"), None)
            .unwrap();
        assert_eq!(first.semver, "2.4.0");
        let second = store
            .publish_draft("draft-b", Some(""), "tester", Some("minor"), None)
            .unwrap();
        assert_eq!(second.semver, "2.5.0");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Binding same-number for the parked draft form (user
    // ruling 2026-12-03, completed by the unnumbered-draft
    // ruling): a draft formalized against a numbered
    // counterpart through publish_draft's matched path
    // takes the counterpart's number verbatim.
    #[test]
    fn draft_matched_publish_takes_the_counterparts_number() {
        let (store, root) = store();
        insert_version_lang(&store, "head", "r1", "2.3.4", "normal", "zh");
        insert_version_lang(&store, "partner", "r1", "2.0.0", "normal", "en");
        insert_unnumbered(&store, "draft", "r1");
        let published = store
            .publish_draft("draft", Some(""), "tester", None, Some("partner"))
            .unwrap();
        assert_eq!(published.semver, "2.0.0");
        assert_eq!(published.status, "normal");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Retired (user ruling 2026-12-06, ahead of the phase-6
    // old-model cleanup): the one-language-per-module-version
    // trigger pair guarded the old model's version-set
    // invariant -- at most one member per language inside one
    // numbered set. The canonical model has no such set; it
    // keeps one page group per (version, language) by
    // construction, so Store::open no longer installs the pair
    // and drops it from stock libraries that still carry it.
    // This test proves the unload: a library with the pair
    // manually installed loses both triggers on open, and the
    // insert they used to abort then goes through.
    #[test]
    fn open_drops_the_retired_one_language_triggers_from_stock_libraries() {
        let (store, root) = store();
        insert_version_lang(&store, "first", "r1", "1.0.0", "normal", "zh");
        drop(store);

        // Install the retired pair by hand, exactly as a stock
        // library carries it from the old open path.
        let conn = Connection::open(root.join("qimu.db")).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER versions_one_language_per_module_version_insert
             BEFORE INSERT ON versions
             WHEN NEW.semver <> '' AND EXISTS (
                 SELECT 1
                 FROM versions existing
                 JOIN renditions existing_r ON existing_r.id = existing.rendition_id
                 JOIN renditions new_r ON new_r.id = NEW.rendition_id
                 WHERE existing_r.unit_id = new_r.unit_id
                   AND existing.semver = NEW.semver
                   AND existing.lang = NEW.lang
                   AND existing.id <> NEW.id
             )
             BEGIN
                 SELECT RAISE(ABORT, 'module version already has a member in this language');
             END;

             CREATE TRIGGER versions_one_language_per_module_version_update
             BEFORE UPDATE OF rendition_id, semver, lang ON versions
             WHEN NEW.semver <> '' AND EXISTS (
                 SELECT 1
                 FROM versions existing
                 JOIN renditions existing_r ON existing_r.id = existing.rendition_id
                 JOIN renditions new_r ON new_r.id = NEW.rendition_id
                 WHERE existing_r.unit_id = new_r.unit_id
                   AND existing.semver = NEW.semver
                   AND existing.lang = NEW.lang
                   AND existing.id <> NEW.id
             )
             BEGIN
                 SELECT RAISE(ABORT, 'module version already has a member in this language');
             END;",
        )
        .unwrap();
        // While the pair is installed it really does abort a
        // second zh member at the same number.
        let blocked = conn.execute(
            "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES('second', 'r1', '1.0.0', 1, 0, 0, 1, 'tester', 'original', 1, '', 0, '[]', 'normal', 'zh')",
            [],
        );
        assert!(
            blocked.is_err(),
            "the manually installed pair must still bite before open"
        );
        drop(conn);

        // Reopening unloads the pair...
        let store = Store::open(&root).unwrap();
        let remaining: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name IN ('versions_one_language_per_module_version_insert', 'versions_one_language_per_module_version_update')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining, 0);
        // ...and the insert it used to abort now goes through.
        insert_version_lang(&store, "second", "r1", "1.0.0", "normal", "zh");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn drag_reassigns_numbers_without_changing_version_identity() {
        let (store, root) = store();
        insert_version(&store, "a", "r1", "3.0.0", "normal");
        insert_version(&store, "b", "r1", "2.0.0", "normal");
        insert_version(&store, "c", "r1", "1.0.0", "normal");
        let order = vec!["b".to_string(), "c".to_string(), "a".to_string()];
        let shifts = store
            .reorder_versions_recorded("r1", &order, "tester")
            .unwrap();
        assert_eq!(shifts.len(), 3);
        let line = store.version_line_order("r1").unwrap();
        assert_eq!(
            line.iter()
                .map(|version| (version.id.as_str(), version.semver.as_str()))
                .collect::<Vec<_>>(),
            vec![("b", "3.0.0"), ("c", "2.0.0"), ("a", "1.0.0")]
        );
        assert_eq!(store.get_version("a").unwrap().note, "original");
        assert_eq!(store.list_renumbers("a").unwrap().len(), 1);
        assert!(store
            .reorder_versions_recorded("r1", &["a".to_string()], "tester")
            .is_err());
        assert_eq!(store.version_line_order("r1").unwrap().len(), 3);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn insert_version_lang(
        store: &Store,
        id: &str,
        rendition_id: &str,
        semver: &str,
        status: &str,
        lang: &str,
    ) {
        let parts = SemVer::parse(semver)
            .ok()
            .map(|parsed| {
                (
                    semver_part(parsed.major),
                    semver_part(parsed.minor),
                    semver_part(parsed.patch),
                )
            })
            .unwrap_or((-1, 0, 0));
        store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES(?1,?2,?3,?4,?5,?6,1,'tester','original',1,'',0,'[]',?7,?8)",
                params![id, rendition_id, semver, parts.0, parts.1, parts.2, status, lang],
            )
            .unwrap();
    }

    fn insert_version_with_lang(
        store: &Store,
        id: &str,
        rendition_id: &str,
        semver: &str,
        status: &str,
        lang: &str,
    ) {
        let parts = SemVer::parse(semver)
            .ok()
            .map(|parsed| {
                (
                    semver_part(parsed.major),
                    semver_part(parsed.minor),
                    semver_part(parsed.patch),
                )
            })
            .unwrap_or((-1, 0, 0));
        store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang) VALUES(?1,?2,?3,?4,?5,?6,1,'tester','original',1,'',0,'[]',?7,?8)",
                params![id, rendition_id, semver, parts.0, parts.1, parts.2, status, lang],
            )
            .unwrap();
    }

    fn follow_latest_entry() -> IndexEntry {
        IndexEntry {
            unit_id: crate::model::Id("u1".to_string()),
            rendition_id: crate::model::Id("r1".to_string()),
            lang: String::new(),
            policy: EntryPolicy::FollowLatest,
            locked_semver: None,
            excerpt_slots: None,
            provisional: None,
        }
    }

    fn follow_entry(lang: &str) -> IndexEntry {
        IndexEntry {
            unit_id: crate::model::Id("u1".to_string()),
            rendition_id: crate::model::Id("r1".to_string()),
            lang: lang.to_string(),
            policy: EntryPolicy::FollowLatest,
            locked_semver: None,
            excerpt_slots: None,
            provisional: None,
        }
    }

    // The #20.1.1 language narrowing (user ruling 2026-12-03):
    // the fixture rendition r1 is born Chinese, so a
    // follow-latest entry on it follows the Chinese line even
    // when a newer English version exists in the rendition.
    #[test]
    fn follow_latest_stays_on_the_renditions_language_line() {
        let (store, root) = store();
        insert_version_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_lang(&store, "zh2", "r1", "2.0.0", "normal", "zh");
        insert_version_lang(&store, "en3", "r1", "3.0.0", "normal", "en");
        let resolved = store
            .resolve_entry_version(&follow_latest_entry())
            .unwrap()
            .expect("a same-language published version exists");
        assert_eq!(resolved.id, "zh2");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // No same-language published version: the entry resolves
    // to nothing rather than silently landing on the foreign
    // line (the pre-fix behavior resolved en2 here).
    #[test]
    fn follow_latest_without_a_same_language_version_resolves_to_nothing() {
        let (store, root) = store();
        insert_version_lang(&store, "en1", "r1", "1.0.0", "normal", "en");
        insert_version_lang(&store, "en2", "r1", "2.0.0", "normal", "en");
        assert!(store
            .resolve_entry_version(&follow_latest_entry())
            .unwrap()
            .is_none());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // An empty stamp on stock data counts as the rendition's
    // birth language (the binding_lang_of fallback caliber),
    // never as a line of its own.
    #[test]
    fn follow_latest_counts_an_empty_stamp_as_the_birth_language() {
        let (store, root) = store();
        insert_version_lang(&store, "bare", "r1", "2.0.0", "normal", "");
        insert_version_lang(&store, "en3", "r1", "3.0.0", "normal", "en");
        let resolved = store
            .resolve_entry_version(&follow_latest_entry())
            .unwrap()
            .expect("the empty-stamped version is on the birth line");
        assert_eq!(resolved.id, "bare");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Scope guard for the same ruling: the Locked arm is NOT
    // narrowed — an explicit pin resolves its pinned version
    // even across language lines.
    #[test]
    fn locked_entries_still_resolve_their_pinned_version_across_lines() {
        let (store, root) = store();
        insert_version_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_lang(&store, "en1", "r1", "2.0.0", "normal", "en");
        let entry = IndexEntry {
            policy: EntryPolicy::Locked {
                version_id: crate::model::Id("en1".to_string()),
            },
            locked_semver: Some("2.0.0".to_string()),
            ..follow_latest_entry()
        };
        let resolved = store
            .resolve_entry_version(&entry)
            .unwrap()
            .expect("the pinned version survives");
        assert_eq!(resolved.id, "en1");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // The entry language stamp (user ruling 2026-12-03, the
    // #20.1.1 anchor fix): an entry created on the English
    // line of a Chinese-born rendition follows the English
    // line — its newest English version wins even over a
    // newer Chinese one. (Before the stamp existed this
    // entry could only anchor on the birth line and was
    // pulled back to Chinese.)
    #[test]
    fn follow_latest_prefers_the_entrys_own_language_line() {
        let (store, root) = store();
        insert_version_with_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_with_lang(&store, "en2", "r1", "2.0.0", "normal", "en");
        insert_version_with_lang(&store, "en3", "r1", "3.0.0", "normal", "en");
        insert_version_with_lang(&store, "zh4", "r1", "4.0.0", "normal", "zh");
        let resolved = store
            .resolve_entry_version(&follow_entry("en"))
            .unwrap()
            .expect("the English line has published versions");
        assert_eq!(resolved.id, "en3");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Three-key derivation (user ruling 2026-12-03): a
    // higher FOREIGN number never displaces the
    // highest-priority language's head.
    #[test]
    fn line_using_prefers_priority_language_over_foreign_height() {
        let (store, root) = store();
        insert_version_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_lang(&store, "en9", "r1", "9.0.0", "normal", "en");
        let using = store
            .line_using_version("u1", "r1")
            .unwrap()
            .expect("a published line has an in-use version");
        assert_eq!(using.id, "zh1");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // An unstamped entry (everything written before the
    // stamp existed) keeps the standing behavior: it anchors
    // on the rendition's birth line, here Chinese, even when
    // a newer English version exists.
    #[test]
    fn follow_latest_without_entry_lang_keeps_the_birth_line() {
        let (store, root) = store();
        insert_version_with_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_with_lang(&store, "zh2", "r1", "2.0.0", "normal", "zh");
        insert_version_with_lang(&store, "en3", "r1", "3.0.0", "normal", "en");
        let resolved = store
            .resolve_entry_version(&follow_entry(""))
            .unwrap()
            .expect("the birth line has published versions");
        assert_eq!(resolved.id, "zh2");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Ruling 甲: a use_sel marker naming a FOREIGN language's
    // version does not take effect across languages; it takes
    // effect when its language becomes the top one — and
    // within its own language it beats the higher number.
    #[test]
    fn line_using_marker_stays_within_its_language() {
        let (store, root) = store();
        insert_version_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_lang(&store, "en1", "r1", "1.0.0", "normal", "en");
        insert_version_lang(&store, "en9", "r1", "9.0.0", "normal", "en");
        store.set_use_sel("u1", "r1", Some("en1")).unwrap();
        // Default list order puts zh on top: the marker on
        // the English version is inert.
        let using = store.line_using_version("u1", "r1").unwrap().unwrap();
        assert_eq!(using.id, "zh1");
        // English first: the marker now governs — and inside
        // its language it beats the higher number.
        store
            .set_setting("languages", "[\"英语\",\"中文\",\"日语\"]")
            .unwrap();
        let using = store.line_using_version("u1", "r1").unwrap().unwrap();
        assert_eq!(using.id, "en1");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // A stamped entry whose line has no published version
    // resolves to nothing — never a silent landing on
    // another language's newest version.
    #[test]
    fn follow_latest_stamped_line_without_a_version_resolves_to_nothing() {
        let (store, root) = store();
        insert_version_with_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_with_lang(&store, "en1", "r1", "2.0.0", "normal", "en");
        assert!(store
            .resolve_entry_version(&follow_entry("ja"))
            .unwrap()
            .is_none());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // No marker: within one language the derivation follows
    // the newest publication; drafts never count.
    #[test]
    fn line_using_follows_newest_within_a_language() {
        let (store, root) = store();
        insert_version_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_lang(&store, "zh2", "r1", "2.0.0", "normal", "zh");
        insert_version_lang(&store, "zhd", "r1", "5.0.0", "draft", "zh");
        let using = store.line_using_version("u1", "r1").unwrap().unwrap();
        assert_eq!(using.id, "zh2");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Creation-time stamping at the commit ingestion: a
    // locked entry is stamped from its pinned version, a
    // follow-latest entry from the rendition's newest
    // published version, and an entry that arrives already
    // stamped keeps its stamp verbatim.
    #[test]
    fn create_commit_stamps_unstamped_entries_from_their_versions() {
        let (store, root) = store();
        insert_version_with_lang(&store, "zh1", "r1", "1.0.0", "normal", "zh");
        insert_version_with_lang(&store, "en2", "r1", "2.0.0", "normal", "en");
        let index = store
            .create_index("索引", None, "g1", "tester", "company", Vec::new())
            .unwrap();
        let locked = IndexEntry {
            policy: EntryPolicy::Locked {
                version_id: crate::model::Id("en2".to_string()),
            },
            locked_semver: Some("2.0.0".to_string()),
            ..follow_entry("")
        };
        store
            .create_commit(
                &index.id,
                "main",
                "tester",
                "盖戳",
                vec![locked, follow_entry(""), follow_entry("ja")],
            )
            .unwrap();
        let head = store.branch_head(&index.id, "main").unwrap().unwrap();
        let commit = store.get_commit(&head).unwrap();
        assert_eq!(commit.entries[0].lang, "en");
        assert_eq!(commit.entries[1].lang, "en");
        assert_eq!(commit.entries[2].lang, "ja");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Binding same-number (user ruling 2026-12-03): an
    // unnumbered working draft formalized against a numbered
    // counterpart takes the counterpart's number verbatim —
    // even inside the same rendition, where a bump would
    // have gone above the head. (The duplicate inserts
    // below also guard the L1 unique index's removal: with
    // it, this fixture could not even be built.)
    #[test]
    fn matched_publish_takes_the_counterparts_number() {
        let (store, root) = store();
        insert_version_lang(&store, "head", "r1", "2.3.4", "normal", "zh");
        insert_version_lang(&store, "partner", "r1", "2.0.0", "normal", "en");
        insert_version(&store, "working", "r1", "", "working");
        let published = store
            .publish_working_draft("working", "", "tester", None, Some("partner"))
            .unwrap();
        assert_eq!(published.semver, "2.0.0");
        assert_eq!(published.status, "normal");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    // Stock entries written before the field existed carry
    // no `lang` key at all; they must deserialize as
    // unstamped (empty) — that emptiness is exactly what
    // keeps their resolution on the birth-language fallback.
    #[test]
    fn index_entry_without_lang_deserializes_as_unstamped() {
        let entry: IndexEntry = serde_json::from_str(
            "{\"unit_id\":\"u1\",\"rendition_id\":\"r1\",\"policy\":\"follow_latest\",\"locked_semver\":null,\"excerpt_slots\":null}",
        )
        .unwrap();
        assert_eq!(entry.lang, "");
    }

}

/// SHA-256 of an in-memory byte string, lowercase hex — the same
/// digest the file store uses for content addresses. Shared by the
/// migration relay (chunk digests, link-secret hashing) so every
/// side computes it identically.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

/// SHA-256 of a file's contents, lowercase hex, computed by
/// streaming the file in 1 MiB reads — for blobs too large to
/// hold in memory (migration receive-side verification).
pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

#[cfg(test)]
mod product_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("qimu-product-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    fn insert_user(store: &Store, id: &str, role: &str) {
        store
            .conn
            .execute(
                "INSERT INTO users(id, username, display_name, password_hash, role) VALUES(?1,?2,?2,'x',?3)",
                params![id, id, role],
            )
            .unwrap();
    }

    fn user(store: &Store, id: &str) -> UserRec {
        store
            .list_users()
            .unwrap()
            .into_iter()
            .find(|u| u.id == id)
            .unwrap()
    }

    #[test]
    fn product_crud_materials_and_access() {
        let (store, root) = store();
        insert_user(&store, "alice", "member");
        insert_user(&store, "bob", "member");
        let alice = user(&store, "alice");
        let bob = user(&store, "bob");

        let folder = store
            .create_product_folder("旗舰系列", "alice", "personal")
            .unwrap();
        let p = store
            .create_product(
                "储能柜 A1",
                "工商业储能",
                "personal",
                "alice",
                Some(&folder.id),
            )
            .unwrap();
        assert_eq!(p.origin, "personal");
        assert_eq!(p.folder_id.as_deref(), Some(folder.id.as_str()));

        let m1 = store
            .add_product_material(&p.id, "ppt", "产品演示", "index", "idx1", "", "")
            .unwrap();
        let _m2 = store
            .add_product_material(&p.id, "pdf", "规格书", "", "", "/tmp/spec.pdf", "")
            .unwrap();
        let _m3 = store
            .add_product_material(&p.id, "link", "官网", "", "", "", "https://example.com")
            .unwrap();
        assert_eq!(store.list_product_materials(&p.id).unwrap().len(), 3);

        // Access: owner yes, stranger no; admin origin reads for all.
        assert!(store.product_access(&alice, &p).unwrap());
        assert!(!store.product_access(&bob, &p).unwrap());
        let dispatched = store
            .create_product("下发产品", "", "admin", "", None)
            .unwrap();
        assert!(store.product_access(&bob, &dispatched).unwrap());

        // A group share reaching bob grants him the personal product.
        store
            .conn
            .execute_batch(
                "INSERT INTO custom_groups(id, name, owner_id, created_ms) VALUES('g1','组','alice',1);
                 INSERT INTO custom_group_members(group_id, user_id) VALUES('g1','bob');",
            )
            .unwrap();
        store
            .create_share("product", &p.id, &p.name, "alice", "group", "g1", "")
            .unwrap();
        assert!(store.product_access(&bob, &p).unwrap());

        // Patch + folder delete unfiles but keeps the product.
        let p2 = store
            .update_product(&p.id, Some("储能柜 A2"), None, None, None)
            .unwrap();
        assert_eq!(p2.name, "储能柜 A2");
        store.delete_product_folder(&folder.id).unwrap();
        assert_eq!(store.get_product(&p.id).unwrap().folder_id, None);

        // Material delete, then product delete cascades materials.
        store.delete_product_material(&m1.id).unwrap();
        assert_eq!(store.list_product_materials(&p.id).unwrap().len(), 2);
        store.delete_product(&p.id).unwrap();
        assert_eq!(store.list_product_materials(&p.id).unwrap().len(), 0);
        assert!(store.get_product(&p.id).is_err());

        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn product_shelf_state_roundtrip() {
        let (store, root) = store();
        // New rows start on-shelf; withdrawing keeps the row
        // and its materials, and a snapshot carries the state.
        let p = store
            .create_product("下发产品", "", "admin", "", None)
            .unwrap();
        assert_eq!(p.status, "on");
        store
            .add_product_material(&p.id, "link", "官网", "", "", "", "https://example.com")
            .unwrap();
        let off = store.set_product_status(&p.id, "off").unwrap();
        assert_eq!(off.status, "off");
        assert_eq!(store.list_product_materials(&p.id).unwrap().len(), 1);
        let landed = store
            .import_product_snapshot(&off, &store.list_product_materials(&p.id).unwrap())
            .unwrap();
        assert_eq!(landed.status, "off");
        let on = store.set_product_status(&p.id, "on").unwrap();
        assert_eq!(on.status, "on");

        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod product_folder_migration_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-product-folders-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// The 2026-12-05 convergence: legacy product_folders
    /// rows land in the shared folders table with ids,
    /// owners and origins intact, product references
    /// unremapped, and the product faces' visibility rule
    /// (own + admin catalog) reads the same set as before.
    #[test]
    fn product_folders_migrate_into_the_shared_table() {
        let root = temp_root("mig");
        let store = Store::open(&root).unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO product_folders(id, name, owner_id, origin, sort, created_ms) VALUES('prf_a','甲','u1','personal',1,10),('prf_b','乙','','admin',2,20);
                 INSERT INTO products(id, name, folder_id, created_ms) VALUES('prd_1','品','prf_a',1);",
            )
            .unwrap();
        store.migrate_product_folders().unwrap();
        let mine = store.list_product_folder_recs("u1").unwrap();
        assert_eq!(mine.len(), 2);
        let other = store.list_product_folder_recs("u2").unwrap();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].id, "prf_b");
        assert_eq!(other[0].scope, "products");
        let p = store.get_product("prd_1").unwrap();
        assert_eq!(p.folder_id.as_deref(), Some("prf_a"));
        let left: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM product_folders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        // Idempotent: a second run changes nothing.
        store.migrate_product_folders().unwrap();
        assert_eq!(store.list_product_folder_recs("u1").unwrap().len(), 2);
        // The rerouted CRUD round-trips through the shared
        // table, and the Lift delete unfiles the member
        // product instead of deleting it.
        let f = store.create_product_folder("丙", "u1", "personal").unwrap();
        assert_eq!(store.get_product_folder(&f.id).unwrap().name, "丙");
        store
            .conn
            .execute(
                "UPDATE products SET folder_id=?1 WHERE id='prd_1'",
                params![f.id],
            )
            .unwrap();
        store.delete_product_folder(&f.id).unwrap();
        assert!(store.get_product_folder(&f.id).is_err());
        assert!(store.get_product("prd_1").unwrap().folder_id.is_none());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
