//! The unified PPTX package integrity checker — the single
//! validation implementation behind every gate in this crate.
//!
//! Validation grew by accretion: `structural_errors` checked
//! content-type coverage, relationship targets and referenced
//! ids; the export gate separately checked docProps counts,
//! section partitioning and empty bookkeeping lists; and the
//! defect that shipped three times (PowerPoint repairing Qimu
//! exports) kept living in the gaps between the sets — the
//! emptied `handoutMasterIdLst` was invisible to every one of
//! them because an empty list references nothing. This module
//! is the consolidation: one checker, check families, two
//! scopes.
//!
//! * [`IntegrityScope::Structural`] — the import safety net's
//!   subset, exactly what `structural_errors` has always
//!   reported: content-type coverage, relationship targets
//!   exist, referenced relationship ids are defined. It must
//!   stay tolerant of other tools' imperfect decks: neither a
//!   hint layer (sections) nor a reader-recomputed cache
//!   (docProps) nor a strictness a foreign file may innocently
//!   fail may start rejecting imports.
//! * [`IntegrityScope::Export`] — everything in Structural,
//!   plus the strict families a deck Qimu ships must pass:
//!   content-type declarations that name real parts (and are
//!   never declared twice), every XML part actually parsing,
//!   the typed slide → layout → master → theme reference
//!   chains (with assembly family isolation, so one fragment's
//!   master can never end up wearing another fragment's
//!   theme), URI-shaped targets that are not marked External,
//!   docProps counts that agree with the deck, a section list
//!   that partitions the deck, no empty `*IdLst` bookkeeping
//!   shells anywhere, relationship ids unique within each
//!   .rels, every .rels anchored to a part that exists, each
//!   slide master's layout list wired in both directions to
//!   layouts of its own assembly family whose master edge
//!   points back at the master that lists them, every
//!   relationship node in every .rels carrying the
//!   attributes the format requires (the relationship parser
//!   downstream is deliberately tolerant and silently skips
//!   malformed nodes; the gate is where that silence ends),
//!   and every part reachable from the package root (media,
//!   themes and the convention parts — docProps, the qimu
//!   manifest — excepted: shared resources and parts
//!   carried by convention, not by relationship).
//!
//! Every issue names the part and, where applicable, the
//! relationship it was found on, so a failure can be located
//! without opening the package.

use super::*;
use craft_xml::{El, Local};
use std::collections::{BTreeMap, BTreeSet};

/// Which gate's strictness a validation run applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityScope {
    /// The import safety net (see module docs).
    Structural,
    /// The export gate (see module docs).
    Export,
}

/// One integrity problem, located.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityIssue {
    /// Check family: `content-types`, `relationships`,
    /// `references`, `xml`, `content-types-strict`, `chain`,
    /// `theme-family`, `external`, `docprops`, `sections`,
    /// `empty-list`, `reachability`, `master-layout`,
    /// `rels-nodes`.
    pub check: &'static str,
    /// The part the issue is located in (a `.rels` part for
    /// relationship problems, the part itself otherwise).
    pub part: String,
    /// The full human-readable message — the same text the
    /// string-based gates have always produced, so existing
    /// error surfaces read unchanged.
    pub detail: String,
}

impl IntegrityIssue {
    fn new(check: &'static str, part: &str, detail: String) -> Self {
        IntegrityIssue {
            check,
            part: part.to_string(),
            detail,
        }
    }
}

/// Run the unified checker over a package.
pub fn integrity_issues(pkg: &Package, scope: IntegrityScope) -> Vec<IntegrityIssue> {
    let mut issues = Vec::new();
    check_content_type_coverage(pkg, &mut issues);
    check_relationship_targets(pkg, &mut issues);
    check_referenced_ids_defined(pkg, &mut issues);
    if scope == IntegrityScope::Export {
        check_xml_parseable(pkg, &mut issues);
        check_content_types_strict(pkg, &mut issues);
        check_reference_chains(pkg, &mut issues);
        check_external_targets(pkg, &mut issues);
        check_doc_props(pkg, &mut issues);
        check_section_partition(pkg, &mut issues);
        check_empty_id_lists(pkg, &mut issues);
        check_relationship_id_uniqueness(pkg, &mut issues);
        check_reachability(pkg, &mut issues);
        check_master_layout(pkg, &mut issues);
        check_rels_nodes(pkg, &mut issues);
    }
    issues
}

/// Only the relationships family (every non-external
/// relationship target exists) — the one family the show
/// preflight gates on. Running the whole structural scope
/// there also paid content-type coverage and an XML parse
/// of every part per page, for findings the caller then
/// filtered away (2026-12-23 load speedup). The issues
/// are the same objects, in the same order, that
/// `integrity_issues(.., Structural)` interleaves.
pub fn relationship_issues(pkg: &Package) -> Vec<IntegrityIssue> {
    let mut issues = Vec::new();
    check_relationship_targets(pkg, &mut issues);
    issues
}

/// The checker's findings as plain messages, in family order —
/// the shape `structural_errors` and the export gate consume.
pub fn integrity_errors(pkg: &Package, scope: IntegrityScope) -> Vec<String> {
    integrity_issues(pkg, scope)
        .into_iter()
        .map(|issue| issue.detail)
        .collect()
}

// ---------------------------------------------------------------------
// Structural scope: the three families `structural_errors` has
// always reported, messages unchanged.
// ---------------------------------------------------------------------

/// Every part is covered by [Content_Types].xml (Override by
/// part name, then Default by extension, both case-insensitive —
/// craft-opc's reading).
fn check_content_type_coverage(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    let content_types = pkg
        .parts
        .get(CONTENT_TYPES)
        .map(|bytes| craft_opc::ContentTypes::parse(bytes))
        .unwrap_or_default();
    for name in pkg.parts.keys() {
        if name == CONTENT_TYPES {
            continue;
        }
        if content_types.of(name).is_none() {
            issues.push(IntegrityIssue::new(
                "content-types",
                name,
                format!("part {name} not covered by [Content_Types].xml"),
            ));
        }
    }
}

/// Every non-external relationship target exists.
fn check_relationship_targets(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for (name, bytes) in &pkg.parts {
        if !name.ends_with(".rels") {
            continue;
        }
        let described = described_part(name);
        let text = String::from_utf8_lossy(bytes);
        for rel in parse_rels(&text) {
            if rel.external {
                continue;
            }
            let target = resolve_target(&described, &rel.target);
            if !pkg.parts.contains_key(&target) {
                issues.push(IntegrityIssue::new(
                    "relationships",
                    name,
                    format!("{name}: relationship {} -> missing part {target}", rel.id),
                ));
            }
        }
    }
}

/// Every relationship id referenced by an `r:*` attribute is
/// defined by the part's own .rels (the reverse direction of
/// the target check: a .rels table can be perfectly resolvable
/// while the XML still points at an id pruning removed). Parts
/// that do not parse are skipped — their readability is other
/// layers' verdict.
fn check_referenced_ids_defined(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for name in pkg.parts.keys() {
        if !name.ends_with(".xml") || name == CONTENT_TYPES {
            continue;
        }
        let Ok(text) = pkg.get_text(name) else {
            continue;
        };
        let Ok(root) = parse_xml(&text, name) else {
            continue;
        };
        let rels_name = rels_part_name(name);
        let defined: BTreeSet<String> = pkg
            .parts
            .get(&rels_name)
            .map(|bytes| {
                parse_rels(&String::from_utf8_lossy(bytes))
                    .into_iter()
                    .map(|r| r.id)
                    .collect()
            })
            .unwrap_or_default();
        let mut refs: BTreeSet<String> = BTreeSet::new();
        collect_ref_ids(&root, &mut refs);
        for rid in refs {
            if !defined.contains(&rid) {
                issues.push(IntegrityIssue::new(
                    "references",
                    name,
                    format!("{name}: reference r:id=\"{rid}\" is not defined in {rels_name}"),
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------
// Export scope.
// ---------------------------------------------------------------------

/// Every XML part of an export must actually parse. The
/// structural families deliberately skip parts they cannot
/// read (their readability is "other layers' verdict"), but
/// at the export boundary there is no other layer: a slide,
/// a .rels or the presentation itself that no parser can
/// open is a file strict readers refuse, and an unreadable
/// .rels is worse — the relationship layer reads it as an
/// empty table, so every family downstream would judge a
/// fiction. (The import scope keeps the tolerance: another
/// tool's imperfect deck must not start failing imports
/// because its XML is exotic.)
fn check_xml_parseable(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for (name, bytes) in &pkg.parts {
        if !name.ends_with(".xml") && !name.ends_with(".rels") {
            continue;
        }
        let readable = String::from_utf8(bytes.clone())
            .ok()
            .and_then(|text| parse_xml(&text, name).ok());
        if readable.is_none() {
            issues.push(IntegrityIssue::new(
                "xml",
                name,
                format!("{name} 不是可读的 XML"),
            ));
        }
    }
}

/// [Content_Types].xml declarations must name reality: an
/// Override for a part the package does not hold is a stale
/// declaration strict readers trip over, and one extension
/// registered with two conflicting Defaults leaves a part's
/// type to chance (assembly refuses to *create* that state;
/// this is the gate for every other route to the boundary).
fn check_content_types_strict(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    let Some(text) = pkg.get_text(CONTENT_TYPES).ok() else {
        return;
    };
    let Ok(root) = parse_xml(&text, CONTENT_TYPES) else {
        return;
    };
    let mut defaults: BTreeMap<String, String> = BTreeMap::new();
    let mut overrides: BTreeMap<String, usize> = BTreeMap::new();
    for el in root.elements() {
        if el.is(Local("Override")) {
            if let Some(pn) = el.attr("PartName") {
                let part_name = pn.strip_prefix('/').unwrap_or(pn);
                *overrides.entry(part_name.to_string()).or_insert(0) += 1;
                if !pkg.parts.contains_key(part_name) {
                    issues.push(IntegrityIssue::new(
                        "content-types-strict",
                        CONTENT_TYPES,
                        format!("[Content_Types].xml 的 Override 指向不存在的 part {part_name}"),
                    ));
                }
            }
        } else if el.is(Local("Default")) {
            if let (Some(ext), Some(cty)) = (el.attr("Extension"), el.attr("ContentType")) {
                let key = ext.to_ascii_lowercase();
                if let Some(existing) = defaults.get(&key) {
                    if existing != cty {
                        issues.push(IntegrityIssue::new(
                            "content-types-strict",
                            CONTENT_TYPES,
                            format!(
                                "[Content_Types].xml 对扩展名 {ext} 登记了冲突的 Default 内容类型（{existing} 与 {cty}）"
                            ),
                        ));
                    }
                } else {
                    defaults.insert(key, cty.to_string());
                }
            }
        }
    }
    // One part, one declaration: a PartName declared twice
    // (with the same content type or a conflicting one)
    // leaves the part's type to the reader's tie-breaking —
    // the parser here reads first-wins, so the second
    // declaration is invisible to every other check.
    for (part_name, n) in &overrides {
        if *n > 1 {
            issues.push(IntegrityIssue::new(
                "content-types-strict",
                CONTENT_TYPES,
                format!("[Content_Types].xml 对 part {part_name} 重复声明了 {n} 条 Override"),
            ));
        }
    }
}

/// The relationships of one part (empty when the part has no
/// .rels or it does not parse — other families judge that).
fn rels_of(pkg: &Package, part: &str) -> Vec<Rel> {
    pkg.parts
        .get(&rels_part_name(part))
        .map(|bytes| parse_rels(&String::from_utf8_lossy(bytes)))
        .unwrap_or_default()
}

fn rels_of_type<'a>(rels: &'a [Rel], suffix: &str) -> Vec<&'a Rel> {
    rels.iter()
        .filter(|r| !r.external && r.ty.ends_with(suffix))
        .collect()
}

/// The assembly family a part belongs to: `assemble` renames
/// every imported fragment's parts with a per-fragment prefix
/// on the filename segment (`q1_…`, `q2x_…` on collision), so
/// parts sharing a prefix use the same theme family and the
/// unprefixed parts are the base deck's. A chain edge whose
/// ends carry different families means a fragment's slide,
/// layout or master was wired to another fragment's master or
/// theme — the cross-wiring （串线） that renders one deck's
/// pages in another deck's skin. Decks no qimu assembly touched
/// carry no prefixes and pass trivially.
pub(crate) fn family_of(part: &str) -> &str {
    let file = part.rsplit('/').next().unwrap_or(part);
    let bytes = file.as_bytes();
    if bytes.first() != Some(&b'q') {
        return "";
    }
    let mut i = 1;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 1 {
        return "";
    }
    let mut j = i;
    if j < bytes.len() && bytes[j] == b'x' {
        j += 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < bytes.len() && bytes[j] == b'_' {
        &file[..=j]
    } else {
        ""
    }
}

fn check_family_edge(
    issues: &mut Vec<IntegrityIssue>,
    source: &str,
    edge: &str,
    target: &str,
) {
    if family_of(source) != family_of(target) {
        issues.push(IntegrityIssue::new(
            "theme-family",
            source,
            format!(
                "{source} 的 {edge} 关系指向 {target}，两者不属于同一拼装片段家族（母版/主题串线）"
            ),
        ));
    }
}

/// One spine edge that must be unique and land in its own
/// directory: the count and location halves of the typed chain
/// checks. Target existence is the structural family's verdict;
/// a missing target is not reported twice.
fn check_unique_edge(
    issues: &mut Vec<IntegrityIssue>,
    pkg: &Package,
    source: &str,
    rels: &[Rel],
    suffix: &str,
    edge: &str,
    dir: &str,
    family: bool,
) {
    let found = rels_of_type(rels, suffix);
    if found.len() != 1 {
        issues.push(IntegrityIssue::new(
            "chain",
            source,
            format!("{source} 的 {edge} 关系应恰好 1 条，实际 {} 条", found.len()),
        ));
        return;
    }
    let target = resolve_target(source, &found[0].target);
    if pkg.parts.contains_key(&target) && !target.starts_with(dir) {
        issues.push(IntegrityIssue::new(
            "chain",
            source,
            format!("{source} 的 {edge} 关系指向 {target}，不在 {dir} 下"),
        ));
    }
    if family && pkg.parts.contains_key(&target) {
        check_family_edge(issues, source, edge, &target);
    }
}

/// The typed reference chains: presentation entries, and the
/// slide → layout → master → theme spine every page renders
/// through, plus the notes spine and embedded-object location.
/// The structural families prove targets *exist* and ids are
/// *defined*; these prove the wiring is the *right kind* — a
/// slide whose layout relationship was dropped or doubled, a
/// master pointing at a chart part as its "theme", a notes
/// slide with no way back to its slide all pass existence
/// checks and still break or corrupt rendering downstream.
fn check_reference_chains(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    // Package root: the officeDocument relationship must land
    // on the presentation part.
    let root_rels = pkg
        .parts
        .get("_rels/.rels")
        .map(|bytes| parse_rels(&String::from_utf8_lossy(bytes)))
        .unwrap_or_default();
    let office_docs = rels_of_type(&root_rels, "/officeDocument");
    if office_docs.is_empty() {
        issues.push(IntegrityIssue::new(
            "chain",
            "_rels/.rels",
            "_rels/.rels 缺少 officeDocument 关系".to_string(),
        ));
    } else {
        let target = resolve_target("", &office_docs[0].target);
        if target != PRESENTATION {
            issues.push(IntegrityIssue::new(
                "chain",
                "_rels/.rels",
                format!("_rels/.rels 的 officeDocument 关系指向 {target}，不是 {PRESENTATION}"),
            ));
        }
    }

    // Presentation bookkeeping entries must ride relationships
    // of their own type into their own directory.
    if let Ok(pres_text) = pkg.get_text(PRESENTATION) {
        if let Ok(pres_root) = parse_xml(&pres_text, PRESENTATION) {
            let pres_rels = rels_of(pkg, PRESENTATION);
            // First occurrence wins — craft-opc's reading of a
            // duplicated id, so the chain verdicts judge the
            // same relationship a reader will use (the
            // duplication itself is the uniqueness family's
            // report, not something to paper over by judging
            // the second entry instead).
            let mut by_id: BTreeMap<&str, &Rel> = BTreeMap::new();
            for r in &pres_rels {
                by_id.entry(r.id.as_str()).or_insert(r);
            }
            for (list, entry, suffix, edge, dir) in [
                ("sldMasterIdLst", "sldMasterId", "/slideMaster", "slideMaster", "ppt/slideMasters/"),
                ("sldIdLst", "sldId", "/slide", "slide", "ppt/slides/"),
                ("notesMasterIdLst", "notesMasterId", "/notesMaster", "notesMaster", "ppt/notesMasters/"),
                ("handoutMasterIdLst", "handoutMasterId", "/handoutMaster", "handoutMaster", "ppt/handoutMasters/"),
            ] {
                let Some(lst) = pres_root.find(Local(list)) else {
                    continue;
                };
                for el in lst.children(Local(entry)) {
                    let Some(rid) = el.attr_local("r:id") else {
                        continue;
                    };
                    let Some(rel) = by_id.get(rid) else {
                        continue; // undefined id: the references family's verdict
                    };
                    if !rel.ty.ends_with(suffix) {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            PRESENTATION,
                            format!(
                                "{PRESENTATION} 的 {list} 条目引用的关系 {rid} 类型不是 {edge}（实际 {}）",
                                rel.ty
                            ),
                        ));
                        continue;
                    }
                    let target = resolve_target(PRESENTATION, &rel.target);
                    if pkg.parts.contains_key(&target) && !target.starts_with(dir) {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            PRESENTATION,
                            format!(
                                "{PRESENTATION} 的 {list} 条目引用的 {edge} 关系指向 {target}，不在 {dir} 下"
                            ),
                        ));
                    }
                }
            }

            // The reverse direction of the same wiring: a
            // slide / slideMaster relationship that no
            // bookkeeping list references is a part the deck
            // carries but never presents (a deletion that
            // dropped the list entry but kept the wiring, or
            // an assembly that wired a slide it never listed).
            let listed = |list: &str, entry: &str| -> BTreeSet<String> {
                pres_root
                    .find(Local(list))
                    .map(|lst| {
                        lst.children(Local(entry))
                            .filter_map(|el| el.attr_local("r:id").map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            for (suffix, edge, list, entry) in [
                ("/slide", "slide", "sldIdLst", "sldId"),
                ("/slideMaster", "slideMaster", "sldMasterIdLst", "sldMasterId"),
            ] {
                let referenced = listed(list, entry);
                for rel in rels_of_type(&pres_rels, suffix) {
                    if !referenced.contains(&rel.id) {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            PRESENTATION,
                            format!("{PRESENTATION} 的 {edge} 关系 {} 未被 {list} 引用", rel.id),
                        ));
                    }
                }
            }
            // Slide ids key the sections and the docProps
            // counts; a duplicated id makes two pages one.
            if let Some(lst) = pres_root.find(Local("sldIdLst")) {
                let mut id_counts: BTreeMap<&str, usize> = BTreeMap::new();
                for el in lst.children(Local("sldId")) {
                    if let Some(id) = el.attr("id") {
                        *id_counts.entry(id).or_insert(0) += 1;
                    }
                }
                for (id, n) in &id_counts {
                    if *n > 1 {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            PRESENTATION,
                            format!("{PRESENTATION} 的 sldIdLst 中幻灯片 id {id} 重复出现 {n} 次"),
                        ));
                    }
                }
            }
            // Embedded fonts live with the fonts; the comment
            // authors part is a single fixed part name.
            for rel in rels_of_type(&pres_rels, "/font") {
                let target = resolve_target(PRESENTATION, &rel.target);
                if pkg.parts.contains_key(&target) && !target.starts_with("ppt/fonts/") {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        PRESENTATION,
                        format!("{PRESENTATION} 的 font 关系指向 {target}，不在 ppt/fonts/ 下"),
                    ));
                }
            }
            for rel in rels_of_type(&pres_rels, "/commentAuthors") {
                let target = resolve_target(PRESENTATION, &rel.target);
                if pkg.parts.contains_key(&target) && target != "ppt/commentAuthors.xml" {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        PRESENTATION,
                        format!("{PRESENTATION} 的 commentAuthors 关系指向 {target}，不是 ppt/commentAuthors.xml"),
                    ));
                }
            }
        }
    }

    for name in pkg.parts.keys() {
        let rels = rels_of(pkg, name);
        if name.starts_with("ppt/slides/") && name.ends_with(".xml") {
            check_unique_edge(
                issues, pkg, name, &rels, "/slideLayout", "slideLayout", "ppt/slideLayouts/", true,
            );
            // A slide's notes slide must live with the notes slides.
            for rel in rels_of_type(&rels, "/notesSlide") {
                let target = resolve_target(name, &rel.target);
                if pkg.parts.contains_key(&target) && !target.starts_with("ppt/notesSlides/") {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        name,
                        format!("{name} 的 notesSlide 关系指向 {target}，不在 ppt/notesSlides/ 下"),
                    ));
                }
            }
            // Media and embedded-object typing: an image
            // relationship landing on an XML part, or an OLE
            // object living outside the embeddings directory,
            // is wiring no reader can honour.
            for rel in rels_of_type(&rels, "/image") {
                let target = resolve_target(name, &rel.target);
                if pkg.parts.contains_key(&target) && target.ends_with(".xml") {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        name,
                        format!("{name} 的 image 关系指向了 XML part {target}"),
                    ));
                }
            }
            for rel in rels_of_type(&rels, "/oleObject") {
                let target = resolve_target(name, &rel.target);
                if pkg.parts.contains_key(&target) && !target.starts_with("ppt/embeddings/") {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        name,
                        format!("{name} 的 oleObject 关系指向 {target}，不在 ppt/embeddings/ 下"),
                    ));
                }
            }
            // The typed satellites: charts, tags, the four
            // diagram parts, comments and custom XML each
            // live in their own directory, and audio/video
            // media must not land on an XML part (the image
            // rule, extended to the moving kinds).
            for (suffix, edge, dir) in [
                ("/chart", "chart", "ppt/charts/"),
                ("/tags", "tags", "ppt/tags/"),
                ("/diagramData", "diagramData", "ppt/diagrams/"),
                ("/diagramLayout", "diagramLayout", "ppt/diagrams/"),
                ("/diagramQuickStyle", "diagramQuickStyle", "ppt/diagrams/"),
                ("/diagramColors", "diagramColors", "ppt/diagrams/"),
                ("/comments", "comments", "ppt/comments/"),
                ("/customXml", "customXml", "customXml/"),
            ] {
                for rel in rels_of_type(&rels, suffix) {
                    let target = resolve_target(name, &rel.target);
                    if pkg.parts.contains_key(&target) && !target.starts_with(dir) {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            name,
                            format!("{name} 的 {edge} 关系指向 {target}，不在 {dir} 下"),
                        ));
                    }
                }
            }
            for (suffix, edge) in [("/video", "video"), ("/audio", "audio"), ("/media", "media")] {
                for rel in rels_of_type(&rels, suffix) {
                    let target = resolve_target(name, &rel.target);
                    if pkg.parts.contains_key(&target) && target.ends_with(".xml") {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            name,
                            format!("{name} 的 {edge} 关系指向了 XML part {target}"),
                        ));
                    }
                }
            }
        } else if name.starts_with("ppt/charts/") && name.ends_with(".xml") {
            // A chart's own satellites: its style and color
            // style live beside it, its embedded workbook in
            // the embeddings directory.
            for (suffix, edge, dir) in [
                ("/chartStyle", "chartStyle", "ppt/charts/"),
                ("/chartColorStyle", "chartColorStyle", "ppt/charts/"),
                ("/package", "embeddedWorkbook", "ppt/embeddings/"),
            ] {
                for rel in rels_of_type(&rels, suffix) {
                    let target = resolve_target(name, &rel.target);
                    if pkg.parts.contains_key(&target) && !target.starts_with(dir) {
                        issues.push(IntegrityIssue::new(
                            "chain",
                            name,
                            format!("{name} 的 {edge} 关系指向 {target}，不在 {dir} 下"),
                        ));
                    }
                }
            }
        } else if name.starts_with("ppt/slideLayouts/") && name.ends_with(".xml") {
            check_unique_edge(
                issues, pkg, name, &rels, "/slideMaster", "slideMaster", "ppt/slideMasters/", true,
            );
        } else if name.starts_with("ppt/slideMasters/") && name.ends_with(".xml") {
            check_unique_edge(
                issues, pkg, name, &rels, "/theme", "theme", "ppt/theme/", true,
            );
            // The master's layout id list wiring (type,
            // directory, family, the back-reference to this
            // master, both directions) is the master-layout
            // family's beat — see check_master_layout.
        } else if name.starts_with("ppt/notesSlides/") && name.ends_with(".xml") {
            // A notes slide must be able to find its slide.
            check_unique_edge(
                issues, pkg, name, &rels, "/slide", "slide", "ppt/slides/", false,
            );
            for rel in rels_of_type(&rels, "/notesMaster") {
                let target = resolve_target(name, &rel.target);
                if pkg.parts.contains_key(&target) && !target.starts_with("ppt/notesMasters/") {
                    issues.push(IntegrityIssue::new(
                        "chain",
                        name,
                        format!("{name} 的 notesMaster 关系指向 {target}，不在 ppt/notesMasters/ 下"),
                    ));
                }
            }
        } else if (name.starts_with("ppt/notesMasters/")
            || name.starts_with("ppt/handoutMasters/"))
            && name.ends_with(".xml")
        {
            // The notes and handout masters wear a theme
            // exactly like a slide master does (the slide
            // master's theme edge above never looked at
            // these two).
            check_unique_edge(
                issues, pkg, name, &rels, "/theme", "theme", "ppt/theme/", true,
            );
        }
    }
}

/// A relationship target shaped like a URI (carries a scheme)
/// that is not marked External is not a package reference at
/// all — OPC internal targets are relative references, and
/// strict readers refuse the ambiguity.
fn check_external_targets(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for (name, bytes) in &pkg.parts {
        if !name.ends_with(".rels") {
            continue;
        }
        let text = String::from_utf8_lossy(bytes);
        for rel in parse_rels(&text) {
            if !rel.external && rel.target.contains("://") {
                issues.push(IntegrityIssue::new(
                    "external",
                    name,
                    format!(
                        "{name}: relationship {} -> URI-like target {} is not marked External",
                        rel.id, rel.target
                    ),
                ));
            }
        }
    }
}

/// The presentation tree's slide ids, shared by the docProps
/// and section families. `None` when the presentation part is
/// missing or unreadable — those families then have nothing to
/// measure against (other layers own that verdict).
fn presentation_slide_ids(pkg: &Package) -> Option<(El, Vec<String>)> {
    let text = pkg.get_text(PRESENTATION).ok()?;
    let root = parse_xml(&text, PRESENTATION).ok()?;
    let ids = root
        .find(Local("sldIdLst"))
        .map(|lst| {
            lst.children(Local("sldId"))
                .filter_map(|el| el.attr("id").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some((root, ids))
}

/// docProps/app.xml is a cache the authoring application
/// maintains; a deck whose cache contradicts the deck itself
/// (a two-slide export claiming sixteen slides and five
/// notes) is what strict readers send to repair. The Slides
/// and Notes counts and the slide-titles heading count must
/// equal the deck's real counts, and the TitlesOfParts vector
/// must agree with the HeadingPairs counts.
fn check_doc_props(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    let Some((_, sld_ids)) = presentation_slide_ids(pkg) else {
        return;
    };
    let slide_count = sld_ids.len();
    const APP_PROPS: &str = "docProps/app.xml";
    if !pkg.parts.contains_key(APP_PROPS) {
        return;
    }
    let root = match pkg
        .get_text(APP_PROPS)
        .ok()
        .and_then(|t| parse_xml(&t, APP_PROPS).ok())
    {
        None => {
            issues.push(IntegrityIssue::new(
                "docprops",
                APP_PROPS,
                "docProps/app.xml 不是可读的 XML".to_string(),
            ));
            return;
        }
        Some(root) => root,
    };
    if let Some(el) = root.child(Local("Slides")) {
        let v = el.text().trim().to_string();
        if v.parse::<usize>() != Ok(slide_count) {
            issues.push(IntegrityIssue::new(
                "docprops",
                APP_PROPS,
                format!("docProps/app.xml 的 Slides 计数为 {v}，与实际页数 {slide_count} 不一致"),
            ));
        }
    }
    if let Some(el) = root.child(Local("Notes")) {
        let v = el.text().trim().to_string();
        let notes_count = pkg
            .parts
            .keys()
            .filter(|k| k.starts_with("ppt/notesSlides/") && k.ends_with(".xml"))
            .count();
        if v.parse::<usize>() != Ok(notes_count) {
            issues.push(IntegrityIssue::new(
                "docprops",
                APP_PROPS,
                format!("docProps/app.xml 的 Notes 计数为 {v}，与实际备注页数 {notes_count} 不一致"),
            ));
        }
    }
    // HeadingPairs categories: (name, count) pairs.
    let mut pairs: Vec<(String, i64)> = Vec::new();
    let mut pairs_readable = true;
    if let Some(vec) = root
        .child(Local("HeadingPairs"))
        .and_then(|hp| hp.child(Local("vector")))
    {
        let variants: Vec<&El> = vec.children(Local("variant")).collect();
        for pair in variants.chunks(2) {
            if pair.len() == 2 {
                match pair[1].deep_text().trim().parse::<i64>() {
                    Ok(n) => pairs.push((pair[0].deep_text(), n)),
                    Err(_) => pairs_readable = false,
                }
            }
        }
    }
    let has_pairs = root.child(Local("HeadingPairs")).is_some();
    let titles_part = root.child(Local("TitlesOfParts"));
    if has_pairs && !pairs_readable {
        issues.push(IntegrityIssue::new(
            "docprops",
            APP_PROPS,
            "docProps/app.xml 的 HeadingPairs 计数不可读".to_string(),
        ));
    }
    if has_pairs && titles_part.is_none() {
        issues.push(IntegrityIssue::new(
            "docprops",
            APP_PROPS,
            "docProps/app.xml 有 HeadingPairs 却缺少 TitlesOfParts".to_string(),
        ));
    }
    if let (true, Some(tp)) = (has_pairs && pairs_readable, titles_part) {
        if let Some(seg) = pairs.iter().find(|(n, _)| {
            n == "幻灯片标题" || n.eq_ignore_ascii_case("Slide Titles")
        }) {
            if seg.1 != slide_count as i64 {
                issues.push(IntegrityIssue::new(
                    "docprops",
                    APP_PROPS,
                    format!(
                        "docProps/app.xml 的幻灯片标题段计数为 {}，与实际页数 {slide_count} 不一致",
                        seg.1
                    ),
                ));
            }
        }
        let sum: i64 = pairs.iter().map(|(_, n)| *n).sum();
        if let Some(vec) = tp.child(Local("vector")) {
            let actual = vec.children(Local("lpstr")).count() as i64;
            let size: Option<i64> = vec.attr("size").and_then(|s| s.parse().ok());
            if actual != sum || size.is_some_and(|s| s != actual) {
                issues.push(IntegrityIssue::new(
                    "docprops",
                    APP_PROPS,
                    format!(
                        "docProps/app.xml 的 TitlesOfParts 向量（size={}，实际 {actual} 条）与 HeadingPairs 计数总和 {sum} 不一致",
                        size.map(|s| s.to_string()).unwrap_or_else(|| "无".into())
                    ),
                ));
            }
        }
    }
}

/// A `p14:sectionLst`, when one exists, must partition the
/// deck: every id it names must be a slide of the deck, and
/// every slide must appear in exactly one section.
fn check_section_partition(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    let Some((pres_root, sld_ids)) = presentation_slide_ids(pkg) else {
        return;
    };
    let mut sectioned = false;
    let mut occurrences: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dangling: Vec<&str> = Vec::new();
    let id_set: BTreeSet<&str> = sld_ids.iter().map(|s| s.as_str()).collect();
    for ext_lst in pres_root.children(Local("extLst")) {
        for ext in ext_lst.children(Local("ext")) {
            for lst in ext.children(Local("sectionLst")) {
                sectioned = true;
                for sec in lst.children(Local("section")) {
                    if let Some(id_lst) = sec.children(Local("sldIdLst")).next() {
                        for el in id_lst.children(Local("sldId")) {
                            if let Some(id) = el.attr("id") {
                                if id_set.contains(id) {
                                    *occurrences.entry(id).or_insert(0) += 1;
                                } else if !dangling.contains(&id) {
                                    dangling.push(id);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !sectioned {
        return;
    }
    if !dangling.is_empty() {
        issues.push(IntegrityIssue::new(
            "sections",
            PRESENTATION,
            format!(
                "presentation.xml 的 sectionLst 引用了不存在的幻灯片 id：{}",
                dangling.join("、")
            ),
        ));
    }
    let bad: Vec<&str> = sld_ids
        .iter()
        .map(|s| s.as_str())
        .filter(|id| occurrences.get(id).copied().unwrap_or(0) != 1)
        .collect();
    if !bad.is_empty() {
        issues.push(IntegrityIssue::new(
            "sections",
            PRESENTATION,
            format!(
                "presentation.xml 的 sectionLst 中以下幻灯片的出现次数不是恰好 1 次：{}",
                bad.join("、")
            ),
        ));
    }
}

/// No bookkeeping list (`*IdLst`) may stand empty, in any
/// part: the list declares a master, and an empty declaration
/// is a missing master to a strict reader even though nothing
/// references it. Assembly's pruning once emptied the base
/// deck's `handoutMasterIdLst` that way and shipped the shell;
/// the assembly exits now drop emptied lists, and this family
/// is the net at the export boundary for every other route.
/// The two lists a finished deck must always hold —
/// `sldIdLst` and `sldMasterIdLst` — are excluded: an empty
/// one of those is a different defect, not a phantom
/// declaration, and this check must not paper over it.
fn check_empty_id_lists(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for name in pkg.parts.keys() {
        if !name.ends_with(".xml") || name == CONTENT_TYPES {
            continue;
        }
        let Ok(text) = pkg.get_text(name) else {
            continue;
        };
        let Ok(root) = parse_xml(&text, name) else {
            continue;
        };
        let mut empty: Vec<String> = Vec::new();
        collect_empty_id_lists(&root, &mut empty);
        for list in empty {
            issues.push(IntegrityIssue::new(
                "empty-list",
                name,
                format!(
                    "{name} 的 {list} 是空元素：列表已声明却没有任何条目，严格阅读器会判定其声明的母版缺失并要求修复"
                ),
            ));
        }
    }
}

/// Within one .rels, an id names ONE relationship. The
/// structural families only prove that referenced ids are
/// *defined*; a table that defines the same id twice passes
/// them while readers disagree about which relationship the
/// id means — the parser here reads first-wins, a checker
/// built on a collect() would have read last-wins, and
/// neither is the file the author wrote. Existence is not
/// identity; the export gate reports the duplication itself.
fn check_relationship_id_uniqueness(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for (name, bytes) in &pkg.parts {
        if !name.ends_with(".rels") {
            continue;
        }
        let text = String::from_utf8_lossy(bytes);
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for rel in parse_rels(&text) {
            *counts.entry(rel.id).or_insert(0) += 1;
        }
        for (id, n) in &counts {
            if *n > 1 {
                issues.push(IntegrityIssue::new(
                    "relationships",
                    name,
                    format!("{name} 中关系 id {id} 重复出现 {n} 次"),
                ));
            }
        }
    }
}

/// Dead weight, in both directions. A .rels whose described
/// part no longer exists (a part deletion that left its
/// relationship table behind) is worse than noise: the
/// target family earnestly validates the orphan table's
/// targets, lending a broken package a false green. And a
/// part no relationship reaches — a slide no presentation
/// lists, a layout no slide or master uses, a notes slide
/// left behind by a deleted page — is residue a strict
/// reader may trip over and every reader pays to carry.
///
/// Exempt from the reachability half, by design: media
/// parts (an unreferenced media part is not a load defect
/// and a hard gate would misfire on legitimate exports —
/// the standing decision), theme parts (a shared resource
/// like media: split–remerge deduplicates masters and
/// legitimately leaves a dropped master's theme behind —
/// merge_split_remerge_roundtrip is the calibration — and
/// every surviving master's theme edge is still verified
/// by the chain and theme-family families), docProps
/// (carried by convention, no relationship ever points at
/// them), the .rels parts themselves (anchored-ness above
/// is their verdict), and the qimu manifest (embedded by
/// convention, like docProps).
fn check_reachability(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for name in pkg.parts.keys() {
        if !name.ends_with(".rels") {
            continue;
        }
        let described = described_part(name);
        if !described.is_empty() && !pkg.parts.contains_key(&described) {
            issues.push(IntegrityIssue::new(
                "reachability",
                name,
                format!("{name} 描述的 part {described} 不存在"),
            ));
        }
    }

    let mut reachable: BTreeSet<String> = BTreeSet::new();
    let mut frontier: Vec<String> = Vec::new();
    let root_rels = pkg
        .parts
        .get("_rels/.rels")
        .map(|bytes| parse_rels(&String::from_utf8_lossy(bytes)))
        .unwrap_or_default();
    for rel in &root_rels {
        if !rel.external {
            frontier.push(resolve_target("", &rel.target));
        }
    }
    if pkg.parts.contains_key(PRESENTATION) {
        frontier.push(PRESENTATION.to_string());
    }
    while let Some(part) = frontier.pop() {
        if !pkg.parts.contains_key(&part) || !reachable.insert(part.clone()) {
            continue;
        }
        for rel in rels_of(pkg, &part) {
            if !rel.external {
                frontier.push(resolve_target(&part, &rel.target));
            }
        }
    }
    for name in pkg.parts.keys() {
        if reachable.contains(name)
            || name == CONTENT_TYPES
            || name.ends_with(".rels")
            || name.starts_with("ppt/media/")
            || name.starts_with("ppt/theme/")
            || name.starts_with("docProps/")
            || name == "qimu/manifest.json"
        {
            continue;
        }
        issues.push(IntegrityIssue::new(
            "reachability",
            name,
            format!("part {name} 没有任何关系指向它（孤立部件）"),
        ));
    }
}

/// The slide master's layout list, wired in both directions.
/// The spine families prove a *layout* can find its master;
/// nothing proved the master's own bookkeeping — the
/// `sldLayoutIdLst` a reader's layout picker actually walks —
/// names layouts that are this master's to offer. The chain
/// family used to check only that the list's relationships
/// were typed `slideLayout`. This family checks the whole
/// edge, per master:
///
/// * each listed id is defined (the references family's
///   verdict when it is not) and rides a `slideLayout`
///   relationship;
/// * no id is listed twice;
/// * the target lives under `ppt/slideLayouts/` and belongs
///   to the master's own assembly family (the `q{i}_` prefix
///   discipline of the theme-family checks);
/// * the layout's own slideMaster edge points back at *this*
///   master — with two masters in one family, master A
///   listing master B's layout passes every existence,
///   directory and family check while a reader switching
///   layouts under A is handed B's skin;
/// * every `slideLayout` relationship the master carries is
///   named by the list (the reverse direction, mirroring the
///   presentation's slide wiring).
///
/// Target existence is the relationships family's verdict;
/// a missing target is not reported twice. The notes and
/// handout masters carry no layout list and are not judged
/// here.
fn check_master_layout(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    // Numeric IDs are presentation-wide. Checking r:id within each .rels
    // alone misses collisions between a new master and an existing layout.
    let mut ids = BTreeMap::new();
    let mut record = |el: &El, part: &str, issues: &mut Vec<IntegrityIssue>| {
        let Some(id) = el.attr("id").and_then(|s| s.parse::<u32>().ok()) else { return };
        let slot = format!("{part} ({})", el.attr_local("r:id").unwrap_or("?"));
        if let Some(previous) = ids.insert(id, slot.clone()) {
            issues.push(IntegrityIssue::new(
                "master-layout",
                part,
                format!("母版与版式编号 {id} 重复：{previous} 和 {slot}"),
            ));
        }
    };
    if let Ok(root) = pkg.get_text(PRESENTATION).and_then(|s| parse_xml(&s, PRESENTATION)) {
        if let Some(list) = root.find(Local("sldMasterIdLst")) {
            for el in list.children(Local("sldMasterId")) {
                record(el, PRESENTATION, issues);
            }
        }
    }
    for name in pkg.parts.keys() {
        if !(name.starts_with("ppt/slideMasters/") && name.ends_with(".xml")) {
            continue;
        }
        let rels = rels_of(pkg, name);
        // First occurrence wins — craft-opc's reading of a
        // duplicated id, as at the presentation.
        let mut by_id: BTreeMap<&str, &Rel> = BTreeMap::new();
        for r in &rels {
            by_id.entry(r.id.as_str()).or_insert(r);
        }
        let mut listed: Vec<String> = Vec::new();
        if let Ok(text) = pkg.get_text(name) {
            if let Ok(root) = parse_xml(&text, name) {
                if let Some(lst) = root.find(Local("sldLayoutIdLst")) {
                    for el in lst.children(Local("sldLayoutId")) {
                        record(el, name, issues);
                        if let Some(rid) = el.attr_local("r:id") {
                            listed.push(rid.to_string());
                        }
                    }
                }
            }
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for rid in &listed {
            *counts.entry(rid.as_str()).or_insert(0) += 1;
        }
        for (rid, n) in &counts {
            if *n > 1 {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!("{name} 的 sldLayoutIdLst 中关系 id {rid} 重复出现 {n} 次"),
                ));
            }
        }
        let listed_set: BTreeSet<&str> = listed.iter().map(|s| s.as_str()).collect();
        for rid in &listed_set {
            let Some(rel) = by_id.get(rid) else {
                continue; // undefined id: the references family's verdict
            };
            if !rel.ty.ends_with("/slideLayout") {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!(
                        "{name} 的 sldLayoutId 引用的关系 {rid} 类型不是 slideLayout（实际 {}）",
                        rel.ty
                    ),
                ));
                continue;
            }
            let target = resolve_target(name, &rel.target);
            if !pkg.parts.contains_key(&target) {
                continue; // missing target: the relationships family's verdict
            }
            if !target.starts_with("ppt/slideLayouts/") {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!(
                        "{name} 的 sldLayoutId 引用的 slideLayout 关系 {rid} 指向 {target}，不在 ppt/slideLayouts/ 下"
                    ),
                ));
                continue;
            }
            if family_of(name) != family_of(&target) {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!(
                        "{name} 的 slideLayout 关系指向 {target}，两者不属于同一拼装片段家族（母版/版式串线）"
                    ),
                ));
                continue;
            }
            // The layout's own master edge must name this
            // master. A layout with no master edge at all is
            // the chain family's count verdict, not a second
            // report here.
            let layout_rels = rels_of(pkg, &target);
            let masters: Vec<String> = rels_of_type(&layout_rels, "/slideMaster")
                .iter()
                .map(|r| resolve_target(&target, &r.target))
                .collect();
            if !masters.is_empty() && !masters.iter().any(|m| m == name) {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!(
                        "{name} 的 sldLayoutIdLst 列出的版式 {target} 的 slideMaster 关系指向 {}，不是列出它的母版 {name}",
                        masters.join("、")
                    ),
                ));
            }
        }
        for rel in rels_of_type(&rels, "/slideLayout") {
            if !listed_set.contains(rel.id.as_str()) {
                issues.push(IntegrityIssue::new(
                    "master-layout",
                    name,
                    format!("{name} 的 slideLayout 关系 {} 未被 sldLayoutIdLst 引用", rel.id),
                ));
            }
        }
    }
}

/// Every relationship node, accounted for in the raw XML.
/// The relationship parser is deliberately tolerant — it is
/// the shared read path of import and rendering, and other
/// tools' decks lean on that tolerance: a node missing its
/// `Id` or `Target` is silently skipped, a missing `Type`
/// reads as an empty string, an unrecognised `TargetMode`
/// quietly means "internal". That silence is correct at the
/// reader; at the export boundary it means a malformed node
/// is judged by every downstream family as if it did not
/// exist. This family reads the .rels originals directly
/// (the parser is not touched) and names each defect on its
/// node: `Id` / `Type` / `Target` missing or empty, a
/// `TargetMode` that is neither `External` nor `Internal`,
/// an `Id` that is not a valid XML identifier (the format
/// defines the id as one; readers key maps on it).
fn check_rels_nodes(pkg: &Package, issues: &mut Vec<IntegrityIssue>) {
    for (name, bytes) in &pkg.parts {
        if !name.ends_with(".rels") {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes.clone()) else {
            continue; // unreadable bytes: the xml family's verdict
        };
        let Ok(root) = parse_xml(&text, name) else {
            continue; // unparseable: the xml family's verdict
        };
        let nodes = root
            .elements()
            .filter(|el| el.is(Local("Relationship")))
            .enumerate();
        for (idx, el) in nodes {
            let at = format!("{name} 的第 {} 个 Relationship 节点", idx + 1);
            match el.attr("Id") {
                None => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 缺少 Id 属性（宽容解析会静默跳过该节点）"),
                )),
                Some("") => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 的 Id 属性为空"),
                )),
                Some(id) if !valid_rel_id(id) => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 的 Id「{id}」不是合法的 XML 标识符"),
                )),
                _ => {}
            }
            match el.attr("Type") {
                None => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 缺少 Type 属性"),
                )),
                Some("") => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 的 Type 属性为空"),
                )),
                _ => {}
            }
            match el.attr("Target") {
                None => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 缺少 Target 属性（宽容解析会静默跳过该节点）"),
                )),
                Some("") => issues.push(IntegrityIssue::new(
                    "rels-nodes",
                    name,
                    format!("{at} 的 Target 属性为空"),
                )),
                _ => {}
            }
            if let Some(mode) = el.attr("TargetMode") {
                if mode != "External" && mode != "Internal" {
                    issues.push(IntegrityIssue::new(
                        "rels-nodes",
                        name,
                        format!("{at} 的 TargetMode「{mode}」不是合法值（External / Internal）"),
                    ));
                }
            }
        }
    }
}

/// A relationship id is an XML ID: a letter or underscore,
/// then letters, digits, `_`, `-` or `.` (the NCName shape).
/// Anything else — a leading digit, a space, a colon — is a
/// value readers are not required to honour as an identifier.
fn valid_rel_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Qualified names of `*IdLst` elements in the tree that hold
/// no element child — the export-gate counterpart of
/// `drop_empty_id_lists`, with the same exclusions.
fn collect_empty_id_lists(el: &El, out: &mut Vec<String>) {
    for child in el.elements() {
        let local = local_name(&child.name);
        if local.ends_with("IdLst")
            && local != "sldIdLst"
            && local != "sldMasterIdLst"
            && child.elements().next().is_none()
        {
            out.push(child.name.clone());
        }
        collect_empty_id_lists(child, out);
    }
}
