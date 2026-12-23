//! Direct-construction show path （放映链路内化， user ruling
//! 2026-12-01: no parse-cache detour — build from the bottom).
//!
//! The byte road to a hosted show assembles the deck into a
//! whole PPTX (zip repack), writes it to disk and reads it back
//! (showroom door), base64-encodes it through the engine's
//! command layer, and re-parses the whole package — every time,
//! with every cache keyed on object addresses that change with
//! each parse (see qimu-internalize/DESIGN.md §1). That file
//! format is the interchange format for OTHER programs
//! (PowerPoint / WPS / the standalone DeckCraft app); this
//! software's own shows should never have paid it.
//!
//! This module is the internal road. A door that can resolve
//! its deck to local page entities produces a [`ShowDeckSpec`]
//! (ordered page entities + DB scripts + personalize values);
//! [`ShowModelStore`] — resident in the App for the process's
//! life — turns it into the show's `Presentation` directly:
//!
//! - L1: one import per page entity, keyed by the page's
//!   content fingerprint `fp` (the single-page package is the
//!   page's storage form; importing it is the only parse left,
//!   and it is paid once per page per process, shared by every
//!   deck that references the page).
//! - Merge: the fragments are joined at the model level with
//!   the editor's reuse remap discipline (media / masters /
//!   layouts / shape ids / links), minus the two reuse choices
//!   that would diverge from assembly: no rescaling (assembly
//!   keeps the base deck's size too) and no table-style
//!   reminting (assembly's shared-part rule keeps the BASE
//!   deck's table styles; later fragments' are dropped there,
//!   and dropped here).
//! - Notes and personalize are applied at the model level,
//!   replicating the byte road's applicability rules exactly
//!   (see `inject_notes` / `substitute_model`).
//! - One `deckcraft_format::repair` + media probe pass over
//!   the merged deck, mirroring the byte road's post-import
//!   order in `open_checked`.
//! - L2: the merged deck, keyed by content (page fingerprint
//!   sequence ‖ scripts digest ‖ personalize digest ‖ merger
//!   version). A repeat show adopts the SAME model — the same
//!   slide and media-byte Arcs — so the renderer's decode
//!   cache, keyed on byte-Arc identity, finally survives
//!   across shows. (The show layer's frame textures live in
//!   the per-show `Show` state and stay per-show; content-
//!   keying them is the fork-side P3 item, out of this line.)
//!
//! The result is adopted into the show's session with
//! `add_opened` (hosted_show::HostedShow::start_direct): no
//! assembled bytes, no file, no base64, no whole-deck parse.
//!
//! Fallback discipline: any page that fails to import, any
//! merge refusal, any model the guest will not start on —
//! the WHOLE deck falls back to the byte road, never a mix,
//! and the fallback leaves a trace (stats counter + perf log
//! + eprintln). Decks with no local page entities (server
//! exports, organization decks) never enter this road at all;
//! their doors resolve no spec and run the byte road exactly
//! as before.
//!
//! THE SWITCH: the direct path is the DEFAULT road (user
//! ruling 2026-12-01: the dual-path render-diff gate is
//! dropped — direct construction IS the rendering path,
//! and the comparison harness was removed with the gate).
//! The env var survives only as an ops kill switch in the
//! OFF direction: `QIMU_DIRECT_SHOW=0` disables the direct
//! path and sends every door back to the byte road; unset,
//! or any other value, keeps it on.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use deckcraft_model::text::{Action, Hyperlink, RunKind, RunProps, TextBody};
use deckcraft_model::{
    LayoutId, Master, MasterId, MediaId, Presentation, Shape, ShapeId, ShapeKind, SlideId,
};

/// Merger behaviour version, a component of every L2 deck
/// key: bump it whenever the merge / notes / personalize
/// code below changes semantics, so a model cached under
/// old rules can never be adopted under new ones.
pub const MERGER_VERSION: u32 = 2;

/// L1 page-model budget (design §2.2 default): summed media
/// bytes of the cached page fragments; LRU past this.
const L1_MEDIA_BUDGET: usize = 96 << 20;
const L1_PAGE_LIMIT: usize = 192;
/// L2 whole-deck budget (design §2.2 default): most recent
/// decks kept.
const L2_DECK_KEEP: usize = 1;

/// The direct path's master switch (see the module doc:
/// default ON since the 2026-12-01 ruling; the env var
/// is an ops kill switch only — `QIMU_DIRECT_SHOW=0`
/// turns the direct path off, anything else leaves it
/// on).
pub fn direct_show_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("QIMU_DIRECT_SHOW")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// One page of a show, resolved to its local page entity:
/// the entity id and its package content hash (the L1 key),
/// plus a lazy reader for the entity's single-page package.
/// The bytes load on first use and are shared by clones:
/// a repeat play whose page models (L1/L2) and preflight
/// findings are already cached never reads, reassembles or
/// re-hashes a single package (2026-12-23 startup fix —
/// the eager read paid recipe assembly + SHA-256 verify
/// per page before the cache lookup could even run).
#[derive(Clone)]
pub struct SpecPage {
    pub page_id: String,
    pub fp: String,
    load: std::sync::Arc<PageLoad>,
}

struct PageLoad {
    reader: qimu_core::store_files::FileReader,
    bytes: std::sync::OnceLock<Result<Vec<u8>, String>>,
}

impl SpecPage {
    pub fn new(
        page_id: String,
        fp: String,
        reader: qimu_core::store_files::FileReader,
    ) -> Self {
        SpecPage {
            page_id,
            fp,
            load: std::sync::Arc::new(PageLoad {
                reader,
                bytes: std::sync::OnceLock::new(),
            }),
        }
    }

    /// The package bytes, read (and verified by the store)
    /// once, on whichever seat first needs them: the
    /// preflight on a findings-cache miss, or the importer
    /// on an L1 miss.
    pub fn package(&self) -> Result<&[u8], String> {
        self.load
            .bytes
            .get_or_init(|| self.load.reader.read())
            .as_deref()
            .map_err(|e| e.clone())
    }

    /// Stored package size without reading it (speculative
    /// budget accounting); `None` when a part is missing.
    pub fn stored_size(&self) -> Option<u64> {
        self.load.reader.stored_size()
    }
}

/// A deck resolved for direct construction: the ordered
/// page entities, the per-page speaker scripts (DB current
/// values, aligned with `pages`; an empty entry leaves the
/// page's own notes untouched, exactly as the byte road
/// skips empty scripts), and the personalize values when
/// the resolving door personalizes (showroom / index doors;
/// content-block versions never personalize, exactly as
/// `assemble_version_deck` runs none).
#[derive(Clone)]
pub struct ShowDeckSpec {
    pub pages: Vec<SpecPage>,
    pub scripts: Vec<String>,
    pub personalize: Option<BTreeMap<String, String>>,
}

impl ShowDeckSpec {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The same spec reduced to one page (the single-page
    /// doors): the page, its script, the same personalize
    /// values.
    pub fn single_page(&self, pos: usize) -> Option<ShowDeckSpec> {
        let page = self.pages.get(pos)?.clone();
        let script = self.scripts.get(pos).cloned().unwrap_or_default();
        Some(ShowDeckSpec {
            pages: vec![page],
            scripts: vec![script],
            personalize: self.personalize.clone(),
        })
    }

    fn deck_key(&self) -> DeckKey {
        let fps: Vec<String> = self.pages.iter().map(|p| p.fp.clone()).collect();
        let script_parts: Vec<&[u8]> = self.scripts.iter().map(|s| s.as_bytes()).collect();
        let scripts_hash = fnv128(0x53, &script_parts);
        let pers_hash = match &self.personalize {
            Some(values) => {
                let mut parts: Vec<&[u8]> = Vec::with_capacity(values.len() * 2);
                for (k, v) in values {
                    parts.push(k.as_bytes());
                    parts.push(v.as_bytes());
                }
                fnv128(0x50, &parts)
            }
            None => (0, 0),
        };
        DeckKey {
            fps,
            scripts_hash,
            pers_hash,
            merger: MERGER_VERSION,
        }
    }
}

/// The L2 key: the page sequence is compared exactly (the
/// fingerprints are the pages' content identities); the
/// scripts and personalize values ride as digests — a
/// script edit or a profile change is a different deck.
#[derive(Clone, PartialEq, Eq, Hash)]
struct DeckKey {
    fps: Vec<String>,
    scripts_hash: (u64, u64),
    pers_hash: (u64, u64),
    merger: u32,
}

/// FNV-1a over length-prefixed parts, two lanes (the second
/// walks the parts in reverse under a different seed), as a
/// cache digest. Not a security hash — the L2 key also
/// compares the fingerprint sequence exactly, so a digest
/// collision alone cannot adopt the wrong deck.
fn fnv128(tag: u8, parts: &[&[u8]]) -> (u64, u64) {
    let mut h1: u64 = 0xcbf29ce484222325 ^ (tag as u64).wrapping_mul(0x9e3779b97f4a7c15);
    let mut h2: u64 = 0x84222325cbf29ce4 ^ (tag as u64).wrapping_mul(0xc2b2ae3d27d4eb4f);
    for part in parts {
        let len = (part.len() as u64).to_le_bytes();
        for b in len.iter().chain(part.iter()) {
            h1 ^= *b as u64;
            h1 = h1.wrapping_mul(0x100000001b3);
        }
        for b in len.iter().rev().chain(part.iter().rev()) {
            h2 ^= *b as u64;
            h2 = h2.wrapping_mul(0x100000001b3);
        }
    }
    (h1, h2)
}

/// What a direct build lost, in the byte road's own terms
/// (its `Damage` out of `open_checked`): slides the
/// importer could not read, and import warnings. Damaged
/// media is a native-format concept the PPTX road never
/// produces, so it stays zero here; missing fonts are
/// counted by `add_opened` at adoption (hosted_show reads
/// them back from the adopted document).
#[derive(Debug, Default, Clone, Copy)]
pub struct BuildDamage {
    pub lost_slides: usize,
    pub damaged_media: usize,
    pub import_warnings: usize,
    /// Non-empty DB scripts for pages whose package carries
    /// no notes slide: the byte road drops those too
    /// (`set_notes_text` returns false and the script never
    /// reaches the deck). Counted for observability only —
    /// the show proceeds identically on both roads.
    pub dropped_scripts: usize,
}

/// Cumulative counters for the direct road, surfaced in
/// the perf log lines (the fallback count is the one to
/// watch: it should stay at zero on local decks).
#[derive(Debug, Default, Clone, Copy)]
pub struct DirectStats {
    pub builds: u64,
    pub l2_hits: u64,
    pub l1_hits: u64,
    pub l1_misses: u64,
    pub fallbacks: u64,
}

/// One page's import result (L1 entry), UNREPAIRED:
/// repair runs once on the merged deck, mirroring the
/// byte road's single post-import repair pass.
struct PageFragment {
    pres: Presentation,
    lost: usize,
    warnings: usize,
    /// Media bytes held (L1 budget accounting).
    media_bytes: usize,
}

/// The resident model store (App-held, process lifetime):
/// L1 page models by fingerprint, L2 whole decks by
/// content key. See the module doc for the discipline.
#[derive(Clone)]
pub struct ShowModelStore {
    l1: HashMap<String, Arc<PageFragment>>,
    l1_order: VecDeque<String>,
    l1_bytes: usize,
    l2: Vec<(DeckKey, Arc<Presentation>, BuildDamage)>,
    pub stats: DirectStats,
}

impl Default for ShowModelStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ShowModelStore {
    pub fn new() -> Self {
        ShowModelStore {
            l1: HashMap::new(),
            l1_order: VecDeque::new(),
            l1_bytes: 0,
            l2: Vec::new(),
            stats: DirectStats::default(),
        }
    }

    pub fn has_cached_models(&self) -> bool {
        !self.l1.is_empty() || !self.l2.is_empty()
    }

    pub fn release_cached_models(&mut self) {
        if self.has_cached_models() {
            self.l1.clear();
            self.l1_order.clear();
            self.l1_bytes = 0;
            self.l2.clear();
        }
    }

    /// Build (or fetch from L2) the show's document model
    /// for `spec`. `Err` = the direct road cannot carry
    /// this deck (a page failed to import, a merge step
    /// refused, a personalize token had no value): the
    /// caller falls back to the byte road for the WHOLE
    /// deck — never a mix.
    pub fn build(
        &mut self,
        spec: &ShowDeckSpec,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Arc<Presentation>, BuildDamage), String> {
        let t0 = Instant::now();
        let key = spec.deck_key();
        if let Some((_, pres, dmg)) = self.l2.iter().find(|(k, _, _)| *k == key) {
            let (pres, dmg) = (pres.clone(), *dmg);
            self.stats.l2_hits += 1;
            crate::perf_log(&format!(
                "show.direct l2_hit pages={} ms={}",
                spec.page_count(),
                t0.elapsed().as_millis()
            ));
            return Ok((pres, dmg));
        }
        // Resolve every page to its imported fragment (L1).
        let resolved = self.resolve_fragments(&spec.pages, cancelled)?;
        let mut frags: Vec<Arc<PageFragment>> = Vec::with_capacity(spec.pages.len());
        let mut kept: Vec<usize> = Vec::new();
        let mut damage = BuildDamage::default();
        for (pos, frag) in resolved.into_iter().enumerate() {
            damage.import_warnings += frag.warnings;
            if frag.lost > 0 {
                // The importer could not read this page's
                // slide: the byte road drops it from the
                // deck the same way (its notes drop with
                // it) and counts it in the damage note.
                damage.lost_slides += frag.lost;
                continue;
            }
            kept.push(pos);
            frags.push(frag);
        }
        if frags.is_empty() {
            return Err(crate::tr("没有可放映的页面").into());
        }
        let pres_refs: Vec<&Presentation> = frags.iter().map(|f| &f.pres).collect();
        let mut doc = merge_pages(&pres_refs, cancelled)?;
        let kept_scripts: Vec<&str> = kept
            .iter()
            .map(|&p| spec.scripts.get(p).map(String::as_str).unwrap_or(""))
            .collect();
        inject_notes(&mut doc, &kept_scripts, &mut damage);
        if let Some(values) = &spec.personalize {
            let missing = substitute_model(&mut doc, values);
            if !missing.is_empty() {
                // The resolving door already refused on this
                // exact verdict (its token scan runs over the
                // packages); reaching here means the model
                // walk found a token the XML scan could not
                // see. Refuse the build — the caller's byte
                // road produces its own verdict, unchanged.
                return Err(format!(
                    "直构占位替换发现无值字段：{}",
                    missing.join("、")
                ));
            }
        }
        deckcraft_format::repair(&mut doc);
        probe_clips(&mut doc);
        doc.fix_next_id();
        let pres = Arc::new(doc);
        self.l2.push((key, pres.clone(), damage));
        while self.l2.len() > L2_DECK_KEEP {
            self.l2.remove(0);
        }
        self.stats.builds += 1;
        crate::perf_log(&format!(
            "show.direct build pages={} kept={} lost={} dropped_scripts={} ms={}",
            spec.page_count(),
            kept.len(),
            damage.lost_slides,
            damage.dropped_scripts,
            t0.elapsed().as_millis()
        ));
        Ok((pres, damage))
    }

    /// Whether `build` would answer from L2 at once; the
    /// early first-frame preview is pointless then (the
    /// landing is already imminent) and its gate imports
    /// would only delay it.
    pub fn deck_cached(&self, spec: &ShowDeckSpec) -> bool {
        let key = spec.deck_key();
        self.l2.iter().any(|(k, _, _)| *k == key)
    }

    /// First-frame gate (user ruling 2026-12-23, supersedes
    /// the black wait): may the start page's cached
    /// thumbnail be presented fullscreen while the rest of
    /// the deck still loads? Returns the start slide's size
    /// when yes. The minimal load is the fragments up to
    /// the start page — they are build work anyway and stay
    /// in L1 for the merge — because a lost page before the
    /// start would shift which slide actually opens, and
    /// the start slide itself must render exactly as the
    /// thumbnail shows it: no animation step, transition,
    /// media poster, GIF or personalized substitution may
    /// be waiting behind the picture. Anything else keeps
    /// the host page up until the guest adopts.
    pub fn start_preview_slide_size(
        &mut self,
        spec: &ShowDeckSpec,
        from: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(f64, f64)> {
        if spec.personalize.is_some() || spec.pages.is_empty() {
            return None;
        }
        let from = from.min(spec.pages.len() - 1);
        let frags = self.resolve_fragments(&spec.pages[..=from], cancelled).ok()?;
        if frags.iter().any(|f| f.lost > 0) {
            return None;
        }
        let start = &frags[from].pres;
        let slide = start.slides.first()?;
        if start.slides.len() != 1
            || !slide.animations.is_empty()
            || slide.transition.is_some()
            || !deckcraft_ui_egui::media::slide_media(start, 0).is_empty()
            || start
                .media
                .iter()
                .any(|m| m.content_type.eq_ignore_ascii_case("image/gif"))
        {
            return None;
        }
        Some((start.slide_size.width, start.slide_size.height))
    }

    /// Resolve pages to imported fragments, in page order.
    /// L1 hits answer at once; misses import on scoped
    /// worker threads (2026-12-23 load speedup: the cold
    /// build's dominant segment is the per-page package
    /// read + import, and the pages are independent —
    /// `import_report` is a pure function of the package
    /// bytes, the wrapper holds no globals, and the
    /// compiler's Send/Sync bounds on the shared page and
    /// the returned fragment are the thread-safety proof
    /// available here). Repeated pages import once. L1
    /// insertion stays in page order so eviction order is
    /// unchanged, successful imports are cached even when
    /// a sibling fails, and the error returned is the
    /// first failing page's, exactly as the serial walk
    /// reported it.
    fn resolve_fragments(
        &mut self,
        pages: &[SpecPage],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Arc<PageFragment>>, String> {
        let mut slots: Vec<Option<Arc<PageFragment>>> = vec![None; pages.len()];
        let mut misses: Vec<&SpecPage> = Vec::new();
        let mut miss_seen: HashMap<&str, ()> = HashMap::new();
        for (pos, page) in pages.iter().enumerate() {
            if cancelled() {
                return Err(crate::tr("放映已取消").into());
            }
            if let Some(frag) = self.l1_get(&page.fp) {
                self.stats.l1_hits += 1;
                slots[pos] = Some(frag);
            } else if miss_seen.insert(page.fp.as_str(), ()).is_some() {
                // Same page again in one deck: the serial
                // walk counted the repeat as an L1 hit.
                self.stats.l1_hits += 1;
            } else {
                self.stats.l1_misses += 1;
                misses.push(page);
            }
        }
        if misses.is_empty() {
            return Ok(slots.into_iter().map(Option::unwrap).collect());
        }
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 4);
        let imported: Vec<Result<Arc<PageFragment>, String>> =
            if misses.len() < 4 || workers < 2 {
                misses.iter().map(|page| import_page(page)).collect()
            } else {
                // Strided assignment: page costs vary with
                // media weight, and neighbours in a deck
                // tend to resemble each other.
                let mut out: Vec<Option<Result<Arc<PageFragment>, String>>> =
                    (0..misses.len()).map(|_| None).collect();
                std::thread::scope(|scope| {
                    let handles: Vec<_> = (0..workers)
                        .map(|w| {
                            let misses = &misses;
                            scope.spawn(move || {
                                (w..misses.len())
                                    .step_by(workers)
                                    .map(|i| (i, import_page(misses[i])))
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect();
                    for handle in handles {
                        for (i, result) in
                            handle.join().expect("show page import worker panicked")
                        {
                            out[i] = Some(result);
                        }
                    }
                });
                out.into_iter().map(Option::unwrap).collect()
            };
        let mut first_error: Option<String> = None;
        let mut by_fp: HashMap<&str, Arc<PageFragment>> = HashMap::new();
        for (page, result) in misses.iter().zip(imported) {
            match result {
                Ok(frag) => {
                    let frag = self.l1_put(page.fp.clone(), frag);
                    by_fp.insert(page.fp.as_str(), frag);
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        if let Some(e) = first_error {
            return Err(e);
        }
        for (pos, page) in pages.iter().enumerate() {
            if slots[pos].is_none() {
                slots[pos] = by_fp.get(page.fp.as_str()).cloned();
            }
        }
        Ok(slots.into_iter().map(Option::unwrap).collect())
    }

    /// Merge another store's cached models into this one.
    /// L1 entries are content-addressed, so keeping both
    /// sides' work is always valid. L2 is not symmetric:
    /// with L2_DECK_KEEP = 1, pushing a harvested clone's
    /// deck evicts whatever this store held, so the two
    /// callers must not share one rule. `fresh` is a
    /// pending show landing successfully — the other
    /// store's last L2 entry is the deck just built (or
    /// L2-hit) for the show now starting, the most recent
    /// use there is, and it takes the slot. A harvest
    /// (`fresh = false`: a standing preload dropped
    /// because its target/stamp moved, or a landing that
    /// failed) carries a clone taken at spawn time; its
    /// L2 may be strictly older than this store's, so it
    /// only fills an empty slot and never evicts a newer
    /// deck the main store built meanwhile.
    pub fn absorb(&mut self, other: ShowModelStore, fresh: bool) {
        for (fp, frag) in other.l1 {
            if !self.l1.contains_key(&fp) {
                self.l1_put(fp, frag);
            }
        }
        if fresh {
            if let Some(entry) = other.l2.into_iter().last() {
                self.l2.clear();
                self.l2.push(entry);
            }
        } else if self.l2.is_empty() {
            if let Some(entry) = other.l2.into_iter().last() {
                self.l2.push(entry);
            }
        }
    }

    fn l1_get(&mut self, fp: &str) -> Option<Arc<PageFragment>> {
        let frag = self.l1.get(fp)?.clone();
        if let Some(pos) = self.l1_order.iter().position(|f| f == fp) {
            self.l1_order.remove(pos);
            self.l1_order.push_back(fp.to_string());
        }
        Some(frag)
    }

    fn l1_put(&mut self, fp: String, frag: Arc<PageFragment>) -> Arc<PageFragment> {
        if let Some(old) = self.l1.insert(fp.clone(), frag.clone()) {
            self.l1_bytes = self.l1_bytes.saturating_sub(old.media_bytes);
            // A re-put is a use: move the key to the back so
            // the eviction below cannot take the entry this
            // very call just refreshed.
            if let Some(pos) = self.l1_order.iter().position(|f| f == &fp) {
                self.l1_order.remove(pos);
            }
            self.l1_order.push_back(fp);
        } else {
            self.l1_order.push_back(fp);
        }
        self.l1_bytes += frag.media_bytes;
        // The len > 1 guard keeps a single oversized page
        // resident (soft overflow, the texture caches'
        // rule): without it a page whose media alone
        // exceeds the budget evicted itself on insert and
        // every show of it re-imported from cold.
        while (self.l1_bytes > L1_MEDIA_BUDGET || self.l1_order.len() > L1_PAGE_LIMIT)
            && self.l1_order.len() > 1
        {
            let Some(old_fp) = self.l1_order.pop_front() else {
                break;
            };
            if let Some(old) = self.l1.remove(&old_fp) {
                self.l1_bytes = self.l1_bytes.saturating_sub(old.media_bytes);
            }
        }
        frag
    }
}

/// Import one page entity's single-page package. The
/// import report's lost/warning lists ride along (the
/// merged deck's damage note is their sum, as the byte
/// road's whole-deck report is its own).
fn import_page(page: &SpecPage) -> Result<Arc<PageFragment>, String> {
    let (pres, lost, warnings) = deckcraft_pptx::import_report(page.package()?)
        .map_err(|e| format!("页 {} 导入失败：{e}", page.page_id))?;
    let media_bytes = pres.media.iter().map(|m| m.data.len()).sum();
    Ok(Arc::new(PageFragment {
        pres,
        lost: lost.len(),
        warnings: warnings.len(),
        media_bytes,
    }))
}

// ---------------------------------------------------------------------------
// The merger. The first fragment is the base — its slide
// size, masters, theme, table styles, notes master and
// scaffolding win, exactly as `qimu_core::assemble` keeps
// the first fragment's. Every later fragment contributes
// its one slide plus the master chain that slide hangs
// from, remapped into the base's id space. The remap
// discipline is the editor's slide-reuse one (engine
// cmd/reuse.rs, keep-formatting road), re-derived here
// against the public model APIs because the original is
// `pub(crate)` inside the engine; the two places where
// reuse's choices would diverge from assembly are NOT
// carried over: no shape rescaling to the destination
// size (assembly does not rescale either — a mixed-size
// sequence renders under the base size on both roads),
// and no table-style reminting on GUID collision
// (assembly's shared-part rule keeps the base's table
// styles and drops the fragments'; a merged slide here
// keeps its style id and resolves against the base's
// definitions, as it does after a byte-road import).
// ---------------------------------------------------------------------------

fn alloc(doc: &mut Presentation) -> Result<u32, String> {
    doc.alloc_id()
        .ok_or_else(|| "编号空间耗尽，无法直构".to_string())
}

fn merge_pages(frags: &[&Presentation], cancelled: &dyn Fn() -> bool) -> Result<Presentation, String> {
    // The first fragment seeds the deck. Validate it too, or a multi-slide
    // package in position zero silently adds slides and shifts all notes.
    for src in frags {
        if src.slides.len() != 1 {
            return Err(format!(
                "单页包解析出 {} 页，无法直构",
                src.slides.len()
            ));
        }
    }
    let mut doc = (*frags.first().ok_or(crate::tr("没有可放映的页面"))?).clone();
    doc.fix_next_id();
    for src in &frags[1..] {
        if cancelled() { return Err(crate::tr("放映已取消").into()); }
        merge_one(&mut doc, src)?;
    }
    Ok(doc)
}

fn merge_one(doc: &mut Presentation, src: &Presentation) -> Result<(), String> {
    let slide = src.slides[0].as_ref().clone();
    // Media first: the masters and the slide both point
    // into it. Match add_media's exact-byte dedup, but keep the
    // original Arc for a new media item instead of copying the payload.
    let mut media_map: HashMap<MediaId, MediaId> = HashMap::new();
    for item in &src.media {
        if media_map.contains_key(&item.id) {
            continue;
        }
        let existing = if item.link.is_none() {
            doc.media.iter().find(|m| m.data == item.data).map(|m| m.id)
        } else {
            None
        };
        let new = if let Some(id) = existing {
            id
        } else {
            let mut copy = item.clone();
            copy.id = MediaId(alloc(doc)?);
            let id = copy.id;
            doc.media.push(copy);
            id
        };
        media_map.insert(item.id, new);
    }
    // Embedded fonts: later fragments' lists join too (media remapped), or only the
    // first fragment's embedded faces would ever install for the show.
    for ef in &src.embedded_fonts {
        let mut ef = ef.clone();
        for slot in [&mut ef.regular, &mut ef.bold, &mut ef.italic, &mut ef.bold_italic] {
            if let Some(id) = slot {
                *id = media_map.get(id).copied().unwrap_or(*id);
            }
        }
        if !doc.embedded_fonts.iter().any(|x| x.typeface == ef.typeface && x.faces() == ef.faces()) {
            doc.embedded_fonts.push(ef);
        }
    }
    // The fragment's masters (with their layouts), each
    // under fresh ids, once per fragment — assembly
    // imports every fragment's master chain the same way.
    let mut layout_map: HashMap<LayoutId, LayoutId> = HashMap::new();
    for m in &src.masters {
        let imported = import_master(doc, m, &media_map, &mut layout_map)?;
        doc.masters.push(Arc::new(imported));
    }
    // The slide itself: media remapped, shapes renumbered
    // (animations, triggers and connector ends follow),
    // layout pointed at its imported copy, slide-internal
    // links pointed at the copy.
    let mut sl = slide;
    deckcraft_engine::media_refs::visit_mut::slide(&mut sl, &mut remap_media(&media_map));
    let shape_map = renumber_shapes(doc, &mut sl.shapes)?;
    for a in &mut sl.animations {
        a.shape = shape_map.get(&a.shape).copied().unwrap_or(a.shape);
        a.trigger = a.trigger.map(|t| shape_map.get(&t).copied().unwrap_or(t));
    }
    sl.layout = match layout_map.get(&sl.layout) {
        Some(l) => *l,
        None => matching_layout(doc, src, &sl),
    };
    let old_id = sl.id;
    sl.id = SlideId(alloc(doc)?);
    let mut slide_map: HashMap<SlideId, SlideId> = HashMap::new();
    slide_map.insert(old_id, sl.id);
    relink_shapes(&mut sl.shapes, &slide_map);
    relink_text(&mut sl.notes, &slide_map);
    doc.slides.push(Arc::new(sl));
    Ok(())
}

/// A copy of `src`'s master `m` ready to join `doc`: its
/// media remapped, fresh master / layout / shape ids.
/// `layout_map` gains each source layout id → its copy's.
fn import_master(
    doc: &mut Presentation,
    m: &Master,
    media_map: &HashMap<MediaId, MediaId>,
    layout_map: &mut HashMap<LayoutId, LayoutId>,
) -> Result<Master, String> {
    let mut m = m.clone();
    deckcraft_engine::media_refs::visit_mut::master(&mut m, &mut remap_media(media_map));
    m.id = MasterId(alloc(doc)?);
    renumber_shapes(doc, &mut m.shapes)?;
    for l in &mut m.layouts {
        let new = LayoutId(alloc(doc)?);
        layout_map.insert(l.id, new);
        l.id = new;
        renumber_shapes(doc, &mut l.shapes)?;
    }
    Ok(m)
}

/// Point every media id at its copy in the destination.
fn remap_media(map: &HashMap<MediaId, MediaId>) -> impl FnMut(&mut MediaId) + '_ {
    move |id: &mut MediaId| {
        if let Some(to) = map.get(id) {
            *id = *to;
        }
    }
}

/// Fresh shape ids for `shapes` (groups included), and
/// the old → new map; connector ends are pointed at the
/// renumbered shapes. Mirrors the editor's `reid` +
/// connector pass in slide reuse.
fn renumber_shapes(
    doc: &mut Presentation,
    shapes: &mut [Shape],
) -> Result<HashMap<ShapeId, ShapeId>, String> {
    let mut old: Vec<ShapeId> = Vec::new();
    deckcraft_model::walk(shapes, &mut |sh, _| old.push(sh.id));
    let mut map: HashMap<ShapeId, ShapeId> = HashMap::with_capacity(old.len());
    for id in old {
        map.insert(id, ShapeId(alloc(doc)?));
    }
    fn apply(shapes: &mut [Shape], map: &HashMap<ShapeId, ShapeId>) {
        for sh in shapes {
            if let Some(n) = map.get(&sh.id) {
                sh.id = *n;
            }
            if let Some(children) = sh.children_mut() {
                apply(children, map);
            }
        }
    }
    apply(shapes, &map);
    remap_connectors(shapes, &map);
    Ok(map)
}

/// Point connector ends at the renumbered shapes.
fn remap_connectors(shapes: &mut [Shape], map: &HashMap<ShapeId, ShapeId>) {
    for sh in shapes {
        if let ShapeKind::Connector { start, end } = &mut sh.kind {
            for c in [start, end] {
                if let Some((id, _)) = c.as_mut() {
                    *id = map.get(id).copied().unwrap_or(*id);
                }
            }
        }
        if let Some(children) = sh.children_mut() {
            remap_connectors(children, map);
        }
    }
}

/// The destination layout for a slide whose layout was
/// not imported with it (a corrupt fragment whose layout
/// names no master in the fragment): same name, else
/// same kind, else the first — the reuse road's rule.
fn matching_layout(doc: &Presentation, src: &Presentation, slide: &deckcraft_model::Slide) -> LayoutId {
    let (name, kind) = src
        .layout(slide.layout)
        .map(|(_, l)| (l.name.clone(), l.kind))
        .unwrap_or_else(|| (String::new(), Default::default()));
    let all = || doc.masters.iter().flat_map(|m| m.layouts.iter());
    all()
        .find(|l| !name.is_empty() && l.name.eq_ignore_ascii_case(&name))
        .or_else(|| all().find(|l| l.kind == kind))
        .or_else(|| all().next())
        .map(|l| l.id)
        .unwrap_or_default()
}

/// Point a link to a merged slide at its copy (`map`:
/// source → destination, this fragment's own slide only —
/// a link to a slide of the source deck that is not in
/// this fragment named nothing the fragment's import
/// could resolve either, and passes through unchanged,
/// as it does in slide reuse).
fn relink(h: &mut Option<Hyperlink>, map: &HashMap<SlideId, SlideId>) {
    let Some(h) = h else {
        return;
    };
    if let Action::Slide { slide } = &mut h.action {
        *slide = map.get(slide).copied().unwrap_or(*slide);
    }
    if let Some(z) = &mut h.zoom_return {
        *z = map.get(z).copied().unwrap_or(*z);
    }
}

fn relink_run(r: &mut RunProps, map: &HashMap<SlideId, SlideId>) {
    relink(&mut r.link, map);
    relink(&mut r.hover, map);
}

fn relink_text(t: &mut TextBody, map: &HashMap<SlideId, SlideId>) {
    for lv in t.list_style.levels.iter_mut().flatten() {
        relink_run(&mut lv.run, map);
    }
    for p in &mut t.paragraphs {
        relink_run(&mut p.def_props, map);
        relink_run(&mut p.end_props, map);
        for r in &mut p.runs {
            relink_run(&mut r.props, map);
        }
    }
}

fn relink_shapes(shapes: &mut [Shape], map: &HashMap<SlideId, SlideId>) {
    for sh in shapes {
        relink(&mut sh.click, map);
        relink(&mut sh.hover, map);
        if let Some(t) = &mut sh.text {
            relink_text(t, map);
        }
        if let ShapeKind::Table(t) = &mut sh.kind {
            for c in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                relink_text(&mut c.text, map);
            }
        }
        if let Some(ch) = sh.children_mut() {
            relink_shapes(ch, map);
        }
    }
}

// ---------------------------------------------------------------------------
// Notes at the model level. The byte road writes the DB
// script into the assembled package's notes slide
// (`qimu_core::pptx::set_notes_text`) and the importer
// reads it back as the slide's notes TextBody. Two of
// that road's applicability rules are replicated exactly:
// a script is written only when it is non-empty (an empty
// DB script leaves the page package's own notes in the
// deck, stale or not), and only when the slide HAS a
// notes slide to write into (set_notes_text returns false
// otherwise and the script is dropped). The text shape is
// the model's own plain-text constructor — one paragraph
// per line, as the XML writer emits one paragraph per
// line and the parser reads them back so.
// ---------------------------------------------------------------------------

fn inject_notes(doc: &mut Presentation, scripts: &[&str], damage: &mut BuildDamage) {
    for (i, script) in scripts.iter().enumerate() {
        if script.is_empty() {
            continue;
        }
        let Some(arc) = doc.slides.get_mut(i) else {
            break;
        };
        let slide = Arc::make_mut(arc);
        if slide.has_notes_slide {
            slide.notes = TextBody::from_text(script);
        } else {
            damage.dropped_scripts += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Personalize at the model level: `qimu_core::personalize::
// substitute` over the merged deck's slides, with the
// same coverage the XML road has — slide parts only
// (never layouts, masters or notes), and inside a slide
// every text run. In the model that is: every shape's
// text body and every table cell's, recursively through
// groups; chart internals are NOT covered (they live in
// their own package parts on the XML road, outside the
// slide parts the scan reads — a known coverage boundary,
// shared with the byte road).
// A token must sit inside a single run, as on the XML
// road; runs of kind Text and Field carry `<a:t>` text
// there, Break/Math do not. The value goes in raw where
// the XML road inserts it escaped — the parser unescapes
// it back to the same string.
// ---------------------------------------------------------------------------

fn substitute_model(doc: &mut Presentation, values: &BTreeMap<String, String>) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for arc in &mut doc.slides {
        let slide = Arc::make_mut(arc);
        substitute_shapes(&mut slide.shapes, values, &mut missing);
    }
    missing.sort();
    missing.dedup();
    missing
}

fn substitute_shapes(
    shapes: &mut [Shape],
    values: &BTreeMap<String, String>,
    missing: &mut Vec<String>,
) {
    for sh in shapes {
        if let Some(t) = &mut sh.text {
            substitute_text(t, values, missing);
        }
        if let ShapeKind::Table(table) = &mut sh.kind {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    substitute_text(&mut cell.text, values, missing);
                }
            }
        }
        if let Some(children) = sh.children_mut() {
            substitute_shapes(children, values, missing);
        }
    }
}

fn substitute_text(t: &mut TextBody, values: &BTreeMap<String, String>, missing: &mut Vec<String>) {
    for p in &mut t.paragraphs {
        for r in &mut p.runs {
            if matches!(r.kind, RunKind::Text | RunKind::Field { .. }) {
                r.text = replace_tokens(&r.text, values, missing);
            }
        }
    }
}

/// `personalize::replace_in_run`, at the model level.
fn replace_tokens(
    run: &str,
    values: &BTreeMap<String, String>,
    missing: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(run.len());
    let mut rest = run;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let tok = after[..end].trim();
                out.push_str(&rest[..start]);
                if let Some(v) = values.get(tok) {
                    out.push_str(v);
                } else {
                    out.push_str(&rest[start..start + 2 + end + 2]);
                    if !tok.is_empty() && !missing.contains(&tok.to_string()) {
                        missing.push(tok.to_string());
                    }
                }
                rest = &after[end + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Media probing: the byte road fills each clip's length
// and picture size from its bytes after import
// (`probe_clips` in the engine's file commands — a
// `.pptx` doesn't store them). Ported verbatim against
// the public media API, run on the merged deck in the
// same position (after repair, as `open_checked` does).
// ---------------------------------------------------------------------------

fn probe_clips(p: &mut Presentation) {
    fn rec(
        shapes: &mut [Shape],
        media: &[deckcraft_model::MediaItem],
        probed: &mut HashMap<MediaId, Option<deckcraft_media::MediaInfo>>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }
        for s in shapes {
            if let ShapeKind::Media(m) = &mut s.kind {
                if m.duration_ms == 0 || (m.width == 0 && m.height == 0) {
                    let info = probed.entry(m.media).or_insert_with(|| {
                        media
                            .iter()
                            .find(|i| i.id == m.media)
                            .and_then(|i| deckcraft_media::probe_headers(&i.data).ok())
                    });
                    if let Some(info) = info {
                        if m.duration_ms == 0 {
                            m.duration_ms = info.duration_ms.min(u32::MAX as u64) as u32;
                        }
                        if m.width == 0 && m.height == 0 {
                            if let Some(v) = &info.video {
                                m.width = v.width;
                                m.height = v.height;
                            }
                        }
                    }
                }
            }
            if let Some(children) = s.children_mut() {
                rec(children, media, probed, depth + 1);
            }
        }
    }
    let mut probed = HashMap::new();
    for slide in &mut p.slides {
        rec(&mut Arc::make_mut(slide).shapes, &p.media, &mut probed, 0);
    }
}

#[cfg(test)]
mod show_merge_tests {
    use super::*;

    #[test]
    fn rejects_extra_pages_even_in_the_first_fragment() {
        let mut doc = Presentation::default();
        doc.slides = vec![Arc::new(deckcraft_model::Slide::default()); 2];
        assert!(merge_pages(&[&doc], &|| false).is_err());
        assert!(merge_pages(&[], &|| false).is_err());
    }

    #[test]
    fn merge_shares_media_but_keeps_each_slide() {
        let base = Presentation::default();
        let mut page = base.clone();
        page.add_media("picture", "image/png", vec![1, 2, 3]).unwrap();
        let doc = merge_pages(&[&base, &page, &page], &|| false).unwrap();
        assert_eq!(doc.slides.len(), 3);
        assert_eq!(doc.media.len(), 1);
        assert!(Arc::ptr_eq(&doc.media[0].data, &page.media[0].data));
    }
}
