//! Temporary page cache for server-issued decks （服务器下发稿的
//! 临时页缓存， user ruling 2026-12-01).
//!
//! The direct show road (direct_show.rs) builds a deck's model
//! from local page entities. A deck the organization server
//! issued to this machine exists here only as whole PPTX bytes
//! — it was never imported, so it has no page entities, and
//! before this module its doors could only run the byte road
//! (assemble/export → whole-package parse) on every single
//! open. The user's scheme: split such a deck's pages into a
//! LOCAL TEMPORARY cache on first open, then direct-construct
//! from the cached pages like any local deck. The byte road
//! remains only for a deck whose split fails.
//!
//! TEMPORARY is the hard part of the ruling, and it is
//! structural here, not a flag:
//!
//! - The cache is a private directory (`~/.qimu/show-cache/`)
//!   of single-page package files plus a per-deck manifest.
//!   Nothing is registered in the local library: no `pages`
//!   row, no version, no index entry. The page wall, search,
//!   the fingerprint dedup ledger and every other user-visible
//!   surface read the library database and the library file
//!   store — this directory is neither, so cached pages can
//!   never surface as user content. This is NOT an import.
//! - The cache key is the SHA-256 of the exact whole-deck
//!   bytes the door obtained. Any change to the deck's
//!   content produces different bytes and a different key:
//!   a changed deck can never hit the old deck's cache.
//! - Eviction: the cache is capped (CACHE_CAP_BYTES of page
//!   packages). After every fill and every hit, whole decks
//!   are evicted least-recently-used first (the manifest's
//!   `last_used_ms`) until the total is under the cap; the
//!   deck just used is never evicted by its own pass. The
//!   settings page （离线缓存 section) shows the cache's size
//!   and offers a manual clear-all.
//!
//! Scripts: a server deck's speaker scripts already ride
//! inside its bytes (the exports that feed these doors are
//! made with `include_notes`), and the split machinery keeps
//! each slide's notes part inside that page's fragment — so
//! the scripts enter the cache inside the cached page
//! packages, verbatim. The spec built here therefore carries
//! EMPTY script slots, which on the direct road means "leave
//! the package's own notes untouched" — exactly how the byte
//! road treats these decks (it never rewrites their notes
//! either). Personalize is likewise already applied to the
//! issued bytes (server-side, at export), so the spec carries
//! no personalize values.
//!
//! Page fingerprints are computed with the import path's own
//! definition (`qimu_core::pptx::slides` over the source
//! package — slide content + referenced content), and the
//! fragments come from `qimu_core::pptx::split`, the same
//! machinery registration stores. A cached page therefore has
//! the same fingerprint the page would have as a library
//! entity, and the model store's L1 shares its import with
//! any library deck that contains the same page.

use super::*;

use std::path::PathBuf;

/// On-disk format version of a cache entry (manifest shape).
/// An entry written under another version is treated as a
/// miss and rebuilt.
const FORMAT_VERSION: i64 = 1;

/// Total budget for cached page packages across all decks:
/// 512 MB. Past this, least-recently-used decks are evicted
/// whole (see the module doc).
const CACHE_CAP_BYTES: u64 = 512 << 20;

/// The cache root: `~/.qimu/show-cache/`, one subdirectory
/// per cached deck, named by the deck's content key.
pub(super) fn cache_root() -> PathBuf {
    qimu_home().join("show-cache")
}

fn page_file_name(idx: usize) -> String {
    format!("page-{idx}.pptx")
}

/// One cached deck's manifest, as read from disk.
struct TempEntry {
    key: String,
    page_fps: Vec<String>,
    page_sizes: Vec<u64>,
    total_bytes: u64,
    created_ms: i64,
    last_used_ms: i64,
}

fn read_manifest(dir: &std::path::Path) -> Option<TempEntry> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    if v.get("version").and_then(|x| x.as_i64()) != Some(FORMAT_VERSION) {
        return None;
    }
    let key = v.get("key").and_then(|x| x.as_str())?.to_string();
    let page_fps: Vec<String> = v
        .get("page_fps")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let page_sizes: Vec<u64> = v
        .get("page_sizes")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
        .unwrap_or_default();
    if page_fps.is_empty() || page_fps.len() != page_sizes.len() {
        return None;
    }
    let last_used_ms = v.get("last_used_ms").and_then(|x| x.as_i64()).unwrap_or(0);
    Some(TempEntry {
        key,
        total_bytes: page_sizes.iter().sum(),
        page_fps,
        page_sizes,
        created_ms: v
            .get("created_ms")
            .and_then(|x| x.as_i64())
            .unwrap_or(last_used_ms),
        last_used_ms,
    })
}

fn write_manifest(dir: &std::path::Path, entry: &TempEntry) -> Result<(), String> {
    let v = json!({
        "version": FORMAT_VERSION,
        "key": entry.key,
        "page_fps": entry.page_fps,
        "page_sizes": entry.page_sizes,
        "created_ms": entry.created_ms,
        "last_used_ms": entry.last_used_ms,
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string(&v).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// Build a deck spec from a cache entry: read every page
/// package and verify its size against the manifest (a torn
/// or truncated entry is a miss, never a partial deck).
fn spec_from_entry(
    dir: &std::path::Path,
    entry: &TempEntry,
) -> Option<crate::direct_show::ShowDeckSpec> {
    let mut pages = Vec::with_capacity(entry.page_fps.len());
    for (idx, (fp, size)) in entry
        .page_fps
        .iter()
        .zip(entry.page_sizes.iter())
        .enumerate()
    {
        let bytes = std::fs::read(dir.join(page_file_name(idx))).ok()?;
        if bytes.len() as u64 != *size {
            return None;
        }
        pages.push(crate::direct_show::SpecPage {
            page_id: qimu_core::store::page_id_for_fp(fp),
            fp: fp.clone(),
            package: bytes,
        });
    }
    Some(crate::direct_show::ShowDeckSpec {
        scripts: vec![String::new(); pages.len()],
        pages,
        personalize: None,
    })
}

/// Split a whole deck into the cache and return its spec.
/// The split is the import path's own machinery
/// (`qimu_core::pptx::split` for the fragments,
/// `qimu_core::pptx::slides` for the per-page fingerprints),
/// so a cached page is byte-identical to the fragment an
/// import would have registered — it is simply never
/// registered. The entry is written to a staging directory
/// and renamed into place, so a crash mid-fill leaves at
/// worst a sweepable staging directory, never a half deck
/// under a live key.
fn fill_entry(
    root: &std::path::Path,
    key: &str,
    bytes: &[u8],
) -> Result<crate::direct_show::ShowDeckSpec, String> {
    let pkg = qimu_core::pptx::Package::load(bytes).map_err(|e| format!("稿件无法读取：{e}"))?;
    let slide_refs = qimu_core::pptx::slides(&pkg).map_err(|e| format!("稿件页面无法解析：{e}"))?;
    let fragments = qimu_core::pptx::split(&pkg).map_err(|e| format!("稿件拆页失败：{e}"))?;
    if slide_refs.is_empty() || slide_refs.len() != fragments.len() {
        return Err("稿件没有可缓存的页面".into());
    }
    let mut page_bytes: Vec<Vec<u8>> = Vec::with_capacity(fragments.len());
    for frag in &fragments {
        page_bytes.push(
            frag.to_bytes()
                .map_err(|e| format!("稿件拆页写出失败：{e}"))?,
        );
    }
    let now = qimu_core::auth::now_ms();
    let entry = TempEntry {
        key: key.to_string(),
        page_fps: slide_refs.iter().map(|s| s.fingerprint.clone()).collect(),
        page_sizes: page_bytes.iter().map(|b| b.len() as u64).collect(),
        total_bytes: page_bytes.iter().map(|b| b.len() as u64).sum(),
        created_ms: now,
        last_used_ms: now,
    };
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let staging = root.join(format!(".tmp-{key}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let filled = (|| -> Result<(), String> {
        for (idx, bytes) in page_bytes.iter().enumerate() {
            std::fs::write(staging.join(page_file_name(idx)), bytes).map_err(|e| e.to_string())?;
        }
        write_manifest(&staging, &entry)
    })();
    if let Err(e) = filled {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let dir = root.join(key);
    if dir.exists() {
        // A concurrent fill (or an entry this process has not
        // seen) won the race: keep the one on disk.
        let _ = std::fs::remove_dir_all(&staging);
    } else if std::fs::rename(&staging, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        if !dir.exists() {
            return Err("临时缓存写入失败".into());
        }
    }
    let spec = crate::direct_show::ShowDeckSpec {
        pages: entry
            .page_fps
            .iter()
            .cloned()
            .zip(page_bytes)
            .map(|(fp, package)| crate::direct_show::SpecPage {
                page_id: qimu_core::store::page_id_for_fp(&fp),
                fp,
                package,
            })
            .collect(),
        scripts: vec![String::new(); entry.page_fps.len()],
        personalize: None,
    };
    Ok(spec)
}

/// Every readable entry under the cache root, with its
/// directory. Staging directories and unreadable entries are
/// skipped (a torn entry is rebuilt on demand, and eviction
/// sweeps staging dirs).
fn list_entries(root: &std::path::Path) -> Vec<(PathBuf, TempEntry)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            if let Some(entry) = read_manifest(&p) {
                out.push((p, entry));
            }
        }
    }
    out
}

/// Evict whole decks, least-recently-used first, until the
/// cache is under its cap. `except_key` (the deck just
/// filled or hit) is never evicted by this pass. Staging
/// directories from interrupted fills are swept. Best
/// effort throughout: a file that will not delete is simply
/// left for the next pass.
fn evict(root: &std::path::Path, except_key: &str) {
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir()
                && p.file_name()
                    .map(|n| n.to_string_lossy().starts_with(".tmp-"))
                    .unwrap_or(false)
            {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }
    let mut entries = list_entries(root);
    let mut total: u64 = entries.iter().map(|(_, e)| e.total_bytes).sum();
    entries.sort_by_key(|(_, e)| e.last_used_ms);
    for (dir, entry) in entries {
        if total <= CACHE_CAP_BYTES {
            break;
        }
        if entry.key == except_key {
            continue;
        }
        if std::fs::remove_dir_all(&dir).is_ok() {
            total = total.saturating_sub(entry.total_bytes);
        }
    }
}

/// Resolve whole-deck bytes to a direct-construction spec
/// through the temporary page cache: a hit reads the cached
/// pages (and refreshes the deck's last-used stamp); a miss
/// splits the deck into the cache first. This is the ONLY
/// way server-issued decks enter the direct road. `Err` =
/// the deck cannot be split — the caller runs the byte road
/// for the whole deck, exactly as before this cache existed.
pub(super) fn spec_for_deck(bytes: &[u8]) -> Result<crate::direct_show::ShowDeckSpec, String> {
    let root = cache_root();
    let key = qimu_core::store::sha256_hex(bytes);
    let dir = root.join(&key);
    if let Some(mut entry) = read_manifest(&dir) {
        if entry.key == key {
            if let Some(spec) = spec_from_entry(&dir, &entry) {
                entry.last_used_ms = qimu_core::auth::now_ms();
                let _ = write_manifest(&dir, &entry);
                evict(&root, &key);
                crate::perf_log(&format!(
                    "show.temp hit key={} pages={}",
                    &key[..key.len().min(12)],
                    spec.page_count()
                ));
                return Ok(spec);
            }
        }
        // A torn or stale entry under this key: rebuild it.
        let _ = std::fs::remove_dir_all(&dir);
    }
    let t0 = std::time::Instant::now();
    let spec = fill_entry(&root, &key, bytes)?;
    evict(&root, &key);
    crate::perf_log(&format!(
        "show.temp split key={} pages={} ms={}",
        &key[..key.len().min(12)],
        spec.page_count(),
        t0.elapsed().as_millis()
    ));
    Ok(spec)
}

/// Cache usage for the settings page: (deck count, bytes).
pub(super) fn usage() -> (usize, u64) {
    let entries = list_entries(&cache_root());
    (
        entries.len(),
        entries.iter().map(|(_, e)| e.total_bytes).sum(),
    )
}

/// Manual clear (settings page): drop every cached deck.
/// The next open of a server deck simply splits it again.
pub(super) fn clear_all() {
    let root = cache_root();
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }
}

impl App {
    /// Whether the direct road's gates stand open for this
    /// open, checked BEFORE any cache work: the kill switch,
    /// the default engine (a chosen DeckCraft / PowerPoint
    /// engine takes the open outright and needs real bytes),
    /// and a non-editor mode. This mirrors the gate order of
    /// `try_direct_show`, which remains the final authority —
    /// it re-checks every gate before starting a show; this
    /// pre-check only keeps a closed gate from paying the
    /// split cost for nothing.
    pub(super) fn temp_gates_open(&self, mode: DcMode) -> bool {
        // The 「放映打开方式」 setting is not a gate here
        // (view-slots demarcation, phase 3): its old engine
        // condition was operative only for show modes —
        // editor modes refuse on the third condition
        // regardless — and show starts never route by the
        // setting any more (see try_direct_show).
        crate::direct_show::direct_show_enabled() && !mode.uses_editor_view()
    }

    /// The temporary-cache road for one door: resolve whole
    /// deck bytes (a deck with no local page entities — the
    /// server-issued case) to a spec through the page cache,
    /// ready for `try_direct_show`. `None` = this road does
    /// not carry the deck: the gates are closed (a diversion,
    /// not a failure — no trace, as with the gates' own
    /// refusals), or the split failed (counted and logged
    /// like every direct-road fallback, and the door runs the
    /// byte road for the whole deck).
    pub(super) fn temp_deck_spec(
        &mut self,
        title: &str,
        bytes: &[u8],
        mode: DcMode,
    ) -> Option<crate::direct_show::ShowDeckSpec> {
        if !self.temp_gates_open(mode) {
            return None;
        }
        match spec_for_deck(bytes) {
            Ok(spec) => Some(spec),
            Err(e) => {
                self.show_models.stats.fallbacks += 1;
                eprintln!("[qimu] 服务器稿拆页入临时缓存失败，回退字节路：{e}");
                crate::perf_log(&format!(
                    "show.fallback title={} stage=temp_split err={e}",
                    title
                ));
                None
            }
        }
    }
}
