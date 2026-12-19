//! Local JPEG compression safety gate. This is not semantic OCR or a promise
//! that every graphic will be recognized. An uncertain source is kept intact.

use crate::store_media::{image_dimensions, jpeg_requires_metadata};
use image::{DynamicImage, Rgb};

/// Why this image is or is not eligible for lossy compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaImageKind {
    /// A JPEG with broadly distributed color and continuous-tone texture.
    Photographic,
    /// A graphic, a grayscale JPEG, or a JPEG we could not classify safely.
    GraphicOrUncertain,
    /// A non-JPEG image, or a JPEG with orientation/profile metadata to retain.
    ProtectedFormat,
}

/// Classify only the original image bytes, never an existing derivative.
/// Non-JPEG formats (including PNG, vector and animated formats) are preserved
/// byte-for-byte, irrespective of their content.
pub fn classify_media_image(bytes: &[u8], format: &str) -> MediaImageKind {
    inspect_media_image(bytes, format).0
}

/// Keep the successful decode for downscaling. JPEGs beyond this bound (or
/// outside ordinary image proportions) are left alone rather than decoded.
pub(super) fn inspect_media_image(
    bytes: &[u8],
    format: &str,
) -> (MediaImageKind, Option<DynamicImage>) {
    use MediaImageKind::*;
    if format != "jpeg" {
        return (ProtectedFormat, None);
    }
    let Some((w, h)) = image_dimensions(bytes, format) else {
        return (GraphicOrUncertain, None);
    };
    if w.min(h) < 128
        || w.max(h) > 6 * w.min(h)
        || w * h > 24_000_000
        || bytes.len() > 32 * 1024 * 1024
    {
        return (GraphicOrUncertain, None);
    }
    if jpeg_requires_metadata(bytes) {
        return (ProtectedFormat, None);
    }
    let Ok(decoded) = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg) else {
        return (GraphicOrUncertain, None);
    };
    if decoded
        .as_rgb8()
        .is_some_and(|rgb| looks_photographic(rgb) && !contains_qr_like_finders(rgb))
    {
        (Photographic, Some(decoded))
    } else {
        (GraphicOrUncertain, None)
    }
}

/// Sample evenly, but compare real neighboring pixels: resizing a thumbnail
/// first would turn sharp QR modules and text into artificial smooth gradients.
/// Every tile must contribute some continuous-tone color; large blank areas,
/// isolated color accents and low-palette or very harsh imagery are ambiguous.
fn looks_photographic(image: &image::RgbImage) -> bool {
    const TILES: u32 = 4;
    const SAMPLES: u32 = 24;
    let mut total = 0u32;
    let mut colorful = 0u32;
    let mut gentle = 0u32;
    let mut flat = 0u32;
    let mut sharp = 0u32;
    let mut tones = [0u32; 64];
    let mut colors = [0u32; 4096];
    let mut promising_tiles = 0u32;
    let (w, h) = image.dimensions();
    for tile_y in 0..TILES {
        for tile_x in 0..TILES {
            let mut tile_total = 0u32;
            let mut tile_color = 0u32;
            let mut tile_texture = 0u32;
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
                    flat += u32::from(local < 4);
                    sharp += u32::from(local > 52);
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
        }
    }
    // Multiple samples per bin keep ordinary JPEG ringing on a graphic from
    // masquerading as a real palette. Tolerate a few calm/photo-background
    // tiles only when the rest of the source contains ample photo evidence.
    colorful * 100 >= total * 36
        && gentle * 100 >= total * 36
        && flat * 100 <= total * 56
        && sharp * 100 <= total * 13
        && promising_tiles >= 13
        && tones.iter().filter(|&&n| n >= 12).count() >= 23
        && colors.iter().filter(|&&n| n >= 12).count() >= 42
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
