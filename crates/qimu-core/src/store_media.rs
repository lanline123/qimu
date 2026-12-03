//! Media compression (user ruling 2026-12-02): the library's
//! image inventory, the derivative registry and the explicit
//! in-place ("original") compression line. Split out of
//! `store.rs` along the same section-banner convention as the
//! other store_* modules; every item is an `impl Store` block
//! or a free helper of this module.
//!
//! Design: ~/workspace/qimu-mediacompress/DESIGN.md. The two
//! lines the user settled on:
//!   * DERIVATIVE (the default, DESIGN's 乙案): compressing an
//!     image mints a registered derivative in the CAS
//!     (`media_derivatives`); originals, page fingerprints,
//!     page entities and published versions never change, and
//!     deleting the registration is the whole rollback. Export
//!     assembly consumes the registry (see
//!     `apply_media_derivatives`).
//!   * ORIGINAL (kept at the user's explicit request beside
//!     the derivative line): the image bytes inside page
//!     fragments are rewritten and every reference migrates.
//!     It is IRREVERSIBLE, so it lives behind its own entry
//!     points (`media_original_impact` /
//!     `compress_media_original`) and nothing defaults into
//!     it. Published versions are never rewritten in place:
//!     a page that only published versions reference gains a
//!     NEW working draft carrying the compressed page instead
//!     (see `compress_media_original`'s contract).
//!
//! The library has no per-image asset layer (DESIGN §1):
//! images live as parts inside page fragment packages, so the
//! inventory is derived by scanning fragments and aggregating
//! parts by content SHA-256. The scan is cached per fragment
//! in `fragment_media`, keyed by the fragment's CAS hash — a
//! content address, so a cache row can never go stale: a
//! changed fragment is a different hash and is scanned fresh,
//! a vanished fragment's rows are pruned.

use crate::auth::{new_id, now_ms};
use crate::pptx::{
    described_part, parse_rels, parse_xml, rels_xml, resolve_target, serialize_xml, slides, Package,
};
use crate::store::*;
use craft_xml::{El, Local, Node};
use rusqlite::params;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

// ---------------- tiers & records ----------------

/// Compression tiers (DESIGN §6): a ppi bound paired with a
/// JPEG quality, aligned with PowerPoint's picture-compression
/// presets so users keep their existing mental model. The ppi
/// is applied against an image's largest display size in the
/// library — never against a smaller incidental placement —
/// and compression only ever downscales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTier {
    Ppi220,
    Ppi150,
    Ppi96,
}

impl MediaTier {
    pub fn parse(s: &str) -> Option<MediaTier> {
        match s {
            "220" => Some(MediaTier::Ppi220),
            "150" => Some(MediaTier::Ppi150),
            "96" => Some(MediaTier::Ppi96),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            MediaTier::Ppi220 => "220",
            MediaTier::Ppi150 => "150",
            MediaTier::Ppi96 => "96",
        }
    }

    pub fn ppi(&self) -> i64 {
        match self {
            MediaTier::Ppi220 => 220,
            MediaTier::Ppi150 => 150,
            MediaTier::Ppi96 => 96,
        }
    }

    pub fn jpeg_quality(&self) -> u8 {
        match self {
            MediaTier::Ppi220 => 85,
            MediaTier::Ppi150 => 80,
            MediaTier::Ppi96 => 75,
        }
    }
}

/// One registered derivative (DESIGN §2): the compressed
/// sibling of an original image, at one tier. The original is
/// never touched; this row plus the CAS bytes it names are the
/// whole footprint of a derivative compression.
#[derive(Debug, Clone, Serialize)]
pub struct MediaDerivativeRec {
    pub orig_hash: String,
    pub tier: String,
    pub derived_hash: String,
    pub format: String, // jpeg | png
    pub quality: i64,   // JPEG quality; 0 for PNG
    pub orig_bytes: i64,
    pub derived_bytes: i64,
    pub width: i64,
    pub height: i64,
    pub created_ms: i64,
}

/// The audit row of one in-place (original-line) compression:
/// which image content became which, at what tier. Written
/// once per compression operation (the output bytes are
/// uniform across pages — every fragment is compressed
/// against the same global display size), it is also how the
/// inventory knows a listed image is the PRODUCT of an
/// original-line compression rather than a born original.
#[derive(Debug, Clone, Serialize)]
pub struct MediaInplaceRec {
    pub orig_hash: String,
    pub new_hash: String,
    pub tier: String,
    pub quality: i64,
    pub orig_bytes: i64,
    pub new_bytes: i64,
    pub created_ms: i64,
    pub author: String,
}

/// One image of the library inventory (DESIGN §4.2): the
/// scan's aggregate over every fragment containing the image,
/// joined with its compression state. `format`, `bytes`,
/// `width` and `height` describe the original content;
/// pixel dimensions are 0 for formats whose headers the scan
/// does not read (anything but PNG/JPEG/GIF).
#[derive(Debug, Clone, Serialize)]
pub struct MediaItem {
    pub hash: String,
    pub format: String, // png|jpeg|svg|emf|wdp|gif|other
    pub bytes: i64,
    pub width: i64,
    pub height: i64,
    /// Fragments whose closure contains the image: page
    /// entities, plus legacy version fragments that were
    /// never entity-split (DESIGN §4.2's scan scope). For an
    /// entity-backed library this is the referencing page
    /// count; layout/master images count every page whose
    /// scaffold carries them — the closure fact, stated on
    /// the tin.
    pub ref_fragments: i64,
    /// Largest display size (EMU) at which any containing
    /// fragment shows the image; layout/master placements
    /// count as full-slide size. 0 = never placed at a known
    /// size.
    pub max_disp_w_emu: i64,
    pub max_disp_h_emu: i64,
    /// Actual pixels over the pixels the largest display
    /// size needs at 150ppi (DESIGN §3): the honest
    /// "is this worth compressing" signal. 0 when either
    /// side is unknown.
    pub redundancy: f64,
    pub compressible: bool, // png | jpeg only
    pub derivatives: Vec<MediaDerivativeRec>,
    /// Set when this image content was itself produced by an
    /// original-line compression.
    pub inplace: Option<MediaInplaceRec>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MediaScanStats {
    /// Fragments whose media rows were (re)built by this call.
    pub fragments_scanned: i64,
    /// Fragment sources the library currently has.
    pub fragments_total: i64,
    /// Distinct images in the inventory after the scan.
    pub media_total: i64,
}

// ---------------- the compression engine ----------------

/// The result of running one image through the engine.
#[derive(Debug, Clone)]
pub struct CompressedImage {
    pub bytes: Vec<u8>,
    pub format: String, // jpeg | png
    pub quality: i64,   // JPEG quality used; 0 for PNG
    pub width: i64,
    pub height: i64,
    /// False when the input was already at or under the
    /// tier's target — `bytes` is then the input verbatim and
    /// callers treat the image as a no-op rather than minting
    /// a pointless copy or migration.
    pub changed: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

/// Format from content first (magic bytes), extension second
/// (DESIGN §1): the scan's vocabulary is exactly
/// png|jpeg|svg|emf|wdp|gif|other.
fn media_format(part_name: &str, bytes: &[u8]) -> String {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return "png".to_string();
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "jpeg".to_string();
    }
    if bytes.starts_with(b"GIF8") {
        return "gif".to_string();
    }
    // EMF: type=1 (EMR_HEADER) and the " EMF" signature at 40.
    if bytes.len() > 44 && bytes[0..4] == [1, 0, 0, 0] && bytes[40..44] == *b" EMF" {
        return "emf".to_string();
    }
    let ext = part_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "wdp" || ext == "jxr" || ext == "hdp" {
        return "wdp".to_string();
    }
    let head = &bytes[..bytes.len().min(1024)];
    if head.first() == Some(&b'<')
        && String::from_utf8_lossy(head)
            .to_ascii_lowercase()
            .contains("<svg")
    {
        return "svg".to_string();
    }
    "other".to_string()
}

/// Pixel dimensions from the file header alone (the scan
/// never decodes): PNG IHDR, JPEG SOF scan, GIF logical
/// screen. None for formats without a cheap header read.
pub fn image_dimensions(bytes: &[u8], format: &str) -> Option<(i64, i64)> {
    match format {
        "png" => {
            if bytes.len() < 24 || bytes[12..16] != *b"IHDR" {
                return None;
            }
            let w = i64::from(u32::from_be_bytes(bytes[16..20].try_into().ok()?));
            let h = i64::from(u32::from_be_bytes(bytes[20..24].try_into().ok()?));
            Some((w, h))
        }
        "jpeg" => {
            // Walk marker segments until a start-of-frame.
            let mut i = 2usize; // SOI consumed by the magic check
            while i + 4 <= bytes.len() {
                if bytes[i] != 0xFF {
                    return None;
                }
                let marker = bytes[i + 1];
                // Standalone markers carry no length.
                if marker == 0xD8
                    || marker == 0xD9
                    || marker == 0x01
                    || (0xD0..=0xD7).contains(&marker)
                {
                    i += 2;
                    continue;
                }
                if marker == 0xDA {
                    return None; // SOS: scan data, no SOF seen
                }
                let len = usize::from(u16::from_be_bytes(bytes[i + 2..i + 4].try_into().ok()?));
                if len < 2 || i + 2 + len > bytes.len() {
                    return None;
                }
                // SOF0..SOF15 except DHT(C4), JPG(C8), DAC(CC).
                if (0xC0..=0xCF).contains(&marker)
                    && marker != 0xC4
                    && marker != 0xC8
                    && marker != 0xCC
                {
                    if len < 7 {
                        return None;
                    }
                    let h = i64::from(u16::from_be_bytes(bytes[i + 5..i + 7].try_into().ok()?));
                    let w = i64::from(u16::from_be_bytes(bytes[i + 7..i + 9].try_into().ok()?));
                    return Some((w, h));
                }
                i += 2 + len;
            }
            None
        }
        "gif" => {
            if bytes.len() < 10 {
                return None;
            }
            let w = i64::from(u16::from_le_bytes(bytes[6..8].try_into().ok()?));
            let h = i64::from(u16::from_le_bytes(bytes[8..10].try_into().ok()?));
            Some((w, h))
        }
        _ => None,
    }
}

/// Target pixel size for an image of `w`×`h` displayed at
/// `disp_w_emu`×`disp_h_emu` under `ppi`: the display size in
/// inches times the tier ppi, aspect preserved, never up.
fn target_dims(w: i64, h: i64, disp_w_emu: i64, disp_h_emu: i64, ppi: i64) -> (i64, i64) {
    if w <= 0 || h <= 0 || disp_w_emu <= 0 || disp_h_emu <= 0 {
        return (w, h);
    }
    let tw = (disp_w_emu as f64 * ppi as f64 / 914_400.0).ceil() as i64;
    let th = (disp_h_emu as f64 * ppi as f64 / 914_400.0).ceil() as i64;
    if tw >= w && th >= h {
        return (w, h);
    }
    let s = (tw as f64 / w as f64).min(th as f64 / h as f64).min(1.0);
    (
        ((w as f64 * s).floor() as i64).max(1),
        ((h as f64 * s).floor() as i64).max(1),
    )
}

/// The one compression engine (DESIGN §2/§6), shared by the
/// derivative line, the original line and — through the
/// registry — export. Rules:
///   * downscale only, sized by the display size passed in;
///   * JPEG in: re-encoded at the tier quality only when it
///     actually shrinks in pixels (re-encoding a fitting JPEG
///     would just buy generation loss);
///   * PNG with used alpha: stays PNG, downscale only;
///   * PNG without used alpha: becomes JPEG at the tier
///     quality when it is photo-sized (≥1MP or ≥256KB —
///     the class the evaluation measured at 85–92% savings),
///     otherwise stays PNG;
///   * a result that is not smaller than the input is
///     reported as `changed: false` with the input bytes —
///     compression that does not compress is a no-op, never
///     a quiet quality loss.
pub fn compress_image_bytes(
    input: &[u8],
    format: &str,
    disp_w_emu: i64,
    disp_h_emu: i64,
    tier: MediaTier,
) -> Result<CompressedImage, String> {
    use image::GenericImageView;
    if format != "png" && format != "jpeg" {
        return Err(format!("格式 {format} 不在可压缩范围内"));
    }
    let (w, h) = image_dimensions(input, format).ok_or_else(|| "无法读取图片尺寸".to_string())?;
    let unchanged = |fmt: &str, q: i64| CompressedImage {
        bytes: input.to_vec(),
        format: fmt.to_string(),
        quality: q,
        width: w,
        height: h,
        changed: false,
    };
    let (tw, th) = target_dims(w, h, disp_w_emu, disp_h_emu, tier.ppi());
    let need_resize = (tw, th) != (w, h);
    if format == "jpeg" && !need_resize {
        return Ok(unchanged("jpeg", 0));
    }
    let img = image::load_from_memory(input).map_err(|e| format!("图片解码失败：{e}"))?;
    // Whether the alpha channel carries anything: a PNG whose
    // alpha is uniformly opaque is a photograph in a PNG
    // wrapper and takes the JPEG path.
    let alpha_used = format == "png" && img.has_alpha() && {
        let raw = img.to_rgba8().into_raw();
        raw.chunks_exact(4).any(|px| px[3] < 255)
    };
    let out_format = if format == "jpeg" {
        "jpeg"
    } else if alpha_used {
        "png"
    } else if w * h >= 1_000_000 || input.len() as i64 >= 262_144 {
        "jpeg"
    } else {
        "png"
    };
    if out_format == "png" && format == "png" && !need_resize {
        return Ok(unchanged("png", 0));
    }
    let img = if need_resize {
        img.resize(tw as u32, th as u32, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let (ow, oh) = {
        let (a, b) = img.dimensions();
        (i64::from(a), i64::from(b))
    };
    let quality = if out_format == "jpeg" {
        i64::from(tier.jpeg_quality())
    } else {
        0
    };
    let bytes = if out_format == "jpeg" {
        let rgb = img.to_rgb8();
        let (bw, bh) = (rgb.width(), rgb.height());
        let raw = rgb.into_raw();
        let mut cur = std::io::Cursor::new(Vec::new());
        let mut enc =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, tier.jpeg_quality());
        enc.encode(&raw, bw, bh, image::ExtendedColorType::Rgb8)
            .map_err(|e| format!("JPEG 编码失败：{e}"))?;
        cur.into_inner()
    } else {
        use image::ImageEncoder;
        let mut cur = std::io::Cursor::new(Vec::new());
        let enc = image::codecs::png::PngEncoder::new(&mut cur);
        if alpha_used {
            let rgba = img.to_rgba8();
            let (bw, bh) = (rgba.width(), rgba.height());
            let raw = rgba.into_raw();
            enc.write_image(&raw, bw, bh, image::ExtendedColorType::Rgba8)
                .map_err(|e| format!("PNG 编码失败：{e}"))?;
        } else {
            let rgb = img.to_rgb8();
            let (bw, bh) = (rgb.width(), rgb.height());
            let raw = rgb.into_raw();
            enc.write_image(&raw, bw, bh, image::ExtendedColorType::Rgb8)
                .map_err(|e| format!("PNG 编码失败：{e}"))?;
        }
        cur.into_inner()
    };
    if bytes.len() >= input.len() {
        return Ok(unchanged(format, 0));
    }
    Ok(CompressedImage {
        bytes,
        format: out_format.to_string(),
        quality,
        width: ow,
        height: oh,
        changed: true,
    })
}

// ---------------- package media enumeration ----------------

/// One media part of one package, as the scan records it.
struct MediaPart {
    part_name: String,
    hash: String,
    format: String,
    bytes: i64,
    width: i64,
    height: i64,
    disp_w_emu: i64,
    disp_h_emu: i64,
}

fn local_of(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn find_child<'a>(el: &'a El, local: &'a str) -> Option<&'a El> {
    el.children(Local(local)).next()
}

/// The relationship map of one part: relationship id ->
/// absolute target part name (internal relationships only).
fn rels_map(pkg: &Package, part: &str) -> HashMap<String, String> {
    let rels_name = craft_opc::rels_path(part);
    let mut map = HashMap::new();
    if let Some(bytes) = pkg.parts.get(&rels_name) {
        let text = String::from_utf8_lossy(bytes);
        for r in parse_rels(&text) {
            if !r.external {
                map.insert(r.id.clone(), resolve_target(part, &r.target));
            }
        }
    }
    map
}

/// Walk one XML tree collecting, per image part, the largest
/// display extent (EMU) at which it is placed. The extent in
/// force for a `<a:blip>` is the nearest ancestor element
/// carrying an `xfrm/ext` (a picture's own spPr first of all);
/// a blip with no extent anywhere above it counts at the
/// caller's default (the full slide size). Group transforms
/// (chOff/chExt rescaling) are deliberately not modelled —
/// the figure is the placement as authored, which is what
/// the ppi tiers are calibrated against.
fn walk_pics(
    el: &El,
    cur: Option<(i64, i64)>,
    rels: &HashMap<String, String>,
    default_disp: (i64, i64),
    out: &mut HashMap<String, (i64, i64)>,
) {
    let mut cur = cur;
    let xfrm = find_child(el, "xfrm")
        .or_else(|| find_child(el, "spPr").and_then(|sp| find_child(sp, "xfrm")));
    if let Some(x) = xfrm {
        if let Some(ext) = find_child(x, "ext") {
            let cx = ext
                .attr("cx")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let cy = ext
                .attr("cy")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            if cx > 0 && cy > 0 {
                cur = Some((cx, cy));
            }
        }
    }
    if local_of(&el.name) == "blip" {
        let rid = el
            .attrs
            .iter()
            .find(|(k, _)| local_of(k) == "embed")
            .map(|(_, v)| v.as_str());
        if let Some(target) = rid.and_then(|r| rels.get(r)) {
            let d = cur.unwrap_or(default_disp);
            let e = out.entry(target.clone()).or_insert((0, 0));
            e.0 = e.0.max(d.0);
            e.1 = e.1.max(d.1);
        }
    }
    for child in el.elements() {
        walk_pics(child, cur, rels, default_disp, out);
    }
}

/// Every media part of a package with its content identity
/// and largest in-package display size. Only `ppt/media/`
/// parts are inventory media: slide, layout and master
/// pictures all live there by OOXML convention, while
/// docProps thumbnails and embedded OLE objects do not and
/// are not the inventory's business.
fn package_media(pkg: &Package) -> Vec<MediaPart> {
    let default_disp = crate::pptx::slide_size(pkg);
    let mut disp: HashMap<String, (i64, i64)> = HashMap::new();
    let mut xml_parts: Vec<String> = Vec::new();
    if let Ok(refs) = slides(pkg) {
        xml_parts.extend(refs.into_iter().map(|s| s.part));
    }
    xml_parts.extend(
        pkg.parts
            .keys()
            .filter(|k| {
                (k.starts_with("ppt/slideLayouts/") || k.starts_with("ppt/slideMasters/"))
                    && k.ends_with(".xml")
            })
            .cloned(),
    );
    for part in &xml_parts {
        let Ok(xml) = pkg.get_text(part) else {
            continue;
        };
        let Ok(root) = parse_xml(&xml, part) else {
            continue;
        };
        let rels = rels_map(pkg, part);
        walk_pics(&root, None, &rels, default_disp, &mut disp);
    }
    let mut out = Vec::new();
    for (name, bytes) in &pkg.parts {
        if !name.starts_with("ppt/media/") {
            continue;
        }
        let format = media_format(name, bytes);
        let (width, height) = image_dimensions(bytes, &format).unwrap_or((0, 0));
        let (disp_w_emu, disp_h_emu) = disp.get(name).copied().unwrap_or((0, 0));
        out.push(MediaPart {
            part_name: name.clone(),
            hash: sha256_hex(bytes),
            format,
            bytes: bytes.len() as i64,
            width,
            height,
            disp_w_emu,
            disp_h_emu,
        });
    }
    out
}

// ---------------- media swap surgery ----------------

fn content_type_of(format: &str) -> &'static str {
    match format {
        "jpeg" => "image/jpeg",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

/// The format a part name's extension declares (jpg == jpeg).
fn ext_format(part_name: &str) -> String {
    match part_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" => "jpeg".to_string(),
        other => other.to_string(),
    }
}

/// Replace one part's bytes, renaming the part when the
/// replacement's format differs from the part's extension
/// format: the part moves to the same stem with the new
/// extension, every relationship targeting it is repointed,
/// and [Content_Types].xml follows (an Override for the part
/// is renamed and re-typed; a Default for the new extension
/// is added when missing). All fallible work — parsing and
/// validation — happens BEFORE the package is mutated, so an
/// error leaves the package exactly as it was; callers may
/// treat a failed rename as "keep the original part".
fn rename_part_with_bytes(
    pkg: &mut Package,
    old: &str,
    bytes: &[u8],
    new_format: &str,
) -> Result<(), String> {
    let new_ext = if new_format == "jpeg" {
        "jpg"
    } else {
        new_format
    };
    let stem = old
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| old.to_string());
    let mut new_name = format!("{stem}.{new_ext}");
    let mut n = 0;
    while pkg.parts.contains_key(&new_name) && new_name != old {
        n += 1;
        new_name = format!("{stem}_c{n}.{new_ext}");
    }
    let expected_ct = content_type_of(new_format);
    // --- validation & pre-computation (no mutation yet) ---
    let ct_text = pkg.get_text("[Content_Types].xml")?;
    let mut ct_root = parse_xml(&ct_text, "[Content_Types].xml")?;
    let mut default_ok = false;
    for el in ct_root.elements() {
        if el.is(Local("Default")) {
            if let (Some(ext), Some(cty)) = (el.attr("Extension"), el.attr("ContentType")) {
                if ext.eq_ignore_ascii_case(new_ext) {
                    if cty != expected_ct {
                        return Err(format!(
                            "扩展名 {new_ext} 已登记为 {cty}，与 {expected_ct} 冲突，无法换格式"
                        ));
                    }
                    default_ok = true;
                }
            }
        }
        if el.is(Local("Override")) && el.attr("PartName") == Some(format!("/{new_name}").as_str())
        {
            return Err(format!(
                "目标 part 名 {new_name} 已有内容类型登记，无法换格式"
            ));
        }
    }
    // Repointed relationship tables, computed in full first.
    let mut rels_rewrites: Vec<(String, Vec<u8>)> = Vec::new();
    let rels_names: Vec<String> = pkg
        .parts
        .keys()
        .filter(|k| k.ends_with(".rels"))
        .cloned()
        .collect();
    for rn in &rels_names {
        let owner = described_part(rn);
        let raw = pkg.get(rn)?;
        let text = String::from_utf8(raw.to_vec()).map_err(|_| format!("{rn} is not UTF-8"))?;
        let rels = parse_rels(&text);
        if !rels
            .iter()
            .any(|r| !r.external && resolve_target(&owner, &r.target) == old)
        {
            continue;
        }
        let items: Vec<(String, String, String, bool)> = rels
            .into_iter()
            .map(|r| {
                if !r.external && resolve_target(&owner, &r.target) == old {
                    (r.id, r.ty, craft_opc::relative(&owner, &new_name), false)
                } else {
                    (r.id, r.ty, r.target, r.external)
                }
            })
            .collect();
        rels_rewrites.push((rn.clone(), rels_xml(&items).into_bytes()));
    }
    // --- mutation (infallible from here) ---
    pkg.parts.remove(old);
    pkg.parts.insert(new_name.clone(), bytes.to_vec());
    for (rn, rewritten) in rels_rewrites {
        pkg.parts.insert(rn, rewritten);
    }
    let old_pn = format!("/{old}");
    let new_pn = format!("/{new_name}");
    for node in ct_root.children.iter_mut() {
        if let Node::El(el) = node {
            if el.is(Local("Override")) && el.attr("PartName") == Some(old_pn.as_str()) {
                el.set_attr("PartName", &new_pn);
                el.set_attr("ContentType", expected_ct);
            }
        }
    }
    if !default_ok {
        let mut d = El::new("Default");
        d.set_attr("Extension", new_ext);
        d.set_attr("ContentType", expected_ct);
        ct_root.push(d);
    }
    pkg.parts
        .insert("[Content_Types].xml".to_string(), serialize_xml(&ct_root));
    Ok(())
}

/// Replace every part of `pkg` whose content hash is
/// `target_hash` with the replacement bytes, renaming parts
/// whose extension format the replacement leaves behind.
/// Returns the number of parts swapped. An error mid-way
/// leaves already-swapped parts swapped — callers that need
/// atomicity (the original line) work on a throwaway package
/// clone and only commit the result on success; the export
/// path, which must never fail over a derivative, catches
/// per package and keeps the original.
fn swap_media_parts(
    pkg: &mut Package,
    target_hash: &str,
    replacement: &[u8],
    replacement_format: &str,
) -> Result<usize, String> {
    let names: Vec<String> = pkg.parts.keys().cloned().collect();
    let mut swapped = 0usize;
    for name in names {
        let Some(bytes) = pkg.parts.get(&name) else {
            continue;
        };
        if sha256_hex(bytes) != target_hash {
            continue;
        }
        if ext_format(&name) == replacement_format {
            pkg.parts.insert(name, replacement.to_vec());
        } else {
            rename_part_with_bytes(pkg, &name, replacement, replacement_format)?;
        }
        swapped += 1;
    }
    Ok(swapped)
}

// ---------------- store: scan & inventory ----------------

fn row_to_derivative(r: &rusqlite::Row) -> rusqlite::Result<MediaDerivativeRec> {
    Ok(MediaDerivativeRec {
        orig_hash: r.get(0)?,
        tier: r.get(1)?,
        derived_hash: r.get(2)?,
        format: r.get(3)?,
        quality: r.get(4)?,
        orig_bytes: r.get(5)?,
        derived_bytes: r.get(6)?,
        width: r.get(7)?,
        height: r.get(8)?,
        created_ms: r.get(9)?,
    })
}

fn row_to_inplace(r: &rusqlite::Row) -> rusqlite::Result<MediaInplaceRec> {
    Ok(MediaInplaceRec {
        orig_hash: r.get(0)?,
        new_hash: r.get(1)?,
        tier: r.get(2)?,
        quality: r.get(3)?,
        orig_bytes: r.get(4)?,
        new_bytes: r.get(5)?,
        created_ms: r.get(6)?,
        author: r.get(7)?,
    })
}

const DERIVATIVE_COLS: &str =
    "orig_hash, tier, derived_hash, format, quality, orig_bytes, derived_bytes, width, height, created_ms";
const INPLACE_COLS: &str =
    "orig_hash, new_hash, tier, quality, orig_bytes, new_bytes, created_ms, author";

impl Store {
    /// Bring the scan cache up to date and report what
    /// happened. Sources are the library's page entities and
    /// its legacy (never entity-split) version fragments;
    /// un-split pending imports are out of scope for phase 1
    /// (DESIGN §4.2) — their media enters the inventory once
    /// the import splits them into page entities. Incremental
    /// by construction: a fragment hash the cache already
    /// holds is never re-read, and rows of fragments the
    /// library no longer holds are pruned.
    pub fn scan_media(&self) -> SResult<MediaScanStats> {
        let mut sources: Vec<String> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT hash FROM pages WHERE hash <> ''")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for row in rows {
                sources.push(row.map_err(db_err)?);
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare("SELECT fragment_hash, pages_json FROM versions WHERE fragment_hash <> ''")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_err)?;
            for row in rows {
                let (hash, pages_json) = row.map_err(db_err)?;
                let pages: Vec<PageInfo> = serde_json::from_str(&pages_json).unwrap_or_default();
                let entity_backed = !pages.is_empty() && pages.iter().all(|p| !p.id.is_empty());
                if !entity_backed {
                    sources.push(hash);
                }
            }
        }
        sources.sort();
        sources.dedup();
        let source_set: HashSet<&str> = sources.iter().map(|s| s.as_str()).collect();
        let cached: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT fragment_hash FROM fragment_media")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(db_err)?);
            }
            out
        };
        for h in &cached {
            if !source_set.contains(h.as_str()) {
                self.conn
                    .execute(
                        "DELETE FROM fragment_media WHERE fragment_hash=?1",
                        params![h],
                    )
                    .map_err(db_err)?;
            }
        }
        let known: HashSet<&str> = cached
            .iter()
            .map(|s| s.as_str())
            .filter(|h| source_set.contains(h))
            .collect();
        let mut scanned = 0i64;
        for hash in &sources {
            if known.contains(hash.as_str()) {
                continue;
            }
            scanned += 1;
            // An unreadable fragment scans as media-less (the
            // sentinel row below keeps it from being retried
            // on every call); its pages surface their own
            // errors through the normal read paths.
            let parts = match self.file_get(hash) {
                Ok(bytes) => match Package::load(&bytes) {
                    Ok(pkg) => package_media(&pkg),
                    Err(_) => Vec::new(),
                },
                Err(_) => Vec::new(),
            };
            if parts.is_empty() {
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO fragment_media(fragment_hash, media_hash, part_name, format, bytes, width, height, max_disp_w_emu, max_disp_h_emu) VALUES(?1,'','','',0,0,0,0,0)",
                        params![hash],
                    )
                    .map_err(db_err)?;
            } else {
                for p in &parts {
                    self.conn
                        .execute(
                            "INSERT OR REPLACE INTO fragment_media(fragment_hash, media_hash, part_name, format, bytes, width, height, max_disp_w_emu, max_disp_h_emu) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                            params![
                                hash, p.hash, p.part_name, p.format, p.bytes, p.width,
                                p.height, p.disp_w_emu, p.disp_h_emu
                            ],
                        )
                        .map_err(db_err)?;
                }
            }
        }
        let media_total: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT media_hash) FROM fragment_media WHERE media_hash <> ''",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(MediaScanStats {
            fragments_scanned: scanned,
            fragments_total: sources.len() as i64,
            media_total,
        })
    }

    /// The image inventory (DESIGN §4.2's table): every image
    /// the scan finds, largest first, with its compression
    /// state joined in. Runs the incremental scan first, so
    /// the answer is never older than the library.
    pub fn list_media(&self) -> SResult<Vec<MediaItem>> {
        self.scan_media()?;
        let mut raw: Vec<(String, String, i64, i64, i64, i64, i64, i64)> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT media_hash, format, bytes, width, height, COUNT(DISTINCT fragment_hash), MAX(max_disp_w_emu), MAX(max_disp_h_emu) \
                     FROM fragment_media WHERE media_hash <> '' GROUP BY media_hash ORDER BY bytes DESC, media_hash",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                raw.push(row.map_err(db_err)?);
            }
        }
        let mut derivs: HashMap<String, Vec<MediaDerivativeRec>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {DERIVATIVE_COLS} FROM media_derivatives ORDER BY created_ms, tier"
                ))
                .map_err(db_err)?;
            let rows = stmt.query_map([], row_to_derivative).map_err(db_err)?;
            for row in rows {
                let rec = row.map_err(db_err)?;
                derivs.entry(rec.orig_hash.clone()).or_default().push(rec);
            }
        }
        let mut inplaces: HashMap<String, MediaInplaceRec> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {INPLACE_COLS} FROM media_inplace_log ORDER BY created_ms"
                ))
                .map_err(db_err)?;
            let rows = stmt.query_map([], row_to_inplace).map_err(db_err)?;
            for row in rows {
                let rec = row.map_err(db_err)?;
                // Latest compression wins the slot.
                inplaces.insert(rec.new_hash.clone(), rec);
            }
        }
        Ok(raw
            .into_iter()
            .map(
                |(hash, format, bytes, width, height, refs, disp_w, disp_h)| {
                    let redundancy = if width > 0 && height > 0 && disp_w > 0 && disp_h > 0 {
                        let need = (disp_w as f64 / 914_400.0 * 150.0)
                            * (disp_h as f64 / 914_400.0 * 150.0);
                        (width * height) as f64 / need
                    } else {
                        0.0
                    };
                    let compressible = format == "png" || format == "jpeg";
                    MediaItem {
                        derivatives: derivs.remove(&hash).unwrap_or_default(),
                        inplace: inplaces.remove(&hash),
                        hash,
                        format,
                        bytes,
                        width,
                        height,
                        ref_fragments: refs,
                        max_disp_w_emu: disp_w,
                        max_disp_h_emu: disp_h,
                        redundancy,
                        compressible,
                    }
                },
            )
            .collect())
    }

    /// The raw bytes of one inventoried image, taken from
    /// whichever fragment the scan found it in.
    pub fn media_part_bytes(&self, media_hash: &str) -> SResult<Vec<u8>> {
        let found: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT fragment_hash, part_name FROM fragment_media WHERE media_hash=?1 LIMIT 1",
                params![media_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let (frag, part) = found.ok_or_else(|| "未找到该图片（不在任何页面片段中）".to_string())?;
        let bytes = self.file_get(&frag)?;
        let pkg = Package::load(&bytes)?;
        pkg.get(&part)
            .map(|b| b.to_vec())
            .map_err(|e| e.to_string())
    }

    /// The aggregate scan facts of one image: (format, bytes,
    /// max display w, max display h). None when the image is
    /// not in any fragment.
    fn media_aggregate(&self, media_hash: &str) -> SResult<Option<(String, i64, i64, i64)>> {
        let row = self
            .conn
            .query_row(
                "SELECT format, bytes, MAX(max_disp_w_emu), MAX(max_disp_h_emu) FROM fragment_media WHERE media_hash=?1 GROUP BY media_hash",
                params![media_hash],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .ok();
        Ok(row)
    }

    // ---------------- the derivative line (default) ----------------

    /// All registrations of one original, oldest first.
    pub fn media_derivatives(&self, orig_hash: &str) -> SResult<Vec<MediaDerivativeRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {DERIVATIVE_COLS} FROM media_derivatives WHERE orig_hash=?1 ORDER BY created_ms, tier"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![orig_hash], row_to_derivative)
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Compress one image into a registered derivative at
    /// `tier` (the derivative line — originals untouched).
    /// Idempotent per (image, tier): an existing registration
    /// is returned as-is. `Ok(None)` when the engine finds
    /// nothing to gain (the image already fits the tier) —
    /// no registration is minted for a copy that is not
    /// smaller. The derivative bytes are written to the CAS
    /// BEFORE the registration row (DESIGN §2's ordering), so
    /// a crash can only leave unreferenced bytes, never a
    /// registration pointing at nothing.
    pub fn compress_media_derivative(
        &self,
        orig_hash: &str,
        tier_s: &str,
    ) -> SResult<Option<MediaDerivativeRec>> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        if let Some(rec) = self
            .media_derivatives(orig_hash)?
            .into_iter()
            .find(|d| d.tier == tier.as_str())
        {
            return Ok(Some(rec));
        }
        self.scan_media()?;
        let (format, _bytes, disp_w, disp_h) = self
            .media_aggregate(orig_hash)?
            .ok_or_else(|| "未找到该图片（不在任何页面片段中）".to_string())?;
        if format != "png" && format != "jpeg" {
            return Err(format!("格式 {format} 不可压缩"));
        }
        let bytes = self.media_part_bytes(orig_hash)?;
        let out = compress_image_bytes(&bytes, &format, disp_w, disp_h, tier)?;
        if !out.changed {
            return Ok(None);
        }
        let derived_hash = self.file_put(&out.bytes)?;
        if derived_hash == orig_hash {
            return Ok(None);
        }
        let rec = MediaDerivativeRec {
            orig_hash: orig_hash.to_string(),
            tier: tier.as_str().to_string(),
            derived_hash,
            format: out.format.clone(),
            quality: out.quality,
            orig_bytes: bytes.len() as i64,
            derived_bytes: out.bytes.len() as i64,
            width: out.width,
            height: out.height,
            created_ms: now_ms(),
        };
        self.conn
            .execute(
                "INSERT OR REPLACE INTO media_derivatives(orig_hash, tier, derived_hash, format, quality, orig_bytes, derived_bytes, width, height, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    rec.orig_hash,
                    rec.tier,
                    rec.derived_hash,
                    rec.format,
                    rec.quality,
                    rec.orig_bytes,
                    rec.derived_bytes,
                    rec.width,
                    rec.height,
                    rec.created_ms
                ],
            )
            .map_err(db_err)?;
        Ok(Some(rec))
    }

    /// Remove one registration — the derivative line's whole
    /// rollback (DESIGN §5 乙案）: exports stop substituting
    /// the derivative immediately. The CAS bytes themselves
    /// stay: the file store has no deletion anywhere in this
    /// library (no GC exists), so they become unreferenced
    /// bytes exactly like every other superseded fragment.
    pub fn delete_media_derivative(&self, orig_hash: &str, tier_s: &str) -> SResult<bool> {
        let n = self
            .conn
            .execute(
                "DELETE FROM media_derivatives WHERE orig_hash=?1 AND tier=?2",
                params![orig_hash, tier_s],
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    // ---------------- export consumption ----------------

    /// The export consumer of the registry: every media part
    /// of an assembled package whose content hash carries a
    /// registration is replaced by the derivative (the most
    /// recently registered tier wins — tier-precise selection
    /// belongs to the export dialog's own line; a registration
    /// is the user's standing instruction to use it). A part
    /// whose derivative bytes are missing from the CAS, or
    /// whose swap fails validation, keeps its original bytes:
    /// a derivative must never break an export, and the
    /// caller's structural gate (`check_exportable`) still
    /// runs on the result. Wired at the assembly exits
    /// (local dispatch deck build, showroom deck assembly,
    /// server export build) between assembly and the gate.
    /// Returns the number of parts swapped.
    ///
    /// This is the fused form of the snapshot pair below
    /// (`media_derivative_plan` + `apply_media_derivative_plan`):
    /// the registry lookups and the swap loop live in exactly
    /// one place each, so the live path and the server's
    /// lock-free assembly path cannot drift apart.
    pub fn apply_media_derivatives(&self, pkg: &mut Package) -> SResult<usize> {
        let plan = self.media_derivative_plan(std::slice::from_ref(&*pkg))?;
        Ok(apply_media_derivative_plan(pkg, &plan))
    }

    /// Resolve the derivative registry against the content
    /// hashes of `pkgs`' parts, for a caller that must apply
    /// the swaps later without holding the store (the
    /// server's export lock segmentation, 2026-12-03): the
    /// plan is taken while the store is held, the assembly
    /// then runs lock-free, and `apply_media_derivative_plan`
    /// replays exactly the lookups this snapshot resolved.
    ///
    /// The seed set is every distinct part hash across
    /// `pkgs`, closed over the derived hashes the winning
    /// registrations point at: the swap loop re-reads each
    /// part's CURRENT bytes, so after an earlier swap
    /// rewrote a part to its derivative, a later part can
    /// present the derived hash itself as a lookup key —
    /// the plan must answer for those identically. Seed
    /// coverage is the caller's contract: media parts (the
    /// only content a registration can exist for) pass
    /// through assembly byte-identical, so seeding from the
    /// pre-assembly page packages covers every lookup the
    /// post-assembly application can make.
    pub fn media_derivative_plan(&self, pkgs: &[Package]) -> SResult<MediaDerivativePlan> {
        let mut plan = MediaDerivativePlan::default();
        // A store whose schema predates the registry (a
        // read-only handle on an old library) has no
        // derivatives by definition.
        let any: i64 =
            match self
                .conn
                .query_row("SELECT COUNT(*) FROM media_derivatives", [], |r| r.get(0))
            {
                Ok(n) => n,
                Err(_) => return Ok(plan),
            };
        if any == 0 {
            return Ok(plan);
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue: Vec<String> = Vec::new();
        for pkg in pkgs {
            for bytes in pkg.parts.values() {
                let hash = sha256_hex(bytes);
                if seen.insert(hash.clone()) {
                    queue.push(hash);
                }
            }
        }
        while let Some(hash) = queue.pop() {
            let rec: Option<MediaDerivativeRec> = self
                .conn
                .query_row(
                    &format!(
                        "SELECT {DERIVATIVE_COLS} FROM media_derivatives WHERE orig_hash=?1 ORDER BY created_ms DESC, CAST(tier AS INTEGER) DESC LIMIT 1"
                    ),
                    params![hash],
                    row_to_derivative,
                )
                .ok();
            let entry = match rec {
                None => None,
                Some(rec) => {
                    if seen.insert(rec.derived_hash.clone()) {
                        queue.push(rec.derived_hash.clone());
                    }
                    // A derivative whose bytes are missing
                    // from the CAS resolves to a None payload:
                    // the application keeps the original,
                    // exactly the live path's failed-read arm.
                    let bytes = self.file_get(&rec.derived_hash).ok();
                    Some((rec.derived_hash, rec.format, bytes))
                }
            };
            plan.entries.insert(hash, entry);
        }
        Ok(plan)
    }
}

/// The registry resolved against a fixed set of content
/// hashes at a point in time (see
/// `Store::media_derivative_plan`): orig_hash → the winning
/// registration as (derived_hash, format, derivative bytes),
/// where a None value is a hash that was looked up and has
/// no registration, and a None payload inside a registration
/// is a CAS read that failed at snapshot time. A hash
/// absent from the map was never seeded and reads the same
/// as no registration.
#[derive(Debug, Clone, Default)]
pub struct MediaDerivativePlan {
    entries: HashMap<String, Option<(String, String, Option<Vec<u8>>)>>,
}

/// Apply a derivative plan to an assembled package: the
/// swap loop of `Store::apply_media_derivatives` with its
/// store reads replaced by plan lookups, so it can run
/// after the store has been released. Every skip rule is
/// the live path's own — no registration, a registration
/// pointing at the part's own hash, missing derivative
/// bytes, a failed swap: the original bytes stay. Returns
/// the number of parts swapped.
pub fn apply_media_derivative_plan(pkg: &mut Package, plan: &MediaDerivativePlan) -> usize {
    let names: Vec<String> = pkg.parts.keys().cloned().collect();
    let mut swapped = 0usize;
    for name in names {
        let Some(bytes) = pkg.parts.get(&name).cloned() else {
            continue;
        };
        let hash = sha256_hex(&bytes);
        let Some(Some((derived_hash, format, derived))) = plan.entries.get(&hash) else {
            continue;
        };
        if derived_hash == &hash {
            continue;
        }
        let Some(derived) = derived else {
            continue;
        };
        if let Ok(n) = swap_media_parts(pkg, &hash, derived, format) {
            swapped += n;
        }
    }
    swapped
}

// ---------------- the original line (explicit, irreversible) ----------------

/// What `compress_media_original` would do to one image,
/// computed before anything is written — the confirmation
/// dialog's data (压前受影响范围）. Counts are plan-level:
/// a page the engine later finds already at target is
/// skipped at execution and reported in the outcome's
/// `pages_skipped_noop`, so treat `page_count` as an upper
/// bound.
#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalImpact {
    pub media_hash: String,
    pub tier: String,
    pub page_count: i64,
    /// Draft / working versions whose fragments and page
    /// sequences will be rewritten in place (they are the
    /// mutable working faces; rewriting them is their normal
    /// edit path).
    pub draft_versions: i64,
    /// Published-class versions (normal / recalled /
    /// rejected) referencing an affected page. NEVER
    /// rewritten — the count is informational: these keep
    /// resolving the original page.
    pub published_versions: i64,
    /// New unnumbered working drafts that will be seeded so
    /// renditions whose current published head carries an
    /// affected page gain a working face with the compressed
    /// page.
    pub seeded_drafts: i64,
    /// True when no published-class version references any
    /// affected page: each old entity then retires into the
    /// new entity's variant list with an alias, merge-style.
    pub full_migration: bool,
    /// Rendition labels that need a working state but cannot
    /// take one (reason included in each string).
    pub blocked_renditions: Vec<String>,
    pub pages: Vec<MediaOriginalPageImpact>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalPageImpact {
    pub page_id: String,
    pub title: String,
    pub draft_versions: i64,
    pub published_versions: i64,
    pub full_migration: bool,
    pub blocked: Vec<String>,
    pub notes: Vec<String>,
}

/// The result of one original-line compression.
#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalOutcome {
    pub media_hash: String,
    /// Content hash of the compressed image (uniform across
    /// pages: every fragment is compressed against the same
    /// global largest display size, so one input yields one
    /// output).
    pub new_media_hash: String,
    pub tier: String,
    pub pages_migrated: i64,
    pub pages_skipped_noop: i64,
    pub draft_versions_rewritten: i64,
    pub drafts_seeded: i64,
    pub entities_retired: i64,
    pub published_versions_untouched: i64,
}

#[derive(Debug, Clone)]
struct VersionHit {
    version_id: String,
    rendition_id: String,
    status: String,
    unit_name: String,
}

impl VersionHit {
    fn mutable(&self) -> bool {
        self.status == "draft" || self.status == "working"
    }
}

#[derive(Debug, Clone)]
struct SeedPlan {
    rendition_id: String,
    source_version_id: String,
}

#[derive(Debug, Clone)]
struct PagePlan {
    page_id: String,
    title: String,
    frag_hash: String,
    fp: String,
    desc: String,
    text_fp: String,
    loose_fp: String,
    created_ms: i64,
    hits: Vec<VersionHit>,
    blocked: Vec<String>,
    notes: Vec<String>,
    // Execution products (build plans only).
    noop: bool,
    new_hash: String,
    new_fp: String,
    new_id: String,
    resolved_id: String,
    insert_entity: bool,
    new_text_fp: String,
    new_loose_fp: String,
}

struct OriginalPlan {
    orig_bytes: i64,
    pages: Vec<PagePlan>,
    seeds: Vec<SeedPlan>,
    engine: Option<CompressedImage>,
    new_media_hash: String,
}

impl Store {
    /// Every version whose page sequence references a page:
    /// the `page_ref_slots` scan widened with the version's
    /// status and rendition, trash overlay NOT applied (a
    /// trashed version is restorable, so the migration must
    /// keep it consistent too).
    fn media_version_hits(&self, page_id: &str) -> SResult<Vec<VersionHit>> {
        let pat = format!("%\"id\":\"{page_id}\"%");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT v.id, v.rendition_id, v.status, v.pages_json, u.name \
                 FROM versions v \
                 JOIN renditions r ON r.id = v.rendition_id \
                 JOIN units u ON u.id = r.unit_id \
                 WHERE v.pages_json LIKE ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![pat], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (version_id, rendition_id, status, pages_json, unit_name) = row.map_err(db_err)?;
            let pages: Vec<PageInfo> = serde_json::from_str(&pages_json).unwrap_or_default();
            if pages.iter().any(|p| p.id == page_id) {
                out.push(VersionHit {
                    version_id,
                    rendition_id,
                    status,
                    unit_name,
                });
            }
        }
        Ok(out)
    }

    /// Plan an original-line compression. With `build` set,
    /// the compressed page packages are also produced (their
    /// CAS writes are the plan's only side effect — content
    /// addressed and idempotent, they commit nothing).
    fn plan_original(
        &self,
        media_hash: &str,
        tier: MediaTier,
        build: bool,
    ) -> SResult<OriginalPlan> {
        self.scan_media()?;
        let (format, orig_bytes, disp_w, disp_h) = self
            .media_aggregate(media_hash)?
            .ok_or_else(|| "未找到该图片（不在任何页面片段中）".to_string())?;
        if format != "png" && format != "jpeg" {
            return Err(format!("格式 {format} 不可压缩"));
        }
        let frags: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT fragment_hash FROM fragment_media WHERE media_hash=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![media_hash], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(db_err)?);
            }
            out
        };
        let mut pages: Vec<PagePlan> = Vec::new();
        for frag in &frags {
            let row: Option<(String, String, String, String, String, String, String, i64)> =
                self.conn
                    .query_row(
                        "SELECT id, fp, hash, title, desc, text_fp, loose_fp, created_ms FROM pages WHERE hash=?1",
                        params![frag],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                            ))
                        },
                    )
                    .ok();
            if let Some((id, fp, hash, title, desc, text_fp, loose_fp, created_ms)) = row {
                pages.push(PagePlan {
                    page_id: id,
                    title,
                    frag_hash: hash,
                    fp,
                    desc,
                    text_fp,
                    loose_fp,
                    created_ms,
                    hits: Vec::new(),
                    blocked: Vec::new(),
                    notes: Vec::new(),
                    noop: false,
                    new_hash: String::new(),
                    new_fp: String::new(),
                    new_id: String::new(),
                    resolved_id: String::new(),
                    insert_entity: false,
                    new_text_fp: String::new(),
                    new_loose_fp: String::new(),
                });
            }
        }
        if pages.is_empty() {
            return Err("该图片只存在于未实体化的版本片段中，原件压缩按页迁移，无法处理".into());
        }
        for p in pages.iter_mut() {
            p.hits = self.media_version_hits(&p.page_id)?;
        }
        let seeds = self.plan_original_seeds(&mut pages)?;
        let (engine, new_media_hash) = if build {
            let bytes = self.media_part_bytes(media_hash)?;
            let out = compress_image_bytes(&bytes, &format, disp_w, disp_h, tier)?;
            let hash = sha256_hex(&out.bytes);
            (Some(out), hash)
        } else {
            (None, String::new())
        };
        if build {
            let out = engine.as_ref().expect("engine built with build=true");
            for p in pages.iter_mut() {
                if !out.changed {
                    p.noop = true;
                    continue;
                }
                let frag_bytes = self.file_get(&p.frag_hash)?;
                let mut pkg = Package::load(&frag_bytes)?;
                if swap_media_parts(&mut pkg, media_hash, &out.bytes, &out.format)? == 0 {
                    p.noop = true;
                    continue;
                }
                let new_bytes = pkg.to_bytes()?;
                p.new_hash = self.file_put(&new_bytes)?;
                let slide_part = slides(&pkg)?
                    .first()
                    .ok_or_else(|| "页面片段缺少幻灯片".to_string())?
                    .part
                    .clone();
                p.new_fp = crate::pptx::page_fingerprint(&pkg, &slide_part);
                p.new_id = page_id_for_fp(&p.new_fp);
                if p.new_id == p.page_id {
                    p.noop = true;
                    continue;
                }
                p.new_text_fp = page_text_fp(&new_bytes);
                p.new_loose_fp = page_loose_fp(&new_bytes);
                match self.get_page(&p.new_id)? {
                    Some(rec) if rec.id == p.page_id => {
                        // The compressed content was once
                        // merged into this very page as a
                        // variant: the new id only reaches it
                        // through that alias, whose live
                        // package is the UNcompressed one.
                        // Landing here would silently keep
                        // the original bytes — skip the page
                        // instead (its impact stays visible).
                        p.noop = true;
                        continue;
                    }
                    Some(rec) => {
                        p.resolved_id = rec.id.clone();
                        p.insert_entity = false;
                    }
                    None => {
                        p.resolved_id = p.new_id.clone();
                        p.insert_entity = true;
                    }
                }
            }
        }
        Ok(OriginalPlan {
            orig_bytes,
            pages,
            seeds,
            engine,
            new_media_hash,
        })
    }

    /// Rendition-level seed planning: a rendition whose
    /// published versions carry an affected page but whose
    /// working faces do not gets ONE seeded working draft
    /// (from its newest published version carrying such a
    /// page), shared by every affected page of the rendition.
    /// Renditions that cannot take a working draft — one
    /// already exists without the page, or a numbered draft
    /// is the head — are reported on the affected pages as
    /// blocked, with the reason; renditions whose current
    /// published head no longer carries the page are noted
    /// as historical-only (their history keeps the original,
    /// which is the point of history).
    fn plan_original_seeds(&self, pages: &mut [PagePlan]) -> SResult<Vec<SeedPlan>> {
        let mut rids: Vec<String> = Vec::new();
        for p in pages.iter() {
            for h in &p.hits {
                if !rids.contains(&h.rendition_id) {
                    rids.push(h.rendition_id.clone());
                }
            }
        }
        let mut seeds = Vec::new();
        for rid in &rids {
            let any_immutable = pages.iter().any(|p| {
                p.hits
                    .iter()
                    .any(|h| &h.rendition_id == rid && !h.mutable())
            });
            if !any_immutable {
                continue;
            }
            let any_mutable = pages
                .iter()
                .any(|p| p.hits.iter().any(|h| &h.rendition_id == rid && h.mutable()));
            if any_mutable {
                continue;
            }
            let label = {
                let unit = pages
                    .iter()
                    .flat_map(|p| p.hits.iter())
                    .find(|h| &h.rendition_id == rid)
                    .map(|h| h.unit_name.clone())
                    .unwrap_or_default();
                let lang = self.get_rendition(rid).map(|r| r.lang).unwrap_or_default();
                format!("《{unit}》{lang}")
            };
            let live = self.list_versions(rid)?;
            let Some(src) = live.iter().find(|v| v.status == "normal").cloned() else {
                // No live published head at all (only
                // recalled / rejected history): nothing to
                // seed from, history keeps the original.
                for p in pages.iter_mut() {
                    if p.hits
                        .iter()
                        .any(|h| &h.rendition_id == rid && !h.mutable())
                    {
                        p.notes.push(format!(
                            "{label}：仅历史版本引用，现行版本已不含此页，历史原件保留"
                        ));
                    }
                }
                continue;
            };
            let carried: Vec<usize> = pages
                .iter()
                .enumerate()
                .filter(|(_, p)| src.pages.iter().any(|sp| sp.id == p.page_id))
                .map(|(i, _)| i)
                .collect();
            if carried.is_empty() {
                for p in pages.iter_mut() {
                    if p.hits
                        .iter()
                        .any(|h| &h.rendition_id == rid && !h.mutable())
                    {
                        p.notes.push(format!(
                            "{label}：仅历史版本引用，现行版本已不含此页，历史原件保留"
                        ));
                    }
                }
                continue;
            }
            if self.working_version(rid)?.is_some() {
                for &i in &carried {
                    pages[i]
                        .blocked
                        .push(format!("{label}：已有未定号草稿且不含此页，无法另建工作态"));
                }
                continue;
            }
            match self.latest_version(rid)? {
                Some(head) if head.status == "normal" => {
                    seeds.push(SeedPlan {
                        rendition_id: rid.clone(),
                        source_version_id: src.id.clone(),
                    });
                }
                _ => {
                    for &i in &carried {
                        pages[i]
                            .blocked
                            .push(format!("{label}：已有草稿版本在先，无法建立未定号草稿"));
                    }
                }
            }
        }
        Ok(seeds)
    }

    /// The pre-compression impact report (see
    /// `MediaOriginalImpact`). Read-only.
    pub fn media_original_impact(
        &self,
        media_hash: &str,
        tier_s: &str,
    ) -> SResult<MediaOriginalImpact> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        let plan = self.plan_original(media_hash, tier, false)?;
        let mut draft_ids: HashSet<&str> = HashSet::new();
        let mut published_ids: HashSet<&str> = HashSet::new();
        let mut blocked_all: Vec<String> = Vec::new();
        let mut page_impacts = Vec::new();
        for p in &plan.pages {
            let mut d = 0i64;
            let mut b = 0i64;
            for h in &p.hits {
                if h.mutable() {
                    d += 1;
                    draft_ids.insert(h.version_id.as_str());
                } else {
                    b += 1;
                    published_ids.insert(h.version_id.as_str());
                }
            }
            for s in &p.blocked {
                if !blocked_all.contains(s) {
                    blocked_all.push(s.clone());
                }
            }
            page_impacts.push(MediaOriginalPageImpact {
                page_id: p.page_id.clone(),
                title: p.title.clone(),
                draft_versions: d,
                published_versions: b,
                full_migration: b == 0,
                blocked: p.blocked.clone(),
                notes: p.notes.clone(),
            });
        }
        Ok(MediaOriginalImpact {
            media_hash: media_hash.to_string(),
            tier: tier.as_str().to_string(),
            page_count: plan.pages.len() as i64,
            draft_versions: draft_ids.len() as i64,
            published_versions: published_ids.len() as i64,
            seeded_drafts: plan.seeds.len() as i64,
            full_migration: published_ids.is_empty(),
            blocked_renditions: blocked_all,
            pages: page_impacts,
        })
    }

    /// Compress one image IN PLACE (the original line —
    /// IRREVERSIBLE, kept at the user's explicit request;
    /// nothing calls this by default). The final semantics,
    /// exactly as executed:
    ///
    ///   * A new page entity is registered for each affected
    ///     page's compressed fragment (identity derives from
    ///     the new fingerprint, as always).
    ///   * DRAFT and WORKING versions referencing an affected
    ///     page are rewritten in place — page sequence (ids
    ///     and fingerprints) and fragment materialization
    ///     together — the same in-place edit those faces
    ///     accept from every other working-surface operation.
    ///     Legacy (never entity-split) draft fragments get
    ///     the media swap inside their own fragment instead.
    ///   * PUBLISHED-class versions (normal / recalled /
    ///     rejected) are NEVER rewritten — neither their page
    ///     sequence nor their fragment bytes. They keep
    ///     resolving the original page entity.
    ///   * A rendition whose published head carries an
    ///     affected page but which has no working face
    ///     carrying it gains a seeded unnumbered working
    ///     draft (the `seed_working_draft` birth shape) whose
    ///     sequence carries the compressed page — the
    ///     rendition's current working pointer thus lands on
    ///     the compressed content while its published history
    ///     stands untouched. Renditions that cannot take a
    ///     working draft are skipped and reported by
    ///     `media_original_impact` as blocked.
    ///   * When NO published-class version references an
    ///     affected page, the migration completes merge-style:
    ///     the old entity's record moves into the new
    ///     entity's variant list (the original page survives
    ///     as a restorable historical variant), an alias
    ///     points the old id at the new entity, and aliases /
    ///     variants / binding page hints that named the old
    ///     entity follow. Index commits are history and are
    ///     never rewritten by either branch — their excerpt
    ///     tokens keep naming the old id, which resolves
    ///     through the alias after a full migration and
    ///     through the still-live original entity otherwise.
    ///   * Binding page-id hints follow the versions that
    ///     were rewritten; hints naming a fully migrated page
    ///     follow the alias.
    ///
    /// Atomicity: every database change lands in ONE
    /// transaction (any failure rolls the whole migration
    /// back); CAS writes (new page packages, rebuilt draft
    /// fragments) happen before it and are content-addressed,
    /// so a rolled-back migration leaves only unreferenced
    /// bytes, never a dangling reference. The original image
    /// bytes themselves remain in the CAS and in every
    /// untouched fragment — "irreversible" here means no
    /// operation re-points the migrated references back, not
    /// that the bytes are destroyed.
    pub fn compress_media_original(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
    ) -> SResult<MediaOriginalOutcome> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        let plan = self.plan_original(media_hash, tier, true)?;
        let engine = plan.engine.as_ref().expect("engine built with build=true");
        let active: Vec<&PagePlan> = plan.pages.iter().filter(|p| !p.noop).collect();
        let mut published_ids: HashSet<&str> = HashSet::new();
        for p in &plan.pages {
            for h in &p.hits {
                if !h.mutable() {
                    published_ids.insert(h.version_id.as_str());
                }
            }
        }
        let mut outcome = MediaOriginalOutcome {
            media_hash: media_hash.to_string(),
            new_media_hash: plan.new_media_hash.clone(),
            tier: tier.as_str().to_string(),
            pages_migrated: 0,
            pages_skipped_noop: (plan.pages.len() - active.len()) as i64,
            draft_versions_rewritten: 0,
            drafts_seeded: 0,
            entities_retired: 0,
            published_versions_untouched: published_ids.len() as i64,
        };
        if active.is_empty() {
            return Ok(outcome);
        }
        let active_map: HashMap<&str, &PagePlan> =
            active.iter().map(|p| (p.page_id.as_str(), *p)).collect();

        // ---- precompute version rewrites (CAS writes only) ----
        struct Rewrite {
            version_id: String,
            pages_json: Option<String>,
            frag_hash: String,
        }
        let mut rewrites: Vec<Rewrite> = Vec::new();
        let mut binding_updates: Vec<(String, String, String)> = Vec::new();
        let mut mutable_ids: Vec<String> = Vec::new();
        for p in &active {
            for h in &p.hits {
                if h.mutable() && !mutable_ids.contains(&h.version_id) {
                    mutable_ids.push(h.version_id.clone());
                }
            }
        }
        for vid in &mutable_ids {
            let ver = self.get_version(vid)?;
            let entity_backed = !ver.pages.is_empty() && ver.pages.iter().all(|p| !p.id.is_empty());
            if entity_backed {
                let mut singles = self.version_page_packages(&ver)?;
                let mut new_pages = ver.pages.clone();
                let mut touched = false;
                for (i, info) in new_pages.iter_mut().enumerate() {
                    if let Some(pp) = active_map.get(info.id.as_str()) {
                        singles[i] = Package::load(&self.file_get(&pp.new_hash)?)?;
                        info.id = pp.resolved_id.clone();
                        info.fp = pp.new_fp.clone();
                        binding_updates.push((
                            vid.clone(),
                            pp.page_id.clone(),
                            pp.resolved_id.clone(),
                        ));
                        touched = true;
                    }
                }
                if !touched {
                    continue;
                }
                let frag = crate::pptx::reassemble(&singles)?;
                let frag_hash = self.file_put(&frag.to_bytes()?)?;
                rewrites.push(Rewrite {
                    version_id: vid.clone(),
                    pages_json: Some(serde_json::to_string(&new_pages).unwrap_or_default()),
                    frag_hash,
                });
            } else {
                if ver.fragment_hash.is_empty() {
                    continue;
                }
                let bytes = self.file_get(&ver.fragment_hash)?;
                let mut pkg = Package::load(&bytes)?;
                if swap_media_parts(&mut pkg, media_hash, &engine.bytes, &engine.format)? == 0 {
                    continue;
                }
                let frag_hash = self.file_put(&pkg.to_bytes()?)?;
                rewrites.push(Rewrite {
                    version_id: vid.clone(),
                    pages_json: None,
                    frag_hash,
                });
            }
        }

        // ---- precompute seeded drafts (CAS writes only) ----
        struct SeedInsert {
            rendition_id: String,
            basis_revision: i64,
            pages_json: String,
            text_all: String,
            scripts_json: String,
            frag_hash: String,
            page_count: i64,
            lang: String,
        }
        let mut seed_inserts: Vec<SeedInsert> = Vec::new();
        for seed in &plan.seeds {
            let src = self.get_version(&seed.source_version_id)?;
            let mut singles = self.version_page_packages(&src)?;
            let mut new_pages = src.pages.clone();
            for (i, info) in new_pages.iter_mut().enumerate() {
                if let Some(pp) = active_map.get(info.id.as_str()) {
                    singles[i] = Package::load(&self.file_get(&pp.new_hash)?)?;
                    info.id = pp.resolved_id.clone();
                    info.fp = pp.new_fp.clone();
                }
            }
            let frag = crate::pptx::reassemble(&singles)?;
            let frag_hash = self.file_put(&frag.to_bytes()?)?;
            let text_all: String = self
                .conn
                .query_row(
                    "SELECT text_all FROM versions WHERE id=?1",
                    params![src.id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            // Birth language stamp (per-version language
            // model, user ruling 2026-12-03): the seeded
            // draft follows the language of the source
            // version it was seeded from — decision point
            // 4, the same read as seed_working_draft's
            // src.lang (src above is that source version's
            // VersionRec). Fallback chain: an empty source
            // lang falls back to the rendition's birth
            // language (read directly here; the
            // store_units helper is module-private); if
            // that is empty too the stamp stays empty and
            // the Store::open backfill heals it — never a
            // wrong language.
            let birth_lang = if src.lang.is_empty() {
                self.get_rendition(&seed.rendition_id)
                    .map(|r| r.lang)
                    .unwrap_or_default()
            } else {
                src.lang.clone()
            };
            seed_inserts.push(SeedInsert {
                rendition_id: seed.rendition_id.clone(),
                basis_revision: src.basis_revision,
                pages_json: serde_json::to_string(&new_pages).unwrap_or_default(),
                text_all,
                scripts_json: serde_json::to_string(&src.scripts).unwrap_or_default(),
                frag_hash,
                page_count: new_pages.len() as i64,
                lang: birth_lang,
            });
        }

        // Alias targets of fully migrating pages, resolved
        // through any same-operation retirement so aliases
        // never chain (the merge invariant).
        let retire_target: HashMap<String, String> = active
            .iter()
            .filter(|p| p.hits.iter().all(|h| h.mutable()))
            .map(|p| (p.page_id.clone(), p.resolved_id.clone()))
            .collect();
        let final_target = |id: &str| -> String {
            let mut cur = id.to_string();
            let mut guard = 0;
            while let Some(next) = retire_target.get(&cur) {
                if *next == cur {
                    break;
                }
                cur = next.clone();
                guard += 1;
                if guard > 16 {
                    break;
                }
            }
            cur
        };

        // ---- the one transaction ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for p in &active {
            if p.insert_entity {
                tx.execute(
                    "INSERT OR IGNORE INTO pages(id, fp, hash, title, desc, text_fp, loose_fp, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        p.new_id,
                        p.new_fp,
                        p.new_hash,
                        p.title,
                        p.desc,
                        p.new_text_fp,
                        p.new_loose_fp,
                        p.created_ms
                    ],
                )
                .map_err(db_err)?;
            }
        }
        for rw in &rewrites {
            match &rw.pages_json {
                Some(pj) => {
                    tx.execute(
                        "UPDATE versions SET pages_json=?2, fragment_hash=?3 WHERE id=?1",
                        params![rw.version_id, pj, rw.frag_hash],
                    )
                    .map_err(db_err)?;
                }
                None => {
                    tx.execute(
                        "UPDATE versions SET fragment_hash=?2 WHERE id=?1",
                        params![rw.version_id, rw.frag_hash],
                    )
                    .map_err(db_err)?;
                }
            }
            outcome.draft_versions_rewritten += 1;
        }
        for (vid, old, new) in &binding_updates {
            if old == new {
                continue;
            }
            tx.execute(
                "UPDATE page_bindings SET from_page_id=?3 WHERE from_page_id=?2 AND from_version_id=?1",
                params![vid, old, new],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE page_bindings SET to_page_id=?3 WHERE to_page_id=?2 AND to_version_id=?1",
                params![vid, old, new],
            )
            .map_err(db_err)?;
        }
        for s in &seed_inserts {
            tx.execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, text_all, status, scripts_json, lang) VALUES(?1,?2,'',-1,-1,-1,?3,?4,'',?5,?6,?7,?8,?9,'working',?10,?11)",
                params![
                    new_id("ver"),
                    s.rendition_id,
                    s.basis_revision,
                    author,
                    now_ms(),
                    s.frag_hash,
                    s.page_count,
                    s.pages_json,
                    s.text_all,
                    s.scripts_json,
                    s.lang
                ],
            )
            .map_err(db_err)?;
            outcome.drafts_seeded += 1;
        }
        for p in &active {
            if !p.hits.iter().all(|h| h.mutable()) {
                continue;
            }
            let target = final_target(&p.resolved_id);
            let origin = p
                .hits
                .first()
                .map(|h| h.unit_name.clone())
                .unwrap_or_default();
            tx.execute(
                "INSERT INTO page_variants(id, page_id, fp, hash, title, desc, origin, created_ms, text_fp, loose_fp, orig_created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    new_id("pgv"),
                    target,
                    p.fp,
                    p.frag_hash,
                    p.title,
                    p.desc,
                    origin,
                    now_ms(),
                    p.text_fp,
                    p.loose_fp,
                    p.created_ms
                ],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE page_variants SET page_id=?2 WHERE page_id=?1",
                params![p.page_id, target],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE page_aliases SET winner_id=?2 WHERE winner_id=?1",
                params![p.page_id, target],
            )
            .map_err(db_err)?;
            tx.execute(
                "INSERT INTO page_aliases(loser_id, winner_id, author, created_ms, note) VALUES(?1,?2,?3,?4,?5)",
                params![p.page_id, target, author, now_ms(), "媒体压缩：原件迁移"],
            )
            .map_err(db_err)?;
            tx.execute("DELETE FROM pages WHERE id=?1", params![p.page_id])
                .map_err(db_err)?;
            tx.execute(
                "UPDATE page_bindings SET from_page_id=?2 WHERE from_page_id=?1",
                params![p.page_id, target],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE page_bindings SET to_page_id=?2 WHERE to_page_id=?1",
                params![p.page_id, target],
            )
            .map_err(db_err)?;
            outcome.entities_retired += 1;
        }
        tx.execute(
            "INSERT OR REPLACE INTO media_inplace_log(orig_hash, new_hash, tier, quality, orig_bytes, new_bytes, created_ms, author) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                media_hash,
                plan.new_media_hash,
                tier.as_str(),
                engine.quality,
                plan.orig_bytes,
                engine.bytes.len() as i64,
                now_ms(),
                author
            ],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        outcome.pages_migrated = active.len() as i64;
        Ok(outcome)
    }
}
