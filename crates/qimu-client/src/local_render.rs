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
    PdfFail, cached_thumb, export_pdf, page_phash, render_edit_preview, render_frag_thumbs,
    render_stage_image, thumb_and_phash,
};
use qimu_render::{epoch_dir, read_cached_png};

/// Resolve one real high-resolution stage page from the local library
/// (canonical page package) — never returning a
/// low-resolution thumbnail.
pub fn local_stage_image(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
    target_px_w: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    local_stage_image_lang(local, version_id, page, target_px_w, None)
}

/// local_stage_image with the canonical language group
/// named (the #105 rail's group switch): `page` indexes
/// THAT group. None resolves through the unified
/// preference chain. (The legacy entity/fragment legs
/// retired with the old version tables in retire
/// batch 5 — the canonical page package is the only
/// local render source.)
pub fn local_stage_image_lang(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
    target_px_w: u32,
    language: Option<&str>,
) -> Option<(u32, u32, Vec<u8>)> {
    let (page_id, _language, _content_hash) =
        local.module_version_page(version_id, page, language)?;
    let bytes = local.module_page_package_bytes(&page_id)?;
    render_stage_image(&bytes, 0, target_px_w)
}

/// Resolve one thumbnail page for a canonical module
/// version in the local library, through the canonical
/// thumbnail channel (`module_page_thumb`). None when the
/// version is not in the local library (or the local
/// render failed) — the caller then falls back to the
/// server path, whose renderer and cache layout are the
/// same. (The legacy entity/fragment legs retired with
/// the old version tables in retire batch 5.)
pub fn local_thumb(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
) -> Option<Vec<u8>> {
    module_page_thumb(local, version_id, page, None)
}

/// Resolve one page entity's thumbnail. The entity is a
/// single-page package, so its cache directory holds exactly one
/// image (`0.png`) under the entity's own key; a miss renders
/// just that page's package, never a whole version fragment.
/// Pages whose thumbnail already exists return from disk — the
/// post-import warm-up walks the imported pages in order through
/// here, so cards light up one by one in page order.
pub fn page_thumb(local: &crate::local_store::LocalStore, page_id: &str) -> Option<Vec<u8>> {
    let cache_dir = local.thumb_cache_dir(page_id);
    let cache_file = epoch_dir(&cache_dir).join("0.png");
    if let Some(bytes) = read_cached_png(&cache_file) {
        return Some(bytes);
    }
    let bytes = match local.module_page_package_bytes(page_id) {
        // No canonical content package: nothing to render.
        None => return None,
        Some(b) => b,
    };
    render_frag_thumbs(&bytes, &cache_dir).ok()?;
    let out = read_cached_png(&cache_file);
    // A publish just landed in the disk cache: give the
    // cache its (throttled) chance to stay in budget.
    local.sweep_thumb_disk_cache(page_id);
    out
}

/// Resolve one thumbnail page for a canonical module version
/// (line UA): the channel the walls' canonical covers ride.
/// `LocalStore::module_version_page` resolves the version's
/// presentation language through the unified chain (the
/// explicit language when given, else the library's
/// content-language preference, the base order walked on a
/// miss) and names the page at `page` in that group; the page
/// then renders from its canonical single-page package through
/// the same render + disk-cache machinery as `page_thumb`.
/// The cache key carries the page entity id and the page's
/// content hash — the two facts that name the pixels — so a
/// content edit, which moves the hash, misses the old entry
/// and re-renders under a fresh key (the stale directory is
/// left for the sweep, exactly as pre-keying orphan
/// directories always were). The version id and resolved
/// language the key used to carry as well named no pixel
/// fact: a page entity is shared across versions and reached
/// through several language groups, and each such route
/// re-rendered the identical package into its own directory
/// (perf P3, 2026-12-19). None when the version is not a
/// canonical module version in this library, no language group
/// resolves, the page does not exist, or the entity owns no
/// canonical content — the caller keeps its placeholder and
/// its other fallbacks.
pub fn module_page_thumb(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
    language: Option<&str>,
) -> Option<Vec<u8>> {
    let (page_id, _language, content_hash) =
        local.module_version_page(version_id, page, language)?;
    // The key becomes one directory name under the cache root:
    // keep every component free of path separators.
    let key = module_thumb_key(&page_id, &content_hash);
    let cache_dir = local.thumb_cache_dir(&key);
    let cache_file = epoch_dir(&cache_dir).join("0.png");
    if let Some(bytes) = read_cached_png(&cache_file) {
        return Some(bytes);
    }
    let bytes = local.module_page_package_bytes(&page_id)?;
    render_frag_thumbs(&bytes, &cache_dir).ok()?;
    let out = read_cached_png(&cache_file);
    // A publish just landed in the disk cache: give the
    // cache its (throttled) chance to stay in budget.
    local.sweep_thumb_disk_cache(&key);
    out
}

fn module_thumb_key(page_id: &str, content_hash: &str) -> String {
    format!("mvthumb-{page_id}-{content_hash}")
        .replace('/', "_")
        .replace('\\', "_")
}

/// Read only a thumbnail for these exact bytes. A miss must never
/// trigger another render in front of the real first frame.
pub(crate) fn cached_show_preview(page: &crate::direct_show::SpecPage, local: &crate::local_store::LocalStore) -> Option<egui::ColorImage> {
    let dir = local.thumb_cache_dir(&module_thumb_key(&page.page_id, &page.fp));
    let png = read_cached_png(&epoch_dir(&dir).join("0.png"))?;
    let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png).ok()?.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize], img.as_raw(),
    ))
}
