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

/// Human-readable rejection for every retired or unknown quality value.
/// Upper layers show this verbatim; do not reword per surface.
pub const IMAGE_QUALITY_REJECTED_MESSAGE: &str =
    "图片品质只能选原图、150 PPI 或 220 PPI；96 PPI 和自定义 PPI 已取消，请重新选择。";

/// Target PPI paired with bounded JPEG encoder quality. Never upscales.
/// User ruling 2026-12-20: only 150/220 exist. The retired 96 and
/// custom:<ppi> values are rejected at parse time everywhere; legacy
/// database rows carrying them are still recognised as lossy lineage
/// (see `legacy_tier_ppi`) but their derivatives are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTier {
    Ppi220,
    Ppi150,
}

impl MediaTier {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "220" => Some(Self::Ppi220),
            "150" => Some(Self::Ppi150),
            _ => None,
        }
    }

    /// Parse with the one shared human-readable error.
    pub fn parse_explained(s: &str) -> Result<Self, String> {
        Self::parse(s).ok_or_else(|| IMAGE_QUALITY_REJECTED_MESSAGE.to_string())
    }

    pub fn cache_key(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Ppi220 => "220".into(),
            Self::Ppi150 => "150".into(),
        }
    }

    pub fn ppi(self) -> i64 {
        match self {
            Self::Ppi220 => 220,
            Self::Ppi150 => 150,
        }
    }

    pub fn jpeg_quality(self) -> u8 {
        match self {
            Self::Ppi220 => 85,
            Self::Ppi150 => 80,
        }
    }
}

/// PPI recorded by a legacy tier string (`96`, `custom:<ppi>`), for
/// lineage/degraded accounting only. Never a selectable tier again.
pub fn legacy_tier_ppi(tier: &str) -> Option<i64> {
    if let Some(rest) = tier.strip_prefix("custom:") {
        return rest.parse::<i64>().ok().filter(|ppi| *ppi > 0);
    }
    tier.parse::<i64>().ok().filter(|ppi| *ppi > 0)
}

/// True for derivative-cache rows minted under retired tiers. Such rows
/// are never reused and are first in line for cache pruning.
pub fn is_legacy_media_tier(tier: &str) -> bool {
    MediaTier::parse(tier).is_none()
}

/// The default preserves the rendered source bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportImageQuality {
    #[default]
    Original,
    Ppi220,
    Ppi150,
}

impl ExportImageQuality {
    pub fn tier(self) -> Option<MediaTier> {
        match self {
            Self::Original => None,
            Self::Ppi220 => Some(MediaTier::Ppi220),
            Self::Ppi150 => Some(MediaTier::Ppi150),
        }
    }
}

impl std::str::FromStr for ExportImageQuality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "original" => Ok(Self::Original),
            "220" => Ok(Self::Ppi220),
            "150" => Ok(Self::Ppi150),
            _ => Err(IMAGE_QUALITY_REJECTED_MESSAGE.to_string()),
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

/// How the photographic safety gate is applied. Automatic paths
/// (export) stay conservative; a manual operation the user explicitly
/// picked may force past the *classification* verdict after a second
/// confirmation. Force never bypasses metadata/CMYK protection,
/// lossy lineage, crop/group protection, animated/high-bit-depth PNG,
/// or the never-larger rule, and a forced PNG stays PNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaGateMode {
    #[default]
    Automatic,
    ManualForce,
}

/// Options threaded through derivative / original / permanent lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaCompressOptions {
    pub gate: MediaGateMode,
}

impl MediaCompressOptions {
    pub const AUTOMATIC: Self = Self { gate: MediaGateMode::Automatic };
    pub const MANUAL_FORCE: Self = Self { gate: MediaGateMode::ManualForce };

    pub fn forced(self) -> bool {
        self.gate == MediaGateMode::ManualForce
    }
}

/// Shared false-positive warning data for forced / permanent paths.
/// The classifier is a heuristic, not a promise.
pub const MEDIA_CLASSIFIER_FALSE_POSITIVE_WARNING: &str =
    "图片安全识别是启发式判断，可能误判：带文字、水印、字幕的照片、彩色信息图、游戏截图、地图或条码图可能被当作照片压缩而变糊；旋转或裁切的二维码也可能漏检。";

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
    pub compressible: bool, // JPEG photos and PNG (scaled as PNG)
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
pub use image_kind::{
    classify_media_image, classify_media_image_detailed, MediaImageClassification,
    MediaImageKind, MediaImageRejectReason,
};

fn derivative_satisfies(bytes: &[u8], format: &str, width: i64, height: i64) -> bool {
    image_dimensions(bytes, format).is_some_and(|(w, h)| w >= width && h >= height)
}

/// Metadata the JPEG re-encode would silently drop or misrender.
/// Closed list, one口径 for every line (derivative / original /
/// permanent / export, forced or not):
///   * ICC profile (APP2), XMP (APP1), MPF extension (APP2),
///   * any EXIF (APP1) — rotation, camera, GPS, thumbnail alike,
///   * Adobe APP14 (CMYK/YCCK transform) and 4-component SOF
///     (CMYK/YCCK colour space — re-encoding as RGB shifts colour),
///   * JFIF (APP0) with non-default density or a thumbnail,
///   * comment segments (COM).
/// A plain JFIF header at 1x1 density with no thumbnail is the one
/// header the encoder reproduces faithfully, so it does not protect.
fn jpeg_requires_metadata(input: &[u8]) -> bool {
    let mut at = 2usize;
    while input.get(at) == Some(&0xff) {
        at += 1;
        while input.get(at) == Some(&0xff) {
            at += 1;
        }
        let Some(&marker) = input.get(at) else { break };
        at += 1;
        // Standalone markers carry no length.
        if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let Some(size) = input.get(at..at + 2) else { break };
        let size = u16::from_be_bytes([size[0], size[1]]) as usize;
        if size < 2 {
            break;
        }
        let Some(segment) = input.get(at + 2..at + size) else { break };
        match marker {
            // APP0 JFIF: protect density/thumbnail the encoder drops.
            0xe0 if segment.starts_with(b"JFIF\0") => {
                // units(1) xdensity(2) ydensity(2) thumb w/h(2)
                if segment.len() >= 12
                    && (segment[7] != 0
                        || segment[8..10] != [0, 1]
                        || segment[10..12] != [0, 1]
                        || segment.get(12).copied().unwrap_or(0) != 0
                        || segment.get(13).copied().unwrap_or(0) != 0)
                {
                    return true;
                }
            }
            // APP1 EXIF or XMP, APP2 ICC or MPF, APP14 Adobe, COM.
            0xe1 if segment.starts_with(b"Exif\0\0")
                || segment.starts_with(b"http://ns.adobe.com/xap/1.0/\0")
                || segment.starts_with(b"http://ns.adobe.com/xmp/extension/\0") =>
            {
                return true;
            }
            0xe2 if segment.starts_with(b"ICC_PROFILE\0")
                || segment.starts_with(b"MP Extension\0") =>
            {
                return true;
            }
            0xee if segment.starts_with(b"Adobe") => return true,
            0xfe => return true,
            // SOF0..SOF15 except DHT/JPG/DAC: 4 components = CMYK/YCCK.
            0xc0..=0xcf if marker != 0xc4 && marker != 0xc8 && marker != 0xcc => {
                if segment.get(5).copied().unwrap_or(3) >= 4 {
                    return true;
                }
            }
            _ => {}
        }
        at += size;
    }
    false
}

/// Why the engine kept an image byte-for-byte. `code` is stable for
/// counting/UI; `message` is the shared human wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaPreserveReason {
    AlreadyAtTarget,
    EncodedNotSmaller,
    ComplexPlacement,
    AlreadyLossy,
    Classification(MediaImageRejectReason),
}

impl MediaPreserveReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::AlreadyAtTarget => "already_at_target",
            Self::EncodedNotSmaller => "encoded_not_smaller",
            Self::ComplexPlacement => "complex_placement",
            Self::AlreadyLossy => "already_lossy",
            Self::Classification(reason) => reason.code(),
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::AlreadyAtTarget => "图片已达到该档位尺寸，无需压缩",
            Self::EncodedNotSmaller => "压缩后不比原图小，已保留原图",
            Self::ComplexPlacement => "图片涉及裁剪或组合缩放，保留原图",
            Self::AlreadyLossy => "图片已被有损压缩，为避免再次损失画质保留现状",
            Self::Classification(reason) => reason.message(),
        }
    }
}

/// Engine result plus the preservation reason when unchanged.
#[derive(Debug, Clone)]
pub struct MediaCompressResult {
    pub image: CompressedImage,
    pub preserved: Option<MediaPreserveReason>,
}

/// Compress one image at `tier` against its display size.
/// JPEG photos downscale + re-encode; PNG downscales as PNG with
/// transparency preserved and is never converted to JPEG (forced
/// included). Original-tier handling lives in the callers: this
/// engine is only invoked for 150/220, and an already-fitting image
/// of either format returns byte-for-byte.
pub fn compress_image_bytes(
    input: &[u8],
    format: &str,
    disp_w_emu: i64,
    disp_h_emu: i64,
    tier: MediaTier,
) -> Result<CompressedImage, String> {
    Ok(compress_image_bytes_detailed(
        input,
        format,
        disp_w_emu,
        disp_h_emu,
        tier,
        MediaCompressOptions::AUTOMATIC,
    )?
    .image)
}

pub fn compress_image_bytes_with_options(
    input: &[u8],
    format: &str,
    disp_w_emu: i64,
    disp_h_emu: i64,
    tier: MediaTier,
    options: MediaCompressOptions,
) -> Result<CompressedImage, String> {
    Ok(compress_image_bytes_detailed(input, format, disp_w_emu, disp_h_emu, tier, options)?.image)
}

pub fn compress_image_bytes_detailed(
    input: &[u8],
    format: &str,
    disp_w_emu: i64,
    disp_h_emu: i64,
    tier: MediaTier,
    options: MediaCompressOptions,
) -> Result<MediaCompressResult, String> {
    use image::ImageEncoder;
    if format != "png" && format != "jpeg" {
        return Err(format!("格式 {format} 不在可压缩范围内"));
    }
    let (w, h) = image_dimensions(input, format).ok_or_else(|| "无法读取图片尺寸".to_string())?;
    let unchanged = |reason: MediaPreserveReason| MediaCompressResult {
        image: CompressedImage {
            bytes: input.to_vec(),
            format: format.to_string(),
            quality: 0,
            width: w,
            height: h,
            changed: false,
        },
        preserved: Some(reason),
    };
    let (tw, th) = target_dims(w, h, disp_w_emu, disp_h_emu, tier.ppi());
    // Re-encoding an already fitting image just buys generation loss
    // (JPEG) or a pointless resample (PNG).
    if (tw, th) == (w, h) {
        return Ok(unchanged(MediaPreserveReason::AlreadyAtTarget));
    }
    if format == "png" {
        let (classification, _) = image_kind::inspect_media_image(input, format, false);
        if classification.kind != MediaImageKind::LosslessScalable {
            return Ok(unchanged(MediaPreserveReason::Classification(
                classification.reason,
            )));
        }
        let decoded = image::load_from_memory_with_format(input, image::ImageFormat::Png)
            .map_err(|e| format!("PNG 解码失败：{e}"))?;
        let rgba = decoded
            .resize_exact(tw as u32, th as u32, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("PNG 编码失败：{e}"))?;
        if bytes.len() >= input.len() {
            return Ok(unchanged(MediaPreserveReason::EncodedNotSmaller));
        }
        return Ok(MediaCompressResult {
            image: CompressedImage {
                bytes,
                format: "png".to_string(),
                quality: 0,
                width: tw,
                height: th,
                changed: true,
            },
            preserved: None,
        });
    }
    let (classification, decoded) =
        image_kind::inspect_media_image(input, format, options.forced());
    let Some(img) = decoded else {
        return Ok(unchanged(MediaPreserveReason::Classification(
            classification.reason,
        )));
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
        return Ok(unchanged(MediaPreserveReason::EncodedNotSmaller));
    }
    Ok(MediaCompressResult {
        image: CompressedImage {
            bytes,
            format: "jpeg".to_string(),
            quality: i64::from(tier.jpeg_quality()),
            width: tw,
            height: th,
            changed: true,
        },
        preserved: None,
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
/// Parts that can place an image: slides, layouts, masters (their
/// background fills and master-carried pictures count at the same
///口径 as slide placements), notes slides/masters, charts, SmartArt
/// diagrams and drawings. A placement found in any of these counts
/// toward the image's maximum display size and crop/group protection;
/// a blip with no extent above it (background fill, chart/diagram
/// fill) counts at full slide size rather than being invisible.
fn is_placement_part(name: &str) -> bool {
    name.ends_with(".xml")
        && [
            "ppt/slides/",
            "ppt/slideLayouts/",
            "ppt/slideMasters/",
            "ppt/notesSlides/",
            "ppt/notesMasters/",
            "ppt/charts/",
            "ppt/diagrams/",
            "ppt/drawings/",
            "ppt/theme/",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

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
            .filter(|k| is_placement_part(k))
            .cloned(),
    );
    xml_parts.sort();
    xml_parts.dedup();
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
                    let compressible = format == "jpeg" || format == "png";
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

    /// Compress one image into a registered derivative at `tier`.
    pub fn compress_media_derivative(
        &self,
        orig_hash: &str,
        tier_s: &str,
    ) -> SResult<Option<MediaDerivativeRec>> {
        self.compress_media_derivative_with_options(
            orig_hash,
            tier_s,
            MediaCompressOptions::AUTOMATIC,
        )
    }

    /// Manual derivative line. Reuse a same-tier record only when it
    /// is the same format, at least the tier's JPEG quality (PNG:
    /// quality 0), covers the current display size, is smaller than
    /// the original, and its bytes still hash to the registration.
    /// Legacy 96/custom rows are never reused (their tier no longer
    /// parses) and never satisfy a 150/220 request. With
    /// `ManualForce`, a JPEG the classifier kept is encoded anyway;
    /// PNG scales as PNG either way.
    pub fn compress_media_derivative_with_options(
        &self,
        orig_hash: &str,
        tier_s: &str,
        options: MediaCompressOptions,
    ) -> SResult<Option<MediaDerivativeRec>> {
        let tier = MediaTier::parse_explained(tier_s)?;
        self.scan_media()?;
        let (format, orig_bytes, disp_w, disp_h) = self
            .media_aggregate(orig_hash)?
            .ok_or_else(|| "未找到该图片（不在任何页面内容中）".to_string())?;
        if format != "jpeg" && format != "png" {
            return Err(format!("格式 {format} 不可压缩"));
        }
        let bytes = self.media_part_bytes(orig_hash)?;
        let (w, h) =
            image_dimensions(&bytes, &format).ok_or_else(|| "无法读取图片尺寸".to_string())?;
        let (need_w, need_h) = target_dims(w, h, disp_w, disp_h, tier.ppi());
        if (need_w, need_h) == (w, h) {
            return Ok(None);
        }
        if format == "jpeg" && self.media_is_lossy_output(orig_hash)? {
            return Err(
                "这张图片已被有损压缩。为避免再次损失画质，请从历史修订恢复原图后再压缩。".into(),
            );
        }
        if format == "jpeg"
            && !options.forced()
            && classify_media_image(&bytes, &format) != MediaImageKind::Photographic
        {
            return Ok(None);
        }
        let tier_key = tier.cache_key();
        if let Some(rec) = self
            .media_derivatives(orig_hash)?
            .into_iter()
            .find(|d| d.tier == tier_key.as_ref())
        {
            let quality_ok = if format == "jpeg" {
                rec.quality >= i64::from(tier.jpeg_quality())
            } else {
                rec.quality == 0
            };
            if rec.format == format
                && quality_ok
                && rec.derived_bytes < orig_bytes
                && rec.width >= need_w
                && rec.height >= need_h
                && self.file_get(&rec.derived_hash).ok().is_some_and(|cached| {
                    (cached.len() as i64) < orig_bytes
                        && derivative_satisfies(&cached, &format, need_w, need_h)
                        && sha256_hex(&cached) == rec.derived_hash
                })
            {
                return Ok(Some(rec));
            }
        }
        let out = compress_image_bytes_with_options(&bytes, &format, disp_w, disp_h, tier, options)?;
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

    /// Prune the derivative cache under `policy`: legacy-tier rows
    /// first, then TTL-expired, then oldest (LRU by registration
    /// time) until the total registered derived bytes fit the quota.
    /// Deleting a registration releases its `orig_hash` GC root and
    /// orphans the derived bytes for the ordinary grace-period sweep;
    /// no page content is touched. This is the core seat for the
    /// server cache policy — the server line decides when to call it
    /// (and may pass a tighter policy than the conservative default).
    pub fn prune_media_derivative_cache(
        &self,
        policy: MediaCachePolicy,
    ) -> SResult<MediaCachePruneReport> {
        prune_derivative_cache_conn(&self.conn, policy, now_ms(), None)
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

    /// Degraded = a JPEG in the export whose known lossy lineage
    /// (this library's registry, including legacy 96/custom rows)
    /// falls short of what this export asks for: either its actual
    /// pixels are below the largest placement's need at the selected
    /// tier, or its recorded JPEG quality is below the tier quality.
    /// Original tier reports the same shortfall against 220/85 as the
    /// reference, but only ever looks up lineage for hashes actually
    /// present in the packages — never a full lineage scan.
    fn count_export_degraded_images(
        &self,
        usage: &HashMap<String, ExportImageUsage>,
        quality: ExportImageQuality,
    ) -> SResult<usize> {
        let (ppi, min_quality) = match quality.tier() {
            Some(tier) => (tier.ppi(), i64::from(tier.jpeg_quality())),
            None => (220, 85),
        };
        let mut degraded = 0usize;
        for (hash, use_) in usage {
            if use_.format != "jpeg" {
                continue;
            }
            let lineage: Option<(String, i64)> = self
                .conn
                .query_row(
                    "SELECT tier, quality FROM (
                        SELECT tier, quality FROM media_inplace_log
                         WHERE new_hash=?1 AND quality>0
                        UNION ALL
                        SELECT tier, quality FROM media_derivatives
                         WHERE derived_hash=?1 AND quality>0
                     ) ORDER BY quality ASC LIMIT 1",
                    params![hash],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            let Some((_tier_s, recorded_quality)) = lineage else {
                continue;
            };
            let need_w = ((use_.display_width as i128 * ppi as i128).max(0) + 914_399) / 914_400;
            let need_w = need_w as i64;
            let need_h = ((use_.display_height as i128 * ppi as i128).max(0) + 914_399) / 914_400;
            let need_h = need_h as i64;
            let pixels_short = use_.display_width > 0
                && use_.display_height > 0
                && (use_.width < need_w || use_.height < need_h);
            if pixels_short || recorded_quality < min_quality {
                degraded += 1;
            }
        }
        Ok(degraded)
    }

    /// Prepare the same export snapshot, but mark its writeback as disabled.
    /// Validate the source-work budget before scanning or fetching derivatives.
    pub fn media_derivative_plan_for_estimate(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
    ) -> SResult<MediaDerivativePlan> {
        check_pptx_estimate_budget(pkgs, quality.tier().is_some())?;
        self.media_derivative_plan_with_options(
            pkgs,
            quality,
            MediaPlanOptions { write_back: false },
        )
    }

    pub fn media_derivative_plan(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
    ) -> SResult<MediaDerivativePlan> {
        self.media_derivative_plan_with_options(pkgs, quality, MediaPlanOptions::default())
    }

    // Resolve geometry, cache hits, lineage and classification while
    // the store is available. A missing cache entry is not a failed
    // export: safe images are encoded later, outside the Store lock.
    // Originals, complex placements and classifier-kept JPEGs pass
    // through byte for byte and are counted by reason. A read-only
    // Store (or write_back=false) plans generation in memory only and
    // never registers a derivative.
    pub fn media_derivative_plan_with_options(
        &self,
        pkgs: &[Package],
        quality: ExportImageQuality,
        options: MediaPlanOptions,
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
        // Collect usage first: degraded accounting and the plan share
        // one geometry pass over the packages.
        let mut needed: HashMap<String, ExportImageUsage> = HashMap::new();
        for pkg in pkgs {
            let protected = protected_media(pkg);
            for part in package_media(pkg) {
                if (part.format != "jpeg" && part.format != "png")
                    || part.width <= 0
                    || part.height <= 0
                {
                    continue;
                }
                let usage = needed.entry(part.hash.clone()).or_insert_with(|| {
                    ExportImageUsage {
                        format: part.format.clone(),
                        source_bytes: part.bytes,
                        width: part.width,
                        height: part.height,
                        source: pkg
                            .parts
                            .get(&part.part_name)
                            .cloned()
                            .unwrap_or_default(),
                        ..ExportImageUsage::default()
                    }
                });
                usage.display_width = usage.display_width.max(part.disp_w_emu);
                usage.display_height = usage.display_height.max(part.disp_h_emu);
                usage.preserve |= protected
                    .as_ref()
                    .is_none_or(|set| set.contains(&part.part_name))
                    || part.disp_w_emu <= 0
                    || part.disp_h_emu <= 0;
            }
        }
        plan.degraded = self.count_export_degraded_images(&needed, quality)?;
        let Some(tier) = quality.tier() else {
            return Ok(plan);
        };
        let tier_key = tier.cache_key();
        let mut preserved: HashMap<&'static str, MediaPreservedCount> = HashMap::new();
        let mut note_preserved = |reason: MediaPreserveReason| {
            let entry = preserved.entry(reason.code()).or_insert_with(|| {
                MediaPreservedCount {
                    code: reason.code().to_string(),
                    message: reason.message().to_string(),
                    count: 0,
                }
            });
            entry.count += 1;
        };
        for (hash, usage) in needed {
            let (required_w, required_h) = target_dims(
                usage.width,
                usage.height,
                usage.display_width,
                usage.display_height,
                tier.ppi(),
            );
            if (required_w, required_h) == (usage.width, usage.height) {
                note_preserved(MediaPreserveReason::AlreadyAtTarget);
                continue;
            }
            if usage.preserve {
                note_preserved(MediaPreserveReason::ComplexPlacement);
                continue;
            }
            if usage.format == "jpeg" && self.media_is_lossy_output(&hash)? {
                // Already lossy (any tier incl. legacy 96/custom):
                // never re-encode, never reuse a second-generation row.
                note_preserved(MediaPreserveReason::AlreadyLossy);
                continue;
            }
            // Classification gate (cached by content hash). PNG is
            // lossless-scalable unless animated/high-bit-depth.
            let classification = classify_media_image_detailed(&usage.source, &usage.format);
            let eligible = if usage.format == "png" {
                classification.kind == MediaImageKind::LosslessScalable
            } else {
                classification.kind == MediaImageKind::Photographic
            };
            if !eligible {
                note_preserved(MediaPreserveReason::Classification(classification.reason));
                continue;
            }
            // Cache reuse: same tier only (legacy rows never match),
            // same format, JPEG quality at least the tier's, covers
            // the required geometry, smaller than the original, and
            // bytes still hash to the registration.
            let row: Option<(String, String, i64, i64, i64, i64)> = self
                .conn
                .query_row(
                    "SELECT derived_hash, format, quality, derived_bytes, width, height \
                     FROM media_derivatives WHERE orig_hash=?1 AND tier=?2",
                    params![hash, tier_key.as_ref()],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .ok();
            let observed = row.as_ref().map(|r| r.0.clone());
            let quality_ok = row.as_ref().is_some_and(|r| {
                if usage.format == "jpeg" {
                    r.2 >= i64::from(tier.jpeg_quality())
                } else {
                    r.2 == 0
                }
            });
            let hit = row.as_ref().and_then(|r| {
                if r.1 != usage.format || !quality_ok || r.3 >= usage.source_bytes {
                    return None;
                }
                self.file_get(&r.0).ok().filter(|bytes| {
                    (bytes.len() as i64) < usage.source_bytes
                        && sha256_hex(bytes) == r.0
                        && media_format("", bytes) == usage.format
                        && derivative_satisfies(bytes, &usage.format, required_w, required_h)
                })
            });
            if let Some(bytes) = hit {
                plan.entries.insert(hash, bytes);
            } else {
                plan.pending.insert(
                    hash,
                    ExportEncode {
                        format: usage.format.clone(),
                        display_width: usage.display_width,
                        display_height: usage.display_height,
                        required_w,
                        required_h,
                        observed,
                    },
                );
            }
        }
        plan.preserved = preserved.into_values().collect();
        plan.preserved.sort_by(|a, b| a.code.cmp(&b.code));
        if !plan.pending.is_empty() {
            // A read-only connection must not register derivatives:
            // generation still happens in memory for this export.
            let readonly = self
                .conn
                .is_readonly(rusqlite::DatabaseName::Main)
                .unwrap_or(false);
            plan.cache = Some(ExportMediaCache {
                db: self.root.join("qimu.db"),
                blob: self.blob(),
                tier,
                write_back: options.write_back && !readonly,
            });
        }
        Ok(plan)
    }
}

/// Plan-level switches. `write_back=false` is the estimate /
/// read-only seat: generate in memory, register nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaPlanOptions {
    pub write_back: bool,
}

impl Default for MediaPlanOptions {
    fn default() -> Self {
        Self { write_back: true }
    }
}

/// One preserved-reason bucket of an export plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MediaPreservedCount {
    pub code: String,
    pub message: String,
    pub count: usize,
}

/// Server derivative-cache policy (core seat). The default total is
/// deliberately conservative; the server line may tighten it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaCachePolicy {
    pub max_total_bytes: u64,
    pub ttl_ms: i64,
}

impl Default for MediaCachePolicy {
    fn default() -> Self {
        Self {
            max_total_bytes: 256 * 1024 * 1024,
            ttl_ms: 90 * 24 * 60 * 60 * 1000,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MediaCachePruneReport {
    pub removed: usize,
    pub removed_legacy: usize,
    pub removed_expired: usize,
    pub removed_lru: usize,
    pub freed_registered_bytes: u64,
    pub remaining_registered_bytes: u64,
}

/// Shared prune implementation for the Store seat and the export
/// writeback path. `protect` spares one (orig_hash, tier) row — the
/// one just written — from LRU eviction.
fn prune_derivative_cache_conn(
    conn: &rusqlite::Connection,
    policy: MediaCachePolicy,
    now: i64,
    protect: Option<(&str, &str)>,
) -> SResult<MediaCachePruneReport> {
    let mut report = MediaCachePruneReport::default();
    let mut rows: Vec<(String, String, i64, i64)> = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT orig_hash, tier, derived_bytes, created_ms \
                 FROM media_derivatives ORDER BY created_ms ASC",
            )
            .map_err(db_err)?;
        let mapped = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(db_err)?;
        for row in mapped {
            rows.push(row.map_err(db_err)?);
        }
    }
    let mut total: u64 = rows.iter().map(|r| r.2.max(0) as u64).sum();
    // Order: legacy tiers, then expired, then oldest-first LRU.
    let mut ordered: Vec<(u8, usize)> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let class = if is_legacy_media_tier(&r.1) {
                0
            } else if policy.ttl_ms > 0 && now - r.3 > policy.ttl_ms {
                1
            } else {
                2
            };
            (class, i)
        })
        .collect();
    ordered.sort_by_key(|(class, i)| (*class, rows[*i].3));
    for (class, i) in ordered {
        let (orig, tier, bytes, created) = &rows[i];
        let expired = policy.ttl_ms > 0 && now - created > policy.ttl_ms;
        let must_go = class == 0 || expired || total > policy.max_total_bytes;
        if !must_go {
            continue;
        }
        if protect.is_some_and(|(o, t)| o == orig && t == tier) && class == 2 {
            continue;
        }
        let n = conn
            .execute(
                "DELETE FROM media_derivatives WHERE orig_hash=?1 AND tier=?2",
                params![orig, tier],
            )
            .map_err(db_err)?;
        if n > 0 {
            report.removed += 1;
            match class {
                0 => report.removed_legacy += 1,
                1 => report.removed_expired += 1,
                _ => report.removed_lru += 1,
            }
            let freed = (*bytes).max(0) as u64;
            report.freed_registered_bytes += freed;
            total = total.saturating_sub(freed);
        }
    }
    report.remaining_registered_bytes = total;
    Ok(report)
}

#[derive(Default)]
struct ExportImageUsage {
    format: String,
    source_bytes: i64,
    width: i64,
    height: i64,
    display_width: i64,
    display_height: i64,
    preserve: bool,
    source: Vec<u8>,
}

#[derive(Debug, Clone)]
struct ExportEncode {
    format: String,
    display_width: i64,
    display_height: i64,
    required_w: i64,
    required_h: i64,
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
    /// Overwrite discipline (the registry key is (orig_hash, tier) and
    /// carries no geometry): a new registration replaces the observed
    /// row only when it is at least as large in both axes — a small
    /// placement export must not shrink a manual large derivative —
    /// or when the observed row is below this tier's JPEG quality.
    /// After writing, the conservative cache policy prunes legacy /
    /// expired / LRU rows (sparing the row just written).
    fn remember(&self, orig_hash: &str, orig_bytes: usize, pending: &ExportEncode, out: &CompressedImage) -> SResult<()> {
        let conn = rusqlite::Connection::open_with_flags(
            &self.db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        ).map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_millis(250)).map_err(db_err)?;
        let tier_key = self.tier.cache_key();
        let derived_hash = sha256_hex(&out.bytes);
        crate::store_files::ensure_blob(self.blob.as_ref(), &derived_hash, &out.bytes)?;
        let args = params![
            orig_hash, tier_key.as_ref(), derived_hash, out.format, out.quality,
            orig_bytes as i64, out.bytes.len() as i64, out.width, out.height, now_ms(),
            pending.observed,
        ];
        conn.execute(
            "INSERT INTO media_derivatives(orig_hash,tier,derived_hash,format,quality,orig_bytes,derived_bytes,width,height,created_ms)
             SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10
             WHERE (?11 IS NULL OR EXISTS (SELECT 1 FROM media_derivatives
                 WHERE orig_hash=?1 AND tier=?2 AND derived_hash=?11))
             ON CONFLICT(orig_hash,tier) DO UPDATE SET
                 derived_hash=excluded.derived_hash, format=excluded.format,
                 quality=excluded.quality, orig_bytes=excluded.orig_bytes,
                 derived_bytes=excluded.derived_bytes, width=excluded.width,
                 height=excluded.height, created_ms=excluded.created_ms
             WHERE media_derivatives.derived_hash=?11
               AND ((excluded.width>=media_derivatives.width
                     AND excluded.height>=media_derivatives.height)
                    OR media_derivatives.quality<excluded.quality
                    OR media_derivatives.format<>excluded.format)",
            args,
        ).map_err(db_err)?;
        let _ = prune_derivative_cache_conn(
            &conn,
            MediaCachePolicy::default(),
            now_ms(),
            Some((orig_hash, tier_key.as_ref())),
        );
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
        if is_placement_part(part) {
            let xml = std::str::from_utf8(bytes).ok()?;
            let root = parse_xml(xml, part).ok()?;
            walk(&root, false, &rels_map(pkg, part), &mut out);
        }
    }
    Some(out)
}

/// How to substitute images for one export, without changing page
/// contents. JPEG entries are photographic-gated; PNG entries are
/// scaled PNG. `preserved` counts, by reason, the distinct images
/// kept byte-for-byte at this tier.
#[derive(Clone, Default)]
pub struct MediaDerivativePlan {
    entries: HashMap<String, Vec<u8>>,
    pending: HashMap<String, ExportEncode>,
    cache: Option<ExportMediaCache>,
    degraded: usize,
    preserved: Vec<MediaPreservedCount>,
}

impl MediaDerivativePlan {
    /// Distinct images whose current bytes fall short of the
    /// requested tier (pixels or recorded JPEG quality).
    pub fn degraded_images(&self) -> usize {
        self.degraded
    }

    /// Distinct images kept byte-for-byte, counted by reason.
    pub fn preserved_counts(&self) -> &[MediaPreservedCount] {
        &self.preserved
    }

    /// Safety-kept report rows (reason message -> image count)
    /// for estimate / export-completion notices: every preserved
    /// bucket except `already_at_target`, which is not a safety
    /// verdict — the image simply already fits the tier.
    pub fn safety_kept_reasons(&self) -> Vec<(String, usize)> {
        self.preserved
            .iter()
            .filter(|c| c.code != "already_at_target" && c.count > 0)
            .map(|c| (c.message.clone(), c.count))
            .collect()
    }

    /// Whether applying this plan may register new derivatives.
    /// False for estimates and read-only stores.
    pub fn cache_write_back(&self) -> bool {
        self.cache.as_ref().is_some_and(|cache| cache.write_back)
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
    let mut swapped = 0;
    for (name, bytes) in pkg.parts.iter_mut() {
        if !name.starts_with("ppt/media/") {
            continue;
        }
        let format = ext_format(name);
        if format != "jpeg" && format != "png" {
            continue;
        }
        let hash = sha256_hex(bytes);
        if let Some(replacement) = plan.entries.get(&hash) {
            // The plan already classified the source (cached by hash)
            // and validated format/quality/geometry/size.
            if media_format(name, replacement) == format {
                bytes.clone_from(replacement);
                swapped += 1;
            }
        } else if let (Some(cache), Some(job)) = (&plan.cache, plan.pending.get(&hash)) {
            if job.format != format {
                continue;
            }
            let replacement = generated.entry(hash.clone()).or_insert_with(|| {
                let result = compress_image_bytes(
                    bytes, &job.format, job.display_width, job.display_height, cache.tier,
                ).ok().filter(|out| out.changed && out.format == job.format)?;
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
    /// Images kept byte-for-byte by the safety gate, counted by
    /// reason message (from `MediaDerivativePlan::preserved_counts`).
    /// `serde(default)` so an older server's estimate (without the
    /// field) still parses on a newer client.
    #[serde(default)]
    pub safety_kept_reasons: Vec<(String, usize)>,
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
            if may_encode && name.starts_with("ppt/media/")
                && (ext_format(name) == "jpeg" || ext_format(name) == "png")
            {
                if let Some((w, h)) = image_dimensions(bytes, &ext_format(name)) {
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
        safety_kept_reasons: plan.safety_kept_reasons(),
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
                (orig_hash,tier,derived_hash,format,quality,orig_bytes,derived_bytes,width,height,created_ms)
             VALUES(?1,?2,?3,'jpeg',85,?4,?5,?6,?7,?8)",
            params![sha256_hex(original), tier, hash, original.len() as i64, result.len() as i64,
                    image_dimensions(result, "jpeg").map_or(0, |d| d.0),
                    image_dimensions(result, "jpeg").map_or(0, |d| d.1), created],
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
        let readonly = store.media_derivative_plan_for_estimate(std::slice::from_ref(&small), Ppi150).unwrap();
        let mut dry_run = small.clone();
        assert_eq!(apply_media_derivative_plan(&mut dry_run, &readonly), 1);
        let compressed = &dry_run.parts["ppt/media/photo.jpg"];
        assert!(compressed.len() < source.len());
        assert!(store.media_derivatives(&hash).unwrap().is_empty());
        assert!(store.file_get(&sha256_hex(compressed)).is_err());
        let real = store.media_derivative_plan(std::slice::from_ref(&small), Ppi150).unwrap();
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
        // Legacy 96 row is never reused for a 150 request.
        assert_ne!(resolve(Ppi150, just_small), low);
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
        register(&store, &source, "150", &photo_like_jpeg(160, 160), 1);
        let mut export = package(&source, 914_400);
        let plan = store.media_derivative_plan(std::slice::from_ref(&export), ExportImageQuality::Ppi150).unwrap();
        assert_eq!(plan.entries.len(), 0, "classifier-kept source must not reuse cache");
        assert!(plan.preserved_counts().iter().any(|c| c.count == 1));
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
        let encoded = compress_image_bytes(&source, "jpeg", 914_400, 914_400, MediaTier::Ppi150).unwrap();
        assert!(!encoded.changed);
        assert_eq!(encoded.bytes, source);
        register(&store, &source, "150", &photo_like_jpeg(160, 160), 1);
        let mut export = package(&source, 914_400);
        let plan = store.media_derivative_plan(std::slice::from_ref(&export), ExportImageQuality::Ppi150).unwrap();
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
        for (quality, expected) in [(Original, 1), (Ppi220, 1), (Ppi150, 1)] {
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
    fn retired_96_and_custom_tiers_are_rejected_with_human_message() {
        for invalid in ["96", "custom:72", "custom:150", "custom:600", "180", "latest", ""] {
            assert!(MediaTier::parse(invalid).is_none(), "{invalid}");
            assert_eq!(
                MediaTier::parse_explained(invalid).unwrap_err(),
                IMAGE_QUALITY_REJECTED_MESSAGE
            );
            let err = serde_json::from_value::<ExportImageQuality>(
                serde_json::json!(invalid),
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains("96 PPI 和自定义 PPI 已取消"), "{err}");
        }
        assert!(serde_json::from_value::<ExportImageQuality>(serde_json::json!(150)).is_err());
        // Legacy lineage still parses for accounting.
        assert_eq!(legacy_tier_ppi("96"), Some(96));
        assert_eq!(legacy_tier_ppi("custom:180"), Some(180));
        assert!(is_legacy_media_tier("96"));
        assert!(is_legacy_media_tier("custom:150"));
        assert!(!is_legacy_media_tier("150"));
    }

    #[test]
    fn export_image_quality_wire_values_are_stable() {
        for (value, quality) in [
            ("original", ExportImageQuality::Original),
            ("220", ExportImageQuality::Ppi220),
            ("150", ExportImageQuality::Ppi150),
        ] {
            let wire = serde_json::json!(value);
            assert_eq!(serde_json::to_value(quality).unwrap(), wire);
            assert_eq!(serde_json::from_value::<ExportImageQuality>(wire).unwrap(), quality);
        }
    }

    #[test]
    fn png_export_scales_as_png_and_preserves_alpha() {
        use image::ImageEncoder;
        let root = std::env::temp_dir().join(crate::auth::new_id("export-png-scale"));
        let store = Store::open(&root).unwrap();
        let pixels = image::RgbaImage::from_fn(900, 900, |x, y| {
            image::Rgba([
                (x % 251) as u8,
                (y % 241) as u8,
                ((x + y) % 239) as u8,
                if x < 450 { 0 } else { 200 },
            ])
        });
        let mut source = Vec::new();
        image::codecs::png::PngEncoder::new(&mut source)
            .write_image(pixels.as_raw(), 900, 900, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut parts = std::collections::BTreeMap::new();
        parts.insert("ppt/media/photo.png".into(), source.clone());
        parts.insert("ppt/slideLayouts/layout.xml".into(), br#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:pic><p:blipFill><a:blip r:embed="rId1"/></p:blipFill><p:spPr><a:xfrm><a:ext cx="914400" cy="914400"/></a:xfrm></p:spPr></p:pic></p:sldLayout>"#.to_vec());
        parts.insert(
            "ppt/slideLayouts/_rels/layout.xml.rels".into(),
            rels_xml(&[("rId1".into(), "image".into(), "../media/photo.png".into(), false)])
                .into_bytes(),
        );
        let pkg = Package { parts };
        // Original: byte-for-byte.
        let plan = store
            .media_derivative_plan(std::slice::from_ref(&pkg), ExportImageQuality::Original)
            .unwrap();
        let mut export = pkg.clone();
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 0);
        assert_eq!(export.parts["ppt/media/photo.png"], source);
        // 150: scaled PNG, alpha intact, registered as png/quality 0.
        let plan = store
            .media_derivative_plan(std::slice::from_ref(&pkg), ExportImageQuality::Ppi150)
            .unwrap();
        let mut export = pkg.clone();
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 1);
        let out = &export.parts["ppt/media/photo.png"];
        assert_eq!(media_format("photo.png", out), "png");
        assert_eq!(image_dimensions(out, "png"), Some((150, 150)));
        let decoded = image::load_from_memory_with_format(out, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.get_pixel(10, 75)[3], 0);
        assert_eq!(decoded.get_pixel(140, 75)[3], 200);
        let rows = store.media_derivatives(&sha256_hex(&source)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].format, "png");
        assert_eq!(rows[0].quality, 0);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn readonly_store_plan_generates_without_registering() {
        let root = std::env::temp_dir().join(crate::auth::new_id("readonly-plan"));
        let store = Store::open(&root).unwrap();
        let source = photo_like_jpeg(900, 900);
        let pkg = package(&source, 914_400);
        let reader = Store::open_readonly(&root).unwrap();
        let plan = reader
            .media_derivative_plan(std::slice::from_ref(&pkg), ExportImageQuality::Ppi150)
            .unwrap();
        assert!(!plan.cache_write_back());
        let mut export = pkg.clone();
        assert_eq!(apply_media_derivative_plan(&mut export, &plan), 1);
        assert!(store
            .media_derivatives(&sha256_hex(&source))
            .unwrap()
            .is_empty());
        drop(reader);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_prune_removes_legacy_expired_and_lru_over_quota() {
        let root = std::env::temp_dir().join(crate::auth::new_id("cache-prune"));
        let store = Store::open(&root).unwrap();
        let now = now_ms();
        for (orig, tier, bytes, created) in [
            ("a", "96", 100i64, now),
            ("b", "custom:180", 100, now),
            ("c", "150", 100, now - 100 * 24 * 60 * 60 * 1000),
            ("d", "150", 500, now - 2000),
            ("e", "220", 500, now - 1000),
        ] {
            store.conn.execute(
                "INSERT INTO media_derivatives(orig_hash,tier,derived_hash,format,quality,orig_bytes,derived_bytes,width,height,created_ms) VALUES(?1,?2,?1,'jpeg',80,1000,?3,10,10,?4)",
                params![orig, tier, bytes, created],
            ).unwrap();
        }
        let report = store
            .prune_media_derivative_cache(MediaCachePolicy {
                max_total_bytes: 600,
                ttl_ms: 90 * 24 * 60 * 60 * 1000,
            })
            .unwrap();
        assert_eq!(report.removed_legacy, 2);
        assert_eq!(report.removed_expired, 1);
        assert_eq!(report.removed_lru, 1);
        assert_eq!(report.remaining_registered_bytes, 500);
        let left: Vec<String> = store
            .conn
            .prepare("SELECT orig_hash FROM media_derivatives")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(left, vec!["e".to_string()]);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn notes_placement_counts_toward_display_size() {
        let source = photo_like_jpeg(900, 900);
        let mut pkg = package(&source, 914_400);
        // Same image placed large on a notes slide: max display grows.
        pkg.parts.insert(
            "ppt/notesSlides/notesSlide1.xml".into(),
            br#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:pic><p:blipFill><a:blip r:embed="rId1"/></p:blipFill><p:spPr><a:xfrm><a:ext cx="2743200" cy="2743200"/></a:xfrm></p:spPr></p:pic></p:notes>"#.to_vec(),
        );
        pkg.parts.insert(
            "ppt/notesSlides/_rels/notesSlide1.xml.rels".into(),
            rels_xml(&[("rId1".into(), "image".into(), "../media/photo.jpg".into(), false)])
                .into_bytes(),
        );
        let media = package_media(&pkg);
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].disp_w_emu, 2_743_200);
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
    /// Dry-run engine verdict: false means execution would be a
    /// no-op and must not be counted as a success.
    pub will_change: bool,
    pub noop_reason: Option<String>,
    pub noop_message: Option<String>,
    pub orig_bytes: i64,
    pub compressed_bytes: Option<i64>,
    pub warnings: Vec<String>,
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
    /// False = nothing changed (already at target, classifier-kept,
    /// or encoded not smaller). Callers must not count it as success.
    pub changed: bool,
    pub noop_reason: Option<String>,
    pub noop_message: Option<String>,
}

/// One permanent-compression precheck rejection. The precheck
/// collects every applicable reason; execution re-runs it and must
/// not surface a rejection the precheck could have known (only a
/// concurrent change between preview and execution may add one,
/// and then the whole transaction rolls back).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MediaPermanentRejection {
    pub code: String,
    pub message: String,
}

/// Preview of a deliberately non-restorable edit. No bytes have been
/// reclaimed. `eligible=false` carries the full rejection set in
/// `rejections` instead of an error, so the dialog can show every
/// reason at once with the size figures.
#[derive(Debug, Clone, Serialize)]
pub struct MediaPermanentImpact {
    /// Empty unless `eligible`.
    pub confirmation: String,
    pub page_ids: Vec<String>,
    pub eligible: bool,
    pub orig_bytes: i64,
    pub compressed_bytes: Option<i64>,
    /// Predicted net saving after GC (dry-run transaction, rolled
    /// back). 0 when ineligible or when nothing would be reclaimed.
    pub estimated_net_saving_bytes: u64,
    pub rejections: Vec<MediaPermanentRejection>,
    pub warnings: Vec<String>,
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
    format: String,
    orig_bytes: i64,
    pages: Vec<CanonPagePlan>,
    engine: Option<CompressedImage>,
    preserved: Option<MediaPreserveReason>,
    new_media_hash: String,
}

/// How far `plan_original` goes: preview only, dry-run engine
/// (impact/precheck, no page packages written), or full page build.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OriginalPlanMode {
    Preview,
    Engine,
    Pages,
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
        mode: OriginalPlanMode,
        options: MediaCompressOptions,
    ) -> SResult<CanonOriginalPlan> {
        let build = mode != OriginalPlanMode::Preview;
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
        let (engine, new_media_hash, preserved) = if build {
            let bytes = self.media_part_bytes(media_hash)?;
            if format == "jpeg" && self.media_is_lossy_output(media_hash)? {
                return Err(
                    "这张图片已被有损压缩。为避免再次损失画质，请从历史修订恢复原图后再压缩。"
                        .into(),
                );
            }
            let result =
                compress_image_bytes_detailed(&bytes, &format, disp_w, disp_h, tier, options)?;
            let hash = sha256_hex(&result.image.bytes);
            (Some(result.image), hash, result.preserved)
        } else {
            (None, String::new(), None)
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
                if mode == OriginalPlanMode::Engine {
                    // Dry run: protection verified above; do not
                    // build or store replacement packages.
                    continue;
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
            format,
            orig_bytes,
            pages,
            engine,
            preserved,
            new_media_hash,
        })
    }

    pub fn media_original_impact(
        &self,
        media_hash: &str,
        tier_s: &str,
    ) -> SResult<MediaOriginalImpact> {
        self.media_original_impact_with_options(
            media_hash,
            tier_s,
            MediaCompressOptions::AUTOMATIC,
        )
    }

    /// Pre-compression impact with a dry-run engine verdict.
    /// A classifier-kept or already-fitting image reports
    /// `will_change=false` with the reason instead of an error, so
    /// the dialog can say so and execution no-ops are distinguishable
    /// from successes. PNG scales as PNG; JPEG force bypasses only
    /// the classification verdict.
    pub fn media_original_impact_with_options(
        &self,
        media_hash: &str,
        tier_s: &str,
        options: MediaCompressOptions,
    ) -> SResult<MediaOriginalImpact> {
        let tier = MediaTier::parse_explained(tier_s)?;
        let plan = self.plan_original(media_hash, tier, OriginalPlanMode::Engine, options)?;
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
        let engine = plan.engine.as_ref();
        let will_change = engine.is_some_and(|out| out.changed);
        let mut warnings = Vec::new();
        if options.forced() {
            warnings.push(MEDIA_CLASSIFIER_FALSE_POSITIVE_WARNING.to_string());
        }
        Ok(MediaOriginalImpact {
            media_hash: media_hash.to_string(),
            tier: tier.cache_key().into_owned(),
            page_count: plan.pages.len() as i64,
            draft_versions: draft_ids.len() as i64,
            published_versions: published_ids.len() as i64,
            pages: page_impacts,
            will_change,
            noop_reason: plan.preserved.map(|r| r.code().to_string()),
            noop_message: plan.preserved.map(|r| r.message().to_string()),
            orig_bytes: plan.orig_bytes,
            compressed_bytes: engine
                .filter(|out| out.changed)
                .map(|out| out.bytes.len() as i64),
            warnings,
        })
    }

    /// Confirmation token binding the preview snapshot, tier, gate
    /// mode and predicted output. Any concurrent page/content change
    /// invalidates it.
    fn permanent_media_confirmation(
        &self,
        media_hash: &str,
        tier: MediaTier,
        plan: &CanonOriginalPlan,
        options: MediaCompressOptions,
    ) -> SResult<String> {
        let snapshot: Vec<_> = plan
            .pages
            .iter()
            .map(|p| (&p.page_id, &p.content_hash, &p.draft_version_ids))
            .collect();
        let compressed = plan
            .engine
            .as_ref()
            .filter(|out| out.changed)
            .map(|out| out.bytes.len());
        let bytes = serde_json::to_vec(&(
            media_hash,
            tier.cache_key(),
            options.forced(),
            snapshot,
            &plan.new_media_hash,
            plan.orig_bytes,
            compressed,
        ))
        .map_err(|e| e.to_string())?;
        Ok(sha256_hex(&bytes))
    }

    pub fn media_permanent_impact(
        &self,
        media_hash: &str,
        tier_s: &str,
    ) -> SResult<MediaPermanentImpact> {
        self.media_permanent_impact_with_options(
            media_hash,
            tier_s,
            MediaCompressOptions::AUTOMATIC,
        )
    }

    /// Full permanent-compression precheck. Collects every rejection
    /// that execution could hit — references/history/formal/trash,
    /// derivative registrations, frozen/share/export/other roots
    /// (via a rolled-back dry-run transaction), crop/group
    /// protection, metadata, classification, already-at-size,
    /// encoded-not-smaller, net-saving-zero — and reports original
    /// size, compressed size and predicted net saving. PNG is never
    /// permanently compressed. Force bypasses only classification,
    /// with the false-positive warning in `warnings`.
    pub fn media_permanent_impact_with_options(
        &self,
        media_hash: &str,
        tier_s: &str,
        options: MediaCompressOptions,
    ) -> SResult<MediaPermanentImpact> {
        let tier = MediaTier::parse_explained(tier_s)?;
        let mut rejections: Vec<MediaPermanentRejection> = Vec::new();
        fn reject(rejections: &mut Vec<MediaPermanentRejection>, code: &str, message: String) {
            if !rejections.iter().any(|r| r.code == code) {
                rejections.push(MediaPermanentRejection {
                    code: code.to_string(),
                    message,
                });
            }
        }
        let mut warnings = vec![MEDIA_CLASSIFIER_FALSE_POSITIVE_WARNING.to_string()];
        if options.forced() {
            warnings.push(
                "已强制跳过图片安全识别：即使这张图其实是截图、图纸或带文字图片，也会永久替换且不可恢复。"
                    .to_string(),
            );
        }
        self.scan_media()?;
        let aggregate = self.media_aggregate(media_hash)?;
        let Some((format, orig_bytes, _, _)) = aggregate else {
            reject(&mut rejections, "not_found", "未找到该图片（不在任何页面内容中）。".into());
            return Ok(MediaPermanentImpact {
                confirmation: String::new(),
                page_ids: Vec::new(),
                eligible: false,
                orig_bytes: 0,
                compressed_bytes: None,
                estimated_net_saving_bytes: 0,
                rejections,
                warnings,
            });
        };
        if self.blob().describe() != "local" {
            reject(&mut rejections, "not_local", "永久压缩仅适用于本地库。".into());
        }
        if format == "png" {
            reject(&mut rejections, 
                "png_not_permanent",
                "永久压缩不处理 PNG。PNG 可按 150/220 PPI 缩放为 PNG（保留透明），请用压缩副本或压原件。"
                    .into(),
            );
        } else if format != "jpeg" {
            reject(&mut rejections, 
                "unsupported_format",
                format!("永久压缩只处理 JPEG 原图，格式 {format} 不可永久压缩。"),
            );
        }
        if format == "jpeg" && self.media_is_lossy_output(media_hash)? {
            reject(&mut rejections, 
                "already_lossy",
                "这张图片已被有损压缩（含旧 96/自定义档），为避免再次损失画质不能永久压缩。".into(),
            );
        }
        if format == "jpeg" {
            if let Ok(bytes) = self.media_part_bytes(media_hash) {
                let classification = classify_media_image_detailed(&bytes, &format);
                if classification.reason == MediaImageRejectReason::MetadataProtected {
                    reject(&mut rejections, 
                        "metadata_protected",
                        classification.reason.message().to_string(),
                    );
                } else if classification.kind != MediaImageKind::Photographic
                    && !options.forced()
                {
                    reject(&mut rejections, 
                        classification.reason.code(),
                        format!(
                            "{}。如确认这是照片，可二次确认后强制永久压缩。",
                            classification.reason.message()
                        ),
                    );
                }
            }
        }
        if !self.media_derivatives(media_hash)?.is_empty() {
            reject(&mut rejections, 
                "derivative_registered",
                "压缩副本仍引用原图，请先删除该图的压缩副本再进行永久压缩。".into(),
            );
        }
        if !self.blob().exists(media_hash)? {
            reject(&mut rejections, 
                "not_independent_object",
                "该原图不是独立存储资源，无法安全估算可释放空间。".into(),
            );
        }
        // Page-level eligibility, detailed per cause. Reading page
        // history creates a baseline revision, which itself makes a
        // page ineligible — stated in the history message.
        let preview = match self.plan_original(
            media_hash,
            tier,
            OriginalPlanMode::Preview,
            options,
        ) {
            Ok(plan) => Some(plan),
            Err(err) => {
                reject(&mut rejections, "plan_failed", err);
                None
            }
        };
        let mut page_ids: Vec<String> = Vec::new();
        if let Some(plan) = &preview {
            page_ids = plan.pages.iter().map(|p| p.page_id.clone()).collect();
            for page in &plan.pages {
                let (refs, revisions, bad_ref): (i64, i64, bool) = self
                    .conn
                    .query_row(
                        "SELECT
                           (SELECT COUNT(*) FROM module_page_references WHERE page_id=?1),
                           (SELECT COUNT(*) FROM module_page_revisions WHERE page_id=?1),
                           EXISTS(
                             SELECT 1 FROM module_page_references r
                             JOIN module_page_groups g ON g.id=r.group_id
                             JOIN module_language_contents lc ON lc.id=g.language_content_id
                             JOIN module_versions v ON v.id=lc.version_id
                             WHERE r.page_id=?1 AND (v.kind<>'draft'
                               OR EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
                               OR EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=v.module_id)
                               OR EXISTS (SELECT 1 FROM module_pasted_formals f WHERE f.version_id=v.id))
                           )",
                        params![page.page_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .map_err(db_err)?;
                if refs != 1 {
                    reject(&mut rejections, 
                        "shared_reference",
                        "部分页面被多处共享引用。原图将保留，无法永久压缩。".into(),
                    );
                }
                if revisions > 0 {
                    reject(&mut rejections, 
                        "has_history",
                        "部分页面已有历史修订（看过页面历史也会建基线修订）。原图将保留，无法永久压缩。"
                            .into(),
                    );
                }
                if bad_ref {
                    reject(&mut rejections, 
                        "formal_or_trash_reference",
                        "部分页面属于正式版、回收站或粘贴正式标记。原图将保留，无法永久压缩。"
                            .into(),
                    );
                }
                if let Ok(pkg) = self
                    .file_get(&page.content_hash)
                    .and_then(|bytes| Package::load(&bytes))
                {
                    if pkg.parts.iter().any(|(name, bytes)| {
                        !name.starts_with("ppt/media/") && sha256_hex(bytes) == media_hash
                    }) {
                        reject(&mut rejections, 
                            "non_media_use",
                            "原图同时用作了非图片资源，暂时无法永久压缩。".into(),
                        );
                    }
                }
            }
        }
        // Dry-run engine: crop/group, already-at-size, not-smaller.
        let mut compressed_bytes: Option<i64> = None;
        let mut engine_plan: Option<CanonOriginalPlan> = None;
        if format == "jpeg" {
            match self.plan_original(media_hash, tier, OriginalPlanMode::Engine, options) {
                Ok(plan) => {
                    if let Some(reason) = plan.preserved {
                        // Classification/metadata already reported
                        // above with fuller wording.
                        if !matches!(
                            reason,
                            MediaPreserveReason::Classification(_)
                        ) {
                            reject(&mut rejections, reason.code(), reason.message().to_string());
                        }
                    }
                    compressed_bytes = plan
                        .engine
                        .as_ref()
                        .filter(|out| out.changed)
                        .map(|out| out.bytes.len() as i64);
                    // Audit PK: an earlier identical compression left
                    // a row; execution upserts it (keep_source=0)
                    // instead of colliding, so this is a warning.
                    if plan.engine.as_ref().is_some_and(|out| out.changed) {
                        let exists: bool = self
                            .conn
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM media_inplace_log \
                                 WHERE orig_hash=?1 AND new_hash=?2)",
                                params![media_hash, plan.new_media_hash],
                                |r| r.get(0),
                            )
                            .map_err(db_err)?;
                        if exists {
                            warnings.push(
                                "此前已压出过相同结果，审计记录将更新为不保留原图。".to_string(),
                            );
                        }
                    }
                    engine_plan = Some(plan);
                }
                Err(err) => {
                    if err.contains("裁剪或组合") {
                        reject(&mut rejections, "complex_placement", err);
                    } else if !err.contains("已被有损压缩") {
                        reject(&mut rejections, "plan_failed", err);
                    }
                }
            }
        }
        let mut estimated_net_saving_bytes = 0u64;
        let mut confirmation = String::new();
        if rejections.is_empty() {
            if let Some(plan) = &engine_plan {
                confirmation =
                    self.permanent_media_confirmation(media_hash, tier, plan, options)?;
                // Exact root/net accounting: run the real mutation
                // in a transaction and roll it back.
                match self.compress_media_permanent_inner(
                    media_hash,
                    tier,
                    "",
                    &confirmation,
                    options,
                    false,
                ) {
                    Ok(outcome) => {
                        estimated_net_saving_bytes =
                            outcome.estimated_net_bytes_after_gc;
                    }
                    Err(err) => {
                        if err.contains("仍引用原图") {
                            reject(&mut rejections, "root_still_referenced", err);
                        } else if err.contains("不会减少") {
                            reject(&mut rejections, "net_saving_zero", err);
                        } else {
                            reject(&mut rejections, "execution_precheck", err);
                        }
                        confirmation.clear();
                    }
                }
            }
        }
        Ok(MediaPermanentImpact {
            eligible: rejections.is_empty(),
            confirmation,
            page_ids,
            orig_bytes,
            compressed_bytes,
            estimated_net_saving_bytes,
            rejections,
            warnings,
        })
    }

    pub fn compress_media_permanent(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
        confirmation: &str,
    ) -> SResult<MediaPermanentOutcome> {
        self.compress_media_permanent_with_options(
            media_hash,
            tier_s,
            author,
            confirmation,
            MediaCompressOptions::AUTOMATIC,
        )
    }

    /// Requires a freshly confirmed preview. Re-runs the full
    /// precheck first: a rejection the preview could have known is
    /// reported here identically, never discovered mid-mutation.
    /// This method never removes blobs or existing revisions; a
    /// failed check rolls back page changes and the audit entry.
    pub fn compress_media_permanent_with_options(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
        confirmation: &str,
        options: MediaCompressOptions,
    ) -> SResult<MediaPermanentOutcome> {
        let tier = MediaTier::parse_explained(tier_s)?;
        let impact = self.media_permanent_impact_with_options(media_hash, tier_s, options)?;
        if !impact.eligible {
            return Err(impact
                .rejections
                .iter()
                .map(|r| r.message.clone())
                .collect::<Vec<_>>()
                .join("；"));
        }
        if confirmation != impact.confirmation {
            return Err("页面已变化，请重新核查并确认永久压缩。".into());
        }
        self.compress_media_permanent_inner(media_hash, tier, author, confirmation, options, true)
    }

    fn compress_media_permanent_inner(
        &self,
        media_hash: &str,
        tier: MediaTier,
        author: &str,
        confirmation: &str,
        options: MediaCompressOptions,
        commit: bool,
    ) -> SResult<MediaPermanentOutcome> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let result = (|| -> SResult<MediaPermanentOutcome> {
            let backend = self.blob();
            let before = self.referenced_file_hashes()?;
            if !before.contains(media_hash) || !backend.exists(media_hash)? {
                return Err("未找到可独立释放的原图资源。".into());
            }
            let plan = self.plan_original(
                media_hash,
                tier,
                OriginalPlanMode::Pages,
                options,
            )?;
            if confirmation
                != self.permanent_media_confirmation(media_hash, tier, &plan, options)?
            {
                return Err("页面已变化，请重新核查并确认永久压缩。".into());
            }
            for page in &plan.pages {
                let pkg = Package::load(&self.file_get(&page.content_hash)?)?;
                if pkg.parts.iter().any(|(name, bytes)| {
                    !name.starts_with("ppt/media/") && sha256_hex(bytes) == media_hash
                }) {
                    return Err("原图同时用作了非图片资源，暂时无法永久压缩。".into());
                }
            }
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
                 new_bytes, created_ms, author, keep_source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0)
                 ON CONFLICT(orig_hash, new_hash) DO UPDATE SET
                   tier=excluded.tier, quality=excluded.quality,
                   orig_bytes=excluded.orig_bytes, new_bytes=excluded.new_bytes,
                   created_ms=excluded.created_ms, author=excluded.author,
                   keep_source=0",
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
                    "冻结演示、历史、分享、导出或其他资源仍引用原图。原图和页面未替换，暂时无法释放空间。"
                        .into(),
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
            if commit {
                self.reset_file_gc_candidates(before.difference(&after))?;
            }
            Ok(MediaPermanentOutcome {
                pages_migrated: plan.pages.len(),
                estimated_net_bytes_after_gc,
            })
        })();
        match result {
            Ok(outcome) => {
                if commit {
                    tx.commit().map_err(db_err)?;
                } else {
                    tx.rollback().map_err(db_err)?;
                }
                Ok(outcome)
            }
            Err(err) => {
                let _ = tx.rollback();
                Err(err)
            }
        }
    }

    /// Compress one image IN PLACE (nothing calls this by default).
    /// Page entity IDs and references never change; every referencing
    /// version presents the compressed image afterwards. A page
    /// revision retains the old content package for per-page
    /// recovery. A no-op outcome carries `changed=false` and the
    /// reason — it is not a success.
    pub fn compress_media_original(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
    ) -> SResult<MediaOriginalOutcome> {
        self.compress_media_original_with_options(
            media_hash,
            tier_s,
            author,
            MediaCompressOptions::AUTOMATIC,
        )
    }

    pub fn compress_media_original_with_options(
        &self,
        media_hash: &str,
        tier_s: &str,
        author: &str,
        options: MediaCompressOptions,
    ) -> SResult<MediaOriginalOutcome> {
        let tier = MediaTier::parse_explained(tier_s)?;
        let plan = self.plan_original(media_hash, tier, OriginalPlanMode::Pages, options)?;
        let engine = plan.engine.as_ref().expect("engine built in Pages mode");
        let active: Vec<&CanonPagePlan> = plan.pages.iter().filter(|p| !p.noop).collect();
        let mut outcome = MediaOriginalOutcome {
            media_hash: media_hash.to_string(),
            new_media_hash: plan.new_media_hash.clone(),
            tier: tier.cache_key().into_owned(),
            pages_migrated: 0,
            pages_skipped_noop: (plan.pages.len() - active.len()) as i64,
            changed: false,
            noop_reason: plan.preserved.map(|r| r.code().to_string()),
            noop_message: plan.preserved.map(|r| r.message().to_string()),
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
        outcome.changed = true;
        outcome.noop_reason = None;
        outcome.noop_message = None;
        Ok(outcome)
    }
}

#[cfg(test)]
mod compression_safety_tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder};

    const INCH: i64 = 914_400;

    #[test]
    fn png_scales_as_png_and_animated_or_high_bit_depth_stays_identical() {
        for color in [ExtendedColorType::Rgb8, ExtendedColorType::Rgba8] {
            let mut bytes = Vec::new();
            let channels = usize::from(color.channel_count());
            // Noisy enough that the scaled PNG is genuinely smaller.
            let pixels: Vec<u8> = (0..1024 * 1024 * channels)
                .map(|i| ((i * 2654435761usize) >> 13) as u8)
                .collect();
            image::codecs::png::PngEncoder::new(&mut bytes)
                .write_image(&pixels, 1024, 1024, color)
                .unwrap();
            let out = compress_image_bytes(&bytes, "png", INCH, INCH, MediaTier::Ppi150).unwrap();
            assert!(out.changed);
            assert_eq!(out.format, "png");
            assert_eq!((out.width, out.height), (150, 150));
            assert!(out.bytes.len() < bytes.len());
            // Forced PNG is still PNG, never JPEG.
            let forced = compress_image_bytes_with_options(
                &bytes,
                "png",
                INCH,
                INCH,
                MediaTier::Ppi220,
                MediaCompressOptions::MANUAL_FORCE,
            )
            .unwrap();
            assert_eq!(forced.format, "png");
            // Animated (acTL before IDAT) and 16-bit headers protect.
            let mut animated = bytes.clone();
            let actl: [u8; 20] = [
                0, 0, 0, 8, b'a', b'c', b'T', b'L', 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            animated.splice(33..33, actl);
            let out = compress_image_bytes(&animated, "png", INCH, INCH, MediaTier::Ppi150)
                .unwrap();
            assert!(!out.changed);
            assert_eq!(out.bytes, animated);
            let mut deep = bytes.clone();
            deep[24] = 16;
            let out =
                compress_image_bytes(&deep, "png", INCH, INCH, MediaTier::Ppi150).unwrap();
            assert!(!out.changed);
            assert_eq!(out.bytes, deep);
        }
    }

    #[test]
    fn jpeg_cache_needs_enough_pixels_for_larger_placement() {
        let bytes = photo_like_jpeg(600, 400);
        let small =
            compress_image_bytes(&bytes, "jpeg", 3 * INCH / 2, INCH, MediaTier::Ppi150).unwrap();
        assert!(small.changed);
        assert_eq!((small.width, small.height), (225, 150));
        assert!(derivative_satisfies(&small.bytes, "jpeg", 225, 150));
        assert!(!derivative_satisfies(&small.bytes, "jpeg", 450, 300));
        assert!(!derivative_satisfies(b"missing/corrupt", "jpeg", 225, 150));
        let large =
            compress_image_bytes(&bytes, "jpeg", 3 * INCH, 2 * INCH, MediaTier::Ppi150).unwrap();
        assert!(large.changed);
        assert!(derivative_satisfies(&large.bytes, "jpeg", 450, 300));
        let no_gain =
            compress_image_bytes(&bytes, "jpeg", 20 * INCH, 20 * INCH, MediaTier::Ppi150).unwrap();
        assert!(!no_gain.changed);
        assert_eq!(no_gain.bytes, bytes);
    }

    #[test]
    fn grayscale_photo_is_not_rejected_for_lacking_color() {
        let pixels = image::RgbImage::from_fn(800, 600, |x, y| {
            let (x, y) = (x as f64, y as f64);
            let v = 124.0
                + 51.0 * (x * 0.086 + y * 0.015).sin()
                + 33.0 * (y * 0.10 - x * 0.039).sin()
                + 22.0 * (x * 0.13 - y * 0.097).sin();
            let g = v.clamp(0.0, 255.0) as u8;
            image::Rgb([g, g, g])
        });
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 96)
            .encode(pixels.as_raw(), 800, 600, ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(
            classify_media_image(&bytes, "jpeg"),
            MediaImageKind::Photographic
        );
        let out = compress_image_bytes(&bytes, "jpeg", INCH, INCH, MediaTier::Ppi150).unwrap();
        assert!(out.changed);
    }

    #[test]
    fn grayscale_screenshot_and_chart_are_not_photographic() {
        // The grayscale channel must not become a blanket pass for
        // black-and-white graphics: a screenshot and a bar chart are
        // exactly flat almost everywhere, with steps only at text/bar
        // edges and few occupied tones, unlike the continuous-tone
        // photo above.
        let encode = |pixels: image::RgbImage| {
            let mut bytes = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 94)
                .encode(pixels.as_raw(), 800, 600, ExtendedColorType::Rgb8)
                .unwrap();
            bytes
        };
        let screenshot = encode(image::RgbImage::from_fn(800, 600, |x, y| {
            let mut g = if y < 56 {
                60
            } else if x < 180 {
                215
            } else {
                242
            };
            if (24..300).contains(&x) && (20..36).contains(&y) {
                g = 235;
            }
            if y >= 90
                && (y - 90) % 52 < 14
                && (24..150 - ((y - 90) / 52 % 3) * 22).contains(&x)
            {
                g = 90;
            }
            if (212..768).contains(&x) && (92..584).contains(&y) && (y - 92) % 82 < 64 {
                g = 255;
                let row = (y - 92) / 82;
                let within = (y - 92) % 82;
                if (14..28).contains(&within) && (232..412 + row * 37 % 220).contains(&x) {
                    g = 40;
                }
                if (38..48).contains(&within) && (232..700 - row % 3 * 90).contains(&x) {
                    g = 130;
                }
            }
            image::Rgb([g, g, g])
        }));
        const BAR: [u32; 10] = [210, 300, 170, 260, 340, 230, 320, 280, 360, 250];
        let chart = encode(image::RgbImage::from_fn(800, 600, |x, y| {
            let mut g = 255u8;
            if y < 64 {
                g = 70;
            }
            if (36..300).contains(&x) && (22..38).contains(&y) {
                g = 240;
            }
            if (56..760).contains(&x) && (140..=500).contains(&y) && (y - 140) % 60 == 0 {
                g = 205;
            }
            if x >= 70 {
                let column = (x - 70) / 68;
                if column < 10
                    && (x - 70) % 68 < 42
                    && (500 - BAR[column as usize]..500).contains(&y)
                {
                    g = 90 + (column % 3) as u8 * 55;
                }
                if column < 10 && (4..38).contains(&((x - 70) % 68)) && (516..528).contains(&y) {
                    g = 60;
                }
            }
            if (56..59).contains(&x) && (110..500).contains(&y) {
                g = 30;
            }
            if (56..760).contains(&x) && (500..503).contains(&y) {
                g = 30;
            }
            image::Rgb([g, g, g])
        }));
        for (label, bytes) in [
            ("grayscale screenshot", screenshot),
            ("grayscale chart", chart),
        ] {
            assert_eq!(
                classify_media_image(&bytes, "jpeg"),
                MediaImageKind::GraphicOrUncertain,
                "misclassified {label}"
            );
            let out =
                compress_image_bytes(&bytes, "jpeg", INCH, INCH, MediaTier::Ppi150).unwrap();
            assert!(!out.changed, "changed {label}");
            assert_eq!(out.bytes, bytes, "rewrote {label}");
        }
    }

    #[test]
    fn qr_finder_pair_on_grayscale_photo_still_vetoed() {
        // Smooth tonal bands must not trip the QR veto (the photo
        // above), but printed finder modules on the same grayscale
        // background still must: two concentric-square finders with
        // quiet zones, module 6px, over the continuous-tone fixture.
        let pixels = image::RgbImage::from_fn(800, 600, |x, y| {
            let (xf, yf) = (x as f64, y as f64);
            let v = 124.0
                + 51.0 * (xf * 0.086 + yf * 0.015).sin()
                + 33.0 * (yf * 0.10 - xf * 0.039).sin()
                + 22.0 * (xf * 0.13 - yf * 0.097).sin();
            let mut g = v.clamp(0.0, 255.0) as u8;
            for (cx, cy) in [(140i32, 140i32), (660, 140)] {
                let d = (x as i32 - cx).abs().max((y as i32 - cy).abs());
                if d < 27 {
                    g = 240;
                }
                if d < 21 {
                    g = 30;
                }
                if d < 15 {
                    g = 240;
                }
                if d < 9 {
                    g = 30;
                }
            }
            image::Rgb([g, g, g])
        });
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 96)
            .encode(pixels.as_raw(), 800, 600, ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(
            classify_media_image(&bytes, "jpeg"),
            MediaImageKind::GraphicOrUncertain,
            "finder pair on a grayscale photo must stay protected"
        );
        let out = compress_image_bytes(&bytes, "jpeg", INCH, INCH, MediaTier::Ppi150).unwrap();
        assert!(!out.changed);
        assert_eq!(out.bytes, bytes);
    }

    #[test]
    fn metadata_segments_protect_even_when_forced() {
        let source = photo_like_jpeg(900, 900);
        let segment = |marker: u8, payload: &[u8]| {
            let mut seg = vec![0xff, marker];
            seg.extend(((payload.len() + 2) as u16).to_be_bytes());
            seg.extend(payload);
            seg
        };
        let cases: Vec<Vec<u8>> = vec![
            segment(0xee, b"Adobe\x00d\x00\x00\x00\x00\x00\x01"), // APP14 CMYK
            segment(0xe1, b"Exif\0\0MM\0*\0\0\0\x08\0\0"),          // any EXIF
            segment(0xfe, b"a comment"),                              // COM
            segment(0xe0, b"JFIF\0\x01\x01\x01\x00\x48\x00\x48\0\0"), // JFIF density
        ];
        for seg in cases {
            let mut bytes = source.clone();
            bytes.splice(2..2, seg);
            assert_eq!(
                classify_media_image_detailed(&bytes, "jpeg").reason,
                MediaImageRejectReason::MetadataProtected
            );
            let out = compress_image_bytes_with_options(
                &bytes,
                "jpeg",
                INCH,
                INCH,
                MediaTier::Ppi150,
                MediaCompressOptions::MANUAL_FORCE,
            )
            .unwrap();
            assert!(!out.changed);
            assert_eq!(out.bytes, bytes);
        }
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
             VALUES ('source','lossy','96',75,100,50,1), ('png','lossless','150',0,100,50,2), ('x','custom-lossy','custom:180',82,100,50,3)",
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
        assert!(store.media_is_lossy_output("custom-lossy").unwrap());
        assert!(!store.media_is_lossy_output("source").unwrap());
        assert!(!store.media_is_lossy_output("lossless").unwrap());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
