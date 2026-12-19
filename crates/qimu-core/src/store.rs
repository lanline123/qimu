//! Storage layer: SQLite metadata + content-hash file store, in one
//! portable data directory (spec §8: backup = copy the directory).
//!
//! Visibility rule (spec §7): a non-admin user only ever sees content whose
//! group they hold at least one capability on; everything else does not
//! exist as far as queries are concerned.

use crate::auth::{hash_password, new_id, new_share_code, new_token, now_ms, verify_password};
use crate::pptx::Package;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Delete the folder and its whole subtree: canonical
    /// modules bin, canonical indexes are deleted, showroom
    /// items homed in the subtree go behind the trash
    /// overlay, then the folder rows are removed.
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

/// One container review mark (`object_review_marks`, user
/// ruling 2026-12-12): the mark a human puts on an index,
/// a deck （演示） or a product ITSELF. Display propagates
/// bottom-to-top only — a marked index shows on the index
/// and on decks referencing / published from it, never on
/// the module versions inside it; a marked deck or product
/// shows on itself alone. The version-level mark above is
/// the bottom rung of the same ladder: it shows wherever
/// the version is referenced. Container marks are always
/// `manual` (the machine wording is a version's birth
/// mark); the source column rides for symmetry with the
/// version table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectReviewMarkRec {
    pub kind: String, // index | deck | product
    pub object_id: String,
    pub source: String, // manual
    pub marked_ms: i64,
}

/// Language-code normalization for language values that may
/// have been entered as display names （中文/英语/…）: the ONE
/// name-to-code table (convergence batch 1, 2026-12-12 —
/// the preset names carry real codes, language module D2,
/// user ruling 2026-12-01; any custom name is its own
/// code). Core, client and server all derive through this
/// copy; the settings list stores names and codes are
/// always derived, never stored. An already-code value
/// passes through untouched (trimmed).
pub fn lang_code_of(raw: &str) -> String {
    match raw.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        "法语" => "fr".to_string(),
        "德语" => "de".to_string(),
        "韩语" => "ko".to_string(),
        "西班牙语" => "es".to_string(),
        "葡萄牙语" => "pt".to_string(),
        "俄语" => "ru".to_string(),
        "阿拉伯语" => "ar".to_string(),
        "越南语" => "vi".to_string(),
        // The bilingual pseudo-language (tail line T8,
        // 2026-12-19): its display name is 双语 / Bilingual
        // (the client's lang_display_name), never the bare
        // code `bi` on a card tag; the name must derive
        // back to the code here or a name-stored value
        // resolves as a different language than a
        // code-stored one and the English UI paints the
        // Chinese name.
        "双语" | "Bilingual" | "bilingual" => "bi".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod lang_code_of_tests {
    use super::lang_code_of;

    #[test]
    fn bilingual_pseudo_language_name_derives_to_bi() {
        // Tail line T8: 双语 / Bilingual is the display
        // name of the `bi` pseudo-language; name-stored
        // and code-stored values are one language.
        assert_eq!(lang_code_of("双语"), "bi");
        assert_eq!(lang_code_of("Bilingual"), "bi");
        assert_eq!(lang_code_of("bi"), "bi");
        assert_eq!(lang_code_of("中文"), "zh");
    }
}

/// Whether a stored SHA-256 hex digest has exactly the shape
/// `file_put` produces (64 lowercase hex chars). Paths built
/// from a hash are only ever safe to touch when this holds
/// (audit H1/M1).
pub(crate) fn is_sha256_hex(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashRec {
    pub id: String,
    pub kind: String,
    pub object_id: String,
    pub title: String,
    pub origin: String,
    pub deleted_by: String,
    pub deleted_ms: i64,
}

/// One folder's tree position (undo support): parent and
/// `sort` seat within its sidebar scope. `move_folder`
/// renumbers only its own scope, so a scope-wide snapshot of
/// these triples is the exact inverse image of a folder move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderTrashContent {
    /// "showroom" (the trash_items overlay kind) |
    /// "module" (canonical module binned into
    /// module_trash) | "module_index" (canonical index
    /// physically deleted — no bin, so a folder-delete undo
    /// naming one refuses whole; retire batch 5).
    pub kind: String,
    pub object_id: String,
    pub title: String,
    /// For overlay kinds: a trash_items row predated the
    /// delete. For "module": the module already sat in
    /// module_trash before the delete (the delete leaves it
    /// there; the undo re-files it without restoring it).
    pub had_trash_row: bool,
    /// The subtree folder the object was homed in (the
    /// restore re-files canonical modules there; overlay
    /// objects keep their folder_id through the delete and
    /// need no re-filing).
    #[serde(default)]
    pub home_folder_id: String,
}

/// The pre-image of a `delete_folder` call (undo support):
/// everything the delete rewrites, captured before it runs.
/// Lift mode records the folder row plus the direct children /
/// canonical modules / canonical indexes whose home the
/// delete rewrites to the folder's parent.
/// Trash mode records the whole subtree's folder rows plus
/// the contents the delete takes: overlay objects keep their
/// rows, canonical modules sit in module_trash, and canonical
/// indexes are physically gone (their presence in `contents`
/// makes the undo refuse — there is no index bin).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderDeleteSnapshot {
    pub trash_mode: bool,
    pub root: FolderRec,
    pub subtree: Vec<FolderRec>,
    pub lifted_children: Vec<String>,
    pub contents: Vec<FolderTrashContent>,
    /// Products homed in the deleted folder itself, which
    /// Lift mode re-homes to the folder's parent alongside
    /// the canonical contents (line YS: the snapshot mirrors
    /// the CURRENT `delete_folder`, whose lift arm moves
    /// products too — the retired undo snapshot predated
    /// that arm). Always empty in Trash mode.
    #[serde(default)]
    pub lifted_products: Vec<String>,
    /// Products homed anywhere in the subtree, which Trash
    /// mode unfiles (folder_id NULL — products are never
    /// trashed with a folder) instead of trashing: (product
    /// id, its home folder inside the subtree). The restore
    /// files them back. Always empty in Lift mode.
    #[serde(default)]
    pub unfiled_products: Vec<(String, String)>,
    /// Canonical modules homed in the deleted folder itself,
    /// which Lift mode re-homes to the folder's parent (or
    /// unfiles, empty folder_id, at the root) (retire
    /// batch 5). Always empty in Trash mode.
    #[serde(default)]
    pub lifted_modules: Vec<String>,
    /// Canonical module indexes homed in the deleted folder
    /// itself, lifted the same way. Always empty in Trash
    /// mode.
    #[serde(default)]
    pub lifted_module_indexes: Vec<String>,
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

/// The derived visible set of modules for one viewer
/// (relay-model convergence DESIGN §1.3; canonical anchor
/// rebuild, retire batch 3; legacy fields retired batch 5):
/// computed at read time from the source facts (live
/// canon-anchored showroom items), never persisted.
/// `canon_modules` maps a canonical module to the formal
/// version ids a live presentation resolves to for this
/// viewer, `canon_pages` maps such a version to exactly the
/// page entity ids its presentation shows (the presented
/// language groups only — never the whole version by
/// default), and `canon_languages` records which language
/// groups of the version the presentation presented.
#[derive(Debug, Clone, Default)]
pub struct DerivedModuleVis {
    pub canon_modules:
        std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub canon_pages:
        std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub canon_languages:
        std::collections::HashMap<String, std::collections::HashSet<String>>,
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
    /// The source server/library the package's modules came
    /// from (line B3 source mapping): part of the source
    /// identity a landing records per module, so the same
    /// local module id arriving from two sources never
    /// collapses into one enterprise module. Empty = the
    /// submitter's own local library (the only channel
    /// today; a federation channel names its server).
    #[serde(default)]
    pub source_server: String,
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
    /// Server rowid: the exact instant-channel cursor
    /// (tail D). A created_ms cursor cannot tell two
    /// same-millisecond rows apart, so the long-poll
    /// wait keys on this instead; 0 on local rows and
    /// on payloads from an older server.
    #[serde(default)]
    pub seq: i64,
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
/// + ref_id; pdf / video / word / excel / model3d -> path (a local
/// file path, reference only — the file itself is never
/// copied into the store, opened with the system default
/// program); link -> url; intro -> body (the product
/// introduction text itself, user ruling 2026-12-13).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductMaterialRec {
    pub id: String,
    pub product_id: String,
    pub kind: String, // ppt | pdf | link | video | word | excel | model3d | intro | photo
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
    /// The intro material's text (kind=intro); empty for
    /// every other kind.
    #[serde(default)]
    pub body: String,
    /// The material folder this material is filed under
    /// (product file tree, user ruling 2026-12-13);
    /// empty = unfiled.
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub created_ms: i64,
}

/// One folder of a product's material file tree (user
/// ruling 2026-12-13): per-product, nestable by
/// parent_id ('' = root), materials file under it by
/// product_materials.folder_id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductMaterialFolderRec {
    pub id: String,
    pub product_id: String,
    #[serde(default)]
    pub parent_id: String,
    #[serde(default)]
    pub name: String,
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

/// A module the package carries: the landing adopts it as
/// an enterprise module in the landing group — reusing the
/// module a previous landing of the same source already
/// established (line B3 source mapping), minting one only
/// for a source the organization has never adopted.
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
    /// The page entity's id in the source's id space (line
    /// B3 source mapping): landing records it against the
    /// landed page entity. Empty from an older client —
    /// the fingerprint then remains the page's only
    /// identity, exactly as before the mapping existed.
    #[serde(default)]
    pub source_page_id: String,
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
    /// The installation this session logged in from, when
    /// the client carried its install fields (contract
    /// §4.2). Read back as the device key for per-device
    /// delivery cursors (old-tail T6): the value already
    /// rides the login body, so no request gains a new
    /// field and the handshake set stays closed.
    pub install_id: Option<String>,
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
CREATE TABLE IF NOT EXISTS version_review_marks(version_id TEXT PRIMARY KEY, source TEXT NOT NULL DEFAULT 'manual', marked_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS object_review_marks(kind TEXT NOT NULL, object_id TEXT NOT NULL, source TEXT NOT NULL DEFAULT 'manual', marked_ms INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(kind, object_id));
CREATE TABLE IF NOT EXISTS exports(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, commit_id TEXT NOT NULL, tag TEXT, user_id TEXT NOT NULL, created_ms INTEGER NOT NULL, deck_hash TEXT NOT NULL, page_count INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'personal', deck_id TEXT NOT NULL DEFAULT '', manifest_json TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS attachments(id TEXT PRIMARY KEY, parent_type TEXT NOT NULL, parent_id TEXT NOT NULL, filename TEXT NOT NULL, hash TEXT NOT NULL, size INTEGER NOT NULL, uploader TEXT NOT NULL, created_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS showroom(id TEXT PRIMARY KEY, title TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', source_index_id TEXT, commit_id TEXT, submitted_by TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'pending', created_ms INTEGER NOT NULL, scope TEXT NOT NULL DEFAULT 'org_public', folder_id TEXT, canon_index_id TEXT, canon_commit_id TEXT);
CREATE TABLE IF NOT EXISTS submissions(id TEXT PRIMARY KEY, title TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', submitter_id TEXT NOT NULL, submitter_name TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'pending', note TEXT NOT NULL DEFAULT '', review_note TEXT NOT NULL DEFAULT '', reviewed_by TEXT NOT NULL DEFAULT '', reviewed_ms INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL, supersedes TEXT, source_index_id TEXT, landed_index_id TEXT, landed_showroom_id TEXT, entry_count INTEGER NOT NULL DEFAULT 0, page_count INTEGER NOT NULL DEFAULT 0, land_error TEXT NOT NULL DEFAULT '', manifest_json TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS review_events(id TEXT PRIMARY KEY, subject_kind TEXT NOT NULL, subject_id TEXT NOT NULL, gate TEXT NOT NULL, actor_id TEXT NOT NULL, actor_name TEXT NOT NULL, decision TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', versions_json TEXT NOT NULL DEFAULT '[]', at_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS trash_items(id TEXT PRIMARY KEY, kind TEXT NOT NULL, object_id TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '', deleted_by TEXT NOT NULL DEFAULT '', deleted_ms INTEGER NOT NULL DEFAULT 0, UNIQUE(kind, object_id));
CREATE TABLE IF NOT EXISTS custom_groups(id TEXT PRIMARY KEY, name TEXT NOT NULL, owner_id TEXT NOT NULL, created_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS custom_group_members(group_id TEXT NOT NULL, user_id TEXT NOT NULL, PRIMARY KEY(group_id, user_id));
CREATE TABLE IF NOT EXISTS shares(id TEXT PRIMARY KEY, item_kind TEXT NOT NULL, item_id TEXT NOT NULL, title TEXT NOT NULL, from_user TEXT NOT NULL, target_kind TEXT NOT NULL, target_id TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, code TEXT NOT NULL DEFAULT '', expires_ms INTEGER NOT NULL DEFAULT 0, password_hash TEXT NOT NULL DEFAULT '', snapshot_hash TEXT NOT NULL DEFAULT '', snapshot_name TEXT NOT NULL DEFAULT '', snapshot_ms INTEGER NOT NULL DEFAULT 0, snapshot_fingerprint TEXT NOT NULL DEFAULT '', updated_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS share_claims(share_id TEXT NOT NULL, user_id TEXT NOT NULL, claimed_ms INTEGER NOT NULL, PRIMARY KEY(share_id, user_id));
CREATE TABLE IF NOT EXISTS share_dismissals(share_id TEXT NOT NULL, user_id TEXT NOT NULL, dismissed_ms INTEGER NOT NULL, PRIMARY KEY(share_id, user_id));
CREATE TABLE IF NOT EXISTS share_unlocks(share_id TEXT NOT NULL, user_id TEXT NOT NULL, unlocked_ms INTEGER NOT NULL, PRIMARY KEY(share_id, user_id));
CREATE TABLE IF NOT EXISTS link_shares(token_hash TEXT PRIMARY KEY, title TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'deck', note TEXT NOT NULL DEFAULT '', from_user TEXT NOT NULL, file_hash TEXT NOT NULL, file_name TEXT NOT NULL DEFAULT '', size INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL DEFAULT 0, password_hash TEXT NOT NULL DEFAULT '', source_kind TEXT NOT NULL DEFAULT '', source_id TEXT NOT NULL DEFAULT '', source_fingerprint TEXT NOT NULL DEFAULT '', updated_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS link_share_claims(token_hash TEXT NOT NULL, user_id TEXT NOT NULL, claimed_ms INTEGER NOT NULL, delivered_hash TEXT NOT NULL DEFAULT '', PRIMARY KEY(token_hash, user_id));
CREATE TABLE IF NOT EXISTS link_share_deliveries(token_hash TEXT NOT NULL, user_id TEXT NOT NULL, device_id TEXT NOT NULL DEFAULT '', delivered_hash TEXT NOT NULL DEFAULT '', delivered_ms INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(token_hash, user_id, device_id));
CREATE TABLE IF NOT EXISTS library_entries(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, item_kind TEXT NOT NULL, item_id TEXT NOT NULL, title TEXT NOT NULL, folder TEXT NOT NULL DEFAULT '', added_ms INTEGER NOT NULL, share_id TEXT NOT NULL DEFAULT '', snapshot_hash TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS profile_fields(user_id TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY(user_id, field));
CREATE TABLE IF NOT EXISTS company_profile(field TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS edit_locks(lock_key TEXT PRIMARY KEY, version_id TEXT NOT NULL, unit_id TEXT NOT NULL, rendition_id TEXT NOT NULL, entry_slot INTEGER NOT NULL DEFAULT -1, entry_page_id TEXT NOT NULL DEFAULT '', holder_pid INTEGER NOT NULL, holder_boot TEXT NOT NULL, started_ms INTEGER NOT NULL, beat_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS notifications(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, read INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT 'server');
CREATE TABLE IF NOT EXISTS notification_tombstones(server_id TEXT PRIMARY KEY, deleted_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS products(id TEXT PRIMARY KEY, name TEXT NOT NULL, intro TEXT NOT NULL DEFAULT '', cover_ref TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT 'personal', owner_id TEXT NOT NULL DEFAULT '', folder_id TEXT, created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL DEFAULT 0, sort INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'on');
CREATE TABLE IF NOT EXISTS product_materials(id TEXT PRIMARY KEY, product_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '', url TEXT NOT NULL DEFAULT '', body TEXT NOT NULL DEFAULT '', folder_id TEXT NOT NULL DEFAULT '', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS product_material_folders(id TEXT PRIMARY KEY, product_id TEXT NOT NULL, parent_id TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS fragment_media(fragment_hash TEXT NOT NULL, media_hash TEXT NOT NULL, part_name TEXT NOT NULL, format TEXT NOT NULL, bytes INTEGER NOT NULL, width INTEGER NOT NULL DEFAULT 0, height INTEGER NOT NULL DEFAULT 0, max_disp_w_emu INTEGER NOT NULL DEFAULT 0, max_disp_h_emu INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(fragment_hash, media_hash, part_name));
CREATE TABLE IF NOT EXISTS media_derivatives(orig_hash TEXT NOT NULL, tier TEXT NOT NULL, derived_hash TEXT NOT NULL, format TEXT NOT NULL, quality INTEGER NOT NULL DEFAULT 0, orig_bytes INTEGER NOT NULL, derived_bytes INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY(orig_hash, tier));
CREATE TABLE IF NOT EXISTS media_inplace_log(orig_hash TEXT NOT NULL, new_hash TEXT NOT NULL, tier TEXT NOT NULL, quality INTEGER NOT NULL DEFAULT 0, orig_bytes INTEGER NOT NULL, new_bytes INTEGER NOT NULL, created_ms INTEGER NOT NULL, author TEXT NOT NULL DEFAULT '', PRIMARY KEY(orig_hash, new_hash));
CREATE INDEX IF NOT EXISTS idx_media_inplace_new ON media_inplace_log(new_hash);
CREATE TABLE IF NOT EXISTS client_installs(install_id TEXT PRIMARY KEY, first_seen_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL, last_ip TEXT NOT NULL DEFAULT '', app_version TEXT NOT NULL DEFAULT '', os TEXT NOT NULL DEFAULT '', last_username TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_client_installs_last_seen ON client_installs(last_seen_ms);
CREATE TABLE IF NOT EXISTS client_install_ips(install_id TEXT NOT NULL, ip TEXT NOT NULL, first_seen_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL, seen_count INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (install_id, ip));
CREATE TABLE IF NOT EXISTS object_names(kind TEXT NOT NULL, object_id TEXT NOT NULL, lang TEXT NOT NULL, name TEXT NOT NULL, updated_ms INTEGER NOT NULL, PRIMARY KEY(kind, object_id, lang));
CREATE TABLE IF NOT EXISTS org_module_sources(id TEXT PRIMARY KEY, submitter_id TEXT NOT NULL, source_server TEXT NOT NULL DEFAULT '', source_module_id TEXT NOT NULL, landed_module_id TEXT NOT NULL, adopted_revision TEXT NOT NULL DEFAULT '', sync_state TEXT NOT NULL DEFAULT 'synced', created_ms INTEGER NOT NULL DEFAULT 0, updated_ms INTEGER NOT NULL DEFAULT 0, UNIQUE(submitter_id, source_server, source_module_id));
CREATE TABLE IF NOT EXISTS org_module_source_pages(id TEXT PRIMARY KEY, submitter_id TEXT NOT NULL, source_server TEXT NOT NULL DEFAULT '', source_module_id TEXT NOT NULL, source_version_id TEXT NOT NULL DEFAULT '', source_page_id TEXT NOT NULL, language TEXT NOT NULL DEFAULT '', landed_module_id TEXT NOT NULL, landed_version_id TEXT NOT NULL, landed_page_id TEXT NOT NULL, adopted_revision TEXT NOT NULL DEFAULT '', sync_state TEXT NOT NULL DEFAULT 'synced', updated_ms INTEGER NOT NULL DEFAULT 0, UNIQUE(submitter_id, source_server, source_module_id, source_version_id, source_page_id, language));
CREATE TABLE IF NOT EXISTS product_params(id TEXT PRIMARY KEY, name TEXT NOT NULL, value TEXT NOT NULL, unit TEXT NOT NULL DEFAULT '', product_id TEXT, maintainer TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL DEFAULT 0, updated_ms INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS param_bindings(id TEXT PRIMARY KEY, param_id TEXT NOT NULL, kind TEXT NOT NULL, page_id TEXT NOT NULL DEFAULT '', anchor_text TEXT NOT NULL DEFAULT '', material_id TEXT NOT NULL DEFAULT '', material_kind TEXT NOT NULL DEFAULT '', locator TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', created_by TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS idx_param_bindings_param ON param_bindings(param_id);
";

/// Retired old-model tables dropped on open (see Store::open).
/// Named once so the pre-open migration detector and the drop
/// itself can never drift apart (Q3).
pub(crate) const RETIRED_TABLES: [&str; 20] = [
    "assemblies", "showroom_pins", "pending_imports", "version_tags",
    "version_renumbers", "product_folders", "unit_publications", "units",
    "renditions", "versions", "version_use_sel", "version_lang_mounts",
    "indexes_tbl", "index_branches", "index_commits", "index_tags",
    "page_bindings", "pages", "page_aliases", "page_variants",
];

/// Additive columns for databases created before they existed
/// (see Store::open). Named once for the same reason (Q3):
/// the detector that decides whether a pre-migration backup is
/// owed reads exactly the list the migration applies.
pub(crate) const ADDITIVE_COLUMNS: &[(&str, &str, &str)] = &[
    ("exports", "deck_id", "TEXT NOT NULL DEFAULT ''"),
    ("exports", "manifest_json", "TEXT NOT NULL DEFAULT ''"),
    ("folders", "main_index_id", "TEXT"),
    ("folders", "scope", "TEXT NOT NULL DEFAULT ''"),
    ("folders", "color", "TEXT"),
    ("folders", "note", "TEXT NOT NULL DEFAULT ''"),
    ("folders", "origin", "TEXT NOT NULL DEFAULT ''"),
    ("folders", "owner_id", "TEXT"),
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
    // Share architecture (user ruling 2026-12-15): optional
    // acquisition password (hash only), the server-held
    // snapshot package of a group share (content-addressed
    // file hash + the source fingerprint it was assembled
    // from, the follow-latest change detector), and the last
    // follow-update stamp. Link shares carry the same
    // password seat plus their source identity, so their
    // server package can follow the source's latest; a
    // library entry saved from a share remembers which share
    // it follows and the snapshot hash it last saw.
    ("shares", "password_hash", "TEXT NOT NULL DEFAULT ''"),
    ("shares", "snapshot_hash", "TEXT NOT NULL DEFAULT ''"),
    ("shares", "snapshot_name", "TEXT NOT NULL DEFAULT ''"),
    ("shares", "snapshot_ms", "INTEGER NOT NULL DEFAULT 0"),
    ("shares", "snapshot_fingerprint", "TEXT NOT NULL DEFAULT ''"),
    ("shares", "updated_ms", "INTEGER NOT NULL DEFAULT 0"),
    ("link_shares", "password_hash", "TEXT NOT NULL DEFAULT ''"),
    ("link_shares", "source_kind", "TEXT NOT NULL DEFAULT ''"),
    ("link_shares", "source_id", "TEXT NOT NULL DEFAULT ''"),
    ("link_shares", "source_fingerprint", "TEXT NOT NULL DEFAULT ''"),
    ("link_shares", "updated_ms", "INTEGER NOT NULL DEFAULT 0"),
    ("library_entries", "share_id", "TEXT NOT NULL DEFAULT ''"),
    ("library_entries", "snapshot_hash", "TEXT NOT NULL DEFAULT ''"),
    // Share tail D (2026-12-15): a link claimer remembers
    // the package hash last delivered to them, so a
    // follow-latest update can be claimed by identity alone
    // (no link re-paste) exactly once per new package.
    ("link_share_claims", "delivered_hash", "TEXT NOT NULL DEFAULT ''"),
    ("users", "must_change_password", "INTEGER NOT NULL DEFAULT 0"),
    ("products", "status", "TEXT NOT NULL DEFAULT 'on'"),
    // Product intro material text (2026-12-13): additive
    // column on the non-canonical materials table, stock
    // rows read ''.
    ("product_materials", "body", "TEXT NOT NULL DEFAULT ''"),
    ("product_materials", "folder_id", "TEXT NOT NULL DEFAULT ''"),
    ("showroom", "folder_id", "TEXT"),
    ("showroom", "canon_index_id", "TEXT"),
    ("showroom", "canon_commit_id", "TEXT"),
    ("folders", "dept_id", "TEXT"),
    ("submissions", "folder_id", "TEXT"),
    ("submissions", "folder_name", "TEXT NOT NULL DEFAULT ''"),
    ("submissions", "scope", "TEXT NOT NULL DEFAULT 'org_public'"),
];

fn table_exists(conn: &Connection, table: &str) -> SResult<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![table],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n != 0)
    .map_err(db_err)
}

fn table_columns(conn: &Connection, table: &str) -> SResult<Vec<String>> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

/// Whether opening this database will run a non-canonical
/// migration step: a retired-table drop, the sessions rebuild,
/// an additive column, or the pending-state rename. The
/// canonical chain is deliberately not counted here - it
/// takes and verifies its own pre-migration backup inside
/// `module_model::install`. Everything else used to run
/// unprotected: a stock library whose canonical stamp was
/// already current but which still held retired tables lost
/// them on open with no backup anywhere (Q3 audit).
fn pending_open_migration(conn: &Connection) -> SResult<bool> {
    // Perf P1 (cold start): this probe runs on every open
    // of a non-empty library, and the per-item form paid
    // a sqlite_master query per retired table (20), then
    // an existence query plus a PRAGMA table_info per
    // additive column (44 x 2). The table-name set loads
    // once and each table's column list is cached, so
    // the same predicates answer from ~16 queries. The
    // verdicts (and error propagation) are unchanged.
    let existing: std::collections::HashSet<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table'")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_err)?;
        rows.collect::<Result<_, _>>().map_err(db_err)?
    };
    let mut columns_cache: std::collections::HashMap<&str, Vec<String>> =
        std::collections::HashMap::new();
    let mut cached_columns = |table: &'static str| -> SResult<Vec<String>> {
        if let Some(cols) = columns_cache.get(table) {
            return Ok(cols.clone());
        }
        let cols = table_columns(conn, table)?;
        columns_cache.insert(table, cols.clone());
        Ok(cols)
    };
    for table in RETIRED_TABLES {
        if existing.contains(table) {
            return Ok(true);
        }
    }
    if existing.contains("sessions") {
        let notnull: i64 = conn
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('sessions') WHERE name='user_id'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if notnull == 1 {
            return Ok(true);
        }
    }
    for (table, col, _) in ADDITIVE_COLUMNS {
        if existing.contains(table)
            && !cached_columns(table)?.iter().any(|c| c == col)
        {
            return Ok(true);
        }
    }
    for table in ["submissions", "showroom"] {
        if existing.contains(table)
            && cached_columns(table)?.iter().any(|c| c == "state")
        {
            let pending: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE state='pending'"),
                    [],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if pending > 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whole-database snapshot next to `db_path`, named
/// `<db>.bak-<tag>-<yyyymmdd-hhmmss>` (suffixed until free),
/// taken with VACUUM INTO and verified restorable
/// (integrity_check) before it counts as a backup. Failure
/// is an error: callers abort the migration/restore that
/// needed the snapshot rather than proceed unprotected.
pub(crate) fn snapshot_database_file(
    conn: &Connection,
    db_path: &Path,
    tag: &str,
) -> SResult<PathBuf> {
    let secs = now_ms() / 1000;
    let base = format!("{}.bak-{tag}-{secs}", db_path.display());
    let target = crate::module_model::unique_backup_path(&base);
    crate::module_model::vacuum_into_verified(conn, &target, None)
        .map_err(db_err)?;
    Ok(target)
}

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
        // Pre-migration whole-database backup (Q3; user
        // ruling 2026-12-07: incremental migration only,
        // whole-library backup before migrating). The
        // canonical chain backs itself up inside install,
        // but the retired-table drop, sessions rebuild,
        // additive columns and state rename below ran with
        // no snapshot at all - and the drop's errors were
        // swallowed. Now: if any of those steps is pending
        // on a non-empty database file, snapshot first
        // (verified restorable) and abort the open when the
        // snapshot cannot be taken. A current library owes
        // nothing and opens without a backup, as before.
        let db_path = root.join("qimu.db");
        let db_nonempty = std::fs::metadata(&db_path)
            .map(|m| m.len() > 0)
            .unwrap_or(false);
        if db_nonempty && pending_open_migration(&conn)? {
            let backup = snapshot_database_file(&conn, &db_path, "preopen")
                .map_err(|e| {
                    format!(
                        "迁移前整库备份失败，已中止打开（原库未改动）：{e}"
                    )
                })?;
            eprintln!(
                "[qimu] pre-migration backup written: {}",
                backup.display()
            );
        }
        conn.execute_batch(SCHEMA).map_err(db_err)?;
        crate::module_model::install(&conn).map_err(db_err)?;

        // Every non-canonical migration step below runs in
        // ONE transaction (Q3): the retired-table drop, the
        // sessions rebuild, the additive columns and the
        // pending-state rename commit together or roll back
        // together, so a failure mid-open can no longer leave
        // a half-migrated library (dropped tables beside
        // un-added columns) for the next open to guess at.
        // The verified pre-open snapshot above is the second
        // line of defence. Errors propagate - the drop used
        // to be fired with `let _ =`, so a failed DROP was
        // indistinguishable from a completed one.
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        let migrated = (|| -> SResult<()> {
            // Retired old-model tables, one-time DROP (batch
            // 7, user ruling D10, 2026-12-06; version_tags
            // and version_renumbers joined in retire batch 1,
            // 2026-12-12; unit_publications in retire batch
            // 3; the thirteen old object tables in retire
            // batch 5 slice 4, once their last store faces
            // were deleted): their CREATE statements are gone
            // from the schema above, so fresh libraries never
            // build them; stock libraries lose them here,
            // after the pre-open snapshot. DROP TABLE IF
            // EXISTS keeps the segment idempotent - after the
            // first open it is a permanent no-op. exports
            // stays: its ledger disposition is still
            // undecided, so neither its CREATE nor its rows
            // are touched here.
            // Perf P1 (cold start): one existence probe
            // stands in for the twenty DROP statements
            // when none of the retired tables remain (the
            // standing state after the first migrated
            // open); the loop runs verbatim whenever any
            // does.
            let retired_names = RETIRED_TABLES
                .iter()
                .map(|t| format!("'{t}'"))
                .collect::<Vec<_>>()
                .join(",");
            let retired_present: bool = tx
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name IN ({retired_names}))"
                    ),
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map(|n| n != 0)
                .map_err(db_err)?;
            if retired_present {
                for table in RETIRED_TABLES {
                    tx.execute_batch(&format!("DROP TABLE IF EXISTS {table};"))
                        .map_err(db_err)?;
                }
            }
            // Sessions rebuild (org-model G1): guest sessions
            // carry a NULL user_id, which the original
            // `user_id TEXT NOT NULL` shape forbids, so a
            // pre-G1 sessions table is rebuilt in the new
            // shape. Rows are preserved as kind='user';
            // last_seen_ms starts at the migration moment, so
            // no existing login is cut off by the new 30-day
            // idle expiry the day it lands - the window
            // simply starts at upgrade. Column set matches
            // the current SCHEMA shape exactly (install_id
            // included), so a rebuilt table needs no additive
            // pass afterwards.
            let user_id_notnull: i64 = tx
                .query_row(
                    "SELECT \"notnull\" FROM pragma_table_info('sessions') WHERE name='user_id'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if user_id_notnull == 1 {
                tx.execute_batch(
                    "DROP TABLE IF EXISTS sessions_new; CREATE TABLE sessions_new(token TEXT PRIMARY KEY, user_id TEXT, created_ms INTEGER NOT NULL, kind TEXT NOT NULL DEFAULT 'user', client_ip TEXT, last_seen_ms INTEGER NOT NULL DEFAULT 0, install_id TEXT);",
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
            }
        }
        // migrations for databases created before these columns existed
        for (table, col, decl) in [
            ("exports", "deck_id", "TEXT NOT NULL DEFAULT ''"),
            ("exports", "manifest_json", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "main_index_id", "TEXT"),
            ("folders", "scope", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "color", "TEXT"),
            ("folders", "note", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "origin", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "owner_id", "TEXT"),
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
            // Share architecture (user ruling 2026-12-15):
            // optional acquisition password (hash only),
            // the server-held snapshot package of a group
            // share (content-addressed file hash + the
            // source fingerprint it was assembled from,
            // the follow-latest change detector), and the
            // last follow-update stamp. Link shares carry
            // the same password seat plus their source
            // identity, so their server package can follow
            // the source's latest; a library entry saved
            // from a share remembers which share it follows
            // and the snapshot hash it last saw.
            ("shares", "password_hash", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "snapshot_hash", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "snapshot_name", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "snapshot_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("shares", "snapshot_fingerprint", "TEXT NOT NULL DEFAULT ''"),
            ("shares", "updated_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("link_shares", "password_hash", "TEXT NOT NULL DEFAULT ''"),
            ("link_shares", "source_kind", "TEXT NOT NULL DEFAULT ''"),
            ("link_shares", "source_id", "TEXT NOT NULL DEFAULT ''"),
            ("link_shares", "source_fingerprint", "TEXT NOT NULL DEFAULT ''"),
            ("link_shares", "updated_ms", "INTEGER NOT NULL DEFAULT 0"),
            ("library_entries", "share_id", "TEXT NOT NULL DEFAULT ''"),
            ("library_entries", "snapshot_hash", "TEXT NOT NULL DEFAULT ''"),
            // Share tail D (2026-12-15): a link claimer
            // remembers the package hash last delivered
            // to them, so a follow-latest update can be
            // claimed by identity alone (no link re-paste)
            // exactly once per new package.
            ("link_share_claims", "delivered_hash", "TEXT NOT NULL DEFAULT ''"),
            ("users", "must_change_password", "INTEGER NOT NULL DEFAULT 0"),
            ("products", "status", "TEXT NOT NULL DEFAULT 'on'"),
            // Product intro material text (2026-12-13):
            // additive column on the non-canonical
            // materials table, stock rows read ''.
            ("product_materials", "body", "TEXT NOT NULL DEFAULT ''"),
            ("product_materials", "folder_id", "TEXT NOT NULL DEFAULT ''"),
            ("showroom", "folder_id", "TEXT"),
            ("showroom", "canon_index_id", "TEXT"),
            ("showroom", "canon_commit_id", "TEXT"),
            ("folders", "dept_id", "TEXT"),
            ("submissions", "folder_id", "TEXT"),
            ("submissions", "folder_name", "TEXT NOT NULL DEFAULT ''"),
            ("submissions", "scope", "TEXT NOT NULL DEFAULT 'org_public'"),
            // Line B3 source mapping: the source server a
            // package's modules came from ('' = submitter's
            // local library). Additive; stock rows read ''.
            ("submissions", "source_server", "TEXT NOT NULL DEFAULT ''"),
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
            // Additive columns for databases created before
            // they existed: ADD COLUMN only, never a rebuild
            // that could drop a column, and only where the
            // column is actually missing. Perf P1: each
            // table's column list is read once and cached
            // for the loop (44 columns over 12 tables used
            // to re-run PRAGMA table_info per column on
            // every open); a column added here joins its
            // table's cached list.
            let mut additive_columns_cache: std::collections::HashMap<
                &str,
                Vec<String>,
            > = std::collections::HashMap::new();
            for (table, col, decl) in ADDITIVE_COLUMNS {
                let columns = match additive_columns_cache.get(table) {
                    Some(cols) => cols.clone(),
                    None => {
                        let cols = table_columns(&tx, table)?;
                        additive_columns_cache.insert(table, cols.clone());
                        cols
                    }
                };
                if !columns.iter().any(|c| c == col) {
                    tx.execute_batch(&format!(
                        "ALTER TABLE {table} ADD COLUMN {col} {decl}"
                    ))
                    .map_err(db_err)?;
                    if let Some(cols) = additive_columns_cache.get_mut(table) {
                        cols.push(col.to_string());
                    }
                }
            }
            // Two-gate review chain (relay-model DESIGN
            // 2.3): the single historical `pending` state
            // word splits into pending_dept / pending_admin.
            // Every stock row in `pending` was waiting on a
            // super admin - which is exactly the admin gate -
            // so the rename is lossless: no row changes
            // queue, reviewer or meaning. Idempotent:
            // renamed rows no longer match.
            tx.execute(
                "UPDATE submissions SET state='pending_admin' WHERE state='pending'",
                [],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE showroom SET state='pending_admin' WHERE state='pending'",
                [],
            )
            .map_err(db_err)?;
            Ok(())
        })();
        match migrated {
            Ok(()) => tx.commit().map_err(db_err)?,
            Err(e) => {
                let _ = tx.rollback();
                return Err(e);
            }
        }
        // Perf line P7 (local-library lock/query): secondary
        // indexes for the local faces' standing lookups, each
        // verified against a live WHERE/ORDER BY in core —
        // folders by parent (folder_has_contents, reparent
        // sweeps), product materials/folders by product in
        // display order, products by folder (folder-delete
        // checks), library entries by user in added order and
        // by share (follow-update audience), notifications by
        // user in created order, attachments by parent,
        // fragment_media by media hash (the PK leads with
        // fragment_hash, so media-side lookups scanned),
        // shares by code and by item, showroom by canonical
        // anchor. The batch sits AFTER the column migrations
        // above on purpose: shares.code, library_entries.
        // share_id and showroom.canon_index_id are
        // migration-added columns, so indexing them inside
        // SCHEMA would fail the open of a stock library whose
        // tables predate those columns. IF NOT EXISTS keeps
        // every later open a no-op; no schema-version bump,
        // no row touched (the p7_ prefix keeps these names
        // clear of the search line's indexes).
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS p7_folders_parent ON folders(parent_id);
             CREATE INDEX IF NOT EXISTS p7_product_materials_product ON product_materials(product_id, sort, created_ms);
             CREATE INDEX IF NOT EXISTS p7_product_material_folders_product ON product_material_folders(product_id, sort, created_ms);
             CREATE INDEX IF NOT EXISTS p7_products_folder ON products(folder_id);
             CREATE INDEX IF NOT EXISTS p7_library_entries_user ON library_entries(user_id, added_ms);
             CREATE INDEX IF NOT EXISTS p7_library_entries_share ON library_entries(share_id);
             CREATE INDEX IF NOT EXISTS p7_notifications_user ON notifications(user_id, created_ms);
             CREATE INDEX IF NOT EXISTS p7_attachments_parent ON attachments(parent_id, created_ms);
             CREATE INDEX IF NOT EXISTS p7_fragment_media_media ON fragment_media(media_hash);
             CREATE INDEX IF NOT EXISTS p7_shares_code ON shares(code);
             CREATE INDEX IF NOT EXISTS p7_shares_item ON shares(item_kind, item_id);
             CREATE INDEX IF NOT EXISTS p7_showroom_canon_index ON showroom(canon_index_id);",
        )
        .map_err(db_err)?;
        // Read-path cache posture (perf line P7): the default
        // page cache (~2 MB) is small against a library whose
        // wall listings and resolution chains re-read the
        // canonical tables every refresh; 16 MiB keeps those
        // hot pages resident without pressuring the client.
        // temp_store=MEMORY keeps sort/group temp b-trees off
        // disk. Neither touches durability (synchronous=FULL
        // above stands) nor the multi-open posture — both are
        // per-connection settings every opener sets for
        // itself. Best-effort: a pragma refusal must not fail
        // the open.
        let _ = conn.pragma_update(None, "cache_size", -16384);
        let _ = conn.pragma_update(None, "temp_store", "MEMORY");

        let store = Store {
            conn,
            root: root.to_path_buf(),
            blob: std::sync::RwLock::new(std::sync::Arc::new(crate::blob::LocalBlobStore::new(
                root,
            ))),
        };
        store.backfill_folder_scopes()?;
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
        // Same read-path cache posture as the main open
        // (perf line P7); per-connection, best-effort.
        let _ = conn.pragma_update(None, "cache_size", -16384);
        let _ = conn.pragma_update(None, "temp_store", "MEMORY");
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
    /// folder's whole subtree: a subtree homing canonical
    /// indexes belongs to the index tree, one homing canonical
    /// modules to the content tree; a subtree homing both
    /// follows its folder's own weight (a designated main
    /// index or the majority kind, ties to index). A subtree
    /// homing nothing is assigned to the showroom tree — an
    /// empty folder holds no content, so nothing is lost
    /// whichever tree lists it. Rows are never deleted and
    /// only '' rows are touched, so a folder ends up in
    /// exactly one tree. (The evidence tables are the
    /// canonical pair since retire batch 5; the old
    /// units/indexes_tbl evidence retired with them.)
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
            "SELECT folder_id, COUNT(*) FROM module_indexes WHERE folder_id <> '' GROUP BY folder_id",
        )?;
        let unit_homes = homes(
            "SELECT folder_id, COUNT(*) FROM modules WHERE folder_id <> '' GROUP BY folder_id",
        )?;
        let mut children: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for f in &folders {
            if let Some(p) = &f.parent_id {
                children.entry(p.clone()).or_default().push(f.id.clone());
            }
        }
        // Subtree homing totals (indexes, modules); the depth cap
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

/// Outcome of `restore_library_backup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRestoreOutcome {
    /// Snapshot of the library as it stood before the
    /// restore (`qimu.db.bak-prerestore-*` next to the
    /// database), or None when there was no database yet.
    /// Restoring that file undoes this restore.
    pub pre_restore_backup: Option<PathBuf>,
    /// The backup database that was restored from.
    pub restored_from: PathBuf,
    /// Content files copied in from a backup directory
    /// (0 for a single-file database backup).
    pub files_copied: usize,
}

/// Restore a whole-library backup into `root` (Q3: the
/// recovery half that backup_to and the migration snapshots
/// never had - until now a backup could only be used by
/// hand-copying files over a live WAL database, sidecars
/// and all).
///
/// `backup` is either a backup directory as `backup_to`
/// writes it (`qimu.db` plus `files/`) or a single database
/// file (a `qimu.db.bak-*` migration/pre-open snapshot).
/// The caller must have closed every Store on `root` first;
/// this function replaces the database file.
///
/// Safety order, each step aborting before the next:
/// 1. The backup is verified first - integrity_check ok,
///    and its canonical stamp, when present, inside the
///    range this build can open (a newer build's library is
///    refused, canonical tables without a stamp are
///    refused). A bad backup changes nothing.
/// 2. The current database is snapshotted next to itself
///    (`bak-prerestore`, verified). If VACUUM cannot read
///    it - the corrupt-library case restore exists for -
///    the raw db/-wal/-shm bytes are copied instead, so
///    the pre-restore state survives either way; only a
///    failure of both aborts.
/// 3. Backup content files merge into `files/`
///    additively (content-addressed: existing files are
///    never overwritten or deleted).
/// 4. The database swaps in via a staged copy, and the
///    old -wal/-shm sidecars are removed so they can never
///    replay over the restored database.
pub fn restore_library_backup(
    root: &Path,
    backup: &Path,
) -> SResult<LibraryRestoreOutcome> {
    let (src_db, src_files) = if backup.is_dir() {
        (backup.join("qimu.db"), Some(backup.join("files")))
    } else {
        (backup.to_path_buf(), None)
    };
    if !src_db.is_file() {
        return Err(format!("备份数据库不存在：{}", src_db.display()));
    }
    std::fs::create_dir_all(root.join("files")).map_err(|e| e.to_string())?;
    let db_path = root.join("qimu.db");
    let same = match (
        std::fs::canonicalize(&src_db),
        std::fs::canonicalize(&db_path),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => src_db == db_path,
    };
    if same {
        return Err("备份与当前库是同一个文件，已拒绝恢复".into());
    }
    // 1. Verify the backup before touching anything.
    crate::module_model::verify_backup_file(&src_db, None).map_err(|e| {
        format!("备份校验失败，已拒绝恢复（当前库未改动）：{e}")
    })?;
    {
        let probe = Connection::open_with_flags(
            &src_db,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(db_err)?;
        let canonical_tables: i64 = probe
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
                 AND name IN ('modules','module_versions','module_indexes')",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let stamp: Option<String> = if table_exists(&probe, "module_model_meta")? {
            probe
                .query_row(
                    "SELECT value FROM module_model_meta WHERE key='schema_version'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
        } else {
            None
        };
        match stamp.as_deref().map(|v| v.trim().parse::<i64>()) {
            Some(Ok(v))
                if (crate::module_model::MIGRATION_BASE_VERSION
                    ..=crate::module_model::SCHEMA_VERSION)
                    .contains(&v) => {}
            Some(_) => {
                return Err(format!(
                    "备份的 schema_version {:?} 超出本版本可打开的范围 {}..={}，已拒绝恢复（当前库未改动）",
                    stamp,
                    crate::module_model::MIGRATION_BASE_VERSION,
                    crate::module_model::SCHEMA_VERSION
                ));
            }
            None if canonical_tables > 0 => {
                return Err(
                    "备份含 canonical 表但没有 schema_version，已拒绝恢复（当前库未改动）"
                        .into(),
                );
            }
            None => {}
        }
    }
    // 2. Snapshot the current database.
    let mut pre_restore_backup = None;
    if std::fs::metadata(&db_path).map(|m| m.len() > 0).unwrap_or(false) {
        let vacuumed = Connection::open(&db_path)
            .map_err(db_err)
            .and_then(|conn| snapshot_database_file(&conn, &db_path, "prerestore"));
        match vacuumed {
            Ok(path) => pre_restore_backup = Some(path),
            Err(vacuum_err) => {
                // Corrupt current library: keep its raw bytes.
                let secs = now_ms() / 1000;
                let raw = crate::module_model::unique_backup_path(&format!(
                    "{}.bak-prerestore-{secs}",
                    db_path.display()
                ));
                std::fs::copy(&db_path, &raw).map_err(|e| {
                    format!(
                        "恢复前快照失败（VACUUM：{vacuum_err}；原始文件复制：{e}），已中止恢复"
                    )
                })?;
                for suffix in ["-wal", "-shm"] {
                    let side = PathBuf::from(format!("{}{suffix}", db_path.display()));
                    if side.is_file() {
                        let _ = std::fs::copy(
                            &side,
                            PathBuf::from(format!("{}{suffix}", raw.display())),
                        );
                    }
                }
                pre_restore_backup = Some(raw);
            }
        }
    }
    // 3. Merge backup content files additively.
    let mut files_copied = 0usize;
    if let Some(src) = src_files.filter(|d| d.is_dir()) {
        fn merge_dir(src: &Path, dst: &Path, copied: &mut usize) -> SResult<()> {
            std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
            for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let to = dst.join(entry.file_name());
                if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                    merge_dir(&entry.path(), &to, copied)?;
                } else if !to.exists() {
                    std::fs::copy(entry.path(), &to)
                        .map_err(|e| e.to_string())?;
                    *copied += 1;
                }
            }
            Ok(())
        }
        merge_dir(&src, &root.join("files"), &mut files_copied)?;
    }
    // 4. Swap the database in; stale sidecars never replay.
    let staged = root.join(format!(
        ".qimu.db.restore-{}-{}",
        std::process::id(),
        now_ms()
    ));
    std::fs::copy(&src_db, &staged).map_err(|e| e.to_string())?;
    {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
    }
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", db_path.display()));
        if side.exists() {
            std::fs::remove_file(&side).map_err(|e| e.to_string())?;
        }
    }
    let displaced = root.join(format!(
        ".qimu.db.displaced-{}-{}",
        std::process::id(),
        now_ms()
    ));
    let had_db = db_path.exists();
    if had_db {
        std::fs::rename(&db_path, &displaced).map_err(|e| e.to_string())?;
    }
    if let Err(e) = std::fs::rename(&staged, &db_path) {
        if had_db {
            let _ = std::fs::rename(&displaced, &db_path);
        }
        let _ = std::fs::remove_file(&staged);
        return Err(format!("恢复换入数据库失败，已还原原库：{e}"));
    }
    if had_db {
        let _ = std::fs::remove_file(&displaced);
    }
    Ok(LibraryRestoreOutcome {
        pre_restore_backup,
        restored_from: src_db,
        files_copied,
    })
}

#[cfg(test)]
mod retired_table_guard_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-retired-tables-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    #[test]
    fn open_never_creates_the_retired_old_model_tables() {
        let (store, root) = store();
        for table in [
            "assemblies",
            "showroom_pins",
            "pending_imports",
            "version_tags",
            "version_renumbers",
            "product_folders",
            "unit_publications",
            "units",
            "renditions",
            "versions",
            "version_use_sel",
            "version_lang_mounts",
            "indexes_tbl",
            "index_branches",
            "index_commits",
            "index_tags",
            "page_bindings",
            "pages",
            "page_aliases",
            "page_variants",
        ] {
            let n: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    params![table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "retired table {table} must not be created");
        }
        for table in ["module_versions", "module_page_groups"] {
            let n: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    params![table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "canonical table {table} must exist");
        }
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn open_drops_retired_old_model_tables_from_stock_libraries() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-r14-stock-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        {
            let conn = Connection::open(root.join("qimu.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE assemblies(id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL, entries_json TEXT NOT NULL, created_ms INTEGER NOT NULL);
                 INSERT INTO assemblies VALUES('a1', 'u1', 'legacy', '[]', 1);
                 CREATE TABLE showroom_pins(showroom_id TEXT NOT NULL, pos INTEGER NOT NULL, version_id TEXT NOT NULL, commit_id TEXT NOT NULL DEFAULT '', PRIMARY KEY(showroom_id, pos));
                 INSERT INTO showroom_pins VALUES('s1', 0, 'v1', 'c1');
                 CREATE TABLE pending_imports(id TEXT PRIMARY KEY, payload TEXT NOT NULL DEFAULT '');
                 INSERT INTO pending_imports VALUES('p1', '{}');
                 CREATE TABLE version_tags(id TEXT PRIMARY KEY, version_id TEXT NOT NULL, dim TEXT NOT NULL, value TEXT NOT NULL, strength TEXT NOT NULL DEFAULT 'fits', author TEXT NOT NULL);
                 INSERT INTO version_tags VALUES('t1', 'v1', 'free', 'x', 'fits', 'u1');
                 CREATE TABLE version_renumbers(id TEXT PRIMARY KEY, version_id TEXT NOT NULL, from_semver TEXT NOT NULL DEFAULT '', to_semver TEXT NOT NULL, reason TEXT NOT NULL DEFAULT '', by TEXT NOT NULL DEFAULT '', at_ms INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO version_renumbers VALUES('r1', 'v1', '1.0.0', '2.0.0', '', '', 1);
                 CREATE TABLE product_folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, owner_id TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT 'personal', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO product_folders VALUES('prf_a', 'x', 'u1', 'personal', 1, 10);
                 CREATE TABLE unit_publications(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, scope TEXT NOT NULL DEFAULT '');
                 INSERT INTO unit_publications VALUES('up1', 'u1', 'org_public');
                 CREATE TABLE units(id TEXT PRIMARY KEY, name TEXT NOT NULL, folder_id TEXT, group_id TEXT NOT NULL, maintainer TEXT NOT NULL, lead_lang TEXT NOT NULL DEFAULT 'zh', created_ms INTEGER NOT NULL);
                 INSERT INTO units VALUES('u1', 'legacy unit', NULL, 'g1', 'tester', 'zh', 1);
                 CREATE TABLE renditions(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, form TEXT NOT NULL, lang TEXT NOT NULL);
                 INSERT INTO renditions VALUES('rd1', 'u1', 'ppt', 'zh');
                 CREATE TABLE versions(id TEXT PRIMARY KEY, rendition_id TEXT NOT NULL, semver TEXT NOT NULL, major INTEGER NOT NULL, minor INTEGER NOT NULL, patch INTEGER NOT NULL, basis_revision INTEGER NOT NULL, author TEXT NOT NULL, created_ms INTEGER NOT NULL, published_ms INTEGER NOT NULL DEFAULT 0, fragment_hash TEXT NOT NULL, page_count INTEGER NOT NULL, pages_json TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'normal', lang TEXT NOT NULL DEFAULT '');
                 INSERT INTO versions VALUES('v1', 'rd1', '1.0.0', 1, 0, 0, 1, 'tester', 1, 1, 'h1', 1, '[]', 'normal', 'zh');
                 CREATE TABLE version_use_sel(unit_id TEXT NOT NULL, rendition_id TEXT NOT NULL, version_id TEXT NOT NULL, PRIMARY KEY(unit_id, rendition_id));
                 INSERT INTO version_use_sel VALUES('u1', 'rd1', 'v1');
                 CREATE TABLE version_lang_mounts(unit_id TEXT NOT NULL, version_id TEXT NOT NULL, lang TEXT NOT NULL, state TEXT NOT NULL, PRIMARY KEY(unit_id, version_id, lang));
                 INSERT INTO version_lang_mounts VALUES('u1', 'v1', 'en', 'mounted');
                 CREATE TABLE indexes_tbl(id TEXT PRIMARY KEY, name TEXT NOT NULL, folder_id TEXT, group_id TEXT NOT NULL, maintainer TEXT NOT NULL, created_ms INTEGER NOT NULL);
                 INSERT INTO indexes_tbl VALUES('i1', 'legacy index', NULL, 'g1', 'tester', 1);
                 CREATE TABLE index_branches(index_id TEXT NOT NULL, name TEXT NOT NULL, head_commit TEXT, PRIMARY KEY(index_id, name));
                 INSERT INTO index_branches VALUES('i1', 'main', 'c1');
                 CREATE TABLE index_commits(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, author TEXT NOT NULL, message TEXT NOT NULL, created_ms INTEGER NOT NULL, entries_json TEXT NOT NULL);
                 INSERT INTO index_commits VALUES('c1', 'i1', 'main', 'tester', 'legacy', 1, '[]');
                 CREATE TABLE index_tags(id TEXT PRIMARY KEY, index_id TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL, commit_id TEXT NOT NULL);
                 INSERT INTO index_tags VALUES('tg1', 'i1', 'main', 'v1', 'c1');
                 CREATE TABLE page_bindings(id TEXT PRIMARY KEY, unit_id TEXT NOT NULL, from_version_id TEXT NOT NULL, from_slot INTEGER NOT NULL, to_version_id TEXT NOT NULL, to_slot INTEGER NOT NULL, author TEXT NOT NULL, created_ms INTEGER NOT NULL);
                 INSERT INTO page_bindings VALUES('pb1', 'u1', 'v1', 0, 'v1', 0, 'tester', 1);
                 CREATE TABLE pages(id TEXT PRIMARY KEY, fp TEXT NOT NULL, hash TEXT NOT NULL);
                 INSERT INTO pages VALUES('pg1', 'fp1', 'h1');
                 CREATE TABLE page_aliases(loser_id TEXT PRIMARY KEY, winner_id TEXT NOT NULL, author TEXT NOT NULL, created_ms INTEGER NOT NULL);
                 INSERT INTO page_aliases VALUES('pg-old', 'pg1', 'tester', 1);
                 CREATE TABLE page_variants(id TEXT PRIMARY KEY, page_id TEXT NOT NULL, fp TEXT NOT NULL, hash TEXT NOT NULL, created_ms INTEGER NOT NULL);
                 INSERT INTO page_variants VALUES('pv1', 'pg1', 'fp2', 'h2', 1);",
            )
            .unwrap();
        }
        let table_count = |store: &Store| -> i64 {
            store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('assemblies', 'showroom_pins', 'pending_imports', 'version_tags', 'version_renumbers', 'product_folders', 'unit_publications', 'units', 'renditions', 'versions', 'version_use_sel', 'version_lang_mounts', 'indexes_tbl', 'index_branches', 'index_commits', 'index_tags', 'page_bindings', 'pages', 'page_aliases', 'page_variants')",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        let store = Store::open(&root).unwrap();
        assert_eq!(table_count(&store), 0, "stock tables must be dropped");
        // The store is fully usable after the drop.
        store
            .create_folder("r14-check", None, "showroom", None)
            .unwrap();
        drop(store);
        // Idempotent: reopening changes nothing and errors
        // on nothing.
        let store = Store::open(&root).unwrap();
        assert_eq!(table_count(&store), 0);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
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
    fn product_duplicate_deep_copies_material_rows_not_references() {
        let (store, root) = store();
        let p = store
            .create_product("储能柜", "工商业储能", "admin", "", None)
            .unwrap();
        let folder_id = store
            .create_product_material_folder(&p.id, "", "资料")
            .unwrap()
            .id;
        let m = store
            .add_product_material_body(
                &p.id, "intro", "介绍", "", "", "", "", "正文",
            )
            .unwrap();
        store.move_product_material(&m.id, &folder_id).unwrap();
        store
            .add_product_material(&p.id, "ppt", "演示", "module_index", "idx1", "", "")
            .unwrap();

        // Deep copy (line S3): header + file tree + material
        // rows travel; the referenced index does not, and the
        // copy is the copier's own personal product.
        let copy = store.duplicate_product(&p.id, None, "copier-1").unwrap();
        assert_ne!(copy.id, p.id);
        assert_eq!(copy.name, "储能柜 副本");
        assert_eq!(copy.origin, "personal");
        assert_eq!(copy.owner_id, "copier-1", "the copy is the copier's");
        let copied_folders = store.list_product_material_folders(&copy.id).unwrap();
        assert_eq!(copied_folders.len(), 1);
        assert_ne!(copied_folders[0].id, folder_id);
        let copied = store.list_product_materials(&copy.id).unwrap();
        assert_eq!(copied.len(), 2);
        let intro = copied.iter().find(|m| m.kind == "intro").unwrap();
        assert_eq!(intro.body, "正文");
        assert_eq!(intro.folder_id, copied_folders[0].id);
        let ppt = copied.iter().find(|m| m.kind == "ppt").unwrap();
        assert_eq!(ppt.ref_id, "idx1", "the reference rides verbatim");

        // Material copy carries all fields; transfer moves the
        // very row (identity survives).
        let dup = store.duplicate_product_material(&m.id, &copy.id).unwrap();
        assert_ne!(dup.id, m.id);
        assert_eq!(dup.body, "正文");
        assert_eq!(dup.folder_id, "", "cross-product copy lands unfiled");
        let moved = store.transfer_product_material(&m.id, &copy.id).unwrap();
        assert_eq!(moved.id, m.id);
        assert_eq!(moved.product_id, copy.id);
        assert_eq!(store.list_product_materials(&p.id).unwrap().len(), 1);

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

    #[test]
    fn product_snapshot_manifest_carries_every_material_kind() {
        let (store, root) = store();
        let p = store
            .create_product("储能柜", "工商业储能", "personal", "alice", None)
            .unwrap();
        let folder_id = store
            .create_product_material_folder(&p.id, "", "资料")
            .unwrap()
            .id;
        // A blob-form video, a legacy path-form PDF this
        // machine can read, a link, an intro, and a
        // canonical PPT reference with no resolvable
        // pages (the deck leg simply stands empty).
        let video_hash = store.file_put(b"video-bytes").unwrap();
        let video = store
            .add_product_material(
                &p.id,
                "video",
                "宣传片",
                "",
                "",
                &crate::store_misc::product_material_blob_path(
                    &video_hash,
                    "promo.mp4",
                ),
                "",
            )
            .unwrap();
        store.move_product_material(&video.id, &folder_id).unwrap();
        let pdf_path = root.join("spec.pdf");
        std::fs::write(&pdf_path, b"pdf-bytes").unwrap();
        let pdf = store
            .add_product_material(
                &p.id,
                "pdf",
                "规格书",
                "",
                "",
                &pdf_path.display().to_string(),
                "",
            )
            .unwrap();
        store
            .add_product_material(
                &p.id,
                "link",
                "官网",
                "",
                "",
                "",
                "https://example.com/a1",
            )
            .unwrap();
        store
            .add_product_material_body(
                &p.id, "intro", "介绍", "", "", "", "", "正文介绍",
            )
            .unwrap();
        store
            .add_product_material(
                &p.id, "ppt", "演示", "module_index", "idx-gone", "", "",
            )
            .unwrap();

        let (manifest, blobs) =
            store.product_snapshot_manifest(&p.id).unwrap().unwrap();
        assert_eq!(manifest["format"], "qimu-product-snapshot");
        assert_eq!(manifest["materials"].as_array().unwrap().len(), 5);
        assert!(blobs.contains(&video_hash));
        // The legacy PDF was ingested and its row
        // rewritten to the blob form.
        let pdf_row = store.get_product_material(&pdf.id).unwrap();
        let (pdf_hash, pdf_name) =
            crate::store_misc::product_material_blob_ref(&pdf_row.path)
                .unwrap();
        assert_eq!(pdf_name, "spec.pdf");
        assert!(blobs.contains(&pdf_hash));
        assert_eq!(store.file_get(&pdf_hash).unwrap(), b"pdf-bytes");
        // Link and intro ride verbatim.
        let mats = manifest["materials"].as_array().unwrap();
        let link = mats.iter().find(|m| m["kind"] == "link").unwrap();
        assert_eq!(link["url"], "https://example.com/a1");
        let intro = mats.iter().find(|m| m["kind"] == "intro").unwrap();
        assert_eq!(intro["body"], "正文介绍");

        // The share snapshot is the manifest even with
        // no PPT pages, and the fingerprint moves when
        // a non-PPT material changes.
        let snap = store
            .share_snapshot_bytes("product", &p.id)
            .unwrap()
            .unwrap();
        let parsed: serde_json::Value =
            serde_json::from_slice(&snap).unwrap();
        assert_eq!(parsed["format"], "qimu-product-snapshot");
        let fp1 = store.share_source_fingerprint("product", &p.id);
        store
            .update_product_material(&video.id, Some("新宣传片"), None)
            .unwrap();
        let fp2 = store.share_source_fingerprint("product", &p.id);
        assert_ne!(fp1, fp2);

        // Landing into a fresh store: the whole product
        // stands as the receiver's own, blobs verified.
        let (mut store2, root2) = self::store();
        let blob_bytes: Vec<(String, Vec<u8>)> = blobs
            .iter()
            .map(|h| (h.clone(), store.file_get(h).unwrap()))
            .collect();
        let landed = store2
            .land_product_snapshot_manifest(&manifest, &blob_bytes, "bob")
            .unwrap();
        assert_ne!(landed.id, p.id);
        assert_eq!(landed.origin, "personal");
        assert_eq!(landed.owner_id, "bob");
        let landed_mats = store2.list_product_materials(&landed.id).unwrap();
        assert_eq!(landed_mats.len(), 5);
        // The PPT row pointed at a foreign index with no
        // deck to rebuild from: the integrity check names
        // it instead of the list looking complete.
        let issues = store2.product_material_issues(&landed.id).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "ppt");
        assert!(!issues[0].repairable);
        let landed_video =
            landed_mats.iter().find(|m| m.kind == "video").unwrap();
        assert_eq!(
            store2.file_get(&video_hash).unwrap(),
            b"video-bytes"
        );
        assert!(!landed_video.folder_id.is_empty());
        assert_ne!(landed_video.folder_id, folder_id);
        let landed_link =
            landed_mats.iter().find(|m| m.kind == "link").unwrap();
        assert_eq!(landed_link.url, "https://example.com/a1");
        // GC marks cover the material blobs.
        let refs = store2.referenced_file_hashes().unwrap();
        assert!(refs.contains(&video_hash));
        assert!(refs.contains(&pdf_hash));

        drop(store);
        drop(store2);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(root2).unwrap();
    }

    #[test]
    fn product_excel_material_roundtrip_and_snapshot_blob() {
        // Excel material kind (line C, user ruling
        // 2026-12-19): the eighth material kind beside the
        // standing seven — a file material like Word, so
        // it rides the blob path, opens with the system
        // default program, and travels in the product
        // snapshot manifest by blob. No new open ability.
        assert!(crate::store_misc::product_material_is_file_kind("excel"));
        let (store, root) = store();
        let p = store
            .create_product("储能柜", "", "personal", "alice", None)
            .unwrap();
        // Blob form (.xlsx) and legacy path form (.xls).
        let xlsx_hash = store.file_put(b"xlsx-bytes").unwrap();
        let xlsx = store
            .add_product_material(
                &p.id,
                "excel",
                "参数表",
                "",
                "",
                &crate::store_misc::product_material_blob_path(
                    &xlsx_hash,
                    "params.xlsx",
                ),
                "",
            )
            .unwrap();
        let xls_path = root.join("legacy.xls");
        std::fs::write(&xls_path, b"xls-bytes").unwrap();
        let xls = store
            .add_product_material(
                &p.id,
                "excel",
                "旧参数表",
                "",
                "",
                &xls_path.display().to_string(),
                "",
            )
            .unwrap();
        // Roundtrip: rows read back verbatim, display
        // name is the original file name for the blob form.
        let mats = store.list_product_materials(&p.id).unwrap();
        assert_eq!(mats.len(), 2);
        assert!(mats.iter().all(|m| m.kind == "excel"));
        assert_eq!(
            crate::store_misc::product_material_display_path(&xlsx.path),
            "params.xlsx"
        );
        // Snapshot manifest carries both Excel blobs; the
        // legacy .xls row is ingested and rewritten to
        // the blob form like every file material.
        let (manifest, blobs) =
            store.product_snapshot_manifest(&p.id).unwrap().unwrap();
        assert!(blobs.contains(&xlsx_hash));
        let xls_row = store.get_product_material(&xls.id).unwrap();
        let (xls_hash, xls_name) =
            crate::store_misc::product_material_blob_ref(&xls_row.path)
                .unwrap();
        assert_eq!(xls_name, "legacy.xls");
        assert!(blobs.contains(&xls_hash));
        assert_eq!(store.file_get(&xls_hash).unwrap(), b"xls-bytes");
        let rows = manifest["materials"].as_array().unwrap();
        assert_eq!(rows.iter().filter(|m| m["kind"] == "excel").count(), 2);
        // Landing into a fresh store keeps the kind and
        // the bytes; a material copy carries the row whole.
        let (store2, root2) = self::store();
        let blob_bytes: Vec<(String, Vec<u8>)> = blobs
            .iter()
            .map(|h| (h.clone(), store.file_get(h).unwrap()))
            .collect();
        let landed = store2
            .land_product_snapshot_manifest(&manifest, &blob_bytes, "bob")
            .unwrap();
        let landed_mats = store2.list_product_materials(&landed.id).unwrap();
        assert_eq!(
            landed_mats.iter().filter(|m| m.kind == "excel").count(),
            2
        );
        assert_eq!(store2.file_get(&xlsx_hash).unwrap(), b"xlsx-bytes");
        let dup = store.duplicate_product_material(&xlsx.id, &p.id).unwrap();
        assert_eq!(dup.kind, "excel");
        assert_eq!(dup.path, xlsx.path);

        drop(store);
        drop(store2);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(root2).unwrap();
    }

}
