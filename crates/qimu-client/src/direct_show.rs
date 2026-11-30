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
//! THE SWITCH: the design's hard gate — dual-path per-page
//! render diff = 0 and notes verbatim over the corpus
//! (`dual_path_diffs` below is the runnable harness) — has
//! not been executed yet, and the gate rule is that an
//! unpassed gate means the direct path is NOT enabled by
//! default. So: `QIMU_DIRECT_SHOW=1` opts in; anything else
//! keeps every door on the byte road, byte for byte. Flip
//! the default only after the gate runs green.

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
pub const MERGER_VERSION: u32 = 1;

/// L1 page-model budget (design §2.2 default): summed media
/// bytes of the cached page fragments; LRU past this.
const L1_MEDIA_BUDGET: usize = 256 << 20;
/// L2 whole-deck budget (design §2.2 default): most recent
/// decks kept.
const L2_DECK_KEEP: usize = 4;

/// The direct path's master switch (see the module doc:
/// shipped default OFF, pending the render-diff gate).
pub fn direct_show_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("QIMU_DIRECT_SHOW")
            .map(|v| v == "1")
            .unwrap_or(false)
    })
}

/// One page of a show, resolved to its local page entity:
/// the entity id and its content fingerprint (the L1 key),
/// plus the entity's single-page package bytes — the import
/// input. This is the only place package bytes still cross
/// on this road: one small package per page, instead of one
/// assembled deck.
#[derive(Clone)]
pub struct SpecPage {
    pub page_id: String,
    pub fp: String,
    pub package: Vec<u8>,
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

    /// Build (or fetch from L2) the show's document model
    /// for `spec`. `Err` = the direct road cannot carry
    /// this deck (a page failed to import, a merge step
    /// refused, a personalize token had no value): the
    /// caller falls back to the byte road for the WHOLE
    /// deck — never a mix.
    pub fn build(
        &mut self,
        spec: &ShowDeckSpec,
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
        let mut frags: Vec<Arc<PageFragment>> = Vec::with_capacity(spec.pages.len());
        let mut kept: Vec<usize> = Vec::new();
        let mut damage = BuildDamage::default();
        for (pos, page) in spec.pages.iter().enumerate() {
            let frag = match self.l1_get(&page.fp) {
                Some(f) => {
                    self.stats.l1_hits += 1;
                    f
                }
                None => {
                    self.stats.l1_misses += 1;
                    let f = import_page(page)?;
                    self.l1_put(page.fp.clone(), f)
                }
            };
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
            return Err("没有可放映的页面".into());
        }
        let pres_refs: Vec<&Presentation> = frags.iter().map(|f| &f.pres).collect();
        let mut doc = merge_pages(&pres_refs)?;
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
        } else {
            self.l1_order.push_back(fp);
        }
        self.l1_bytes += frag.media_bytes;
        while self.l1_bytes > L1_MEDIA_BUDGET && self.l1_order.len() > 1 {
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
    let (pres, lost, warnings) = deckcraft_pptx::import_report(&page.package)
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

fn merge_pages(frags: &[&Presentation]) -> Result<Presentation, String> {
    let mut doc = frags[0].clone();
    doc.fix_next_id();
    for src in &frags[1..] {
        if src.slides.len() != 1 {
            return Err(format!(
                "单页包解析出 {} 页，无法直构",
                src.slides.len()
            ));
        }
        merge_one(&mut doc, src)?;
    }
    Ok(doc)
}

fn merge_one(doc: &mut Presentation, src: &Presentation) -> Result<(), String> {
    let slide = src.slides[0].as_ref().clone();
    // Media first: the masters and the slide both point
    // into it. Identical bytes already in the deck are
    // shared (`add_media` dedups) — the byte road keeps a
    // copy per fragment instead; the rendered result is
    // the same, and sharing is what lets the decode cache
    // treat the picture as one image across pages.
    let mut media_map: HashMap<MediaId, MediaId> = HashMap::new();
    for item in &src.media {
        if media_map.contains_key(&item.id) {
            continue;
        }
        let new = if item.link.is_some() {
            let mut copy = item.clone();
            copy.id = MediaId(alloc(doc)?);
            let id = copy.id;
            doc.media.push(copy);
            id
        } else {
            doc.add_media(&item.name, &item.content_type, item.data.as_ref().clone())
                .ok_or_else(|| "媒体编号空间耗尽，无法直构".to_string())?
        };
        media_map.insert(item.id, new);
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
// slide parts the scan reads — a known coverage boundary
// the design leaves to the render-diff gate's corpus).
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

// ---------------------------------------------------------------------------
// The hard gate's harness (design §6): run one deck down
// BOTH roads and diff it page by page — the rendered PNG
// bytes must be identical and the notes text verbatim.
// The byte road's model is the whole-deck import the
// byte road itself performs (import + repair + probe,
// the engine's `open_checked` minus its file bookkeeping);
// the direct road's model comes from this module's store.
// A non-empty result means the gate fails and the direct
// path must stay behind its switch. Rendering uses the
// fork's renderer directly (the show layer's frame cache
// lives inside the per-show state and is not part of the
// equivalence question), single-threaded at scale 1 for
// determinism.
// ---------------------------------------------------------------------------

/// Build `spec`'s deck directly and the same deck from
/// `byte_deck` (the assembled + notes-written +
/// personalized whole-deck bytes the byte road would
/// open), then diff every page's render and notes.
/// `Ok(vec![])` = the two roads agree on this deck.
pub fn dual_path_diffs(
    spec: &ShowDeckSpec,
    byte_deck: &[u8],
) -> Result<Vec<String>, String> {
    let mut store = ShowModelStore::new();
    let (direct, _) = store.build(spec)?;
    let mut byte_model = deckcraft_pptx::import_report(byte_deck)
        .map_err(|e| format!("字节路整包导入失败：{e}"))?
        .0;
    deckcraft_format::repair(&mut byte_model);
    probe_clips(&mut byte_model);
    let mut diffs = Vec::new();
    if direct.slides.len() != byte_model.slides.len() {
        diffs.push(format!(
            "页数不同：直构 {} 页 vs 字节路 {} 页",
            direct.slides.len(),
            byte_model.slides.len()
        ));
        return Ok(diffs);
    }
    for i in 0..direct.slides.len() {
        let a = render_page_png(&direct, i)?;
        let b = render_page_png(&byte_model, i)?;
        if a != b {
            diffs.push(format!("第 {} 页渲染不同", i + 1));
        }
        let na = direct.slides[i].notes.text();
        let nb = byte_model.slides[i].notes.text();
        if na != nb {
            diffs.push(format!(
                "第 {} 页讲稿不同：直构 {na:?} vs 字节路 {nb:?}",
                i + 1
            ));
        }
    }
    Ok(diffs)
}

/// One page rendered exactly as the renderer's own
/// path does it (render_slide + PNG at scale 1).
fn render_page_png(pres: &Presentation, page: usize) -> Result<Vec<u8>, String> {
    if page >= pres.slides.len() {
        return Err(format!("第 {} 页不存在", page + 1));
    }
    let mut opts = deckcraft_render::RenderOpts::default();
    opts.scale = 1.0;
    opts.threads = 1;
    let canvas = deckcraft_render::render_slide(pres, page, &opts);
    Ok(canvas.to_png_at(deckcraft_render::dpi_for_scale(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_model::Slide;

    /// The classic 1x1 transparent PNG.
    const PNG_1PX: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    /// A synthetic source deck in the shape the corpus
    /// needs: two masters (the merge must import the
    /// second page's master rather than collapse onto
    /// the base's), a text page carrying a `{{name}}`
    /// placeholder and package notes, and a picture page.
    /// Exported to PPTX and run through production's own
    /// machinery (split into per-page packages for the
    /// direct road; assemble + set_notes_text + substitute
    /// for the byte road) so the gate compares the roads
    /// on the real corpus shape, not on hand-built bytes.
    fn source_deck() -> Presentation {
        let mut doc = Presentation::default();
        for i in 0..2 {
            let mut master = deckcraft_model::Master::default();
            master.id = doc.alloc_id().map(MasterId).unwrap();
            master.name = format!("M{i}");
            let mut layout = deckcraft_model::Layout::default();
            layout.id = doc.alloc_id().map(LayoutId).unwrap();
            layout.name = "Title Only".into();
            master.layouts.push(layout);
            doc.masters.push(Arc::new(master));
        }
        let pic = doc
            .add_media("dot.png", "image/png", PNG_1PX.to_vec())
            .expect("media id");
        // Page 1: text with a placeholder + package notes.
        let mut s1 = Slide::default();
        s1.id = doc.alloc_id().map(SlideId).unwrap();
        s1.layout = doc.masters[0].layouts[0].id;
        let mut shape = Shape::default();
        shape.id = doc.alloc_id().map(ShapeId).unwrap();
        shape.kind = ShapeKind::Shape;
        shape.text_box = true;
        shape.text = Some(TextBody::from_text("欢迎 {{name}}"));
        s1.shapes.push(shape);
        s1.has_notes_slide = true;
        s1.notes = TextBody::from_text("包内原注");
        doc.slides.push(Arc::new(s1));
        // Page 2: a picture hanging from the second master.
        let mut s2 = Slide::default();
        s2.id = doc.alloc_id().map(SlideId).unwrap();
        s2.layout = doc.masters[1].layouts[0].id;
        let mut pic_shape = Shape::default();
        pic_shape.id = doc.alloc_id().map(ShapeId).unwrap();
        pic_shape.kind = ShapeKind::Picture {
            fill: deckcraft_model::style::PictureFill {
                media: pic,
                ..Default::default()
            },
        };
        s2.shapes.push(pic_shape);
        doc.slides.push(Arc::new(s2));
        doc.fix_next_id();
        doc
    }

    #[test]
    fn gate_synthetic_corpus_dual_path_agrees() {
        let src = source_deck();
        let src_bytes = deckcraft_pptx::export(&src).expect("export");
        let pkg = qimu_core::pptx::Package::load(&src_bytes).expect("load");
        let singles = qimu_core::pptx::split(&pkg).expect("split");
        assert_eq!(singles.len(), 2);
        let mut values = BTreeMap::new();
        values.insert("name".to_string(), "张三".to_string());
        let spec = ShowDeckSpec {
            pages: singles
                .iter()
                .enumerate()
                .map(|(i, p)| SpecPage {
                    page_id: format!("pg_test{i}"),
                    fp: format!("fp-test-{i}"),
                    package: p.to_bytes().expect("page bytes"),
                })
                .collect(),
            scripts: vec!["第一页讲稿".into(), String::new()],
            personalize: Some(values.clone()),
        };
        // The byte road, composed exactly as the doors
        // compose it: assemble, per-slide notes writes
        // (non-empty scripts only), personalize.
        let mut assembled = qimu_core::assemble::assemble(&singles).expect("assemble");
        for (slot, script) in spec.scripts.iter().enumerate() {
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut assembled, slot, script);
            }
        }
        let missing = qimu_core::personalize::substitute(&mut assembled, &values, &[]);
        assert!(missing.is_empty(), "fixture tokens must resolve: {missing:?}");
        let byte_deck = assembled.to_bytes().expect("byte deck");
        let diffs = dual_path_diffs(&spec, &byte_deck).expect("dual path");
        assert!(diffs.is_empty(), "dual-path diffs: {diffs:?}");
    }
}
