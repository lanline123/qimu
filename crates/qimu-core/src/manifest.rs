//! The manifest embedded in every managed PPTX: deck ID, the
//! source index triple (module-index id / branch / commit — the
//! anchor the canonical export was assembled from), and one
//! binding per index entry naming the module, the resolved
//! version and the per-page fingerprints of the pages that entry
//! contributed, in deck order. It is carried in a `qimu_manifest`
//! custom document property (JSON inside docProps/custom.xml),
//! mirrored into a plain part `qimu/manifest.json`, plus a minimal
//! `qimu:<deck_id>` token in docProps/core.xml keywords — three
//! carriers so the identity survives third-party editors'
//! open→save round trips (editors that strip custom properties
//! and unknown parts still preserve core properties; with just
//! the deck ID, the full manifest is recovered from the local
//! library's export ledger).
//!
//! The family was retired with the old bindings model (line XO)
//! and is rebuilt on the canonical model (line ZD): the export
//! assembly tails embed the manifest again (`embed_manifest`),
//! and the check/apply doors are local — `diff_bindings` compares
//! a file's bindings against the bindings the source index's
//! current head resolves to (missing / changed / extra), and
//! `apply_manifest_update` syncs the file in place, touching
//! only the ranges the diff names. The read side —
//! `read_manifest` / `read_deck_id` — also serves the local
//! `deck info` tool.

use crate::pptx::Package;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRef {
    pub index_id: String,
    pub branch: String,
    pub commit_id: String,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Binding {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub version_semver: String,
    /// Per-page fingerprints of the pages this binding contributed to the
    /// deck, in deck order (a subset for excerpted bindings).
    pub page_fps: Vec<String>,
}

fn default_image_quality() -> String {
    "original".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub deck_id: String,
    /// personal | public (personal-binding resolution used at export).
    pub kind: String,
    pub source: Option<SourceRef>,
    pub exported_ms: i64,
    /// Image quality tier applied to THIS exported file:
    /// "original" | "150" | "220" (user ruling 2026-12-20: the
    /// 96 PPI and custom-PPI tiers are retired). Manifests written
    /// before this field existed read back as "original".
    #[serde(default = "default_image_quality")]
    pub image_quality: String,
    /// Per-page fingerprints of the pages as they actually stand
    /// in the exported package, in deck order, flat across
    /// bindings (binding page counts give the ranges). Quality
    /// replacement changes media bytes, so these differ from the
    /// bindings' source `page_fps` on compressed pages: the
    /// bindings keep describing the source resolution (so
    /// `diff_bindings` against the current resolution stays
    /// zero after a 150/220 export), while this list describes
    /// the file itself (so the local-modification check in
    /// `apply_manifest_update` does not mistake our own
    /// compression for a user edit). Empty on old manifests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exported_page_fps: Vec<String>,
    pub bindings: Vec<Binding>,
}

/// Recompute `manifest.exported_page_fps` from the package as it
/// stands NOW. Every export leg must call this AFTER image-quality
/// replacement (and after notes/personalization) and BEFORE
/// embedding the manifest, so the embedded fingerprints describe
/// the delivered file, not the source pages. Fails loudly when
/// the package's slide count does not match the bindings' total
/// page count — a manifest that cannot describe its file must
/// not ship silently.
pub fn refresh_exported_page_fps(pkg: &Package, manifest: &mut Manifest) -> Result<(), String> {
    let fps: Vec<String> = crate::pptx::slides(pkg)?
        .iter()
        .map(|slide| slide.fingerprint.clone())
        .collect();
    let bound: usize = manifest.bindings.iter().map(|b| b.page_fps.len()).sum();
    if fps.len() != bound {
        return Err(format!(
            "导出清单页数与文件不一致（清单 {bound} 页，文件 {} 页），已拦截导出",
            fps.len()
        ));
    }
    manifest.exported_page_fps = fps;
    Ok(())
}

/// The flat fingerprint list the file itself should carry: the
/// exported list when it is present and length-consistent with
/// the bindings, otherwise the bindings' source fingerprints
/// (old manifests, original-quality exports).
fn expected_file_fps(manifest: &Manifest) -> Vec<String> {
    let bound: usize = manifest.bindings.iter().map(|b| b.page_fps.len()).sum();
    if manifest.exported_page_fps.len() == bound && bound > 0 {
        manifest.exported_page_fps.clone()
    } else {
        manifest
            .bindings
            .iter()
            .flat_map(|b| b.page_fps.iter().cloned())
            .collect()
    }
}

const CUSTOM_PART: &str = "docProps/custom.xml";
const MIRROR_PART: &str = "qimu/manifest.json";
const CORE_PART: &str = "docProps/core.xml";
const FMTID: &str = "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}";

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The deck ID from any surviving carrier: full manifest first, then the
/// core-keywords token.
pub fn read_deck_id(deck: &[u8]) -> Option<String> {
    if let Some(m) = read_manifest(deck) {
        return Some(m.deck_id);
    }
    let pkg = Package::load(deck).ok()?;
    let core = pkg.get_text(CORE_PART).ok()?;
    // Editors may normalize the token (LibreOffice turns "qimu:deck_x"
    // into "qimu deck_x" — the colon becomes a keyword separator), so
    // accept any light separator run before the deck_ id. Scan every
    // "qimu" occurrence in case `<dc:creator>qimu</dc:creator>` sits
    // before `<cp:keywords>`.
    let mut search = core.as_str();
    while let Some(pos) = search.find("qimu") {
        let rest = &search[pos + "qimu".len()..];
        let trimmed = rest.trim_start_matches(|c| c == ':' || c == ' ' || c == ';' || c == ',');
        let id: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.starts_with("deck_") {
            return Some(id);
        }
        search = rest;
    }
    None
}

pub fn read_manifest(deck: &[u8]) -> Option<Manifest> {
    let pkg = Package::load(deck).ok()?;
    package_manifest(&pkg)
}

fn package_manifest(pkg: &Package) -> Option<Manifest> {
    // primary: custom property
    if let Ok(custom) = pkg.get_text(CUSTOM_PART) {
        if let Some(mpos) = custom.find("name=\"qimu_manifest\"") {
            let after = &custom[mpos..];
            if let Some(s) = after.find("<vt:lpwstr>") {
                let val_start = s + "<vt:lpwstr>".len();
                if let Some(e) = after[val_start..].find("</vt:lpwstr>") {
                    let raw = &after[val_start..val_start + e];
                    if let Ok(m) = serde_json::from_str::<Manifest>(&xml_unescape(raw)) {
                        return Some(m);
                    }
                }
            }
        }
    }
    // fallback: mirror part
    if let Ok(bytes) = pkg.get(MIRROR_PART) {
        if let Ok(m) = serde_json::from_slice::<Manifest>(bytes) {
            return Some(m);
        }
    }
    None
}

/// Apply a delivery-only rewrite without treating a user's existing edits
/// as pristine. Only an exact match to the previous delivered fingerprint
/// is eligible for replacement. Unmanaged pages can be interleaved.
pub fn transform_delivery(
    pkg: &mut Package,
    transform: impl FnOnce(&mut Package) -> usize,
) -> Result<usize, String> {
    let Some(mut manifest) = package_manifest(pkg) else {
        return Ok(transform(pkg));
    };
    let before = crate::pptx::slides(pkg)?;
    let changed = transform(pkg);
    if changed == 0 {
        return Ok(0);
    }
    let after = crate::pptx::slides(pkg)?;
    if before.len() != after.len() || before.iter().zip(&after).any(|(a,b)| a.part != b.part) {
        return Err("优化导出时页面数量或顺序发生变化".into());
    }
    let replacements: std::collections::BTreeMap<_, _> = before.iter().zip(&after)
        .map(|(a, b)| (&a.fingerprint, &b.fingerprint))
        .collect();
    let mut expected = expected_file_fps(&manifest);
    for fingerprint in &mut expected {
        if let Some(updated) = replacements.get(fingerprint) {
            fingerprint.clone_from(updated);
        }
    }
    manifest.exported_page_fps = expected;
    embed_manifest_into_package(pkg, &manifest)?;
    Ok(changed)
}

/// Write the manifest into a deck's three carriers (custom
/// property, mirror part, core-keywords token), replacing any
/// previous copy. The exact inverse of `read_manifest`.
pub fn embed_manifest(deck: &[u8], manifest: &Manifest) -> Result<Vec<u8>, String> {
    let mut pkg = Package::load(deck)?;
    embed_manifest_into_package(&mut pkg, manifest)?;
    pkg.to_delivery_bytes()
}

/// Embed the manifest into a deck already in memory. The regular export and
/// the dry-run size estimate reuse the same package without a ZIP round-trip.
pub fn embed_manifest_into_package(pkg: &mut Package, manifest: &Manifest) -> Result<(), String> {
    let json = serde_json::to_string(manifest).map_err(|e| e.to_string())?;

    // 1) custom document property
    let prop = format!(
        "<property fmtid=\"{FMTID}\" pid=\"100\" name=\"qimu_manifest\"><vt:lpwstr>{}</vt:lpwstr></property>",
        xml_escape(&json)
    );
    let existing = pkg.get_text(CUSTOM_PART).unwrap_or_default();
    let mut custom = if existing.contains("<Properties") {
        remove_property(&existing, "qimu_manifest")
    } else {
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/custom-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"></Properties>".to_string()
    };
    if let Some(pos) = custom.rfind("</Properties>") {
        custom.insert_str(pos, &prop);
    }
    pkg.parts
        .insert(CUSTOM_PART.to_string(), custom.into_bytes());

    // 2) mirror part
    pkg.parts
        .insert(MIRROR_PART.to_string(), json.clone().into_bytes());

    // 2b) deck-id token in the standard core keywords (survives editors
    // that strip custom properties and unknown parts)
    upsert_keywords_token(pkg, &format!("qimu:{}", manifest.deck_id));

    // 3) content types overrides for all three parts embed touches.
    // core.xml is in the list because upsert_keywords_token CREATES
    // it when the deck has none — a part created here without an
    // Override is a part with no content-type coverage, the same
    // defect class as an uncovered media part.
    let ct_name = "[Content_Types].xml";
    let mut ct = pkg.get_text(ct_name)?;
    for (part, ctype) in [
        (
            "/docProps/custom.xml",
            "application/vnd.openxmlformats-officedocument.custom-properties+xml",
        ),
        ("/qimu/manifest.json", "application/json"),
        (
            "/docProps/core.xml",
            "application/vnd.openxmlformats-package.core-properties+xml",
        ),
    ] {
        if !ct.contains(&format!("PartName=\"{part}\"")) {
            let ov = format!("<Override PartName=\"{part}\" ContentType=\"{ctype}\"/>");
            if let Some(pos) = ct.rfind("</Types>") {
                ct.insert_str(pos, &ov);
            }
        }
    }
    pkg.parts.insert(ct_name.to_string(), ct.into_bytes());

    // 4) package relationship to custom.xml (needed by strict readers)
    let rels_name = "_rels/.rels";
    let mut rels = pkg.get_text(rels_name).unwrap_or_default();
    if !rels.contains("docProps/custom.xml") {
        let mut n = 1;
        while rels.contains(&format!("Id=\"rId{n}\"")) {
            n += 1;
        }
        let rel = format!(
            "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/metadata/custom-properties\" Target=\"docProps/custom.xml\"/>"
        );
        if let Some(pos) = rels.rfind("</Relationships>") {
            rels.insert_str(pos, &rel);
            pkg.parts.insert(rels_name.to_string(), rels.into_bytes());
        }
    }

    Ok(())
}

/// Add/replace the `qimu:<deck_id>` token inside docProps/core.xml's
/// standard <cp:keywords>, preserving any user keywords.
fn upsert_keywords_token(pkg: &mut Package, token: &str) {
    let core = pkg.get_text(CORE_PART).unwrap_or_default();
    if !core.contains("<cp:coreProperties") {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><cp:keywords>{token}</cp:keywords></cp:coreProperties>"
        );
        pkg.parts.insert(CORE_PART.to_string(), xml.into_bytes());
        return;
    }
    let mut tokens: Vec<String> = Vec::new();
    if let Some(s) = core.find("<cp:keywords>") {
        let vs = s + "<cp:keywords>".len();
        if let Some(e) = core[vs..].find("</cp:keywords>") {
            tokens = core[vs..vs + e]
                .split_whitespace()
                .map(|t| t.to_string())
                .collect();
        }
    }
    tokens.retain(|t| !t.starts_with("qimu:"));
    tokens.push(token.to_string());
    let joined = tokens.join(" ");
    let new_core = if let Some(s) = core.find("<cp:keywords>") {
        let vs = s + "<cp:keywords>".len();
        let e = core[vs..]
            .find("</cp:keywords>")
            .map(|x| vs + x)
            .unwrap_or(vs);
        let mut out = core.clone();
        out.replace_range(vs..e, &joined);
        out
    } else if core.contains("<cp:keywords/>") {
        core.replacen(
            "<cp:keywords/>",
            &format!("<cp:keywords>{joined}</cp:keywords>"),
            1,
        )
    } else if let Some(pos) = core.rfind("</cp:coreProperties>") {
        let mut out = core.clone();
        out.insert_str(pos, &format!("<cp:keywords>{joined}</cp:keywords>"));
        out
    } else {
        core
    };
    pkg.parts
        .insert(CORE_PART.to_string(), new_core.into_bytes());
}

fn remove_property(xml: &str, name: &str) -> String {
    let marker = format!("name=\"{name}\"");
    if let Some(mpos) = xml.find(&marker) {
        if let Some(start) = xml[..mpos].rfind("<property") {
            if let Some(endrel) = xml[mpos..].find("</property>") {
                let end = mpos + endrel + "</property>".len();
                let mut out = xml.to_string();
                out.replace_range(start..end, "");
                return out;
            }
        }
    }
    xml.to_string()
}

// ---------------- check: manifest vs current resolution ----------------

/// One binding-level difference between a managed file's manifest
/// and the bindings its source index resolves to now. Kinds are
/// named from the file's point of view: `Missing` — the current
/// resolution has an entry the file does not; `Changed` — both
/// have the entry but the resolved version, its page fingerprints
/// or the entry's relative order moved; `Extra` — the file has an
/// entry the current resolution no longer has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingDiffKind {
    Missing,
    Changed,
    Extra,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingDiff {
    pub kind: BindingDiffKind,
    /// Module identity (the canonical binding's two id slots carry
    /// the module id; legacy bindings carry unit/rendition ids).
    pub unit_id: String,
    pub rendition_id: String,
    /// Index into the file's binding list (`None` for Missing).
    pub old_index: Option<usize>,
    /// Index into the current binding list (`None` for Extra).
    pub new_index: Option<usize>,
    pub from_version_id: Option<String>,
    pub from_version_semver: Option<String>,
    pub to_version_id: Option<String>,
    pub to_version_semver: Option<String>,
    pub page_count_from: usize,
    pub page_count_to: usize,
    /// Positions inside the binding whose page fingerprint changed;
    /// only computed when both sides have the same page count.
    pub changed_pages: Vec<usize>,
    /// The binding kept its content but its relative order among
    /// the surviving bindings moved.
    pub order_changed: bool,
}

/// Pair old and new bindings by identity — (unit_id, rendition_id),
/// occurrences matched in order of appearance (an index may carry
/// the same module more than once). Returns (pairs, missing new
/// indices, extra old indices); pairs are in old order.
fn pair_bindings(
    old: &[Binding],
    new: &[Binding],
) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let mut used_new = vec![false; new.len()];
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut extra: Vec<usize> = Vec::new();
    for (oi, ob) in old.iter().enumerate() {
        let mut found = None;
        for (ni, nb) in new.iter().enumerate() {
            if !used_new[ni] && nb.unit_id == ob.unit_id && nb.rendition_id == ob.rendition_id {
                found = Some(ni);
                break;
            }
        }
        match found {
            Some(ni) => {
                used_new[ni] = true;
                pairs.push((oi, ni));
            }
            None => extra.push(oi),
        }
    }
    let missing: Vec<usize> = (0..new.len()).filter(|i| !used_new[*i]).collect();
    (pairs, missing, extra)
}

/// Compare a file's bindings (`old`) against the current
/// resolution (`new`). Changed entries come in new order, then
/// missing in new order, then extra in old order.
pub fn diff_bindings(old: &[Binding], new: &[Binding]) -> Vec<BindingDiff> {
    let (pairs, missing, extra) = pair_bindings(old, new);
    // A pair's order moved iff some other pair inverts against it.
    let order_moved = |p: &(usize, usize)| {
        pairs.iter().any(|q| {
            q != p
                && ((p.0 as i64 - q.0 as i64) * (p.1 as i64 - q.1 as i64)) < 0
        })
    };
    let mut out: Vec<BindingDiff> = Vec::new();
    let mut changed: Vec<BindingDiff> = Vec::new();
    for &(oi, ni) in &pairs {
        let (ob, nb) = (&old[oi], &new[ni]);
        let moved = order_moved(&(oi, ni));
        if ob.version_id == nb.version_id && ob.page_fps == nb.page_fps && !moved {
            continue;
        }
        let changed_pages = if ob.page_fps.len() == nb.page_fps.len() {
            ob.page_fps
                .iter()
                .zip(nb.page_fps.iter())
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        changed.push(BindingDiff {
            kind: BindingDiffKind::Changed,
            unit_id: nb.unit_id.clone(),
            rendition_id: nb.rendition_id.clone(),
            old_index: Some(oi),
            new_index: Some(ni),
            from_version_id: Some(ob.version_id.clone()),
            from_version_semver: Some(ob.version_semver.clone()),
            to_version_id: Some(nb.version_id.clone()),
            to_version_semver: Some(nb.version_semver.clone()),
            page_count_from: ob.page_fps.len(),
            page_count_to: nb.page_fps.len(),
            changed_pages,
            order_changed: moved,
        });
    }
    changed.sort_by_key(|d| d.new_index.unwrap_or(usize::MAX));
    out.extend(changed);
    for ni in missing {
        let nb = &new[ni];
        out.push(BindingDiff {
            kind: BindingDiffKind::Missing,
            unit_id: nb.unit_id.clone(),
            rendition_id: nb.rendition_id.clone(),
            old_index: None,
            new_index: Some(ni),
            from_version_id: None,
            from_version_semver: None,
            to_version_id: Some(nb.version_id.clone()),
            to_version_semver: Some(nb.version_semver.clone()),
            page_count_from: 0,
            page_count_to: nb.page_fps.len(),
            changed_pages: Vec::new(),
            order_changed: false,
        });
    }
    for oi in extra {
        let ob = &old[oi];
        out.push(BindingDiff {
            kind: BindingDiffKind::Extra,
            unit_id: ob.unit_id.clone(),
            rendition_id: ob.rendition_id.clone(),
            old_index: Some(oi),
            new_index: None,
            from_version_id: Some(ob.version_id.clone()),
            from_version_semver: Some(ob.version_semver.clone()),
            to_version_id: None,
            to_version_semver: None,
            page_count_from: ob.page_fps.len(),
            page_count_to: 0,
            changed_pages: Vec::new(),
            order_changed: false,
        });
    }
    out
}

// ---------------- apply: in-place incremental sync ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedChange {
    pub unit_id: String,
    pub rendition_id: String,
    pub from_version_semver: String,
    pub to_version_semver: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyConflict {
    pub unit_id: String,
    pub rendition_id: String,
    pub reason: String,
}

/// The outcome of `apply_manifest_update`: what was replaced,
/// inserted and removed, what was kept because the local file no
/// longer matches its manifest there (conflicts), and the
/// manifest the resulting file now carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyReport {
    pub updated: Vec<AppliedChange>,
    pub inserted: Vec<AppliedChange>,
    pub removed: Vec<AppliedChange>,
    pub conflicts: Vec<ApplyConflict>,
    pub manifest: Manifest,
}

/// Sync a managed deck to the current resolution in place.
/// `new_pages` holds the current page packages grouped per
/// binding, aligned with `new.bindings` (the shape
/// `Store::canon_export_material` produces, regrouped by each
/// binding's page count). Only the ranges the diff names are
/// touched: unchanged bindings keep the file's own page packages
/// byte-for-byte, unmanaged slides (inserted locally, owned by no
/// binding) are preserved, and a range whose fingerprints no
/// longer match the file's manifest is treated as locally
/// modified — kept as-is and reported as a conflict instead of
/// being overwritten. The returned bytes carry the updated
/// manifest; the deck's identity (deck_id, kind, source) is the
/// file's own.
pub fn apply_manifest_update(
    deck: &[u8],
    old: &Manifest,
    new: &Manifest,
    new_pages: &[Vec<Package>],
) -> Result<(Vec<u8>, ApplyReport), String> {
    if new_pages.len() != new.bindings.len() {
        return Err(format!(
            "新物料与新清单条目数不一致（{} 组页物料 vs {} 条绑定）",
            new_pages.len(),
            new.bindings.len()
        ));
    }
    let pkg = Package::load(deck)?;
    let cur_slides = crate::pptx::slides(&pkg)?;
    let singles = crate::pptx::split(&pkg)?;
    let cur_fps: Vec<String> = cur_slides.iter().map(|s| s.fingerprint.clone()).collect();

    // Parse the deck into one segment per old binding: the free
    // (unmanaged) slides preceding its range, plus the range
    // itself and whether the range still matches the manifest.
    struct Seg {
        free: Vec<Package>,
        range: Vec<Package>,
        intact: bool,
    }
    // The file's own pages are compared against the EXPORTED
    // fingerprints when the manifest carries them: a 150/220
    // export's compressed pages are intact, not locally
    // modified, even though they differ from the source
    // bindings' fingerprints.
    let expected_fps = expected_file_fps(old);
    let mut segs: Vec<Seg> = Vec::with_capacity(old.bindings.len());
    let mut pos = 0usize;
    let mut bound_offset = 0usize;
    for b in &old.bindings {
        let n = b.page_fps.len();
        let want = &expected_fps[bound_offset..bound_offset + n];
        bound_offset += n;
        let mut free: Vec<Package> = Vec::new();
        let mut start = pos;
        if n > 0 && pos < cur_fps.len() && cur_fps[pos] != want[0] {
            // Skip unmanaged slides inserted before this binding:
            // scan forward for the binding's first page.
            let mut scan = pos;
            while scan < cur_fps.len() && cur_fps[scan] != want[0] {
                scan += 1;
            }
            if scan < cur_fps.len() {
                free = singles[pos..scan].to_vec();
                start = scan;
            }
        }
        let end = (start + n).min(singles.len());
        let range: Vec<Package> = if start <= end {
            singles[start..end].to_vec()
        } else {
            Vec::new()
        };
        let intact = range.len() == n
            && (0..n).all(|k| {
                cur_fps.get(start + k).map(|f| f.as_str()) == Some(want[k].as_str())
            });
        segs.push(Seg { free, range, intact });
        pos = end;
    }
    let tail_free: Vec<Package> = if pos < singles.len() {
        singles[pos..].to_vec()
    } else {
        Vec::new()
    };

    let (pairs, _missing, extra) = pair_bindings(&old.bindings, &new.bindings);
    let diffs = diff_bindings(&old.bindings, &new.bindings);
    let changed_new: std::collections::HashSet<usize> = diffs
        .iter()
        .filter(|d| d.kind == BindingDiffKind::Changed)
        .filter_map(|d| d.new_index)
        .collect();
    let pair_of_new: std::collections::HashMap<usize, usize> =
        pairs.iter().map(|&(oi, ni)| (ni, oi)).collect();
    // An extra binding's surviving neighbourhood: the nearest
    // preceding paired old binding (its anchor), or the head.
    let anchor_of = |oi: usize| -> Option<usize> {
        pairs
            .iter()
            .map(|&(poi, _)| poi)
            .filter(|&poi| poi < oi)
            .max()
    };

    let mut report = ApplyReport {
        updated: Vec::new(),
        inserted: Vec::new(),
        removed: Vec::new(),
        conflicts: Vec::new(),
        manifest: old.clone(),
    };
    let mut out: Vec<Package> = Vec::new();
    let mut result_bindings: Vec<Binding> = Vec::new();

    // Emit one extra binding at its anchor: intact ranges drop
    // (their free slides stay), locally-modified ranges stay whole
    // and keep their old binding, as a conflict.
    let mut emit_extra = |oi: usize,
                          out: &mut Vec<Package>,
                          result_bindings: &mut Vec<Binding>,
                          report: &mut ApplyReport| {
        let seg = &segs[oi];
        let ob = &old.bindings[oi];
        out.extend(seg.free.iter().cloned());
        if seg.intact {
            report.removed.push(AppliedChange {
                unit_id: ob.unit_id.clone(),
                rendition_id: ob.rendition_id.clone(),
                from_version_semver: ob.version_semver.clone(),
                to_version_semver: String::new(),
            });
        } else {
            out.extend(seg.range.iter().cloned());
            result_bindings.push(ob.clone());
            report.conflicts.push(ApplyConflict {
                unit_id: ob.unit_id.clone(),
                rendition_id: ob.rendition_id.clone(),
                reason: "该块已不在索引中，但本地已修改其页面，保留本地".into(),
            });
        }
    };

    // Extras anchored at the head go first.
    for &oi in &extra {
        if anchor_of(oi).is_none() {
            emit_extra(oi, &mut out, &mut result_bindings, &mut report);
        }
    }
    for (ni, nb) in new.bindings.iter().enumerate() {
        match pair_of_new.get(&ni) {
            Some(&oi) => {
                let seg = &segs[oi];
                let ob = &old.bindings[oi];
                out.extend(seg.free.iter().cloned());
                if changed_new.contains(&ni) {
                    if seg.intact {
                        out.extend(new_pages[ni].iter().cloned());
                        result_bindings.push(nb.clone());
                        report.updated.push(AppliedChange {
                            unit_id: nb.unit_id.clone(),
                            rendition_id: nb.rendition_id.clone(),
                            from_version_semver: ob.version_semver.clone(),
                            to_version_semver: nb.version_semver.clone(),
                        });
                    } else {
                        out.extend(seg.range.iter().cloned());
                        result_bindings.push(ob.clone());
                        report.conflicts.push(ApplyConflict {
                            unit_id: nb.unit_id.clone(),
                            rendition_id: nb.rendition_id.clone(),
                            reason: "本地已修改该块页面，未覆盖（保留本地）".into(),
                        });
                    }
                } else {
                    out.extend(seg.range.iter().cloned());
                    result_bindings.push(nb.clone());
                    if !seg.intact {
                        report.conflicts.push(ApplyConflict {
                            unit_id: nb.unit_id.clone(),
                            rendition_id: nb.rendition_id.clone(),
                            reason: "本地已修改该块页面（无待接受更新，已保留本地）".into(),
                        });
                    }
                }
                // Extras anchored after this pair flush here, in
                // old order, so their pages stay in neighbourhood.
                for &eoi in &extra {
                    if anchor_of(eoi) == Some(oi) {
                        emit_extra(eoi, &mut out, &mut result_bindings, &mut report);
                    }
                }
            }
            None => {
                out.extend(new_pages[ni].iter().cloned());
                result_bindings.push(nb.clone());
                report.inserted.push(AppliedChange {
                    unit_id: nb.unit_id.clone(),
                    rendition_id: nb.rendition_id.clone(),
                    from_version_semver: String::new(),
                    to_version_semver: nb.version_semver.clone(),
                });
            }
        }
    }
    out.extend(tail_free.iter().cloned());

    let mut result_manifest = old.clone();
    result_manifest.bindings = result_bindings;
    // The synced file is a new artifact: pages that came from
    // the current resolution are source-quality, so the old
    // export's tier no longer describes the whole file. The
    // exported fingerprints are recomputed from the assembled
    // package when the bindings cover every slide; with
    // unmanaged slides present they are cleared rather than
    // left describing a file that no longer exists.
    if !report.updated.is_empty() || !report.inserted.is_empty() {
        result_manifest.image_quality = default_image_quality();
    }
    let assembled = crate::assemble::assemble(&out)?;
    if refresh_exported_page_fps(&assembled, &mut result_manifest).is_err() {
        result_manifest.exported_page_fps.clear();
    }
    report.manifest = result_manifest.clone();
    let bytes = embed_manifest(&assembled.to_bytes()?, &result_manifest)?;
    Ok((bytes, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(unit: &str, version: &str, semver: &str, fps: &[&str]) -> Binding {
        Binding {
            unit_id: unit.into(),
            rendition_id: unit.into(),
            version_id: version.into(),
            version_semver: semver.into(),
            page_fps: fps.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn manifest(deck_id: &str, bindings: Vec<Binding>) -> Manifest {
        Manifest {
            deck_id: deck_id.into(),
            kind: "personal".into(),
            image_quality: "original".into(),
            exported_page_fps: Vec::new(),
            source: Some(SourceRef {
                index_id: "idx_1".into(),
                branch: "main".into(),
                commit_id: "cmt_1".into(),
                tag: None,
            }),
            exported_ms: 1,
            bindings,
        }
    }

    #[test]
    fn manifest_round_trip() {
        let Some(bytes) = crate::test_fixtures::redwood_deck() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Redwood deck"));
            return;
        };
        let m = manifest(
            "deck_test",
            vec![binding("unt_1", "ver_1", "1.0.0", &["abc"])],
        );
        let embedded = embed_manifest(&bytes, &m).unwrap();
        let back = read_manifest(&embedded).expect("manifest readable after embed");
        assert_eq!(back.deck_id, "deck_test");
        // the keywords carrier holds the deck id on its own
        assert_eq!(read_deck_id(&embedded).as_deref(), Some("deck_test"));
        let core = Package::load(&embedded)
            .unwrap()
            .get_text("docProps/core.xml")
            .unwrap();
        assert!(
            core.contains("qimu:deck_test"),
            "keywords token missing: {core}"
        );
        assert_eq!(back.bindings.len(), 1);
        assert_eq!(back.bindings[0].version_semver, "1.0.0");
        // re-embed replaces rather than duplicates
        let again = embed_manifest(&embedded, &m).unwrap();
        let custom = Package::load(&again)
            .unwrap()
            .get_text("docProps/custom.xml")
            .unwrap();
        assert_eq!(custom.matches("qimu_manifest").count(), 1);
    }

    #[test]
    fn diff_covers_missing_changed_extra() {
        let old = vec![
            binding("mod_a", "ver_a1", "1.0.0", &["a", "b"]),
            binding("mod_b", "ver_b1", "1.0.0", &["c"]),
            binding("mod_c", "ver_c1", "1.0.0", &["d", "e"]),
        ];
        let new = vec![
            binding("mod_b", "ver_b1", "1.0.0", &["c"]),
            binding("mod_a", "ver_a2", "2.0.0", &["a", "x"]),
            binding("mod_d", "ver_d1", "1.0.0", &["q"]),
        ];
        let diffs = diff_bindings(&old, &new);
        let by_kind = |k: BindingDiffKind| {
            diffs.iter().filter(|d| d.kind == k).collect::<Vec<_>>()
        };
        // mod_a changed version (page 1 differs), mod_b only moved.
        let changed = by_kind(BindingDiffKind::Changed);
        assert_eq!(changed.len(), 2, "diffs: {diffs:?}");
        let a = changed
            .iter()
            .find(|d| d.unit_id == "mod_a")
            .expect("mod_a changed");
        assert_eq!(a.changed_pages, vec![1]);
        assert_eq!(a.from_version_semver.as_deref(), Some("1.0.0"));
        assert_eq!(a.to_version_semver.as_deref(), Some("2.0.0"));
        assert!(a.order_changed, "mod_a also moved behind mod_b");
        let b = changed
            .iter()
            .find(|d| d.unit_id == "mod_b")
            .expect("mod_b changed by order");
        assert!(b.order_changed);
        assert!(b.changed_pages.is_empty());
        assert_eq!(b.from_version_id, b.to_version_id);
        // mod_d is missing from the file; mod_c is extra in the file.
        let missing = by_kind(BindingDiffKind::Missing);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].unit_id, "mod_d");
        assert_eq!(missing[0].page_count_to, 1);
        let extra = by_kind(BindingDiffKind::Extra);
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].unit_id, "mod_c");
        assert_eq!(extra[0].page_count_from, 2);
        // Identical lists diff to nothing.
        assert!(diff_bindings(&old, &old).is_empty());
        assert!(diff_bindings(&new, &new).is_empty());
    }

    /// Split the Case2 fixture into single-page packages and the
    /// fingerprint sequence of the whole deck.
    fn case2_singles() -> Option<(Vec<Package>, Vec<String>)> {
        let bytes = crate::test_fixtures::case2_deck()?;
        let pkg = Package::load(&bytes).unwrap();
        let fps = crate::pptx::slides(&pkg)
            .unwrap()
            .iter()
            .map(|s| s.fingerprint.clone())
            .collect::<Vec<_>>();
        let singles = crate::pptx::split(&pkg).unwrap();
        assert_eq!(singles.len(), fps.len());
        assert!(singles.len() >= 7, "Case2 carries 7 slides");
        Some((singles, fps))
    }

    fn deck_bytes(pkgs: &[Package], m: &Manifest) -> Vec<u8> {
        let assembled = crate::assemble::assemble(pkgs).unwrap();
        embed_manifest(&assembled.to_bytes().unwrap(), m).unwrap()
    }

    fn slide_fps(bytes: &[u8]) -> Vec<String> {
        let pkg = Package::load(bytes).unwrap();
        crate::pptx::slides(&pkg)
            .unwrap()
            .iter()
            .map(|s| s.fingerprint.clone())
            .collect()
    }

    #[test]
    fn apply_syncs_and_recheck_is_zero() {
        let Some((s, f)) = case2_singles() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Case2 deck"));
            return;
        };
        // File state: A = slides 0-1 (v1), B = slide 2, C = slide 3.
        let old = manifest(
            "deck_apply",
            vec![
                binding("mod_a", "ver_a1", "1.0.0", &[&f[0], &f[1]]),
                binding("mod_b", "ver_b1", "1.0.0", &[&f[2]]),
                binding("mod_c", "ver_c1", "1.0.0", &[&f[3]]),
            ],
        );
        let file = deck_bytes(&[s[0].clone(), s[1].clone(), s[2].clone(), s[3].clone()], &old);
        // Current resolution: A changed to v2 (now just slide 4),
        // D is new (slide 5), B unchanged, C is gone. Order A, D, B.
        let new = manifest(
            "deck_apply",
            vec![
                binding("mod_a", "ver_a2", "2.0.0", &[&f[4]]),
                binding("mod_d", "ver_d1", "1.0.0", &[&f[5]]),
                binding("mod_b", "ver_b1", "1.0.0", &[&f[2]]),
            ],
        );
        let new_pages: Vec<Vec<Package>> = vec![
            vec![s[4].clone()],
            vec![s[5].clone()],
            vec![s[2].clone()],
        ];
        let (out, report) = apply_manifest_update(&file, &old, &new, &new_pages).unwrap();
        assert!(report.conflicts.is_empty(), "conflicts: {:?}", report.conflicts);
        assert_eq!(report.updated.len(), 1);
        assert_eq!(report.updated[0].unit_id, "mod_a");
        assert_eq!(report.updated[0].from_version_semver, "1.0.0");
        assert_eq!(report.updated[0].to_version_semver, "2.0.0");
        assert_eq!(report.inserted.len(), 1);
        assert_eq!(report.inserted[0].unit_id, "mod_d");
        assert_eq!(report.removed.len(), 1);
        assert_eq!(report.removed[0].unit_id, "mod_c");
        // The synced file's pages are exactly the new resolution's.
        assert_eq!(slide_fps(&out), vec![f[4].clone(), f[5].clone(), f[2].clone()]);
        // And a second check against the same resolution is clean:
        // the manifest the file now carries diffs to nothing.
        let carried = read_manifest(&out).expect("synced file carries a manifest");
        assert_eq!(carried.deck_id, "deck_apply");
        assert!(
            diff_bindings(&carried.bindings, &new.bindings).is_empty(),
            "recheck diff: {:?}",
            diff_bindings(&carried.bindings, &new.bindings)
        );
    }

    #[test]
    fn apply_preserves_locally_modified_range() {
        let Some((s, f)) = case2_singles() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Case2 deck"));
            return;
        };
        let old = manifest(
            "deck_conflict",
            vec![binding("mod_a", "ver_a1", "1.0.0", &[&f[0], &f[1]])],
        );
        // The file's first slide was replaced locally (slide 6):
        // its fingerprints no longer match the manifest's range.
        let file = deck_bytes(&[s[6].clone(), s[1].clone()], &old);
        let new = manifest(
            "deck_conflict",
            vec![binding("mod_a", "ver_a2", "2.0.0", &[&f[2]])],
        );
        let new_pages: Vec<Vec<Package>> = vec![vec![s[2].clone()]];
        let (out, report) = apply_manifest_update(&file, &old, &new, &new_pages).unwrap();
        assert!(report.updated.is_empty());
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].unit_id, "mod_a");
        // Local pages survive untouched, and the carried manifest
        // still describes the old binding — a recheck keeps
        // reporting the change instead of claiming sync.
        assert_eq!(slide_fps(&out), vec![f[6].clone(), f[1].clone()]);
        let carried = read_manifest(&out).unwrap();
        assert_eq!(carried.bindings[0].version_id, "ver_a1");
        let recheck = diff_bindings(&carried.bindings, &new.bindings);
        assert_eq!(recheck.len(), 1);
        assert_eq!(recheck[0].kind, BindingDiffKind::Changed);
    }
    #[test]
    fn quality_export_manifest_diffs_zero_and_file_is_intact() {
        // H2 regression: a 150-tier export replaces media bytes,
        // so the file's page fingerprints move away from the
        // source bindings. The manifest must (a) record the
        // tier, (b) keep source fingerprints in the bindings so
        // diffing against the current resolution is zero, and
        // (c) carry the exported fingerprints so the file is
        // recognised as intact, not locally modified.
        let Some((s, f)) = case2_singles() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Case2 deck"));
            return;
        };
        // Simulate quality replacement: the exported package's
        // pages are different packages (stand-ins for recompressed
        // media) than the source pages the binding names.
        let source = vec![binding("mod_a", "ver_a1", "1.0.0", &[&f[0], &f[1]])];
        let mut m = manifest("deck_q150", source.clone());
        m.image_quality = "150".into();
        let assembled = crate::assemble::assemble(&[s[2].clone(), s[3].clone()]).unwrap();
        refresh_exported_page_fps(&assembled, &mut m).unwrap();
        assert_eq!(m.exported_page_fps, vec![f[2].clone(), f[3].clone()]);
        let file = embed_manifest(&assembled.to_bytes().unwrap(), &m).unwrap();
        let carried = read_manifest(&file).expect("manifest round-trips");
        assert_eq!(carried.image_quality, "150");
        // (b) resolution diff is zero: bindings still name source.
        assert!(diff_bindings(&carried.bindings, &source).is_empty());
        // (c) apply against the same resolution: no conflict,
        // no update — the compressed pages are intact.
        let new = manifest("deck_q150", source.clone());
        let (_out, report) = apply_manifest_update(
            &file,
            &carried,
            &new,
            &[vec![s[0].clone(), s[1].clone()]],
        )
        .unwrap();
        assert!(report.conflicts.is_empty(), "conflicts: {:?}", report.conflicts);
        assert!(report.updated.is_empty());
    }

    #[test]
    fn old_manifest_without_quality_fields_reads_as_original() {
        let json = r#"{"deck_id":"deck_old","kind":"personal","source":null,"exported_ms":1,"bindings":[]}"#;
        let m: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.image_quality, "original");
        assert!(m.exported_page_fps.is_empty());
    }

    #[test]
    fn refresh_exported_page_fps_rejects_page_count_mismatch() {
        let Some((s, f)) = case2_singles() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Case2 deck"));
            return;
        };
        let mut m = manifest(
            "deck_mismatch",
            vec![binding("mod_a", "ver_a1", "1.0.0", &[&f[0], &f[1]])],
        );
        let assembled = crate::assemble::assemble(&[s[0].clone()]).unwrap();
        assert!(refresh_exported_page_fps(&assembled, &mut m).is_err());
    }

}
