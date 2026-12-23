//! PPTX package surgery (fragment Route B: direct OOXML package
//! manipulation, using DeckCraft's code as the relationship-handling
//! reference — spec §8.6).
//!
//! Phase 3: the file layer under this module is craft-opc / craft-xml
//! / craft-zip (storytold/craft-libs) — archive reads and writes go
//! through craft-opc (bounded, preflighted), relationship and
//! content-type semantics through craft-opc's parsers, and every XML
//! part that is parsed or rewritten goes through craft-xml's owned
//! tree and writer. Slide XML parts themselves are never
//! reserialized: they move between packages as opaque bytes, which is
//! what keeps the page fingerprints below meaningful.
//!
//! Imported decks are stored ONLY in split form (spec §3.1): each version
//! is a small PPTX fragment, the deck is manifest + fragment references.
//! The safety net implemented here: after splitting, reassemble the deck
//! from the fragments and verify it page-by-page against the source
//! (page count, per-page fingerprints, structural integrity). A failed
//! check must roll back the whole import.

mod editor_extended;
mod integrity;
pub(crate) use integrity::family_of;
use editor_extended::{
    add_element, add_picture_relationship, change_preset, group_inner_span, line_color,
    replace_element_fill, reset_run_style, set_line_color, span_at, valid_rgb,
};
pub use editor_extended::{append_blank_slides, editor_preset_allowed, NewSlideElement};
pub use integrity::{
    integrity_errors, integrity_issues, relationship_issues, IntegrityIssue, IntegrityScope,
};

use craft_xml::{El, Local, Node};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub type PptxResult<T> = Result<T, String>;

/// Bounded reads for imported packages (craft-opc limits): a hostile
/// or corrupt archive is refused, never partially trusted. Sized for
/// real decks — tens of thousands of parts, video-sized single parts,
/// a gigabyte inflated in total.
const PACKAGE_LIMITS: craft_opc::Limits = craft_opc::Limits::new(50_000, 256 << 20, 1 << 30);

const CONTENT_TYPES: &str = "[Content_Types].xml";
const PRESENTATION: &str = "ppt/presentation.xml";
const PRESENTATION_RELS: &str = "ppt/_rels/presentation.xml.rels";

/// An OOXML package in memory: part name -> bytes (directory entries dropped).
#[derive(Debug, Clone)]
pub struct Package {
    pub parts: BTreeMap<String, Vec<u8>>,
}

impl Package {
    pub fn load(bytes: &[u8]) -> PptxResult<Package> {
        let pkg = craft_opc::Package::open(bytes, &PACKAGE_LIMITS)
            .map_err(|e| format!("not a valid zip/pptx: {e}"))?;
        // craft-opc leaves a damaged entry out with a warning and
        // reads the rest; the import safety net keeps the old
        // fail-closed behaviour — any unreadable entry refuses the
        // whole package.
        if !pkg.skipped().is_empty() {
            return Err(format!(
                "unreadable zip entries: {}",
                pkg.skipped().join(", ")
            ));
        }
        let mut parts = BTreeMap::new();
        for name in pkg.names() {
            if let Some(bytes) = pkg.get(name) {
                parts.insert(name.to_string(), bytes.to_vec());
            }
        }
        Ok(Package { parts })
    }

    pub fn to_bytes(&self) -> PptxResult<Vec<u8>> {
        // The same observable shape as the old zip-crate writer —
        // entries in name order, stored uncompressed — but written by
        // craft-zip (through craft-opc's ZipOut): deterministic, with
        // DOS-epoch timestamps on every entry.
        let mut out = craft_opc::ZipOut::new();
        for (name, bytes) in &self.parts {
            out.add(name, bytes, craft_opc::Compression::Store)
                .map_err(|e| e.to_string())?;
        }
        out.finish().map_err(|e| e.to_string())
    }

    /// Compress markup at the delivery boundary only. Internal content hashes
    /// and media byte ranges keep the original stored representation.
    pub fn to_delivery_bytes(&self) -> PptxResult<Vec<u8>> {
        use craft_opc::Compression;
        let mut out = craft_opc::ZipOut::new();
        for (name, bytes) in &self.parts {
            // The manifest and timestamp carry fresh ids on each export.
            // Keep metadata stored so those ids cannot perturb size estimates.
            let method = if !name.starts_with("docProps/")
                && (name.ends_with(".xml") || name.ends_with(".rels"))
            {
                Compression::Deflate
            } else {
                Compression::Store
            };
            out.add(name, bytes, method).map_err(|e| e.to_string())?;
        }
        out.finish().map_err(|e| e.to_string())
    }

    pub fn get(&self, name: &str) -> PptxResult<&[u8]> {
        self.parts
            .get(name)
            .map(|v| v.as_slice())
            .ok_or_else(|| format!("missing part {name}"))
    }

    pub fn get_text(&self, name: &str) -> PptxResult<String> {
        String::from_utf8(self.get(name)?.to_vec())
            .map_err(|_| format!("part {name} is not valid UTF-8"))
    }
}

/// One slide of a deck, in presentation order.
#[derive(Debug, Clone, Serialize)]
pub struct SlideRef {
    /// 0-based position in the deck.
    pub index: usize,
    /// Part name, e.g. "ppt/slides/slide3.xml".
    pub part: String,
    /// Relationship ID in presentation.xml (r:id).
    pub rid: String,
    /// SHA-256 over slide XML + its .rels (hex).
    pub fingerprint: String,
}

/// Parse an XML part into craft-xml's owned tree (names as written,
/// namespace declarations kept as attributes). craft-xml's defaults
/// are lenient (varied real-world generators parse), tightened here
/// where leniency is a hazard: a DOCTYPE with an internal subset —
/// where entity definitions live (XXE, expansion) — is refused, and
/// an undefined entity is an error instead of silently dropped text.
/// This is the single parse entry for the whole crate, so the posture
/// cannot drift between call sites.
pub(crate) fn parse_xml(xml: &str, part: &str) -> PptxResult<El> {
    let mut options = craft_xml::Options::default();
    options.doctype = craft_xml::Doctype::RejectInternalSubset;
    options.unknown_entity = craft_xml::UnknownEntity::Error;
    options
        .parse(xml.as_bytes())
        .map_err(|e| format!("part {part} is not readable XML: {e}"))
}

/// Serialize a parsed part back to bytes: the standalone declaration
/// plus the root element, in craft-xml's writer form.
pub(crate) fn serialize_xml(root: &El) -> Vec<u8> {
    let mut out = craft_xml::DECL_STANDALONE.to_string();
    out.push_str(&root.to_xml());
    out.into_bytes()
}

/// The part a .rels part describes: "ppt/slides/_rels/slide1.xml.rels"
/// describes "ppt/slides/slide1.xml", and "_rels/.rels" describes the
/// package root (""). A plain part name describes itself.
pub(crate) fn described_part(part: &str) -> String {
    if let Some(pos) = part.rfind("/_rels/") {
        let file = part[pos + "/_rels/".len()..].trim_end_matches(".rels");
        format!("{}/{file}", &part[..pos])
    } else if let Some(file) = part.strip_prefix("_rels/") {
        file.trim_end_matches(".rels").to_string()
    } else {
        part.to_string()
    }
}

/// Resolve a relationship target against the directory of its source
/// part (the source may be named by the part itself or by its .rels
/// part). craft-opc name resolution: `..` cannot climb out of the
/// package, a leading `/` is package-absolute, and a `#fragment`
/// suffix is dropped.
pub(crate) fn resolve_target(source_part: &str, target: &str) -> String {
    let described = described_part(source_part);
    craft_opc::resolve(craft_opc::dir_of(&described), target)
}

/// One relationship of a part, as parsed by craft-opc. `target` is the
/// target as written in the .rels part (a relative reference or a
/// URL); resolve it with [`resolve_target`] against the described
/// part.
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    /// The full relationship type URI.
    pub ty: String,
    pub target: String,
    pub external: bool,
}

// NOTE (merge repair): the two string-scanning helpers below are the
// element-model section's own tools (slide XML is edited as text by
// slide_elements / apply_slide_ops). They were lost when the phase-3
// craft-xml rewrite of this file's parsing half replaced the file the
// editor package was based on; restored verbatim from that package.
/// Extract `<tag ... />` (or `<tag ...>...</tag>` start-tag) spans containing
/// `marker`, returning each element's raw text. POC-grade string scanning;
/// attribute order inside an element is not assumed.
pub(crate) fn scan_elements<'a>(xml: &'a str, open: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find(open) {
        // Guard against prefix collisions: "<Relationship" must not match
        // the "<Relationships" root, "<p:sldId" must not match
        // "<p:sldIdLst". A tag name continuing with a letter/digit means
        // this is a different, longer element — skip the occurrence.
        let after_open = &rest[pos + open.len()..];
        if after_open
            .chars()
            .next()
            .map(|c| c.is_ascii_alphanumeric())
            .unwrap_or(false)
        {
            rest = after_open;
            continue;
        }
        let start = pos;
        let after = &rest[start..];
        // Element ends at "/>" for empty elements (Relationship, Override,
        // sldId are all empty elements in the parts we scan).
        if let Some(end) = after.find("/>") {
            out.push(&after[..end + 2]);
            rest = &after[end + 2..];
        } else {
            break;
        }
    }
    out
}

pub(crate) fn attr<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let start = element.find(&pat)? + pat.len();
    let end = element[start..].find('"')? + start;
    Some(&element[start..end])
}

pub(crate) fn parse_rels(xml: &str) -> Vec<Rel> {
    craft_opc::Rels::parse(xml.as_bytes(), "")
        .list
        .into_iter()
        .map(|r| Rel {
            id: r.id,
            ty: r.ty,
            target: r.target_raw,
            external: r.external,
        })
        .collect()
}

/// Serialize relationships with their original ids, in the order
/// given. craft-opc's RelsOut renumbers ids (rId1, rId2, ...), which
/// package surgery cannot accept — sldId elements reference the
/// existing ids — so the container is written with craft-xml
/// directly. Items are (Id, Type, Target, external).
pub(crate) fn rels_xml(items: &[(String, String, String, bool)]) -> String {
    let mut w = craft_xml::Writer::document();
    w.open(
        "Relationships",
        &[(
            "xmlns",
            "http://schemas.openxmlformats.org/package/2006/relationships",
        )],
    );
    for (id, ty, target, external) in items {
        w.tag("Relationship")
            .attr("Id", id)
            .attr("Type", ty)
            .attr("Target", target)
            .attr_opt("TargetMode", external.then_some("External"))
            .empty();
    }
    w.finish()
}

/// The deck's slide parts in presentation order — (part name,
/// relationship id) per slide — WITHOUT per-page fingerprints.
/// Callers that only need a slide's part (the split, the
/// fragment text/loose fingerprints) take this road: the
/// fingerprint walk hashes every referenced media/layout/
/// master/theme part, which is exactly the cost a part-name
/// lookup must not pay once per page of a large deck
/// (perf line P4).
pub fn slide_parts(pkg: &Package) -> PptxResult<Vec<(String, String)>> {
    let pres = pkg.get_text(PRESENTATION)?;
    let root = parse_xml(&pres, PRESENTATION)?;
    let rels = parse_rels(&pkg.get_text(PRESENTATION_RELS)?);
    let by_id: BTreeMap<&str, &Rel> = rels.iter().map(|r| (r.id.as_str(), r)).collect();

    let mut out = Vec::new();
    let sld_ids: Vec<&El> = root
        .find(Local("sldIdLst"))
        .map(|lst| lst.children(Local("sldId")).collect())
        .unwrap_or_default();
    for el in sld_ids {
        let rid = el.attr_local("r:id").ok_or("sldId without r:id")?;
        let rel = by_id
            .get(rid)
            .ok_or_else(|| format!("sldId references unknown {rid}"))?;
        let part = resolve_target(PRESENTATION, &rel.target);
        out.push((part, rid.to_string()));
    }
    Ok(out)
}

/// Slides of the deck in presentation order, with per-page fingerprints
/// (identity by part + content, never by printed folio — spec §3.1).
///
/// The fingerprint walk shares one part-content hash cache
/// across the deck's slides (perf line P4): the layout /
/// master / theme chain every slide references — and any
/// media several slides share — is hashed once per deck, not
/// once per slide. The fingerprint VALUES are unchanged: the
/// cache only memoizes the same SHA-256 of the same bytes.
/// A large deck's fingerprints are additionally computed on
/// scoped worker threads, chunked by slide index; the result
/// order is the deck order either way, so identity and the
/// dedup sort keys built on these fingerprints do not move.
pub fn slides(pkg: &Package) -> PptxResult<Vec<SlideRef>> {
    let parts = slide_parts(pkg)?;
    let fingerprints = deck_fingerprints(pkg, &parts);
    Ok(parts
        .into_iter()
        .zip(fingerprints)
        .enumerate()
        .map(|(index, ((part, rid), fingerprint))| SlideRef {
            index,
            part,
            rid,
            fingerprint,
        })
        .collect())
}

/// Per-slide fingerprints for `parts`, in deck order: serial
/// with a shared hash cache for ordinary decks, chunked over
/// scoped threads for large ones (each worker keeps its own
/// cache, so shared scaffolding is hashed once per worker —
/// still bounded, never once per slide).
fn deck_fingerprints(pkg: &Package, parts: &[(String, String)]) -> Vec<String> {
    const PARALLEL_MIN_SLIDES: usize = 64;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);
    if parts.len() < PARALLEL_MIN_SLIDES || workers < 2 {
        let mut cache = PartHashCache::new();
        return parts
            .iter()
            .map(|(part, _)| page_fingerprint_cached(pkg, part, &mut cache))
            .collect();
    }
    let chunk = parts.len().div_ceil(workers);
    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = parts
            .chunks(chunk)
            .map(|slice| {
                scope.spawn(move || {
                    let mut cache = PartHashCache::new();
                    slice
                        .iter()
                        .map(|(part, _)| page_fingerprint_cached(pkg, part, &mut cache))
                        .collect::<Vec<String>>()
                })
            })
            .collect();
        for handle in handles {
            // A panicked worker would be a bug in the walk
            // itself; propagate it rather than fabricate
            // fingerprints.
            out.extend(handle.join().expect("fingerprint worker panicked"));
        }
    });
    out
}

/// One PowerPoint section of a deck: its name and the 0-based
/// slide indices that belong to it, in presentation order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionSpan {
    pub name: String,
    pub pages: Vec<usize>,
}

/// The deck's real sections (`p14:sectionLst` in
/// `ppt/presentation.xml`), resolved to slide indices in
/// presentation order. `Ok(None)` means the deck carries no usable
/// section list — the common case for decks written by tools that
/// never create sections — and callers fall back to their
/// sectionless behaviour.
///
/// Slides belonging to no section are grouped into a single span
/// with an empty name, positioned where its first slide appears;
/// naming that span is the caller's existing fallback concern (the
/// file stem in `import_blocks`, the numbered-part fallback in
/// `propose_blocks`). Structural oddities (unparseable slide ids,
/// sections referencing slides the deck does not have, a section
/// list naming no deck slide at all) also degrade to `Ok(None)`
/// rather than an error: sections are a hint layer, and a deck
/// that imports fine without them must not start failing over its
/// section list.
pub fn deck_sections(pkg: &Package) -> PptxResult<Option<Vec<SectionSpan>>> {
    let pres = pkg.get_text(PRESENTATION)?;
    let root = parse_xml(&pres, PRESENTATION)?;
    // Deck order: the numeric ids of the main sldIdLst.
    let mut deck_ids: Vec<u32> = Vec::new();
    if let Some(lst) = root.children(Local("sldIdLst")).next() {
        for el in lst.children(Local("sldId")) {
            match el.attr("id").and_then(|v| v.parse::<u32>().ok()) {
                Some(id) => deck_ids.push(id),
                None => return Ok(None),
            }
        }
    }
    if deck_ids.is_empty() {
        return Ok(None);
    }
    // Section definitions, in document order: (name, member ids).
    let mut defs: Vec<(String, Vec<u32>)> = Vec::new();
    for ext_lst in root.children(Local("extLst")) {
        for ext in ext_lst.children(Local("ext")) {
            for lst in ext.children(Local("sectionLst")) {
                for sec in lst.children(Local("section")) {
                    let name = sec.attr("name").unwrap_or_default().to_string();
                    let mut ids = Vec::new();
                    if let Some(id_lst) = sec.children(Local("sldIdLst")).next() {
                        for el in id_lst.children(Local("sldId")) {
                            if let Some(id) = el.attr("id").and_then(|v| v.parse::<u32>().ok())
                            {
                                ids.push(id);
                            }
                        }
                    }
                    defs.push((name, ids));
                }
            }
        }
    }
    if defs.is_empty() {
        return Ok(None);
    }
    // Walk the deck in order, opening each span at its first
    // slide: one span per section (first definition wins when an
    // id is listed twice), plus one unnamed span collecting the
    // slides no section claims.
    let mut spans: Vec<SectionSpan> = Vec::new();
    let mut span_of_def: Vec<Option<usize>> = vec![None; defs.len()];
    let mut loose: Option<usize> = None;
    let mut any_sectioned = false;
    for (idx, id) in deck_ids.iter().enumerate() {
        let owner = defs.iter().position(|(_, ids)| ids.contains(id));
        match owner {
            Some(di) => {
                any_sectioned = true;
                let si = match span_of_def[di] {
                    Some(si) => si,
                    None => {
                        spans.push(SectionSpan {
                            name: defs[di].0.clone(),
                            pages: Vec::new(),
                        });
                        let si = spans.len() - 1;
                        span_of_def[di] = Some(si);
                        si
                    }
                };
                spans[si].pages.push(idx);
            }
            None => {
                let si = match loose {
                    Some(si) => si,
                    None => {
                        spans.push(SectionSpan {
                            name: String::new(),
                            pages: Vec::new(),
                        });
                        let si = spans.len() - 1;
                        loose = Some(si);
                        si
                    }
                };
                spans[si].pages.push(idx);
            }
        }
    }
    if !any_sectioned {
        return Ok(None);
    }
    Ok(Some(spans))
}

/// Memoized part-content hashes for one fingerprint walk
/// over one package (perf line P4): part name -> SHA-256 hex
/// of its bytes (empty for a missing part, exactly the
/// uncached walk's contribution). The cache is only valid
/// for the package it was filled from — callers scope it to
/// a single `slides` / fingerprint computation.
type PartHashCache = std::collections::HashMap<String, String>;

fn part_content_hash(pkg: &Package, name: &str, cache: &mut PartHashCache) -> String {
    if let Some(hit) = cache.get(name) {
        return hit.clone();
    }
    let hash = pkg
        .parts
        .get(name)
        .map(|b| {
            let mut hh = Sha256::new();
            hh.update(b);
            format!("{:x}", hh.finalize())
        })
        .unwrap_or_default();
    cache.insert(name.to_string(), hash.clone());
    hash
}

/// The fingerprint entries of one part's relationships: for every
/// relationship, its type plus the content hash of its target (or the
/// target itself for external relationships). Target NAMES are
/// deliberately not hashed: assembly renames parts when merging
/// fragments, and a rename must not make a page look "modified".
fn rel_content_entries_cached(
    pkg: &Package,
    part: &str,
    cache: &mut PartHashCache,
) -> Vec<String> {
    let rels_name = rels_part_name(part);
    let Some(bytes) = pkg.parts.get(&rels_name) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(bytes);
    parse_rels(&text)
        .iter()
        .map(|r| {
            let ty = r.ty.as_str();
            if r.external {
                format!("{ty}|ext|{}", r.target)
            } else {
                let abs = resolve_target(part, &r.target);
                let content_hash = part_content_hash(pkg, &abs, cache);
                format!("{ty}|{content_hash}")
            }
        })
        .collect()
}

/// The internal targets of `part`'s relationships whose type ends
/// with `suffix` (e.g. "/slideLayout", "/slideMaster"), resolved to
/// absolute part names.
fn rel_targets_of_type(pkg: &Package, part: &str, suffix: &str) -> Vec<String> {
    let rels_name = rels_part_name(part);
    let Some(bytes) = pkg.parts.get(&rels_name) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(bytes);
    parse_rels(&text)
        .iter()
        .filter(|r| !r.external && r.ty.ends_with(suffix))
        .map(|r| resolve_target(part, &r.target))
        .collect()
}

/// Per-page fingerprint: slide XML plus its relationship table, so a page
/// whose media/layout links change is a different page.
pub fn page_fingerprint(pkg: &Package, slide_part: &str) -> String {
    page_fingerprint_cached(pkg, slide_part, &mut PartHashCache::new())
}

/// `page_fingerprint` with a caller-scoped part-hash cache
/// (see `PartHashCache`): identical value, shared-part
/// hashing paid once per walk instead of once per slide.
fn page_fingerprint_cached(
    pkg: &Package,
    slide_part: &str,
    cache: &mut PartHashCache,
) -> String {
    fingerprint_parts(pkg, slide_part, cache, true)
}

pub(crate) fn legacy_page_fingerprint(pkg: &Package, part: &str) -> String {
    fingerprint_parts(pkg, part, &mut PartHashCache::new(), false)
}

fn fingerprint_parts(
    pkg: &Package, slide_part: &str, cache: &mut PartHashCache, bind_slots: bool,
) -> String {
    // Fingerprint = slide XML + the CONTENT of everything the slide
    // directly references (by relationship type). It deliberately does
    // not hash relationship target NAMES: assembly renames parts when
    // merging fragments, and a rename must not make a page look
    // "modified". Changing a referenced part's content (media, layout,
    // chart) does change the fingerprint.
    //
    // Audit2 E-N1: the walk used to stop at the slide's direct
    // targets. The layout's own content was hashed, but the chain
    // above it — layout -> slideMaster -> theme — was not, so two
    // pages with identical slide+layout content under different
    // masters/themes (different backgrounds, theme colors/fonts,
    // master placeholders) collapsed into one page entity and shared
    // one thumbnail and one assembled scaffold. The walk now extends
    // two more levels: the layout's relationships (which reach the
    // master) and the master's relationships (which reach the
    // theme), each entry namespaced by its level so a hash cannot
    // migrate between levels unnoticed.
    let mut h = Sha256::new();
    if let Some(bytes) = pkg.parts.get(slide_part) {
        h.update(bytes);
    }
    let mut entries = rel_content_entries_cached(pkg, slide_part, cache);
    // A sorted bag of media hashes cannot distinguish the same images
    // swapped between two picture frames. Bind ambiguous relationships to
    // their XML slots. Include nested chart/diagram resources as well.
    if bind_slots {
        for part in std::iter::once(slide_part.to_owned())
            .chain(rel_targets_of_type(pkg, slide_part, "/slideLayout"))
        {
            let Some(bytes) = pkg.parts.get(&rels_part_name(&part)) else { continue };
            let rels = parse_rels(&String::from_utf8_lossy(bytes));
            let mut counts = std::collections::HashMap::new();
            for rel in &rels { *counts.entry(&rel.ty).or_insert(0usize) += 1; }
            for rel in &rels {
                let target = resolve_target(&part, &rel.target);
                let scope = if part == slide_part { "slide" } else { "layout" };
                if counts[&rel.ty] > 1 {
                    let value = if rel.external { rel.target.clone() }
                        else { part_content_hash(pkg, &target, cache) };
                    entries.push(format!("{scope}|{}|{}|{value}", rel.ty, rel.id));
                }
                if !rel.external && (rel.ty.ends_with("/chart") || rel.ty.contains("/diagram")) {
                    for resource in rel_content_entries_cached(pkg, &target, cache) {
                        entries.push(format!("{scope}|{}|{resource}", rel.id));
                    }
                }
            }
        }
    }
    for layout in rel_targets_of_type(pkg, slide_part, "/slideLayout") {
        for e in rel_content_entries_cached(pkg, &layout, cache) {
            entries.push(format!("layout>{e}"));
        }
        for master in rel_targets_of_type(pkg, &layout, "/slideMaster") {
            for e in rel_content_entries_cached(pkg, &master, cache) {
                entries.push(format!("master>{e}"));
            }
        }
    }
    entries.sort();
    for e in entries {
        h.update(e.as_bytes());
        h.update(b"\n");
    }
    format!("{:x}", h.finalize())
}

/// The canonical form of an XML part, for the LOOSE fingerprint
/// (fingerprint dedup, suspected-duplicate signals): the parsed
/// tree re-serialized under fixed rules, so two saves of the
/// same page — whose raw bytes drifted in attribute order,
/// revision marks or re-indentation — canonicalize to the same
/// string, while any content change (wording, geometry, media
/// references) still shows. The rules:
///   * element and attribute names are namespace-URI qualified
///     (`{uri}local`), so a prefix rename is invisible;
///     namespace declarations themselves are dropped (their
///     information is folded into the qualified names);
///   * attributes are sorted by qualified name;
///   * revision noise is dropped: attributes whose local name
///     starts with `rsid` or is `creationId` / `modId`, and
///     elements named `creationId` / `modId` — they carry only
///     edit-session bookkeeping;
///   * whitespace-only text between elements is dropped
///     (re-indentation); all other text is kept verbatim;
///   * comments and processing instructions are dropped.
/// Returns None when the part does not parse.
fn canonical_xml(xml: &str) -> Option<String> {
    let root = parse_xml(xml, "loose-fingerprint part").ok()?;
    // Prefix -> namespace URI, from the root's declarations
    // (slide roots declare every prefix they use).
    let mut ns: Vec<(String, String)> = Vec::new();
    for (k, v) in &root.attrs {
        if k == "xmlns" {
            ns.push((String::new(), v.clone()));
        } else if let Some(p) = k.strip_prefix("xmlns:") {
            ns.push((p.to_string(), v.clone()));
        }
    }
    let qualify = |name: &str| -> String {
        match name.split_once(':') {
            Some((prefix, local)) => match ns.iter().find(|(p, _)| p == prefix) {
                Some((_, uri)) => format!("{{{uri}}}{local}"),
                None => name.to_string(),
            },
            None => match ns.iter().find(|(p, _)| p.is_empty()) {
                Some((_, uri)) if !uri.is_empty() => format!("{{{uri}}}{name}"),
                _ => name.to_string(),
            },
        }
    };
    let mut out = String::new();
    write_canonical(&root, &qualify, &mut out);
    Some(out)
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Whether an attribute is edit-session bookkeeping (rsid
/// revision marks, creation/modification ids): its value says
/// which editing session touched the part, never what the
/// page shows.
fn is_revision_noise_attr(local: &str) -> bool {
    let l = local.to_ascii_lowercase();
    l.starts_with("rsid") || l == "creationid" || l == "modid"
}

fn write_canonical(el: &El, qualify: &dyn Fn(&str) -> String, out: &mut String) {
    out.push('<');
    out.push_str(&qualify(&el.name));
    let mut attrs: Vec<(String, &String)> = el
        .attrs
        .iter()
        .filter(|(k, _)| k != "xmlns" && !k.starts_with("xmlns:"))
        .filter(|(k, _)| !is_revision_noise_attr(local_name(k)))
        .map(|(k, v)| (qualify(k), v))
        .collect();
    attrs.sort_by(|a, b| a.0.cmp(&b.0));
    attrs.dedup_by(|a, b| a.0 == b.0);
    for (k, v) in &attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&craft_xml::esc_attr(v));
        out.push('"');
    }
    out.push('>');
    let has_element_child = el.children.iter().any(|c| matches!(c, Node::El(_)));
    for child in &el.children {
        match child {
            Node::El(e) => {
                let local = local_name(&e.name).to_ascii_lowercase();
                if local == "creationid" || local == "modid" {
                    continue;
                }
                write_canonical(e, qualify, out);
            }
            Node::Text(t) | Node::CData(t) => {
                if has_element_child && t.trim().is_empty() {
                    continue;
                }
                out.push_str(&craft_xml::esc(t));
            }
            Node::Pi { .. } | Node::Comment(_) => {}
        }
    }
    out.push_str("</");
    out.push_str(&qualify(&el.name));
    out.push('>');
}

/// The loose variant of `rel_content_entries`: XML targets are
/// hashed by their canonical form (see `canonical_xml`), so a
/// referenced part that only drifted in serialization — the
/// notes page above all — contributes the same entry. Binary
/// targets (media above all) hash their raw bytes: their
/// content identity is the point of the walk, and it is what
/// makes the loose fingerprint a text-AND-media comparison.
/// An XML target that does not parse falls back to raw bytes.
fn rel_content_entries_loose(pkg: &Package, part: &str) -> Vec<String> {
    let rels_name = rels_part_name(part);
    let Some(bytes) = pkg.parts.get(&rels_name) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(bytes);
    parse_rels(&text)
        .iter()
        .map(|r| {
            let ty = r.ty.as_str();
            if r.external {
                format!("{ty}|ext|{}", r.target)
            } else {
                let abs = resolve_target(part, &r.target);
                let content_hash = pkg
                    .parts
                    .get(&abs)
                    .map(|b| {
                        let digest: Vec<u8> = if abs.ends_with(".xml") {
                            let text = String::from_utf8_lossy(b);
                            canonical_xml(&text)
                                .map(|c| c.into_bytes())
                                .unwrap_or_else(|| b.clone())
                        } else {
                            b.clone()
                        };
                        let mut hh = Sha256::new();
                        hh.update(&digest);
                        format!("{:x}", hh.finalize())
                    })
                    .unwrap_or_default();
                format!("{ty}|{content_hash}")
            }
        })
        .collect()
}

/// The LOOSE per-page fingerprint (fingerprint dedup,
/// suspected-duplicate signals): the same walk as
/// `page_fingerprint` — the slide plus the content hashes of
/// everything it references, two levels up — over
/// canonicalized XML instead of raw bytes. Two saves of the
/// same page whose bytes drifted (a PowerPoint re-save:
/// attribute order, rsid revision marks, re-indentation, a
/// re-serialized notes/layout part) share a loose fingerprint
/// while their exact fingerprints differ; any real content
/// change still separates them. A hint signal only, never an
/// identity — identity remains the exact fingerprint's
/// business (design §2). Empty when the slide part is missing
/// or does not parse: such pages never take part in loose
/// pairing.
pub fn page_loose_fingerprint(pkg: &Package, slide_part: &str) -> String {
    let Ok(xml) = pkg.get_text(slide_part) else {
        return String::new();
    };
    let Some(canonical) = canonical_xml(&xml) else {
        return String::new();
    };
    let mut h = Sha256::new();
    h.update(canonical.as_bytes());
    let mut entries = rel_content_entries_loose(pkg, slide_part);
    for layout in rel_targets_of_type(pkg, slide_part, "/slideLayout") {
        for e in rel_content_entries_loose(pkg, &layout) {
            entries.push(format!("layout>{e}"));
        }
        for master in rel_targets_of_type(pkg, &layout, "/slideMaster") {
            for e in rel_content_entries_loose(pkg, &master) {
                entries.push(format!("master>{e}"));
            }
        }
    }
    entries.sort();
    for e in entries {
        h.update(e.as_bytes());
        h.update(b"\n");
    }
    format!("{:x}", h.finalize())
}

fn rels_part_name(part: &str) -> String {
    craft_opc::rels_path(part)
}

/// A deck prepared for splitting: the parsed bookkeeping
/// trees and the slide part list, computed ONCE and reused
/// for every fragment (perf line P4). The lazy import splits
/// a large deck one page per step; preparing this per page
/// re-parsed presentation.xml / [Content_Types].xml and —
/// through the old `slides()` call — re-fingerprinted every
/// slide of the deck for every single page landed, an
/// O(pages²) hash walk over all media. The context holds no
/// part bytes, so keeping it beside the deck package costs
/// the bookkeeping trees and template relationship targets. It is valid only for the
/// package it was prepared from.
pub struct SplitContext {
    // Layouts point back to masters, which list all their layouts. Parse
    // each shared table once, without caching the template payloads.
    template_edges: BTreeMap<String, std::sync::OnceLock<Vec<String>>>,
    pres_root: El,
    ct_root: El,
    sld_elements: Vec<El>,
    slide_parts: Vec<String>,
}

/// Prepare `pkg` for splitting (see `SplitContext`).
pub fn split_context(pkg: &Package) -> PptxResult<SplitContext> {
    let parts = slide_parts(pkg)?;
    split_context_with_parts(pkg, parts)
}

fn split_context_with_parts(
    pkg: &Package,
    parts: Vec<(String, String)>,
) -> PptxResult<SplitContext> {
    let pres_xml = pkg.get_text(PRESENTATION)?;
    let pres_root = parse_xml(&pres_xml, PRESENTATION)?;
    let sld_elements: Vec<El> = pres_root
        .find(Local("sldIdLst"))
        .map(|lst| lst.children(Local("sldId")).cloned().collect())
        .unwrap_or_default();
    if sld_elements.len() != parts.len() {
        return Err("sldId count mismatch while parsing presentation.xml".into());
    }
    let ct_root = parse_xml(&pkg.get_text(CONTENT_TYPES)?, CONTENT_TYPES)?;
    let template_edges = pkg.parts.keys()
        .filter(|name| name.ends_with(".xml") && (
            name.starts_with("ppt/slideMasters/") || name.starts_with("ppt/slideLayouts/")
            || name.starts_with("ppt/notesMasters/")))
        .map(|name| (name.clone(), std::sync::OnceLock::new()))
        .collect();
    Ok(SplitContext {
        template_edges,
        pres_root,
        ct_root,
        sld_elements,
        slide_parts: parts.into_iter().map(|(part, _)| part).collect(),
    })
}

impl SplitContext {
    /// How many slides the prepared deck holds.
    pub fn slide_count(&self) -> usize {
        self.slide_parts.len()
    }

    /// The single-slide fragment for slide `index` — exactly
    /// the fragment `split` produces at that position.
    pub fn split_one(&self, pkg: &Package, index: usize) -> PptxResult<Package> {
        let part = self.slide_parts.get(index).ok_or("拆分目标页位越界")?;
        split_slide_at(
            pkg,
            &self.pres_root,
            &self.ct_root,
            &self.sld_elements[index],
            &self.template_edges,
            part,
        )
    }
}

/// Split a deck into one single-slide fragment per slide (Route B pruning:
/// shared parts are copied wholesale at POC stage; slide/notes parts of
/// other slides are dropped and the three bookkeeping parts —
/// presentation.xml, its .rels, [Content_Types].xml — are pruned).
pub fn split(pkg: &Package) -> PptxResult<Vec<Package>> {
    let ctx = split_context(pkg)?;
    let mut fragments = Vec::with_capacity(ctx.slide_count());
    for index in 0..ctx.slide_count() {
        fragments.push(ctx.split_one(pkg, index)?);
    }
    Ok(fragments)
}

/// Build the single-slide fragment for slide `index` of a deck —
/// exactly the fragment `split` produces at that position, but
/// computed without building any other slide's fragment (lazy
/// import, user ruling 2026-11-25: after the deck is opened, its
/// pages split one at a time in priority order, so the split cost
/// of a page is paid only when that page's turn comes).
pub fn split_one(pkg: &Package, index: usize) -> PptxResult<Package> {
    let parts = slide_parts(pkg)?;
    if index >= parts.len() {
        return Err("拆分目标页位越界".into());
    }
    split_context_with_parts(pkg, parts)?.split_one(pkg, index)
}

/// One slide's fragment construction — the per-slide body of
/// `split`, shared with `split_one` so both produce the identical
/// fragment for the same slide.
fn split_slide_at(
    pkg: &Package,
    pres_root: &El,
    ct_root: &El,
    sld_el: &El,
    template_edges: &BTreeMap<String, std::sync::OnceLock<Vec<String>>>,
    slide_part: &str,
) -> PptxResult<Package> {
        // Keep only what this slide actually reaches through its
        // relationship closure (layout/master/theme chain, media,
        // charts, notes) plus package scaffolding. Everything else —
        // above all other slides' media — is pruned, so a fragment is
        // proportional to its own page, not to the whole deck.
        let mut keep: BTreeSet<String> = BTreeSet::new();
        let mut stack = vec![slide_part.to_string()];
        // The notes master is scaffolding (kept below), but its own
        // relationship closure (its theme) must come with it.
        for name in pkg.parts.keys() {
            if name.starts_with("ppt/notesMasters/") && name.ends_with(".xml") {
                stack.push(name.clone());
            }
        }
        while let Some(p) = stack.pop() {
            if !keep.insert(p.clone()) {
                continue;
            }
            let rels_name = rels_part_name(&p);
            if let Some(bytes) = pkg.parts.get(&rels_name) {
                keep.insert(rels_name.clone());
                if let Some(slot) = template_edges.get(&p) {
                    let edges = slot.get_or_init(|| {
                        parse_rels(&String::from_utf8_lossy(bytes)).into_iter()
                            .filter(|r| !r.external)
                            .map(|r| resolve_target(&p, &r.target))
                            .filter(|target| pkg.parts.contains_key(target))
                            .collect()
                    });
                    stack.extend(edges.iter().filter(|target| !keep.contains(*target)).cloned());
                    continue;
                }
                let text = String::from_utf8_lossy(bytes);
                for r in parse_rels(&text) {
                    if !r.external {
                        let t = resolve_target(&p, &r.target);
                        if pkg.parts.contains_key(&t) {
                            stack.push(t);
                        }
                    }
                }
            }
        }
        for name in pkg.parts.keys() {
            if name == CONTENT_TYPES
                || name == "_rels/.rels"
                || name.starts_with("docProps/")
                || name == PRESENTATION
                || name == PRESENTATION_RELS
                || name == "ppt/presProps.xml"
                || name == "ppt/viewProps.xml"
                || name == "ppt/tableStyles.xml"
                || name.starts_with("ppt/notesMasters/")
                || name.starts_with("ppt/fonts/")
            {
                keep.insert(name.clone());
            }
        }
        let removed: BTreeSet<String> = pkg
            .parts
            .keys()
            .filter(|k| !keep.contains(*k))
            .cloned()
            .collect();

        let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for (name, bytes) in &pkg.parts {
            if removed.contains(name) {
                continue;
            }
            parts.insert(name.clone(), bytes.clone());
        }

        // Prune presentation rels: drop relationships to removed parts.
        let pres_rels = parse_rels(&pkg.get_text(PRESENTATION_RELS)?);
        let kept_rels: Vec<(String, String, String, bool)> = pres_rels
            .iter()
            .filter(|r| !removed.contains(&resolve_target(PRESENTATION, &r.target)))
            .map(|r| (r.id.clone(), r.ty.clone(), r.target.clone(), r.external))
            .collect();

        // Prune presentation.xml: keep only this slide's sldId element,
        // and drop every other r:id-bearing bookkeeping entry whose
        // relationship the pruned rels no longer define — a second
        // slide master the fragment did not keep, a presentation-level
        // tags reference, and their kin. The lists are cloned from the
        // source deck wholesale, so without this sweep an entry is
        // left pointing at a relationship that is not in the package,
        // and strict readers reject the whole file over it
        // (PowerPoint: "content problem", repair cannot fix it).
        let mut frag_pres = pres_root.clone();
        if let Some(lst) = frag_pres.child_mut(Local("sldIdLst")) {
            lst.children = vec![Node::El(sld_el.clone())];
        }
        let defined: BTreeSet<String> = kept_rels.iter().map(|r| r.0.clone()).collect();
        prune_unresolved_refs(&mut frag_pres, &defined);
        // A list whose entries all pruned away (the source deck's
        // handout master is never part of a fragment) must not
        // survive as an empty element — see drop_empty_id_lists.
        drop_empty_id_lists(&mut frag_pres);
        strip_empty_ref_attrs(&mut frag_pres);
        parts.insert(PRESENTATION.to_string(), serialize_xml(&frag_pres));
        parts.insert(
            PRESENTATION_RELS.to_string(),
            rels_xml(&kept_rels).into_bytes(),
        );

        // Prune [Content_Types].xml overrides for removed parts.
        let mut frag_ct = ct_root.clone();
        frag_ct.children.retain(|node| match node {
            Node::El(el) if el.is(Local("Override")) => match el.attr("PartName") {
                Some(p) => !removed.contains(p.trim_start_matches('/')),
                None => true,
            },
            _ => true,
        });
        parts.insert(CONTENT_TYPES.to_string(), serialize_xml(&frag_ct));

        return Ok(Package { parts });
}

/// Reassemble a full deck from single-slide fragments produced by `split`.
/// Original relationship IDs and part names are preserved by construction,
/// so the bookkeeping parts are unions of the fragments' pruned versions.
pub fn reassemble(fragments: &[Package]) -> PptxResult<Package> {
    if fragments.is_empty() {
        return Err("no fragments to reassemble".into());
    }
    let mut acc = ReassembleAcc::default();
    for frag in fragments {
        acc.add_bookkeeping(frag)?;
        for (name, bytes) in &frag.parts {
            if name == PRESENTATION || name == PRESENTATION_RELS || name == CONTENT_TYPES {
                continue;
            }
            match acc.parts.get(name) {
                Some(existing) if existing != bytes => {
                    return Err(format!("fragments disagree on shared part {name}"));
                }
                _ => {
                    acc.parts.insert(name.clone(), bytes.clone());
                }
            }
        }
    }
    Ok(acc.finish())
}

/// `reassemble` consuming the fragments (perf line P4): part
/// bytes MOVE into the rebuilt deck instead of cloning, and
/// each fragment's duplicate scaffolding is dropped as it is
/// consumed — the import open's verify peak no longer holds
/// source + all fragments + a cloned reassembled deck at
/// once. The rebuilt package is identical.
pub fn reassemble_owned(fragments: Vec<Package>) -> PptxResult<Package> {
    if fragments.is_empty() {
        return Err("no fragments to reassemble".into());
    }
    let mut acc = ReassembleAcc::default();
    for frag in fragments {
        acc.add_bookkeeping(&frag)?;
        for (name, bytes) in frag.parts {
            if name == PRESENTATION || name == PRESENTATION_RELS || name == CONTENT_TYPES {
                continue;
            }
            match acc.parts.get(&name) {
                Some(existing) if *existing != bytes => {
                    return Err(format!("fragments disagree on shared part {name}"));
                }
                Some(_) => {}
                None => {
                    acc.parts.insert(name, bytes);
                }
            }
        }
    }
    Ok(acc.finish())
}

/// The shared accumulation of both reassemble forms: the
/// union bookkeeping every fragment contributes.
#[derive(Default)]
struct ReassembleAcc {
    parts: BTreeMap<String, Vec<u8>>,
    sld_elements: Vec<El>,
    pres_rel_by_id: BTreeMap<String, (String, String, String, bool)>,
    overrides: BTreeMap<String, String>,
    defaults: BTreeMap<String, String>,
    pres_template: Option<El>,
}

impl ReassembleAcc {
    fn add_bookkeeping(&mut self, frag: &Package) -> PptxResult<()> {
        // Only the slide COUNT is read here, so the part list
        // suffices — fingerprinting every fragment (hashing
        // its media) to count to one was pure waste (P4).
        if slide_parts(frag)?.len() != 1 {
            return Err("fragment does not contain exactly one slide".into());
        }
        let pres_root = parse_xml(&frag.get_text(PRESENTATION)?, PRESENTATION)?;
        let first_sld = pres_root
            .find(Local("sldIdLst"))
            .and_then(|lst| lst.children(Local("sldId")).next().cloned())
            .ok_or("fragment presentation has no sldId")?;
        self.sld_elements.push(first_sld);
        if self.pres_template.is_none() {
            self.pres_template = Some(pres_root);
        }
        for rel in parse_rels(&frag.get_text(PRESENTATION_RELS)?) {
            self.pres_rel_by_id.entry(rel.id.clone()).or_insert((
                rel.id,
                rel.ty,
                rel.target,
                rel.external,
            ));
        }
        let ct_root = parse_xml(&frag.get_text(CONTENT_TYPES)?, CONTENT_TYPES)?;
        for el in ct_root.elements() {
            if el.is(Local("Override")) {
                if let (Some(p), Some(c)) = (el.attr("PartName"), el.attr("ContentType")) {
                    self.overrides
                        .entry(p.to_string())
                        .or_insert(c.to_string());
                }
            } else if el.is(Local("Default")) {
                if let (Some(e), Some(c)) = (el.attr("Extension"), el.attr("ContentType")) {
                    self.defaults.entry(e.to_string()).or_insert(c.to_string());
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Package {
        // presentation.xml: template with the full sldIdLst restored in order.
        let mut pres_root = self.pres_template.take().unwrap();
        if let Some(lst) = pres_root.child_mut(Local("sldIdLst")) {
            lst.children = self.sld_elements.into_iter().map(Node::El).collect();
        }
        drop_empty_id_lists(&mut pres_root);
        strip_empty_ref_attrs(&mut pres_root);
        self.parts
            .insert(PRESENTATION.to_string(), serialize_xml(&pres_root));

        // presentation rels: the union of the fragments' relationships,
        // in relationship-id order (the old BTreeMap ordering).
        let rel_items: Vec<(String, String, String, bool)> =
            self.pres_rel_by_id.into_values().collect();
        self.parts.insert(
            PRESENTATION_RELS.to_string(),
            rels_xml(&rel_items).into_bytes(),
        );

        // [Content_Types].xml: defaults + union of overrides.
        let mut w = craft_xml::Writer::document();
        w.open(
            "Types",
            &[(
                "xmlns",
                "http://schemas.openxmlformats.org/package/2006/content-types",
            )],
        );
        for (ext, ctype) in &self.defaults {
            w.empty("Default", &[("Extension", ext), ("ContentType", ctype)]);
        }
        for (part, ctype) in &self.overrides {
            w.empty("Override", &[("PartName", part), ("ContentType", ctype)]);
        }
        self.parts.insert(CONTENT_TYPES.to_string(), w.into_bytes());

        Package { parts: self.parts }
    }
}

/// Structural integrity: every non-external relationship target exists,
/// and every part is covered by [Content_Types].xml. This is the
/// Structural scope of the unified checker in [`integrity`] — the
/// import safety net's verdict, kept deliberately tolerant of other
/// tools' imperfect decks (see the module docs there).
pub fn structural_errors(pkg: &Package) -> Vec<String> {
    integrity::integrity_errors(pkg, IntegrityScope::Structural)
}

/// Every relationship id referenced by `r:*` attributes in the
/// tree (`r:id`, `r:embed`, `r:link`, and the diagram/hyperlink
/// kin — in OOXML the `r:` namespace carries relationship
/// references only). An EMPTY value is not a reference at all:
/// PowerPoint/WPS leave `r:id=""` behind on shapes whose linked
/// object or action was deleted, and every reader treats the
/// empty string as "no reference" — collecting it would demand
/// a relationship no .rels can ever define and fail validation
/// on a file PowerPoint itself opens without complaint.
fn collect_ref_ids(el: &El, out: &mut BTreeSet<String>) {
    for (k, v) in &el.attrs {
        if k.starts_with("r:") && !v.is_empty() {
            out.insert(v.clone());
        }
    }
    for child in el.elements() {
        collect_ref_ids(child, out);
    }
}

/// Drop every element in the tree that carries an `r:id` attribute
/// whose (non-empty) value is not in `defined`, recursing into the survivors;
/// a `custDataLst` left with no element child is dropped as well
/// (the schema requires it to hold at least one tags entry). Used
/// to keep presentation.xml's bookkeeping lists in lockstep with
/// the relationship table that survives pruning — split applies
/// it with the fragment's kept rels, assemble with the output's.
pub(crate) fn prune_unresolved_refs(el: &mut El, defined: &BTreeSet<String>) {
    for node in el.children.iter_mut() {
        if let Node::El(child) = node {
            prune_unresolved_refs(child, defined);
        }
    }
    el.children.retain(|node| {
        let Node::El(child) = node else {
            return true;
        };
        if let Some(rid) = child.attr_local("r:id") {
            // An empty r:id is no reference (see collect_ref_ids):
            // it never condemns the element carrying it.
            if !rid.is_empty() && !defined.contains(rid) {
                return false;
            }
        }
        !(child.is(Local("custDataLst")) && child.elements().next().is_none())
    });
}

/// Drop bookkeeping list elements (`*IdLst`) that the pruning
/// above left with no element child at all. A list that still
/// stands in presentation.xml declares the master it names; when
/// every entry was pruned because the master part is not carried
/// (the handout master of a WPS-authored source deck: assembly
/// never carries handout parts, so the base template's
/// `handoutMasterIdLst` loses its only entry), the empty element
/// is NOT a dangling reference — no check keyed on references can
/// see it — but PowerPoint reads it as "the declared handout
/// master is missing", fails its load validation and repairs the
/// deck by synthesizing a master. Healthy decks simply omit the
/// element, so an emptied list is removed whole. The same holds
/// for `notesMasterIdLst` when a deck's notes master is not
/// carried. The two lists a finished deck must always hold —
/// `sldMasterIdLst` and `sldIdLst` — are never dropped here: if
/// one of those is empty the deck is broken in a way this sweep
/// must not paper over (and the `p14:` section lists, also named
/// `sldIdLst`, are rebuilt and partition-checked separately).
pub(crate) fn drop_empty_id_lists(el: &mut El) {
    for node in el.children.iter_mut() {
        if let Node::El(child) = node {
            drop_empty_id_lists(child);
        }
    }
    el.children.retain(|node| {
        let Node::El(child) = node else {
            return true;
        };
        let local = local_name(&child.name);
        !(local.ends_with("IdLst")
            && local != "sldIdLst"
            && local != "sldMasterIdLst"
            && child.elements().next().is_none())
    });
}

/// Remove empty `r:*` attributes from the tree, keeping every
/// element: the residue PowerPoint/WPS leave behind when a linked
/// object or action is deleted (`r:id=""` and kin). An empty
/// reference names nothing, so the attribute is dead weight in
/// any file Qimu writes. Applied only to trees a split/assembly
/// exit already parses and re-serializes (the presentation tree) —
/// slide/layout/master parts travel byte-for-byte on purpose:
/// page fingerprints hash the raw slide bytes, so re-serializing
/// those parts to strip attributes would change page identity,
/// and the residue left in them is inert for every reader now
/// that validation and pruning treat empty as no reference.
pub(crate) fn strip_empty_ref_attrs(el: &mut El) {
    el.attrs.retain(|(k, v)| !(k.starts_with("r:") && v.is_empty()));
    for child in el.elements_mut() {
        strip_empty_ref_attrs(child);
    }
}

/// The export-only consistency families that used to live here —
/// docProps counts, section partitioning, empty bookkeeping lists —
/// are check families of the unified checker in [`integrity`],
/// which `check_exportable` runs at Export scope. They stay out of
/// `structural_errors` on purpose: that check is the import safety
/// net's as well, and neither a hint layer (sections) nor a
/// reader-recomputed cache (app.xml) may start failing imports of
/// decks other tools wrote imperfectly. An export, though, is this
/// program's own product: it must not ship a contradiction the
/// gate could have caught.

/// The export gate: the finished deck bytes, exactly as they
/// would be written to disk, must be structurally sound — every
/// part covered by [Content_Types].xml, every relationship target
/// present, every referenced relationship defined. Anything less
/// is a file strict readers (PowerPoint above all) reject, so the
/// export routes refuse with the problem list instead of silently
/// saving a broken file.
pub fn check_exportable(deck: &[u8]) -> PptxResult<()> {
    let pkg = Package::load(deck)?;
    let errs = integrity::integrity_errors(&pkg, IntegrityScope::Export);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "导出已拦截：组装出的文件结构校验未通过（{} 项）：{}",
            errs.len(),
            errs.join("；")
        ))
    }
}

#[derive(Debug, Serialize)]
pub struct VerifyReport {
    pub slide_count: usize,
    pub source_fingerprints: Vec<String>,
    pub reassembled_fingerprints: Vec<String>,
    pub fingerprints_match: bool,
    pub structural_errors: Vec<String>,
    pub ok: bool,
}

/// The §3.1 import safety net: split the deck, reassemble it from the
/// fragments alone, and compare page-by-page against the source.
pub fn split_reassemble_verify(source: &Package) -> PptxResult<VerifyReport> {
    let fragments = split(source)?;
    verify_from_singles_owned(source, fragments)
}

/// The §3.1 check itself, run over fragments the caller already
/// split: reassemble them and compare page-by-page against the
/// source. The staged import (line ⑤) splits the source exactly
/// once and feeds those very fragments here — the check must never
/// split a second time on its own, or the single-pass guarantee is
/// fiction (analysis line ⑦, point S6a).
pub fn verify_from_singles(
    source: &Package,
    fragments: &[Package],
) -> PptxResult<VerifyReport> {
    let reassembled = reassemble(fragments)?;
    verify_reassembled(source, &reassembled)
}

/// `verify_from_singles` consuming the fragments (perf line
/// P4): the reassembly moves part bytes instead of cloning
/// them, so verifying a large deck's split does not peak at
/// source + fragments + cloned deck. Same report, same
/// verdict — the §3.1 check itself is untouched.
pub fn verify_from_singles_owned(
    source: &Package,
    fragments: Vec<Package>,
) -> PptxResult<VerifyReport> {
    let reassembled = reassemble_owned(fragments)?;
    verify_reassembled(source, &reassembled)
}

fn verify_reassembled(source: &Package, reassembled: &Package) -> PptxResult<VerifyReport> {
    let src_slides = slides(source)?;
    let re_slides = slides(reassembled)?;

    let source_fps: Vec<String> = src_slides.iter().map(|s| s.fingerprint.clone()).collect();
    let re_fps: Vec<String> = re_slides.iter().map(|s| s.fingerprint.clone()).collect();
    let fingerprints_match = source_fps == re_fps;
    let mut errs = structural_errors(reassembled);
    if src_slides.len() != re_slides.len() {
        errs.push(format!(
            "slide count changed: {} -> {}",
            src_slides.len(),
            re_slides.len()
        ));
    }
    Ok(VerifyReport {
        slide_count: src_slides.len(),
        source_fingerprints: source_fps,
        reassembled_fingerprints: re_fps,
        fingerprints_match,
        ok: fingerprints_match && errs.is_empty(),
        structural_errors: errs,
    })
}

/// Whole-package fingerprint (used for dedup / identical-paste detection).
pub fn package_fingerprint(pkg: &Package) -> String {
    let mut h = Sha256::new();
    for (name, bytes) in &pkg.parts {
        h.update(name.as_bytes());
        h.update(bytes);
    }
    format!("{:x}", h.finalize())
}

/// The `<p:txBody>` of the shape carrying the body placeholder
/// (`<p:ph type="body"/>`), if the tree has one.
fn body_txbody_mut(el: &mut El) -> Option<&mut El> {
    if el.is(Local("sp")) {
        let is_body = el
            .descendants()
            .any(|d| d.is(Local("ph")) && d.attr("type") == Some("body"));
        if is_body {
            return el.child_mut(Local("txBody"));
        }
    }
    for child in el.elements_mut() {
        if let Some(found) = body_txbody_mut(child) {
            return Some(found);
        }
    }
    None
}

/// One notes paragraph in the form the old string writer emitted:
/// a run with zh-CN run properties, or an empty `<a:p/>` for a blank
/// line. Text escaping is the serializer's job (craft-xml).
fn notes_paragraph(line: &str) -> El {
    let mut p = El::new("a:p");
    if line.is_empty() {
        return p;
    }
    let mut rpr = El::new("a:rPr");
    rpr.set_attr("lang", "zh-CN");
    rpr.set_attr("dirty", "0");
    let mut t = El::new("a:t");
    t.push(line);
    let mut r = El::new("a:r");
    r.push(rpr);
    r.push(t);
    let mut end = El::new("a:endParaRPr");
    end.set_attr("lang", "zh-CN");
    end.set_attr("dirty", "0");
    p.push(r);
    p.push(end);
    p
}

/// Write speaker notes (讲稿) into the notes page of the slide at
/// `slide_idx` (0-based, deck order). Only works when the slide already
/// has a notes page with a body placeholder — returns false otherwise
/// (callers treat notes as best-effort on export).
pub fn set_notes_text(pkg: &mut Package, slide_idx: usize, text: &str) -> bool {
    let slide_refs = match slides(pkg) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let slide_part = match slide_refs.get(slide_idx) {
        Some(s) => s.part.clone(),
        None => return false,
    };
    let rels_part = rels_part_name(&slide_part);
    let rels_xml = match pkg.get_text(&rels_part) {
        Ok(x) => x,
        Err(_) => return false,
    };
    let rels = parse_rels(&rels_xml);
    let notes_rel = match rels
        .iter()
        .find(|r| craft_opc::type_is(&r.ty, "notesSlide"))
    {
        Some(r) => r,
        None => return false,
    };
    let notes_part = resolve_target(&slide_part, &notes_rel.target);
    let xml = match pkg.get_text(&notes_part) {
        Ok(x) => x,
        Err(_) => return false,
    };
    let mut root = match parse_xml(&xml, &notes_part) {
        Ok(r) => r,
        Err(_) => return false,
    };
    let Some(txbody) = body_txbody_mut(&mut root) else {
        return false;
    };
    // Keep everything inside txBody before the first paragraph
    // (a:bodyPr, a:lstStyle); replace the paragraphs.
    let cut = txbody
        .children
        .iter()
        .position(|n| matches!(n, Node::El(e) if e.is(Local("p"))))
        .unwrap_or(txbody.children.len());
    txbody.children.truncate(cut);
    for line in text.split('\n') {
        txbody.children.push(Node::El(notes_paragraph(line)));
    }
    pkg.parts.insert(notes_part, serialize_xml(&root));
    true
}

/// Write speaker notes (讲稿) into the slide at `slide_idx`,
/// creating the notes page first when the slide has none.
/// Creation mirrors the minimal notes-part shape this codebase
/// already reads, splits and fingerprints (a body-placeholder
/// page under `ppt/notesSlides/`, wired from the slide's .rels
/// and registered in `[Content_Types].xml`); the text itself
/// is then written through [`set_notes_text`], so created and
/// pre-existing notes pages are filled by the same writer.
/// A slide that already HAS a notes relationship whose page
/// cannot take text (no body placeholder) is not extended --
/// false is returned, exactly as `set_notes_text` reports it.
pub fn set_notes_text_or_create(pkg: &mut Package, slide_idx: usize, text: &str) -> bool {
    if set_notes_text(pkg, slide_idx, text) {
        return true;
    }
    let slide_refs = match slides(pkg) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let Some(slide) = slide_refs.get(slide_idx) else {
        return false;
    };
    let slide_part = slide.part.clone();
    let rels_part = rels_part_name(&slide_part);
    let rels_xml = match pkg.get_text(&rels_part) {
        Ok(x) => x,
        Err(_) => return false,
    };
    let rels = parse_rels(&rels_xml);
    if rels.iter().any(|r| craft_opc::type_is(&r.ty, "notesSlide")) {
        return false;
    }
    // Parse everything fallible before mutating the package.
    let Ok(mut rels_root) = parse_xml(&rels_xml, &rels_part) else {
        return false;
    };
    let ct_xml = pkg.get_text(CONTENT_TYPES).ok();
    let ct_root = ct_xml
        .as_deref()
        .and_then(|xml| parse_xml(xml, CONTENT_TYPES).ok());
    // First free notes part name.
    let mut n = 1usize;
    while pkg.parts.contains_key(&format!("ppt/notesSlides/notesSlide{n}.xml")) {
        n += 1;
    }
    let notes_part = format!("ppt/notesSlides/notesSlide{n}.xml");
    // The notes page: group frame plus the body placeholder
    // the text writer and reader both key on.
    let mut root = El::new("p:notes");
    root.set_attr("xmlns:p", "http://schemas.openxmlformats.org/presentationml/2006/main");
    root.set_attr("xmlns:a", "http://schemas.openxmlformats.org/drawingml/2006/main");
    root.set_attr("xmlns:r", "http://schemas.openxmlformats.org/officeDocument/2006/relationships");
    let mut csld = El::new("p:cSld");
    let mut sptree = El::new("p:spTree");
    let mut nvgrp = El::new("p:nvGrpSpPr");
    let mut cnv = El::new("p:cNvPr");
    cnv.set_attr("id", "1");
    cnv.set_attr("name", "");
    nvgrp.push(cnv);
    nvgrp.push(El::new("p:cNvGrpSpPr"));
    nvgrp.push(El::new("p:nvPr"));
    sptree.push(nvgrp);
    let mut grpsppr = El::new("p:grpSpPr");
    let mut xfrm = El::new("a:xfrm");
    let mut off = El::new("a:off");
    off.set_attr("x", "0");
    off.set_attr("y", "0");
    let mut ext = El::new("a:ext");
    ext.set_attr("cx", "0");
    ext.set_attr("cy", "0");
    let mut choff = El::new("a:chOff");
    choff.set_attr("x", "0");
    choff.set_attr("y", "0");
    let mut chext = El::new("a:chExt");
    chext.set_attr("cx", "0");
    chext.set_attr("cy", "0");
    xfrm.push(off);
    xfrm.push(ext);
    xfrm.push(choff);
    xfrm.push(chext);
    grpsppr.push(xfrm);
    sptree.push(grpsppr);
    let mut sp = El::new("p:sp");
    let mut nvsp = El::new("p:nvSpPr");
    let mut cnv2 = El::new("p:cNvPr");
    cnv2.set_attr("id", "3");
    cnv2.set_attr("name", "Notes Placeholder");
    nvsp.push(cnv2);
    nvsp.push(El::new("p:cNvSpPr"));
    let mut nvpr = El::new("p:nvPr");
    let mut ph = El::new("p:ph");
    ph.set_attr("type", "body");
    ph.set_attr("idx", "1");
    nvpr.push(ph);
    nvsp.push(nvpr);
    sp.push(nvsp);
    sp.push(El::new("p:spPr"));
    let mut txbody = El::new("p:txBody");
    txbody.push(El::new("a:bodyPr"));
    txbody.push(El::new("a:lstStyle"));
    sp.push(txbody);
    sptree.push(sp);
    csld.push(sptree);
    root.push(csld);
    let mut clrmap = El::new("p:clrMapOvr");
    clrmap.push(El::new("a:masterClrMapping"));
    root.push(clrmap);
    // The notes part must also link back to the slide for a valid
    // PPTX. Write both ends of this cycle when creating the page.
    let notes_rels_part = rels_part_name(&notes_part);
    let notes_rels = self::rels_xml(&[(
        "rId1".into(),
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide".into(),
        format!("/{slide_part}"),
        false,
    )]);
    pkg.parts.insert(notes_part, serialize_xml(&root));
    pkg.parts.insert(notes_rels_part, notes_rels.into_bytes());
    // Wire the slide -> notes relationship under a fresh id.
    let mut max_id = 0usize;
    for r in &rels {
        if let Some(num) = r
            .id
            .strip_prefix("rId")
            .and_then(|s| s.parse::<usize>().ok())
        {
            max_id = max_id.max(num);
        }
    }
    let mut rel = El::new("Relationship");
    rel.set_attr("Id", &format!("rId{}", max_id + 1));
    rel.set_attr(
        "Type",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide",
    );
    rel.set_attr("Target", &format!("../notesSlides/notesSlide{n}.xml"));
    rels_root.push(rel);
    pkg.parts.insert(rels_part, serialize_xml(&rels_root));
    // Register the part in [Content_Types].xml when it parses.
    if let Some(mut ct_root) = ct_root {
        let part_name = format!("/ppt/notesSlides/notesSlide{n}.xml");
        let exists = ct_root
            .elements()
            .any(|el| el.is(Local("Override")) && el.attr("PartName") == Some(part_name.as_str()));
        if !exists {
            let mut ov = El::new("Override");
            ov.set_attr("PartName", &part_name);
            ov.set_attr(
                "ContentType",
                "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
            );
            ct_root.push(ov);
            pkg.parts.insert(CONTENT_TYPES.to_string(), serialize_xml(&ct_root));
        }
    }
    set_notes_text(pkg, slide_idx, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg_with_presentation(xml: &str) -> Package {
        let mut parts = BTreeMap::new();
        parts.insert(PRESENTATION.to_string(), xml.as_bytes().to_vec());
        Package { parts }
    }

    #[test]
    fn deck_sections_groups_by_section_with_loose_head() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId3"/><p:sldId id="258" r:id="rId4"/><p:sldId id="259" r:id="rId5"/></p:sldIdLst><p:extLst><p:ext uri="{521415D9-36F0-4FBD-ABE6-6ED785790B25}"><p14:sectionLst><p14:section name="Alpha" id="{11111111-1111-1111-1111-111111111111}"><p14:sldIdLst><p14:sldId id="257"/><p14:sldId id="258"/></p14:sldIdLst></p14:section><p14:section name="Beta" id="{22222222-2222-2222-2222-222222222222}"><p14:sldIdLst><p14:sldId id="259"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#;
        let pkg = pkg_with_presentation(xml);
        let spans = deck_sections(&pkg).unwrap().expect("sections present");
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].name, "");
        assert_eq!(spans[0].pages, vec![0]);
        assert_eq!(spans[1].name, "Alpha");
        assert_eq!(spans[1].pages, vec![1, 2]);
        assert_eq!(spans[2].name, "Beta");
        assert_eq!(spans[2].pages, vec![3]);
    }

    fn pkg_with_slide(xml: &str) -> Package {
        let mut parts = BTreeMap::new();
        parts.insert(
            "ppt/slides/slide1.xml".to_string(),
            xml.as_bytes().to_vec(),
        );
        Package { parts }
    }

    #[test]
    fn loose_fingerprint_ignores_resave_drift() {
        // The same page saved twice: attribute order differs,
        // the rsid revision marks and creationId values
        // differ, the second save is re-indented. The
        // exact fingerprints must differ (raw bytes are the
        // identity), the loose fingerprints must agree.
        let a = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/></p:nvSpPr><p:txBody><a:p><a:r><a:rPr rsidR="AAAA" lang="zh-CN"/><a:t>季度报告</a:t></a:r></a:p></p:txBody></p:sp></p:spTree><p:extLst><p:ext uri="{E76CE94A-603C-4142-B9EB-6D137001A36E}"><p:creationId val="999"/></p:ext></p:extLst></p:cSld></p:sld>"#;
        let b = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:spTree>
      <p:sp>
        <p:nvSpPr><p:cNvPr name="Title" id="2"/></p:nvSpPr>
        <p:txBody><a:p><a:r><a:rPr lang="zh-CN" rsidR="ZZZZ"/><a:t>季度报告</a:t></a:r></a:p></p:txBody>
      </p:sp>
    </p:spTree>
    <p:extLst><p:ext uri="{E76CE94A-603C-4142-B9EB-6D137001A36E}"><p:creationId val="12345"/></p:ext></p:extLst>
  </p:cSld>
</p:sld>"#;
        let pa = pkg_with_slide(a);
        let pb = pkg_with_slide(b);
        assert_ne!(
            page_fingerprint(&pa, "ppt/slides/slide1.xml"),
            page_fingerprint(&pb, "ppt/slides/slide1.xml")
        );
        let la = page_loose_fingerprint(&pa, "ppt/slides/slide1.xml");
        assert!(!la.is_empty());
        assert_eq!(la, page_loose_fingerprint(&pb, "ppt/slides/slide1.xml"));
    }

    #[test]
    fn loose_fingerprint_separates_content_changes() {
        let a = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>季度报告</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
        let b = a.replace("季度报告", "年度报告");
        let pa = pkg_with_slide(a);
        let pb = pkg_with_slide(&b);
        assert_ne!(
            page_loose_fingerprint(&pa, "ppt/slides/slide1.xml"),
            page_loose_fingerprint(&pb, "ppt/slides/slide1.xml")
        );
    }

    #[test]
    fn drop_empty_id_lists_removes_shells_only() {
        // Both spellings of an empty list (self-closed and
        // open/close pair) are shells; the populated list and the
        // two always-required lists must survive untouched.
        let xml = r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:notesMasterIdLst/><p:handoutMasterIdLst></p:handoutMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId3"/></p:sldIdLst></p:presentation>"#;
        let mut root = parse_xml(xml, PRESENTATION).unwrap();
        drop_empty_id_lists(&mut root);
        let out = String::from_utf8(serialize_xml(&root)).unwrap();
        assert!(!out.contains("notesMasterIdLst"), "shell kept: {out}");
        assert!(!out.contains("handoutMasterIdLst"), "shell kept: {out}");
        assert!(out.contains("sldMasterIdLst"), "required list lost: {out}");
        assert!(out.contains("sldIdLst"), "required list lost: {out}");

        let xml = r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:handoutMasterIdLst><p:handoutMasterId r:id="rId2"/></p:handoutMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId3"/></p:sldIdLst></p:presentation>"#;
        let mut root = parse_xml(xml, PRESENTATION).unwrap();
        drop_empty_id_lists(&mut root);
        let out = String::from_utf8(serialize_xml(&root)).unwrap();
        assert!(
            out.contains("handoutMasterId"),
            "populated list dropped: {out}"
        );
    }

        #[test]
    fn empty_id_lists_fail_the_export_gate() {
        let xml = r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:handoutMasterIdLst/><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let pkg = pkg_with_presentation(xml);
        let errs = integrity::integrity_errors(&pkg, IntegrityScope::Export);
        assert!(
            errs.iter().any(|e| e.contains("handoutMasterIdLst")),
            "gate missed the empty handout list: {errs:?}"
        );
        // The same deck without the shell is clean for the three
        // metadata families this test has always covered (the bare
        // fixture is not a complete deck, so the structural and
        // chain families are out of scope here by construction).
        let xml = r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let pkg = pkg_with_presentation(xml);
        let metadata: Vec<String> = integrity::integrity_issues(&pkg, IntegrityScope::Export)
            .into_iter()
            .filter(|issue| matches!(issue.check, "docprops" | "sections" | "empty-list"))
            .map(|issue| issue.detail)
            .collect();
        assert!(metadata.is_empty(), "false positives: {metadata:?}");
    }
    #[test]
    fn deck_sections_none_without_section_list() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let pkg = pkg_with_presentation(xml);
        assert_eq!(deck_sections(&pkg).unwrap(), None);
    }

    #[test]
    fn resolve_targets() {
        assert_eq!(
            resolve_target("ppt/presentation.xml", "slides/slide1.xml"),
            "ppt/slides/slide1.xml"
        );
        assert_eq!(
            resolve_target("ppt/slides/slide1.xml", "../media/a.png"),
            "ppt/media/a.png"
        );
        assert_eq!(
            resolve_target("ppt/slides/_rels/slide1.xml.rels", "../media/a.png"),
            "ppt/media/a.png"
        );
        // `..` cannot climb out of the package.
        assert_eq!(
            resolve_target("ppt/slides/slide1.xml", "../../../x.xml"),
            "x.xml"
        );
        assert_eq!(
            rels_part_name("ppt/slides/slide1.xml"),
            "ppt/slides/_rels/slide1.xml.rels"
        );
        assert_eq!(
            described_part("ppt/slides/_rels/slide1.xml.rels"),
            "ppt/slides/slide1.xml"
        );
        assert_eq!(described_part("_rels/.rels"), "");
    }
}

// ---------- page-level text-run access (visual page editor) ----------
/// Text escaping for the run-surgery splice below (its replacements
/// are written back into the slide XML byte stream, which is never
/// reserialized). Backed by craft-xml's escaper — the same three
/// replacements the old hand-written helper made.
fn xml_escape_text(s: &str) -> String {
    craft_xml::esc(s)
}

fn xml_unescape_text(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The text runs (`<a:t>` contents, XML-unescaped, in document order)
/// of one slide of the package. `slide_idx` is 0-based deck order.
/// This is the read side of the page-level visual editor: the client
fn next_text_run_span(xml: &str) -> Option<(usize, usize, usize)> {
    let mut offset = 0usize;
    while let Some(pos) = xml[offset..].find("<a:t") {
        let start = offset + pos;
        let after = &xml[start + 4..];
        let next_ch = after.chars().next();
        if !matches!(next_ch, Some('>') | Some('/')) && !next_ch.is_some_and(char::is_whitespace) {
            offset = start + 4;
            continue;
        }
        let gt = after.find('>')?;
        if gt > 0 && after.as_bytes()[gt - 1] == b'/' {
            offset = start + 4 + gt + 1;
            continue;
        }
        let open_end = start + 4 + gt + 1;
        let close_rel = xml[open_end..].find("</a:t>")?;
        return Some((open_end, open_end + close_rel, open_end + close_rel + 6));
    }
    None
}

fn balanced_element_span(xml: &str, tag: &str) -> Option<(usize, usize)> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut offset = 0usize;
    while let Some(pos) = xml[offset..].find(&open_prefix) {
        let start = offset + pos;
        let after = &xml[start + open_prefix.len()..];
        let next_ch = after.chars().next();
        if !matches!(next_ch, Some('>') | Some('/')) && !next_ch.is_some_and(char::is_whitespace) {
            offset = start + open_prefix.len();
            continue;
        }
        let (_, _, tag_end, _, sc) = next_tag(xml, start)?;
        if sc {
            return Some((start, tag_end));
        }
        let close_rel = xml[tag_end..].find(&close_tag)?;
        return Some((start, tag_end + close_rel + close_tag.len()));
    }
    None
}

/// shows one editable field per run.
pub fn slide_text_runs(pkg: &Package, slide_idx: usize) -> PptxResult<Vec<String>> {
    let refs = slides(pkg)?;
    let sref = refs
        .get(slide_idx)
        .ok_or_else(|| format!("slide index {slide_idx} out of range"))?;
    let xml = pkg.get_text(&sref.part)?;
    let mut out = Vec::new();
    let mut rest = xml.as_str();
    while let Some((inner_start, inner_end, next_pos)) = next_text_run_span(rest) {
        out.push(xml_unescape_text(&rest[inner_start..inner_end]));
        rest = &rest[next_pos..];
    }
    Ok(out)
}

/// Replace the contents of individual text runs of one slide, in
/// place. `edits` are (run_index, new_text); run indices follow
/// `slide_text_runs`. New text is XML-escaped on write. Returns the
/// number of runs actually replaced. Runs are `<a:t>` elements
/// (including attributes such as `xml:space="preserve"`).
pub fn replace_slide_text_runs(
    pkg: &mut Package,
    slide_idx: usize,
    edits: &[(usize, String)],
) -> PptxResult<usize> {
    if edits.is_empty() {
        return Ok(0);
    }
    let refs = slides(pkg)?;
    let sref = refs
        .get(slide_idx)
        .ok_or_else(|| format!("slide index {slide_idx} out of range"))?;
    let part = sref.part.clone();
    let xml = pkg.get_text(&part)?;
    let mut spans = Vec::new();
    let mut pos = 0usize;
    while let Some((inner_start, inner_end, next_pos)) = next_text_run_span(&xml[pos..]) {
        spans.push((pos + inner_start, pos + inner_end));
        pos += next_pos;
    }
    let mut replacements: std::collections::BTreeMap<usize, String> = Default::default();
    for (run, text) in edits {
        if *run < spans.len() {
            replacements.insert(*run, xml_escape_text(text));
        }
    }
    if replacements.is_empty() {
        return Ok(0);
    }
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    for (idx, (s, e)) in spans.iter().enumerate() {
        out.push_str(&xml[cursor..*s]);
        if let Some(new_val) = replacements.get(&idx) {
            out.push_str(new_val);
        } else {
            out.push_str(&xml[*s..*e]);
        }
        cursor = *e;
    }
    out.push_str(&xml[cursor..]);
    pkg.parts.insert(part, out.into_bytes());
    Ok(replacements.len())
}

// ---------- slide element model (visual page editor v2) ----------
//
// The v1 editor treated a slide as a flat list of `<a:t>` runs. The v2
// editor needs the slide's actual element tree: which shapes, pictures
// and lines sit where, and how their text is styled. This section is
// the read/write pair for that model, in the same string-scanning
// style as the rest of this file (no XML DOM in the workspace).
// Group members retain their ordering and coordinate space.

/// Direct formatting of one text run, as the editor exposes it: font
/// size in points, bold, and an "RRGGBB" color. `None` = the run
/// carries no explicit value (inherits from layout/master).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunStyle {
    pub sz: Option<f32>,
    pub b: Option<bool>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElRun {
    pub text: String,
    pub style: RunStyle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElPara {
    pub runs: Vec<ElRun>,
}

/// One top-level element of a slide's `<p:spTree>`, in document order.
/// Geometry is EMU (914400 per inch); `rot` is in 60000ths of a
/// degree. `has_xfrm` is false when the element inherits its transform
/// from the layout (no `<a:off>` of its own) — such elements can be
/// restyled but not moved until they gain an explicit transform.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SlideElement {
    pub kind: String, // text | shape | picture | line | graphic | group
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub cx: i64,
    pub cy: i64,
    pub rot: i64,
    pub flip_h: bool,
    pub flip_v: bool,
    pub has_xfrm: bool,
    pub geom: Option<String>,
    pub line_color: Option<String>,
    pub group_view: Option<[i64; 4]>,
    pub children: Vec<SlideElement>,
    pub media: Option<String>,
    pub paras: Vec<ElPara>,
}

/// Minimal tag tokenizer: returns (name, start, end, closing,
/// self_closing) for the first tag at or after `from`. Comments and
/// processing instructions are skipped; quoted attribute values may
/// contain `>`.
fn next_tag(xml: &str, from: usize) -> Option<(String, usize, usize, bool, bool)> {
    let bytes = xml.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if xml[i..].starts_with("<!--") {
            i = xml[i..].find("-->")? + i + 3;
            continue;
        }
        if xml[i..].starts_with("<?") {
            i = xml[i..].find("?>")? + i + 2;
            continue;
        }
        if xml[i..].starts_with("<!") {
            i = xml[i..].find('>')? + i + 1;
            continue;
        }
        let closing = xml[i..].starts_with("</");
        let name_start = if closing { i + 2 } else { i + 1 };
        let mut j = name_start;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b':' | b'_' | b'-' | b'.'))
        {
            j += 1;
        }
        if j == name_start {
            i += 1;
            continue;
        }
        let name = xml[name_start..j].to_string();
        let mut k = j;
        let mut quote: Option<u8> = None;
        while k < bytes.len() {
            match quote {
                Some(q) => {
                    if bytes[k] == q {
                        quote = None;
                    }
                }
                None => match bytes[k] {
                    b'"' | b'\'' => quote = Some(bytes[k]),
                    b'>' => break,
                    _ => {}
                },
            }
            k += 1;
        }
        if k >= bytes.len() {
            return None;
        }
        let self_closing = !closing && k > i && bytes[k - 1] == b'/';
        return Some((name, i, k + 1, closing, self_closing));
    }
    None
}

/// Spans of the direct children of a fragment (whose own root tag has
/// already been stripped) whose tag is in `names`. Returns (tag,
/// start, end), end just past the matching close tag.
fn child_spans(xml: &str, names: &[&str]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut cur: Option<(String, usize, usize)> = None; // (tag, start, depth at open)
    let mut pos = 0usize;
    while let Some((name, s, e, closing, self_closing)) = next_tag(xml, pos) {
        pos = e;
        if closing {
            depth = depth.saturating_sub(1);
            if let Some((tag, start, d)) = &cur {
                if *d == depth && *tag == name {
                    out.push((tag.clone(), *start, e));
                    cur = None;
                }
            }
            continue;
        }
        if depth == 0 && cur.is_none() && names.contains(&name.as_str()) {
            if self_closing {
                out.push((name.clone(), s, e));
                continue;
            }
            cur = Some((name.clone(), s, depth));
        }
        if !self_closing {
            depth += 1;
        }
    }
    out
}

/// The content between a block's first `>` and its final `<`.
fn tag_inner(block: &str) -> &str {
    let s = block.find('>').map(|i| i + 1).unwrap_or(0);
    let e = block.rfind('<').unwrap_or(block.len());
    if e >= s {
        &block[s..e]
    } else {
        ""
    }
}

/// The raw text of the first `<open...>` tag inside `block`.
fn find_tag_text<'a>(block: &'a str, open: &str) -> Option<&'a str> {
    let s = block.find(open)?;
    // Guard against prefix collisions, same as scan_elements.
    let after = &block[s + open.len()..];
    if after
        .chars()
        .next()
        .map(|c| c.is_ascii_alphanumeric())
        .unwrap_or(false)
    {
        return None;
    }
    let (_, _, e, _, _) = next_tag(block, s)?;
    Some(&block[s..e])
}

fn find_tag_attr(block: &str, open: &str, name: &str) -> Option<String> {
    let tag = find_tag_text(block, open)?;
    attr(tag, name).map(str::to_string)
}

fn parse_i64(s: Option<String>) -> i64 {
    s.and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// (x, y, cx, cy, has_xfrm) from an element block: the first
/// `<a:off>` / `<a:ext>` in document order are the element's own
/// transform (they precede any text body).
fn geom_of(block: &str) -> (i64, i64, i64, i64, bool) {
    let has = block.contains("<a:off");
    (
        parse_i64(find_tag_attr(block, "<a:off", "x")),
        parse_i64(find_tag_attr(block, "<a:off", "y")),
        parse_i64(find_tag_attr(block, "<a:ext", "cx")),
        parse_i64(find_tag_attr(block, "<a:ext", "cy")),
        has,
    )
}

fn parse_run_style(rblock: &str) -> RunStyle {
    let mut st = RunStyle {
        sz: None,
        b: None,
        color: None,
    };
    if let Some(rp) = find_tag_text(rblock, "<a:rPr") {
        if let Some(v) = attr(rp, "sz") {
            st.sz = v.parse::<f32>().ok().map(|h| h / 100.0);
        }
        if let Some(v) = attr(rp, "b") {
            st.b = Some(v == "1" || v.eq_ignore_ascii_case("true"));
        }
    }
    // The fill lives inside the (non-self-closing) rPr element.
    if let Some(s) = rblock.find("<a:solidFill>") {
        if let Some(v) = find_tag_attr(&rblock[s..], "<a:srgbClr", "val") {
            st.color = Some(v.to_uppercase());
        }
    }
    st
}

fn parse_paras(block: &str) -> Vec<ElPara> {
    let Some(ts) = block.find("<p:txBody>") else {
        return Vec::new();
    };
    let inner = tag_inner(&block[ts..]);
    let mut paras = Vec::new();
    for (_, ps, pe) in child_spans(inner, &["a:p"]) {
        let pblock = &inner[ps..pe];
        let pinner = tag_inner(pblock);
        let mut runs = Vec::new();
        for (_, rs, re) in child_spans(pinner, &["a:r", "a:fld"]) {
            let rblock = &pinner[rs..re];
            let text = match (rblock.find("<a:t>"), rblock.find("</a:t>")) {
                (Some(a), Some(b)) if b > a => xml_unescape_text(&rblock[a + "<a:t>".len()..b]),
                _ => String::new(),
            };
            runs.push(ElRun {
                text,
                style: parse_run_style(rblock),
            });
        }
        paras.push(ElPara { runs });
    }
    paras
}

fn picture_media(pkg: &Package, slide_part: &str, block: &str) -> Option<String> {
    let s = block.find("r:embed=\"")? + "r:embed=\"".len();
    let e = block[s..].find('"')? + s;
    let rid = &block[s..e];
    let (dir, file) = slide_part.rsplit_once('/')?;
    let rels_part = format!("{dir}/_rels/{file}.rels");
    let rels_xml = pkg.get_text(&rels_part).ok()?;
    let rel = parse_rels(&rels_xml).into_iter().find(|r| r.id == rid)?;
    if rel.external {
        return None;
    }
    Some(resolve_target(slide_part, &rel.target))
}

fn parse_element(
    pkg: &Package,
    slide_part: &str,
    tag: &str,
    block: &str,
    depth: usize,
) -> SlideElement {
    let paras = if tag == "p:grpSp" {
        Vec::new()
    } else {
        parse_paras(block)
    };
    let geom = find_tag_attr(block, "<a:prstGeom", "prst");
    let kind = match tag {
        "p:pic" => "picture",
        "p:cxnSp" => "line",
        "p:graphicFrame" => "graphic",
        "p:grpSp" => "group",
        _ => {
            if paras.iter().any(|p| !p.runs.is_empty()) {
                "text"
            } else if geom.as_deref() == Some("line") {
                "line"
            } else {
                "shape"
            }
        }
    }
    .to_string();
    let (x, y, cx, cy, has_xfrm) = geom_of(block);
    let rot = find_tag_text(block, "<a:xfrm")
        .or_else(|| find_tag_text(block, "<p:xfrm"))
        .and_then(|t| attr(t, "rot").map(str::to_string))
        .map(|v| v.parse().unwrap_or(0))
        .unwrap_or(0);
    let media = if kind == "picture" {
        picture_media(pkg, slide_part, block)
    } else {
        None
    };
    let children = if kind == "group" && depth < 32 {
        group_inner_span(block)
            .map(|(inside, end)| {
                let inner = &block[inside..end];
                child_spans(inner, &EL_TAGS)
                    .into_iter()
                    .map(|(tag, a, b)| {
                        parse_element(pkg, slide_part, &tag, &inner[a..b], depth + 1)
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let group_view = (kind == "group").then(|| {
        [
            parse_i64(find_tag_attr(block, "<a:chOff", "x")),
            parse_i64(find_tag_attr(block, "<a:chOff", "y")),
            parse_i64(find_tag_attr(block, "<a:chExt", "cx")),
            parse_i64(find_tag_attr(block, "<a:chExt", "cy")),
        ]
    });
    let xfrm = find_tag_text(block, "<a:xfrm")
        .or_else(|| find_tag_text(block, "<p:xfrm"))
        .unwrap_or("");
    let flag = |name| matches!(attr(xfrm, name), Some("1" | "true"));
    SlideElement {
        flip_h: flag("flipH"),
        flip_v: flag("flipV"),
        line_color: (kind == "line").then(|| line_color(block)).flatten(),
        group_view,
        children,
        kind,
        name: find_tag_attr(block, "<p:cNvPr", "name").unwrap_or_default(),
        x,
        y,
        cx,
        cy,
        rot,
        has_xfrm,
        geom,
        media,
        paras,
    }
}

fn sp_tree_inner(xml: &str) -> Option<(usize, usize)> {
    let s = xml.find("<p:spTree>")? + "<p:spTree>".len();
    let e = xml[s..].find("</p:spTree>")? + s;
    Some((s, e))
}

const EL_TAGS: [&str; 5] = ["p:sp", "p:pic", "p:cxnSp", "p:graphicFrame", "p:grpSp"];

/// Slide size in EMU from `<p:sldSz>` (16:9 default when absent).
pub fn slide_size(pkg: &Package) -> (i64, i64) {
    let pres = pkg.get_text(PRESENTATION).unwrap_or_default();
    for el in scan_elements(&pres, "<p:sldSz") {
        let cx = attr(el, "cx")
            .and_then(|v| v.parse().ok())
            .unwrap_or(12192000);
        let cy = attr(el, "cy")
            .and_then(|v| v.parse().ok())
            .unwrap_or(6858000);
        return (cx, cy);
    }
    (12192000, 6858000)
}

/// The top-level elements of one slide, in document order — the v2
/// editor's read side (companion to `slide_text_runs`).
pub fn slide_elements(pkg: &Package, slide_idx: usize) -> PptxResult<Vec<SlideElement>> {
    let refs = slides(pkg)?;
    let sref = refs
        .get(slide_idx)
        .ok_or_else(|| format!("slide index {slide_idx} out of range"))?;
    let xml = pkg.get_text(&sref.part)?;
    let (ts, te) = sp_tree_inner(&xml).ok_or("slide has no spTree")?;
    let inner = &xml[ts..te];
    let mut out = Vec::new();
    for (tag, s, e) in child_spans(inner, &EL_TAGS) {
        out.push(parse_element(pkg, &sref.part, &tag, &inner[s..e], 0));
    }
    Ok(out)
}

// ---------- element write side ----------

/// One edit operation against one slide, applied in list order.
/// Indices address the document as it evolves: structural ops are
/// emitted by the caller in an order that keeps indices valid
/// (updates first, deletions descending, insertions ascending).
pub enum SlideOp {
    SetText {
        el: usize,
        para: usize,
        run: usize,
        text: String,
    },
    SetStyle {
        el: usize,
        para: usize,
        run: usize,
        sz: Option<f32>,
        b: Option<bool>,
        color: Option<String>,
    },
    AddPara {
        el: usize,
        after: Option<usize>,
        text: String,
    },
    DeletePara {
        el: usize,
        para: usize,
    },
    AddRun {
        el: usize,
        para: usize,
        text: String,
    },
    DeleteRun {
        el: usize,
        para: usize,
        run: usize,
    },
    Move {
        el: usize,
        x: i64,
        y: i64,
    },
    Resize {
        el: usize,
        cx: i64,
        cy: i64,
    },
    ReplacePic {
        el: usize,
        bytes: Vec<u8>,
        ext: String,
    },
    ResetStyle {
        el: usize,
        para: usize,
        run: usize,
    },
    LineColor {
        el: usize,
        color: String,
    },
    Preset {
        el: usize,
        preset: String,
    },
    AddElement(NewSlideElement),
    InGroup {
        parents: Vec<usize>,
        op: Box<SlideOp>,
    },
}

/// Rewrite (or insert) attribute `name` on the tag starting at
/// `tag_start` within `xml`.
fn set_tag_attr(xml: &str, tag_start: usize, name: &str, value: &str) -> String {
    let Some((_, _, tag_end, _, self_closing)) = next_tag(xml, tag_start) else {
        return xml.to_string();
    };
    let tag = &xml[tag_start..tag_end];
    let pat = format!(" {name}=\"");
    let new_tag = if let Some(p) = tag.find(&pat) {
        let vs = p + pat.len();
        let ve = tag[vs..].find('"').map(|i| vs + i).unwrap_or(vs);
        format!("{}{}{}", &tag[..vs], value, &tag[ve..])
    } else if self_closing {
        format!("{} {}=\"{}\"/>", &tag[..tag.len() - 2], name, value)
    } else {
        format!("{} {}=\"{}\">", &tag[..tag.len() - 1], name, value)
    };
    format!("{}{}{}", &xml[..tag_start], new_tag, &xml[tag_end..])
}

/// Paragraph spans (absolute, within the element block).
fn para_spans(block: &str) -> Vec<(usize, usize)> {
    let Some(ts) = block.find("<p:txBody").filter(|&i| {
        let ch = block[i + 9..].chars().next();
        ch == Some('>') || ch.is_some_and(char::is_whitespace)
    }) else {
        return Vec::new();
    };
    let tbody = &block[ts..];
    let inner = tag_inner(tbody);
    let inner_start = ts + tbody.find('>').map(|i| i + 1).unwrap_or(0);
    child_spans(inner, &["a:p"])
        .into_iter()
        .map(|(_, s, e)| (inner_start + s, inner_start + e))
        .collect()
}

/// Run spans (absolute, within the element block) of one paragraph.
fn run_spans(block: &str, para: (usize, usize)) -> Vec<(usize, usize)> {
    let pblock = &block[para.0..para.1];
    let inner_start = para.0 + pblock.find('>').map(|i| i + 1).unwrap_or(0);
    let inner = tag_inner(pblock);
    child_spans(inner, &["a:r", "a:fld"])
        .into_iter()
        .map(|(_, s, e)| (inner_start + s, inner_start + e))
        .collect()
}

/// The `<a:pPr.../>` / `<a:pPr>...</a:pPr>` text of a paragraph, if any.
fn para_ppr(pblock: &str) -> String {
    let Some(s) = pblock.find("<a:pPr") else {
        return String::new();
    };
    let rest = &pblock[s..];
    if let Some((_, _, e, _, sc)) = next_tag(rest, 0) {
        if sc {
            return rest[..e].to_string();
        }
        if let Some(c) = rest.find("</a:pPr>") {
            return rest[..c + "</a:pPr>".len()].to_string();
        }
    }
    String::new()
}

/// The first run's `<a:rPr...>` tag text within a block (style
/// template for cloned runs/paragraphs).
fn first_rpr(block: &str) -> String {
    balanced_element_span(block, "a:rPr")
        .map(|(s, e)| block[s..e].to_string())
        .unwrap_or_else(|| "<a:rPr lang=\"zh-CN\" dirty=\"0\"/>".to_string())
}

fn splice(xml: &str, span: (usize, usize), replacement: &str) -> String {
    format!("{}{}{}", &xml[..span.0], replacement, &xml[span.1..])
}

/// Apply a style change to one run block (`<a:r>...</a:r>`).
fn style_run_block(rb: &str, sz: Option<f32>, b: Option<bool>, color: Option<String>) -> String {
    let mut out = rb.to_string();
    let attrs: Vec<(&str, String)> = {
        let mut v: Vec<(&str, String)> = Vec::new();
        if let Some(s) = sz {
            v.push(("sz", format!("{}", (s * 100.0).round() as i64)));
        }
        if let Some(bv) = b {
            v.push(("b", if bv { "1" } else { "0" }.to_string()));
        }
        v
    };
    match out.find("<a:rPr") {
        Some(rp_start) => {
            for (name, value) in &attrs {
                out = set_tag_attr(&out, rp_start, name, value);
            }
            if let Some(c) = &color {
                let fill = format!("<a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill>");
                if let Some(updated) = replace_element_fill(&out, rp_start, "a:rPr", &fill) {
                    out = updated;
                }
            }
        }
        None => {
            // No rPr: insert one right after the run's open tag.
            let mut rpr = String::from("<a:rPr lang=\"zh-CN\" dirty=\"0\"");
            for (name, value) in &attrs {
                rpr.push_str(&format!(" {name}=\"{value}\""));
            }
            if let Some(c) = &color {
                rpr.push_str(&format!(
                    "><a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill></a:rPr>"
                ));
            } else {
                rpr.push_str("/>");
            }
            let open_end = out.find('>').map(|i| i + 1).unwrap_or(0);
            out = format!("{}{}{}", &out[..open_end], rpr, &out[open_end..]);
        }
    }
    out
}

fn op_set_text(block: &str, para: usize, run: usize, text: &str) -> Option<String> {
    let p = *para_spans(block).get(para)?;
    let r = *run_spans(block, p).get(run)?;
    let rb = &block[r.0..r.1];
    let esc = xml_escape_text(text);
    let new_rb = if let Some((inner_start, inner_end, _)) = next_text_run_span(rb) {
        format!("{}{}{}", &rb[..inner_start], esc, &rb[inner_end..])
    } else if rb.contains("<a:t/>") {
        rb.replace("<a:t/>", &format!("<a:t>{esc}</a:t>"))
    } else {
        // Append a text node before the run's close tag.
        let close = rb.rfind("</a:")?;
        format!("{}<a:t>{esc}</a:t>{}", &rb[..close], &rb[close..])
    };
    Some(splice(block, r, &new_rb))
}

fn op_set_style(
    block: &str,
    para: usize,
    run: usize,
    sz: Option<f32>,
    b: Option<bool>,
    color: Option<String>,
) -> Option<String> {
    let p = *para_spans(block).get(para)?;
    let r = *run_spans(block, p).get(run)?;
    let new_rb = style_run_block(&block[r.0..r.1], sz, b, color);
    Some(splice(block, r, &new_rb))
}

fn op_add_para(block: &str, after: Option<usize>, text: &str) -> Option<String> {
    let spans = para_spans(block);
    let (insert_at, template) = match after {
        Some(i) => {
            let sp = *spans.get(i)?;
            (sp.1, block[sp.0..sp.1].to_string())
        }
        None => match spans.last() {
            Some(sp) => (sp.1, block[sp.0..sp.1].to_string()),
            None => {
                // No paragraphs yet: insert before </p:txBody>.
                let te = block.find("</p:txBody>")?;
                (te, String::new())
            }
        },
    };
    let ppr = para_ppr(&template);
    let rpr = first_rpr(&template);
    let new_para = format!(
        "<a:p>{}<a:r>{}<a:t>{}</a:t></a:r></a:p>",
        ppr,
        rpr,
        xml_escape_text(text)
    );
    Some(format!(
        "{}{}{}",
        &block[..insert_at],
        new_para,
        &block[insert_at..]
    ))
}

fn op_delete_para(block: &str, para: usize) -> Option<String> {
    let spans = para_spans(block);
    if spans.len() <= 1 {
        return None; // never leave a text body paragraph-less
    }
    let sp = *spans.get(para)?;
    Some(splice(block, sp, ""))
}

fn op_add_run(block: &str, para: usize, text: &str) -> Option<String> {
    let p = *para_spans(block).get(para)?;
    let pblock = &block[p.0..p.1];
    let rpr = first_rpr(pblock);
    let new_run = format!("<a:r>{}<a:t>{}</a:t></a:r>", rpr, xml_escape_text(text));
    if pblock.ends_with("/>") {
        // A self-closing empty paragraph: expand it around the run.
        return Some(splice(block, p, &format!("<a:p>{new_run}</a:p>")));
    }
    // Insert before <a:endParaRPr> when present, else before </a:p>.
    let insert_at = match pblock.find("<a:endParaRPr") {
        Some(i) => p.0 + i,
        None => p.1 - "</a:p>".len(),
    };
    Some(format!(
        "{}{}{}",
        &block[..insert_at],
        new_run,
        &block[insert_at..]
    ))
}

fn op_delete_run(block: &str, para: usize, run: usize) -> Option<String> {
    let p = *para_spans(block).get(para)?;
    let r = *run_spans(block, p).get(run)?;
    Some(splice(block, r, ""))
}

fn op_move_resize(
    block: &str,
    new_off: Option<(i64, i64)>,
    new_ext: Option<(i64, i64)>,
) -> Option<String> {
    let mut out = block.to_string();
    if !out.contains("<a:off") {
        // No explicit transform: insert one into the property bag so
        // the element stops inheriting its position from the layout.
        let (x, y) = new_off.unwrap_or((0, 0));
        let (cx, cy) = new_ext.unwrap_or_else(|| {
            let g = geom_of(&out);
            (g.2, g.3)
        });
        let xfrm = format!(
            "<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>"
        );
        if let Some(xs) = out.find("<a:xfrm") {
            let (_, _, xe, _, xsc) = next_tag(&out, xs)?;
            if xsc {
                return Some(format!("{}{}{}", &out[..xs], xfrm, &out[xe..]));
            }
            if let Some(xc) = out[xe..].find("</a:xfrm>") {
                let xend = xe + xc + "</a:xfrm>".len();
                return Some(format!("{}{}{}", &out[..xs], xfrm, &out[xend..]));
            }
        }
        let anchor = ["<p:spPr>", "<p:spPr ", "<p:spPr/>", "<p:grpSpPr>", "<p:grpSpPr ", "<p:grpSpPr/>"]
            .iter()
            .filter_map(|a| out.find(a))
            .min()?;
        let (_, _, tag_end, _, sc) = next_tag(&out, anchor)?;
        if sc {
            let open_tag = out[anchor..tag_end].trim_end_matches("/>");
            let tag_name = open_tag[1..].split_whitespace().next()?;
            return Some(format!(
                "{}{open_tag}>{xfrm}</{tag_name}>{}",
                &out[..anchor],
                &out[tag_end..]
            ));
        }
        out = format!("{}{}{}", &out[..tag_end], xfrm, &out[tag_end..]);
        return Some(out);
    }
    if let Some((x, y)) = new_off {
        let s = out.find("<a:off")?;
        out = set_tag_attr(&out, s, "x", &x.to_string());
        let s = out.find("<a:off")?;
        out = set_tag_attr(&out, s, "y", &y.to_string());
    }
    if let Some((cx, cy)) = new_ext {
        match out.find("<a:ext") {
            Some(s) => {
                out = set_tag_attr(&out, s, "cx", &cx.to_string());
                let s = out.find("<a:ext")?;
                out = set_tag_attr(&out, s, "cy", &cy.to_string());
            }
            None => {
                // off without ext: add the ext right after the off tag.
                let s = out.find("<a:off")?;
                let (_, _, e, _, _) = next_tag(&out, s)?;
                out = format!("{}<a:ext cx=\"{cx}\" cy=\"{cy}\"/>{}", &out[..e], &out[e..]);
            }
        }
    }
    Some(out)
}

fn content_type_for(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "tif" | "tiff" => "image/tiff",
        _ => "application/octet-stream",
    }
}

fn ensure_content_type(pkg: &mut Package, ext: &str) {
    let Ok(ct) = pkg.get_text(CONTENT_TYPES) else {
        return;
    };
    let ext_lower = ext.to_ascii_lowercase();
    if ct
        .to_ascii_lowercase()
        .contains(&format!("extension=\"{ext_lower}\""))
    {
        return;
    }
    let Some(pos) = ct.find("</Types>") else {
        return;
    };
    let add = format!(
        "<Default Extension=\"{ext_lower}\" ContentType=\"{}\"/>",
        content_type_for(&ext_lower)
    );
    let out = format!("{}{}{}", &ct[..pos], add, &ct[pos..]);
    pkg.parts
        .insert(CONTENT_TYPES.to_string(), out.into_bytes());
}

/// Replace only this picture's embed reference; other uses of the old relationship remain intact.
fn op_replace_pic(
    pkg: &mut Package,
    slide_part: &str,
    block: &str,
    bytes: &[u8],
    ext: &str,
) -> PptxResult<Option<String>> {
    let Some(blip) = find_tag_text(block, "<a:blip") else {
        return Ok(None);
    };
    if attr(blip, "r:embed").is_none() {
        return Ok(None);
    }
    let start = block.find(blip).ok_or("找不到图片节点")?;
    let id = add_picture_relationship(pkg, slide_part, bytes, ext)?;
    Ok(Some(set_tag_attr(block, start, "r:embed", &id)))
}

/// Apply a batch of element operations to one slide of the package.
/// Returns the number of operations that actually changed something.
pub fn apply_slide_ops(pkg: &mut Package, slide_idx: usize, ops: &[SlideOp]) -> PptxResult<usize> {
    if ops.is_empty() {
        return Ok(0);
    }
    let mut staged = pkg.clone();
    let refs = slides(&staged)?;
    let sref = refs
        .get(slide_idx)
        .ok_or_else(|| format!("slide index {slide_idx} out of range"))?;
    let part = sref.part.clone();
    let mut xml = staged.get_text(&part)?;
    let mut applied = 0usize;
    for command in ops {
        let (parents, op) = match command {
            SlideOp::InGroup { parents, op } => (parents.as_slice(), op.as_ref()),
            op => (&[][..], op),
        };
        let span = |el| span_at(&xml, parents, el);
        let edit_element = |el, edit: &dyn Fn(&str) -> Option<String>| {
            span(el).and_then(|(a, b)| edit(&xml[a..b]).map(|new| splice(&xml, (a, b), &new)))
        };
        let next: Option<String> = match op {
            SlideOp::InGroup { .. } => return Err("不要嵌套组合操作封装".into()),
            SlideOp::AddElement(el) => {
                if !parents.is_empty() {
                    return Err("新增元素只能放在页面根层".into());
                }
                Some(add_element(&mut staged, &part, &xml, el)?)
            }
            SlideOp::ResetStyle { el, para, run } => {
                edit_element(*el, &|block| reset_run_style(block, *para, *run))
            }
            SlideOp::Preset { el, preset } => {
                edit_element(*el, &|block| change_preset(block, preset))
            }
            SlideOp::LineColor { el, color } => {
                if !valid_rgb(color) {
                    return Err("线条颜色必须为 RRGGBB".into());
                }
                edit_element(*el, &|block| set_line_color(block, color))
            }
            SlideOp::ReplacePic { el, bytes, ext } => {
                if let Some((a, b)) = span(*el) {
                    op_replace_pic(&mut staged, &part, &xml[a..b], bytes, ext)?
                        .map(|block| splice(&xml, (a, b), &block))
                } else {
                    None
                }
            }
            SlideOp::SetText {
                el,
                para,
                run,
                text,
            } => span(*el).and_then(|(s, e)| {
                op_set_text(&xml[s..e], *para, *run, text).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::SetStyle {
                el,
                para,
                run,
                sz,
                b,
                color,
            } => {
                if color.as_deref().is_some_and(|color| !valid_rgb(color)) {
                    return Err("文本颜色必须为 RRGGBB".into());
                }
                span(*el).and_then(|(s, e)| {
                    op_set_style(&xml[s..e], *para, *run, *sz, *b, color.clone())
                        .map(|nb| splice(&xml, (s, e), &nb))
                })
            }
            SlideOp::AddPara { el, after, text } => span(*el).and_then(|(s, e)| {
                op_add_para(&xml[s..e], *after, text).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::DeletePara { el, para } => span(*el).and_then(|(s, e)| {
                op_delete_para(&xml[s..e], *para).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::AddRun { el, para, text } => span(*el).and_then(|(s, e)| {
                op_add_run(&xml[s..e], *para, text).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::DeleteRun { el, para, run } => span(*el).and_then(|(s, e)| {
                op_delete_run(&xml[s..e], *para, *run).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::Move { el, x, y } => span(*el).and_then(|(s, e)| {
                op_move_resize(&xml[s..e], Some((*x, *y)), None).map(|nb| splice(&xml, (s, e), &nb))
            }),
            SlideOp::Resize { el, cx, cy } => span(*el).and_then(|(s, e)| {
                op_move_resize(&xml[s..e], None, Some((*cx, *cy)))
                    .map(|nb| splice(&xml, (s, e), &nb))
            }),
        };
        if let Some(nx) = next {
            if nx != xml {
                xml = nx;
                applied += 1;
            }
        }
    }
    if applied > 0 {
        staged.parts.insert(part, xml.into_bytes());
        *pkg = staged;
    }
    Ok(applied)
}
