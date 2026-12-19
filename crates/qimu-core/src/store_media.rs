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
//!     `Store::media_derivative_plan` when a tier is requested).
//!   * ORIGINAL (kept at the user's explicit request beside
//!     the derivative line): the image bytes inside page
//!     content packages are rewritten in place through the
//!     canonical content-edit chain. It changes shared page content, so
//!     it lives behind its own entry points
//!     (`media_original_impact` /
//!     `compress_media_original`) and nothing defaults into
//!     it. A page entity is one global shared object, so the
//!     rewrite moves the entity's content record and every
//!     referencing version — draft and formal alike —
//!     presents the compressed image afterwards (see
//!     `compress_media_original`'s contract).
//!
//! The library has no per-image asset layer (DESIGN §1):
//! images live as parts inside page content packages, so the
//! inventory is derived by scanning those packages and
//! aggregating parts by content SHA-256. The scan sources
//! are the canonical page contents
//! (`module_page_contents.content_hash` — the canonical
//! material store); the legacy sources (old `pages` rows and
//! never-entity-split `versions` fragments) were retired
//! with the old model (VG item 22, line VO). The scan is
//! cached per fragment in `fragment_media`, keyed by the
//! fragment's CAS hash — a content address, so a cache row
//! can never go stale: a changed fragment is a different
//! hash and is scanned fresh, a vanished fragment's rows are
//! pruned.

use crate::auth::now_ms;
use crate::pptx::{
    described_part, parse_rels, parse_xml, rels_xml, resolve_target, serialize_xml, slides, Package,
};
use crate::store::*;
use craft_xml::{El, Local, Node};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

// ---------------- tiers & records ----------------

/// A validated custom target density.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomPpi(u16);

impl CustomPpi {
    pub const MIN: u16 = 72;
    pub const MAX: u16 = 600;

    pub const fn new(ppi: u16) -> Option<Self> {
        if ppi >= Self::MIN && ppi <= Self::MAX { Some(Self(ppi)) } else { None }
    }

    pub const fn get(self) -> u16 { self.0 }

    fn parse(value: &str) -> Option<Self> {
        let digits = value.strip_prefix("custom:")?;
        if !(2..=3).contains(&digits.len()) || digits.starts_with('0')
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Self::new(digits.parse().ok()?)
    }
}

/// Target PPI paired with bounded JPEG encoder quality. Never upscales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTier {
    Ppi220,
    Ppi150,
    Ppi96,
    Custom(CustomPpi),
}

impl MediaTier {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "220" => Some(Self::Ppi220),
            "150" => Some(Self::Ppi150),
            "96" => Some(Self::Ppi96),
            _ => CustomPpi::parse(s).map(Self::Custom),
        }
    }

    /// Existing preset keys and custom keys remain distinct.
    pub fn cache_key(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Ppi220 => "220".into(),
            Self::Ppi150 => "150".into(),
            Self::Ppi96 => "96".into(),
            Self::Custom(ppi) => format!("custom:{}", ppi.get()).into(),
        }
    }

    pub fn ppi(self) -> i64 {
        match self {
            Self::Ppi220 => 220,
            Self::Ppi150 => 150,
            Self::Ppi96 => 96,
            Self::Custom(ppi) => i64::from(ppi.get()),
        }
    }

    pub fn jpeg_quality(self) -> u8 {
        match self {
            Self::Ppi220 => 85,
            Self::Ppi150 => 80,
            Self::Ppi96 => 75,
            Self::Custom(ppi) => match ppi.get() {
                ..=96 => 75,
                n @ 97..=150 => 75 + ((n - 96) * 5 / 54) as u8,
                n @ 151..=220 => 80 + ((n - 150) * 5 / 70) as u8,
                _ => 85,
            },
        }
    }
}

/// The default preserves the rendered source bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportImageQuality {
    #[default]
    Original,
    Ppi220,
    Ppi150,
    Ppi96,
    Custom(CustomPpi),
}

impl ExportImageQuality {
    pub fn custom(ppi: u16) -> Option<Self> {
        CustomPpi::new(ppi).map(Self::Custom)
    }

    pub fn tier(self) -> Option<MediaTier> {
        match self {
            Self::Original => None,
            Self::Ppi220 => Some(MediaTier::Ppi220),
            Self::Ppi150 => Some(MediaTier::Ppi150),
            Self::Ppi96 => Some(MediaTier::Ppi96),
            Self::Custom(ppi) => Some(MediaTier::Custom(ppi)),
        }
    }
}

impl std::str::FromStr for ExportImageQuality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "original" { return Ok(Self::Original); }
        match MediaTier::parse(s) {
            Some(MediaTier::Ppi220) => Ok(Self::Ppi220),
            Some(MediaTier::Ppi150) => Ok(Self::Ppi150),
            Some(MediaTier::Ppi96) => Ok(Self::Ppi96),
            Some(MediaTier::Custom(ppi)) => Ok(Self::Custom(ppi)),
            None => Err(format!(
                "expected original, 220, 150, 96, or custom:<ppi> ({}–{})",
                CustomPpi::MIN, CustomPpi::MAX,
            )),
        }
    }
}

impl Serialize for ExportImageQuality {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let key = self.tier().map_or_else(|| "original".into(), MediaTier::cache_key);
        serializer.serialize_str(key.as_ref())
    }
}

impl<'de> Deserialize<'de> for ExportImageQuality {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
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
    /// Page entities whose canonical content package's
    /// closure contains the image — the referencing page
    /// count. Layout/master images count every page whose
    /// scaffold carries them — the closure fact, stated on
    /// the tin. Every entity counts, referenced or not:
    /// content lives on the entity, and the material layer's
    /// standing rule is that no reference class (working,
    /// published, trash-held) is invisible to the inventory.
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
    pub compressible: bool, // JPEG only; preserve PNG pixels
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
pub(crate) fn target_dims(
    w: i64,
    h: i64,
    disp_w_emu: i64,
    disp_h_emu: i64,
    ppi: i64,
) -> (i64, i64) {
    if w <= 0 || h <= 0 || disp_w_emu <= 0 || disp_h_emu <= 0 {
        return (w, h);
    }
    let (w, h) = (w as u128, h as u128);
    let ppi = ppi.max(1) as u128;
    let tw = (disp_w_emu as u128 * ppi).div_ceil(914_400).clamp(1, w);
    let th = (disp_h_emu as u128 * ppi).div_ceil(914_400).clamp(1, h);
    // Use the larger ratio; otherwise a stretched image can fall below
    // the requested PPI on one axis. Round up without floating-point
    // error so cached geometry matches a fresh encode.
    if tw * h >= th * w {
        (tw as i64, (h * tw).div_ceil(w) as i64)
    } else {
        ((w * th).div_ceil(h) as i64, th as i64)
    }
}

#[path = "store_media_image_kind.rs"]
mod image_kind;
pub use image_kind::{classify_media_image, MediaImageKind};

fn derivative_satisfies(bytes: &[u8], format: &str, width: i64, height: i64) -> bool {
    image_dimensions(bytes, format).is_some_and(|(w, h)| w >= width && h >= height)
}

/// The JPEG encoder does not carry camera rotation or color profiles
/// forward. Preserve such JPEGs, even if a legacy cache entry exists.
fn jpeg_requires_metadata(input: &[u8]) -> bool {
    use image::ImageDecoder;
    // APP1 (EXIF/XMP) and APP2 (ICC). Only walk header segments;
    // do not scan or parse the entropy-coded image data.
    let mut at = 2;
    while input.get(at) == Some(&0xff) {
        at += 1;
        while input.get(at) == Some(&0xff) {
            at += 1;
        }
        let Some(&marker) = input.get(at) else { break };
        at += 1;
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let Some(size) = input.get(at..at + 2) else { break };
        let size = u16::from_be_bytes([size[0], size[1]]) as usize;
        if size < 2 {
            break;
        }
        let Some(segment) = input.get(at + 2..at + size) else { break };
        if (marker == 0xe2 && segment.starts_with(b"ICC_PROFILE\0"))
            || (marker == 0xe1 && segment.starts_with(b"http://ns.adobe.com/xap/1.0/\0"))
        {
            return true;
        }
        if marker == 0xe1 && segment.starts_with(b"Exif\0\0") {
            let Ok(mut decoder) = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(input))
            else {
                return true;
            };
            if !matches!(decoder.orientation(), Ok(image::metadata::Orientation::NoTransforms)) {
                return true;
            }
        }
        at += size;
    }
    false
}

/// Only downscale JPEG photos. Keep every PNG byte-for-byte: opacity and
/// dimensions do not distinguish a photo from a screenshot, QR code or
/// technical drawing. This also preserves alpha, color depth and APNG frames.
pub fn compress_image_bytes(
    input: &[u8],
    format: &str,
    disp_w_emu: i64,
    disp_h_emu: i64,
    tier: MediaTier,
) -> Result<CompressedImage, String> {
    if format != "png" && format != "jpeg" {
        return Err(format!("格式 {format} 不在可压缩范围内"));
    }
    let (w, h) = image_dimensions(input, format).ok_or_else(|| "无法读取图片尺寸".to_string())?;
    let unchanged = || CompressedImage {
        bytes: input.to_vec(),
        format: format.to_string(),
        quality: 0,
        width: w,
        height: h,
        changed: false,
    };
    let (tw, th) = target_dims(w, h, disp_w_emu, disp_h_emu, tier.ppi());
    // Re-encoding an already fitting image just buys generation loss.
    if format == "png" || (tw, th) == (w, h) {
        return Ok(unchanged());
    }
    let (_, Some(img)) = image_kind::inspect_media_image(input, format) else {
        return Ok(unchanged());
    };
    let rgb = img
        .resize_exact(tw as u32, th as u32, image::imageops::FilterType::Lanczos3)
        .into_rgb8();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, tier.jpeg_quality())
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("JPEG 编码失败：{e}"))?;
    if bytes.len() >= input.len() {
        return Ok(unchanged());
    }
    Ok(CompressedImage {
        bytes,
        format: "jpeg".to_string(),
        quality: i64::from(tier.jpeg_quality()),
        width: tw,
        height: th,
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
/// clone and only commit the result on success.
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
    /// happened. The one scan source is the canonical
    /// material store: the content package of every canonical
    /// page entity (`module_page_contents.content_hash`).
    /// Entities carry their content regardless of which
    /// versions reference them, so the inventory covers the
    /// whole canonical stock — working, published and
    /// trash-held references alike (the material layer's
    /// standing rule: reclamation-grade strictness, nothing
    /// referenced is invisible). The legacy sources — the old
    /// `pages` table and never-entity-split `versions`
    /// fragments — were retired with the old model (VG item
    /// 22, line VO): cache rows keyed by their hashes are
    /// pruned by the source-set pass below, so after one scan
    /// the old sources stand at zero. Un-split pending
    /// imports are out of scope — their media enters the
    /// inventory once the import lands them as page entities.
    /// Incremental by construction: a fragment hash the cache
    /// already holds is never re-read, and rows of fragments
    /// the library no longer holds are pruned.
    pub fn scan_media(&self) -> SResult<MediaScanStats> {
        let mut sources: Vec<String> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT DISTINCT content_hash FROM module_page_contents WHERE content_hash <> ''",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for row in rows {
                sources.push(row.map_err(db_err)?);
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
        // Referencing page entities per image: the scan's
        // fragment hashes are canonical content hashes, so the
        // referencing set is the content records carrying one
        // of them — entities, not fragments (two entities can
        // share one content package; both reference the image).
        let mut entity_refs: HashMap<String, i64> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT fm.media_hash, COUNT(DISTINCT c.page_id) \
                     FROM fragment_media fm \
                     JOIN module_page_contents c ON c.content_hash = fm.fragment_hash \
                     WHERE fm.media_hash <> '' GROUP BY fm.media_hash",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .map_err(db_err)?;
            for row in rows {
                let (hash, n) = row.map_err(db_err)?;
                entity_refs.insert(hash, n);
            }
        }
        let mut raw: Vec<(String, String, i64, i64, i64, i64, i64, i64)> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT media_hash, format, bytes, width, height, 0, MAX(max_disp_w_emu), MAX(max_disp_h_emu) \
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
                |(hash, format, bytes, width, height, _frag_refs, disp_w, disp_h)| {
                    let redundancy = if width > 0 && height > 0 && disp_w > 0 && disp_h > 0 {
                        let need = (disp_w as f64 / 914_400.0 * 150.0)
                            * (disp_h as f64 / 914_400.0 * 150.0);
                        (width * height) as f64 / need
                    } else {
                        0.0
                    };
                    let compressible = format == "jpeg";
                    let ref_entities = entity_refs.get(&hash).copied().unwrap_or(0);
                    MediaItem {
                        derivatives: derivs.remove(&hash).unwrap_or_default(),
                        inplace: inplaces.remove(&hash),
                        hash,
                        format,
                        bytes,
                        width,
                        height,
                        ref_fragments: ref_entities,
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
        let (frag, part) = found.ok_or_else(|| "未找到该图片（不在任何页面内容中）".to_string())?;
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

    /// A JPEG produced by Qimu's lossy encoder is not a new original.
    /// Refuse another encode when the saved hash proves its provenance.
    pub(crate) fn media_is_lossy_output(&self, hash: &str) -> SResult<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM media_inplace_log WHERE new_hash=?1 AND quality>0)
                        OR EXISTS(SELECT 1 FROM media_derivatives WHERE derived_hash=?1 AND quality>0)",
                params![hash],
                |r| r.get(0),
            )
            .map_err(db_err)
    }

    /// Compress one image into a registered derivative at `tier`. Reuse a
    /// same-tier record only if its bytes still exist and cover the current
    /// display size. CAS bytes are written before the registry row.
    pub fn compress_media_derivative(
        &self,
        orig_hash: &str,
        tier_s: &str,
    ) -> SResult<Option<MediaDerivativeRec>> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        self.scan_media()?;
        let (format, _bytes, disp_w, disp_h) = self
            .media_aggregate(orig_hash)?
            .ok_or_else(|| "未找到该图片（不在任何页面内容中）".to_string())?;
        if format == "png" {
            return Ok(None);
        }
        if format != "jpeg" {
            return Err(format!("格式 {format} 不可压缩"));
        }
        let bytes = self.media_part_bytes(orig_hash)?;
        let (w, h) =
            image_dimensions(&bytes, &format).ok_or_else(|| "无法读取图片尺寸".to_string())?;
        let (need_w, need_h) = target_dims(w, h, disp_w, disp_h, tier.ppi());
        if (need_w, need_h) == (w, h) {
            return Ok(None);
        }
        if self.media_is_lossy_output(orig_hash)? {
            return Err(
                "这张图片已被有损压缩。为避免再次损失画质，请从历史修订恢复原图后再压缩。".into(),
            );
        }
        let tier_key = tier.cache_key();
        if let Some(rec) = self
            .media_derivatives(orig_hash)?
            .into_iter()
            .find(|d| d.tier == tier_key.as_ref())
        {
            if rec.format == format
                && self
                    .file_get(&rec.derived_hash)
                    .ok()
                    .is_some_and(|cached| {
                        derivative_satisfies(&cached, &format, need_w, need_h)
                            && sha256_hex(&cached) == rec.derived_hash
                    })
            {
                return Ok((classify_media_image(&bytes, &format) == MediaImageKind::Photographic)
                    .then_some(rec));
            }
        }
        let out = compress_image_bytes(&bytes, &format, disp_w, disp_h, tier)?;
        if !out.changed {
            return Ok(None);
        }
        let derived_hash = self.ensure_object(&out.bytes)?;
        if derived_hash == orig_hash {
            return Ok(None);
        }
        let rec = MediaDerivativeRec {
            orig_hash: orig_hash.to_string(),
            tier: tier_key.into_owned(),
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
    /// the derivative immediately. Unreferenced bytes may be
    /// collected later; deleting this registration never
    /// rewrites or deletes a page's image.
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

    /// Count distinct JPEGs known to be lossy Qimu outputs, only when the
    /// selected preset is higher than their recorded tier (Original always
    /// reports these). The selected page's current snapshot remains the
    /// source of truth; this check never swaps in a historical page.
    fn count_export_degraded_images(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
    ) -> SResult<usize> {
        let cutoff = quality.tier().map_or(i64::MAX, |tier| tier.ppi());
        let mut lineage = self.conn.prepare(
            "SELECT DISTINCT hash FROM (
                SELECT new_hash AS hash, tier FROM media_inplace_log WHERE quality>0
                UNION ALL SELECT derived_hash AS hash, tier FROM media_derivatives WHERE quality>0
             ) WHERE CASE WHEN substr(tier,1,7)='custom:' THEN CAST(substr(tier,8) AS INTEGER)
                          ELSE CAST(tier AS INTEGER) END < ?1",
        ).map_err(db_err)?;
        let mut targets = lineage.query_map([cutoff], |r| r.get::<_, String>(0))
            .map_err(db_err)?.collect::<Result<HashSet<_>, _>>().map_err(db_err)?;
        if targets.is_empty() {
            return Ok(0);
        }
        let initial = targets.len();
        for pkg in pkgs {
            for (part, bytes) in &pkg.parts {
                if part.starts_with("ppt/media/") && ext_format(part) == "jpeg" {
                    targets.remove(&sha256_hex(bytes));
                    if targets.is_empty() {
                        return Ok(initial);
                    }
                }
            }
        }
        Ok(initial - targets.len())
    }

    /// Prepare the same export snapshot, but mark its writeback as disabled.
    /// Validate the source-work budget before scanning or fetching derivatives.
    pub fn media_derivative_plan_for_estimate(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
    ) -> SResult<MediaDerivativePlan> {
        check_pptx_estimate_budget(pkgs, quality.tier().is_some())?;
        let mut plan = self.media_derivative_plan(pkgs, quality)?;
        if let Some(cache) = &mut plan.cache {
            cache.write_back = false;
        }
        Ok(plan)
    }

    // Resolve geometry, cache hits, and lineage while the store is available.
    // A missing cache entry is not a failed export: safe JPEGs are encoded
    // later, outside the Store lock. Originals and complex placements are
    // passed through byte for byte.
    pub fn media_derivative_plan(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
    ) -> SResult<MediaDerivativePlan> {
        let mut plan = MediaDerivativePlan::default();
        let has_registry: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_derivatives')",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if !has_registry {
            return Ok(plan);
        }
        plan.degraded = self.count_export_degraded_images(pkgs, quality)?;
        let Some(tier) = quality.tier() else {
            return Ok(plan);
        };
        let mut query = self.conn.prepare(
            "SELECT derived_hash FROM media_derivatives WHERE orig_hash=?1 AND tier=?2 AND format='jpeg'",
        ).map_err(db_err)?;
        let mut needed: HashMap<String, ExportImageUsage> = HashMap::new();
        for pkg in pkgs {
            let protected = protected_media(pkg);
            for part in package_media(pkg) {
                if part.format != "jpeg" || part.width <= 0 || part.height <= 0 {
                    continue;
                }
                let usage = needed.entry(part.hash).or_insert_with(|| ExportImageUsage {
                    source_bytes: part.bytes,
                    width: part.width,
                    height: part.height,
                    ..ExportImageUsage::default()
                });
                usage.display_width = usage.display_width.max(part.disp_w_emu);
                usage.display_height = usage.display_height.max(part.disp_h_emu);
                // Content and metadata checks run once per source after this Store lock.
                usage.preserve |= protected.as_ref().is_none_or(|set| set.contains(&part.part_name))
                    || part.disp_w_emu <= 0 || part.disp_h_emu <= 0;
            }
        }
        let tier_key = tier.cache_key();
        for (hash, usage) in needed {
            let (required_w, required_h) = target_dims(
                usage.width, usage.height, usage.display_width, usage.display_height, tier.ppi(),
            );
            if usage.preserve || (required_w, required_h) == (usage.width, usage.height)
                || self.media_is_lossy_output(&hash)?
            {
                continue;
            }
            let derived: Result<String, _> =
                query.query_row(params![hash, tier_key.as_ref()], |r| r.get(0));
            // Hold the observed cache row for a compare-and-swap at writeback:
            // an export that started earlier must not clobber a concurrent
            // manual replacement or resurrect a cache row deleted in settings.
            let observed = match derived {
                Ok(derived) => Some(derived),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(err) => return Err(db_err(err)),
            };
            if let Some(bytes) = observed.as_ref().and_then(|key| {
                self.file_get(key).ok().filter(|bytes| {
                    (bytes.len() as i64) < usage.source_bytes
                        && sha256_hex(bytes) == *key
                        && media_format("", bytes) == "jpeg"
                        && derivative_satisfies(bytes, "jpeg", required_w, required_h)
                })
            }) {
                plan.entries.insert(hash, bytes);
            } else {
                plan.pending.insert(hash, ExportEncode {
                    display_width: usage.display_width,
                    display_height: usage.display_height,
                    observed,
                });
            }
        }
        if !plan.pending.is_empty() {
            plan.cache = Some(ExportMediaCache {
                db: self.root.join("qimu.db"),
                blob: self.blob(),
                tier,
                write_back: true,
            });
        }
        Ok(plan)
    }
}

#[derive(Default)]
struct ExportImageUsage {
    source_bytes: i64,
    width: i64,
    height: i64,
    display_width: i64,
    display_height: i64,
    preserve: bool,
}

#[derive(Debug, Clone)]
struct ExportEncode {
    display_width: i64,
    display_height: i64,
    observed: Option<String>,
}

#[derive(Clone)]
struct ExportMediaCache {
    db: PathBuf,
    blob: Arc<dyn crate::blob::BlobStore>,
    tier: MediaTier,
    write_back: bool,
}

impl ExportMediaCache {
    /// Best effort; a full disk/read-only cache never prevents returning a
    /// complete deck. Open a dedicated short-lived connection, with no
    /// migrations or startup sweeps. The main Store lock is not held.
    fn remember(&self, orig_hash: &str, orig_bytes: usize, pending: &ExportEncode, out: &CompressedImage) -> SResult<()> {
        let conn = rusqlite::Connection::open_with_flags(
            &self.db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        ).map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_millis(250)).map_err(db_err)?;
        let tier_key = self.tier.cache_key();
        // Custom requests must not grow an export cache indefinitely.
        // Manual derivative registrations are not evicted or restricted.
        let cap = if matches!(self.tier, MediaTier::Custom(_)) { 8 } else { 0 };
        if cap > 0 && pending.observed.is_none() && conn.query_row(
            "SELECT COUNT(*) >= ?2 FROM media_derivatives WHERE orig_hash=?1 AND tier GLOB 'custom:*'",
            params![orig_hash, cap],
            |row| row.get::<_, bool>(0),
        ).map_err(db_err)? {
            return Ok(());
        }
        let derived_hash = sha256_hex(&out.bytes);
        crate::store_files::ensure_blob(self.blob.as_ref(), &derived_hash, &out.bytes)?;
        let args = params![
            orig_hash, tier_key.as_ref(), derived_hash, out.format, out.quality,
            orig_bytes as i64, out.bytes.len() as i64, out.width, out.height, now_ms(),
            pending.observed, cap,
        ];
        conn.execute(
            "INSERT INTO media_derivatives(orig_hash,tier,derived_hash,format,quality,orig_bytes,derived_bytes,width,height,created_ms)
             SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10
             WHERE (?11 IS NULL OR EXISTS (SELECT 1 FROM media_derivatives
                 WHERE orig_hash=?1 AND tier=?2 AND derived_hash=?11))
               AND (?12=0 OR ?11 IS NOT NULL OR
                   (SELECT COUNT(*) FROM media_derivatives WHERE orig_hash=?1 AND tier GLOB 'custom:*')<?12)
             ON CONFLICT(orig_hash,tier) DO UPDATE SET
                 derived_hash=excluded.derived_hash, format=excluded.format,
                 quality=excluded.quality, orig_bytes=excluded.orig_bytes,
                 derived_bytes=excluded.derived_bytes, width=excluded.width,
                 height=excluded.height, created_ms=excluded.created_ms
             WHERE media_derivatives.derived_hash=?11",
            args,
        ).map_err(db_err)?;
        Ok(())
    }
}

/// Protect just the images used by groups or cropped fills. A group on
/// another slide must not disable compression for the entire presentation.
/// If XML cannot be understood, preserve the complete package instead.
fn protected_media(pkg: &Package) -> Option<HashSet<String>> {
    fn walk(el: &El, inherited: bool, rels: &HashMap<String, String>, out: &mut HashSet<String>) {
        let protect = inherited || local_of(&el.name) == "grpSp"
            || el.elements().any(|child| local_of(&child.name) == "srcRect"
                && child.attrs.iter().any(|(_, v)| v != "0" && v != "0%"));
        if protect && local_of(&el.name) == "blip" {
            for (k, v) in &el.attrs {
                if local_of(k) == "embed" {
                    if let Some(name) = rels.get(v.as_str()) { out.insert(name.clone()); }
                }
            }
        }
        for child in el.elements() { walk(child, protect, rels, out); }
    }
    let mut out = HashSet::new();
    for (part, bytes) in &pkg.parts {
        if part.ends_with(".xml") && (part.starts_with("ppt/slides/")
            || part.starts_with("ppt/slideLayouts/") || part.starts_with("ppt/slideMasters/")) {
            let xml = std::str::from_utf8(bytes).ok()?;
            let root = parse_xml(xml, part).ok()?;
            walk(&root, false, &rels_map(pkg, part), &mut out);
        }
    }
    Some(out)
}

/// How to substitute JPEGs for one export, without changing page contents.
#[derive(Clone, Default)]
pub struct MediaDerivativePlan {
    entries: HashMap<String, Vec<u8>>,
    pending: HashMap<String, ExportEncode>,
    cache: Option<ExportMediaCache>,
    degraded: usize,
}

impl MediaDerivativePlan {
    /// Distinct images whose current bytes are already at a lower known quality.
    pub fn degraded_images(&self) -> usize {
        self.degraded
    }
}

/// Replace parts in the assembled copy, once per part. On a cache miss, try
/// a safe downscale from the exact canonical payload (never from another
/// tier), memoize per export and register it for later exports.
pub fn apply_media_derivative_plan(pkg: &mut Package, plan: &MediaDerivativePlan) -> usize {
    apply_media_derivative_plan_inner(pkg, plan, true)
}

fn apply_media_derivative_plan_inner(
    pkg: &mut Package,
    plan: &MediaDerivativePlan,
    allow_writeback: bool,
) -> usize {
    if plan.entries.is_empty() && plan.pending.is_empty() {
        return 0;
    }
    let mut generated = HashMap::<String, Option<Vec<u8>>>::new();
    let mut photo_sources = HashMap::<String, bool>::new();
    let mut swapped = 0;
    for (name, bytes) in pkg.parts.iter_mut() {
        if !name.starts_with("ppt/media/") || ext_format(name) != "jpeg" {
            continue;
        }
        let hash = sha256_hex(bytes);
        if let Some(replacement) = plan.entries.get(&hash) {
            // Old derivative rows predate the photo gate. Classify immutable
            // source bytes outside the Store lock even when reusing a hit.
            let eligible = photo_sources.entry(hash.clone()).or_insert_with(|| {
                classify_media_image(bytes, "jpeg") == MediaImageKind::Photographic
            });
            if *eligible {
                bytes.clone_from(replacement);
                swapped += 1;
            }
        } else if let (Some(cache), Some(job)) = (&plan.cache, plan.pending.get(&hash)) {
            let replacement = generated.entry(hash.clone()).or_insert_with(|| {
                let result = compress_image_bytes(
                    bytes, "jpeg", job.display_width, job.display_height, cache.tier,
                ).ok().filter(|out| out.changed)?;
                if allow_writeback && cache.write_back {
                    let _ = cache.remember(&hash, bytes.len(), job, &result);
                }
                Some(result.bytes)
            });
            if let Some(replacement) = replacement {
                bytes.clone_from(replacement);
                swapped += 1;
            }
        }
    }
    swapped
}

/// An estimate for the assembled PPTX itself, not a disk-reclamation
/// estimate. Values are exact for this captured package and its image plan;
/// a later export may differ if the deck, assets, or export options change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PptxSizeEstimate {
    pub original_bytes: u64,
    pub estimated_bytes: u64,
    pub image_quality_degraded: usize,
}

fn check_pptx_estimate_budget(pkgs: &[Package], may_encode: bool) -> SResult<()> {
    // User-triggered, bounded preflight: never try a huge second export merely to
    // show a size. The regular export retains its existing limits. Repeated
    // JPEGs are only decoded once by the shared transform, so count them once.
    const MAX_PART_BYTES: usize = 128 * 1024 * 1024;
    const MAX_PARTS: usize = 32_768;
    const MAX_IMAGE_PIXELS: i64 = 40_000_000;
    const MAX_PIXELS: i64 = 160_000_000;
    let mut part_bytes: usize = 0;
    let mut count: usize = 0;
    let mut image_pixels: i64 = 0;
    let mut seen = HashSet::new();
    let too_large = || "内容超过体积预估上限，仍可直接导出".to_string();
    for pkg in pkgs {
        for (name, bytes) in &pkg.parts {
            count = count.saturating_add(1);
            part_bytes = part_bytes.saturating_add(bytes.len());
            if count > MAX_PARTS || part_bytes > MAX_PART_BYTES {
                return Err(too_large());
            }
            if may_encode && name.starts_with("ppt/media/") && ext_format(name) == "jpeg" {
                if let Some((w, h)) = image_dimensions(bytes, "jpeg") {
                    let pixels = w.saturating_mul(h);
                    if pixels > MAX_IMAGE_PIXELS {
                        return Err(too_large());
                    }
                    if seen.insert(sha256_hex(bytes)) {
                        image_pixels = image_pixels.saturating_add(pixels);
                        if image_pixels > MAX_PIXELS {
                            return Err(too_large());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Run the real export transform on one transient package and measure its
/// serialized PPTX size with and without image substitution. No part is written
/// to the library, even if the caller supplies a regular export plan. The
/// passed package may be changed in memory; its caller owns that snapshot.
pub fn estimate_pptx_size(
    pkg: &mut Package,
    plan: &MediaDerivativePlan,
) -> SResult<PptxSizeEstimate> {
    check_pptx_estimate_budget(std::slice::from_ref(pkg), !plan.pending.is_empty())?;
    let original = pkg.to_bytes()?;
    let original_bytes = original.len() as u64;
    let final_deck = if apply_media_derivative_plan_inner(pkg, plan, false) > 0 {
        drop(original);
        pkg.to_bytes()?
    } else {
        original
    };
    crate::pptx::check_exportable(&final_deck)?;
    Ok(PptxSizeEstimate {
        original_bytes,
        estimated_bytes: final_deck.len() as u64,
        image_quality_degraded: plan.degraded_images(),
    })
}

#[cfg(test)]
fn photo_like_jpeg(w: u32, h: u32) -> Vec<u8> {
    // Continuous tones and diverse local colors, not white noise or a
    // flat swatch. This generated fixture needs no real customer photos.
    let pixels = image::RgbImage::from_fn(w, h, |x, y| {
        let (x, y) = (x as f64, y as f64);
        let a = (x * 0.086 + y * 0.015).sin();
        let b = (y * 0.10 - x * 0.039).sin();
        let c = (x * 0.027 + y * 0.094).sin();
        let d = (x * 0.13 - y * 0.097).sin();
        image::Rgb([
            (124. + 51. * a + 33. * b + 22. * d) as u8,
            (124. + 37. * b + 38. * c + 13. * d) as u8,
            (119. + 53. * c - 29. * a + 22. * d) as u8,
        ])
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 96)
        .encode(pixels.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

#[cfg(test)]
mod export_image_quality_tests {
    use super::*;

    fn package(source: &[u8], emu: i64) -> Package {
        let mut parts = std::collections::BTreeMap::new();
        parts.insert("ppt/media/photo.jpg".into(), source.to_vec());
        parts.insert("ppt/slideLayouts/layout.xml".into(), format!(
            r#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                <p:pic><p:blipFill><a:blip r:embed="rId1"/></p:blipFill>
                <p:spPr><a:xfrm><a:ext cx="{emu}" cy="{emu}"/></a:xfrm></p:spPr></p:pic>
              </p:sldLayout>"#
        ).into_bytes());
        let rels = vec![("rId1".into(), "image".into(), "../media/photo.jpg".into(), false)];
        parts.insert(
            "ppt/slideLayouts/_rels/layout.xml.rels".into(),
            rels_xml(&rels).into_bytes(),
        );
        Package { parts }
    }

    fn register(store: &Store, original: &[u8], tier: &str, result: &[u8], created: i64) -> String {
        let hash = store.file_put(result).unwrap();
        store.conn.execute(
            "INSERT INTO media_derivatives
                (orig_hash,tier,derived_hash,format,orig_bytes,derived_bytes,width,height,created_ms)
             VALUES(?1,?2,?3,'jpeg',?4,?5,0,0,?6)",
            params![sha256_hex(original), tier, hash, original.len() as i64, result.len() as i64, created],
        ).unwrap();
        hash
    }

    #[test]
    fn export_size_estimate_rejects_large_jpeg_before_decode() {
        // A tiny SOF carrying huge dimensions must be rejected by header alone.
        let bytes = [0xff, 0xd8, 0xff, 0xc0, 0, 7, 8, 0xff, 0xff, 0xff, 0xff];
        let pkg = package(&bytes, 914_400);
        assert!(check_pptx_estimate_budget(std::slice::from_ref(&pkg), true).is_err());
        assert!(check_pptx_estimate_budget(std::slice::from_ref(&pkg), false).is_ok());
    }

    #[test]
    fn estimate_plan_applies_without_creating_a_registered_derivative() {
        use ExportImageQuality::*;
        let root = std::env::temp_dir().join(crate::auth::new_id("estimate-readonly"));
        let store = Store::open(&root).unwrap();
        let source = photo_like_jpeg(900, 900);
        let hash = sha256_hex(&source);
        let small = package(&source, 914_400);
        let readonly = store.media_derivative_plan_for_estimate(std::slice::from_ref(&small), Ppi96).unwrap();
        let mut dry_run = small.clone();
        assert_eq!(apply_media_derivative_plan(&mut dry_run, &readonly), 1);
        let compressed = &dry_run.parts["ppt/media/photo.jpg"];
        assert!(compressed.len() < source.len());
        assert!(store.media_derivatives(&hash).unwrap().is_empty());
        assert!(store.file_get(&sha256_hex(compressed)).is_err());
        let real = store.media_derivative_plan(std::slice::from_ref(&small), Ppi96).unwrap();
        let mut export = small.clone();
        assert_eq!(apply_media_derivative_plan(&mut export, &real), 1);
        assert_eq!(export.parts["ppt/media/photo.jpg"], *compressed);
        assert_eq!(store.media_derivatives(&hash).unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn export_image_quality_is_explicit_and_never_falls_back_to_a_lower_tier() {
        use ExportImageQuality::*;
        let root = std::env::temp_dir().join(crate::auth::new_id("export-image-quality"));
        let store = Store::open(&root).unwrap();
        let source = photo_like_jpeg(900, 900);
        let high = photo_like_jpeg(250, 250);
        let low = photo_like_jpeg(100, 100);
        register(&store, &source, "220", &high, 1);
        register(&store, &source, "96", &low, 2); // Most recent does not win.
        let small = package(&source, 914_400);
        let big = package(&source, 3 * 914_400);
        let resolve = |quality: ExportImageQuality, pkgs: &[Package]| {
            let plan = store.media_derivative_plan(pkgs, quality).unwrap();
            let mut export = small.clone();
            // Outside ppt/media the same bytes are not export media.
            export.parts.insert("docProps/thumbnail.jpg".into(), source.clone());
            apply_media_derivative_plan(&mut export, &plan);
            assert_eq!(export.parts["docProps/thumbnail.jpg"], source);
            export.parts.remove("ppt/media/photo.jpg").unwrap()
        };
        let just_small = std::slice::from_ref(&small);

        assert_eq!(ExportImageQuality::default(), Original);
        assert_eq!(resolve(Original, just_small), source);
        assert_eq!(resolve(Ppi220, just_small), high);
        assert_eq!(resolve(Ppi96, just_small), low);
        let standard = resolve(Ppi150, just_small);
        assert_eq!(image_dimensions(&standard, "jpeg"), Some((150, 150)));
        assert_eq!(resolve(Ppi150, just_small), standard);
        assert!(store.media_derivatives(&sha256_hex(&source)).unwrap().iter().any(|d| {
            d.tier == "150" && store.file_get(&d.derived_hash).unwrap() == standard
        }));
        let larger = resolve(Ppi220, &[small.clone(), big]);
        assert_eq!(image_dimensions(&larger, "jpeg"), Some((660, 660)));
        let mut grouped = small.clone();
        grouped.parts.insert(
            "ppt/slideMasters/grouped.xml".into(),
            br#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:grpSp/></p:sldMaster>"#.to_vec(),
        );
        // An unrelated empty group on a master protects no photo.
        assert_eq!(resolve(Ppi220, &[grouped]), larger);
        let mut cropped = small.clone();
        let layout = cropped.parts.get_mut("ppt/slideLayouts/layout.xml").unwrap();
        *layout = String::from_utf8_lossy(layout)
            .replace("</p:blipFill>", r#"<a:srcRect l="23000"/></p:blipFill>"#)
            .into_bytes();
        // If the same photo is cropped anywhere, even a valid cache hit
        // for its other uses cannot replace it in this export.
        assert_eq!(resolve(Ppi220, &[small.clone(), cropped]), source);
        std::fs::remove_file(store.file_path(&sha256_hex(&larger))).unwrap();
        let repaired = resolve(Ppi220, just_small);
        assert_eq!(image_dimensions(&repaired, "jpeg"), Some((220, 220)));
        assert_eq!(resolve(Ppi220, just_small), repaired);
        assert_eq!(small.parts["ppt/media/photo.jpg"], source);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn technical_jpeg_bypasses_a_preexisting_export_derivative() {
        let root = std::env::temp_dir().join(crate::auth::new_id("export-technical-jpeg"));
        let store = Store::open(&root).unwrap();
        let pixels = image::RgbImage::from_fn(800, 600, |x, y| {
            // Colored engineering-like line grid on an otherwise flat chart.
            if x % 29 < 2 || y % 37 < 2 {
                image::Rgb([18, 73, 150])
            } else {
                image::Rgb([243, 243, 247])
            }
        });
        let mut source = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut source, 95)
            .encode(pixels.as_raw(), 800, 600, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(classify_media_image(&source, "jpeg"), MediaImageKind::GraphicOrUncertain);
        register(&store, &source, "96", &photo_like_jpeg(128, 128), 1);
        let mut export = package(&source, 914_400);
        let plan = store.media_derivative_plan(std::slice::from_ref(&export), ExportImageQuality::Ppi96).unwrap();
        assert_eq!(plan.entries.len(), 1, "must exercise the cache hit");
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 0);
        assert_eq!(export.parts["ppt/media/photo.jpg"], source);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn jpeg_with_color_profile_bypasses_even_existing_variants() {
        let root = std::env::temp_dir().join(crate::auth::new_id("export-jpeg-color-profile"));
        let store = Store::open(&root).unwrap();
        let mut source = photo_like_jpeg(900, 900);
        let profile = b"ICC_PROFILE\0\x01\x01test";
        let length = ((profile.len() + 2) as u16).to_be_bytes();
        source.splice(2..2, [0xff, 0xe2].into_iter().chain(length).chain(profile.iter().copied()));
        let encoded = compress_image_bytes(&source, "jpeg", 914_400, 914_400, MediaTier::Ppi96).unwrap();
        assert!(!encoded.changed);
        assert_eq!(encoded.bytes, source);
        register(&store, &source, "96", &photo_like_jpeg(100, 100), 1);
        let mut export = package(&source, 914_400);
        let plan = store.media_derivative_plan(std::slice::from_ref(&export), ExportImageQuality::Ppi96).unwrap();
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 0);
        assert_eq!(export.parts["ppt/media/photo.jpg"], source);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previously_compressed_canonical_jpeg_is_reported_and_never_reencoded() {
        use ExportImageQuality::*;
        let root = std::env::temp_dir().join(crate::auth::new_id("export-precompressed"));
        let store = Store::open(&root).unwrap();
        let source = photo_like_jpeg(900, 900);
        store.conn.execute(
            "INSERT INTO media_inplace_log(orig_hash,new_hash,tier,quality,orig_bytes,new_bytes,created_ms)
             VALUES('before',?1,'96',75,99999,?2,1)",
            params![sha256_hex(&source), source.len() as i64],
        ).unwrap();
        // An old, dimensionally adequate second-generation variant must not be reused.
        register(&store, &source, "220", &photo_like_jpeg(250, 250), 2);
        let pkg = package(&source, 914_400);
        for (quality, expected) in [(Original, 1), (Ppi220, 1), (Ppi150, 1), (Ppi96, 0)] {
            let plan = store.media_derivative_plan(&[pkg.clone(), pkg.clone()], quality).unwrap();
            let mut export = pkg.clone();
            assert_eq!(plan.degraded_images(), expected);
            assert_eq!(apply_media_derivative_plan(&mut export, &plan), 0);
            assert_eq!(export.parts, pkg.parts);
        }
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn custom_export_tier_is_validated_and_warns_only_for_lower_lineage() {
        let custom = |ppi| ExportImageQuality::custom(ppi).unwrap();
        for ppi in [72, 150, 600] {
            let key = format!("custom:{ppi}");
            let tier = custom(ppi).tier().unwrap();
            assert_eq!(tier.ppi(), i64::from(ppi));
            assert_eq!(tier.cache_key(), key);
            assert_eq!(MediaTier::parse(&key), Some(tier));
            let value = serde_json::json!(key);
            assert_eq!(serde_json::to_value(custom(ppi)).unwrap(), value);
            assert_eq!(serde_json::from_value::<ExportImageQuality>(value).unwrap(), custom(ppi));
        }
        for invalid in ["custom:71", "custom:601", "custom:072", "custom:+96", "custom:72 ", "custom:1.5", "custom:", "180"] {
            assert!(MediaTier::parse(invalid).is_none());
            assert!(serde_json::from_value::<ExportImageQuality>(serde_json::json!(invalid)).is_err());
        }
        assert!(serde_json::from_value::<ExportImageQuality>(serde_json::json!(180)).is_err());
        assert_ne!(MediaTier::Ppi150.cache_key(), custom(150).tier().unwrap().cache_key());

        let root = std::env::temp_dir().join(crate::auth::new_id("custom-export-image-quality"));
        let store = Store::open(&root).unwrap();
        let source = photo_like_jpeg(900, 900);
        let original = package(&source, 914_400);
        let mut export = original.clone();
        let plan = store.media_derivative_plan(std::slice::from_ref(&original), custom(180)).unwrap();
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 1);
        let derived = &export.parts["ppt/media/photo.jpg"];
        assert_eq!(image_dimensions(derived, "jpeg"), Some((180, 180)));
        assert!(store.media_derivatives(&sha256_hex(&source)).unwrap().iter().any(|d| {
            d.tier == "custom:180" && store.file_get(&d.derived_hash).unwrap() == *derived
        }));
        assert_eq!(original.parts["ppt/media/photo.jpg"], source);
        for (quality, expected) in [
            (custom(179), 0), (custom(180), 0), (custom(181), 1), (ExportImageQuality::Original, 1),
        ] {
            let plan = store.media_derivative_plan(std::slice::from_ref(&export), quality).unwrap();
            assert_eq!(plan.degraded_images(), expected);
            let mut copy = export.clone();
            assert_eq!(apply_media_derivative_plan(&mut copy, &plan), 0);
            assert_eq!(copy.parts, export.parts);
        }
        let mut oversized_placement = package(&source, 2 * 914_400);
        let plan = store.media_derivative_plan(std::slice::from_ref(&oversized_placement), custom(600)).unwrap();
        assert_eq!(apply_media_derivative_plan(&mut oversized_placement, &plan), 0);
        assert_eq!(oversized_placement.parts["ppt/media/photo.jpg"], source);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn export_image_quality_wire_values_are_stable() {
        for (value, quality) in [
            ("original", ExportImageQuality::Original),
            ("220", ExportImageQuality::Ppi220),
            ("150", ExportImageQuality::Ppi150),
            ("96", ExportImageQuality::Ppi96),
        ] {
            let wire = serde_json::json!(value);
            assert_eq!(serde_json::to_value(quality).unwrap(), wire);
            assert_eq!(serde_json::from_value::<ExportImageQuality>(wire).unwrap(), quality);
        }
        assert!(serde_json::from_value::<ExportImageQuality>(serde_json::json!("latest")).is_err());
    }
}

// ---------------- the original line (explicit, revision-backed) ----------------

/// What `compress_media_original` would do to one image,
/// computed before anything is written — the confirmation
/// dialog's data （压前受影响范围）. Counts are plan-level:
/// a page entity the engine later finds already at target
/// is skipped at execution and reported in the outcome's
/// `pages_skipped_noop`, so treat `page_count` as an upper
/// bound.
#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalImpact {
    pub media_hash: String,
    pub tier: String,
    /// Page entities whose canonical content package carries
    /// the image — the pages whose content record the
    /// execution rewrites.
    pub page_count: i64,
    /// Distinct module versions of draft kind referencing an
    /// affected page entity (trash-held versions included —
    /// their references stand). Informational: a version
    /// holds references, never a content copy.
    pub draft_versions: i64,
    /// Distinct module versions of formal kind referencing
    /// an affected page entity. NOT an exemption count: a
    /// page entity is one global shared object, so formal
    /// versions present the compressed content after the
    /// edit exactly like drafts do — the count is stated
    /// plainly so the confirmation dialog can say so.
    pub published_versions: i64,
    pub pages: Vec<MediaOriginalPageImpact>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalPageImpact {
    pub page_id: String,
    pub title: String,
    pub draft_versions: i64,
    pub published_versions: i64,
}

/// The result of one original-line compression.
#[derive(Debug, Clone, Serialize)]
pub struct MediaOriginalOutcome {
    pub media_hash: String,
    /// Content hash of the compressed image (uniform across
    /// pages: every content package is compressed against
    /// the same global largest display size, so one input
    /// yields one output).
    pub new_media_hash: String,
    pub tier: String,
    /// Page entities whose content record now carries the
    /// compressed image.
    pub pages_migrated: i64,
    pub pages_skipped_noop: i64,
}

/// Preview of a deliberately non-restorable edit. No bytes have been reclaimed.
#[derive(Debug, Clone, Serialize)]
pub struct MediaPermanentImpact {
    pub confirmation: String,
    pub page_ids: Vec<String>,
}

/// Disk savings are prospective; only the ordinary grace-period sweep can reclaim them.
#[derive(Debug, Clone, Serialize)]
pub struct MediaPermanentOutcome {
    pub pages_migrated: usize,
    pub estimated_net_bytes_after_gc: u64,
}

#[derive(Debug, Clone)]
struct CanonPagePlan {
    page_id: String,
    title: String,
    description: String,
    content_hash: String,
    draft_version_ids: Vec<String>,
    formal_version_ids: Vec<String>,
    // Execution products (build plans only).
    noop: bool,
    new_hash: String,
    new_fingerprint: String,
    new_text_fp: String,
    new_loose_fp: String,
}

struct CanonOriginalPlan {
    orig_bytes: i64,
    pages: Vec<CanonPagePlan>,
    engine: Option<CompressedImage>,
    new_media_hash: String,
}

impl Store {
    /// The versions referencing one page entity, split by
    /// kind: (draft ids, formal ids). The walk is references
    /// → page groups → language contents → versions; a
    /// version referencing the entity from several groups
    /// counts once. Trash-held versions are included: their
    /// references stand, a restore presents the same shared
    /// entity, and the material layer's standing rule is
    /// that every reference counts.
    fn media_entity_version_ids(&self, page_id: &str) -> SResult<(Vec<String>, Vec<String>)> {
        let mut draft: Vec<String> = Vec::new();
        let mut formal: Vec<String> = Vec::new();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT v.id, v.kind FROM module_page_references r \
                 JOIN module_page_groups g ON g.id = r.group_id \
                 JOIN module_language_contents lc ON lc.id = g.language_content_id \
                 JOIN module_versions v ON v.id = lc.version_id \
                 WHERE r.page_id = ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![page_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?;
        for row in rows {
            let (id, kind) = row.map_err(db_err)?;
            match kind.as_str() {
                "draft" => draft.push(id),
                "formal" => formal.push(id),
                _ => {}
            }
        }
        Ok((draft, formal))
    }

    /// Plan an original-line compression over the canonical
    /// page entities carrying the image. With `build` set,
    /// the compressed content packages are also produced
    /// (their CAS writes are the plan's only side effect —
    /// content addressed and idempotent, they commit
    /// nothing).
    fn plan_original(
        &self,
        media_hash: &str,
        tier: MediaTier,
        build: bool,
    ) -> SResult<CanonOriginalPlan> {
        self.scan_media()?;
        let (format, orig_bytes, disp_w, disp_h) = self
            .media_aggregate(media_hash)?
            .ok_or_else(|| "未找到该图片（不在任何页面内容中）".to_string())?;
        if format != "png" && format != "jpeg" {
            return Err(format!("格式 {format} 不可压缩"));
        }
        // The entities carrying the image: the scan's
        // fragment hashes ARE canonical content hashes, and
        // each content record names the entity owning it.
        // Two entities sharing one content package are both
        // planned — each holds its own content record.
        let mut pages: Vec<CanonPagePlan> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT c.page_id, p.title, p.description, c.content_hash \
                     FROM fragment_media fm \
                     JOIN module_page_contents c ON c.content_hash = fm.fragment_hash \
                     JOIN module_pages p ON p.id = c.page_id \
                     WHERE fm.media_hash = ?1 \
                     GROUP BY c.page_id ORDER BY c.page_id",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![media_hash], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (page_id, title, description, content_hash) = row.map_err(db_err)?;
                pages.push(CanonPagePlan {
                    page_id,
                    title,
                    description,
                    content_hash,
                    draft_version_ids: Vec::new(),
                    formal_version_ids: Vec::new(),
                    noop: false,
                    new_hash: String::new(),
                    new_fingerprint: String::new(),
                    new_text_fp: String::new(),
                    new_loose_fp: String::new(),
                });
            }
        }
        if pages.is_empty() {
            return Err("该图片不在任何页面内容中，原件压缩无法处理".into());
        }
        for p in pages.iter_mut() {
            self.ensure_page_not_org_cache(&p.page_id)?;
            let (draft, formal) = self.media_entity_version_ids(&p.page_id)?;
            p.draft_version_ids = draft;
            p.formal_version_ids = formal;
        }
        let (engine, new_media_hash) = if build {
            let bytes = self.media_part_bytes(media_hash)?;
            if format == "jpeg" && self.media_is_lossy_output(media_hash)? {
                return Err(
                    "这张图片已被有损压缩。为避免再次损失画质，请从历史修订恢复原图后再压缩。"
                        .into(),
                );
            }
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
                let frag_bytes = self.file_get(&p.content_hash)?;
                let mut pkg = Package::load(&frag_bytes)?;
                let protected = protected_media(&pkg)
                    .ok_or_else(|| "无法核对页面图片布局，未替换原图".to_string())?;
                if protected.iter().any(|name| pkg.parts.get(name)
                    .is_some_and(|data| sha256_hex(data) == media_hash)) {
                    return Err("原图涉及裁剪或组合缩放，已保护原图。可选择导出时压缩。".into());
                }
                if swap_media_parts(&mut pkg, media_hash, &out.bytes, &out.format)? == 0 {
                    p.noop = true;
                    continue;
                }
                let new_bytes = pkg.to_bytes()?;
                // The canonical content-edit chain's shape
                // (Store::update_module_page_content): the
                // content package must be exactly one slide,
                // and every fingerprint is recomputed from
                // the very bytes being stored. A package that
                // fails this is a data error and fails the
                // whole operation loudly — landing with a
                // stale fingerprint is the divergence design
                // V2 §1.3 forbids, and a missing or unreadable
                // package errors here rather than being
                // silently skipped.
                let slide_refs = slides(&pkg)?;
                if slide_refs.len() != 1 {
                    return Err(format!(
                        "页面 {} 的内容包必须恰好包含一页（实际 {} 页），拒绝写入",
                        p.page_id,
                        slide_refs.len()
                    ));
                }
                p.new_fingerprint = slide_refs[0].fingerprint.clone();
                p.new_text_fp = page_text_fp(&new_bytes);
                p.new_loose_fp = page_loose_fp(&new_bytes);
                p.new_hash = self.put_pptx(&new_bytes)?;
            }
        }
        Ok(CanonOriginalPlan {
            orig_bytes,
            pages,
            engine,
            new_media_hash,
        })
    }

    fn ensure_photographic_original(&self, media_hash: &str) -> SResult<()> {
        let (format, _, _, _) = self
            .media_aggregate(media_hash)?
            .ok_or_else(|| "未找到原图。".to_string())?;
        if format == "jpeg"
            && classify_media_image(&self.media_part_bytes(media_hash)?, &format)
                == MediaImageKind::Photographic
        {
            return Ok(());
        }
        Err("仅压缩可高置信识别为照片的 JPEG；截图、图纸或类型不确定的原图将保留。".into())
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
        self.ensure_photographic_original(media_hash)?;
        let mut draft_ids: HashSet<&str> = HashSet::new();
        let mut published_ids: HashSet<&str> = HashSet::new();
        let mut page_impacts = Vec::new();
        for p in &plan.pages {
            for id in &p.draft_version_ids {
                draft_ids.insert(id.as_str());
            }
            for id in &p.formal_version_ids {
                published_ids.insert(id.as_str());
            }
            page_impacts.push(MediaOriginalPageImpact {
                page_id: p.page_id.clone(),
                title: p.title.clone(),
                draft_versions: p.draft_version_ids.len() as i64,
                published_versions: p.formal_version_ids.len() as i64,
            });
        }
        Ok(MediaOriginalImpact {
            media_hash: media_hash.to_string(),
            tier: tier.cache_key().into_owned(),
            page_count: plan.pages.len() as i64,
            draft_versions: draft_ids.len() as i64,
            published_versions: published_ids.len() as i64,
            pages: page_impacts,
        })
    }

    /// Only untouched, unshared live draft pages are eligible. Reading the
    /// page history creates a baseline, which also makes this mode ineligible.
    /// Nothing past, published, referenced by another page usage, or in trash
    /// is deliberately rewritten or dropped.
    fn permanent_media_confirmation(
        &self,
        media_hash: &str,
        tier: MediaTier,
        plan: &CanonOriginalPlan,
    ) -> SResult<String> {
        if self.blob().describe() != "local" {
            return Err("永久压缩仅适用于本地库。".into());
        }
        for page in &plan.pages {
            let eligible: bool = self
                .conn
                .query_row(
                    "SELECT (
                    SELECT COUNT(*) FROM module_page_references WHERE page_id=?1
                 ) = 1 AND EXISTS (
                    SELECT 1 FROM module_page_references r
                    JOIN module_page_groups g ON g.id=r.group_id
                    JOIN module_language_contents lc ON lc.id=g.language_content_id
                    JOIN module_versions v ON v.id=lc.version_id
                    WHERE r.page_id=?1 AND v.kind='draft'
                    AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
                    AND NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=v.module_id)
                    AND NOT EXISTS (SELECT 1 FROM module_pasted_formals f WHERE f.version_id=v.id)
                 ) AND NOT EXISTS (
                    SELECT 1 FROM module_page_revisions WHERE page_id=?1
                 )",
                    [&page.page_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if !eligible {
                return Err(
                    "部分页面已有历史、正式版、回收站或共享引用。原图将保留，无法永久压缩。".into(),
                );
            }
        }
        let snapshot: Vec<_> = plan
            .pages
            .iter()
            .map(|p| (&p.page_id, &p.content_hash, &p.draft_version_ids))
            .collect();
        let bytes = serde_json::to_vec(&(media_hash, tier.cache_key(), snapshot))
            .map_err(|e| e.to_string())?;
        Ok(sha256_hex(&bytes))
    }

    pub fn media_permanent_impact(
        &self,
        media_hash: &str,
        tier_s: &str,
    ) -> SResult<MediaPermanentImpact> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        let plan = self.plan_original(media_hash, tier, false)?;
        let (format, _, _, _) = self
            .media_aggregate(media_hash)?
            .ok_or_else(|| "未找到原图。".to_string())?;
        if format != "jpeg" || self.media_is_lossy_output(media_hash)? {
            return Err("永久压缩只处理尚未经过有损压缩的 JPEG 原图。".into());
        }
        self.ensure_photographic_original(media_hash)?;
        if !self.media_derivatives(media_hash)?.is_empty() {
            return Err("压缩副本仍引用原图，请先删除该图的压缩副本再进行永久压缩。".into());
        }
        if !self.blob().exists(media_hash)? {
            return Err("该原图不是独立存储资源，无法安全估算可释放空间。".into());
        }
        Ok(MediaPermanentImpact {
            confirmation: self.permanent_media_confirmation(media_hash, tier, &plan)?,
            page_ids: plan.pages.into_iter().map(|p| p.page_id).collect(),
        })
    }

    /// Requires a freshly confirmed preview. This method never removes blobs
    /// or existing revisions. A failed eligibility/mark check rolls back the
    /// page changes and audit entry; generated CAS bytes are normal orphans.
    pub fn compress_media_permanent(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
        confirmation: &str,
    ) -> SResult<MediaPermanentOutcome> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let preview = self.plan_original(media_hash, tier, false)?;
        if confirmation != self.permanent_media_confirmation(media_hash, tier, &preview)? {
            return Err("页面已变化，请重新核查并确认永久压缩。".into());
        }
        let backend = self.blob();
        let before = self.referenced_file_hashes()?;
        if !before.contains(media_hash) || !backend.exists(media_hash)? {
            return Err("未找到可独立释放的原图资源。".into());
        }
        for page in &preview.pages {
            let pkg = Package::load(&self.file_get(&page.content_hash)?)?;
            if pkg.parts.iter().any(|(name, bytes)| {
                !name.starts_with("ppt/media/") && sha256_hex(bytes) == media_hash
            }) {
                return Err("原图同时用作了非图片资源，暂时无法永久压缩。".into());
            }
        }
        let plan = self.plan_original(media_hash, tier, true)?;
        let engine = plan
            .engine
            .as_ref()
            .ok_or_else(|| "缺少压缩结果".to_string())?;
        if !engine.changed || plan.pages.iter().any(|p| p.noop) {
            return Err("无法替换全部原图引用，本次不做任何修改。".into());
        }
        for p in &plan.pages {
            crate::module_model::update_page(
                &tx,
                &p.page_id,
                &p.new_hash,
                &p.title,
                &p.description,
            )
            .map_err(db_err)?;
            crate::module_model::set_page_content_full(
                &tx,
                &p.page_id,
                &p.new_hash,
                &p.new_fingerprint,
                &p.new_text_fp,
                &p.new_loose_fp,
            )
            .map_err(db_err)?;
            // The precondition proved there is no existing revision, so this
            // is the first current ledger row, not a history purge.
            crate::module_model::record_page_revision_after_edit(
                &tx,
                &p.page_id,
                "media_compress_permanent",
            )
            .map_err(db_err)?;
        }
        tx.execute(
            "INSERT INTO media_inplace_log(orig_hash, new_hash, tier, quality, orig_bytes,
             new_bytes, created_ms, author, keep_source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0)",
            params![
                media_hash,
                plan.new_media_hash,
                tier.cache_key().as_ref(),
                engine.quality,
                plan.orig_bytes,
                engine.bytes.len() as i64,
                now_ms(),
                author
            ],
        )
        .map_err(db_err)?;
        let after = self.referenced_file_hashes()?;
        if after.contains(media_hash) {
            return Err(
                "冻结演示、历史或其他资源仍引用原图。原图和页面未替换，暂时无法释放空间。".into(),
            );
        }
        // Count only actual reclaimed *physical* objects, after comparing
        // shared objects by hash, including PPTX skeletons. Do not claim
        // that the prospective saving has already happened.
        let bytes = |roots: &HashSet<String>, other: &HashSet<String>| {
            roots.difference(other).try_fold(0u64, |sum, hash| {
                backend
                    .get(hash)
                    .map(|data| sum.saturating_add(data.len() as u64))
            })
        };
        let removed = bytes(&before, &after)?;
        let added = bytes(&after, &before)?;
        let estimated_net_bytes_after_gc = removed.saturating_sub(added);
        if estimated_net_bytes_after_gc == 0 {
            return Err("压缩后预计不会减少本地占用，未替换原图。".into());
        }
        self.reset_file_gc_candidates(before.difference(&after))?;
        tx.commit().map_err(db_err)?;
        Ok(MediaPermanentOutcome {
            pages_migrated: plan.pages.len(),
            estimated_net_bytes_after_gc,
        })
    }

    /// Compress one image IN PLACE (nothing calls this by default).
    /// The canonical
    /// semantics, exactly as executed:
    ///
    ///   * Every page entity whose content package carries
    ///     the image gets a new content package with the
    ///     compressed image swapped in, landed through the
    ///     canonical content-edit chain: the entity row
    ///     (`module_pages`) and its content record
    ///     (`module_page_contents`) move together in ONE
    ///     transaction, and all three fingerprints are
    ///     recomputed from the very bytes stored (design V2
    ///     §1.3) — never a stale fingerprint left behind.
    ///   * The entity's ID never changes and no reference is
    ///     touched. A page is one global shared object, so
    ///     every referencing version — draft and formal
    ///     alike — presents the compressed content
    ///     afterwards; there is no per-version copy to
    ///     rewrite, seed or spare. That is the honest price
    ///     of the shared-entity model, and
    ///     `media_original_impact` states the formal count
    ///     plainly so the confirmation can say it before
    ///     the user commits.
    ///   * CAS writes (the new content packages) happen
    ///     before the transaction and are content-addressed,
    ///     so a rolled-back operation leaves only
    ///     unreferenced bytes, never a dangling reference.
    ///     A page revision retains the old content package for
    ///     per-page recovery; this is not a disk reclamation operation.
    ///     The audit row (`media_inplace_log`) lands in the same
    ///     transaction. The blob GC protects packages (and their
    ///     resources) while referenced by revision history or
    ///     a fully frozen snapshot.
    pub fn compress_media_original(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
    ) -> SResult<MediaOriginalOutcome> {
        let tier = MediaTier::parse(tier_s).ok_or_else(|| format!("未知压缩档位：{tier_s}"))?;
        let plan = self.plan_original(media_hash, tier, true)?;
        let engine = plan.engine.as_ref().expect("engine built with build=true");
        let active: Vec<&CanonPagePlan> = plan.pages.iter().filter(|p| !p.noop).collect();
        let mut outcome = MediaOriginalOutcome {
            media_hash: media_hash.to_string(),
            new_media_hash: plan.new_media_hash.clone(),
            tier: tier.cache_key().into_owned(),
            pages_migrated: 0,
            pages_skipped_noop: (plan.pages.len() - active.len()) as i64,
        };
        if active.is_empty() {
            return Ok(outcome);
        }
        // ---- the one transaction ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for p in &active {
            self.ensure_page_not_org_cache(&p.page_id)?;
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_contents c
                 JOIN module_pages p ON p.id=c.page_id
                 WHERE c.page_id=?1 AND c.content_hash=?2 AND p.title=?3 AND p.description=?4)",
                params![p.page_id,p.content_hash,p.title,p.description], |r| r.get(0)
            ).map_err(db_err)?;
            if !current { return Err("页面已变化，请重新扫描后再压缩。".into()); }
            // Revision ledger (line B1): the pre-compression
            // state enters the page's history before the
            // compressed content replaces it in place, so
            // the compression is restorable per page. No
            // draft or version is born (the standing media
            // ruling); only the ledger row is.
            crate::module_model::ensure_page_revision_baseline(&tx, &p.page_id)
                .map_err(db_err)?;
            crate::module_model::update_page(
                &tx,
                &p.page_id,
                &p.new_hash,
                &p.title,
                &p.description,
            )
            .map_err(db_err)?;
            crate::module_model::set_page_content_full(
                &tx,
                &p.page_id,
                &p.new_hash,
                &p.new_fingerprint,
                &p.new_text_fp,
                &p.new_loose_fp,
            )
            .map_err(db_err)?;
            crate::module_model::record_page_revision_after_edit(
                &tx,
                &p.page_id,
                "media_compress",
            )
            .map_err(db_err)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO media_inplace_log(orig_hash, new_hash, tier, quality, orig_bytes, new_bytes, created_ms, author) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                media_hash,
                plan.new_media_hash,
                tier.cache_key().as_ref(),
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

#[cfg(test)]
mod compression_safety_tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder};

    const INCH: i64 = 914_400;

    #[test]
    fn opaque_line_art_and_alpha_png_are_byte_identical() {
        for color in [ExtendedColorType::Rgb8, ExtendedColorType::Rgba8] {
            let mut bytes = Vec::new();
            let channels = usize::from(color.channel_count());
            let pixels: Vec<u8> = (0..1024 * 1024 * channels)
                .map(|i| if i / channels % 7 == 0 { 0 } else { 255 })
                .collect();
            image::codecs::png::PngEncoder::new(&mut bytes)
                .write_image(&pixels, 1024, 1024, color)
                .unwrap();
            let out = compress_image_bytes(&bytes, "png", INCH, INCH, MediaTier::Ppi96).unwrap();
            assert!(!out.changed);
            assert_eq!((out.width, out.height), (1024, 1024));
            assert_eq!(out.bytes, bytes);
        }
    }

    #[test]
    fn jpeg_cache_needs_enough_pixels_for_larger_placement() {
        let bytes = photo_like_jpeg(600, 400);
        let small =
            compress_image_bytes(&bytes, "jpeg", 3 * INCH / 2, INCH, MediaTier::Ppi96).unwrap();
        assert!(small.changed);
        assert_eq!((small.width, small.height), (144, 96));
        assert!(derivative_satisfies(&small.bytes, "jpeg", 144, 96));
        assert!(!derivative_satisfies(&small.bytes, "jpeg", 288, 192));
        assert!(!derivative_satisfies(b"missing/corrupt", "jpeg", 144, 96));
        let large =
            compress_image_bytes(&bytes, "jpeg", 3 * INCH, 2 * INCH, MediaTier::Ppi96).unwrap();
        assert!(large.changed);
        assert!(derivative_satisfies(&large.bytes, "jpeg", 288, 192));
        let no_gain =
            compress_image_bytes(&bytes, "jpeg", 20 * INCH, 20 * INCH, MediaTier::Ppi96).unwrap();
        assert!(!no_gain.changed);
        assert_eq!(no_gain.bytes, bytes);
    }

    #[test]
    fn stretched_image_preserves_resolution_on_both_axes() {
        assert_eq!(target_dims(600, 600, 2 * INCH, INCH, 150), (300, 300));
    }

    #[test]
    fn lossy_lineage_detects_outputs_but_not_sources() {
        let root = std::env::temp_dir().join(format!(
            "qimu-media-lineage-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let store = Store::open(&root).unwrap();
        store.conn.execute(
            "INSERT INTO media_inplace_log(orig_hash, new_hash, tier, quality, orig_bytes, new_bytes, created_ms)
             VALUES ('source','lossy','150',80,100,50,1), ('png','lossless','150',0,100,50,2)",
            [],
        ).unwrap();
        store.conn.execute(
            "INSERT INTO media_derivatives(orig_hash, tier, derived_hash, format, quality, orig_bytes,
             derived_bytes, width, height, created_ms)
             VALUES ('source','150','derivative','jpeg',80,100,50,100,100,1)",
            [],
        ).unwrap();
        assert!(store.media_is_lossy_output("lossy").unwrap());
        assert!(store.media_is_lossy_output("derivative").unwrap());
        assert!(!store.media_is_lossy_output("source").unwrap());
        assert!(!store.media_is_lossy_output("lossless").unwrap());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
