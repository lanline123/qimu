//! In-process DeckCraft rendering (transplant T0/T1, DESIGN §2.1/§2.2/§6):
//! the thumbnail and page-edit stage-preview renders that used to
//! shell out to deckcraft-cli (on the server) now call the very same
//! library functions the CLI wrapped —
//! `deckcraft_engine::cmd::file::open_presentation` +
//! `deckcraft_engine::cmd::file::render_png_with` — inside the
//! client process.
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
//!        (see qimu_render::export_pdf; T1)
//! The CLI's render subcommand is itself only an argument shell over
//! render_png_with (deckcraft-cli main.rs), so both eras produce the
//! same function's pixels; the dual-track comparison gate in the
//! transplant DESIGN (§6 T0) verifies that on CI artifacts.
//!
//! Extraction (CLI phase 2): the pure render entry points — bytes +
//! paths in, bytes out — now live in the shared `qimu-render` crate
//! so the headless qimu-cli links the identical rendering chain.
//! This module keeps only the LocalStore-coupled resolvers below
//! and re-exports the crate's surface, so every existing call site
//! (`local_render::export_pdf`, `local_render::PdfFail`, …) and all
//! rendering behavior are unchanged.

pub use qimu_render::{
    cached_thumb, export_pdf, page_phash, render_edit_preview, render_frag_thumbs,
    render_stage_image, thumb_and_phash, PdfFail,
};
use qimu_render::{epoch_dir, read_cached_png, render_deck_page};

/// Resolve one real high-resolution stage page from the local library
/// (entity package, lazy whole-deck backing, or version fragment) —
/// never returning a low-resolution thumbnail.
pub fn local_stage_image(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
    target_px_w: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if let Some(page_id) = local.version_page_id(version_id, page) {
        if let Some(bytes) = local.page_package_bytes(&page_id) {
            if let Some(img) = render_stage_image(&bytes, 0, target_px_w) {
                return Some(img);
            }
        }
        if let Some((deck_hash, index)) = local.lazy_backing_for_page(&page_id) {
            if let Some(deck) = local.file_bytes(&deck_hash) {
                if let Some(img) = render_stage_image(&deck, index, target_px_w) {
                    return Some(img);
                }
            }
        }
    }
    let frag = local.version_fragment(version_id)?;
    render_stage_image(&frag, page, target_px_w)
}

/// Resolve one thumbnail page for a version in the local library.
/// Since the staged-import line (⑤) the disk cache is keyed by
/// PAGE ENTITY id, not by version: a page that appears in a new
/// version, another block, or a re-imported deck reuses the one
/// render the library already paid for. Returns None when the
/// version is not in the local library (or the local render
/// failed) — the caller then falls back to the server path, whose
/// renderer and cache layout are the same.
pub fn local_thumb(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
) -> Option<Vec<u8>> {
    if let Some(page_id) = local.version_page_id(version_id, page) {
        if let Some(bytes) = page_thumb(local, &page_id) {
            return Some(bytes);
        }
        // Audit2 E-N5: an entity-backed version whose entity package
        // is missing or fails to render falls through to the legacy
        // fragment path below — the version's own fragment is in the
        // library, so the page must not go blank (and get pinned as
        // failed) over a broken entity record.
    }
    // Legacy fallback: a version whose pages carry no entity ids
    // (the page-entity migration could not split its fragment)
    // keeps the version-keyed whole-fragment render it always had.
    let cache_dir = local.thumb_cache_dir(version_id);
    let cache_file = epoch_dir(&cache_dir).join(format!("{page}.png"));
    if let Some(bytes) = read_cached_png(&cache_file) {
        return Some(bytes);
    }
    let frag = local.version_fragment(version_id)?;
    let out = cached_thumb(&frag, &cache_dir, page);
    // A render may have just published into the disk cache:
    // give it its (throttled) chance to stay in budget.
    local.sweep_thumb_disk_cache(version_id);
    out
}

/// Resolve one page entity's thumbnail. The entity is a
/// single-page package, so its cache directory holds exactly one
/// image (`0.png`) under the entity's own key; a miss renders
/// just that page's package, never a whole version fragment.
/// Pages whose thumbnail already exists return from disk — the
/// post-import warm-up walks the imported pages in order through
/// here, so cards light up one by one in page order.
pub fn page_thumb(
    local: &crate::local_store::LocalStore,
    page_id: &str,
) -> Option<Vec<u8>> {
    let cache_dir = local.thumb_cache_dir(page_id);
    let cache_file = epoch_dir(&cache_dir).join("0.png");
    if let Some(bytes) = read_cached_png(&cache_file) {
        return Some(bytes);
    }
    let bytes = match local.page_package_bytes(page_id) {
        Some(b) => b,
        None => {
            // Lazy import (user ruling 2026-11-25): the page's
            // split has not landed, so it has no entity package
            // yet — render its thumbnail straight from the whole
            // deck backing it, so the card shows the real slide
            // from the moment the deck opened. Rendering is not
            // "using" the page: the card stays unusable until the
            // split lands. The render is returned for the session
            // only, deliberately NOT published into the entity's
            // disk cache — when the split lands, `page_thumb`
            // renders (or reuses) the entity package's own image
            // under this key, so no deck-vs-entity pixel question
            // can ever become permanent.
            let (deck_hash, index) = local.lazy_backing_for_page(page_id)?;
            let deck = local.file_bytes(&deck_hash)?;
            return render_deck_page(&deck, index);
        }
    };
    render_frag_thumbs(&bytes, &cache_dir).ok()?;
    let out = read_cached_png(&cache_file);
    // A publish just landed in the disk cache: give the
    // cache its (throttled) chance to stay in budget.
    local.sweep_thumb_disk_cache(page_id);
    out
}
