//! Local image compression safety gate. This is not semantic OCR or a
//! promise that every graphic will be recognized. An uncertain source
//! is kept intact on automatic paths; manual paths may force past the
//! classification verdict (never past metadata protection).
//!
//! JPEG photos are the only lossy-encode candidates. PNG is scaled
//! losslessly (still PNG, alpha preserved) by the engine and never
//! converted to JPEG, forced or not.

use crate::store_media::{image_dimensions, jpeg_requires_metadata, sha256_hex};
use image::{DynamicImage, Rgb};
use std::collections::HashMap;
use std::sync::Mutex;

/// Why this image is or is not eligible for lossy compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaImageKind {
    /// A JPEG with broadly distributed color (or grayscale continuous
    /// tone) and photographic texture.
    Photographic,
    /// A graphic, or a JPEG we could not classify safely.
    GraphicOrUncertain,
    /// A non-JPEG/non-PNG image, or a JPEG with metadata to retain
    /// (ICC/XMP/EXIF/APP14-CMYK/JFIF density/comments).
    ProtectedFormat,
    /// PNG: scaled as PNG with transparency preserved, never JPEG.
    LosslessScalable,
}

/// Machine-readable classification outcome for counts and UI copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaImageRejectReason {
    Photographic,
    PngLosslessScale,
    GraphicOrUncertain,
    QrLike,
    TooSmall,
    ExtremeAspect,
    TooManyPixels,
    TooLargeBytes,
    MetadataProtected,
    DecodeFailed,
    UnsupportedFormat,
    AnimatedPng,
    HighBitDepthPng,
}

impl MediaImageRejectReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::Photographic => "photographic",
            Self::PngLosslessScale => "png_lossless_scale",
            Self::GraphicOrUncertain => "graphic_or_uncertain",
            Self::QrLike => "qr_like",
            Self::TooSmall => "too_small",
            Self::ExtremeAspect => "extreme_aspect",
            Self::TooManyPixels => "too_many_pixels",
            Self::TooLargeBytes => "too_large_bytes",
            Self::MetadataProtected => "metadata_protected",
            Self::DecodeFailed => "decode_failed",
            Self::UnsupportedFormat => "unsupported_format",
            Self::AnimatedPng => "animated_png",
            Self::HighBitDepthPng => "high_bit_depth_png",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Photographic => "可高置信识别为照片",
            Self::PngLosslessScale => "PNG 按显示尺寸缩放，仍为 PNG 并保留透明",
            Self::GraphicOrUncertain => "无法高置信识别为照片（可能是截图、图纸、图表或平坦图片），自动保留原图",
            Self::QrLike => "疑似含二维码定位图案，自动保留原图",
            Self::TooSmall => "图片短边太小，自动保留原图",
            Self::ExtremeAspect => "图片长宽比极端（全景或横幅），自动保留原图",
            Self::TooManyPixels => "图片像素过多，自动保留原图",
            Self::TooLargeBytes => "图片文件过大，自动保留原图",
            Self::MetadataProtected => "图片带色彩配置、拍摄信息或 CMYK 等元数据，为防偏色和信息丢失保留原图",
            Self::DecodeFailed => "图片无法解码，保留原图",
            Self::UnsupportedFormat => "该格式不压缩，保留原图",
            Self::AnimatedPng => "动图 PNG 保留原图，避免丢失帧",
            Self::HighBitDepthPng => "高位深 PNG 保留原图，避免降位深",
        }
    }
}

/// Classification plus its reason: the data behind preserved-count
/// reporting. Counts are by `reason.code()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaImageClassification {
    pub kind: MediaImageKind,
    pub reason: MediaImageRejectReason,
}

impl MediaImageClassification {
    pub fn photographic(self) -> bool {
        self.kind == MediaImageKind::Photographic
    }
}

/// Decode ceilings. Classification downsamples above
/// `CLASSIFY_DOWNSAMPLE_PIXELS` instead of refusing modern camera
/// photos outright; the hard caps only bound decode memory.
pub(super) const CLASSIFY_DOWNSAMPLE_PIXELS: i64 = 24_000_000;
pub(super) const MAX_DECODE_PIXELS: i64 = 120_000_000;
pub(super) const MAX_DECODE_BYTES: usize = 64 * 1024 * 1024;

// Classification is a pure function of the immutable source bytes, so
// cache it by content hash: repeated exports of a large deck must not
// re-decode every cache-hit source. Bounded; cleared wholesale when
// full (conclusions are cheap to recompute, correctness unaffected).
static CLASSIFY_CACHE: Mutex<Option<HashMap<String, MediaImageClassification>>> =
    Mutex::new(None);
const CLASSIFY_CACHE_CAP: usize = 4096;

fn cached_classification(hash: &str) -> Option<MediaImageClassification> {
    CLASSIFY_CACHE
        .lock()
        .ok()?
        .as_ref()
        .and_then(|map| map.get(hash).copied())
}

fn remember_classification(hash: String, value: MediaImageClassification) {
    if let Ok(mut guard) = CLASSIFY_CACHE.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        if map.len() >= CLASSIFY_CACHE_CAP {
            map.clear();
        }
        map.insert(hash, value);
    }
}

/// Classify only the original image bytes, never an existing derivative.
pub fn classify_media_image(bytes: &[u8], format: &str) -> MediaImageKind {
    classify_media_image_detailed(bytes, format).kind
}

/// Detailed classification, cached by the source content hash
/// (`orig_hash` in the registry is the same SHA-256).
pub fn classify_media_image_detailed(
    bytes: &[u8],
    format: &str,
) -> MediaImageClassification {
    let hash = format!("{format}:{}", sha256_hex(bytes));
    if let Some(hit) = cached_classification(&hash) {
        return hit;
    }
    let value = inspect_media_image(bytes, format, false).0;
    remember_classification(hash, value);
    value
}

/// PNG header facts the engine needs: (animated, bit_depth).
pub(super) fn png_header_facts(bytes: &[u8]) -> (bool, u8) {
    let bit_depth = bytes.get(24).copied().unwrap_or(8);
    // Walk chunks looking for acTL (APNG) before IDAT.
    let mut at = 8usize;
    let mut animated = false;
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3],
        ]) as usize;
        let kind = &bytes[at + 4..at + 8];
        if kind == b"acTL" {
            animated = true;
            break;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        at = match at.checked_add(12 + len) {
            Some(next) if next > at => next,
            _ => break,
        };
    }
    (animated, bit_depth)
}

/// Keep the successful decode for downscaling. With `force`, the
/// classification verdict (graphic/QR/grayscale/aspect/size) is
/// bypassed for a manual operation, but metadata protection and the
/// decode ceilings still apply.
pub(super) fn inspect_media_image(
    bytes: &[u8],
    format: &str,
    force: bool,
) -> (MediaImageClassification, Option<DynamicImage>) {
    use MediaImageKind::*;
    use MediaImageRejectReason as R;
    let verdict = |kind, reason| (MediaImageClassification { kind, reason }, None);
    if format == "png" {
        let (animated, bit_depth) = png_header_facts(bytes);
        if animated {
            return verdict(ProtectedFormat, R::AnimatedPng);
        }
        if bit_depth > 8 {
            return verdict(ProtectedFormat, R::HighBitDepthPng);
        }
        return verdict(LosslessScalable, R::PngLosslessScale);
    }
    if format != "jpeg" {
        return verdict(ProtectedFormat, R::UnsupportedFormat);
    }
    let Some((w, h)) = image_dimensions(bytes, format) else {
        return verdict(GraphicOrUncertain, R::DecodeFailed);
    };
    if w.saturating_mul(h) > MAX_DECODE_PIXELS {
        return verdict(GraphicOrUncertain, R::TooManyPixels);
    }
    if bytes.len() > MAX_DECODE_BYTES {
        return verdict(GraphicOrUncertain, R::TooLargeBytes);
    }
    if jpeg_requires_metadata(bytes) {
        return verdict(ProtectedFormat, R::MetadataProtected);
    }
    if !force {
        if w.min(h) < 128 {
            return verdict(GraphicOrUncertain, R::TooSmall);
        }
        if w.max(h) > 6 * w.min(h) {
            return verdict(GraphicOrUncertain, R::ExtremeAspect);
        }
    }
    let Ok(decoded) = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
    else {
        return verdict(GraphicOrUncertain, R::DecodeFailed);
    };
    if force {
        return (
            MediaImageClassification { kind: Photographic, reason: R::Photographic },
            Some(decoded),
        );
    }
    // Above 24MP, classify a downsampled copy: statistics and the QR
    // veto run on the thumbnail, the full decode is kept for encoding.
    let classify_img;
    let rgb_ref;
    if w.saturating_mul(h) > CLASSIFY_DOWNSAMPLE_PIXELS {
        let scale = (CLASSIFY_DOWNSAMPLE_PIXELS as f64 / (w * h) as f64).sqrt();
        let tw = ((w as f64 * scale) as u32).max(128);
        let th = ((h as f64 * scale) as u32).max(128);
        classify_img = decoded
            .resize_exact(tw, th, image::imageops::FilterType::Triangle)
            .into_rgb8();
        rgb_ref = &classify_img;
    } else {
        match decoded.as_rgb8() {
            Some(rgb) => rgb_ref = rgb,
            None => return verdict(GraphicOrUncertain, R::DecodeFailed),
        }
    }
    if !looks_photographic(rgb_ref) {
        return verdict(GraphicOrUncertain, R::GraphicOrUncertain);
    }
    if contains_qr_like_finders(rgb_ref) {
        return verdict(GraphicOrUncertain, R::QrLike);
    }
    (
        MediaImageClassification { kind: Photographic, reason: R::Photographic },
        Some(decoded),
    )
}

/// Sample evenly, but compare real neighboring pixels: resizing a thumbnail
/// first would turn sharp QR modules and text into artificial smooth gradients.
/// Every tile must contribute some continuous-tone texture; large blank areas,
/// isolated accents and low-palette or very harsh imagery are ambiguous.
/// Grayscale photos are judged on tone/texture alone — absence of color
/// is not by itself a rejection. A smooth black-and-white photo may have
/// almost no per-pixel step of 4+ (the `gentle` band the color path
/// demands), so it gets its own evidence channel below: small graduated
/// steps (1..=44, with a real share at 3..=44) in nearly every tile,
/// almost no exactly-flat samples and almost no sharp edges, over a
/// broad tone distribution. A grayscale screenshot or chart is the
/// opposite shape — exactly flat almost everywhere, steps only at
/// text/bar edges, few occupied tones — and a plain gradient ramp has
/// no graduated steps at all, so neither passes that channel.
fn looks_photographic(image: &image::RgbImage) -> bool {
    const TILES: u32 = 4;
    const SAMPLES: u32 = 24;
    let mut total = 0u32;
    let mut colorful = 0u32;
    let mut gentle = 0u32;
    let mut flat = 0u32;
    let mut sharp = 0u32;
    let mut exact_flat = 0u32;
    let mut soft_steps = 0u32;
    let mut graduated_steps = 0u32;
    let mut tones = [0u32; 64];
    let mut colors = [0u32; 4096];
    let mut promising_tiles = 0u32;
    let mut textured_tiles = 0u32;
    let mut soft_tiles = 0u32;
    let (w, h) = image.dimensions();
    if w < 2 || h < 2 {
        return false;
    }
    for tile_y in 0..TILES {
        for tile_x in 0..TILES {
            let mut tile_total = 0u32;
            let mut tile_color = 0u32;
            let mut tile_texture = 0u32;
            let mut tile_soft = 0u32;
            for sy in 0..SAMPLES {
                let y = (tile_y * SAMPLES + sy) * (h - 2) / (TILES * SAMPLES);
                for sx in 0..SAMPLES {
                    let x = (tile_x * SAMPLES + sx) * (w - 2) / (TILES * SAMPLES);
                    let p = image.get_pixel(x, y);
                    let [r, g, b] = p.0;
                    let chroma = r.max(g).max(b) - r.min(g).min(b);
                    let chromatic = chroma >= 22;
                    let local = distance(p, image.get_pixel(x + 1, y))
                        .max(distance(p, image.get_pixel(x, y + 1)));
                    let textured = (4..=44).contains(&local);
                    tile_total += 1;
                    tile_color += u32::from(chromatic);
                    tile_texture += u32::from(textured);
                    tile_soft += u32::from((1..=44).contains(&local));
                    flat += u32::from(local < 4);
                    sharp += u32::from(local > 52);
                    exact_flat += u32::from(local == 0);
                    soft_steps += u32::from((1..=44).contains(&local));
                    graduated_steps += u32::from((3..=44).contains(&local));
                    tones[usize::from(luma(p) >> 2)] += 1;
                    let color_bin =
                        ((r as usize >> 4) << 8) | ((g as usize >> 4) << 4) | (b as usize >> 4);
                    colors[color_bin] += 1;
                }
            }
            total += tile_total;
            colorful += tile_color;
            gentle += tile_texture;
            promising_tiles += u32::from(
                tile_color * 100 >= tile_total * 20 && tile_texture * 100 >= tile_total * 22,
            );
            textured_tiles += u32::from(tile_texture * 100 >= tile_total * 22);
            soft_tiles += u32::from(tile_soft * 100 >= tile_total * 70);
        }
    }
    let tone_bins = tones.iter().filter(|&&n| n >= 12).count();
    let color_bins = colors.iter().filter(|&&n| n >= 12).count();
    let texture_ok = gentle * 100 >= total * 36
        && flat * 100 <= total * 56
        && sharp * 100 <= total * 13
        && tone_bins >= 23;
    // Color path: the original conservative bar.
    let color_ok = colorful * 100 >= total * 36
        && promising_tiles >= 13
        && color_bins >= 42;
    // Grayscale path: essentially no chroma anywhere, but continuous
    // tone and texture in nearly every tile. A grayscale chart/QR is
    // flat + sharp + tone-poor and still fails texture_ok; the QR veto
    // runs after this either way.
    let grayscale_ok = colorful * 100 <= total * 2 && textured_tiles >= 13;
    // Smooth grayscale path: a black-and-white photo whose per-pixel
    // steps mostly sit below the `gentle` band (soft focus, smooth
    // tonal areas) fails texture_ok on flat/gentle share alone, which
    // would reject it for lacking the color path's texture rather
    // than for looking like a graphic. Judge it instead on graduated
    // luminance: soft steps in nearly every tile, a real share of
    // steps at 3..=44 (a plain gradient ramp has almost none),
    // almost no exactly-flat samples (a screenshot/chart is mostly
    // exactly flat, with steps only at edges), almost no sharp
    // edges, and broad tone occupancy. All five must hold together;
    // no single one is loosened for color images.
    let grayscale_continuous = colorful * 100 <= total * 2
        && soft_tiles >= 13
        && soft_steps * 100 >= total * 70
        && exact_flat * 100 <= total * 15
        && sharp * 100 <= total * 5
        && graduated_steps * 100 >= total * 15
        && tone_bins >= 23;
    (texture_ok && (color_ok || grayscale_ok)) || grayscale_continuous
}

fn distance(a: &Rgb<u8>, b: &Rgb<u8>) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

fn luma(p: &Rgb<u8>) -> u8 {
    ((54 * u16::from(p[0]) + 183 * u16::from(p[1]) + 19 * u16::from(p[2])) / 256) as u8
}

#[derive(Clone, Copy)]
struct Finder {
    x: u32,
    y: u32,
    span: u32,
    light: bool,
}

/// QR marks can be overlaid on a photo and missed by global texture stats.
/// Look for two nearby, similarly sized, cross-checked QR finder patterns.
/// This is a veto, not a QR decoder: malformed or tiny/strongly rotated
/// symbols are not promised to be recognized. Rows, candidates, and vertical
/// probing are bounded; no further JPEG decode or allocation of a full mask.
fn contains_qr_like_finders(image: &image::RgbImage) -> bool {
    let (w, h) = image.dimensions();
    let mut row = vec![0; w as usize];
    let mut finders: Vec<Finder> = Vec::new();
    for y in (0..h).step_by((h / 384).max(1) as usize) {
        for (x, value) in row.iter_mut().enumerate() {
            *value = luma(image.get_pixel(x as u32, y));
        }
        for threshold in [32, 64, 96, 128, 160, 192, 224] {
            let mut light = row[0] >= threshold;
            let mut len = 0;
            let mut runs = [0; 5];
            for (x, &value) in row.iter().enumerate() {
                let next = value >= threshold;
                if next == light {
                    len += 1;
                    continue;
                }
                runs.rotate_left(1);
                runs[4] = len;
                let candidate_is_light = light;
                (light, len) = (next, 1);
                let Some(span) = finder_span(runs) else {
                    continue;
                };
                let x = x as u32 - runs[4] - runs[3] - (runs[2] + 1) / 2;
                let Some((center_y, vertical_span)) =
                    cross_check_finder(image, x, y, span, threshold, candidate_is_light)
                else {
                    continue;
                };
                let span = (span + vertical_span) / 2;
                if !finder_has_module_evidence(image, x, center_y, span, candidate_is_light) {
                    continue;
                }
                let module = (span / 7).max(1);
                let mut duplicate = false;
                for prev in &finders {
                    if prev.light != candidate_is_light || prev.span.abs_diff(span) > span / 2 {
                        continue;
                    }
                    let dx = prev.x.abs_diff(x);
                    let dy = prev.y.abs_diff(center_y);
                    let (cross, along) = (dx.min(dy), dx.max(dy));
                    if along <= 3 * module {
                        duplicate = true;
                    } else if along >= 9 * module
                        && along <= 224 * module
                        && cross <= (2 * module).max(along / 12)
                    {
                        return true;
                    }
                }
                if !duplicate {
                    if finders.len() == 128 {
                        // Too many QR-like marks to safely treat as a photo.
                        return true;
                    }
                    finders.push(Finder {
                        x,
                        y: center_y,
                        span,
                        light: candidate_is_light,
                    });
                }
            }
        }
    }
    false
}

fn finder_span(runs: [u32; 5]) -> Option<u32> {
    let span = runs.iter().sum::<u32>();
    if !(14..=448).contains(&span) || runs.contains(&0) {
        return None;
    }
    // A finder cross has the same 1:1:3:1:1 profile in both directions.
    let aligned = runs.iter().enumerate().all(|(i, &run)| {
        let expected = if i == 2 { 3 * span } else { span };
        let error = (7 * run).abs_diff(expected);
        if i == 2 {
            error <= span
        } else {
            3 * error <= 2 * span
        }
    });
    aligned.then_some(span)
}

fn cross_check_finder(
    image: &image::RgbImage,
    x: u32,
    y: u32,
    horizontal_span: u32,
    threshold: u8,
    center_is_light: bool,
) -> Option<(u32, u32)> {
    let half = |direction: i64| {
        let mut runs = [0u32; 3];
        let mut index = 0;
        let mut light = center_is_light;
        for distance in 1..=horizontal_span {
            let row = u32::try_from(i64::from(y) + direction * i64::from(distance)).ok()?;
            if row >= image.height() {
                return None;
            }
            let bit = luma(image.get_pixel(x, row)) >= threshold;
            if bit != light {
                index += 1;
                if index == runs.len() {
                    return Some(runs);
                }
                light = bit;
            }
            runs[index] += 1;
        }
        None
    };
    let up = half(-1)?;
    let down = half(1)?;
    let vertical = finder_span([up[2], up[1], up[0] + 1 + down[0], down[1], down[2]])?;
    if horizontal_span.abs_diff(vertical) > horizontal_span / 2 {
        return None;
    }
    Some(((y * 2 + down[0] - up[0]) / 2, vertical))
}

/// A finder pattern is printed modules, not a smooth tonal band. The
/// run-ratio test above is deliberately loose (perspective, JPEG), so
/// a smooth photographic gradient — a black-and-white photo's broad
/// light/dark bands crossing a threshold — can produce 1:1:3:1:1-like
/// runs hundreds of pixels wide and pair up into a false QR veto.
/// Require the module structure itself at the candidate's own scale:
/// along both axes through the center, the center module and the
/// outer ring must both stand off the inner ring by a real contrast
/// step in the expected direction, and the center module's interior
/// must be comparatively flat. Printed modules satisfy this at any
/// size (the step is the module contrast; the interior is one ink),
/// including low-contrast and blurred codes. A smooth band does not:
/// its "center" is barely different from its "ring", and its interior
/// keeps grading across the whole span. Directions whose ring/outer
/// samples fall outside the image are skipped (a code cropped at the
/// frame edge), but at least two directions must check out.
fn finder_has_module_evidence(
    image: &image::RgbImage,
    center_x: u32,
    center_y: u32,
    span: u32,
    center_is_light: bool,
) -> bool {
    let at = |dx: i64, dy: i64| -> Option<i32> {
        let x = u32::try_from(i64::from(center_x) + dx).ok()?;
        let y = u32::try_from(i64::from(center_y) + dy).ok()?;
        if x >= image.width() || y >= image.height() {
            return None;
        }
        Some(i32::from(luma(image.get_pixel(x, y))))
    };
    let Some(center) = at(0, 0) else {
        return false;
    };
    // Module centers sit at 2/7 and 3/7 of the span from the center
    // (inner ring, outer ring); round so small modules land on their
    // centers rather than on a boundary.
    let ring_offset = i64::from((2 * span + 3) / 7);
    let outer_offset = i64::from((3 * span + 3) / 7);
    let sign: i32 = if center_is_light { 1 } else { -1 };
    let mut checked = 0u32;
    for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
        let (Some(ring), Some(outer)) = (
            at(dx * ring_offset, dy * ring_offset),
            at(dx * outer_offset, dy * outer_offset),
        ) else {
            continue;
        };
        checked += 1;
        if sign * (center - ring) < 24 || sign * (outer - ring) < 24 {
            return false;
        }
    }
    if checked < 2 {
        return false;
    }
    // Interior flatness across the center module (half-width one
    // module, safely inside its 1.5-module half-extent), sampled
    // along both axes. 40 leaves room for JPEG ringing, sensor noise
    // and blur; a grading band varies by far more across its span.
    let half = i64::from((span + 3) / 7);
    let step = i64::from((span / 56).max(1));
    let mut low = center;
    let mut high = center;
    let mut offset = -half;
    while offset <= half {
        for value in [at(offset, 0), at(0, offset)].into_iter().flatten() {
            low = low.min(value);
            high = high.max(value);
        }
        offset += step;
    }
    high - low <= 40
}
