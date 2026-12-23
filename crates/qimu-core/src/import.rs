//! Import orchestration (§5.8 + §3.1),
//! sunk from the server's HTTP handlers (local-first P1, design
//! §6.2/§7) so every frontend runs the identical sequence: the
//! server stays a thin shell over these methods, and the desktop
//! client's in-process local library calls them directly — import
//! lands in the library the caller owns, never "in whichever store
//! happens to sit behind an HTTP connection".
//!
//! The sequences below are transcribed from the handlers they
//! replace, step for step and error string for error string.
//! One deliberate departure (audit N4): a block failing
//! mid-import used to leave earlier blocks committed while the
//! message claimed the batch was rolled back. The staged flow
//! now rolls its own writes back on failure and is idempotent
//! across retries, and the messages say what actually happens.

mod reuse;

/// One module's import-record summary (ruling
/// 2026-12-21: 导入次数单独记录，批次区分一次操作与
/// 多块落地）: how many import operations landed in the
/// module, how many blocks they landed, how many of
/// those blocks reused a standing version instead of
/// minting a number, and when the last one landed. A
/// module no import ever landed in reads all zeros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleImportStats {
    /// Distinct import operations (batches). A ledger
    /// row written before batches existed carries no
    /// batch id and counts as its own batch: its
    /// grouping is unknowable and never guessed.
    pub batches: i64,
    /// Landed blocks (ledger rows), reused and fresh.
    pub occurrences: i64,
    /// Blocks that reused a standing formal version
    /// instead of taking a new formal number.
    pub reused: i64,
    /// `created_ms` of the newest ledger row; 0 when
    /// the module has no import record at all.
    pub last_created_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ImportPlacement {
    pub single_page: Option<crate::module_model::SinglePageRef>,
    pub reused: bool,
    pub page_order: Vec<usize>,
}

/// Exact placement recorded during the import transaction.
#[derive(serde::Serialize)]
pub struct ImportedVersion {
    pub version: crate::module_model::ModuleVersion,
    pub page_count: usize,
    pub language: String,
    pub reused: bool,
    pub page_order: Vec<usize>,
}

use crate::auth::{new_id, now_ms};
use crate::pptx::{self, Package};
use crate::store::Store;
use crate::SemVer;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Stage timing for the import pipeline (perf line P4),
/// opt-in via `QIMU_IMPORT_TIMING=1` in the environment:
/// one `[qimu-import]` line per stage on stderr, so a large
/// deck's open / commit / lazy-split cost can be attributed
/// on a real machine without a profiler. Off by default —
/// the check is one env lookup per import stage entry, and
/// nothing is printed or allocated per page.
struct ImportTimer {
    label: &'static str,
    start: std::time::Instant,
    last: std::time::Instant,
    enabled: bool,
}

impl ImportTimer {
    fn new(label: &'static str) -> Self {
        let now = std::time::Instant::now();
        ImportTimer {
            label,
            start: now,
            last: now,
            enabled: std::env::var_os("QIMU_IMPORT_TIMING").is_some(),
        }
    }

    fn lap(&mut self, stage: &str) {
        if self.enabled {
            let now = std::time::Instant::now();
            eprintln!(
                "[qimu-import] {} {}={}ms total={}ms",
                self.label,
                stage,
                now.duration_since(self.last).as_millis(),
                now.duration_since(self.start).as_millis()
            );
            self.last = now;
        }
    }
}

/// The text fingerprint of an already-split single-page
/// fragment (perf line P4): exactly `store::page_text_fp`
/// of the fragment's bytes, computed from the in-memory
/// package — the byte form re-unzipped the fragment and
/// re-fingerprinted its slide (hashing its media) just to
/// read its text, once per page per import.
fn fragment_text_fp(single: &Package) -> String {
    let Ok(parts) = pptx::slide_parts(single) else {
        return String::new();
    };
    let Some((part, _)) = parts.first() else {
        return String::new();
    };
    let Ok(xml) = single.get_text(part) else {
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

/// The loose fingerprint of an already-split fragment:
/// exactly `store::page_loose_fp` of its bytes, from the
/// in-memory package (see `fragment_text_fp`).
fn fragment_loose_fp(single: &Package) -> String {
    let Ok(parts) = pptx::slide_parts(single) else {
        return String::new();
    };
    let Some((part, _)) = parts.first() else {
        return String::new();
    };
    pptx::page_loose_fingerprint(single, part)
}

/// One block of an import request: the pages of the source deck
/// that become one content unit (the server's `ImportBlock` wire
/// shape, minus transport concerns).
///
/// The canonical import plan (fingerprint port design §3) reuses
/// this very shape: the open phase produces a plan of these
/// blocks and the commit phase executes the (possibly adjusted)
/// plan it is handed. Two fields are legacy rendition concepts
/// with no canonical counterpart: `form` is ignored by the
/// canonical commit, and `lang`, when set, overrides the landing
/// language of the block's pages (each page otherwise lands in
/// the language the open phase decided for it).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBlockSpec {
    pub name: String,
    pub pages: Vec<usize>,
    pub form: Option<String>,
    pub lang: Option<String>,
}

/// One page of an opened canonical module import (fingerprint
/// port design §1.3, open phase): everything the commit phase
/// needs, read from the deck and from the library's canonical
/// content records, before anything is written.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleImportPagePlan {
    /// 0-based position in the deck.
    pub index: usize,
    /// The page's exact content fingerprint (the import
    /// path's reuse key; never an entity identity).
    pub fingerprint: String,
    pub title: String,
    pub description: String,
    /// The language group this page will land in (explicit
    /// language first, else per-page auto-detection, else zh).
    /// For a fingerprint-known page this is only the planned
    /// language: commit re-decides the landing under the
    /// language recheck rule (fingerprint port design §6.2).
    pub language: String,
    /// Whether `language` was named by the caller (the import's
    /// explicit language) rather than decided by detection:
    /// the new reference's landing provenance (design V2 §5)
    /// and the recheck's first gate both read it.
    #[serde(default)]
    pub language_explicit: bool,
    /// Whether `language` is only the standing default
    /// (zh) because detection reached NO verdict -- the
    /// planned state carries that inconclusiveness, so the
    /// commit's recheck can decide a known page from its
    /// standing auto facts instead of treating the default
    /// as a Chinese verdict. Serde-defaulted false: a plan
    /// serialized before this field existed keeps its
    /// language as a conclusion, exactly as it landed then.
    #[serde(default)]
    pub language_is_default: bool,
    /// The slide's speaker notes (讲稿), recorded on the
    /// content record when the page is created.
    pub notes_text: String,
    /// The live page entity this fingerprint already
    /// identifies (merge-followed), when the library knows the
    /// page. Informational for the caller: commit re-checks
    /// inside its transaction and stays correct if the entity
    /// set moved between open and commit.
    pub known_page_id: Option<String>,
}

/// The result of opening a PPTX for canonical module import
/// (fingerprint port design §1.3): a per-page plan plus the
/// content hash of the source deck in the file store. Opening
/// writes no canonical rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleImportOpened {
    pub pages: Vec<ModuleImportPagePlan>,
    /// Content hash of the source deck bytes in the file
    /// store (stored by the open phase; a later lazy/commit
    /// stage can re-read the deck from it).
    pub deck_hash: String,
    /// How many of the deck's pages the library already knows
    /// by fingerprint.
    pub known_pages: usize,
    /// The deck's section list, when it carries one (a hint
    /// layer: `deck_sections` degrades to None on any
    /// structural oddity). Serde-defaulted so an opened state
    /// serialized before this field existed still reads.
    #[serde(default)]
    pub sections: Option<Vec<pptx::SectionSpan>>,
    /// The default import plan (design §3): one block per
    /// section, or a single block covering the whole deck
    /// when it has no sections. The caller may adjust the
    /// plan (rename / merge / remove blocks) and hand it back
    /// to a planned commit; the plan is the seam the lazy
    /// stage (P5-4) and the auto-index (P5-5) anchor on.
    #[serde(default)]
    pub plan: Vec<ImportBlockSpec>,
    /// The source file's name as the caller named it at
    /// open (ruling 2026-12-21: the occurrence ledger
    /// records the real filename). The commit carriers
    /// write it into every ledger row of the operation;
    /// an opened state serialized before this field
    /// existed reads as empty -- that commit genuinely
    /// has no filename source, and the ledger says so
    /// instead of inventing one.
    #[serde(default)]
    pub filename: String,
}

impl ModuleImportOpened {
    /// How many of the given slide indices the library
    /// already knows by fingerprint -- the plan preview's
    /// per-block reuse count. A preview number, not a
    /// promise: commit re-takes the reuse decision inside
    /// its transaction.
    pub fn known_count(&self, pages: &[usize]) -> usize {
        pages
            .iter()
            .filter(|&&i| {
                self.pages
                    .get(i)
                    .map(|p| p.known_page_id.is_some())
                    .unwrap_or(false)
            })
            .count()
    }
}

/// The default import plan for a deck (design §3.2): one
/// block per section span -- an unnamed span takes the file
/// stem, exactly as the legacy grouping mapped spans to
/// specs -- or, for a sectionless deck, one block named
/// after the stem covering every slide in deck order.
pub fn default_import_plan(
    sections: &Option<Vec<pptx::SectionSpan>>,
    slide_count: usize,
    stem: &str,
) -> Vec<ImportBlockSpec> {
    match sections {
        Some(spans) if !spans.is_empty() => spans
            .iter()
            .map(|sp| ImportBlockSpec {
                name: if sp.name.trim().is_empty() {
                    stem.to_string()
                } else {
                    sp.name.clone()
                },
                pages: sp.pages.clone(),
                form: None,
                lang: None,
            })
            .collect(),
        _ => vec![ImportBlockSpec {
            name: stem.to_string(),
            pages: (0..slide_count).collect(),
            form: None,
            lang: None,
        }],
    }
}

/// Rename one block of an import plan (a pure plan-level
/// adjustment, design §3.3: no store is touched; the commit
/// phase re-validates the whole plan before writing).
pub fn plan_rename_block(
    plan: &mut [ImportBlockSpec],
    block: usize,
    name: &str,
) -> Result<(), String> {
    let spec = plan
        .get_mut(block)
        .ok_or_else(|| "计划块不存在".to_string())?;
    spec.name = name.to_string();
    Ok(())
}

/// Merge the block after `block` into it (design §3.3's
/// adjacent merge): the surviving block keeps its name --
/// or takes the merged block's when its own is empty -- and
/// its pages gain the merged block's pages in order.
pub fn plan_merge_adjacent(
    plan: &mut Vec<ImportBlockSpec>,
    block: usize,
) -> Result<(), String> {
    if block + 1 >= plan.len() {
        return Err("没有可合并的下一块".to_string());
    }
    let next = plan.remove(block + 1);
    let target = &mut plan[block];
    if target.name.trim().is_empty() {
        target.name = next.name;
    }
    if target.lang.is_none() {
        target.lang = next.lang;
    }
    target.pages.extend(next.pages);
    Ok(())
}

/// Remove one block from an import plan; its pages are
/// simply not imported. The last remaining block cannot be
/// removed -- cancelling the import is the way to land
/// nothing at all.
pub fn plan_remove_block(
    plan: &mut Vec<ImportBlockSpec>,
    block: usize,
) -> Result<ImportBlockSpec, String> {
    if plan.len() <= 1 {
        return Err("导入计划至少保留一块".to_string());
    }
    if block >= plan.len() {
        return Err("计划块不存在".to_string());
    }
    Ok(plan.remove(block))
}

/// Validate a caller-adjusted import plan against the
/// opened deck before any write: the plan must name at
/// least one block, every block must be non-empty, every
/// page index must be in range, and no page may appear
/// twice. Pages the plan does not mention are not imported
/// (a removed block's pages land nowhere).
fn validate_import_plan(
    opened: &ModuleImportOpened,
    plan: &[ImportBlockSpec],
) -> Result<(), String> {
    if plan.is_empty() {
        return Err("导入计划为空，导入未执行".to_string());
    }
    let total = opened.pages.len();
    let mut seen = vec![false; total];
    for block in plan {
        if block.pages.is_empty() {
            return Err("导入计划包含空块，导入未执行".to_string());
        }
        for &index in &block.pages {
            if index >= total {
                return Err("导入计划包含越界页码，导入未执行".to_string());
            }
            if seen[index] {
                return Err("导入计划中同一页出现多次，导入未执行".to_string());
            }
            seen[index] = true;
        }
    }
    Ok(())
}

/// Land ONE page of an opened import inside the caller's
/// transaction: the shared per-page step of every import
/// carrier (design §1.3). The reuse decision is re-taken here
/// for every page -- an entity created earlier in this same
/// transaction (a duplicate slide inside one deck, or an
/// earlier block's page) is seen and reused, and only a page
/// with no fingerprint hit anywhere is created, with its
/// canonical content record and speaker notes. Returns the
/// language the page actually landed in (post-recheck, not
/// the plan's guess) and the entity it landed as.
///
/// `insert` selects the reference's place in its group:
/// None appends (the one-shot commit, whose pages land in
/// deck order), Some((rank, rank_peers)) splices the
/// reference in by deck rank (the lazy split, whose pages
/// may land out of order into a group other pages already
/// stand in — the peers map the group's standing references
/// to their ranks, read off the pending record; design
/// §4.2).
///
/// `lazy_faults` arms the lazy pipeline's intra-transaction
/// crash points (design V2 §4.4 points 3/4) inside this
/// landing; the one-shot commit passes false — and the
/// points can only be armed by a test process in the first
/// place (see LAZY_FAULT_ENV).
#[allow(clippy::too_many_arguments)]
fn land_one_page_tx(
    conn: &Connection,
    version_id: &str,
    opened: &ModuleImportOpened,
    index: usize,
    fragment: &(String, String, String),
    lang_override: Option<&str>,
    insert: Option<(i64, &[(String, i64)])>,
    lazy_faults: bool,
    provenance_override: Option<&str>,
) -> Result<(String, String, String), String> {
    let plan = &opened.pages[index];
    let (hash, text_fp, loose_fp) = fragment;
    // A language named on the block is an explicit landing
    // decision for the whole block (the legacy chain's
    // deck-language fill); without one, the page plan's own
    // standing decides, exactly as the one-shot commit
    // reads it (line P5-6).
    let (planned_language, language_explicit, planned_is_default) = match lang_override {
        Some(language) if !language.trim().is_empty() => {
            (normalize_import_language(language), true, false)
        }
        _ => (
            normalize_import_language(&plan.language),
            plan.language_explicit,
            plan.language_is_default && !plan.language_explicit,
        ),
    };
    // The new reference's landing provenance (design V2
    // §5): the caller named the language, or this import
    // decided the landing itself. A carrier whose placement
    // was decided by a user gesture rather than by the
    // language facts (the showroom paste, line SR1-d) passes
    // an override — `manual`, amendment note 4's stamp for
    // gesture placements — and it wins over the derivation.
    let provenance = provenance_override.unwrap_or(if language_explicit {
        "explicit"
    } else {
        "auto"
    });
    let known = crate::module_model::find_page_id_by_fingerprint(conn, &plan.fingerprint)
        .map_err(|e| e.to_string())?;
    // Crash point 3 (design V2 §4.4): the process dies
    // inside the landing, before the entity is created. The
    // surrounding transaction rolls everything back, which
    // is exactly the recovery invariant under test.
    if lazy_faults && lazy_fault_armed(LAZY_FAULT_DURING_ENTITY) {
        return Err("懒拆注入故障：页面实体创建前崩溃".to_string());
    }
    match known {
        Some(page_id) => {
            // Language recheck (fingerprint port design
            // §6.2): a fingerprint-known page's landing is
            // re-decided against the facts the library
            // already holds for the entity -- never against
            // this deck's text alone. An explicit language
            // stands as planned; no existing reference is
            // ever moved by the recheck.
            let landing = if language_explicit {
                planned_language.clone()
            } else {
                let existing =
                    crate::module_model::reference_group_languages(conn, &page_id)
                        .map_err(|e| e.to_string())?;
                // No detection verdict: pass the empty
                // no-conclusion marker, never the zh
                // default dressed as a verdict.
                recheck_landing_language(
                    if planned_is_default { "" } else { &planned_language },
                    &existing,
                )
            };
            // Crash point 4: the process dies before the
            // reference is created (same rollback invariant).
            if lazy_faults && lazy_fault_armed(LAZY_FAULT_DURING_REFERENCE) {
                return Err("懒拆注入故障：页面引用创建前崩溃".to_string());
            }
            let page = match insert {
                Some((rank, rank_peers)) => crate::module_model::insert_reference_at_prov_tx(
                    conn, version_id, &landing, &page_id, rank, rank_peers, provenance,
                ),
                None => crate::module_model::append_reference_prov_tx(
                    conn, version_id, &landing, &page_id, provenance,
                ),
            }
            .map_err(|e| e.to_string())?;
            Ok((landing, page.id, page.reference_id))
        }
        None => {
            // A brand-new page has no standing facts for
            // the recheck to consult: a no-verdict plan
            // lands at the standing default, whatever
            // preview language the open phase recorded.
            let landing_language = if planned_is_default {
                "zh".to_string()
            } else {
                planned_language.clone()
            };
            // Crash point 4 on the creation branch: the
            // entity, its content record and its reference
            // are one primitive inside this transaction, so
            // the point stands at the primitive's door (the
            // rollback invariant is the same).
            if lazy_faults && lazy_fault_armed(LAZY_FAULT_DURING_REFERENCE) {
                return Err("懒拆注入故障：页面引用创建前崩溃".to_string());
            }
            let page = match insert {
                Some((rank, rank_peers)) => crate::module_model::insert_page_with_content_at_prov_tx(
                    conn,
                    version_id,
                    &landing_language,
                    hash,
                    &plan.fingerprint,
                    text_fp,
                    loose_fp,
                    &plan.title,
                    &plan.description,
                    &plan.notes_text,
                    rank,
                    rank_peers,
                    provenance,
                ),
                None => crate::module_model::append_page_with_content_prov_tx(
                    conn,
                    version_id,
                    &landing_language,
                    hash,
                    &plan.fingerprint,
                    text_fp,
                    loose_fp,
                    &plan.title,
                    &plan.description,
                    &plan.notes_text,
                    provenance,
                ),
            }
            .map_err(|e| e.to_string())?;
            Ok((landing_language, page.id, page.reference_id))
        }
    }
}

/// Born-formal step of every import carrier (line UJ,
/// ruling 2026-12-06): an import's version is formalized
/// inside the very transaction that created it and landed
/// its pages, so module, version, page groups and page
/// entities commit together and the version is never
/// observable as a draft. The number comes from the
/// standing generator through
/// [`crate::module_model::formalize_version_in_tx`] — the
/// same entry the formalize path uses. The increment is
/// Minor: the dispatch surface's standing default for an
/// unspecified bump, and an import is a new body of
/// content rather than a small fix. A fresh module's first
/// formal number is 1.0.0 under every increment, so the
/// choice only bites for imports into a module that
/// already holds formal versions, where each block takes
/// the module's next formal number in plan order.
fn formalize_import_version_tx(
    conn: &Connection,
    version_id: &str,
) -> Result<crate::module_model::ModuleVersion, String> {
    crate::module_model::formalize_version_in_tx(
        conn,
        version_id,
        crate::semver::Increment::Minor,
    )
    .map_err(|e| e.to_string())
}

/// The import model's core principle (ruling
/// 2026-12-21): a page holds the one content, a module
/// version carries content evolution, an index carries
/// composition and order, and the import record carries
/// the import act itself. Content change alone mints a
/// new version number; a composition change (same pages,
/// another order or grouping) is carried by an index,
/// never by a version; a repeated operation (the same
/// deck imported again) is carried by this ledger,
/// never by a version either. Every carrier below --
/// one-shot, into-module, lazy -- is judged against
/// that split.
///
/// Record one landed import block in the occurrence ledger
/// (user ruling 2026-12-21: a re-import of the same deck
/// reuses the standing formal version and takes no new
/// number, so the import count is recorded separately).
/// Every carrier calls this inside the very transaction
/// that lands (or reuses) the block's version: the ledger
/// row commits or rolls back with the content, never a
/// count for an import that failed, never a landed import
/// with no count. `source_key` is the lazy carrier's
/// exactly-once key (its completion jump re-drives after a
/// crash, and the unique partial index turns the re-drive's
/// insert into a no-op); the one-shot carriers pass an
/// empty key and always append one row per block.
/// `batch_id` names the one user import operation the
/// block belongs to (ruling 2026-12-21): every block of
/// the operation carries the same batch, so the module's
/// 导入次数 counts operations while the rows still count
/// blocks. `filename` is the source file's real name as
/// the carrier knows it.
fn record_import_occurrence_tx(
    conn: &Connection,
    module_id: &str,
    version_id: &str,
    reused: bool,
    filename: &str,
    source_key: &str,
    batch_id: &str,
) -> Result<(), String> {
    // Only the keyed (lazy) insert may ignore a conflict —
    // that conflict IS the exactly-once guard. An unkeyed
    // one-shot insert failing must fail the import's
    // transaction, never silently drop the count.
    let verb = if source_key.is_empty() {
        "INSERT"
    } else {
        "INSERT OR IGNORE"
    };
    conn.execute(
        &format!(
            "{verb} INTO module_import_occurrences\
             (id,module_id,version_id,reused,filename,source_key,batch_id,created_ms) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)"
        ),
        rusqlite::params![
            new_id("mio"),
            module_id,
            version_id,
            reused as i64,
            filename,
            source_key,
            batch_id,
            now_ms(),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Create a fresh module and its fresh draft version
/// inside the caller's transaction: the shared
/// host-construction segment of the new-module landing
/// chains (the planned import commit's new-modules
/// carrier and the clipboard fragment landing, line WT).
/// What happens to the draft afterwards is the carrier's
/// own decision and stays outside this helper: the import
/// commit formalizes it in the same transaction (line
/// UJ), and the fragment landing does the same (line XS,
/// ruling 2026-12-07).
fn create_module_and_draft_tx(
    conn: &Connection,
    name: &str,
    group_id: &str,
    folder_id: &str,
) -> Result<
    (
        crate::module_model::Module,
        crate::module_model::ModuleVersion,
    ),
    String,
> {
    let module = if group_id.trim().is_empty() {
        crate::module_model::create_module(conn, name, "")
    } else {
        crate::module_model::create_module_in_group(conn, name, "", group_id, folder_id)
    }
    .map_err(|e| e.to_string())?;
    let version = crate::module_model::create_version(
        conn,
        &module.id,
        crate::module_model::VersionKind::Draft,
        None,
    )
    .map_err(|e| e.to_string())?;
    Ok((module, version))
}

/// Land one block's pages into a fresh version inside the
/// commit transaction (design §1.3's per-page step, shared
/// by every planned-commit carrier -- and by the clipboard
/// fragment landing, which rides this same segment with
/// its channel-named language as the block override and a
/// `manual` provenance override, line WT): each page goes
/// through [`land_one_page_tx`] in block order. The
/// version is a draft at this step only; the import
/// carriers formalize it before the transaction commits
/// (line UJ) -- the fragment carrier deliberately does
/// not (line SR1-d).
fn land_pages_tx(
    conn: &Connection,
    version_id: &str,
    opened: &ModuleImportOpened,
    indices: &[usize],
    fragments: &[(String, String, String)],
    lang_override: Option<&str>,
    provenance_override: Option<&str>,
) -> Result<(usize, Option<String>), String> {
    let mut landed = 0usize;
    // The language the block's FIRST page actually lands in
    // (post-recheck, not the plan's guess): the auto-index's
    // entry language (design §5.2 names the block's main
    // language as its first page's landing language).
    let mut first_language: Option<String> = None;
    for &index in indices {
        let (landing, _page_id, _reference_id) = land_one_page_tx(
            conn,
            version_id,
            opened,
            index,
            &fragments[index],
            lang_override,
            None,
            false,
            provenance_override,
        )?;
        if first_language.is_none() {
            first_language = Some(landing);
        }
        landed += 1;
    }
    Ok((landed, first_language))
}

/// Import-side language codes compare and land in one
/// canonical spelling: trimmed, lowercased ("EN" -> "en"),
/// matching the group storage's own normalization, so an
/// explicit/block language can never split one language
/// into two groups or miss a reuse match on case alone.
fn normalize_import_language(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// An explicit choice on the current import bypasses this function.
/// A corrected reference outranks an old explicit import. A
/// conclusive detection verdict outranks automatic history
/// (guesses are re-evaluated, not accumulated as votes);
/// only a NO-VERDICT plan (empty `planned`) consults the
/// auto facts, taking their plurality -- the latest auto
/// landing breaks a tie -- and the standing zh default
/// applies only when no auto history exists at all.
fn recheck_landing_language(planned: &str, existing: &[(String, String)]) -> String {
    for source in ["manual", "explicit"] {
        if let Some((language, _)) = existing.iter().rev()
            .find(|(lang, provenance)| provenance == source && !lang.trim().is_empty())
        {
            return normalize_import_language(language);
        }
    }
    let planned = normalize_import_language(planned);
    if !planned.is_empty() {
        return planned;
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (language, provenance) in existing {
        if provenance != "auto" || language.trim().is_empty() {
            continue;
        }
        let language = normalize_import_language(language);
        match counts.iter_mut().find(|(lang, _)| *lang == language) {
            Some((_, count)) => *count += 1,
            None => counts.push((language, 1)),
        }
    }
    let Some(best) = counts.iter().map(|(_, count)| *count).max() else {
        return "zh".to_string();
    };
    existing.iter().rev()
        .filter(|(_, provenance)| provenance == "auto")
        .map(|(language, _)| normalize_import_language(language))
        .find(|language| {
            counts.iter().any(|(lang, count)| lang == language && *count == best)
        })
        .unwrap_or_else(|| "zh".to_string())
}

/// The outcome of an import's auto-index completion step
/// (design §5.2, line P5-5): the index that was built, or the
/// reason it was not — with the durable index_failed record's
/// ID when the failure was recorded for retry. All fields
/// empty means the import simply had nothing to index.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportAutoIndexOutcome {
    pub index_id: Option<String>,
    pub index_name: Option<String>,
    pub warning: Option<String>,
    pub failure_id: Option<String>,
}

/// Crash-point fault injection for the lazy split pipeline
/// (design V2 §4.4): the eight points at which a process can
/// die mid-import, numbered as the design lists them. A test
/// arms one point through the QIMU_LAZY_FAULT_POINT
/// environment variable (never set in production, where the
/// check therefore never fires); a split/open call reaching
/// an armed point returns an error WITHOUT committing
/// anything the point guards, simulating the crash — the
/// recovery the test then drives is the ordinary resume
/// path, so what is verified is the pipeline's real
/// idempotency, not a test double's.
pub const LAZY_FAULT_ENV: &str = "QIMU_LAZY_FAULT_POINT";

/// Before the pending record exists (lazy open, entry).
pub const LAZY_FAULT_BEFORE_RECORD: u8 = 1;
/// Inside the placeholder/record creation transaction.
pub const LAZY_FAULT_DURING_PLACEHOLDERS: u8 = 2;
/// Inside a page landing, before the entity is created.
pub const LAZY_FAULT_DURING_ENTITY: u8 = 3;
/// Inside a page landing, before the reference is created.
pub const LAZY_FAULT_DURING_REFERENCE: u8 = 4;
/// Inside a page landing, before the pending page's landed
/// mark is written.
pub const LAZY_FAULT_BEFORE_PAGE_MARK: u8 = 5;
/// After a page landing's transaction committed, before the
/// worker sees the result.
pub const LAZY_FAULT_AFTER_PAGE_COMMIT: u8 = 6;
/// After the last page landed, before the auto-index build.
pub const LAZY_FAULT_BEFORE_AUTO_INDEX: u8 = 7;
/// After the auto-index build (success or recorded failure),
/// before the pending record is deleted.
pub const LAZY_FAULT_AFTER_AUTO_INDEX: u8 = 8;

fn lazy_fault_armed(point: u8) -> bool {
    match std::env::var(LAZY_FAULT_ENV) {
        Ok(raw) => raw.trim().parse::<u8>().ok() == Some(point),
        Err(_) => false,
    }
}

/// The result of opening a deck the lazy way (design §4):
/// the deck's placeholder modules/drafts and its durable
/// pending record exist; no page has landed yet. `state` is
/// "dup_hold" when the whole-deck duplicate gate holds the
/// import (and `duplicate` names the match) — nothing splits
/// until the decision releases it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleLazyOpened {
    pub pending_id: String,
    pub slide_count: usize,
    pub state: String,
    #[serde(default)]
    pub duplicate: Option<crate::module_model::ModuleIndexSeqMatch>,
}

/// One pending page's standing in a lazy import state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleLazyPageState {
    pub slide_index: usize,
    /// pending / landed / failed / gone.
    pub state: String,
    pub page_id: Option<String>,
}

/// One lazy import's current state, as the resume path, the
/// status surface and the duplicate decision consume it.
/// Only in-flight imports appear (completion deletes the
/// record); a failed import stays listed until dismissed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleLazyState {
    pub pending_id: String,
    pub filename: String,
    pub stem: String,
    pub slide_count: usize,
    pub split_count: usize,
    /// splitting / dup_hold / failed.
    pub state: String,
    pub error: String,
    #[serde(default)]
    pub duplicate: Option<crate::module_model::ModuleIndexSeqMatch>,
    pub pages: Vec<ModuleLazyPageState>,
    /// The auto-index this import's completion built, once
    /// built (mirrored onto the record before its deletion).
    #[serde(default)]
    pub index_id: Option<String>,
    #[serde(default)]
    pub index_failure_id: Option<String>,
}

/// Where a lazy import's blocks land (the two carriers of
/// design §3.2, lazy form).
enum LazyTarget {
    NewModules { group_id: String, folder_id: String },
    ExistingModule(String),
}

/// One page's fragment, ready to land — or the fingerprint
/// gate's verdict that it must not.
enum LazyFragment {
    Ready((String, String, String)),
    GateFailed,
}

/// A lazy import's deck, loaded and split-prepared ONCE for
/// a batch of split steps (perf line P4). The single-step
/// road re-read the whole deck from the file store,
/// re-unzipped it, and re-fingerprinted every slide for
/// EVERY page landed — O(pages × deck) I/O and hashing that
/// made a large deck's lazy import quadratic. The batch
/// road (`split_module_import_batch`) loads this once and
/// lands pages against it until its time budget runs out;
/// each page still commits in its own transaction with the
/// standing crash points, in deck order, so batching
/// changes no landing semantics — only how often the deck
/// is read. `hash` is the pending record's deck hash the
/// package was loaded under; a step whose record names a
/// different hash never touches this package.
struct LazyDeck {
    hash: String,
    package: Package,
    ctx: pptx::SplitContext,
}

/// The pending record's parsed opened state + plan, cached
/// across a batch's steps (P4): both are immutable for the
/// life of the record, and re-parsing the opened JSON (one
/// plan entry per page) for every page landed was another
/// O(pages²) term. Keyed by pending id.
type LazyOpenedCache = Option<(String, ModuleImportOpened, Vec<ImportBlockSpec>)>;

/// The outcome of one lazy split step: the running progress,
/// whether the import finished with this step (its record is
/// deleted; the auto-index outcome rides along) or failed
/// terminally (the record stays, marked, until dismissed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleLazySplitOutcome {
    pub pending_id: String,
    /// The page this step worked on, when it worked on one.
    pub index: Option<usize>,
    pub split_count: usize,
    pub slide_count: usize,
    /// splitting / dup_hold / failed.
    pub state: String,
    pub done: bool,
    pub failed: bool,
    pub error: String,
    /// Pages whose individual split failed (the import still
    /// completes without them — design §7.2's widening);
    /// reported on the completing step.
    #[serde(default)]
    pub failed_pages: Vec<usize>,
    #[serde(default)]
    pub index_id: Option<String>,
    #[serde(default)]
    pub index_name: Option<String>,
    #[serde(default)]
    pub index_warning: Option<String>,
    #[serde(default)]
    pub index_failure_id: Option<String>,
    /// The modules this import lands into (the target module
    /// of the into-module carrier, else the per-block modules
    /// the open created), read off the pending record at every
    /// step — the client filters its after-import
    /// suspected-duplicate hint by this set (line VI).
    #[serde(default)]
    pub module_ids: Vec<String>,
}

/// The modules a lazy import lands into, read off its
/// pending record: the target module of the into-module
/// carrier, else the per-block modules the open created.
fn lazy_outcome_module_ids(rec: &crate::module_model::ModulePendingImport) -> Vec<String> {
    if !rec.target_module_id.is_empty() {
        return vec![rec.target_module_id.clone()];
    }
    let mut ids = Vec::new();
    for block in &rec.blocks {
        if !ids.contains(&block.module_id) {
            ids.push(block.module_id.clone());
        }
    }
    ids
}

/// One page landed by a showroom clipboard paste (line
/// SR1-d): the shared entity it landed as, the reference that
/// use of it in the paste version's page group is, and the
/// reference's position inside that group — the address the
/// deck working order inserts it by.
#[derive(Debug, Clone)]
pub struct PastedPage {
    pub page_id: String,
    pub reference_id: String,
    pub position: i64,
}

/// The outcome of a showroom clipboard paste landing (line
/// SR1-d): the fresh module's fresh formal version every
/// pasted page landed in (born formal since line XS, ruling
/// 2026-12-07 — see `land_paste_fragment`), the single
/// language group they form there, and the pages in group
/// order.
#[derive(Debug, Clone)]
pub struct PasteFragmentLanding {
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub pages: Vec<PastedPage>,
}

impl Store {
    /// Import a PPTX directly into the canonical module model:
    /// open the deck, then commit it as exactly one formal
    /// version (see `open_module_import` / `commit_module_import` for the
    /// two phases). Pages the library already knows by exact
    /// content fingerprint are reused as shared entities -- the
    /// version hangs new references on them -- and only unseen
    /// pages are created, with their content (and speaker
    /// notes) recorded on canonical content records the model
    /// itself owns (line C: no legacy page rows). Page IDs are
    /// still generated independently of content; the
    /// fingerprint is this path's reuse key, never an identity
    /// (design V2 §1.1).
    ///
    /// This one-shot wrapper does not run the whole-deck
    /// duplicate prompt (design V2 §3): interactive callers
    /// open first, consult `check_module_import_duplicate`,
    /// and only then commit — the prompt is a client-side
    /// gate between the two phases, never a commit-time veto.
    pub fn import_module_pptx(
        &mut self,
        module_id: &str,
        filename: &str,
        bytes: &[u8],
        explicit_language: Option<&str>,
    ) -> Result<(crate::module_model::ModuleVersion, usize), String> {
        if self.get_module_record(module_id)?.is_none() {
            return Err("模块不存在".to_string());
        }
        let opened = self.open_module_import(bytes, explicit_language, filename)?;
        self.commit_module_import(module_id, &opened, bytes)
    }

    /// Open a PPTX for canonical module import (fingerprint
    /// port design §1.3, open phase): parse the deck, read
    /// every page's text / language / speaker notes, and look
    /// each page up by its exact content fingerprint. Opening
    /// writes NO canonical rows -- the deck bytes are stored
    /// content-addressed (idempotent; an abandoned open leaves
    /// only a blob for the file GC) and entities are only ever
    /// read here, never created. The §3.1 split-reassemble
    /// check runs in this phase: when every page is already
    /// known, the entities' stored packages stand in for the
    /// split (the legacy chain's all-known fast path); any
    /// doubt falls back to this deck's own split, whose
    /// verdict decides.
    pub fn open_module_import(
        &mut self,
        bytes: &[u8],
        explicit_language: Option<&str>,
        filename: &str,
    ) -> Result<ModuleImportOpened, String> {
        self.open_module_import_smart(bytes, explicit_language, filename, false)
    }

    /// `open_module_import` with the smart-split proposal
    /// wired in (user report 2026-12-23: importing a PPT
    /// showed no automatic smart split -- `propose_blocks`
    /// existed but no import path ever called it, so a
    /// sectionless deck planned as one whole-deck block).
    /// With `smart_split`, a sectionless deck's default
    /// plan is the proposer's chapter blocks (section
    /// openers detected by title/body shape); real
    /// sections still win, and a proposal of one block
    /// keeps the whole-deck plan. Only interactive
    /// callers opt in: the proposal is confirmed in the
    /// plan prompt before anything lands, while
    /// unattended roads (LAN save, CLI) keep the standing
    /// section-or-whole plan.
    pub fn open_module_import_smart(
        &mut self,
        bytes: &[u8],
        explicit_language: Option<&str>,
        filename: &str,
        smart_split: bool,
    ) -> Result<ModuleImportOpened, String> {
        // `filename` is the source file's real name; the
        // default plan names unnamed blocks after its
        // stem. A caller that only ever had the stem
        // passes the stem: stem-of-stem is itself, so the
        // plan is unchanged and the ledger records the
        // best name that caller actually had.
        let stem = std::path::Path::new(filename)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| filename.to_string());
        let mut timer = ImportTimer::new("open");
        let mut package = Package::load(bytes)?;
        let normalized = self.apply_import_quality(&mut package)?;
        timer.lap("package_load");
        let deck_hash = if normalized {
            self.put_pptx(&package.to_bytes()?)?
        } else {
            self.put_pptx(bytes)?
        };
        timer.lap("file_put");
        let slide_refs = pptx::slides(&package)?;
        timer.lap("slides_fingerprint");
        if slide_refs.is_empty() {
            return Err("PPT 中没有可导入的幻灯片".to_string());
        }
        let mut plans = Vec::with_capacity(slide_refs.len());
        let configured = self.configured_lang_codes();
        let explicit_language = explicit_language
            .map(normalize_import_language)
            .filter(|code| !code.is_empty());
        for slide in &slide_refs {
            let xml = package.get_text(&slide.part)?;
            // One parse for title/desc/full text (P4); the
            // values are the three separate reads' exactly.
            let (title, description, full_text) = crate::text::slide_text_bundle(&xml);
            // No explicit language and no detection verdict
            // (or a verdict outside the configured list):
            // the plan records the zh default AS a default,
            // so the recheck below -- and the commit's --
            // can still decide a known page from its
            // standing auto facts.
            let (detected, language_is_default) = match &explicit_language {
                Some(code) => (code.clone(), false),
                None => match crate::langdetect::detect_page_language(&full_text)
                    .filter(|code| configured.iter().any(|item| item.as_str() == *code))
                {
                    Some(code) => (code.to_string(), false),
                    None => ("zh".to_string(), true),
                },
            };
            let notes = crate::text::notes_text(&package, &slide.part);
            let known_page_id = crate::module_model::find_page_id_by_fingerprint(
                &self.conn,
                &slide.fingerprint,
            )
            .map_err(|e| e.to_string())?;
            // The preview and commit must agree on human corrections.
            let language = if let (None, Some(id)) =
                (explicit_language.as_deref(), known_page_id.as_deref())
            {
                let existing = crate::module_model::reference_group_languages(&self.conn, id)
                    .map_err(|e| e.to_string())?;
                recheck_landing_language(
                    if language_is_default { "" } else { &detected },
                    &existing,
                )
            } else {
                detected
            };
            plans.push(ModuleImportPagePlan {
                index: slide.index,
                fingerprint: slide.fingerprint.clone(),
                title,
                description,
                language,
                language_explicit: explicit_language.is_some(),
                language_is_default,
                notes_text: notes,
                known_page_id,
            });
        }
        timer.lap("page_plans");
        let all_known = plans.iter().all(|p| p.known_page_id.is_some());
        let mut verified = false;
        if all_known {
            let mut singles = Vec::with_capacity(plans.len());
            let mut usable = true;
            for plan in &plans {
                let page_id = plan.known_page_id.as_deref().unwrap_or_default();
                match self.get_module_page_content(page_id) {
                    Ok(Some(stored)) => match Package::load(&stored) {
                        Ok(single) => singles.push(single),
                        Err(_) => {
                            usable = false;
                            break;
                        }
                    },
                    _ => {
                        usable = false;
                        break;
                    }
                }
            }
            if usable {
                // Owned verify (P4): the stored singles are
                // consumed by the reassembly, part bytes
                // moving instead of cloning.
                verified = matches!(
                    pptx::verify_from_singles_owned(&package, singles),
                    Ok(report) if report.ok
                );
            }
        }
        if !verified {
            let singles = pptx::split(&package)?;
            timer.lap("split");
            if singles.len() != slide_refs.len() {
                return Err("拆分页数与幻灯片数不符".to_string());
            }
            let report = pptx::verify_from_singles_owned(&package, singles)?;
            timer.lap("verify");
            if !report.ok {
                return Err(format!(
                    "PPT 页面完整性校验失败：{}",
                    report.structural_errors.join("; ")
                ));
            }
        } else {
            timer.lap("verify_known");
        }
        // The default plan (design §3): the deck's sections
        // become the blocks; a sectionless deck plans as one
        // block. Sections are a hint layer -- `deck_sections`
        // degrades to None on oddities, and a deck that
        // imports fine without them must not start failing
        // over its section list.
        let sections = pptx::deck_sections(&package).ok().flatten();
        let mut plan = default_import_plan(&sections, plans.len(), &stem);
        if smart_split && sections.is_none() && plans.len() > 1 {
            if let Ok(report) = crate::propose::propose_blocks(&package) {
                if report.blocks.len() > 1 {
                    plan = report
                        .blocks
                        .into_iter()
                        .map(|b| ImportBlockSpec {
                            name: if b.name.trim().is_empty() {
                                stem.clone()
                            } else {
                                b.name
                            },
                            pages: b.pages,
                            form: None,
                            lang: None,
                        })
                        .collect();
                }
            }
        }
        let known_pages = plans.iter().filter(|p| p.known_page_id.is_some()).count();
        Ok(ModuleImportOpened {
            pages: plans,
            deck_hash,
            known_pages,
            sections,
            plan,
            filename: filename.to_string(),
        })
    }

    /// Re-verify an opened import against the caller's
    /// bytes and prepare the fragments its commit lands
    /// (shared by every commit carrier): the deck is parsed
    /// again and matched against the opened pages by
    /// fingerprint, so a commit can never land pages from a
    /// different deck than the one that was opened. Fragment
    /// bytes are stored before the transaction
    /// (content-addressed and idempotent; a rolled-back
    /// commit leaves only blobs for the file GC, exactly
    /// like an abandoned open). The fragments come back
    /// indexed by slide position.
    fn prepare_commit_fragments(
        &mut self,
        opened: &ModuleImportOpened,
        bytes: &[u8],
    ) -> Result<Vec<(String, String, String)>, String> {
        let mut timer = ImportTimer::new("commit_prepare");
        let mut package = Package::load(bytes)?;
        self.apply_import_quality(&mut package)?;
        timer.lap("package_load");
        let slide_refs = pptx::slides(&package)?;
        timer.lap("slides_fingerprint");
        if slide_refs.len() != opened.pages.len() {
            return Err("提交的页面数与打开时不一致".to_string());
        }
        for (slide, plan) in slide_refs.iter().zip(&opened.pages) {
            if slide.fingerprint != plan.fingerprint {
                return Err("提交的页面指纹与打开时不一致".to_string());
            }
        }
        // Stream the split (perf line P4): one fragment at a
        // time through a prepared context, stored and
        // fingerprinted from memory, then dropped — the
        // whole deck's fragments (each carrying a cloned
        // copy of the shared scaffolding) are never resident
        // together beside the source package. A mid-stream
        // failure leaves the earlier fragments as
        // content-addressed blobs for the file GC, exactly
        // like a rolled-back commit always did.
        reuse::upgrade_keys(self, &package, &slide_refs, opened)?;
        let ctx = pptx::split_context(&package)?;
        if ctx.slide_count() != slide_refs.len() {
            return Err("拆分页数与幻灯片数不符".to_string());
        }
        let mut fragments = Vec::with_capacity(ctx.slide_count());
        for index in 0..ctx.slide_count() {
            if let Some(fragment) = reuse::existing_fragment(self, &slide_refs[index].fingerprint)? {
                fragments.push(fragment);
                continue;
            }
            let single = ctx.split_one(&package, index)?;
            let fragment = single.to_bytes()?;
            let hash = self.put_pptx(&fragment)?;
            let text_fp = fragment_text_fp(&single);
            let loose_fp = fragment_loose_fp(&single);
            fragments.push((hash, text_fp, loose_fp));
        }
        timer.lap("split_store_fragments");
        Ok(fragments)
    }

    /// Land ONE page of a submission package (format 2, line
    /// SR3-a manifest refactor) into an existing canonical
    /// version's language group. The bytes
    /// are the page's single-page package exactly as the
    /// package's `files` map shipped them (their SHA-256 was
    /// verified against the manifest's declared content hash
    /// at staging time). The package is parsed and
    /// integrity-verified with the import open's own machinery,
    /// and its slide's fingerprint must equal the manifest's
    /// declared fingerprint — landing trusts the manifest's
    /// resolution, never a re-read of the bytes (the standing
    /// "landing lands only what review saw" rule). The page
    /// then lands through [`land_one_page_tx`], the import
    /// commit's own per-page step, so a page the library
    /// already holds is reused by fingerprint and only a
    /// genuinely new page is created, with its canonical
    /// content record. The manifest's notes text is the
    /// reviewed speaker notes and is taken verbatim (the
    /// packaging already applied the scripts-win rule). The
    /// landing language is named by the manifest, so the new
    /// reference is stamped `explicit` provenance, exactly like
    /// a block-language import landing. Runs on the caller's
    /// connection inside the caller's transaction. Returns the
    /// landed page entity's id.
    pub fn land_page_package_into_version(
        &self,
        version_id: &str,
        language: &str,
        bytes: &[u8],
        fingerprint: &str,
        notes_text: &str,
    ) -> Result<String, String> {
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.len() != 1 {
            return Err("提交包页面包不是单页包".into());
        }
        let slide = &slide_refs[0];
        if slide.fingerprint != fingerprint {
            return Err("提交包页面指纹与清单不一致".into());
        }
        let singles = pptx::split(&package)?;
        if singles.len() != 1 {
            return Err("拆分页数与幻灯片数不符".into());
        }
        let report = pptx::verify_from_singles(&package, &singles)?;
        if !report.ok {
            return Err(format!(
                "提交包页面完整性校验失败：{}",
                report.structural_errors.join("; ")
            ));
        }
        let single = singles[0].to_bytes()?;
        let hash = self.put_pptx(&single)?;
        let text_fp = fragment_text_fp(&singles[0]);
        let loose_fp = fragment_loose_fp(&singles[0]);
        let xml = package.get_text(&slide.part)?;
        let plan = ModuleImportPagePlan {
            index: 0,
            fingerprint: fingerprint.to_string(),
            title: crate::text::slide_title(&xml),
            description: crate::text::slide_desc(&xml),
            language: normalize_import_language(language),
            language_explicit: true,
            language_is_default: false,
            notes_text: notes_text.to_string(),
            known_page_id: None,
        };
        let opened = ModuleImportOpened {
            pages: vec![plan],
            deck_hash: String::new(),
            known_pages: 0,
            sections: None,
            plan: Vec::new(),
            filename: String::new(),
        };
        let (_, page_id, _) = land_one_page_tx(
            &self.conn,
            version_id,
            &opened,
            0,
            &(hash, text_fp, loose_fp),
            Some(language),
            None,
            false,
            None,
        )?;
        Ok(page_id)
    }

    /// Land a clipboard fragment's pages as canonical content
    /// (line SR1-d): the showroom paste's canonical
    /// counterpart of the legacy per-page block publish (which
    /// minted one old unit per page and spoke in old version
    /// ids). The fragment is split and integrity-verified
    /// with the import open's own machinery, then every page
    /// lands through [`land_one_page_tx`] — the import
    /// commit's per-page step — so a page the library already
    /// holds is REUSED by fingerprint and only a genuinely
    /// new page is created, with its canonical content record
    /// and speaker notes.
    ///
    /// The host is a fresh module, created in the same
    /// transaction as the landing: module, version, entities
    /// and references commit or roll back together, so a
    /// failed paste leaves no half-built module behind
    /// (the import commit's whole-order discipline, not the
    /// legacy paste's per-page compensation).
    ///
    /// The host version is BORN FORMAL (line XS, ruling
    /// 2026-12-07): a paste landing follows its source's
    /// nature — a source that was a draft stays a draft,
    /// everything else lands formal. Every channel reaching
    /// this kernel carries external bytes (a PowerPoint /
    /// WPS capture or fragment file) with no source version
    /// in the library — the internal fragment channel that
    /// could have carried one retired with the legacy
    /// clipboard domain (line R4), and in-app copies move
    /// page references, never bytes — so the formalize step
    /// below is unconditional here; a future channel that
    /// DOES carry a source version must pass its kind in and
    /// skip the step for a draft source. The formalization
    /// runs inside the landing transaction through the
    /// import carriers' own helper (line UJ's precedent:
    /// born-formal landings take the standing number
    /// generator, a fresh module's first number being
    /// 1.0.0), so the version is never observable as a
    /// draft.
    ///
    /// Every page lands in ONE language group of the host
    /// version: the language the paste channel names for
    /// the fragment
    /// (its pages' shared source language), or the standing
    /// default when the channel attributes none — the legacy
    /// publish's own default for unattributed pages. The
    /// language is caller-named, so the kernel's
    /// explicit-landing rule applies and no recheck moves a
    /// page into another group; the references are
    /// nevertheless stamped `manual`, because their placement
    /// was decided by the user's paste gesture (design V2
    /// §5, amendment note 4), not by the import machinery's
    /// own language decision.
    pub fn land_paste_fragment(
        &mut self,
        group_id: &str,
        name: &str,
        bytes: &[u8],
        language: Option<&str>,
    ) -> Result<PasteFragmentLanding, String> {
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.is_empty() {
            return Err("粘贴片段没有任何页面".into());
        }
        let singles = pptx::split(&package)?;
        if singles.len() != slide_refs.len() {
            return Err("拆分页数与幻灯片数不符".into());
        }
        let report = pptx::verify_from_singles(&package, &singles)?;
        if !report.ok {
            return Err(format!(
                "粘贴片段完整性校验失败：{}",
                report.structural_errors.join("; ")
            ));
        }
        let language = language
            .map(normalize_import_language)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "zh".to_string());
        let mut plans = Vec::with_capacity(slide_refs.len());
        let mut fragments = Vec::with_capacity(singles.len());
        for (index, slide) in slide_refs.iter().enumerate() {
            let xml = package.get_text(&slide.part)?;
            plans.push(ModuleImportPagePlan {
                index,
                fingerprint: slide.fingerprint.clone(),
                title: crate::text::slide_title(&xml),
                description: crate::text::slide_desc(&xml),
                language: language.clone(),
                language_explicit: true,
                language_is_default: false,
                notes_text: crate::text::notes_text(&package, &slide.part),
                known_page_id: None,
            });
        }
        // Fragment bytes are stored before the transaction
        // (content-addressed and idempotent; a rolled-back
        // landing leaves only blobs for the file GC, exactly
        // like an abandoned import open).
        for single in &singles {
            let fragment = single.to_bytes()?;
            let hash = self.put_pptx(&fragment)?;
            let text_fp = fragment_text_fp(single);
            let loose_fp = fragment_loose_fp(single);
            fragments.push((hash, text_fp, loose_fp));
        }
        let opened = ModuleImportOpened {
            pages: plans,
            deck_hash: String::new(),
            known_pages: 0,
            sections: None,
            plan: Vec::new(),
            filename: String::new(),
        };
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        // Host construction and the per-page landing are
        // the import chain's own shared segments (line WT,
        // converging WP audit item O4): the fragment host
        // is built by the same helper the new-modules
        // commit uses, and its pages land through
        // `land_pages_tx` with the fragment's two carrier
        // facts -- the channel-named language as the block
        // override and the `manual` provenance stamp of a
        // gesture-decided placement. The ending is shared
        // too since line XS (ruling 2026-12-07): like the
        // import carriers (line UJ), this landing
        // formalizes the host version before commit — a
        // paste follows its source's nature, and every
        // fragment channel is source-less external bytes,
        // which the ruling lands formal (see the fn doc).
        let (module, version) = create_module_and_draft_tx(&tx, name, group_id, "")?;
        let all_pages: Vec<usize> = (0..opened.pages.len()).collect();
        land_pages_tx(
            &tx,
            &version.id,
            &opened,
            &all_pages,
            &fragments,
            Some(&language),
            Some("manual"),
        )?;
        let version = formalize_import_version_tx(&tx, &version.id)?;
        // Read the group back inside the transaction: the
        // landing's pages in their group order, each with the
        // reference identity and position the deck working
        // order addresses it by.
        let landed = crate::module_model::list_pages(&tx, &version.id, &language)
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(PasteFragmentLanding {
            module_id: module.id,
            version_id: version.id,
            language,
            pages: landed
                .into_iter()
                .map(|page| PastedPage {
                    page_id: page.id,
                    reference_id: page.reference_id,
                    position: page.position,
                })
                .collect(),
        })
    }

    /// Commit an opened canonical module import (fingerprint
    /// port design §1.3, commit phase): create the fresh
    /// formal version and land every page in ONE transaction, so a failure
    /// anywhere rolls the whole import back (no compensated
    /// half-version, unlike the per-page appends this replaces).
    /// This standing one-shot shape is the planned commit
    /// (`commit_module_import_planned`) with the trivial
    /// one-block plan covering the whole deck.
    pub fn commit_module_import(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        bytes: &[u8],
    ) -> Result<(crate::module_model::ModuleVersion, usize), String> {
        let plan = vec![ImportBlockSpec {
            name: String::new(),
            pages: (0..opened.pages.len()).collect(),
            form: None,
            lang: None,
        }];
        let mut landed = self.commit_module_import_planned(module_id, opened, &plan, bytes)?;
        match landed.pop() {
            Some(only) if landed.is_empty() => Ok(only),
            _ => Err("导入计划落地形状异常".to_string()),
        }
    }

    /// Commit an opened import into an existing module under
    /// a caller-supplied plan (design §3.2: into a module that
    /// already exists, a block becomes a FORMAL version of it
    /// — line UJ, ruling 2026-12-06: imports are born formal,
    /// never drafts): one fresh formal version per block,
    /// every block in ONE transaction
    /// -- the whole commit is the atomic unit (design §7.2),
    /// never one transaction per block, so a failure in a
    /// later block rolls the earlier blocks back too and the
    /// library returns to its pre-import state. Pages the
    /// plan does not mention are not imported. Returns one
    /// (version, landed page count) per block, in plan order.
    pub fn commit_module_import_planned(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
    ) -> Result<Vec<(crate::module_model::ModuleVersion, usize)>, String> {
        let (versions, _) = self.commit_module_import_report(module_id, opened, plan, bytes)?;
        Ok(versions.into_iter().map(|row| (row.version, row.page_count)).collect())
    }

    pub fn commit_module_import_report(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
    ) -> Result<(Vec<ImportedVersion>, ImportAutoIndexOutcome), String> {
        self.commit_import_blocks(module_id, opened, plan, bytes, true)
    }

    /// Interactive clients ask before creating a permutation index.
    /// Do not create and then try to identify and purge it by list differences.
    pub fn commit_interactive_import(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        plan: Option<&[ImportBlockSpec]>,
        bytes: &[u8],
    ) -> Result<serde_json::Value, String> {
        let whole;
        let blocks = match plan {
            Some(blocks) => blocks,
            None => {
                whole = [ImportBlockSpec {
                    name: String::new(),
                    pages: (0..opened.pages.len()).collect(),
                    form: None,
                    lang: None,
                }];
                &whole
            }
        };
        let (mut versions, _) = self.commit_import_blocks(module_id, opened, blocks, bytes, false)?;
        if plan.is_none() {
            let row = versions.pop().ok_or("导入计划落地形状异常")?;
            let mut result = serde_json::json!(row);
            result["index_warning"] = serde_json::json!("");
            return Ok(result);
        }
        let page_count: usize = versions.iter().map(|row| row.page_count).sum();
        Ok(serde_json::json!({
            "versions": versions, "page_count": page_count, "index_warning": "",
        }))
    }

    fn commit_import_blocks(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
        auto_index: bool,
    ) -> Result<(Vec<ImportedVersion>, ImportAutoIndexOutcome), String> {
        if self.get_module_record(module_id)?.is_none() {
            return Err("模块不存在".to_string());
        }
        validate_import_plan(opened, plan)?;
        let facts = self.deck_landing_facts(opened, plan)?;
        let fragments = self.prepare_commit_fragments(opened, bytes)?;
        // One user import operation, one batch: every
        // block below -- reused or freshly landed --
        // records under it (ruling 2026-12-21).
        let batch_id = new_id("imb");
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut landed = Vec::with_capacity(plan.len());
        let mut placements = Vec::with_capacity(plan.len());
        for (block, hit) in reuse::plan(&tx, &self.root, opened, plan, &facts, Some(module_id))? {
            if let Some(hit) = hit {
                // A same-order reuse into the named module
                // leaves no version and no index behind —
                // the occurrence row is its only trace, and
                // it is the import count (ruling 2026-12-21).
                record_import_occurrence_tx(
                    &tx, module_id, &hit.version.id, true, &opened.filename, "", &batch_id,
                )?;
                placements.push((hit.language, hit.order, true));
                landed.push((hit.version, hit.pages.len()));
                continue;
            }
            let draft = crate::module_model::create_version(
                &tx,
                module_id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .map_err(|e| e.to_string())?;
            let (count, first_language) = land_pages_tx(
                &tx,
                &draft.id,
                opened,
                &block.pages,
                &fragments,
                block.lang.as_deref(),
                None,
            )?;
            let version = formalize_import_version_tx(&tx, &draft.id)?;
            record_import_occurrence_tx(
                &tx, module_id, &version.id, false, &opened.filename, "", &batch_id,
            )?;
            placements.push((first_language.unwrap_or_else(|| "zh".into()), Vec::new(), false));
            landed.push((version, count));
        }
        tx.commit().map_err(|e| e.to_string())?;
        // A module itself has no alternative order. Save the imported
        // sequence as a separate index only when a permutation is needed.
        let mut index = ImportAutoIndexOutcome::default();
        if auto_index && placements.iter().any(|(_, order, _)| !order.is_empty()) {
            // The content transaction has COMMITTED: an
            // index-side failure is a warning, never an
            // import error -- reporting failure here would
            // invite a retry that re-lands everything and
            // builds a second index. The durable
            // index_failed record build_import_auto_index
            // keeps is the retry channel. `reused` is
            // per-block truth: only a matched block pins
            // fixed, a newly landed block follows latest.
            match self.get_module_record(module_id) {
                Ok(Some(module)) => {
                    let stem = opened.plan.first().map(|b| b.name.trim())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(module.name.as_str());
                    let items: Vec<_> = landed.iter().zip(placements.iter().cloned())
                        .map(|((v, n), (lang, order, reused))| (module.clone(), v.clone(), *n, lang,
                            ImportPlacement { reused, page_order: order, single_page: None })).collect();
                    index = self.build_import_auto_index(
                        &items, stem, stem, "import", &module.group_id, "");
                    if let Some(warning) = &index.warning {
                        eprintln!("[qimu-import] 导入已落地，排列索引未建成（已记录待重试）：{warning}");
                    }
                }
                _ => eprintln!("[qimu-import] 导入已落地，但目标模块已不存在，跳过排列索引"),
            }
        }
        let versions = landed.into_iter().zip(placements)
            .map(|((version, page_count), (language, page_order, reused))| ImportedVersion {
                version, page_count, language, page_order, reused,
            }).collect();
        Ok((versions, index))
    }

    /// Commit an opened import as NEW modules, one per plan
    /// block (design §3.2's module-creation path: a block
    /// becomes a module -- named after the block, an unnamed
    /// block after the file stem -- holding one fresh formal
    /// version with the block's pages; line UJ, ruling
    /// 2026-12-06: imports are born formal, so the new
    /// module's first version takes its first formal number
    /// in the same transaction). One transaction for the whole
    /// commit, exactly like the into-module carrier. With an
    /// empty `group_id` the modules are created without an
    /// organization scope (the internal constructor); the
    /// dispatch layer passes its default group. Returns one
    /// (module, version, landed page count, first page's
    /// landing language) per block, in plan order — the
    /// language is the auto-index's entry language (design
    /// §5.2), carried out of the commit so the completion
    /// step never has to re-derive a landing the commit
    /// itself already decided.
    pub fn commit_module_import_new_modules(
        &mut self,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
        stem: &str,
        group_id: &str,
        folder_id: &str,
    ) -> Result<
        Vec<(
            crate::module_model::Module,
            crate::module_model::ModuleVersion,
            usize,
            String,
            ImportPlacement,
        )>,
        String,
    > {
        validate_import_plan(opened, plan)?;
        let facts = self.deck_landing_facts(opened, plan)?;
        let fragments = self.prepare_commit_fragments(opened, bytes)?;
        // One user import operation, one batch, across
        // every module it creates or reuses (ruling
        // 2026-12-21). The ledger filename is the real
        // name the open carried; the stem argument is the
        // fallback for an opened state that predates it.
        let batch_id = new_id("imb");
        let filename = if opened.filename.trim().is_empty() {
            stem
        } else {
            opened.filename.as_str()
        };
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut landed = Vec::with_capacity(plan.len());
        for (block, hit) in reuse::plan(&tx, &self.root, opened, plan, &facts, None)? {
            if let Some(hit) = hit {
                record_import_occurrence_tx(
                    &tx, &hit.module.id, &hit.version.id, true, filename, "", &batch_id,
                )?;
                landed.push((hit.module, hit.version, hit.pages.len(), hit.language,
                    ImportPlacement { reused: true, page_order: hit.order, single_page: hit.single_page }));
                continue;
            }
            let name = if block.name.trim().is_empty() {
                stem.trim()
            } else {
                block.name.trim()
            };
            if name.is_empty() {
                return Err("模块名不能为空，导入未执行".to_string());
            }
            let (module, draft) = create_module_and_draft_tx(&tx, name, group_id, folder_id)?;
            let (count, first_language) = land_pages_tx(
                &tx,
                &draft.id,
                opened,
                &block.pages,
                &fragments,
                block.lang.as_deref(),
                None,
            )?;
            let version = formalize_import_version_tx(&tx, &draft.id)?;
            // A validated plan block is never empty, so a
            // landing language always exists; the fallback is
            // defensive only.
            let language = first_language.unwrap_or_else(|| "zh".to_string());
            record_import_occurrence_tx(
                &tx, &module.id, &version.id, false, filename, "", &batch_id,
            )?;
            landed.push((module, version, count, language, ImportPlacement::default()));
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(landed)
    }

    /// How many import OPERATIONS have landed in this
    /// module -- distinct batches, counting an operation
    /// that reused a standing version exactly like one
    /// that landed fresh blocks, and a multi-block
    /// operation once however many blocks it landed
    /// (ruling 2026-12-21: the count lives in the
    /// occurrence ledger, apart from version numbers; the
    /// batch id separates one operation from its blocks).
    /// Ledger rows written before batches existed carry
    /// no batch id; each counts as its own batch, since
    /// their grouping is unknowable. Zero for a module no
    /// import ever landed in — including one that no
    /// longer exists, whose ledger rows survive as
    /// provenance. For block-level detail (occurrences /
    /// reused / last time) see [`Self::module_import_stats`].
    pub fn count_module_imports(&self, module_id: &str) -> Result<i64, String> {
        Ok(self.module_import_stats(module_id)?.batches)
    }

    /// The module's full import-record summary in one
    /// read: batches (operations), occurrences (landed
    /// blocks), reused blocks, and the last landing time
    /// -- the module detail panel's 导入次数 / 最近导入
    /// caliber. All zeros for a module with no record.
    pub fn module_import_stats(
        &self,
        module_id: &str,
    ) -> Result<ModuleImportStats, String> {
        self.conn
            .query_row(
                "SELECT \
                   (SELECT COUNT(DISTINCT batch_id) \
                      FROM module_import_occurrences \
                     WHERE module_id=?1 AND batch_id<>'') \
                 + (SELECT COUNT(*) FROM module_import_occurrences \
                     WHERE module_id=?1 AND batch_id=''), \
                   COUNT(*), \
                   COALESCE(SUM(reused),0), \
                   COALESCE(MAX(created_ms),0) \
                 FROM module_import_occurrences WHERE module_id=?1",
                rusqlite::params![module_id],
                |row| {
                    Ok(ModuleImportStats {
                        batches: row.get(0)?,
                        occurrences: row.get(1)?,
                        reused: row.get(2)?,
                        last_created_ms: row.get(3)?,
                    })
                },
            )
            .map_err(|e| e.to_string())
    }

    /// How many import blocks landed on this exact version:
    /// one for the import that created it, plus one per
    /// re-import that reused it instead of taking a new
    /// formal number. Deliberately a RECORD count, unlike
    /// [`Self::count_module_imports`]' batch count: a
    /// version is landed on block by block, and one
    /// multi-block operation can land on it more than
    /// once (the same content in two chapters), which
    /// the batch caliber would hide.
    pub fn count_module_version_imports(&self, version_id: &str) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM module_import_occurrences WHERE version_id=?1",
                rusqlite::params![version_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// The completion step of a new-modules import (design
    /// §5.2): build the auto-index over the blocks the commit
    /// just landed — one follow-latest entry per block, in
    /// plan order, anchored on each block's formal version.
    ///
    /// This deliberately runs OUTSIDE and AFTER the commit
    /// transaction, and its failure never rolls the import
    /// back: the index is a derived organizational artifact of
    /// the import, not part of the imported content — the
    /// commit's atomic unit is the content itself (modules,
    /// versions, entities, references), and an index-side
    /// validation failure (an anchor consumed in the meantime,
    /// a language fact that moved) must not destroy content
    /// that landed cleanly. The legacy chain held the same
    /// line (its index build was best-effort over a finished
    /// grouping). What canonical adds is that the failure is
    /// never silent: it is reported in the outcome AND kept as
    /// a durable index_failed record (design V2 §4.3,
    /// amendment note 5) that a retry can build from or the
    /// user can dismiss. The into-existing-module carrier
    /// never calls this: a user who named the landing module
    /// already has an organization for the content (design
    /// §5.2's stated divergence).
    pub fn build_import_auto_index(
        &mut self,
        landed: &[(
            crate::module_model::Module,
            crate::module_model::ModuleVersion,
            usize,
            String,
            ImportPlacement,
        )],
        filename: &str,
        stem: &str,
        author: &str,
        group_id: &str,
        index_folder_id: &str,
    ) -> ImportAutoIndexOutcome {
        let blocks: Vec<crate::module_model::ImportAutoIndexBlock> = landed
            .iter()
            .map(|(module, version, _count, language, placement)| {
                crate::module_model::ImportAutoIndexBlock {
                    reused: placement.reused,
                    page_order: placement.page_order.clone(),
                    single_page: placement.single_page.clone(),
                    module_id: module.id.clone(),
                    version_id: version.id.clone(),
                    language: language.clone(),
                }
            })
            .collect();
        if blocks.is_empty() {
            // Zero blocks build nothing (legacy rule, design
            // §5.2) — and an empty import is not a failure.
            return ImportAutoIndexOutcome::default();
        }
        match crate::module_model::create_import_auto_index(
            &mut self.conn,
            stem,
            filename,
            author,
            group_id,
            index_folder_id,
            &blocks,
        ) {
            Ok(Some(index_id)) => {
                let index_name = crate::module_model::get_index(&self.conn, &index_id)
                    .ok()
                    .flatten()
                    .map(|index| index.name)
                    .unwrap_or_default();
                ImportAutoIndexOutcome {
                    index_id: Some(index_id),
                    index_name: Some(index_name),
                    warning: None,
                    failure_id: None,
                }
            }
            Ok(None) => ImportAutoIndexOutcome::default(),
            Err(error) => {
                let reason = error.to_string();
                let now = crate::auth::now_ms();
                let failure = crate::module_model::ModuleImportIndexFailure {
                    id: crate::auth::new_id("iif"),
                    filename: filename.to_string(),
                    stem: stem.to_string(),
                    group_id: group_id.to_string(),
                    index_folder_id: index_folder_id.to_string(),
                    blocks,
                    error: reason.clone(),
                    created_ms: now,
                    updated_ms: now,
                };
                let failure_id = match crate::module_model::record_import_index_failure(
                    &self.conn,
                    &failure,
                ) {
                    Ok(()) => Some(failure.id.clone()),
                    Err(record_error) => {
                        // The failure record is itself the
                        // safety net; if even it cannot be
                        // written, the warning must carry both
                        // failures so nothing is swallowed.
                        return ImportAutoIndexOutcome {
                            index_id: None,
                            index_name: None,
                            warning: Some(format!(
                                "自动索引创建失败：{reason}；失败记录也未能保存：{record_error}"
                            )),
                            failure_id: None,
                        };
                    }
                };
                ImportAutoIndexOutcome {
                    index_id: None,
                    index_name: None,
                    warning: Some(format!("自动索引创建失败：{reason}")),
                    failure_id,
                }
            }
        }
    }

    /// The recorded auto-index failures (index_failed state),
    /// oldest first — the retry/dismiss surface's read side.
    pub fn list_import_index_failures(
        &self,
    ) -> Result<Vec<crate::module_model::ModuleImportIndexFailure>, String> {
        crate::module_model::list_import_index_failures(&self.conn).map_err(|e| e.to_string())
    }

    /// Retry one recorded auto-index build from its stored
    /// payload. Success removes the record (the index now
    /// exists; the failure state is over) and returns the new
    /// index's ID. A fresh failure keeps the record and updates
    /// its reason, so the record always tells the latest truth.
    pub fn retry_import_index_failure(
        &mut self,
        failure_id: &str,
        author: &str,
    ) -> Result<String, String> {
        let failure = crate::module_model::get_import_index_failure(&self.conn, failure_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "导入索引失败记录不存在".to_string())?;
        match crate::module_model::create_import_auto_index(
            &mut self.conn,
            &failure.stem,
            &failure.filename,
            author,
            &failure.group_id,
            &failure.index_folder_id,
            &failure.blocks,
        ) {
            Ok(Some(index_id)) => {
                crate::module_model::delete_import_index_failure(&self.conn, failure_id)
                    .map_err(|e| e.to_string())?;
                Ok(index_id)
            }
            Ok(None) => Err("失败记录没有可建索引的块".to_string()),
            Err(error) => {
                let reason = error.to_string();
                let _ = crate::module_model::update_import_index_failure_error(
                    &self.conn,
                    failure_id,
                    &reason,
                );
                Err(format!("自动索引创建失败：{reason}"))
            }
        }
    }

    /// Dismiss one recorded auto-index failure: the user gives
    /// up on the index; the imported content is untouched (it
    /// was never the failing part).
    pub fn dismiss_import_index_failure(&self, failure_id: &str) -> Result<(), String> {
        crate::module_model::delete_import_index_failure(&self.conn, failure_id)
            .map_err(|e| e.to_string())
    }

    /// Open a deck the lazy way, creating NEW modules (design
    /// §4, line P5-4): the placeholder modules and drafts —
    /// one per plan block — and the durable pending record
    /// are created in ONE transaction, so the wall shows the
    /// import immediately while no page has landed yet; the
    /// split steps (`split_module_import_page`) then land the
    /// pages one transaction at a time, and the completing
    /// step builds the auto-index through the same completion
    /// step the one-shot path uses (`build_import_auto_index`).
    ///
    /// Unless the caller already decided the whole-deck
    /// duplicate question (the interactive flow's prompt runs
    /// between open and this call), a deck whose page sequence
    /// matches an existing index is HELD in state "dup_hold"
    /// — placeholders exist, nothing splits — until
    /// `resolve_module_lazy_duplicate` records the decision:
    /// proceed releases it to splitting; abandon deletes the
    /// record AND the still-empty placeholders (design §4.4's
    /// stated divergence from the legacy chain, whose wrappers
    /// carried content and stayed).
    #[allow(clippy::too_many_arguments)]
    pub fn open_module_import_lazy_new_modules(
        &mut self,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
        filename: &str,
        stem: &str,
        group_id: &str,
        folder_id: &str,
        index_folder_id: &str,
        acknowledge_duplicate: bool,
    ) -> Result<ModuleLazyOpened, String> {
        self.lazy_open_canonical(
            opened,
            plan,
            bytes,
            filename,
            stem,
            LazyTarget::NewModules {
                group_id: group_id.to_string(),
                folder_id: folder_id.to_string(),
            },
            index_folder_id,
            acknowledge_duplicate,
        )
    }

    /// Open a deck the lazy way INTO an existing module (one
    /// placeholder draft per plan block — formalized when
    /// the split completes, line UJ; no auto-index is ever
    /// built for this carrier — design §5.2's stated
    /// divergence, shared with its one-shot twin).
    pub fn open_module_import_lazy_into_module(
        &mut self,
        module_id: &str,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
        filename: &str,
        stem: &str,
        acknowledge_duplicate: bool,
    ) -> Result<ModuleLazyOpened, String> {
        self.lazy_open_canonical(
            opened,
            plan,
            bytes,
            filename,
            stem,
            LazyTarget::ExistingModule(module_id.to_string()),
            "",
            acknowledge_duplicate,
        )
    }

    fn lazy_open_canonical(
        &mut self,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
        bytes: &[u8],
        filename: &str,
        stem: &str,
        target: LazyTarget,
        index_folder_id: &str,
        acknowledge_duplicate: bool,
    ) -> Result<ModuleLazyOpened, String> {
        validate_import_plan(opened, plan)?;
        // The bytes must be the deck that was opened (the
        // commit carriers' standing guard): the pending
        // record points at these bytes in the file store,
        // and every split re-reads them from there.
        let mut package = Package::load(bytes)?;
        let normalized = self.apply_import_quality(&mut package)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.len() != opened.pages.len() {
            return Err("提交的页面数与打开时不一致".to_string());
        }
        for (slide, page) in slide_refs.iter().zip(&opened.pages) {
            if slide.fingerprint != page.fingerprint {
                return Err("提交的页面指纹与打开时不一致".to_string());
            }
        }
        reuse::upgrade_keys(self, &package, &slide_refs, opened)?;
        // Landing facts under the caller's (possibly
        // adjusted) plan: each page's block and the language
        // it will land in — the target positions below are
        // counted in exactly these terms.
        let facts = self.deck_landing_facts(opened, plan)?;
        // The whole-deck duplicate gate (design §2.4's lazy
        // form): computed against the same facts, before
        // anything is created.
        let duplicate = if acknowledge_duplicate {
            None
        } else {
            let sequence = plan.iter()
                .flat_map(|block| block.pages.iter().copied())
                .map(|index| {
                    let page = &opened.pages[index];
                    let (block, language) = &facts[index];
                    crate::module_model::DeckSequencePage {
                        fingerprint: page.fingerprint.clone(),
                        language: language.clone(),
                        block: *block,
                    }
                })
                .collect::<Vec<_>>();
            crate::module_model::find_duplicate_index_for_deck(&self.conn, &sequence)
                .map_err(|e| e.to_string())?
                .matched
        };
        // Crash point 1: the process dies before the pending
        // record exists — nothing was written, a retry starts
        // from the pre-open state.
        if lazy_fault_armed(LAZY_FAULT_BEFORE_RECORD) {
            return Err("懒拆注入故障：pending 记录创建前崩溃".to_string());
        }
        let pending_id = new_id("lzi");
        let now = now_ms();
        let state = if duplicate.is_some() {
            "dup_hold"
        } else {
            "splitting"
        };
        let duplicate_json = match &duplicate {
            Some(matched) => {
                serde_json::to_string(matched).map_err(|e| format!("判重结果序列化失败：{e}"))?
            }
            None => String::new(),
        };
        let opened_json =
            serde_json::to_string(opened).map_err(|e| format!("导入打开状态序列化失败：{e}"))?;
        // Re-put the deck before the transaction opens:
        // the preview held `opened.deck_hash` in memory
        // with no row marking it, so under the 30-second
        // byte grace it may already be reclaimed; the
        // pending record below registers this hash.
        let deck_hash = if normalized {
            self.put_pptx(&package.to_bytes()?)?
        } else {
            self.put_pptx(bytes)?
        };
        // Placeholders + record, one transaction (design V2
        // §4.2): a crash inside leaves neither behind, so a
        // retry can never double-create the placeholders.
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut blocks: Vec<crate::module_model::ModulePendingImportBlock> = Vec::new();
        let mut pages: Vec<crate::module_model::ModulePendingImportPage> = Vec::new();
        let destination = match &target {
            LazyTarget::NewModules { .. } => None,
            LazyTarget::ExistingModule(id) => Some(id.as_str()),
        };
        let carriers = reuse::plan(&tx, &self.root, opened, &plan, &facts, destination)?;
        let effective_plan: Vec<_> = carriers.iter().map(|(block, _)| block).collect();
        let plan_json = serde_json::to_string(&effective_plan).map_err(|e| e.to_string())?;
        for (ordinal, (block, hit)) in carriers.into_iter().enumerate() {
            if let Some(hit) = hit {
                for (position, &index) in block.pages.iter().enumerate() {
                    let slot = hit.order.get(position).copied().unwrap_or(position);
                    let page = &hit.pages[slot];
                    let incoming = &opened.pages[index];
                    pages.push(crate::module_model::ModulePendingImportPage {
                        slide_index: index as i64,
                        fingerprint: incoming.fingerprint.clone(),
                        title: incoming.title.clone(),
                        description: incoming.description.clone(),
                        language: hit.language.clone(),
                        block_ordinal: ordinal as i64,
                        target_position: page.position,
                        version_id: hit.version.id.clone(),
                        state: "landed".into(),
                        page_id: page.id.clone(),
                        reference_id: page.reference_id.clone(),
                    });
                }
                blocks.push(crate::module_model::ModulePendingImportBlock {
                    module_id: hit.module.id, version_id: hit.version.id,
                    created_module: false, reused_version: true, first_language: Some(hit.language),
                    page_order: hit.order,
                    single_page: hit.single_page,
                });
                continue;
            }
            let (module_id, created_module) = match &target {
                LazyTarget::NewModules { group_id, folder_id } => {
                    let name = if block.name.trim().is_empty() {
                        stem.trim()
                    } else {
                        block.name.trim()
                    };
                    if name.is_empty() {
                        return Err("模块名不能为空，导入未执行".to_string());
                    }
                    let module = if group_id.trim().is_empty() {
                        crate::module_model::create_module(&tx, name, "")
                    } else {
                        crate::module_model::create_module_in_group(
                            &tx, name, "", group_id, folder_id,
                        )
                    }
                    .map_err(|e| e.to_string())?;
                    (module.id, true)
                }
                LazyTarget::ExistingModule(module_id) => {
                    if crate::module_model::get_module(&tx, module_id)
                        .map_err(|e| e.to_string())?
                        .is_none()
                    {
                        return Err("模块不存在".to_string());
                    }
                    (module_id.clone(), false)
                }
            };
            let version = crate::module_model::create_version(
                &tx,
                &module_id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .map_err(|e| e.to_string())?;
            blocks.push(crate::module_model::ModulePendingImportBlock {
                module_id: module_id.clone(),
                version_id: version.id.clone(),
                created_module,
                reused_version: false,
                page_order: Vec::new(),
                single_page: None,
                first_language: None,
            });
            // Target positions: within this block, pages
            // sharing a planned landing language are numbered
            // in plan order — the group order the landings
            // must reproduce however they interleave.
            let mut counters: Vec<(String, i64)> = Vec::new();
            for &index in &block.pages {
                let language = facts[index].1.clone();
                let position = match counters.iter_mut().find(|(l, _)| *l == language) {
                    Some((_, next)) => {
                        let position = *next;
                        *next += 1;
                        position
                    }
                    None => {
                        counters.push((language.clone(), 1));
                        0
                    }
                };
                let page = &opened.pages[index];
                pages.push(crate::module_model::ModulePendingImportPage {
                    slide_index: index as i64,
                    fingerprint: page.fingerprint.clone(),
                    title: page.title.clone(),
                    description: page.description.clone(),
                    language,
                    block_ordinal: ordinal as i64,
                    target_position: position,
                    version_id: version.id.clone(),
                    state: "pending".to_string(),
                    page_id: String::new(),
                    reference_id: String::new(),
                });
            }
        }
        let (target_module_id, group_id, folder_id) = match &target {
            LazyTarget::NewModules { group_id, folder_id } => {
                (String::new(), group_id.clone(), folder_id.clone())
            }
            LazyTarget::ExistingModule(module_id) => {
                (module_id.clone(), String::new(), String::new())
            }
        };
        let rec = crate::module_model::ModulePendingImport {
            id: pending_id.clone(),
            filename: filename.to_string(),
            stem: stem.to_string(),
            deck_hash,
            target_module_id,
            group_id,
            folder_id,
            index_folder_id: index_folder_id.to_string(),
            plan_json,
            opened_json,
            blocks,
            duplicate_json,
            state: state.to_string(),
            error: String::new(),
            index_id: String::new(),
            index_failure_id: String::new(),
            created_ms: now,
            updated_ms: now,
            pages,
        };
        crate::module_model::insert_pending_import(&tx, &rec).map_err(|e| e.to_string())?;
        // Crash point 2: the process dies inside the creation
        // transaction — it rolls back whole (same invariant).
        if lazy_fault_armed(LAZY_FAULT_DURING_PLACEHOLDERS) {
            return Err("懒拆注入故障：占位创建过程中崩溃".to_string());
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(ModuleLazyOpened {
            pending_id,
            slide_count: opened.pages.len(),
            state: state.to_string(),
            duplicate,
        })
    }

    /// Land ONE page of a lazy import (the split worker's
    /// unit of work): with `index`, that page; without, the
    /// first page still pending. The page's fragment is built
    /// from the deck in the file store (`split_one` — no other
    /// page is touched), the per-page fingerprint gate runs
    /// (a fragment whose fingerprint is not the one the open
    /// recorded fails the WHOLE import terminally, like the
    /// legacy chain: an identity problem is never a per-page
    /// matter), and the landing itself — entity reuse or
    /// creation, the reference spliced in at the page's
    /// planned target position, and the pending page's landed
    /// mark — commits as ONE transaction (design V2 §4.1).
    /// Any other per-page failure marks just that page failed
    /// and the import continues (design §7.2's widening).
    ///
    /// Idempotent at every seam: an already-landed page is a
    /// no-op, a step after completion finds no record and
    /// errors (the record's absence IS the completed state),
    /// and a crash anywhere leaves the recorded state exactly
    /// as it was before the step, so re-driving the same page
    /// lands it exactly once. When the step resolves the last
    /// outstanding page, the completion jump runs in the same
    /// call: the auto-index build for the new-modules
    /// carrier, then the record's deletion.
    pub fn split_module_import_page(
        &mut self,
        pending_id: &str,
        index: Option<usize>,
        author: &str,
    ) -> Result<ModuleLazySplitOutcome, String> {
        self.split_module_import_page_inner(pending_id, index, author, None, &mut None)
    }

    /// Land lazy-import pages in deck order until `budget`
    /// elapses (perf line P4) — the batched form of
    /// `split_module_import_page`, and the road the client
    /// drives for a large deck. The deck package and its
    /// split context are loaded once for the whole batch
    /// (see `LazyDeck`); every page still lands through the
    /// identical single-step body — its own transaction,
    /// crash points, fingerprint gate, failure marking — so
    /// the batch is purely a read-amortization and a
    /// progress/cancel checkpoint boundary: the caller
    /// regains control at least every `budget`, with the
    /// outcome's split_count as the progress fact. At least
    /// one step always runs, so a zero budget is exactly the
    /// single step. A step error (a crash-point fault, a
    /// vanished record) aborts the batch with that error,
    /// exactly as the caller's step loop would stop.
    pub fn split_module_import_batch(
        &mut self,
        pending_id: &str,
        author: &str,
        budget: std::time::Duration,
    ) -> Result<ModuleLazySplitOutcome, String> {
        let mut timer = ImportTimer::new("lazy_batch");
        // Preload the deck when the record stands in the
        // splitting state. Any preload failure falls back to
        // the unpreloaded step, which reproduces the
        // standing per-page failure marking (a deck blob
        // that cannot be read fails its page, never the
        // batch call itself).
        let deck = crate::module_model::get_pending_import(&self.conn, pending_id)
            .ok()
            .flatten()
            .filter(|rec| rec.state == "splitting")
            .and_then(|rec| {
                let bytes = self.file_get(&rec.deck_hash).ok()?;
                let package = Package::load(&bytes).ok()?;
                let ctx = pptx::split_context(&package).ok()?;
                Some(LazyDeck {
                    hash: rec.deck_hash,
                    package,
                    ctx,
                })
            });
        timer.lap("deck_load");
        let mut cache: LazyOpenedCache = None;
        let started = std::time::Instant::now();
        let mut steps = 0usize;
        loop {
            let outcome = self.split_module_import_page_inner(
                pending_id,
                None,
                author,
                deck.as_ref(),
                &mut cache,
            )?;
            steps += 1;
            if outcome.done
                || outcome.failed
                || outcome.state != "splitting"
                || started.elapsed() >= budget
                || steps > outcome.slide_count + 16
            {
                if timer.enabled {
                    eprintln!(
                        "[qimu-import] lazy_batch steps={steps} split={}/{} done={}",
                        outcome.split_count, outcome.slide_count, outcome.done
                    );
                }
                timer.lap("pages");
                return Ok(outcome);
            }
        }
    }

    fn split_module_import_page_inner(
        &mut self,
        pending_id: &str,
        index: Option<usize>,
        author: &str,
        deck: Option<&LazyDeck>,
        opened_cache: &mut LazyOpenedCache,
    ) -> Result<ModuleLazySplitOutcome, String> {
        let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        let mut outcome = ModuleLazySplitOutcome {
            pending_id: rec.id.clone(),
            index: None,
            split_count: rec
                .pages
                .iter()
                .filter(|p| p.state != "pending")
                .count(),
            slide_count: rec.pages.len(),
            state: rec.state.clone(),
            done: false,
            failed: false,
            error: String::new(),
            failed_pages: Vec::new(),
            index_id: None,
            index_name: None,
            index_warning: None,
            index_failure_id: None,
            module_ids: lazy_outcome_module_ids(&rec),
        };
        if rec.state == "failed" {
            outcome.failed = true;
            outcome.error = rec.error.clone();
            return Ok(outcome);
        }
        if rec.state == "dup_hold" {
            // Held by the duplicate gate: no page advances
            // until the decision releases or discards the
            // deck. A stray split call is a harmless no-op.
            return Ok(outcome);
        }
        let target = match index {
            Some(i) => rec
                .pages
                .iter()
                .find(|p| p.slide_index == i as i64)
                .cloned()
                .ok_or_else(|| "页位越界".to_string())?,
            None => match rec.pages.iter().find(|p| p.state == "pending") {
                Some(page) => page.clone(),
                None => return self.lazy_complete(&rec, author),
            },
        };
        outcome.index = Some(target.slide_index as usize);
        if target.state != "pending" {
            // Already resolved (landed / failed / gone): the
            // step is a no-op — but completion may still be
            // outstanding (a crash between the last landing
            // and the completion jump), so it is re-driven.
            return self.lazy_complete(&rec, author);
        }
        // Gone: the placeholder draft the page was to land
        // in was deleted or trashed mid-split — the page is
        // resolved as gone and never resurrected (the legacy
        // chain's rule for a vanished wrapper).
        let version_alive = match crate::module_model::get_version(&self.conn, &target.version_id)
            .map_err(|e| e.to_string())?
        {
            Some(version) => version.trashed_ms.is_none(),
            None => false,
        };
        if !version_alive {
            crate::module_model::set_pending_page_state(
                &self.conn,
                pending_id,
                target.slide_index,
                "gone",
            )
            .map_err(|e| e.to_string())?;
            let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "待拆分记录不存在".to_string())?;
            let mut outcome = self.lazy_complete(&rec, author)?;
            outcome.index = Some(target.slide_index as usize);
            return Ok(outcome);
        }
        // The per-page work. Errors before the landing
        // transaction are this page's alone (see the method
        // doc): the page is marked failed and the import
        // moves on — except the fingerprint gate, which is
        // terminal for the whole import.
        // The batch road hands in the deck loaded once (P4);
        // the single step loads it here. Either way the
        // fragment is built from the package the record's
        // deck hash names — a preloaded deck under a
        // different hash is never used.
        let owned_deck;
        let deck_ref = match deck {
            Some(preloaded) if preloaded.hash == rec.deck_hash => preloaded,
            _ => {
                let deck_bytes = match self.file_get(&rec.deck_hash) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        return self.lazy_fail_page(&rec, &target, &error, author);
                    }
                };
                let package = match Package::load(&deck_bytes) {
                    Ok(package) => package,
                    Err(error) => {
                        return self.lazy_fail_page(&rec, &target, &error, author);
                    }
                };
                // The standing out-of-range verdict precedes
                // any bookkeeping-parse failure, as the old
                // split_one ordered it.
                match pptx::slide_parts(&package) {
                    Ok(parts) if (target.slide_index as usize) < parts.len() => {}
                    Ok(_) => {
                        return self.lazy_fail_page(
                            &rec,
                            &target,
                            "拆分目标页位越界",
                            author,
                        );
                    }
                    Err(error) => {
                        return self.lazy_fail_page(&rec, &target, &error, author);
                    }
                }
                let ctx = match pptx::split_context(&package) {
                    Ok(ctx) => ctx,
                    Err(error) => {
                        return self.lazy_fail_page(&rec, &target, &error, author);
                    }
                };
                owned_deck = LazyDeck {
                    hash: rec.deck_hash.clone(),
                    package,
                    ctx,
                };
                &owned_deck
            }
        };
        let fragment = match self.lazy_page_fragment(deck_ref, &target) {
            Ok(LazyFragment::Ready(fragment)) => fragment,
            Ok(LazyFragment::GateFailed) => {
                let error = "拆分校验未通过：单页片段与源页不一致".to_string();
                crate::module_model::set_pending_import_state(
                    &self.conn,
                    pending_id,
                    "failed",
                    &error,
                )
                .map_err(|e| e.to_string())?;
                outcome.state = "failed".to_string();
                outcome.failed = true;
                outcome.error = error;
                return Ok(outcome);
            }
            Err(error) => {
                return self.lazy_fail_page(&rec, &target, &error, author);
            }
        };
        // Parsed once per batch, not once per page (P4):
        // the record's opened state and plan never change
        // while it splits.
        if opened_cache
            .as_ref()
            .map(|(id, _, _)| id.as_str())
            != Some(pending_id)
        {
            let opened: ModuleImportOpened = serde_json::from_str(&rec.opened_json)
                .map_err(|e| format!("导入打开状态无效：{e}"))?;
            let plan: Vec<ImportBlockSpec> = serde_json::from_str(&rec.plan_json)
                .map_err(|e| format!("导入计划无效：{e}"))?;
            *opened_cache = Some((pending_id.to_string(), opened, plan));
        }
        let (_, opened, plan) = opened_cache.as_ref().expect("cache just filled");
        let block_lang = plan
            .get(target.block_ordinal as usize)
            .and_then(|block| block.lang.as_deref());
        // The ranks the group's standing references carry:
        // this version's already-landed pages, keyed by the
        // exact reference ids their landings created (the
        // pending record is the only place that pairing
        // survives, and it is what makes the splice exact
        // even when one deck repeats a page).
        let rank_peers: Vec<(String, i64)> = rec
            .pages
            .iter()
            .filter(|p| {
                p.version_id == target.version_id
                    && p.state == "landed"
                    && !p.reference_id.is_empty()
            })
            .map(|p| (p.reference_id.clone(), p.slide_index))
            .collect();
        // THE landing transaction (design V2 §4.1): entity
        // reuse/creation, the reference spliced in by deck
        // rank, and the pending page's landed mark — commit
        // together or roll back together.
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let (landing_language, page_id, reference_id) = land_one_page_tx(
            &tx,
            &target.version_id,
            opened,
            target.slide_index as usize,
            &fragment,
            block_lang,
            Some((target.slide_index, &rank_peers)),
            true,
            None,
        )?;
        // Crash point 5: the process dies after the landing
        // is built but before the pending page's mark is
        // written — the transaction rolls back whole, so the
        // page is still pending and unlanded (same invariant).
        if lazy_fault_armed(LAZY_FAULT_BEFORE_PAGE_MARK) {
            return Err("懒拆注入故障：pending 状态更新前崩溃".to_string());
        }
        crate::module_model::mark_pending_page_landed(
            &tx,
            pending_id,
            target.slide_index,
            &page_id,
            &reference_id,
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        // Crash point 6: the process dies after the landing
        // committed but before the worker sees the result —
        // the page stands landed AND marked, so the resumed
        // step for it is a no-op, never a second landing.
        if lazy_fault_armed(LAZY_FAULT_AFTER_PAGE_COMMIT) {
            return Err("懒拆注入故障：页面事务提交后崩溃".to_string());
        }
        // The block's first landed language (the completion
        // step's entry language) is recorded once, from the
        // first page that lands in the block.
        let mut rec = crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        if rec
            .blocks
            .get(target.block_ordinal as usize)
            .is_some_and(|block| block.first_language.is_none())
        {
            crate::module_model::set_pending_import_block_language(
                &self.conn,
                pending_id,
                target.block_ordinal as usize,
                &landing_language,
            )
            .map_err(|e| e.to_string())?;
            rec = crate::module_model::get_pending_import(&self.conn, pending_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "待拆分记录不存在".to_string())?;
        }
        let mut outcome = self.lazy_complete(&rec, author)?;
        outcome.index = Some(target.slide_index as usize);
        Ok(outcome)
    }

    /// Build one page's fragment from the loaded deck (the
    /// split side of the per-page gate): the prepared split
    /// context isolates the slide, and the fragment is
    /// admitted only if it is a one-slide package whose
    /// slide fingerprint is exactly the one the open
    /// recorded for this position. The fragment bytes are
    /// stored content-addressed BEFORE the landing
    /// transaction (idempotent; a rolled-back landing
    /// leaves only a blob for the file GC — design V2 §4.5).
    fn lazy_page_fragment(
        &mut self,
        deck: &LazyDeck,
        target: &crate::module_model::ModulePendingImportPage,
    ) -> Result<LazyFragment, String> {
        if let Some(fragment) = reuse::existing_fragment(self, &target.fingerprint)? {
            return Ok(LazyFragment::Ready(fragment));
        }
        let single = deck
            .ctx
            .split_one(&deck.package, target.slide_index as usize)?;
        let parts = pptx::slide_parts(&single)?;
        if parts.len() != 1
            || (pptx::page_fingerprint(&single, &parts[0].0) != target.fingerprint
                && pptx::legacy_page_fingerprint(&single, &parts[0].0) != target.fingerprint)
        {
            return Ok(LazyFragment::GateFailed);
        }
        let fragment_bytes = single.to_bytes()?;
        let hash = self.put_pptx(&fragment_bytes)?;
        let text_fp = fragment_text_fp(&single);
        let loose_fp = fragment_loose_fp(&single);
        Ok(LazyFragment::Ready((hash, text_fp, loose_fp)))
    }

    /// Mark one page failed for a per-page (non-gate) reason
    /// and move the import on: the page stays visible in the
    /// record as failed, the rest of the deck still lands,
    /// and the completion jump reports it (design §7.2).
    fn lazy_fail_page(
        &mut self,
        rec: &crate::module_model::ModulePendingImport,
        target: &crate::module_model::ModulePendingImportPage,
        error: &str,
        author: &str,
    ) -> Result<ModuleLazySplitOutcome, String> {
        crate::module_model::set_pending_page_state(
            &self.conn,
            &rec.id,
            target.slide_index,
            "failed",
        )
        .map_err(|e| e.to_string())?;
        let rec = crate::module_model::get_pending_import(&self.conn, &rec.id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        let mut outcome = self.lazy_complete(&rec, author)?;
        outcome.index = Some(target.slide_index as usize);
        // The step's own report carries the page's failure
        // (the import itself has not failed — `failed` stays
        // false and completion still reports the page in
        // failed_pages).
        outcome.error = format!("第 {} 页拆分失败：{error}", target.slide_index + 1);
        Ok(outcome)
    }

    /// Fallback landing for a reused single-page block whose
    /// source version changed or vanished while the lazy
    /// import was splitting (`reuse::check_pending` failed
    /// at completion): the page must not be silently dropped
    /// from the import with only a warning. The pending
    /// record still holds the original deck bytes, so the
    /// page is split from them and landed fresh as its own
    /// one-page module -- born formal, occurrence recorded,
    /// and the pending block rewritten to name the new
    /// carrier, all in one transaction, so a crash re-drive
    /// sees an ordinary freshly landed block and never
    /// lands a second fallback. The fragment is always
    /// re-split from the deck (never the standing entity's
    /// fragment): the source that changed is exactly what
    /// cannot be trusted, and the re-store also heals a
    /// missing page blob. An error here (the deck bytes
    /// themselves gone, the fingerprint gate failing) is
    /// the caller's cue to park the import in the failed
    /// state for disposition instead of reporting done.
    fn lazy_fallback_single_page(
        &mut self,
        rec: &crate::module_model::ModulePendingImport,
        ordinal: usize,
    ) -> Result<
        (
            crate::module_model::Module,
            crate::module_model::ModuleVersion,
            String,
        ),
        String,
    > {
        let mut pages = rec
            .pages
            .iter()
            .filter(|p| p.block_ordinal == ordinal as i64);
        let page = pages
            .next()
            .ok_or_else(|| "单页复用块缺少待落地页".to_string())?
            .clone();
        if pages.next().is_some() {
            return Err("单页复用块页数异常，无法回退落地".to_string());
        }
        let opened: ModuleImportOpened = serde_json::from_str(&rec.opened_json)
            .map_err(|e| format!("导入打开状态无效：{e}"))?;
        let plan: Vec<ImportBlockSpec> = serde_json::from_str(&rec.plan_json)
            .map_err(|e| format!("导入计划无效：{e}"))?;
        let deck_bytes = self
            .file_get(&rec.deck_hash)
            .map_err(|e| format!("待导入原稿字节不可读，单页无法回退落地：{e}"))?;
        let package = Package::load(&deck_bytes)?;
        let ctx = pptx::split_context(&package)?;
        let single = ctx.split_one(&package, page.slide_index as usize)?;
        let parts = pptx::slide_parts(&single)?;
        if parts.len() != 1
            || (pptx::page_fingerprint(&single, &parts[0].0) != page.fingerprint
                && pptx::legacy_page_fingerprint(&single, &parts[0].0) != page.fingerprint)
        {
            return Err("单页回退落地校验未通过：原稿页与导入记录不一致".to_string());
        }
        let fragment = (
            self.put_pptx(&single.to_bytes()?)?,
            fragment_text_fp(&single),
            fragment_loose_fp(&single),
        );
        let block_spec = plan.get(ordinal);
        let name = block_spec
            .map(|b| b.name.trim())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| rec.stem.trim());
        if name.is_empty() {
            return Err("模块名不能为空，单页无法回退落地".to_string());
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let (module, draft, created_module) = if rec.target_module_id.is_empty() {
            let (module, draft) =
                create_module_and_draft_tx(&tx, name, &rec.group_id, &rec.folder_id)?;
            (module, draft, true)
        } else {
            let module = crate::module_model::get_module(&tx, &rec.target_module_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "目标模块不存在，单页无法回退落地".to_string())?;
            let draft = crate::module_model::create_version(
                &tx,
                &module.id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .map_err(|e| e.to_string())?;
            (module, draft, false)
        };
        let (landing_language, page_id, reference_id) = land_one_page_tx(
            &tx,
            &draft.id,
            &opened,
            page.slide_index as usize,
            &fragment,
            block_spec.and_then(|b| b.lang.as_deref()),
            None,
            false,
            None,
        )?;
        let version = formalize_import_version_tx(&tx, &draft.id)?;
        record_import_occurrence_tx(
            &tx,
            &module.id,
            &version.id,
            false,
            &rec.filename,
            &format!("lazy:{}:{ordinal}", rec.id),
            &format!("lazy:{}", rec.id),
        )?;
        crate::module_model::replace_pending_import_block(
            &tx,
            &rec.id,
            ordinal,
            crate::module_model::ModulePendingImportBlock {
                module_id: module.id.clone(),
                version_id: version.id.clone(),
                created_module,
                reused_version: false,
                page_order: Vec::new(),
                single_page: None,
                first_language: Some(landing_language.clone()),
            },
            page.slide_index,
            &page_id,
            &reference_id,
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((module, version, landing_language))
    }

    /// The completion jump (design V2 §4.3): when no page is
    /// outstanding, the placeholder versions that received
    /// pages are formalized (line UJ, ruling 2026-12-06: a
    /// completed lazy import is formal, like its one-shot
    /// twin), a new-modules import builds its auto-index
    /// through the standing completion step — OUTSIDE the
    /// landing transactions, best-effort, its failure kept as
    /// the durable index_failed record — and the pending
    /// record is deleted. The index outcome is mirrored onto
    /// the record BEFORE the deletion, so a crash in between
    /// resumes here, sees the recorded outcome, and never
    /// builds (or records) twice. Pages that failed
    /// individually do not block completion; they are
    /// reported in the outcome (design §7.2).
    fn lazy_complete(
        &mut self,
        rec: &crate::module_model::ModulePendingImport,
        author: &str,
    ) -> Result<ModuleLazySplitOutcome, String> {
        let mut outcome = ModuleLazySplitOutcome {
            pending_id: rec.id.clone(),
            index: None,
            split_count: rec
                .pages
                .iter()
                .filter(|p| p.state != "pending")
                .count(),
            slide_count: rec.pages.len(),
            state: rec.state.clone(),
            done: false,
            failed: false,
            error: String::new(),
            failed_pages: rec
                .pages
                .iter()
                .filter(|p| p.state == "failed")
                .map(|p| p.slide_index as usize)
                .collect(),
            index_id: None,
            index_name: None,
            index_warning: None,
            index_failure_id: None,
            module_ids: lazy_outcome_module_ids(rec),
        };
        if rec.state != "splitting" {
            return Ok(outcome);
        }
        if rec.pages.iter().any(|p| p.state == "pending") {
            return Ok(outcome);
        }
        // Crash point 7: every page landed, the process dies
        // before the auto-index build — the record still
        // stands with all pages resolved, and the resumed
        // step re-drives exactly this jump.
        if lazy_fault_armed(LAZY_FAULT_BEFORE_AUTO_INDEX) {
            return Err("懒拆注入故障：自动建索引前崩溃".to_string());
        }
        // Born formal at completion (line UJ, ruling
        // 2026-12-06): every block whose placeholder received
        // at least one landed page is formalized — one
        // transaction over all blocks, each version taking
        // its module's next formal number through the
        // standing generator. A block with no landed page
        // (every page failed or went) has nothing to
        // formalize and stays a draft, as does a placeholder
        // the user trashed mid-split (its landed pages keep
        // the bin's disposition). The step is idempotent —
        // an already-formal version is skipped — because a
        // crash after this transaction but before the
        // record's deletion re-drives the whole jump. A
        // formalize failure here aborts the jump before the
        // index build and the record's deletion, so the
        // completion is re-driven rather than half-applied;
        // a reused block's check failure alone degrades
        // (below) instead of aborting.
        // A reused block whose version changed under the
        // import (edited / consumed / deleted mid-split)
        // degrades instead of aborting: the other blocks
        // still formalize, a multi-page block's index entry
        // builds from the version's current state or skips
        // with a warning, and a single-page block falls
        // back to a fresh landing from the pending deck --
        // never a whole-order rollback that re-fails on
        // every resume and wedges the record forever, and
        // never a page silently dropped under a done
        // report.
        let mut reuse_warnings: Vec<String> = Vec::new();
        let mut degraded_reuse: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        {
            let tx = self.conn.transaction().map_err(|e| e.to_string())?;
            for (ordinal, block) in rec.blocks.iter().enumerate() {
                // The occurrence ledger row rides this same
                // transaction (ruling 2026-12-21), keyed by
                // pending record + block ordinal: a crash
                // after this commit re-drives the jump, and
                // the key turns the second insert into a
                // no-op, so one lazy import counts once
                // however often completion resumes.
                let source_key = format!("lazy:{}:{ordinal}", rec.id);
                // The pending record IS the one user import
                // operation, so its id names the batch:
                // every block shares it, and a crash
                // re-drive of this jump re-derives the same
                // batch instead of minting a second one for
                // the same operation (ruling 2026-12-21).
                let batch_id = format!("lazy:{}", rec.id);
                if block.reused_version {
                    match reuse::check_pending(&tx, rec, ordinal, block) {
                        Ok(()) => record_import_occurrence_tx(
                            &tx,
                            &block.module_id,
                            &block.version_id,
                            true,
                            &rec.filename,
                            &source_key,
                            &batch_id,
                        )?,
                        Err(error) => {
                            // A degraded reuse block did not
                            // land as imported: no ledger row
                            // here. A multi-page block's index
                            // entry rebuilds from current state
                            // or skips with a warning below; a
                            // single-page block instead falls
                            // back to a fresh landing from the
                            // pending deck (below), so its
                            // warning is written there, by the
                            // outcome that actually happened.
                            // When the index outcome already
                            // stands (a crash re-drive), no
                            // fallback runs and the generic
                            // warning is the whole report.
                            degraded_reuse.insert(ordinal);
                            if block.single_page.is_none()
                                || !rec.index_id.is_empty()
                                || !rec.index_failure_id.is_empty()
                            {
                                reuse_warnings.push(format!(
                                    "复用块 {} 在导入期间发生变化（{error}），已按当前版本现状降级完成",
                                    ordinal + 1
                                ));
                            }
                        }
                    }
                    continue;
                }
                let landed_count = rec
                    .pages
                    .iter()
                    .filter(|p| {
                        p.block_ordinal == ordinal as i64 && p.state == "landed"
                    })
                    .count();
                if landed_count == 0 {
                    continue;
                }
                let version = crate::module_model::get_version(&tx, &block.version_id)
                    .map_err(|e| e.to_string())?;
                if let Some(version) = version {
                    if version.kind == crate::module_model::VersionKind::Draft
                        && version.trashed_ms.is_none()
                    {
                        formalize_import_version_tx(&tx, &version.id)?;
                        record_import_occurrence_tx(
                            &tx,
                            &block.module_id,
                            &version.id,
                            false,
                            &rec.filename,
                            &source_key,
                            &batch_id,
                        )?;
                    } else if version.kind == crate::module_model::VersionKind::Formal
                        && version.trashed_ms.is_none()
                    {
                        // Already formal: either this jump's
                        // own earlier drive formalized it (the
                        // keyed insert is then a no-op) or it
                        // was formalized mid-split — either
                        // way the landed block counts once.
                        record_import_occurrence_tx(
                            &tx,
                            &block.module_id,
                            &version.id,
                            false,
                            &rec.filename,
                            &source_key,
                            &batch_id,
                        )?;
                    }
                    // A trashed placeholder stays uncounted,
                    // like it stays unformalized: the import
                    // did not land as a formal version.
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        // Single-page reuse blocks whose source changed
        // mid-split fall back to a fresh one-page landing
        // from the pending deck, before the index build
        // reads the blocks -- the page enters the index as
        // the new module's entry, never a skipped block
        // under a done report. Only while no index outcome
        // stands: a recorded outcome already carries its
        // entries, and re-landing would duplicate them.
        // A fallback that itself fails parks the import in
        // the failed state with the record kept for
        // disposition; reporting done over a lost page is
        // the one outcome this step must never produce.
        let mut fallback_landings: std::collections::HashMap<
            usize,
            (
                crate::module_model::Module,
                crate::module_model::ModuleVersion,
                String,
            ),
        > = std::collections::HashMap::new();
        if rec.index_id.is_empty() && rec.index_failure_id.is_empty() {
            let mut degraded: Vec<usize> = degraded_reuse.iter().copied().collect();
            degraded.sort_unstable();
            for ordinal in degraded {
                if rec.blocks[ordinal].single_page.is_none() {
                    continue;
                }
                match self.lazy_fallback_single_page(rec, ordinal) {
                    Ok(landing) => {
                        reuse_warnings.push(format!(
                            "单页引用 {} 的来源在导入期间发生变化，已从原稿回退新落地一页模块",
                            ordinal + 1
                        ));
                        fallback_landings.insert(ordinal, landing);
                    }
                    Err(error) => {
                        let failure = format!(
                            "单页引用 {} 的来源在导入期间发生变化，回退落地失败：{error}",
                            ordinal + 1
                        );
                        crate::module_model::set_pending_import_state(
                            &self.conn,
                            &rec.id,
                            "failed",
                            &failure,
                        )
                        .map_err(|e| e.to_string())?;
                        outcome.state = "failed".to_string();
                        outcome.failed = true;
                        outcome.error = failure;
                        if !reuse_warnings.is_empty() {
                            outcome.index_warning = Some(reuse_warnings.join("；"));
                        }
                        return Ok(outcome);
                    }
                }
            }
            if !fallback_landings.is_empty() && rec.target_module_id.is_empty() {
                // The outcome names the modules the import
                // actually landed into: a fallback block's
                // new module stands where its vanished
                // source stood in the stale snapshot.
                let mut ids: Vec<String> = Vec::new();
                for (ordinal, block) in rec.blocks.iter().enumerate() {
                    let id = fallback_landings
                        .get(&ordinal)
                        .map(|(module, _, _)| module.id.clone())
                        .unwrap_or_else(|| block.module_id.clone());
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                outcome.module_ids = ids;
            }
        }
        if rec.index_id.is_empty() && rec.index_failure_id.is_empty() {
            let reordered = rec.blocks.iter().any(|b| !b.page_order.is_empty());
            if rec.target_module_id.is_empty() || reordered {
                // One group caliber for the auto-index,
                // matching the one-shot carriers: a
                // new-modules import indexes into the
                // caller's group; an into-existing import
                // (which only indexes to save a permutation)
                // indexes into the target module's own
                // group, never the empty group.
                let index_group = if rec.target_module_id.is_empty() {
                    rec.group_id.clone()
                } else {
                    crate::module_model::get_module(&self.conn, &rec.target_module_id)
                        .ok()
                        .flatten()
                        .map(|module| module.group_id)
                        .unwrap_or_else(|| rec.group_id.clone())
                };
                let mut landed = Vec::with_capacity(rec.blocks.len());
                for (ordinal, block) in rec.blocks.iter().enumerate() {
                    let mut count = rec
                        .pages
                        .iter()
                        .filter(|p| {
                            p.block_ordinal == ordinal as i64 && p.state == "landed"
                        })
                        .count();
                    if count == 0 {
                        continue;
                    }
                    // A single-page block that fell back to
                    // a fresh landing enters the index as
                    // its new one-page module (follow
                    // latest, no single-page pin): the
                    // stale snapshot still names the
                    // vanished source, so this stands
                    // before every read of it.
                    if let Some((module, version, language)) =
                        fallback_landings.get(&ordinal)
                    {
                        landed.push((
                            module.clone(),
                            version.clone(),
                            1,
                            language.clone(),
                            ImportPlacement {
                                reused: false,
                                page_order: Vec::new(),
                                single_page: None,
                            },
                        ));
                        continue;
                    }
                    // A block whose module/version vanished
                    // mid-split is skipped with a warning,
                    // like a degraded reuse block: completion
                    // must never wedge on it.
                    let Some(module) =
                        crate::module_model::get_module(&self.conn, &block.module_id)
                            .map_err(|e| e.to_string())?
                    else {
                        reuse_warnings.push(format!(
                            "块 {} 的模块已不存在，自动索引已跳过该块", ordinal + 1));
                        continue;
                    };
                    let language = block
                        .first_language
                        .as_deref()
                        .map(normalize_import_language)
                        .filter(|language| !language.is_empty())
                        .unwrap_or_else(|| "zh".to_string());
                    let mut page_order = block.page_order.clone();
                    // Defensive only: a degraded single-page
                    // block reaching here without a fallback
                    // landing (the fallback above either
                    // landed it or parked the import failed)
                    // must not enter the index pointing at a
                    // source that no longer matches.
                    if block.single_page.is_some() && degraded_reuse.contains(&ordinal) {
                        reuse_warnings.push(format!("单页引用 {} 的来源已变化，已跳过该页", ordinal + 1));
                        continue;
                    }
                    let version = if degraded_reuse.contains(&ordinal) {
                        // Build from the version's CURRENT
                        // state only when it is still the
                        // same formal version of the same
                        // module carrying that language;
                        // a consumed/trashed/substituted
                        // version is skipped, never silently
                        // replaced by another version.
                        let current = crate::module_model::get_resolved_version(
                            &self.conn, &block.version_id)
                            .map_err(|e| e.to_string())?
                            .filter(|version| {
                                version.id == block.version_id
                                    && version.module_id == block.module_id
                                    && version.kind
                                        == crate::module_model::VersionKind::Formal
                                    && version.trashed_ms.is_none()
                            });
                        let Some(current) = current else {
                            reuse_warnings.push(format!(
                                "复用块 {} 的版本已不存在或已被替换，自动索引已跳过该块",
                                ordinal + 1));
                            continue;
                        };
                        let pages_now = crate::module_model::list_pages(
                            &self.conn, &current.id, &language)
                            .map(|pages| pages.len())
                            .unwrap_or(0);
                        if pages_now == 0 {
                            reuse_warnings.push(format!(
                                "复用块 {} 的当前版本已无 {language} 页面，自动索引已跳过该块",
                                ordinal + 1));
                            continue;
                        }
                        count = pages_now;
                        // A stored permutation that no longer
                        // fits the current page set drops to
                        // native order instead of pointing
                        // outside it.
                        let mut sorted = page_order.clone();
                        sorted.sort_unstable();
                        sorted.dedup();
                        if page_order.len() != pages_now
                            || sorted.len() != page_order.len()
                            || page_order.iter().any(|&slot| slot >= pages_now)
                        {
                            page_order.clear();
                        }
                        current
                    } else {
                        let Some(version) = crate::module_model::get_version(
                            &self.conn, &block.version_id)
                            .map_err(|e| e.to_string())?
                        else {
                            reuse_warnings.push(format!(
                                "块 {} 的版本已不存在，自动索引已跳过该块", ordinal + 1));
                            continue;
                        };
                        version
                    };
                    // `reused` is per-block truth: only a
                    // matched block pins fixed; a block this
                    // import newly landed -- into an existing
                    // module included -- follows latest.
                    landed.push((module, version, count, language, ImportPlacement {
                        reused: block.reused_version, page_order,
                        single_page: block.single_page.clone(),
                    }));
                }
                if !landed.is_empty() {
                    let built = self.build_import_auto_index(
                        &landed,
                        &rec.filename,
                        &rec.stem,
                        author,
                        &index_group,
                        &rec.index_folder_id,
                    );
                    crate::module_model::set_pending_import_index_outcome(
                        &self.conn,
                        &rec.id,
                        built.index_id.as_deref().unwrap_or_default(),
                        built.failure_id.as_deref().unwrap_or_default(),
                    )
                    .map_err(|e| e.to_string())?;
                    outcome.index_id = built.index_id;
                    outcome.index_name = built.index_name;
                    outcome.index_warning = built.warning;
                    outcome.index_failure_id = built.failure_id;
                }
            }
        } else {
            // The build already ran (a crash between it and
            // the record's deletion): report the recorded
            // outcome, never build again.
            outcome.index_id = if rec.index_id.is_empty() {
                None
            } else {
                Some(rec.index_id.clone())
            };
            outcome.index_name = match &outcome.index_id {
                Some(index_id) => crate::module_model::get_index(&self.conn, index_id)
                    .ok()
                    .flatten()
                    .map(|index| index.name),
                None => None,
            };
            outcome.index_failure_id = if rec.index_failure_id.is_empty() {
                None
            } else {
                Some(rec.index_failure_id.clone())
            };
            if outcome.index_failure_id.is_some() {
                if let Ok(Some(failure)) =
                    crate::module_model::get_import_index_failure(&self.conn, &rec.index_failure_id)
                {
                    outcome.index_warning =
                        Some(format!("自动索引创建失败：{}", failure.error));
                }
            }
        }
        if !reuse_warnings.is_empty() {
            let joined = reuse_warnings.join("；");
            outcome.index_warning = Some(match outcome.index_warning {
                Some(warning) => format!("{warning}；{joined}"),
                None => joined,
            });
        }
        // Crash point 8: the build is done (and its outcome
        // recorded — or, on failure, kept as the durable
        // index_failed record) and the process dies before
        // the pending record is deleted: the resume lands
        // here, reads the recorded outcome above, and only
        // the deletion remains.
        if lazy_fault_armed(LAZY_FAULT_AFTER_AUTO_INDEX) {
            return Err("懒拆注入故障：自动建索引后崩溃".to_string());
        }
        crate::module_model::delete_pending_import(&mut self.conn, &rec.id)
            .map_err(|e| e.to_string())?;
        outcome.done = true;
        outcome.state = "done".to_string();
        Ok(outcome)
    }

    /// Every lazy import still in flight (the resume path's
    /// work list and the status surface's source): splitting
    /// and dup_hold records, plus failed ones awaiting
    /// dismissal.
    pub fn list_module_lazy_imports(&self) -> Result<Vec<ModuleLazyState>, String> {
        let recs = crate::module_model::list_pending_imports(&self.conn)
            .map_err(|e| e.to_string())?;
        recs.iter().map(|rec| self.lazy_state_of(rec)).collect()
    }

    /// One lazy import's current state, when it is still in
    /// flight.
    pub fn get_module_lazy_import(
        &self,
        pending_id: &str,
    ) -> Result<Option<ModuleLazyState>, String> {
        match crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
        {
            None => Ok(None),
            Some(rec) => Ok(Some(self.lazy_state_of(&rec)?)),
        }
    }

    /// The permission anchor of a pending lazy import (line
    /// P5-8): the (target_module_id, group_id) the record was
    /// opened with — exactly one of the two is meaningful (the
    /// into-existing-module carrier names its module, the
    /// new-modules carrier its group). The state view above
    /// deliberately carries no ownership facts; the server
    /// routes that drive a record (split / dup-decision /
    /// fail / dismiss) read this anchor to run their publish
    /// checks before touching the record. Local dispatch is a
    /// single-user library and never consults it.
    pub fn module_lazy_import_anchor(
        &self,
        pending_id: &str,
    ) -> Result<Option<(String, String)>, String> {
        match crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
        {
            None => Ok(None),
            Some(rec) => Ok(Some((rec.target_module_id, rec.group_id))),
        }
    }

    fn lazy_state_of(
        &self,
        rec: &crate::module_model::ModulePendingImport,
    ) -> Result<ModuleLazyState, String> {
        let duplicate = if rec.duplicate_json.trim().is_empty() {
            None
        } else {
            Some(
                serde_json::from_str(&rec.duplicate_json)
                    .map_err(|e| format!("判重结果无效：{e}"))?,
            )
        };
        Ok(ModuleLazyState {
            pending_id: rec.id.clone(),
            filename: rec.filename.clone(),
            stem: rec.stem.clone(),
            slide_count: rec.pages.len(),
            split_count: rec
                .pages
                .iter()
                .filter(|p| p.state != "pending")
                .count(),
            state: rec.state.clone(),
            error: rec.error.clone(),
            duplicate,
            pages: rec
                .pages
                .iter()
                .map(|p| ModuleLazyPageState {
                    slide_index: p.slide_index as usize,
                    state: p.state.clone(),
                    page_id: if p.page_id.is_empty() {
                        None
                    } else {
                        Some(p.page_id.clone())
                    },
                })
                .collect(),
            index_id: if rec.index_id.is_empty() {
                None
            } else {
                Some(rec.index_id.clone())
            },
            index_failure_id: if rec.index_failure_id.is_empty() {
                None
            } else {
                Some(rec.index_failure_id.clone())
            },
        })
    }

    /// The whole-deck duplicate decision for a held lazy
    /// import (design §2.4): `proceed = true` releases the
    /// hold — the record returns to "splitting" and the split
    /// steps drive it to completion; `proceed = false`
    /// abandons the import — the record is deleted AND its
    /// still-empty placeholder drafts (and any modules the
    /// import itself created) are removed with it, since an
    /// empty scaffold is not content (design §4.4). Calling
    /// it on a record that is not held is a no-op reporting
    /// the record's current state.
    pub fn resolve_module_lazy_duplicate(
        &mut self,
        pending_id: &str,
        proceed: bool,
    ) -> Result<ModuleLazyState, String> {
        let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        if rec.state != "dup_hold" {
            return self.lazy_state_of(&rec);
        }
        if !proceed {
            crate::module_model::delete_pending_import_placeholders(&mut self.conn, &rec)
                .map_err(|e| e.to_string())?;
            crate::module_model::delete_pending_import(&mut self.conn, pending_id)
                .map_err(|e| e.to_string())?;
            let mut state = self.lazy_state_of(&rec)?;
            state.state = "discarded".to_string();
            return Ok(state);
        }
        crate::module_model::set_pending_import_state(&self.conn, pending_id, "splitting", "")
            .map_err(|e| e.to_string())?;
        let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        self.lazy_state_of(&rec)
    }

    /// Mark a lazy import failed from OUTSIDE the split step:
    /// a worker whose step errored repeatedly (its retry cap)
    /// reports the failure here instead of spinning on a
    /// deterministically failing deck forever (the legacy
    /// chain's lazy_fail, same reasoning). The record stays,
    /// marked, with everything landed untouched; the user
    /// dismisses it and may re-import to heal. A record
    /// already failed keeps its original error.
    pub fn fail_module_lazy_import(
        &mut self,
        pending_id: &str,
        error: &str,
    ) -> Result<ModuleLazyState, String> {
        let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "待拆分记录不存在".to_string())?;
        if rec.state != "failed" {
            crate::module_model::set_pending_import_state(&self.conn, pending_id, "failed", error)
                .map_err(|e| e.to_string())?;
            let rec = crate::module_model::get_pending_import(&self.conn, pending_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "待拆分记录不存在".to_string())?;
            return self.lazy_state_of(&rec);
        }
        self.lazy_state_of(&rec)
    }

    /// Dismiss a lazy import: delete its pending record (and
    /// only the record — placeholder drafts and landed pages
    /// are the user's content by then; their disposition is
    /// the user's, exactly like a failed legacy import's).
    pub fn dismiss_module_lazy_import(&mut self, pending_id: &str) -> Result<(), String> {
        crate::module_model::delete_pending_import(&mut self.conn, pending_id)
            .map_err(|e| e.to_string())
    }

    /// Whole-deck duplicate check for an opened canonical
    /// import (fingerprint port design V2 §3): the deck's page
    /// sequence against every canonical index's resolved page
    /// sequence, computed on the spot. A hit is a prompt for
    /// the caller, never a veto — this check writes nothing,
    /// and `commit_module_import` does not consult it, so a
    /// caller that decides to import anyway is not blocked by
    /// any layer (design V2 §3.3).
    ///
    /// Deck-side language and block: the language each page
    /// will actually land in when this opened import
    /// commits under its default plan, and the ordinal of
    /// the plan block it belongs to (line P5-3's plan is
    /// the deck's block structure). A block's own language
    /// override wins, exactly as in the commit's landing;
    /// an explicit import language stands as planned; a
    /// fingerprint-known page goes through the same
    /// language recheck landing rule the commit applies
    /// (design §6.2, line P5-6) against the entity's
    /// standing references; an unseen page lands as
    /// planned. A page the plan does not mention keeps
    /// block 0 — the default plan covers every page, so
    /// this is only a defensive default.
    pub fn check_module_import_duplicate(
        &self,
        opened: &ModuleImportOpened,
    ) -> Result<crate::module_model::DeckDuplicateReport, String> {
        let facts = self.deck_landing_facts(opened, &opened.plan)?;
        let pages = opened
            .pages
            .iter()
            .zip(&facts)
            .map(|(plan, (block, language))| crate::module_model::DeckSequencePage {
                fingerprint: plan.fingerprint.clone(),
                language: language.clone(),
                block: *block,
            })
            .collect::<Vec<_>>();
        crate::module_model::find_duplicate_index_for_deck(&self.conn, &pages)
            .map_err(|e| e.to_string())
    }

    /// Per-page landing facts for an opened deck under a
    /// given plan, indexed by slide position: the ordinal of
    /// the plan block the page belongs to and the language it
    /// will actually land in. One computation for every
    /// consumer that must predict a landing before it happens
    /// — the duplicate check above and the lazy open's
    /// per-page target positions (design §4.2) — so the two
    /// can never disagree about where a page goes. A block's
    /// own language override wins, exactly as in the commit's
    /// landing; an explicit import language stands as
    /// planned; a fingerprint-known page goes through the
    /// same language recheck landing rule the commit applies
    /// (design §6.2, line P5-6) against the entity's standing
    /// references; an unseen page lands as planned. A page
    /// the plan does not mention keeps block 0 — the default
    /// plan covers every page, so this is only a defensive
    /// default.
    fn deck_landing_facts(
        &self,
        opened: &ModuleImportOpened,
        plan: &[ImportBlockSpec],
    ) -> Result<Vec<(usize, String)>, String> {
        let mut carriers = vec![(0, None); opened.pages.len()];
        for (ordinal, spec) in plan.iter().enumerate() {
            for &i in &spec.pages {
                let slot = carriers.get_mut(i).ok_or("导入计划包含越界页码")?;
                *slot = (ordinal, spec.lang.clone());
            }
        }
        let mut facts = Vec::with_capacity(opened.pages.len());
        for (page, (block, block_lang)) in opened.pages.iter().zip(carriers) {
            // Facts must predict the landing exactly: a
            // blank block language is NO override (the
            // landing treats it so), every code lands
            // lowercased, and a no-verdict plan rechecks
            // from standing facts, not from its zh default.
            let block_lang = block_lang
                .map(|language| normalize_import_language(&language))
                .filter(|language| !language.is_empty());
            let language = if let Some(language) = block_lang {
                language
            } else if page.language_explicit {
                normalize_import_language(&page.language)
            } else if let Some(page_id) = &page.known_page_id {
                let existing =
                    crate::module_model::reference_group_languages(&self.conn, page_id)
                        .map_err(|e| e.to_string())?;
                let planned = normalize_import_language(&page.language);
                recheck_landing_language(
                    if page.language_is_default { "" } else { &planned },
                    &existing,
                )
            } else if page.language_is_default {
                "zh".to_string()
            } else {
                normalize_import_language(&page.language)
            };
            facts.push((block, language));
        }
        Ok(facts)
    }

}

#[cfg(test)]
mod language_priority_tests {
    use super::recheck_landing_language;

    #[test]
    fn manual_correction_beats_automatic_votes_and_old_import_defaults() {
        let refs = vec![
            ("en".into(), "explicit".into()),
            ("zh".into(), "manual".into()),
            ("en".into(), "auto".into()),
            ("en".into(), "auto".into()),
        ];
        assert_eq!(recheck_landing_language("en", &refs), "zh");
        assert_eq!(recheck_landing_language("zh", &refs[2..]), "zh");
    }

    #[test]
    fn no_verdict_plan_consults_auto_plurality_before_defaulting() {
        let auto = |lang: &str| (lang.to_string(), "auto".to_string());
        // Short English + Chinese footer, no verdict: the
        // standing auto facts decide, not the zh default.
        assert_eq!(
            recheck_landing_language("", &[auto("en"), auto("en"), auto("zh")]),
            "en"
        );
        // Tie: the latest auto landing breaks it.
        assert_eq!(recheck_landing_language("", &[auto("zh"), auto("en")]), "en");
        assert_eq!(recheck_landing_language("", &[auto("en"), auto("zh")]), "zh");
        // No auto history at all: the standing default.
        assert_eq!(recheck_landing_language("", &[]), "zh");
        // Manual/explicit still outrank the auto plurality,
        // and codes land lowercased.
        assert_eq!(
            recheck_landing_language("", &[auto("en"), auto("en"),
                ("JA".into(), "explicit".into())]),
            "ja"
        );
        assert_eq!(recheck_landing_language("EN", &[auto("zh")]), "en");
    }
}
