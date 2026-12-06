//! In-process DeckCraft rendering (transplant T0/T1, DESIGN §2.1/§2.2/§6):
//! the thumbnail and page-edit stage-preview renders that used to
//! shell out to deckcraft-cli (on the server) now call the very same
//! library functions the CLI wrapped —
//! `deckcraft_engine::cmd::file::open_presentation` +
//! `deckcraft_engine::cmd::file::render_png_with` — inside the
//! calling process.
//!
//! Parameter correspondence with the subprocess era (server
//! `render_thumbs_deckcraft` / `render_page_edit_preview`):
//!   batch thumbnails:  `render --all --scale 0.75`
//!     -> render_png_with(doc, page, 0.75, edit=false, transparent=false)
//!   edit stage preview: `render --slide N --scale 1 --edit`
//!     -> render_png_with(doc, page, 1.0, edit=true, transparent=false)
//!   PDF export: `run --export --export-params {…}` (server
//!     `deck_to_pdf` builds the params)
//!     -> pdf_options(params) + deckcraft_pdf::export in-process
//!        (see export_pdf below; T1)
//! The CLI's render subcommand is itself only an argument shell over
//! render_png_with (deckcraft-cli main.rs), so both eras produce the
//! same function's pixels; the dual-track comparison gate in the
//! transplant DESIGN (§6 T0) verifies that on CI artifacts.
//!
//! Extraction note (CLI phase 2): everything in this crate is the
//! pure half of qimu-client's former local_render module, moved
//! verbatim — bytes + paths in, bytes out, no GUI or store state.
//! qimu-client::local_render keeps the LocalStore-coupled resolvers
//! (local_thumb / page_thumb / local_stage_image) and re-exports
//! this crate's entry points, so client call sites and behavior are
//! unchanged; qimu-cli resolves the same records against qimu-core
//! and calls the same functions headlessly.

use std::path::Path;

/// Warm the shared FontDb once per process: its directory scan is
/// lazy, and kicking it off in the background keeps the first render
/// from paying it on the caller's thread (DESIGN §2.4).
fn warm_fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        deckcraft_fonts::FontDb::global().scan_in_background();
    });
}

/// Open a PPTX / fragment byte string as a DeckCraft presentation.
fn open(bytes: &[u8]) -> Result<deckcraft_model::Presentation, String> {
    open_named("frag.pptx", bytes)
}

fn open_named(name: &str, bytes: &[u8]) -> Result<deckcraft_model::Presentation, String> {
    warm_fonts();
    deckcraft_engine::cmd::file::open_presentation(name, bytes).map_err(|e| e.to_string())
}

/// Thumbnail cache epoch (audit2 E-N4): the cache key is the page
/// alone — it carries no renderer or font-catalog dimension, so a
/// page first rendered while fonts were missing used to pin the
/// substitute-font image forever. All thumbnail files live under
/// this epoch subdirectory; when the renderer or the bundled font
/// set changes materially, bump the epoch and every page re-renders
/// once (the old epoch's files are simply never read again).
pub const THUMB_EPOCH: &str = "r1";

pub fn epoch_dir(cache_dir: &Path) -> std::path::PathBuf {
    cache_dir.join(THUMB_EPOCH)
}

/// A cached file only counts as a thumbnail when it actually looks
/// like a PNG (audit2 E-M1: a concurrent write to the old shared
/// fixed-name temp file could publish a truncated image, and the
/// bare `exists()` checks then pinned it forever).
fn valid_png(bytes: &[u8]) -> bool {
    bytes.len() >= 32 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

/// Read a cached thumbnail, treating a corrupt file as a miss (and
/// removing it, so the render below republishes a good one).
pub fn read_cached_png(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if valid_png(&bytes) {
        Some(bytes)
    } else {
        let _ = std::fs::remove_file(path);
        None
    }
}

/// Render every page of a fragment into `cache_dir` as `<page>.png`
/// (0-based, under the epoch subdirectory), mirroring the server
/// renderer's publish discipline: a page already in the cache is
/// left alone, and a page is published complete (temp file +
/// rename), never written in place.
pub fn render_frag_thumbs(frag: &[u8], cache_dir: &Path) -> Result<(), String> {
    let doc = open(frag)?;
    render_frag_thumbs_doc(&doc, cache_dir)
}

/// `render_frag_thumbs` over an already-opened document (the
/// warm-up merge below opens a package once for two products).
fn render_frag_thumbs_doc(
    doc: &deckcraft_model::Presentation,
    cache_dir: &Path,
) -> Result<(), String> {
    let dir = epoch_dir(cache_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let pages = doc.slides.len();
    if pages == 0 {
        return Err("DeckCraft 渲染未产出任何页面".into());
    }
    for page in 0..pages {
        let cached = dir.join(format!("{page}.png"));
        if read_cached_png(&cached).is_some() {
            continue;
        }
        let (png, _, _) =
            deckcraft_engine::cmd::file::render_png_with(doc, page, 0.75, false, false);
        if !valid_png(&png) {
            return Err("DeckCraft 渲染产出无效图像".into());
        }
        // Audit2 E-M1: the temp name is unique to this call — the
        // old fixed `.{page}.png.tmp` was shared by every thread
        // rendering the same page (wall, import warm-up, another
        // version of the same page entity), and concurrent writes
        // could truncate each other's image before the rename.
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!(".{page}.png.tmp-{}-{seq}", std::process::id()));
        std::fs::write(&tmp, &png).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&tmp, &cached) {
            let _ = std::fs::remove_file(&tmp);
            // Another render may have published this page already.
            if read_cached_png(&cached).is_none() {
                return Err(e.to_string());
            }
        }
    }
    Ok(())
}

/// Render one (already ops-applied) package at stage-preview
/// parameters (scale 1, edit mode) and return the PNG bytes.
pub fn render_edit_preview(pptx_bytes: &[u8], page: usize) -> Result<Vec<u8>, String> {
    let doc = open(pptx_bytes)?;
    if page >= doc.slides.len() {
        return Err("预览页超出范围".into());
    }
    let (png, _, _) = deckcraft_engine::cmd::file::render_png_with(&doc, page, 1.0, true, false);
    if !valid_png(&png) {
        return Err("DeckCraft 渲染产出无效图像".into());
    }
    Ok(png)
}

/// Render ONE slide from `frag_bytes` at full stage pixel resolution
/// (`target_px_w` clamped to `[1280, 2560]`) directly from the PPTX
/// document without reading or writing the `0.75x` thumbnail cache.
/// Returns `(width, height, premultiplied_rgba)` ready for GPU upload.
pub fn render_stage_image(
    frag_bytes: &[u8],
    page: usize,
    target_px_w: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let doc = open(frag_bytes).ok()?;
    if page >= doc.slides.len() {
        return None;
    }
    let sw = doc.slide_size.width.max(1.0);
    let sh = doc.slide_size.height.max(1.0);
    let w_px = target_px_w.clamp(1280, 2560);
    let h_px = ((w_px as f64 * sh / sw).round() as u32).max(1);
    let scale = w_px as f64 / sw;
    // Thread cap 4, aligned with the client render pool's
    // four long-lived workers (render-fix 2026-12-03): the
    // pool bounds concurrent renders to four, so a per-render
    // fan-out of 8 stacked up to fourfold oversubscription
    // on an 8-core machine whenever stage renders (current
    // page + prefetches) ran together. The cap is a
    // scheduling parameter only — vello_cpu's output pixels
    // do not depend on it (the old cap already varied by
    // machine core count).
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(4) as u16)
        .unwrap_or(4);
    let opts = deckcraft_render::RenderOpts {
        scale,
        size: Some((w_px, h_px)),
        threads,
        ..Default::default()
    };
    let img = deckcraft_render::render_slide(&doc, page, &opts);
    let expected = (img.width as usize)
        .checked_mul(img.height as usize)?
        .checked_mul(4)?;
    if img.width == 0 || img.height == 0 || img.pixels.len() != expected {
        return None;
    }
    Some((img.width, img.height, img.pixels))
}

/// The thumbnail perceptual hash of a single-page package
/// (fingerprint dedup, suspected duplicates): a 64-bit dHash
/// over the slide's own render, as 16 hex chars. The render
/// is small and made only for this — the pixels are averaged
/// down to a 9x8 luminance grid and each bit records whether
/// a cell is brighter than its right neighbour, so the hash
/// is stable across render sizes and survives the small
/// pixel drift of a re-render or a recompressed source
/// image. This is the one suspected-duplicate signal that
/// sees pages with no extractable text at all. A hint only:
/// the store pairs it against other pages under a distance
/// threshold; nothing here decides identity. None when the
/// package does not open or render.
pub fn page_phash(pkg_bytes: &[u8]) -> Option<String> {
    let doc = open(pkg_bytes).ok()?;
    phash_of_doc(&doc)
}

/// `page_phash` over an already-opened document (the
/// warm-up merge below opens a package once for two
/// products).
fn phash_of_doc(doc: &deckcraft_model::Presentation) -> Option<String> {
    if doc.slides.is_empty() {
        return None;
    }
    let sw = doc.slide_size.width.max(1.0);
    let sh = doc.slide_size.height.max(1.0);
    let w_px: u32 = 96;
    let h_px: u32 = (((w_px as f64) * sh / sw).round() as u32).clamp(16, 256);
    let scale = w_px as f64 / sw;
    // Same pool-aligned thread cap as render_stage_image
    // (render-fix 2026-12-03): 4, not 8 — scheduling only,
    // the hash reads the same pixels either way.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(4) as u16)
        .unwrap_or(4);
    let opts = deckcraft_render::RenderOpts {
        scale,
        size: Some((w_px, h_px)),
        threads,
        ..Default::default()
    };
    let img = deckcraft_render::render_slide(doc, 0, &opts);
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.pixels.len() != w * h * 4 {
        return None;
    }
    // Luminance of one pixel of the premultiplied RGBA
    // (alpha ignored — slide content is effectively opaque,
    // and the same treatment on both sides is all the
    // comparison needs).
    let lum = |x: usize, y: usize| -> u32 {
        let i = (y * w + x) * 4;
        let (r, g, b) = (
            img.pixels[i] as u32,
            img.pixels[i + 1] as u32,
            img.pixels[i + 2] as u32,
        );
        (r * 299 + g * 587 + b * 114) / 1000
    };
    // Box-average the render into a 9x8 grid, then set each
    // bit by the left-to-right gradient (dHash).
    let mut grid = [[0u32; 9]; 8];
    for gy in 0..8 {
        let y0 = gy * h / 8;
        let y1 = ((gy + 1) * h / 8).max(y0 + 1);
        for gx in 0..9 {
            let x0 = gx * w / 9;
            let x1 = ((gx + 1) * w / 9).max(x0 + 1);
            let mut sum = 0u64;
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += lum(x, y) as u64;
                    n += 1;
                }
            }
            grid[gy][gx] = (sum / n.max(1)) as u32;
        }
    }
    let mut hash: u64 = 0;
    for row in &grid {
        for x in 0..8 {
            hash = (hash << 1) | u64::from(row[x] > row[x + 1]);
        }
    }
    Some(format!("{hash:016x}"))
}

/// The import warm-up's two products from ONE open of a
/// page package (render-fix 2026-12-03): publish the page's
/// thumbnail into `cache_dir` under exactly
/// `render_frag_thumbs`' discipline, and compute the
/// perceptual hash from the same parsed document. The
/// warm-up used to open the package twice — once per
/// product — and a PPTX open is a full import, not a cheap
/// unzip. The products are unchanged: the thumbnail files
/// are the same function's output, and the hash runs the
/// same algorithm over the same document. The two products
/// stay independent, as they were when they came from two
/// opens: a thumbnail already in the cache skips the render
/// (the hash still pays its own open — the pre-merge
/// warm-up paid exactly that), and a thumbnail render
/// failure does not withhold the hash. Returns the hash,
/// or None when the package does not open or render.
pub fn thumb_and_phash(pkg_bytes: &[u8], cache_dir: &Path) -> Option<String> {
    let cache_file = epoch_dir(cache_dir).join("0.png");
    if read_cached_png(&cache_file).is_some() {
        return page_phash(pkg_bytes);
    }
    let doc = open(pkg_bytes).ok()?;
    let _ = render_frag_thumbs_doc(&doc, cache_dir);
    phash_of_doc(&doc)
}

/// Render ONE page of a whole deck in memory (thumbnail scale,
/// the same parameters as the batch path) — the lazy import's
/// pre-split thumbnail source.
pub fn render_deck_page(deck: &[u8], index: usize) -> Option<Vec<u8>> {
    let doc = open(deck).ok()?;
    if index >= doc.slides.len() {
        return None;
    }
    let (png, _, _) = deckcraft_engine::cmd::file::render_png_with(&doc, index, 0.75, false, false);
    valid_png(&png).then_some(png)
}

/// Render one thumbnail page from a fragment byte string into
/// `cache_dir`, with the same publish discipline as the client's
/// `local_thumb`. This is the resolver for fragments that live
/// outside the local library — the offline cache bundle's content
/// blocks (T1 cache payload: 索引 + 内容块（页面）) — so a cached
/// deck's pages render with no server and no local-library copy.
pub fn cached_thumb(frag: &[u8], cache_dir: &Path, page: usize) -> Option<Vec<u8>> {
    let cache_file = epoch_dir(cache_dir).join(format!("{page}.png"));
    if let Some(bytes) = read_cached_png(&cache_file) {
        return Some(bytes);
    }
    render_frag_thumbs(frag, cache_dir).ok()?;
    read_cached_png(&cache_file)
}

/// Why an in-process PDF export failed (transplant T1). `TextLoss`
/// is kept structured — count and first lost characters — so the
/// caller can tell the user exactly what would be lost instead of
/// forwarding a subprocess stderr line (DESIGN §2.2: the CJK fix's
/// `deckcraft_pdf::PdfError::TextLoss`, raised by `export()` itself
/// before any bytes are produced).
pub enum PdfFail {
    TextLoss { count: usize, sample: String },
    Other(String),
}

/// Export an assembled deck to PDF in-process: the same call the
/// deckcraft-cli `run --export` wraps
/// (`deckcraft_engine::cmd::file::pdf_bytes` = `pdf_options` +
/// `deckcraft_pdf::export`), minus pdf_bytes' error
/// stringification, so TextLoss survives as data. `form` / `page`
/// are the client's export vocabulary; the params JSON built here
/// is identical to the one the server's `deck_to_pdf` passes as
/// `--export-params` for the same form — `{textLayer: true,
/// layout: slides|notes|handouts, perPage: 6 (handout only),
/// slides: [page] (single page only)}` — with the single deliberate
/// exception of `text_layer = false`, the documented raster-only
/// escape (TextLoss's own remedy for slide text): no text layer is
/// emitted, so no glyph can be lost from it, at the price of text
/// that cannot be searched or copied. Notes text is drawn as real
/// text and stays guarded by TextLoss either way.
pub fn export_pdf(
    deck: &[u8],
    form: &str,
    page: Option<usize>,
    text_layer: bool,
) -> Result<Vec<u8>, PdfFail> {
    let doc = open_named("deck.pptx", deck).map_err(PdfFail::Other)?;
    let mut params = serde_json::json!({ "textLayer": text_layer });
    match form {
        "handout" => {
            params["layout"] = serde_json::json!("handouts");
            params["perPage"] = serde_json::json!(6);
        }
        "notes" => {
            params["layout"] = serde_json::json!("notes");
        }
        _ => {
            params["layout"] = serde_json::json!("slides");
        }
    }
    if let Some(p) = page {
        params["slides"] = serde_json::json!([p]);
    }
    let opts = deckcraft_engine::cmd::file::pdf_options(&params, doc.slides.len())
        .map_err(|e| PdfFail::Other(e.to_string()))?;
    deckcraft_pdf::export(&doc, &opts).map_err(|e| match e {
        deckcraft_pdf::PdfError::TextLoss { count, sample } => PdfFail::TextLoss { count, sample },
        other => PdfFail::Other(other.to_string()),
    })
}
