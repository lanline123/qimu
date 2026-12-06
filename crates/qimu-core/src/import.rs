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

use crate::auth::{new_id, now_ms};
use crate::model::{EntryPolicy, Id, IndexEntry};
use crate::pptx::{self, Package};
use crate::store::{
    IndexRec, PendingImportRec, PendingPage, Store, UserRec, VersionRec,
};
use sha2::{Digest, Sha256};
use crate::SemVer;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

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
    let (planned_language, language_explicit) = match lang_override {
        Some(language) if !language.trim().is_empty() => (language.trim(), true),
        _ => (plan.language.as_str(), plan.language_explicit),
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
                planned_language.to_string()
            } else {
                let existing =
                    crate::module_model::reference_group_languages(conn, &page_id)
                        .map_err(|e| e.to_string())?;
                recheck_landing_language(planned_language, &existing)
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
                    planned_language,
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
                    planned_language,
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
            Ok((planned_language.to_string(), page.id, page.reference_id))
        }
    }
}

/// Land one block's pages into a fresh draft inside the
/// commit transaction (design §1.3's per-page step, shared
/// by every planned-commit carrier): each page goes through
/// [`land_one_page_tx`] in block order.
fn land_pages_tx(
    conn: &Connection,
    version_id: &str,
    opened: &ModuleImportOpened,
    indices: &[usize],
    fragments: &[(String, String, String)],
    lang_override: Option<&str>,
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
            None,
        )?;
        if first_language.is_none() {
            first_language = Some(landing);
        }
        landed += 1;
    }
    Ok((landed, first_language))
}

/// One created unit of a finished import (the wire shape the
/// import endpoint returns per block).
#[derive(Debug, Clone, Serialize)]
pub struct ImportedUnit {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub semver: String,
    pub pages: i64,
}

/// The outcome of a finished import (the endpoint's response,
/// minus its `"ok": true` transport field).
#[derive(Debug, Clone, Serialize)]
pub struct ImportOutcome {
    pub slide_count: usize,
    pub fingerprints_match: bool,
    pub units: Vec<ImportedUnit>,
    /// The index this import built for its deck (fingerprint
    /// dedup phase 1, design §3.2); None when the import
    /// produced no blocks.
    pub index_id: Option<String>,
    /// The pre-existing index whose resolved page sequence
    /// is identical to this deck's, found at open (design
    /// §4). Informational on the staged path — the import
    /// proceeds regardless; the interactive gate lives on
    /// the lazy path.
    pub duplicate_of: Option<crate::store::IndexSeqMatch>,
    /// Import language auto-detection (user ruling
    /// 2026-12-02): the non-default language marks this
    /// import actually applied, as (display name, page
    /// count) pairs — the import summary's material. Empty
    /// when nothing was auto-marked (an explicit import
    /// language, an all-Chinese deck, every page already
    /// known to the library).
    pub lang_marks: Vec<(String, usize)>,
}

/// One page of an opened deck (staged import, stage 1): the page
/// entity it registered as, the one-page wrapper unit presenting
/// it until grouping absorbs it, and the per-page text / script
/// stage 2 needs to build grouped versions without touching the
/// source package again. Serialized so the client's local
/// dispatch can hand the opened state from the open call to the
/// group call verbatim.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenedPage {
    pub index: usize,
    pub page_id: String,
    pub fp: String,
    pub title: String,
    /// The page's one-line summary (PageInfo::desc), read in
    /// the same pass; serde-defaulted for symmetry with the
    /// persisted carriers.
    #[serde(default)]
    pub desc: String,
    pub text: String,
    pub script: String,
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub semver: String,
    /// The page entity was NEWLY registered by this open
    /// (import language auto-detection, user ruling
    /// 2026-12-02). Serde-defaulted: an opened state written
    /// before this field existed reads false — no detection
    /// partitioning, the standing behavior.
    #[serde(default)]
    pub fresh: bool,
    /// The language auto-detection assigned to this page at
    /// open (a rendition language code), when it assigned
    /// one: the page was fresh, under no explicit language
    /// choice, confidently detected, and the language is on
    /// the configured list. The group stage partitions by
    /// this very field, so the mark the open stage reports
    /// and the line the group stage lands the page on can
    /// never disagree.
    #[serde(default)]
    pub detected_lang: Option<String>,
    /// The page's standing home, resolved at open when the
    /// library already held the page (see
    /// `crate::store::PageHome`): index builders pin it for
    /// this page instead of the wrapper this open lands,
    /// and a re-check upgrade restamps it alongside the
    /// wrapper. Serde-defaulted for symmetry with the
    /// persisted carriers.
    #[serde(default)]
    pub home: Option<crate::store::PageHome>,
}

/// The result of import stage 1 ("open"): every page registered
/// as an entity and wrapped in its own one-page unit, plus the
/// deck's section list read in the same pass. Stage 2
/// (`import_group`) folds the wrappers into the final blocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportOpened {
    pub slide_count: usize,
    pub fingerprints_match: bool,
    pub stem: String,
    pub sections: Option<Vec<pptx::SectionSpan>>,
    pub pages: Vec<OpenedPage>,
    /// Whole-deck duplicate found at open (fingerprint dedup
    /// phase 1): the first existing index whose resolved
    /// page sequence equals this deck's, if any.
    #[serde(default)]
    pub duplicate: Option<crate::store::IndexSeqMatch>,
}

/// One page of a lazily opened deck (lazy import, user ruling
/// 2026-11-25): the wrapper unit presenting the page from the
/// moment the deck opened, and whether its split has landed —
/// an unsplit page is display-only (its card renders from the
/// deck) and unusable until `split` flips.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LazyPage {
    pub index: usize,
    pub page_id: String,
    pub fp: String,
    pub title: String,
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub split: bool,
    /// The wrapper unit was deleted before this page's split
    /// landed: the page is resolved (it counts toward progress
    /// and toward the deck's completion) but will never split.
    /// Consumers choosing work must skip gone pages — `split`
    /// stays false for them forever, so a picker keying on
    /// `!split` alone would select one endlessly and starve
    /// every page behind it (diagnosis 2026-11-25, suspect 4).
    #[serde(default)]
    pub gone: bool,
}

/// The result of opening a deck the lazy way: the deck is in
/// the library and every page is on the wall as a wrapper unit
/// BEFORE any splitting happened; `pending_id` names the
/// durable split state the background worker then works off.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LazyOpened {
    pub pending_id: String,
    pub slide_count: usize,
    pub stem: String,
    pub sections: Option<Vec<pptx::SectionSpan>>,
    pub pages: Vec<LazyPage>,
    /// Whole-deck duplicate found at open (fingerprint dedup
    /// phase 1): when set, the pending import is HELD in
    /// state "dup_hold" — nothing splits or folds — until
    /// `lazy_resolve_duplicate` records the user's decision.
    #[serde(default)]
    pub duplicate: Option<crate::store::IndexSeqMatch>,
}

/// One pending import's split state, as the split worker, the
/// resume path and the toolbar status consume it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LazyState {
    pub pending_id: String,
    pub filename: String,
    pub stem: String,
    pub slide_count: usize,
    pub split_count: usize,
    pub state: String,
    pub error: String,
    pub pages: Vec<LazyPage>,
    /// For a deck held by the whole-deck duplicate gate
    /// (state "dup_hold"), the match holding it — re-derived
    /// from the row's page fingerprints on every read, so a
    /// restarted client can present the decision again.
    #[serde(default)]
    pub duplicate: Option<crate::store::IndexSeqMatch>,
    /// The split lease (multi-open line 2/3): the instance
    /// working this deck — process id and per-process boot
    /// token, empty when unleased — and its last claim or
    /// heartbeat (ms). Consumers compare it against their
    /// own identity: a deck another live instance holds is
    /// neither worked nor presented for the duplicate
    /// decision by anyone else.
    #[serde(default)]
    pub lease_pid: i64,
    #[serde(default)]
    pub lease_boot: String,
    #[serde(default)]
    pub lease_ms: i64,
}

/// The outcome of one page's split step: the running progress,
/// any blocks this step completed (their wrappers are gone,
/// folded into the returned units), and whether the import is
/// finished (its pending row is deleted) or failed (the row
/// stays, marked, with `error`).
#[derive(Debug, Clone, Serialize)]
pub struct LazySplitOutcome {
    pub pending_id: String,
    pub index: usize,
    pub split_count: usize,
    pub slide_count: usize,
    pub grouped_units: Vec<ImportedUnit>,
    pub done: bool,
    pub failed: bool,
    pub error: String,
    /// Import language auto-detection (user ruling
    /// 2026-12-02): on the completing step only, the
    /// non-default language marks the deck's import
    /// applied, as (display name, page count) pairs — the
    /// completion summary's material. Empty on every
    /// non-terminal step.
    pub lang_marks: Vec<(String, usize)>,
}

fn lazy_page_of(p: &PendingPage) -> LazyPage {
    LazyPage {
        index: p.index,
        page_id: crate::store::page_id_for_fp(&p.fp),
        fp: p.fp.clone(),
        title: p.title.clone(),
        unit_id: p.unit_id.clone(),
        rendition_id: p.rendition_id.clone(),
        version_id: p.version_id.clone(),
        split: p.split,
        gone: p.gone,
    }
}

fn lazy_state_of(rec: &PendingImportRec) -> LazyState {
    LazyState {
        pending_id: rec.id.clone(),
        filename: rec.filename.clone(),
        stem: rec.stem.clone(),
        slide_count: rec.slide_count,
        split_count: rec.pages.iter().filter(|p| p.split || p.gone).count(),
        state: rec.state.clone(),
        error: rec.error.clone(),
        pages: rec.pages.iter().map(lazy_page_of).collect(),
        duplicate: None,
        lease_pid: rec.lease_pid,
        lease_boot: rec.lease_boot.clone(),
        lease_ms: rec.lease_ms,
    }
}

/// Language-code normalization for rendition `lang` values, which
/// users may have entered as 中文/英语/… — a verbatim copy of the
/// server's private helper of the same name (its other call sites
/// are translation-facing and stay server-side).
fn lang_code_of(raw: &str) -> String {
    match raw.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        other => other.to_string(),
    }
}

/// Aggregate applied auto-detection marks into the outcome
/// summary shape: (display name, page count) per language,
/// in first-appearance (deck) order.
fn lang_marks_of<'a>(codes: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut counts: Vec<(&'a str, usize)> = Vec::new();
    for c in codes {
        match counts.iter_mut().find(|(k, _)| *k == c) {
            Some((_, n)) => *n += 1,
            None => counts.push((c, 1)),
        }
    }
    counts
        .into_iter()
        .map(|(c, n)| (crate::store::badge_lang_name(c), n))
        .collect()
}

/// The canonical language recheck, as a landing rule for ONE
/// new reference (fingerprint port design §6.2 -- the canonical
/// equivalent of the legacy chain's recheck-and-restamp: the
/// canonical model has no standing home to restamp, and no
/// existing reference is ever moved by it). `planned` is this
/// import's per-page outcome without an explicit language (the
/// auto-detection result, or "zh" when detection earned
/// nothing); `existing` is the entity's standing fact base --
/// (group language, provenance) for every live reference, in
/// landing order (see `reference_group_languages`).
///
/// - No standing references: the planned language stands.
/// - Upgrade: detection named a non-default language, every
///   standing reference sits in the default (zh) group, and no
///   standing reference is a human decision (explicit /
///   manual) -- the new reference lands in the detected
///   language. This is the legacy "a page first misjudged as
///   zh heals on re-import" rule, scoped to the new placement.
/// - Otherwise the facts win: the new reference lands in the
///   standing references' most common group language (ties
///   keep the earliest-landed language). A settled placement
///   -- above all a human one -- outranks re-running detection
///   over the same text (design V2 §5.2: explicit / manual >
///   auto detection; V1 §6.2: 人工修正必须赢).
fn recheck_landing_language(planned: &str, existing: &[(String, String)]) -> String {
    if existing.is_empty() {
        return planned.to_string();
    }
    let detected = if planned == "zh" { None } else { Some(planned) };
    let all_default = existing.iter().all(|(language, _)| language == "zh");
    let human_decided = existing
        .iter()
        .any(|(_, provenance)| provenance == "explicit" || provenance == "manual");
    if let Some(language) = detected {
        if all_default && !human_decided {
            return language.to_string();
        }
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for (language, _) in existing {
        match counts.iter_mut().find(|(l, _)| *l == language.as_str()) {
            Some((_, n)) => *n += 1,
            None => counts.push((language.as_str(), 1)),
        }
    }
    let mut best: Option<(&str, usize)> = None;
    for (language, n) in counts {
        if best.is_none_or(|(_, bn)| n > bn) {
            best = Some((language, n));
        }
    }
    best.map(|(language, _)| language.to_string())
        .unwrap_or_else(|| planned.to_string())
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
/// SR1-d): the fresh module draft every pasted page landed
/// in, the single language group they form there, and the
/// pages in group order.
#[derive(Debug, Clone)]
pub struct PasteFragmentLanding {
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub pages: Vec<PastedPage>,
}

impl Store {
    /// Import a PPTX directly into the canonical module model:
    /// open the deck, then commit it as exactly one fresh draft
    /// (see `open_module_import` / `commit_module_import` for the
    /// two phases). Pages the library already knows by exact
    /// content fingerprint are reused as shared entities -- the
    /// draft hangs new references on them -- and only unseen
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
        let stem = std::path::Path::new(filename)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| filename.to_string());
        let opened = self.open_module_import(bytes, explicit_language, &stem)?;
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
        stem: &str,
    ) -> Result<ModuleImportOpened, String> {
        let deck_hash = self.file_put(bytes)?;
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.is_empty() {
            return Err("PPT 中没有可导入的幻灯片".to_string());
        }
        let mut plans = Vec::with_capacity(slide_refs.len());
        for slide in &slide_refs {
            let xml = package.get_text(&slide.part)?;
            let title = crate::text::slide_title(&xml);
            let description = crate::text::slide_desc(&xml);
            let full_text = crate::text::slide_full_text(&xml);
            let language = explicit_language
                .map(str::to_string)
                .or_else(|| self.auto_lang_for(&full_text, true, explicit_language.is_some()))
                .unwrap_or_else(|| "zh".to_string());
            let notes = crate::text::notes_text(&package, &slide.part);
            let known_page_id = crate::module_model::find_page_id_by_fingerprint(
                &self.conn,
                &slide.fingerprint,
            )
            .map_err(|e| e.to_string())?;
            plans.push(ModuleImportPagePlan {
                index: slide.index,
                fingerprint: slide.fingerprint.clone(),
                title,
                description,
                language,
                language_explicit: explicit_language.is_some(),
                notes_text: notes,
                known_page_id,
            });
        }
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
                verified = matches!(
                    pptx::verify_from_singles(&package, &singles),
                    Ok(report) if report.ok
                );
            }
        }
        if !verified {
            let singles = pptx::split(&package)?;
            if singles.len() != slide_refs.len() {
                return Err("拆分页数与幻灯片数不符".to_string());
            }
            let report = pptx::verify_from_singles(&package, &singles)?;
            if !report.ok {
                return Err(format!(
                    "PPT 页面完整性校验失败：{}",
                    report.structural_errors.join("; ")
                ));
            }
        }
        // The default plan (design §3): the deck's sections
        // become the blocks; a sectionless deck plans as one
        // block. Sections are a hint layer -- `deck_sections`
        // degrades to None on oddities, and a deck that
        // imports fine without them must not start failing
        // over its section list.
        let sections = pptx::deck_sections(&package).ok().flatten();
        let plan = default_import_plan(&sections, plans.len(), stem);
        let known_pages = plans.iter().filter(|p| p.known_page_id.is_some()).count();
        Ok(ModuleImportOpened {
            pages: plans,
            deck_hash,
            known_pages,
            sections,
            plan,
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
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.len() != opened.pages.len() {
            return Err("提交的页面数与打开时不一致".to_string());
        }
        for (slide, plan) in slide_refs.iter().zip(&opened.pages) {
            if slide.fingerprint != plan.fingerprint {
                return Err("提交的页面指纹与打开时不一致".to_string());
            }
        }
        let singles = pptx::split(&package)?;
        if singles.len() != slide_refs.len() {
            return Err("拆分页数与幻灯片数不符".to_string());
        }
        let mut fragments = Vec::with_capacity(singles.len());
        for single in &singles {
            let fragment = single.to_bytes()?;
            let hash = self.file_put(&fragment)?;
            let text_fp = crate::store::page_text_fp(&fragment);
            let loose_fp = crate::store::page_loose_fp(&fragment);
            fragments.push((hash, text_fp, loose_fp));
        }
        Ok(fragments)
    }

    /// Land one submission package version's fragment into an
    /// existing canonical version's language group (line SR3-a:
    /// the relay landing's per-version step). The fragment is a
    /// standalone deck carrying exactly that version's pages;
    /// it is parsed, split and integrity-verified with the same
    /// machinery an import open uses, then every page lands
    /// through [`land_one_page_tx`] -- the import commit's own
    /// per-page step -- so a page the library already holds is
    /// reused by fingerprint and only a genuinely new page is
    /// created, with its canonical content record. The landing
    /// language is named by the caller (the manifest), so the
    /// new references are stamped `explicit` provenance, exactly
    /// like a block-language import landing.
    ///
    /// The manifest's per-page scripts are the reviewed speaker
    /// notes: where the package carries a script for a page it
    /// wins over whatever notes the fragment itself embeds (the
    /// staged import's scripts channel is the version's notes
    /// of record). With no scripts at all, the fragment's own
    /// notes stand.
    ///
    /// Runs on the caller's connection inside the caller's
    /// transaction (the landing transaction): page bytes move
    /// through the content-addressed store before each page
    /// lands, so a rolled-back landing leaves only unreferenced
    /// CAS blobs, never half-written rows. Returns the number
    /// of pages landed.
    pub fn land_fragment_pages_into_version(
        &self,
        version_id: &str,
        language: &str,
        bytes: &[u8],
        scripts: &[String],
    ) -> Result<usize, String> {
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.is_empty() {
            return Err("提交包版本片段没有任何页面".into());
        }
        let singles = pptx::split(&package)?;
        if singles.len() != slide_refs.len() {
            return Err("拆分页数与幻灯片数不符".into());
        }
        let report = pptx::verify_from_singles(&package, &singles)?;
        if !report.ok {
            return Err(format!(
                "提交包版本片段完整性校验失败：{}",
                report.structural_errors.join("; ")
            ));
        }
        let mut plans = Vec::with_capacity(slide_refs.len());
        let mut fragments = Vec::with_capacity(singles.len());
        for (index, slide) in slide_refs.iter().enumerate() {
            let xml = package.get_text(&slide.part)?;
            let notes_text = match scripts.get(index) {
                Some(script) => script.clone(),
                None => crate::text::notes_text(&package, &slide.part),
            };
            plans.push(ModuleImportPagePlan {
                index,
                fingerprint: slide.fingerprint.clone(),
                title: crate::text::slide_title(&xml),
                description: crate::text::slide_desc(&xml),
                language: language.to_string(),
                language_explicit: true,
                notes_text,
                known_page_id: None,
            });
        }
        for single in &singles {
            let fragment = single.to_bytes()?;
            let hash = self.file_put(&fragment)?;
            let text_fp = crate::store::page_text_fp(&fragment);
            let loose_fp = crate::store::page_loose_fp(&fragment);
            fragments.push((hash, text_fp, loose_fp));
        }
        let opened = ModuleImportOpened {
            pages: plans,
            deck_hash: String::new(),
            known_pages: 0,
            sections: None,
            plan: Vec::new(),
        };
        let mut landed = 0usize;
        for index in 0..opened.pages.len() {
            land_one_page_tx(
                &self.conn,
                version_id,
                &opened,
                index,
                &fragments[index],
                Some(language),
                None,
                false,
                None,
            )?;
            landed += 1;
        }
        Ok(landed)
    }


    /// Land ONE page of a submission package (format 2, line
    /// SR3-a manifest refactor) into an existing canonical
    /// version's language group: the per-page counterpart of
    /// [`Store::land_fragment_pages_into_version`]. The bytes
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
        let hash = self.file_put(&single)?;
        let text_fp = crate::store::page_text_fp(&single);
        let loose_fp = crate::store::page_loose_fp(&single);
        let xml = package.get_text(&slide.part)?;
        let plan = ModuleImportPagePlan {
            index: 0,
            fingerprint: fingerprint.to_string(),
            title: crate::text::slide_title(&xml),
            description: crate::text::slide_desc(&xml),
            language: language.to_string(),
            language_explicit: true,
            notes_text: notes_text.to_string(),
            known_page_id: None,
        };
        let opened = ModuleImportOpened {
            pages: vec![plan],
            deck_hash: String::new(),
            known_pages: 0,
            sections: None,
            plan: Vec::new(),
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

    /// Assemble a format-2 submission package (line SR3-a
    /// manifest refactor): the ONE packaging sequence every
    /// submitting surface runs — the desktop client's
    /// `build_submission_package` and the CLI's namesake both
    /// resolve their entries their own way (preview pins on
    /// the client, build-time resolution in the CLI) and hand
    /// the resolutions here, as (entry, resolved version)
    /// pairs in commit order. Callers have already checked
    /// each version against its entry (rendition match,
    /// status normal — only a formally published version may
    /// travel).
    ///
    /// The translation into canonical vocabulary happens
    /// here, once: a unit becomes a module; legacy versions
    /// sharing (unit, number) bundle into ONE canonical
    /// version — the multi-language bundle the legacy model
    /// spread over one rendition per language — whose id is
    /// its first member's (in resolution order); each member
    /// contributes its pages, split out of its fragment with
    /// the import machinery, to its language's group (the
    /// version's own language stamp when it carries one, else
    /// its rendition's — the standing stamp rule), pages of a
    /// later member in the same language appending after the
    /// earlier member's, exactly as the pre-refactor landing
    /// landed them in sequence. Each page is declared by
    /// fingerprint + content hash with its effective notes
    /// (the version's script wins over the package-embedded
    /// notes), and its single-page package bytes ride in the
    /// returned file list, keyed by content hash. Entries keep
    /// commit order and carry the canonical policy shape.
    pub fn build_canon_submission_package(
        &self,
        index_name: &str,
        message: &str,
        resolutions: &[(IndexEntry, VersionRec)],
    ) -> Result<
        (
            crate::store::CanonSubmissionManifest,
            Vec<(String, Vec<u8>)>,
        ),
        String,
    > {
        let mut modules: Vec<crate::store::CanonSubmissionModule> = Vec::new();
        let mut versions: Vec<crate::store::CanonSubmissionVersion> = Vec::new();
        let mut entries: Vec<crate::store::CanonSubmissionEntry> = Vec::new();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut file_seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut bundle_pos: std::collections::HashMap<(String, String), usize> =
            std::collections::HashMap::new();
        let mut contributed: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for (entry, version) in resolutions {
            let rendition = self.get_rendition(&version.rendition_id)?;
            let unit_id = entry.unit_id.0.clone();
            if !modules.iter().any(|m| m.id == unit_id) {
                let u = self.get_unit(&unit_id)?;
                modules.push(crate::store::CanonSubmissionModule {
                    id: u.id.clone(),
                    name: u.name.clone(),
                    description: u.description.clone(),
                });
            }
            let language = if !version.lang.is_empty() {
                version.lang.clone()
            } else {
                rendition.lang.clone()
            }
            .trim()
            .to_ascii_lowercase();
            let key = (unit_id.clone(), version.semver.clone());
            let pos = match bundle_pos.get(&key) {
                Some(&p) => p,
                None => {
                    versions.push(crate::store::CanonSubmissionVersion {
                        id: version.id.clone(),
                        module_id: unit_id.clone(),
                        number: version.semver.clone(),
                        created_ms: version.created_ms,
                        groups: Vec::new(),
                    });
                    let p = versions.len() - 1;
                    bundle_pos.insert(key, p);
                    p
                }
            };
            if contributed.insert(version.id.clone()) {
                let bytes = self.version_fragment_bytes(version)?;
                let package = Package::load(&bytes)?;
                let slide_refs = pptx::slides(&package)?;
                if slide_refs.is_empty() {
                    return Err("投稿包版本片段没有任何页面".into());
                }
                let singles = pptx::split(&package)?;
                if singles.len() != slide_refs.len() {
                    return Err("拆分页数与幻灯片数不符".into());
                }
                let report = pptx::verify_from_singles(&package, &singles)?;
                if !report.ok {
                    return Err(format!(
                        "投稿包版本片段完整性校验失败：{}",
                        report.structural_errors.join("; ")
                    ));
                }
                let bundle = &mut versions[pos];
                bundle.created_ms = bundle.created_ms.min(version.created_ms);
                let gpos = match bundle.groups.iter().position(|g| g.language == language) {
                    Some(p) => p,
                    None => {
                        bundle.groups.push(crate::store::CanonSubmissionGroup {
                            language: language.clone(),
                            pages: Vec::new(),
                        });
                        bundle.groups.len() - 1
                    }
                };
                for (i, slide) in slide_refs.iter().enumerate() {
                    let single = singles[i].to_bytes()?;
                    let mut h = Sha256::new();
                    h.update(&single);
                    let content_hash = format!("{:x}", h.finalize());
                    let notes_text = match version.scripts.get(i) {
                        Some(script) => script.clone(),
                        None => crate::text::notes_text(&package, &slide.part),
                    };
                    if file_seen.insert(content_hash.clone()) {
                        files.push((content_hash.clone(), single));
                    }
                    bundle.groups[gpos].pages.push(crate::store::CanonSubmissionPage {
                        fingerprint: slide.fingerprint.clone(),
                        content_hash,
                        notes_text,
                    });
                }
            }
            let policy_json = match &entry.policy {
                EntryPolicy::FollowLatest => "{\"mode\":\"latest\"}".to_string(),
                EntryPolicy::Locked { .. } => "{\"mode\":\"locked\"}".to_string(),
            };
            entries.push(crate::store::CanonSubmissionEntry {
                entry: crate::module_model::ModuleIndexEntry {
                    version_id: versions[pos].id.clone(),
                    language: language.clone(),
                    policy_json,
                    entry_json: "{}".to_string(),
                },
            });
        }
        let manifest = crate::store::CanonSubmissionManifest {
            format: 2,
            index_name: index_name.to_string(),
            commit: crate::store::CanonSubmissionCommit {
                branch: "main".to_string(),
                message: message.to_string(),
                entries,
            },
            modules,
            versions,
        };
        Ok((manifest, files))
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
    /// The host is a fresh module with a fresh draft, created
    /// in the same transaction as the landing: module, draft,
    /// entities and references commit or roll back together,
    /// so a failed paste leaves no half-built module behind
    /// (the import commit's whole-order discipline, not the
    /// legacy paste's per-page compensation).
    ///
    /// Every page lands in ONE language group of the draft:
    /// the language the paste channel names for the fragment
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
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("zh")
            .to_string();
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
            let hash = self.file_put(&fragment)?;
            let text_fp = crate::store::page_text_fp(&fragment);
            let loose_fp = crate::store::page_loose_fp(&fragment);
            fragments.push((hash, text_fp, loose_fp));
        }
        let opened = ModuleImportOpened {
            pages: plans,
            deck_hash: String::new(),
            known_pages: 0,
            sections: None,
            plan: Vec::new(),
        };
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let module = if group_id.trim().is_empty() {
            crate::module_model::create_module(&tx, name, "")
        } else {
            crate::module_model::create_module_in_group(&tx, name, "", group_id, "")
        }
        .map_err(|e| e.to_string())?;
        let version = crate::module_model::create_version(
            &tx,
            &module.id,
            crate::module_model::VersionKind::Draft,
            None,
        )
        .map_err(|e| e.to_string())?;
        for index in 0..opened.pages.len() {
            land_one_page_tx(
                &tx,
                &version.id,
                &opened,
                index,
                &fragments[index],
                Some(&language),
                None,
                false,
                Some("manual"),
            )?;
        }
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
    /// port design §1.3, commit phase): create the fresh draft
    /// and land every page in ONE transaction, so a failure
    /// anywhere rolls the whole import back (no compensated
    /// half-draft, unlike the per-page appends this replaces).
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
    /// already exists, a block becomes a DRAFT of it): one
    /// fresh draft per block, every block in ONE transaction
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
        if self.get_module_record(module_id)?.is_none() {
            return Err("模块不存在".to_string());
        }
        validate_import_plan(opened, plan)?;
        let fragments = self.prepare_commit_fragments(opened, bytes)?;
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut landed = Vec::with_capacity(plan.len());
        for block in plan {
            let version = crate::module_model::create_version(
                &tx,
                module_id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .map_err(|e| e.to_string())?;
            let (count, _first_language) = land_pages_tx(
                &tx,
                &version.id,
                opened,
                &block.pages,
                &fragments,
                block.lang.as_deref(),
            )?;
            landed.push((version, count));
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(landed)
    }

    /// Commit an opened import as NEW modules, one per plan
    /// block (design §3.2's module-creation path: a block
    /// becomes a module -- named after the block, an unnamed
    /// block after the file stem -- holding one fresh draft
    /// with the block's pages). One transaction for the whole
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
        )>,
        String,
    > {
        validate_import_plan(opened, plan)?;
        let fragments = self.prepare_commit_fragments(opened, bytes)?;
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut landed = Vec::with_capacity(plan.len());
        for block in plan {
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
                crate::module_model::create_module_in_group(&tx, name, "", group_id, folder_id)
            }
            .map_err(|e| e.to_string())?;
            let version = crate::module_model::create_version(
                &tx,
                &module.id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .map_err(|e| e.to_string())?;
            let (count, first_language) = land_pages_tx(
                &tx,
                &version.id,
                opened,
                &block.pages,
                &fragments,
                block.lang.as_deref(),
            )?;
            // A validated plan block is never empty, so a
            // landing language always exists; the fallback is
            // defensive only.
            let language = first_language.unwrap_or_else(|| "zh".to_string());
            landed.push((module, version, count, language));
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(landed)
    }

    /// The completion step of a new-modules import (design
    /// §5.2): build the auto-index over the blocks the commit
    /// just landed — one follow-latest entry per block, in
    /// plan order, anchored on each block's fresh draft.
    ///
    /// This deliberately runs OUTSIDE and AFTER the commit
    /// transaction, and its failure never rolls the import
    /// back: the index is a derived organizational artifact of
    /// the import, not part of the imported content — the
    /// commit's atomic unit is the content itself (modules,
    /// drafts, entities, references), and an index-side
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
    /// already has an organization for the content, and an
    /// index anchored on that module's latest would present
    /// the module's formal versions rather than the drafts
    /// just imported (design §5.2's stated divergence).
    pub fn build_import_auto_index(
        &mut self,
        landed: &[(
            crate::module_model::Module,
            crate::module_model::ModuleVersion,
            usize,
            String,
        )],
        filename: &str,
        stem: &str,
        author: &str,
        group_id: &str,
        index_folder_id: &str,
    ) -> ImportAutoIndexOutcome {
        let blocks: Vec<crate::module_model::ImportAutoIndexBlock> = landed
            .iter()
            .map(|(module, version, _count, language)| {
                crate::module_model::ImportAutoIndexBlock {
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
    /// placeholder draft per plan block; no auto-index is ever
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
        let package = Package::load(bytes)?;
        let slide_refs = pptx::slides(&package)?;
        if slide_refs.len() != opened.pages.len() {
            return Err("提交的页面数与打开时不一致".to_string());
        }
        for (slide, page) in slide_refs.iter().zip(&opened.pages) {
            if slide.fingerprint != page.fingerprint {
                return Err("提交的页面指纹与打开时不一致".to_string());
            }
        }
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
            let sequence = opened
                .pages
                .iter()
                .zip(&facts)
                .map(|(page, (block, language))| {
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
        let plan_json =
            serde_json::to_string(&plan).map_err(|e| format!("导入计划序列化失败：{e}"))?;
        let opened_json =
            serde_json::to_string(opened).map_err(|e| format!("导入打开状态序列化失败：{e}"))?;
        // Placeholders + record, one transaction (design V2
        // §4.2): a crash inside leaves neither behind, so a
        // retry can never double-create the placeholders.
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut blocks: Vec<crate::module_model::ModulePendingImportBlock> = Vec::new();
        let mut pages: Vec<crate::module_model::ModulePendingImportPage> = Vec::new();
        for (ordinal, block) in plan.iter().enumerate() {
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
            deck_hash: opened.deck_hash.clone(),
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
        let deck_bytes = match self.file_get(&rec.deck_hash) {
            Ok(bytes) => bytes,
            Err(error) => {
                return self.lazy_fail_page(&rec, &target, &error, author);
            }
        };
        let fragment = match self.lazy_page_fragment(&deck_bytes, &target) {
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
        let opened: ModuleImportOpened = serde_json::from_str(&rec.opened_json)
            .map_err(|e| format!("导入打开状态无效：{e}"))?;
        let plan: Vec<ImportBlockSpec> = serde_json::from_str(&rec.plan_json)
            .map_err(|e| format!("导入计划无效：{e}"))?;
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
            &opened,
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

    /// Build one page's fragment from the deck bytes (the
    /// split side of the per-page gate): `split_one` isolates
    /// the slide, and the fragment is admitted only if it is
    /// a one-slide package whose slide fingerprint is exactly
    /// the one the open recorded for this position. The
    /// fragment bytes are stored content-addressed BEFORE the
    /// landing transaction (idempotent; a rolled-back landing
    /// leaves only a blob for the file GC — design V2 §4.5).
    fn lazy_page_fragment(
        &mut self,
        deck_bytes: &[u8],
        target: &crate::module_model::ModulePendingImportPage,
    ) -> Result<LazyFragment, String> {
        let package = Package::load(deck_bytes)?;
        let single = pptx::split_one(&package, target.slide_index as usize)?;
        let singles = pptx::slides(&single)?;
        if singles.len() != 1 || singles[0].fingerprint != target.fingerprint {
            return Ok(LazyFragment::GateFailed);
        }
        let fragment_bytes = single.to_bytes()?;
        let hash = self.file_put(&fragment_bytes)?;
        let text_fp = crate::store::page_text_fp(&fragment_bytes);
        let loose_fp = crate::store::page_loose_fp(&fragment_bytes);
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

    /// The completion jump (design V2 §4.3): when no page is
    /// outstanding, a new-modules import builds its auto-index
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
        if rec.index_id.is_empty() && rec.index_failure_id.is_empty() {
            // No outcome recorded yet: run the build (the
            // into-existing-module carrier never builds).
            if rec.target_module_id.is_empty() {
                let mut landed = Vec::with_capacity(rec.blocks.len());
                for (ordinal, block) in rec.blocks.iter().enumerate() {
                    let count = rec
                        .pages
                        .iter()
                        .filter(|p| {
                            p.block_ordinal == ordinal as i64 && p.state == "landed"
                        })
                        .count();
                    if count == 0 {
                        continue;
                    }
                    let module = crate::module_model::get_module(&self.conn, &block.module_id)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "模块不存在".to_string())?;
                    let version =
                        crate::module_model::get_version(&self.conn, &block.version_id)
                            .map_err(|e| e.to_string())?
                            .ok_or_else(|| "版本不存在".to_string())?;
                    let language = block
                        .first_language
                        .clone()
                        .unwrap_or_else(|| "zh".to_string());
                    landed.push((module, version, count, language));
                }
                if !landed.is_empty() {
                    let built = self.build_import_auto_index(
                        &landed,
                        &rec.filename,
                        &rec.stem,
                        author,
                        &rec.group_id,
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
        let mut facts = Vec::with_capacity(opened.pages.len());
        for page in &opened.pages {
            let (block, block_lang) = plan
                .iter()
                .enumerate()
                .find(|(_, spec)| spec.pages.contains(&page.index))
                .map(|(ordinal, spec)| (ordinal, spec.lang.clone()))
                .unwrap_or((0, None));
            let language = if let Some(language) = block_lang {
                language
            } else if page.language_explicit {
                page.language.clone()
            } else if let Some(page_id) = &page.known_page_id {
                let existing =
                    crate::module_model::reference_group_languages(&self.conn, page_id)
                        .map_err(|e| e.to_string())?;
                recheck_landing_language(&page.language, &existing)
            } else {
                page.language.clone()
            };
            facts.push((block, language));
        }
        Ok(facts)
    }

    /// Import stage 1 — "open" the deck (staged import, user
    /// ruling 2026-11-25): like opening the file in DeckCraft, the
    /// deck becomes visible page by page before any grouping
    /// happens. The source package is loaded ONCE and split ONCE;
    /// the §3.1 split–reassemble check runs over those very
    /// fragments (`verify_from_singles`, analysis point S6a —
    /// never a second split); every page is registered as a page
    /// entity and wrapped in its own one-page content unit in the
    /// target folder, in deck order; the section list is read
    /// from the same loaded package (it lives in
    /// presentation.xml, so no second pass exists). Nothing is
    /// committed before the §3.1 check passes, exactly as the
    /// one-shot import behaved.
    ///
    /// Fingerprint dedup runs ahead of the split: page identity
    /// derives from the slide fingerprint, which the slide listing
    /// alone provides, so a deck whose every page is already a
    /// registered entity skips the split entirely (its singles
    /// are the entities' stored packages — an optimization only:
    /// if the §3.1 check over those foreign fragments errors or
    /// fails, this deck's own split runs and decides); in a mixed
    /// deck the split still runs once and `register_page` leaves
    /// already-known pages' bytes unstored.
    ///
    /// `blocks` is a plan hint only: a page whose final block is
    /// a one-page block gets that block's name / form / lang on
    /// its wrapper right away. Grouping itself is `import_group`.
    /// `author` is the display name recorded as maintainer and
    /// version author (the requesting user over HTTP, the local
    /// library's seeded owner in-process).
    /// An already-landed one-page wrapper for `page_id` in the
    /// same home (folder + group + rendition shape + version
    /// 1.0.0), if one exists — the residue of an earlier
    /// interrupted `import_open` of the same deck, or of a
    /// completed open whose grouping never ran. Re-importing
    /// adopts it instead of minting a duplicate wrapper
    /// (audit N4).
    fn find_page_wrapper(
        &self,
        folder_id: Option<&str>,
        group_id: &str,
        name: &str,
        form: &str,
        lang: &str,
        page_id: &str,
    ) -> Option<(String, String, String, String)> {
        let units = self.list_units(None).ok()?;
        for u in units {
            if u.folder_id.as_deref() != folder_id || u.group_id != group_id || u.name != name {
                continue;
            }
            let Ok(rends) = self.list_renditions(&u.id) else {
                continue;
            };
            for r in rends {
                if r.form != form || r.lang != lang {
                    continue;
                }
                let Ok(vers) = self.list_versions(&r.id) else {
                    continue;
                };
                for v in vers {
                    if v.semver == "1.0.0" && v.pages.len() == 1 && v.pages[0].id == page_id {
                        return Some((u.id.clone(), r.id.clone(), v.id.clone(), v.semver.clone()));
                    }
                }
            }
        }
        None
    }

    /// A wrapper unit in the given home whose matching rendition
    /// carries NO version at all — the residue of an open that
    /// died between creating the unit and inserting the version
    /// (the N8 failure at `lazy_open` left exactly one per
    /// affected library, for its first not-yet-known page). It
    /// can be told apart from another flow's interrupted wrapper
    /// only by home + name + rendition shape — exactly the
    /// identity `find_page_wrapper` keys on, minus the version.
    /// Returns (unit_id, rendition_id).
    fn find_versionless_wrapper(
        &self,
        folder_id: Option<&str>,
        group_id: &str,
        name: &str,
        form: &str,
        lang: &str,
    ) -> Option<(String, String)> {
        let units = self.list_units(None).ok()?;
        for u in units {
            if u.folder_id.as_deref() != folder_id || u.group_id != group_id || u.name != name {
                continue;
            }
            let Ok(rends) = self.list_renditions(&u.id) else {
                continue;
            };
            for r in rends {
                if r.form != form || r.lang != lang {
                    continue;
                }
                match self.list_versions(&r.id) {
                    Ok(vers) if vers.is_empty() => {
                        return Some((u.id.clone(), r.id.clone()));
                    }
                    _ => continue,
                }
            }
        }
        None
    }

    /// A block unit in the given home whose 1.0.0 version's
    /// page-reference sequence is exactly `page_ids`, if one
    /// exists — the block an earlier `import_group` call with
    /// the same plan already created (audit N4 idempotency).
    fn find_block_unit(
        &self,
        folder_id: Option<&str>,
        group_id: &str,
        name: Option<&str>,
        form: &str,
        lang: &str,
        page_ids: &[String],
    ) -> Option<(String, String, String, String, i64)> {
        let units = self.list_units(None).ok()?;
        for u in units {
            if u.folder_id.as_deref() != folder_id || u.group_id != group_id {
                continue;
            }
            if let Some(n) = name {
                if u.name != n {
                    continue;
                }
            }
            let Ok(rends) = self.list_renditions(&u.id) else {
                continue;
            };
            for r in rends {
                if r.form != form || r.lang != lang {
                    continue;
                }
                let Ok(vers) = self.list_versions(&r.id) else {
                    continue;
                };
                for v in vers {
                    if v.semver == "1.0.0"
                        && v.pages.len() == page_ids.len()
                        && v.pages.iter().zip(page_ids).all(|(p, id)| &p.id == id)
                    {
                        return Some((
                            u.id.clone(),
                            r.id.clone(),
                            v.id.clone(),
                            v.semver.clone(),
                            v.page_count,
                        ));
                    }
                }
            }
        }
        None
    }

    /// Import language auto-detection (user ruling
    /// 2026-12-02): the language a page's text earns it at
    /// import, or None to keep the standing resolution.
    /// Every gate must pass:
    /// - the page is NEW to the library — a fingerprint-known
    ///   page's existing marks are never re-decided by an
    ///   import (the ruling's stock boundary; the known-page
    ///   re-check of the 2026-12-03 ruling lives in
    ///   `recheck_lang_for`, gated on the page still standing
    ///   at the default);
    /// - no explicit language governs the page — a plan
    ///   spec's language or the deck's 导入为{语言} choice;
    ///   a human choice always outranks the detector;
    /// - detection is confident (langdetect's conservative
    ///   thresholds — a text-less or genuinely mixed page
    ///   earns nothing and keeps the default);
    /// - the verdict is not Chinese (the standing default;
    ///   marking it would be noise) and IS on the configured
    ///   content-language list — the marking caliber's own
    ///   rule (`set_rendition_language` /
    ///   `move_pages_to_language` refuse unlisted targets),
    ///   so an unlisted verdict (Korean under the default
    ///   [中文，英语，日语] list) leaves the default in place
    ///   until the language joins the list; this gate is the
    ///   one place that decision would change.
    fn auto_lang_for(&self, text: &str, fresh: bool, explicit: bool) -> Option<String> {
        if !fresh || explicit {
            return None;
        }
        let code = crate::langdetect::detect_page_language(text)?;
        if code == "zh" {
            return None;
        }
        if !self.configured_lang_codes().iter().any(|c| c == code) {
            return None;
        }
        Some(code.to_string())
    }

    /// Import language re-detection for a page the library
    /// ALREADY holds (user ruling 2026-12-03, extending the
    /// 2026-12-02 fresh-only gate above): re-importing runs
    /// detection over known pages too, but the only change
    /// it may make is an UPGRADE — the page's standing
    /// language is still the default (Chinese) and detection
    /// now confidently names a configured foreign language.
    /// Every other gate matches `auto_lang_for`'s: an
    /// explicit language outranks the detector, an
    /// unconfident or Chinese verdict earns nothing, and an
    /// unlisted verdict (Korean under the default list)
    /// leaves the default in place. The extra gate is the
    /// standing one: a page carrying ANY non-default mark —
    /// detected on an earlier import, or set by hand — is
    /// never re-decided by an import.
    fn recheck_lang_for(&self, text: &str, page_id: &str, explicit: bool) -> Option<String> {
        if explicit {
            return None;
        }
        let code = crate::langdetect::detect_page_language(text)?;
        if code == "zh" {
            return None;
        }
        if !self.configured_lang_codes().iter().any(|c| c == code) {
            return None;
        }
        if self.page_has_nondefault_lang(page_id) {
            return None;
        }
        Some(code.to_string())
    }

    /// Whether the page entity already carries a language
    /// mark beyond the standing default: some version whose
    /// page sequence contains it resolves to a non-Chinese
    /// language (the version's own stamp, or its rendition's
    /// birth language behind an empty stamp — the same
    /// resolution every language read makes). The data
    /// model keeps NO provenance for a version's language —
    /// a detection-born mark, a marking-menu relabel and
    /// the never-marked default are one column — so
    /// "carries a mark" can only be read as "stands
    /// somewhere non-default"; a page standing only at
    /// Chinese reads as unmarked whether a hand put it
    /// there or the default did (the disclosed edge of the
    /// 2026-12-03 ruling). Deliberately conservative: an
    /// unreadable row protects the standing marks (reads
    /// as marked) rather than opening the gate.
    fn page_has_nondefault_lang(&self, page_id: &str) -> bool {
        let like = format!("%{page_id}%");
        let rows: Vec<(String, String, String)> = {
            let mut stmt = match self.conn.prepare(
                "SELECT v.lang, r.lang, v.pages_json FROM versions v \
                 JOIN renditions r ON r.id = v.rendition_id \
                 WHERE v.pages_json LIKE ?1",
            ) {
                Ok(s) => s,
                Err(_) => return true,
            };
            let mapped = match stmt.query_map(rusqlite::params![like], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            }) {
                Ok(m) => m,
                Err(_) => return true,
            };
            let mut out = Vec::new();
            for row in mapped {
                match row {
                    Ok(t) => out.push(t),
                    Err(_) => return true,
                }
            }
            out
        };
        for (vlang, rlang, pages_json) in rows {
            let member = serde_json::from_str::<Vec<crate::store::PageInfo>>(&pages_json)
                .map(|pages| pages.iter().any(|p| p.id == page_id))
                .unwrap_or(false);
            if !member {
                continue;
            }
            let effective = if vlang.is_empty() { rlang } else { vlang };
            if effective != "zh" {
                return true;
            }
        }
        false
    }

    // The standing-home resolution that used to live
    // here as a private method is now the public
    // `Store::resolve_page_home` in store_units.rs (whole-
    // language-switch line A, user ruling 2026-12-03): one
    // implementation, the import call sites below call it
    // unchanged.

    /// The language a pending page's own wrapper version
    /// already stands at, when it is a configured
    /// non-default language: an earlier open landed the
    /// page there (an upgrade whose record write never
    /// landed, an audit-N4 adoption healing), so the fold
    /// groups the page with the line it already lives on
    /// instead of dragging it back to the default. This is
    /// a landing read only — NOT a mark this import
    /// applies, and the completion count (`lazy_lang_marks`)
    /// never reads it.
    fn wrapper_standing_lang(&self, version_id: &str) -> Option<String> {
        let ver = self.get_version(version_id).ok()?;
        let lang = if ver.lang.is_empty() {
            self.get_rendition(&ver.rendition_id).ok()?.lang
        } else {
            ver.lang
        };
        if lang.is_empty() || lang == "zh" {
            return None;
        }
        if !self.configured_lang_codes().iter().any(|c| c == &lang) {
            return None;
        }
        Some(lang)
    }

    /// Partition one block spec's pages by landing language
    /// (import auto-detection): each page's key is its
    /// OpenedPage auto-mark when it carries one, else the
    /// spec's base language. Groups keep first-appearance
    /// (deck) order, pages keep deck order inside a group.
    /// A single group means the block lands exactly as it
    /// did before detection existed, on that group's
    /// language — a uniformly detected deck's block is built
    /// by the standing code path with its language swapped.
    fn spec_lang_groups(
        &self,
        opened: &ImportOpened,
        spec: &ImportBlockSpec,
        base_lang: &str,
    ) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for &i in &spec.pages {
            let key = opened
                .pages
                .get(i)
                .and_then(|p| p.detected_lang.clone())
                .unwrap_or_else(|| base_lang.to_string());
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, pages)) => pages.push(i),
                None => groups.push((key, vec![i])),
            }
        }
        groups
    }

    /// A block already living in ONE named unit: its 1.0.0
    /// version's page-reference sequence is exactly
    /// `page_ids`, under the unit's (form, lang) rendition —
    /// `find_block_unit` scoped to a unit the caller already
    /// named. Returns (rendition_id, version_id, semver,
    /// page_count).
    fn find_block_in_unit(
        &self,
        unit_id: &str,
        form: &str,
        lang: &str,
        page_ids: &[String],
    ) -> Option<(String, String, String, i64)> {
        let rends = self.list_renditions(unit_id).ok()?;
        for r in rends {
            if r.form != form || r.lang != lang {
                continue;
            }
            let vers = self.list_versions(&r.id).ok()?;
            for v in vers {
                if v.semver == "1.0.0"
                    && v.pages.len() == page_ids.len()
                    && v.pages.iter().zip(page_ids).all(|(p, id)| &p.id == id)
                {
                    return Some((r.id.clone(), v.id.clone(), v.semver.clone(), v.page_count));
                }
            }
        }
        None
    }

    /// Build (or adopt) a block whose pages split across
    /// languages: ONE unit, one rendition line per language
    /// group, each line's 1.0.0 version holding exactly its
    /// group's pages in deck order — the import-time form of
    /// the subset language split (#31's
    /// `move_pages_to_language` lands pages the same way:
    /// one block, one line per language; here every line is
    /// born published, like every import block). Each group's
    /// fragment is assembled once from its pages' stored
    /// single-page packages. Returns the created unit's id
    /// (None when adopted — the caller's rollback list only
    /// ever holds units THIS call created) and one
    /// ImportedUnit per group.
    ///
    /// Adoption: a unit already holding EVERY group (an
    /// earlier call with the same plan) is adopted whole —
    /// the first group locates the unit, the rest are
    /// verified under it. A unit holding only SOME groups is
    /// not adopted: that state is unreachable outside a
    /// crash between this call's own unit creation and its
    /// caller's commit, and completing it silently would
    /// guess at a half-built block; a fresh unit is built
    /// instead, the same posture `find_block_unit`'s
    /// exact-sequence match takes toward near-misses.
    /// A build failing midway removes the unit it created
    /// (the fold path's per-block rollback discipline).
    fn build_multi_lang_block(
        &self,
        opened: &ImportOpened,
        spec: &ImportBlockSpec,
        groups: &[(String, Vec<usize>)],
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
        form: &str,
    ) -> Result<(Option<String>, Vec<ImportedUnit>), String> {
        let group_ids: Vec<Vec<String>> = groups
            .iter()
            .map(|(_, pages)| {
                pages
                    .iter()
                    .map(|i| opened.pages[*i].page_id.clone())
                    .collect()
            })
            .collect();
        if let Some((uid, _, _, _, _)) = self.find_block_unit(
            folder_id,
            group_id,
            Some(&spec.name),
            form,
            &groups[0].0,
            &group_ids[0],
        ) {
            let mut units = Vec::with_capacity(groups.len());
            let mut whole = true;
            for (gi, (glang, _)) in groups.iter().enumerate() {
                match self.find_block_in_unit(&uid, form, glang, &group_ids[gi]) {
                    Some((rid, vid, semver, count)) => units.push(ImportedUnit {
                        unit_id: uid.clone(),
                        rendition_id: rid,
                        version_id: vid,
                        semver,
                        pages: count,
                    }),
                    None => {
                        whole = false;
                        break;
                    }
                }
            }
            if whole {
                return Ok((None, units));
            }
        }
        let unit = self.create_unit(&spec.name, folder_id, group_id, author, &groups[0].0, "")?;
        let made = unit.id.clone();
        let built = (|| -> Result<Vec<ImportedUnit>, String> {
            let mut units = Vec::with_capacity(groups.len());
            for (glang, gpages) in groups {
                let frag_pkgs: Vec<Package> = gpages
                    .iter()
                    .map(|i| {
                        let rec = self
                            .get_page(&opened.pages[*i].page_id)?
                            .ok_or_else(|| "页实体不存在".to_string())?;
                        let bytes = self.file_get(&rec.hash)?;
                        Package::load(&bytes).map_err(|e| e.to_string())
                    })
                    .collect::<Result<_, String>>()?;
                let frag = crate::assemble::assemble(&frag_pkgs)?;
                let frag_bytes = frag.to_bytes()?;
                let rend = self.get_or_create_rendition(&unit.id, form, glang)?;
                let infos: Vec<crate::store::PageInfo> = gpages
                    .iter()
                    .map(|i| {
                        let p = &opened.pages[*i];
                        crate::store::PageInfo {
                            id: p.page_id.clone(),
                            fp: p.fp.clone(),
                            title: p.title.clone(),
                            desc: p.desc.clone(),
                        }
                    })
                    .collect();
                let texts: Vec<String> =
                    gpages.iter().map(|i| opened.pages[*i].text.clone()).collect();
                let scripts: Vec<String> =
                    gpages.iter().map(|i| opened.pages[*i].script.clone()).collect();
                let ver = self.insert_version_from_pages(
                    &rend.id,
                    SemVer::new(1, 0, 0),
                    unit.current_revision,
                    author,
                    "导入",
                    "normal",
                    &infos,
                    &texts,
                    &scripts,
                    Some(&frag_bytes),
                )?;
                units.push(ImportedUnit {
                    unit_id: unit.id.clone(),
                    rendition_id: rend.id,
                    version_id: ver.id,
                    semver: ver.semver,
                    pages: ver.page_count,
                });
            }
            Ok(units)
        })();
        match built {
            Ok(units) => Ok((Some(made), units)),
            Err(e) => {
                let _ = self.delete_unit_permanent(&made);
                Err(e)
            }
        }
    }

    pub fn import_open(
        &self,
        filename: &str,
        bytes: &[u8],
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
        blocks: Option<&[ImportBlockSpec]>,
        deck_lang: Option<&str>,
        per_page: bool,
    ) -> Result<ImportOpened, String> {
        let pkg = Package::load(bytes)?;
        let slide_refs = pptx::slides(&pkg)?;
        // Per-page title / searchable text / speaker script, read
        // from the source package in this same pass — the same
        // extractions `insert_version_with_scripts` performs per
        // fragment, done here once per slide.
        let mut titles = Vec::with_capacity(slide_refs.len());
        let mut descs = Vec::with_capacity(slide_refs.len());
        let mut texts = Vec::with_capacity(slide_refs.len());
        let mut scripts = Vec::with_capacity(slide_refs.len());
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            titles.push(crate::text::slide_title(&xml));
            descs.push(crate::text::slide_desc(&xml));
            texts.push(crate::text::slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        let sections = pptx::deck_sections(&pkg)?;
        let stem = filename
            .rsplit('/')
            .next()
            .unwrap_or("未命名")
            .trim_end_matches(".pptx")
            .trim_end_matches(".PPTX")
            .to_string();
        // Fingerprint pre-check: which pages already exist as
        // entities. Identity derives from the fingerprint, so the
        // slide listing answers this before any split happens.
        let mut known: Vec<Option<crate::store::PageRec>> =
            Vec::with_capacity(slide_refs.len());
        for s in &slide_refs {
            let id = crate::store::page_id_for_fp(&s.fingerprint);
            known.push(self.get_page(&id)?);
        }
        // Whole-deck duplicate detection (fingerprint dedup
        // phase 1, design §4): the slide listing already
        // carries every page's fingerprint, so the deck's
        // sequence fingerprint is known before any split.
        // Informational on this staged path — the result
        // reports the hit and the import proceeds regardless;
        // the interactive gate lives on the lazy path.
        let deck_fps: Vec<String> =
            slide_refs.iter().map(|s| s.fingerprint.clone()).collect();
        let duplicate = self
            .find_indexes_by_seq_fp(&crate::store::seq_fp_of_fps(&deck_fps))
            .ok()
            .and_then(|mut m| if m.is_empty() { None } else { Some(m.remove(0)) });
        let all_known = !known.is_empty() && known.iter().all(|k| k.is_some());
        let mut from_entities = false;
        let mut singles: Vec<Package> = if all_known {
            // The whole deck was imported before: skip the
            // split; the entities' stored packages are the
            // singles. Any read failure falls back to the one
            // split rather than failing the import.
            let mut loaded = Vec::with_capacity(known.len());
            let mut complete = true;
            for rec in known.iter().flatten() {
                match self
                    .file_get(&rec.hash)
                    .and_then(|b| Package::load(&b).map_err(|e| e.to_string()))
                {
                    Ok(p) => loaded.push(p),
                    Err(_) => {
                        complete = false;
                        break;
                    }
                }
            }
            if complete && loaded.len() == slide_refs.len() {
                from_entities = true;
                loaded
            } else {
                pptx::split(&pkg)?
            }
        } else {
            pptx::split(&pkg)?
        };
        if singles.len() != slide_refs.len() {
            return Err(
                "拆分校验未通过，整批导入已回滚: 拆分页数与幻灯片数不符".to_string(),
            );
        }
        // The §3.1 gate, fed with THE fragments split above. The
        // entity fast path is only an optimization: fragments
        // registered from other decks can disagree on shared
        // bookkeeping parts when reassembled together, so any
        // doubt (an error, or a not-ok verdict) falls back to
        // this deck's own split and lets IT decide.
        let mut report = pptx::verify_from_singles(&pkg, &singles);
        if from_entities && !matches!(&report, Ok(r) if r.ok) {
            singles = pptx::split(&pkg)?;
            report = pptx::verify_from_singles(&pkg, &singles);
        }
        let report = report?;
        if !report.ok {
            return Err(format!(
                "拆分校验未通过，整批导入已回滚: {}",
                report.structural_errors.join("; ")
            ));
        }
        // The sectionless naming rule the one-shot import used:
        // the slide's title text, or `第N页` when it carries none.
        let slide_name = |i: usize| -> String {
            let t = &titles[i];
            if t.is_empty() || t == "(无标题)" {
                format!("第{}页", i + 1)
            } else {
                t.clone()
            }
        };
        // The page loop runs as one attempt (audit N4): a
        // failure midway rolls back the wrappers THIS call
        // created, so a retry starts from the pre-import state
        // instead of duplicating every page already landed.
        // Wrappers adopted from an earlier open are not rolled
        // back — they were not created here, and the retry will
        // adopt them again.
        let mut created_units: Vec<String> = Vec::new();
        let mut attempt = || -> Result<Vec<OpenedPage>, String> {
            let mut pages = Vec::with_capacity(slide_refs.len());
            // Versions born earlier in THIS open: a twin
            // slide's home resolution must not name the
            // wrapper its earlier twin just landed (see
            // `resolve_page_home`).
            let mut born: Vec<String> = Vec::new();
            for (i, s) in slide_refs.iter().enumerate() {
            let page_spec = blocks.and_then(|bs| bs.iter().find(|b| b.pages.contains(&i)));
            let (name, form, lang) = match page_spec {
                Some(spec) if spec.pages.len() == 1 => {
                    (spec.name.clone(), spec.form.clone(), spec.lang.clone())
                }
                _ => (slide_name(i), None, None),
            };
            let base_lang = lang.as_deref().or(deck_lang).unwrap_or("zh");
            let form = form.as_deref().unwrap_or("标准");
            // Import language auto-detection (user ruling
            // 2026-12-02): a page new to the library, under
            // no explicit language choice, takes its detected
            // language for its wrapper — and the verdict
            // rides the OpenedPage so the group stage
            // partitions by the very same mark. Detection is
            // a pure function of the text read in this pass;
            // nothing is re-parsed. A page the library
            // already holds goes through the re-check instead
            // (user ruling 2026-12-03): detection runs again,
            // but it may only upgrade a page still standing
            // at the default language.
            let page_id = crate::store::page_id_for_fp(&s.fingerprint);
            let explicit = page_spec.and_then(|s| s.lang.as_ref()).is_some()
                || deck_lang.is_some();
            let detected_lang = if known[i].is_none() {
                self.auto_lang_for(&texts[i], true, explicit)
            } else {
                self.recheck_lang_for(&texts[i], &page_id, explicit)
            };
            let lang = detected_lang.as_deref().unwrap_or(base_lang);
            // The page's standing home, resolved before this
            // open lands anything for it (import index
            // pinning, user ruling 2026-12-03): the version
            // in the block the page already lives in that
            // the auto-built index pins for this page, and
            // the second landing surface of a re-check
            // upgrade — the upgrade restamps it with the
            // same verdict, so the version the index holds
            // and the page wall never read this page at two
            // languages. A fresh page has no home; a page
            // whose containing versions are all unpublished
            // or trashed resolves to none and keeps the
            // wrapper pin. Like the adopted-wrapper restamp
            // below, a home restamp is not rolled back when
            // a later page fails the open — it is a language
            // correction on a pre-existing version, not part
            // of this import's own products.
            let home = if known[i].is_some() {
                self.resolve_page_home(&page_id, &born)
            } else {
                None
            };
            if let (Some(code), Some(h)) = (&detected_lang, &home) {
                let hv = self.get_version(&h.version_id)?;
                if hv.lang != *code {
                    self.set_version_language(&h.version_id, code)?;
                }
            }
            // Adopt a wrapper an earlier open of this deck
            // already landed for this page (audit N4). The
            // per-page plan (paste / drop gesture, user ruling
            // 2026-12-02) skips the adoption: every pasted
            // page mints its own wrapper even when an identical
            // page already sits in a same-home block — the
            // page ENTITY is still shared (register_page below
            // is content-addressed), only the block is new.
            // The lookup keys on the wrapper's language: this
            // open's effective language first (a previous
            // detecting open landed there), then the base
            // language (a wrapper an older or explicit import
            // of this deck landed keeps its own mark — the
            // stock boundary — and is adopted as it stands).
            let adopted = if per_page {
                None
            } else {
                self.find_page_wrapper(folder_id, group_id, &name, form, lang, &page_id)
                    .or_else(|| {
                        if lang != base_lang {
                            self.find_page_wrapper(
                                folder_id,
                                group_id,
                                &name,
                                form,
                                base_lang,
                                &page_id,
                            )
                        } else {
                            None
                        }
                    })
            };
            if let Some((uid, rid, vid, semver)) = adopted {
                // A re-check upgrade (user ruling 2026-12-03)
                // restamps the adopted wrapper's version: it
                // still stood at the default language, and the
                // wrapper IS this page's birth version — the
                // one surface an import may correct. A wrapper
                // adopted with no verdict keeps its own mark,
                // exactly as before.
                if let Some(code) = &detected_lang {
                    let ver = self.get_version(&vid)?;
                    if ver.lang != *code {
                        self.set_version_language(&vid, code)?;
                    }
                }
                pages.push(OpenedPage {
                    index: i,
                    page_id,
                    fp: s.fingerprint.clone(),
                    title: titles[i].clone(),
                    desc: descs[i].clone(),
                    text: texts[i].clone(),
                    script: scripts[i].clone(),
                    unit_id: uid,
                    rendition_id: rid,
                    version_id: vid,
                    semver,
                    fresh: false,
                    detected_lang: detected_lang.clone(),
                    home,
                });
                continue;
            }
            // A page that already exists as an entity reuses its
            // stored bytes verbatim (register_page returns it
            // without storing); a new page's fragment is its
            // single's bytes, so the entity's file and the
            // wrapper version's fragment are one stored file.
            let frag_bytes = match &known[i] {
                Some(rec) => self.file_get(&rec.hash)?,
                None => singles[i].to_bytes()?,
            };
            let rec =
                self.register_page(&s.fingerprint, &titles[i], &descs[i], &frag_bytes)?;
            let unit = self.create_unit(&name, folder_id, group_id, author, lang, "")?;
            created_units.push(unit.id.clone());
            let rend = self.get_or_create_rendition(&unit.id, form, lang)?;
            let info = crate::store::PageInfo {
                id: rec.id.clone(),
                fp: s.fingerprint.clone(),
                title: titles[i].clone(),
                desc: descs[i].clone(),
            };
            let ver = self.insert_version_from_pages(
                &rend.id,
                SemVer::new(1, 0, 0),
                unit.current_revision,
                author,
                "导入",
                "normal",
                &[info],
                &texts[i..i + 1],
                &scripts[i..i + 1],
                Some(&frag_bytes),
            )?;
            born.push(ver.id.clone());
            pages.push(OpenedPage {
                index: i,
                page_id: rec.id,
                fp: s.fingerprint.clone(),
                title: titles[i].clone(),
                desc: descs[i].clone(),
                text: texts[i].clone(),
                script: scripts[i].clone(),
                unit_id: unit.id,
                rendition_id: rend.id,
                version_id: ver.id,
                semver: ver.semver,
                fresh: known[i].is_none(),
                detected_lang: detected_lang.clone(),
                home,
            });
            }
            Ok(pages)
        };
        let pages = match attempt() {
            Ok(pages) => pages,
            Err(e) => {
                for uid in &created_units {
                    let _ = self.delete_unit_permanent(uid);
                }
                return Err(e);
            }
        };
        Ok(ImportOpened {
            slide_count: report.slide_count,
            fingerprints_match: report.fingerprints_match,
            stem,
            sections,
            pages,
            duplicate,
        })
    }

    /// Build (or adopt) the index a finished import leaves
    /// for its deck (fingerprint dedup phase 1, design §3.2):
    /// one entry per final block, in block order, each
    /// pinned (Locked) to the version the import built or
    /// resolved for its block — the layered paste model's
    /// caliber that an index only ever holds pinned entries
    /// (deviation-2 unification, user ruling 2026-12-02);
    /// named after the file stem; landing in
    /// the index tree's 未分类 (no folder — the import's
    /// content folder does not map onto the index tree),
    /// unless the caller names an index folder: a drag-and-
    /// drop import dropped on the index side files its index
    /// under the drop's folder structure (user ruling
    /// 2026-12-02), which is an index-tree position and maps
    /// onto nothing on the content side.
    /// A name held by a DIFFERENT index defers to
    /// 「（2）」「（3）」…; a same-named index whose main head
    /// already carries exactly these entries is adopted —
    /// the staged grouping is idempotent by design and a
    /// resumed import re-derives the same blocks, so neither
    /// may mint a twin. Zero blocks build nothing.
    fn create_import_index(
        &self,
        stem: &str,
        filename: &str,
        group_id: &str,
        author: &str,
        units: &[ImportedUnit],
        index_folder_id: Option<&str>,
    ) -> Result<Option<String>, String> {
        if units.is_empty() {
            return Ok(None);
        }
        let entries: Vec<IndexEntry> = units
            .iter()
            .map(|u| IndexEntry {
                unit_id: Id(u.unit_id.clone()),
                rendition_id: Id(u.rendition_id.clone()),
                // Creation-time language stamp: the version
                // this entry pins (the import's resolved home
                // for its block) names the entry's line.
                lang: self.binding_lang_of(&u.version_id),
                policy: EntryPolicy::Locked {
                    version_id: Id(u.version_id.clone()),
                },
                locked_semver: Some(u.semver.clone()),
                excerpt_slots: None,
                provisional: None,
            })
            .collect();
        let existing = self.list_indexes(None)?;
        let mut n = 1usize;
        loop {
            let name = if n == 1 {
                stem.to_string()
            } else {
                format!("{stem}（{n}）")
            };
            match existing.iter().find(|i| i.name == name) {
                Some(idx) => {
                    let head_entries = self
                        .branch_head(&idx.id, "main")?
                        .map(|h| self.get_commit(&h))
                        .transpose()?
                        .map(|c| c.entries)
                        .unwrap_or_default();
                    // The adoption identity ignores the
                    // language stamp: it is a creation-time
                    // anchor, not part of what the entry IS —
                    // a head written before the stamp existed
                    // and its freshly rebuilt twin are the
                    // same entry, and re-importing the deck
                    // must adopt it, not mint a 「（2）」 twin.
                    let unanchored = |es: &[IndexEntry]| {
                        es.iter()
                            .cloned()
                            .map(|mut e| {
                                e.lang = String::new();
                                e
                            })
                            .collect::<Vec<_>>()
                    };
                    if unanchored(&head_entries) == unanchored(&entries) {
                        return Ok(Some(idx.id.clone()));
                    }
                }
                None => {
                    let idx = self.create_index_with_message(
                        &name,
                        index_folder_id,
                        group_id,
                        author,
                        "company",
                        &format!("导入自 {filename}"),
                        entries,
                    )?;
                    return Ok(Some(idx.id));
                }
            }
            n += 1;
        }
    }

    /// Import stage 2 — grouping (staged import, user ruling
    /// 2026-11-25): fold an opened deck's one-page wrappers into
    /// its final blocks. With caller-supplied `blocks` those are
    /// the blocks; without them, the deck's sections (read in
    /// stage 1) are; a sectionless deck without supplied blocks
    /// keeps its one-page blocks untouched — this stage is then a
    /// no-op and the wrappers ARE the import result (the standing
    /// sectionless rule: one block per slide, named after the
    /// slide's title or `第N页`).
    ///
    /// A multi-page block is created fresh: its version's
    /// pages_json is written directly as the ordered
    /// page-reference sequence — no structure is discovered from
    /// bytes — and its fragment is assembled ONCE from the member
    /// pages' stored single-page packages (the materialized cache
    /// the byte-exact downstream chains key on; a full-deck block
    /// keeps the reassemble path, the same choice the one-shot
    /// import made). The absorbed pages' wrapper units are
    /// permanently removed; their page entities stay. Pages no
    /// supplied block covers lose their wrappers too: the
    /// one-shot import never created units for them.
    pub fn import_group(
        &self,
        opened: &ImportOpened,
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
        blocks: Option<Vec<ImportBlockSpec>>,
        deck_lang: Option<&str>,
        index_folder_id: Option<&str>,
        per_page: bool,
    ) -> Result<ImportOutcome, String> {
        // The unit an index entry names for one opened
        // page: its standing home when the open resolved
        // one (the pin follows the block the page actually
        // lives in, user ruling 2026-12-03), else the
        // wrapper this import landed. The outcome's own
        // unit list keeps naming the wrappers and blocks
        // this import produced — only the index's pins
        // move.
        let index_unit_of = |p: &OpenedPage| -> ImportedUnit {
            match &p.home {
                Some(h) => ImportedUnit {
                    unit_id: h.unit_id.clone(),
                    rendition_id: h.rendition_id.clone(),
                    version_id: h.version_id.clone(),
                    semver: h.semver.clone(),
                    pages: h.page_count,
                },
                None => ImportedUnit {
                    unit_id: p.unit_id.clone(),
                    rendition_id: p.rendition_id.clone(),
                    version_id: p.version_id.clone(),
                    semver: p.semver.clone(),
                    pages: 1,
                },
            }
        };
        // The per-page plan (paste / drop gesture, user ruling
        // 2026-12-02) folds nothing: neither a supplied plan
        // nor the deck's sections produce specs, so the match
        // below lands on the sectionless no-op arm and the
        // wrappers ARE the final blocks.
        let mut specs: Vec<ImportBlockSpec> = match blocks {
            Some(blocks) if !per_page => blocks,
            _ => match &opened.sections {
                Some(spans) if !per_page => spans
                    .iter()
                    .map(|sp| ImportBlockSpec {
                        name: if sp.name.trim().is_empty() {
                            opened.stem.clone()
                        } else {
                            sp.name.clone()
                        },
                        pages: sp.pages.clone(),
                        form: None,
                        lang: None,
                    })
                    .collect(),
                _ => {
                    let units: Vec<ImportedUnit> = opened
                        .pages
                        .iter()
                        .map(|p| ImportedUnit {
                            unit_id: p.unit_id.clone(),
                            rendition_id: p.rendition_id.clone(),
                            version_id: p.version_id.clone(),
                            semver: p.semver.clone(),
                            pages: 1,
                        })
                        .collect();
                    // The index pins each stock page's
                    // standing home, not the wrapper this
                    // import landed for it (user ruling
                    // 2026-12-03).
                    let index_units: Vec<ImportedUnit> =
                        opened.pages.iter().map(index_unit_of).collect();
                    // Grouping-completion transition
                    // (fingerprint dedup phase 1): the
                    // sectionless grouping is a no-op, but it
                    // is still this deck's completion — build
                    // its index. Best-effort like the lazy
                    // path: the import itself has landed.
                    let index_id = self
                        .create_import_index(
                            &opened.stem,
                            &opened.stem,
                            group_id,
                            author,
                            &index_units,
                            index_folder_id,
                        )
                        .ok()
                        .flatten();
                    return Ok(ImportOutcome {
                        slide_count: opened.slide_count,
                        fingerprints_match: opened.fingerprints_match,
                        units,
                        index_id,
                        duplicate_of: opened.duplicate.clone(),
                        lang_marks: lang_marks_of(
                            opened
                                .pages
                                .iter()
                                .filter_map(|p| p.detected_lang.as_deref()),
                        ),
                    });
                }
            },
        };
        // Deck-level import language (user ruling 2026-12-01:
        // the import button's right-click「导入为{语言}」): a
        // spec that names no language of its own — the caller's
        // plan or a section span — takes the deck's, so the
        // fold below lands every block on the one language the
        // user picked; without one the historical default (zh)
        // applies at each spec's own fallback.
        if let Some(dl) = deck_lang {
            for spec in &mut specs {
                if spec.lang.is_none() {
                    spec.lang = Some(dl.to_string());
                }
            }
        }
        let total = opened.pages.len();
        // Phase 0 — validate EVERYTHING before writing anything
        // (audit N4): bounds and page-entity existence for all
        // specs up front. The old loop checked bounds per spec
        // mid-flight, so the "整批导入已回滚" error could fire
        // after earlier specs had already landed and their
        // wrappers were permanently deleted.
        for spec in &specs {
            if spec.pages.iter().any(|p| *p >= total) {
                return Err("块包含越界页码，导入未执行".to_string());
            }
            for p in &spec.pages {
                if self.get_page(&opened.pages[*p].page_id)?.is_none() {
                    return Err("页实体不存在，导入未执行".to_string());
                }
            }
        }
        let mut covered = vec![false; total];
        for spec in &specs {
            for p in &spec.pages {
                covered[*p] = true;
            }
        }
        // Phase 1 — create / adopt blocks and apply renames. Any
        // failure rolls this phase back (created blocks deleted,
        // renames reverted, wrappers untouched), leaving exactly
        // the opened state behind for a retry. Repeat calls are
        // idempotent: a block an earlier call created for the
        // same page sequence is adopted, not duplicated.
        let mut created: Vec<ImportedUnit> = Vec::new();
        // The index-facing twin of `created`: identical,
        // except a one-page spec's wrapper entry names the
        // page's standing home when the open resolved one
        // (the pin follows the page's real block; folded
        // blocks and adopted blocks pin as built / found).
        let mut created_index: Vec<ImportedUnit> = Vec::new();
        let mut made_units: Vec<String> = Vec::new();
        let mut renames: Vec<(String, String)> = Vec::new();
        let mut phase1 = || -> Result<(), String> {
            for spec in &specs {
                if spec.pages.is_empty() {
                    continue;
                }
                let lang = spec.lang.as_deref().unwrap_or("zh");
                let form = spec.form.as_deref().unwrap_or("标准");
                if spec.pages.len() == 1 {
                    // The wrapper already IS this block; stage 1
                    // gave it the block's name when it had the
                    // plan, and a one-page section span names it
                    // only here. On a repeat call the wrapper may
                    // already be absorbed into a block — adopt
                    // whichever block now carries the page.
                    let p = &opened.pages[spec.pages[0]];
                    match self.get_unit(&p.unit_id) {
                        Ok(unit) => {
                            if unit.name != spec.name {
                                self.update_unit(
                                    &p.unit_id,
                                    Some(&spec.name),
                                    None,
                                    None,
                                    None,
                                    None,
                                )?;
                                renames.push((p.unit_id.clone(), unit.name.clone()));
                            }
                            created.push(ImportedUnit {
                                unit_id: p.unit_id.clone(),
                                rendition_id: p.rendition_id.clone(),
                                version_id: p.version_id.clone(),
                                semver: p.semver.clone(),
                                pages: 1,
                            });
                            created_index.push(index_unit_of(p));
                        }
                        Err(_) => {
                            let found = self.find_block_unit(
                                folder_id,
                                group_id,
                                None,
                                form,
                                lang,
                                &[p.page_id.clone()],
                            );
                            match found {
                                Some((uid, rid, vid, semver, count)) => {
                                    let iu = ImportedUnit {
                                        unit_id: uid,
                                        rendition_id: rid,
                                        version_id: vid,
                                        semver,
                                        pages: count,
                                    };
                                    created_index.push(iu.clone());
                                    created.push(iu);
                                }
                                None => return Err("页实体包装块不存在".into()),
                            }
                        }
                    }
                    continue;
                }
                // Import language auto-detection (user
                // ruling 2026-12-02): partition the block's
                // pages by the marks the open stage assigned.
                // More than one language group makes this a
                // multi-language block — one unit, one
                // rendition line per language. A single group
                // falls through to the standing build below
                // with its language swapped in (a uniformly
                // detected block is an ordinary block on its
                // detected line; an undetected one is
                // byte-identical to the pre-detection build).
                let groups = self.spec_lang_groups(opened, spec, lang);
                if groups.len() > 1 {
                    let (made, mut units) = self.build_multi_lang_block(
                        opened, spec, &groups, folder_id, group_id, author, form,
                    )?;
                    if let Some(uid) = made {
                        made_units.push(uid);
                    }
                    created_index.append(&mut units.clone());
                    created.append(&mut units);
                    continue;
                }
                let lang = groups[0].0.as_str();
                // Idempotency: adopt the block an earlier call
                // with the same plan already created.
                let want_ids: Vec<String> = spec
                    .pages
                    .iter()
                    .map(|i| opened.pages[*i].page_id.clone())
                    .collect();
                if let Some((uid, rid, vid, semver, count)) = self.find_block_unit(
                    folder_id,
                    group_id,
                    Some(&spec.name),
                    form,
                    lang,
                    &want_ids,
                ) {
                    let iu = ImportedUnit {
                        unit_id: uid,
                        rendition_id: rid,
                        version_id: vid,
                        semver,
                        pages: count,
                    };
                    created_index.push(iu.clone());
                    created.push(iu);
                    continue;
                }
                let frag_pkgs: Vec<Package> = spec
                    .pages
                    .iter()
                    .map(|i| {
                        let rec = self
                            .get_page(&opened.pages[*i].page_id)?
                            .ok_or_else(|| "页实体不存在".to_string())?;
                        let bytes = self.file_get(&rec.hash)?;
                        Package::load(&bytes).map_err(|e| e.to_string())
                    })
                    .collect::<Result<_, String>>()?;
                let is_full_deck = spec.pages.len() == total
                    && spec.pages.iter().copied().collect::<Vec<_>>()
                        == (0..total).collect::<Vec<_>>();
                let frag = if is_full_deck {
                    pptx::reassemble(&frag_pkgs)?
                } else {
                    crate::assemble::assemble(&frag_pkgs)?
                };
                let frag_bytes = frag.to_bytes()?;
                let unit =
                    self.create_unit(&spec.name, folder_id, group_id, author, lang, "")?;
                made_units.push(unit.id.clone());
                let rend = self.get_or_create_rendition(&unit.id, form, lang)?;
                let infos: Vec<crate::store::PageInfo> = spec
                    .pages
                    .iter()
                    .map(|i| {
                        let p = &opened.pages[*i];
                        crate::store::PageInfo {
                            id: p.page_id.clone(),
                            fp: p.fp.clone(),
                            title: p.title.clone(),
                            desc: p.desc.clone(),
                        }
                    })
                    .collect();
                let texts: Vec<String> =
                    spec.pages.iter().map(|i| opened.pages[*i].text.clone()).collect();
                let scripts: Vec<String> = spec
                    .pages
                    .iter()
                    .map(|i| opened.pages[*i].script.clone())
                    .collect();
                let ver = self.insert_version_from_pages(
                    &rend.id,
                    SemVer::new(1, 0, 0),
                    unit.current_revision,
                    author,
                    "导入",
                    "normal",
                    &infos,
                    &texts,
                    &scripts,
                    Some(&frag_bytes),
                )?;
                let iu = ImportedUnit {
                    unit_id: unit.id,
                    rendition_id: rend.id,
                    version_id: ver.id,
                    semver: ver.semver,
                    pages: ver.page_count,
                };
                created_index.push(iu.clone());
                created.push(iu);
            }
            Ok(())
        };
        if let Err(e) = phase1() {
            for uid in &made_units {
                let _ = self.delete_unit_permanent(uid);
            }
            for (uid, old_name) in &renames {
                let _ = self.update_unit(uid, Some(old_name), None, None, None, None);
            }
            return Err(e);
        }
        // Phase 2 — absorb the grouped pages' wrappers (the page
        // entities themselves stay, referenced by the block). A
        // wrapper that no longer exists was absorbed by an
        // earlier call — not an error.
        for spec in &specs {
            if spec.pages.len() > 1 {
                for i in &spec.pages {
                    let p = &opened.pages[*i];
                    if self.get_unit(&p.unit_id).is_ok() {
                        self.delete_unit_permanent(&p.unit_id)?;
                    }
                }
            }
        }
        // Pages no block covers (caller-supplied splits only):
        // the one-shot import never created units for them.
        for (i, p) in opened.pages.iter().enumerate() {
            if !covered[i] && self.get_unit(&p.unit_id).is_ok() {
                self.delete_unit_permanent(&p.unit_id)?;
            }
        }
        // Grouping-completion transition (fingerprint dedup
        // phase 1): build the deck's index from its final
        // blocks. Best-effort — the grouping has landed, and
        // failing the call now would misreport a finished
        // import; create_import_index adopts on repeat calls,
        // so a retry never mints a twin either.
        let index_id = self
            .create_import_index(
                &opened.stem,
                &opened.stem,
                group_id,
                author,
                &created_index,
                index_folder_id,
            )
            .ok()
            .flatten();
        // The auto-detection marks this grouping applied:
        // every covered page carrying an open-stage mark
        // landed on its detected line by construction (its
        // wrapper already stood there, or its block's
        // partition put it there). Uncovered pages landed
        // nowhere — their wrappers were removed above — so
        // they are not counted.
        let lang_marks = lang_marks_of(
            specs
                .iter()
                .flat_map(|s| s.pages.iter())
                .filter_map(|&i| opened.pages[i].detected_lang.as_deref()),
        );
        Ok(ImportOutcome {
            slide_count: opened.slide_count,
            fingerprints_match: opened.fingerprints_match,
            units: created,
            index_id,
            duplicate_of: opened.duplicate.clone(),
            lang_marks,
        })
    }

    /// Fold ONE block spec over an opened deck's one-page
    /// wrappers: a one-page spec renames its wrapper in place; a
    /// multi-page spec creates the block unit, writes its version
    /// directly as the ordered page-reference sequence, assembles
    /// its materialized fragment ONCE from the member pages'
    /// stored single-page packages (a full-deck block keeps the
    /// reassemble path), and permanently removes the absorbed
    /// wrappers (their page entities stay). The lazy import folds
    /// each block the moment its last page finishes splitting;
    /// the staged import's `import_group` keeps its own phased
    /// structure (Phase 0 pre-validation + Phase 1/2) with the
    /// same per-block semantics — audit N4 adoption and rollback
    /// included, mirrored here so a repeated fold (e.g. after a
    /// crash between the fold and the pending record's update)
    /// adopts the block an earlier fold created instead of
    /// duplicating it, and a fold that fails after creating its
    /// unit removes that unit again. An empty vec for an
    /// empty spec; a multi-language spec (auto-detection)
    /// yields one unit entry per language group, all naming
    /// the same block unit.
    fn fold_block(
        &self,
        opened: &ImportOpened,
        spec: &ImportBlockSpec,
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
    ) -> Result<Vec<ImportedUnit>, String> {
        let total = opened.pages.len();
        if spec.pages.is_empty() {
            return Ok(Vec::new());
        }
        if spec.pages.iter().any(|p| *p >= total) {
            return Err("块包含越界页码，导入未执行".to_string());
        }
        let lang = spec.lang.as_deref().unwrap_or("zh");
        let form = spec.form.as_deref().unwrap_or("标准");
        if spec.pages.len() == 1 {
            // The wrapper already IS this block; stage 1 gave
            // it the block's name when it had the plan, and a
            // one-page section span names it only here. On a
            // repeat fold the wrapper may already be absorbed
            // into a block — adopt whichever block now carries
            // the page (same fallback as import_group's phase 1).
            let p = &opened.pages[spec.pages[0]];
            match self.get_unit(&p.unit_id) {
                Ok(unit) => {
                    if unit.name != spec.name {
                        self.update_unit(&p.unit_id, Some(&spec.name), None, None, None, None)?;
                    }
                    return Ok(vec![ImportedUnit {
                        unit_id: p.unit_id.clone(),
                        rendition_id: p.rendition_id.clone(),
                        version_id: p.version_id.clone(),
                        semver: p.semver.clone(),
                        pages: 1,
                    }]);
                }
                Err(_) => {
                    let found = self.find_block_unit(
                        folder_id,
                        group_id,
                        None,
                        form,
                        lang,
                        &[p.page_id.clone()],
                    );
                    return match found {
                        Some((uid, rid, vid, semver, count)) => Ok(vec![ImportedUnit {
                            unit_id: uid,
                            rendition_id: rid,
                            version_id: vid,
                            semver,
                            pages: count,
                        }]),
                        None => Err("页实体包装块不存在".into()),
                    };
                }
            }
        }
        // Import language auto-detection (user ruling
        // 2026-12-02): the same partition the staged group
        // stage applies — more than one language group makes
        // a multi-language block (one unit, one line per
        // language); a single group falls through to the
        // standing build with its language swapped in.
        let groups = self.spec_lang_groups(opened, spec, lang);
        if groups.len() > 1 {
            let (_, units) =
                self.build_multi_lang_block(opened, spec, &groups, folder_id, group_id, author, form)?;
            for i in &spec.pages {
                self.delete_unit_permanent(&opened.pages[*i].unit_id)?;
            }
            return Ok(units);
        }
        let lang = groups[0].0.as_str();
        // Idempotency (audit N4): adopt the block an earlier
        // fold with the same plan already created, and make
        // sure its wrappers are absorbed.
        let want_ids: Vec<String> = spec
            .pages
            .iter()
            .map(|i| opened.pages[*i].page_id.clone())
            .collect();
        if let Some((uid, rid, vid, semver, count)) =
            self.find_block_unit(folder_id, group_id, Some(&spec.name), form, lang, &want_ids)
        {
            for i in &spec.pages {
                let p = &opened.pages[*i];
                if self.get_unit(&p.unit_id).is_ok() {
                    self.delete_unit_permanent(&p.unit_id)?;
                }
            }
            return Ok(vec![ImportedUnit {
                unit_id: uid,
                rendition_id: rid,
                version_id: vid,
                semver,
                pages: count,
            }]);
        }
        let frag_pkgs: Vec<Package> = spec
            .pages
            .iter()
            .map(|i| {
                let rec = self
                    .get_page(&opened.pages[*i].page_id)?
                    .ok_or_else(|| "页实体不存在".to_string())?;
                let bytes = self.file_get(&rec.hash)?;
                Package::load(&bytes).map_err(|e| e.to_string())
            })
            .collect::<Result<_, String>>()?;
        let is_full_deck = spec.pages.len() == total
            && spec.pages.iter().copied().collect::<Vec<_>>()
                == (0..total).collect::<Vec<_>>();
        let frag = if is_full_deck {
            pptx::reassemble(&frag_pkgs)?
        } else {
            crate::assemble::assemble(&frag_pkgs)?
        };
        let frag_bytes = frag.to_bytes()?;
        let unit = self.create_unit(&spec.name, folder_id, group_id, author, lang, "")?;
        // A fold that fails after creating its unit removes the
        // unit again (audit N4 attempt rollback, per-block scope
        // — import_group does the same across its whole phase 1).
        let folded = (|| -> Result<ImportedUnit, String> {
            let rend = self.get_or_create_rendition(&unit.id, form, lang)?;
            let infos: Vec<crate::store::PageInfo> = spec
                .pages
                .iter()
                .map(|i| {
                    let p = &opened.pages[*i];
                    crate::store::PageInfo {
                        id: p.page_id.clone(),
                        fp: p.fp.clone(),
                        title: p.title.clone(),
                        desc: p.desc.clone(),
                    }
                })
                .collect();
            let texts: Vec<String> =
                spec.pages.iter().map(|i| opened.pages[*i].text.clone()).collect();
            let scripts: Vec<String> =
                spec.pages.iter().map(|i| opened.pages[*i].script.clone()).collect();
            let ver = self.insert_version_from_pages(
                &rend.id,
                SemVer::new(1, 0, 0),
                unit.current_revision,
                author,
                "导入",
                "normal",
                &infos,
                &texts,
                &scripts,
                Some(&frag_bytes),
            )?;
            Ok(ImportedUnit {
                unit_id: unit.id.clone(),
                rendition_id: rend.id,
                version_id: ver.id,
                semver: ver.semver,
                pages: ver.page_count,
            })
        })();
        let created = match folded {
            Ok(created) => created,
            Err(e) => {
                let _ = self.delete_unit_permanent(&unit.id);
                return Err(e);
            }
        };
        // Absorb the grouped pages' wrappers (the page
        // entities themselves stay, referenced by the block).
        for i in &spec.pages {
            self.delete_unit_permanent(&opened.pages[*i].unit_id)?;
        }
        Ok(vec![created])
    }

    /// Import a deck (§5.8 + §3.1) — the one-shot composition of
    /// the two stages above, kept for the request/response
    /// callers (the server's import handler, the local dispatch's
    /// /v1/import arm): open, then group, in one call, converging
    /// to the staged flow's end state. Each block becomes one
    /// content unit with one rendition and version 1.0.0; the
    /// original whole file is never archived. `blocks = None`
    /// imports without a caller-supplied split: a deck carrying
    /// real PPT sections splits by section (one section = one
    /// block, named after the section; slides in no section form
    /// one block named after the file stem), and a sectionless
    /// deck splits one block per slide (user ruling 2026-11-24),
    /// each named after the slide's title text, or `第N页` when
    /// the slide carries no title. A block failing mid-import
    /// rolls the import's own writes back (audit N4); retrying
    /// the same import adopts what an interrupted attempt
    /// landed instead of duplicating it.
    /// `author` is the display name recorded as maintainer and
    /// version author (the requesting user over HTTP, the local
    /// library's seeded owner in-process).
    pub fn import_blocks(
        &self,
        filename: &str,
        bytes: &[u8],
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
        blocks: Option<Vec<ImportBlockSpec>>,
        deck_lang: Option<&str>,
        index_folder_id: Option<&str>,
        per_page: bool,
    ) -> Result<ImportOutcome, String> {
        let opened = self.import_open(
            filename,
            bytes,
            folder_id,
            group_id,
            author,
            blocks.as_deref(),
            deck_lang,
            per_page,
        )?;
        self.import_group(
            &opened,
            folder_id,
            group_id,
            author,
            blocks,
            deck_lang,
            index_folder_id,
            per_page,
        )
    }

    /// Lazy import, the open (user ruling 2026-11-25, "先打开、
    /// 后分割"): like opening the file in DeckCraft, this does NO
    /// splitting and NO §3.1 gate — it loads the package once for
    /// the slide listing (titles / texts / scripts / sections,
    /// the same single pass `import_open` makes), stores the
    /// whole deck in the file store as the pages' backing, wraps
    /// every page in its own one-page unit whose version already
    /// carries the page-reference sequence but NO fragment yet,
    /// and records the durable split state (`PendingImportRec`)
    /// the background worker then drains page by page. The end
    /// state after the split is exactly the staged import's —
    /// page entities plus section blocks — only the timing
    /// differs, so nothing downstream ever learns this path
    /// existed.
    ///
    /// A page the library already holds as an entity is split
    /// by definition: its wrapper adopts the entity's stored
    /// package as its fragment at once (the fingerprint fast
    /// path, same as `import_open`). If EVERY page is already
    /// known, grouping and the deck-level gate run inline and no
    /// pending row survives the call.
    ///
    /// A not-yet-known page's wrapper version is born pending
    /// (`insert_pending_version_from_pages`, empty fragment):
    /// routing it through `insert_version_from_pages` with a
    /// None fragment trips the audit-N8 birth guard and kills
    /// the open at the first new page — the failure this flow
    /// originally shipped with, since the guard and the lazy
    /// open were written on parallel baselines. Re-opening the
    /// same deck adopts the wrappers an earlier open landed
    /// (completed or still-pending) and the versionless unit an
    /// interrupted open left behind, and a failed open rolls
    /// back the wrappers it created itself (audit N4), so a
    /// retry converges instead of duplicating.
    pub fn lazy_open(
        &self,
        filename: &str,
        bytes: &[u8],
        folder_id: Option<&str>,
        group_id: &str,
        author: &str,
        blocks: Option<&[ImportBlockSpec]>,
        deck_lang: Option<&str>,
        index_folder_id: Option<&str>,
        per_page: bool,
    ) -> Result<LazyOpened, String> {
        let pkg = Package::load(bytes)?;
        let slide_refs = pptx::slides(&pkg)?;
        let mut titles = Vec::with_capacity(slide_refs.len());
        let mut descs = Vec::with_capacity(slide_refs.len());
        let mut texts = Vec::with_capacity(slide_refs.len());
        let mut scripts = Vec::with_capacity(slide_refs.len());
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            titles.push(crate::text::slide_title(&xml));
            descs.push(crate::text::slide_desc(&xml));
            texts.push(crate::text::slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        let sections = pptx::deck_sections(&pkg)?;
        let stem = filename
            .rsplit('/')
            .next()
            .unwrap_or("未命名")
            .trim_end_matches(".pptx")
            .trim_end_matches(".PPTX")
            .to_string();
        // Whole-deck duplicate detection (fingerprint dedup
        // phase 1, design §4): every page's fingerprint is
        // already known from the slide listing, so the deck's
        // sequence fingerprint can be checked against the
        // library's indexes before anything splits or folds.
        // A hit holds the import (state "dup_hold", below)
        // for the client's three-way decision instead of
        // completing — inline or via the worker — unasked.
        let deck_fps: Vec<String> =
            slide_refs.iter().map(|s| s.fingerprint.clone()).collect();
        let duplicate = self
            .find_indexes_by_seq_fp(&crate::store::seq_fp_of_fps(&deck_fps))
            .ok()
            .and_then(|mut m| if m.is_empty() { None } else { Some(m.remove(0)) });
        let deck_hash = self.file_put(bytes)?;
        // The sectionless naming rule (shared with import_open):
        // the slide's title text, or `第N页` when it carries none.
        let slide_name = |i: usize| -> String {
            let t = &titles[i];
            if t.is_empty() || t == "(无标题)" {
                format!("第{}页", i + 1)
            } else {
                t.clone()
            }
        };
        let pending_id = new_id("lzi");
        // The page loop runs as one attempt (audit N4, mirrored
        // from import_open): a failure midway rolls back the
        // wrappers THIS call created, so a retry starts from the
        // pre-open state instead of duplicating every page
        // already landed. Wrappers adopted from an earlier open
        // are not rolled back — they were not created here, and
        // the retry will adopt them again.
        let mut created_units: Vec<String> = Vec::new();
        let mut attempt = || -> Result<Vec<PendingPage>, String> {
            let mut pages = Vec::with_capacity(slide_refs.len());
            // Versions born earlier in THIS open: a twin
            // slide's home resolution must not name the
            // wrapper its earlier twin just landed (see
            // `resolve_page_home`).
            let mut born: Vec<String> = Vec::new();
            for (i, s) in slide_refs.iter().enumerate() {
                let page_spec =
                    blocks.and_then(|bs| bs.iter().find(|b| b.pages.contains(&i)));
                let (name, form, lang) = match page_spec {
                    Some(spec) if spec.pages.len() == 1 => {
                        (spec.name.clone(), spec.form.clone(), spec.lang.clone())
                    }
                    _ => (slide_name(i), None, None),
                };
                let base_lang = lang.as_deref().or(deck_lang).unwrap_or("zh");
                let form = form.as_deref().unwrap_or("标准");
                let page_id = crate::store::page_id_for_fp(&s.fingerprint);
                let info = crate::store::PageInfo {
                    id: page_id.clone(),
                    fp: s.fingerprint.clone(),
                    title: titles[i].clone(),
                    desc: descs[i].clone(),
                };
                let known = self.get_page(&page_id)?;
                // Import language auto-detection (user ruling
                // 2026-12-02), the staged open's twin: a fresh
                // page under no explicit language choice takes
                // its detected language for its wrapper, and
                // the verdict is stored on the record's page
                // so the fold stage and the completion count
                // reproduce it exactly. A page the library
                // already holds goes through the re-check
                // instead (user ruling 2026-12-03): detection
                // runs again, but it may only upgrade a page
                // still standing at the default language.
                // The wrapper lookups below key on language:
                // the effective language first (where a
                // previous detecting open landed), then the
                // base (where an older or explicit import
                // landed — adopted as it stands, unless the
                // re-check restamps it below).
                let explicit = page_spec.and_then(|s| s.lang.as_ref()).is_some()
                    || deck_lang.is_some();
                let detected_lang = if known.is_none() {
                    self.auto_lang_for(&texts[i], true, explicit)
                } else {
                    self.recheck_lang_for(&texts[i], &page_id, explicit)
                };
                let lang = detected_lang.as_deref().unwrap_or(base_lang);
                // The page's standing home, resolved before
                // this open lands anything for it (import
                // index pinning, user ruling 2026-12-03):
                // the version in the block the page already
                // lives in that the auto-built index pins
                // for this page, and the second landing
                // surface of a re-check upgrade — the
                // upgrade restamps it with the same verdict,
                // so the version the index holds and the
                // page wall never read this page at two
                // languages. A fresh page has no home; a
                // page whose containing versions are all
                // unpublished or trashed resolves to none
                // and keeps the wrapper pin. The resolution
                // rides the pending record (see `PageHome`):
                // the split may finish in a later process,
                // long after this open's wrappers exist, and
                // re-deriving it then could name one of
                // them.
                let home = if known.is_some() {
                    self.resolve_page_home(&page_id, &born)
                } else {
                    None
                };
                if let (Some(code), Some(h)) = (&detected_lang, &home) {
                    let hv = self.get_version(&h.version_id)?;
                    if hv.lang != *code {
                        self.set_version_language(&h.version_id, code)?;
                    }
                }
                // Adopt a wrapper an earlier open of this deck
                // already landed for this page (audit N4): a
                // completed wrapper (its version carries the
                // fragment) counts as split; a still-pending one
                // (empty fragment, from an interrupted lazy open)
                // is re-tracked by THIS record, and its split
                // fills the SAME version in when it lands. The
                // per-page plan (paste / drop gesture, user
                // ruling 2026-12-02) skips the adoption — every
                // pasted page mints its own wrapper, exactly
                // like the staged open — while the versionless
                // residue adoption below still runs: that shell
                // carries no page, so reusing it merges nothing.
                let adopted = if per_page {
                    None
                } else {
                    self.find_page_wrapper(folder_id, group_id, &name, form, lang, &page_id)
                        .or_else(|| {
                            if lang != base_lang {
                                self.find_page_wrapper(
                                    folder_id,
                                    group_id,
                                    &name,
                                    form,
                                    base_lang,
                                    &page_id,
                                )
                            } else {
                                None
                            }
                        })
                };
                if let Some((uid, rid, vid, semver)) = adopted {
                    let ver = self.get_version(&vid)?;
                    // A re-check upgrade (user ruling
                    // 2026-12-03) restamps the adopted
                    // wrapper's version, the staged open's
                    // twin: it still stood at the default
                    // language, and the wrapper IS this
                    // page's birth version. No verdict, no
                    // touch — the standing mark stands.
                    if let Some(code) = &detected_lang {
                        if ver.lang != *code {
                            self.set_version_language(&vid, code)?;
                        }
                    }
                    pages.push(PendingPage {
                        index: i,
                        fp: s.fingerprint.clone(),
                        title: titles[i].clone(),
                        desc: descs[i].clone(),
                        text: texts[i].clone(),
                        script: scripts[i].clone(),
                        unit_id: uid,
                        rendition_id: rid,
                        version_id: vid,
                        semver,
                        split: !ver.fragment_hash.is_empty(),
                        gone: false,
                        fresh: false,
                        detected_lang: detected_lang.clone(),
                        home,
                    });
                    continue;
                }
                // Adopt the residue of an open that died between
                // creating the wrapper unit and inserting its
                // version — the N8 failure at this very call left
                // exactly one such unit (for the first
                // not-yet-known page) in every affected library.
                // The unit and rendition are reused and the
                // version is born on them below, so re-importing
                // the same deck heals the residue instead of
                // piling a duplicate wrapper beside it.
                let versionless = self
                    .find_versionless_wrapper(folder_id, group_id, &name, form, lang)
                    .or_else(|| {
                        if lang != base_lang {
                            self.find_versionless_wrapper(
                                folder_id,
                                group_id,
                                &name,
                                form,
                                base_lang,
                            )
                        } else {
                            None
                        }
                    });
                let (unit, rend) = match versionless {
                    Some((uid, rid)) => {
                        (self.get_unit(&uid)?, self.get_rendition(&rid)?)
                    }
                    None => {
                        let unit =
                            self.create_unit(&name, folder_id, group_id, author, lang, "")?;
                        created_units.push(unit.id.clone());
                        let rend = self.get_or_create_rendition(&unit.id, form, lang)?;
                        (unit, rend)
                    }
                };
                // A page the library already holds as an entity
                // is split by definition: its wrapper version
                // adopts the entity's stored package at once. Any
                // other page's wrapper is born pending
                // (`insert_pending_version_from_pages`): passing
                // its (nonexistent) fragment to
                // `insert_version_from_pages` instead is what
                // tripped the N8 guard and killed the open at the
                // first new page — the split owes this version
                // the entity's package, paid by `lazy_split_page`
                // via `set_version_fragment_hash`.
                let (ver, split) = match &known {
                    Some(rec) => {
                        let frag_bytes = self.file_get(&rec.hash)?;
                        let ver = self.insert_version_from_pages(
                            &rend.id,
                            SemVer::new(1, 0, 0),
                            unit.current_revision,
                            author,
                            "导入",
                            "normal",
                            &[info],
                            &texts[i..i + 1],
                            &scripts[i..i + 1],
                            Some(&frag_bytes),
                        )?;
                        (ver, true)
                    }
                    None => {
                        let ver = self.insert_pending_version_from_pages(
                            &rend.id,
                            SemVer::new(1, 0, 0),
                            unit.current_revision,
                            author,
                            "导入",
                            "normal",
                            &[info],
                            &texts[i..i + 1],
                            &scripts[i..i + 1],
                        )?;
                        (ver, false)
                    }
                };
                // A version born on a rendition of another
                // language — the versionless-residue adoption
                // above reuses a default-language shell — takes
                // its birth stamp from that rendition; when
                // this open carries a mark (a fresh verdict or
                // a re-check upgrade), the birth version is
                // restamped to it, so the mark and the version
                // the page was born in never disagree. On the
                // ordinary path the rendition already speaks
                // the mark's language and this is a no-op.
                if let Some(code) = &detected_lang {
                    if ver.lang != *code {
                        self.set_version_language(&ver.id, code)?;
                    }
                }
                born.push(ver.id.clone());
                pages.push(PendingPage {
                    index: i,
                    fp: s.fingerprint.clone(),
                    title: titles[i].clone(),
                    desc: descs[i].clone(),
                    text: texts[i].clone(),
                    script: scripts[i].clone(),
                    unit_id: unit.id.clone(),
                    rendition_id: rend.id.clone(),
                    version_id: ver.id.clone(),
                    semver: ver.semver.clone(),
                    split,
                    gone: false,
                    fresh: known.is_none(),
                    detected_lang: detected_lang.clone(),
                    home,
                });
            }
            Ok(pages)
        };
        let pages = match attempt() {
            Ok(pages) => pages,
            Err(e) => {
                for uid in &created_units {
                    let _ = self.delete_unit_permanent(uid);
                }
                return Err(e);
            }
        };
        let rec = PendingImportRec {
            id: pending_id.clone(),
            filename: filename.to_string(),
            stem: stem.clone(),
            deck_hash,
            folder_id: folder_id.map(|f| f.to_string()),
            index_folder_id: index_folder_id.map(|f| f.to_string()),
            per_page,
            group_id: group_id.to_string(),
            author: author.to_string(),
            slide_count: slide_refs.len(),
            sections: sections.clone(),
            pages,
            blocks: blocks.map(|b| b.to_vec()),
            lang: deck_lang.map(|l| l.to_string()),
            grouped: Vec::new(),
            verified: None,
            state: if duplicate.is_some() {
                "dup_hold".to_string()
            } else {
                "splitting".to_string()
            },
            error: String::new(),
            created_ms: now_ms(),
            index_id: None,
            lease_pid: 0,
            lease_boot: String::new(),
            lease_ms: 0,
        };
        let opened = LazyOpened {
            pending_id: pending_id.clone(),
            slide_count: rec.slide_count,
            stem: stem.clone(),
            sections,
            pages: rec.pages.iter().map(lazy_page_of).collect(),
            duplicate: duplicate.clone(),
        };
        if rec.pages.is_empty() {
            // Nothing to split: no durable state to track.
            return Ok(opened);
        }
        self.insert_pending_import(&rec)?;
        // Every page was already an entity: nothing is left for
        // the worker — fold and verify inline so no pending row
        // survives (its LazyOpened above stays truthful: those
        // page units are the import result or were just folded).
        if duplicate.is_none() && rec.pages.iter().all(|p| p.split) && !rec.pages.is_empty() {
            let mut rec = rec;
            let (_, done) = self.lazy_advance(&mut rec)?;
            if done {
                self.delete_pending_import(&rec.id)?;
            } else {
                self.update_pending_import(&rec)?;
            }
        }
        Ok(opened)
    }

    /// The block specs a pending import folds by: the caller's
    /// plan when one was supplied, else the deck's sections
    /// (named after the section, or the file stem when a section
    /// carries no name — the staged import's rule), else none (a
    /// sectionless deck's wrappers ARE its final blocks). A
    /// per-page record (paste / drop gesture, user ruling
    /// 2026-12-02) folds by nothing at all: its sections and
    /// any supplied plan are inert, so the wrappers stay the
    /// final one-page blocks.
    fn lazy_specs(rec: &PendingImportRec) -> Option<Vec<ImportBlockSpec>> {
        if rec.per_page {
            return None;
        }
        if let Some(blocks) = &rec.blocks {
            let mut blocks = blocks.clone();
            if let Some(dl) = &rec.lang {
                for spec in &mut blocks {
                    if spec.lang.is_none() {
                        spec.lang = Some(dl.clone());
                    }
                }
            }
            return Some(blocks);
        }
        rec.sections.as_ref().map(|spans| {
            spans
                .iter()
                .map(|sp| ImportBlockSpec {
                    name: if sp.name.trim().is_empty() {
                        rec.stem.clone()
                    } else {
                        sp.name.clone()
                    },
                    pages: sp.pages.clone(),
                    form: None,
                    // The deck's chosen import language rides
                    // the pending record (lazy_open's deck_lang),
                    // so a section fold lands on the same
                    // language the wrappers were opened with.
                    lang: rec.lang.clone(),
                })
                .collect()
        })
    }

    /// An `ImportOpened` view of a pending import's current
    /// state, so grouping reuses the staged import's fold
    /// verbatim (`fold_block` reads page info / texts / scripts
    /// and the wrapper ids from it). The auto-detection marks
    /// are the ones the open stage recorded on each page —
    /// a re-check upgrade is not re-derivable after the fact
    /// (landing it restamped the wrapper whose standing the
    /// gate read). Records written before the mark was
    /// stored fall back to the fresh-page re-derivation
    /// (detection is a pure function of the persisted text),
    /// and a known page whose wrapper already stands at a
    /// non-default language groups with that line.
    fn lazy_opened_view(&self, rec: &PendingImportRec) -> ImportOpened {
        ImportOpened {
            slide_count: rec.slide_count,
            fingerprints_match: rec.verified.unwrap_or(false),
            stem: rec.stem.clone(),
            sections: rec.sections.clone(),
            duplicate: None,
            pages: rec
                .pages
                .iter()
                .map(|p| {
                    let explicit = rec.lang.is_some()
                        || rec.blocks.as_ref().is_some_and(|bs| {
                            bs.iter()
                                .any(|b| b.lang.is_some() && b.pages.contains(&p.index))
                        });
                    OpenedPage {
                        index: p.index,
                        page_id: crate::store::page_id_for_fp(&p.fp),
                        fp: p.fp.clone(),
                        title: p.title.clone(),
                        desc: p.desc.clone(),
                        text: p.text.clone(),
                        script: p.script.clone(),
                        unit_id: p.unit_id.clone(),
                        rendition_id: p.rendition_id.clone(),
                        version_id: p.version_id.clone(),
                        semver: p.semver.clone(),
                        fresh: p.fresh,
                        home: p.home.clone(),
                        detected_lang: p.detected_lang.clone().or_else(|| {
                            if p.fresh {
                                self.auto_lang_for(&p.text, true, explicit)
                            } else if explicit {
                                None
                            } else {
                                self.wrapper_standing_lang(&p.version_id)
                            }
                        }),
                    }
                })
                .collect(),
        }
    }

    /// Advance a pending import after a page state change: fold
    /// every block whose pages are now all resolved, then — when
    /// every page is resolved — run the deck-level half of the
    /// §3.1 gate (the split–reassemble equivalence over the whole
    /// deck, the same `verify_from_singles` the staged import
    /// runs before committing anything; here it is recorded on
    /// the pending row instead of gating the open, because the
    /// per-page half already gated each page's admission as an
    /// entity). Returns the units folded by this advance and
    /// whether the import is complete (the caller then deletes
    /// the row). A block containing a page whose wrapper vanished
    /// before its split is left unfolded — its surviving pages
    /// stay usable single-page blocks — rather than failing the
    /// whole import for one deleted card.
    fn lazy_advance(
        &self,
        rec: &mut PendingImportRec,
    ) -> Result<(Vec<ImportedUnit>, bool), String> {
        let mut grouped_units = Vec::new();
        if let Some(specs) = Self::lazy_specs(rec) {
            let opened = self.lazy_opened_view(rec);
            for (pos, spec) in specs.iter().enumerate() {
                if rec.grouped.contains(&pos) {
                    continue;
                }
                if spec.pages.is_empty() {
                    rec.grouped.push(pos);
                    continue;
                }
                let resolved = spec.pages.iter().all(|i| {
                    rec.pages
                        .get(*i)
                        .map(|p| p.split || p.gone)
                        .unwrap_or(false)
                });
                if !resolved {
                    continue;
                }
                let has_gone = spec
                    .pages
                    .iter()
                    .any(|i| rec.pages.get(*i).map(|p| p.gone).unwrap_or(false));
                match self.fold_block(
                    &opened,
                    spec,
                    rec.folder_id.as_deref(),
                    &rec.group_id,
                    &rec.author,
                ) {
                    Ok(units) => {
                        rec.grouped.push(pos);
                        grouped_units.extend(units);
                    }
                    Err(e) => {
                        if !has_gone {
                            return Err(e);
                        }
                    }
                }
            }
        }
        let all_resolved = rec.pages.iter().all(|p| p.split || p.gone);
        if !all_resolved || rec.state == "failed" {
            return Ok((grouped_units, false));
        }
        if rec.verified.is_none() {
            let deck_bytes = self.file_get(&rec.deck_hash)?;
            let pkg = Package::load(&deck_bytes)?;
            let singles = pptx::split(&pkg)?;
            match pptx::verify_from_singles(&pkg, &singles) {
                Ok(report) => {
                    rec.verified = Some(report.ok);
                    if !report.ok {
                        rec.state = "failed".to_string();
                        rec.error = format!(
                            "拆分校验未通过: {}",
                            report.structural_errors.join("; ")
                        );
                    }
                }
                Err(e) => {
                    rec.verified = Some(false);
                    rec.state = "failed".to_string();
                    rec.error = format!("拆分校验未通过: {e}");
                }
            }
        }
        let done = rec.state != "failed";
        if done && rec.index_id.is_none() {
            // Grouping-completion transition (fingerprint
            // dedup phase 1, design §3.2): build the deck's
            // index exactly once, from its final blocks. The
            // id is written back to the durable row the moment
            // the index exists — before the caller deletes the
            // row on completion — so a crash in between cannot
            // build a second one on resume. Failures are
            // absorbed: the import itself has landed, and
            // wedging the split pipeline over its index would
            // strand the whole deck.
            if let Ok(units) = self.lazy_final_units(rec) {
                if let Ok(Some(index_id)) = self.create_import_index(
                    &rec.stem,
                    &rec.filename,
                    &rec.group_id,
                    &rec.author,
                    &units,
                    rec.index_folder_id.as_deref(),
                ) {
                    rec.index_id = Some(index_id.clone());
                    let _ = self.set_pending_import_index_id(&rec.id, &index_id);
                }
            }
        }
        Ok((grouped_units, done))
    }

    /// The final block list of a completed pending import,
    /// in deck order (fingerprint dedup phase 1): the blocks
    /// its grouping produced, for the auto-built index's
    /// entries. Folded specs resolve through fold_block's own
    /// adoption (idempotent — a folded block is found, never
    /// rebuilt); a spec left unfolded by a vanished page
    /// contributes its surviving pages' wrappers; a
    /// sectionless deck's wrappers ARE its blocks.
    ///
    /// Per-page entries for a page the library already held
    /// pin its standing home instead of its wrapper (user
    /// ruling 2026-12-03): the wrapper is a duplicate block
    /// on the wall, and the day it is deleted or merged
    /// away the entry must still resolve — to the version
    /// in the block the page actually lives in. Folded
    /// blocks are this import's own products and keep
    /// their pins.
    fn lazy_final_units(&self, rec: &PendingImportRec) -> Result<Vec<ImportedUnit>, String> {
        // The unit a per-page entry names: the page's
        // standing home when the open resolved one, else
        // its wrapper.
        let unit_of = |p: &crate::store::PendingPage| -> ImportedUnit {
            match &p.home {
                Some(h) => ImportedUnit {
                    unit_id: h.unit_id.clone(),
                    rendition_id: h.rendition_id.clone(),
                    version_id: h.version_id.clone(),
                    semver: h.semver.clone(),
                    pages: h.page_count,
                },
                None => ImportedUnit {
                    unit_id: p.unit_id.clone(),
                    rendition_id: p.rendition_id.clone(),
                    version_id: p.version_id.clone(),
                    semver: p.semver.clone(),
                    pages: 1,
                },
            }
        };
        let mut units = Vec::new();
        match Self::lazy_specs(rec) {
            None => {
                for p in &rec.pages {
                    if p.gone {
                        continue;
                    }
                    if self.get_unit(&p.unit_id).is_ok() {
                        units.push(unit_of(p));
                    }
                }
            }
            Some(specs) => {
                let opened = self.lazy_opened_view(rec);
                for (pos, spec) in specs.iter().enumerate() {
                    if spec.pages.is_empty() {
                        continue;
                    }
                    if rec.grouped.contains(&pos) {
                        if let Ok(found) = self.fold_block(
                            &opened,
                            spec,
                            rec.folder_id.as_deref(),
                            &rec.group_id,
                            &rec.author,
                        ) {
                            // A one-page spec's folded unit is
                            // the page's own wrapper (or a
                            // block the fold adopted for it):
                            // the index pins the page's
                            // standing home when the open
                            // resolved one, exactly as the
                            // ungrouped arm below does.
                            if spec.pages.len() == 1 && found.len() == 1 {
                                if let Some(p) = rec.pages.get(spec.pages[0]) {
                                    if p.home.is_some() {
                                        units.push(unit_of(p));
                                        continue;
                                    }
                                }
                            }
                            units.extend(found);
                        }
                    } else {
                        for i in &spec.pages {
                            if let Some(p) = rec.pages.get(*i) {
                                if p.split && !p.gone && self.get_unit(&p.unit_id).is_ok() {
                                    units.push(unit_of(p));
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(units)
    }

    /// The auto-detection marks a finished lazy import
    /// applied, read from its record at completion: the
    /// marks the open stage recorded per page — fresh
    /// pages' verdicts and known pages' re-check upgrades
    /// alike (user ruling 2026-12-03), so the completion
    /// summary's「自动标注」counts report a re-import's
    /// corrections too. Records written before the mark
    /// was stored re-derive fresh pages' marks from the
    /// persisted text (detection is a pure function of it).
    /// An explicit deck language (rec.lang) empties the
    /// whole deck's marks; a plan spec's own language gates
    /// its pages — the open gates, restated per page. Pages
    /// whose wrapper was deleted before their split (gone)
    /// landed nowhere and are not counted.
    fn lazy_lang_marks(&self, rec: &PendingImportRec) -> Vec<(String, usize)> {
        if rec.lang.is_some() {
            return Vec::new();
        }
        let mut codes: Vec<String> = Vec::new();
        for p in &rec.pages {
            if p.gone {
                continue;
            }
            let explicit = rec.blocks.as_ref().is_some_and(|bs| {
                bs.iter()
                    .any(|b| b.lang.is_some() && b.pages.contains(&p.index))
            });
            if explicit {
                continue;
            }
            let mark = p.detected_lang.clone().or_else(|| {
                if p.fresh {
                    self.auto_lang_for(&p.text, true, false)
                } else {
                    None
                }
            });
            if let Some(code) = mark {
                codes.push(code);
            }
        }
        lang_marks_of(codes.iter().map(|c| c.as_str()))
    }

    /// Split ONE page of a pending import (the background
    /// worker's unit of work, called in whatever priority order
    /// the client chooses): build just that page's fragment from
    /// the backed deck (`split_one` — no other page is touched),
    /// run the per-page half of the §3.1 gate (the fragment must
    /// be a valid one-slide package whose slide fingerprint is
    /// exactly the one the open pass listed for this position —
    /// a page that fails it is NOT admitted and the import is
    /// marked failed, like the deck-level gate does),
    /// register the page entity, and point the wrapper version
    /// at the entity's package: from here the page is a normal
    /// staged-import wrapper in every respect. Then advance
    /// (fold completed blocks; on the last page, the deck-level
    /// gate). A page whose wrapper unit was deleted before its
    /// turn is marked gone and skipped, never resurrected.
    /// Idempotent: an already-resolved page just advances.
    pub fn lazy_split_page(
        &self,
        pending_id: &str,
        index: usize,
    ) -> Result<LazySplitOutcome, String> {
        let mut rec = self
            .get_pending_import(pending_id)?
            .ok_or_else(|| "待分割记录不存在".to_string())?;
        if rec.state == "failed" {
            return Ok(LazySplitOutcome {
                pending_id: rec.id.clone(),
                index,
                split_count: rec.pages.iter().filter(|p| p.split || p.gone).count(),
                slide_count: rec.slide_count,
                grouped_units: Vec::new(),
                done: false,
                failed: true,
                error: rec.error.clone(),
                lang_marks: Vec::new(),
            });
        }
        if rec.state == "dup_hold" {
            // Held by the whole-deck duplicate gate: no page
            // advances until lazy_resolve_duplicate releases
            // or discards the deck. Report the standing counts
            // so a stray split call is a harmless no-op.
            return Ok(LazySplitOutcome {
                pending_id: rec.id.clone(),
                index,
                split_count: rec.pages.iter().filter(|p| p.split || p.gone).count(),
                slide_count: rec.slide_count,
                grouped_units: Vec::new(),
                done: false,
                failed: false,
                error: String::new(),
                lang_marks: Vec::new(),
            });
        }
        let resolved = rec
            .pages
            .get(index)
            .map(|p| p.split || p.gone)
            .ok_or_else(|| "页位越界".to_string())?;
        let (grouped_units, done) = if resolved {
            self.lazy_advance(&mut rec)?
        } else if self.get_unit(&rec.pages[index].unit_id).is_err() {
            rec.pages[index].gone = true;
            self.lazy_advance(&mut rec)?
        } else {
            let deck_bytes = self.file_get(&rec.deck_hash)?;
            let pkg = Package::load(&deck_bytes)?;
            let single = pptx::split_one(&pkg, index)?;
            let single_slides = pptx::slides(&single)?;
            if single_slides.len() != 1
                || single_slides[0].fingerprint != rec.pages[index].fp
            {
                // The per-page gate failed: the page is NOT
                // admitted, and the import is marked failed —
                // the same terminal handling as the deck-level
                // gate — instead of leaving the worker to retry
                // a page that can never pass.
                rec.state = "failed".to_string();
                rec.error = "拆分校验未通过：单页片段与源页不一致".to_string();
                (Vec::new(), false)
            } else {
                let single_bytes = single.to_bytes()?;
                let fp = rec.pages[index].fp.clone();
                let title = rec.pages[index].title.clone();
                let desc = rec.pages[index].desc.clone();
                let version_id = rec.pages[index].version_id.clone();
                let entity = self.register_page(&fp, &title, &desc, &single_bytes)?;
                self.set_version_fragment_hash(&version_id, &entity.hash)?;
                rec.pages[index].split = true;
                self.lazy_advance(&mut rec)?
            }
        };
        let failed = rec.state == "failed";
        let error = rec.error.clone();
        let split_count = rec.pages.iter().filter(|p| p.split || p.gone).count();
        let slide_count = rec.slide_count;
        let lang_marks = if done {
            self.lazy_lang_marks(&rec)
        } else {
            Vec::new()
        };
        if done {
            self.delete_pending_import(&rec.id)?;
        } else {
            self.update_pending_import(&rec)?;
        }
        Ok(LazySplitOutcome {
            pending_id: rec.id.clone(),
            index,
            split_count,
            slide_count,
            grouped_units,
            done,
            failed,
            error,
            lang_marks,
        })
    }

    /// Mark a pending import failed from OUTSIDE the split step
    /// itself: the client's split worker calls this after one
    /// page's split step has errored repeatedly (its retry cap),
    /// because `lazy_split_page` only self-marks the fingerprint
    /// gate — every other error propagates as Err, and a worker
    /// that merely retries a deterministically failing page
    /// would spin on it forever, silently starving the rest of
    /// the deck (diagnosis 2026-11-25, suspect 2). The terminal
    /// handling is exactly the fingerprint gate's: the row stays,
    /// marked failed with the error text, its already-split pages
    /// and folded blocks untouched; the user dismisses it via
    /// lazy-forget and may re-import the deck to heal. A record
    /// already failed keeps its original error.
    pub fn lazy_fail(
        &self,
        pending_id: &str,
        error: &str,
    ) -> Result<LazyState, String> {
        let mut rec = self
            .get_pending_import(pending_id)?
            .ok_or_else(|| "待分割记录不存在".to_string())?;
        if rec.state != "failed" {
            rec.state = "failed".to_string();
            rec.error = error.to_string();
            self.update_pending_import(&rec)?;
        }
        Ok(lazy_state_of(&rec))
    }

    /// The whole-deck duplicate decision (fingerprint dedup
    /// phase 1): a deck lazy_open held in state "dup_hold"
    /// because an existing index already carries its exact
    /// page sequence. `proceed = true` releases the hold —
    /// the row returns to "splitting" and the split worker
    /// drives it to completion (folds and the auto-built
    /// index included) through the ordinary split calls;
    /// the decision itself does no folding, so it stays a
    /// light state flip on whichever thread records it.
    /// `proceed = false` discards the import at the record
    /// level: the pending row is deleted, while the wrappers
    /// this open landed stay on the wall as ordinary
    /// one-page blocks — the same end state as dismissing a
    /// failed import; pages already in the library are never
    /// removed. Calling it on a row that is not held is a
    /// no-op reporting the row's current state.
    pub fn lazy_resolve_duplicate(
        &self,
        pending_id: &str,
        proceed: bool,
    ) -> Result<LazyState, String> {
        let mut rec = self
            .get_pending_import(pending_id)?
            .ok_or_else(|| "待分割记录不存在".to_string())?;
        if rec.state != "dup_hold" {
            return Ok(lazy_state_of(&rec));
        }
        if !proceed {
            self.delete_pending_import(&rec.id)?;
            rec.state = "discarded".to_string();
            return Ok(lazy_state_of(&rec));
        }
        rec.state = "splitting".to_string();
        self.update_pending_import(&rec)?;
        Ok(lazy_state_of(&rec))
    }

    /// Every pending import's current split state (the worker's
    /// work list and the client's resume source at startup).
    pub fn lazy_states(&self) -> Result<Vec<LazyState>, String> {
        let recs = self.list_pending_imports()?;
        let mut out = Vec::with_capacity(recs.len());
        for rec in &recs {
            let mut state = lazy_state_of(rec);
            if rec.state == "dup_hold" {
                // Re-derive the holding match from the row's
                // own page fingerprints, so a client that
                // restarted while the decision was outstanding
                // can present it again.
                let fps: Vec<String> = rec.pages.iter().map(|p| p.fp.clone()).collect();
                state.duplicate = self
                    .find_indexes_by_seq_fp(&crate::store::seq_fp_of_fps(&fps))
                    .ok()
                    .and_then(|mut m| if m.is_empty() { None } else { Some(m.remove(0)) });
            }
            out.push(state);
        }
        Ok(out)
    }
}
