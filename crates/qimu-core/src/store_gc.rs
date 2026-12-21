//! Orphan file sweep (data-consistency audit F9,
//! 2026-12-04): the content-addressed file store
//! (`files/<2-hex>/<sha256>.bin`) historically only ever
//! grew — every rollback, delete and dissolve removed
//! database rows and left the bytes behind. This module
//! adds the missing reclamation half of the fingerprint
//! design's media-layer rule (§7.5: reclamation is
//! strict — historical versions and trash-held objects
//! still count as references; a file may go only when
//! its last reference is gone).
//!
//! Mark-and-sweep, deliberately conservative:
//!
//! * The mark set is the union of every database column
//!   that registers a standalone file at birth:
//!   `exports.deck_hash`,
//!   `attachments.hash`,
//!   `link_shares.file_hash`,
//!   `media_derivatives.derived_hash` and the canonical
//!   model's `module_pages.content_hash` and
//!   `module_page_contents.content_hash`, plus the
//!   complete-freeze manifest's
//!   `module_index_frozen_pages.content_hash` /
//!   `notes_hash` (line B2b: after a source edit those
//!   rows are the frozen bytes' only reference). The canonical
//!   pair is load-bearing, not decorative: since the
//!   page-content ownership move (line C), a canonical
//!   page's content package is registered ONLY in those
//!   two columns — a mark set without them reads every
//!   canonical page blob as an orphan and deletes it
//!   once the grace window lapses (hazard line GC1,
//!   2026-12-06). `module_page_contents.fingerprint` is
//!   deliberately NOT a source, for the same reason as
//!   `fragment_media` below: it is a computed identity
//!   over slide contents, never a `file_put` key, so no
//!   standalone file is registered under it. Because trash is
//!   a marker (rows stay), historical/withdrawn version
//!   rows stay, and pins/entries resolve through version
//!   rows, every still-reachable reference is in one of
//!   these columns. Three media-hash columns are counted
//!   as references beyond their strict need —
//!   `media_derivatives.orig_hash` and
//!   `media_inplace_log`'s destination and original hashes.
//!   Only an explicitly confirmed permanent edit omits a
//!   source pin from its audit row. All other roots still
//!   mark the same bytes, including through PPTX recipes.
//! * `fragment_media` is deliberately NOT a reference
//!   source: it is a derived scan cache over fragment
//!   contents (its `fragment_hash` duplicates the
//!   page-content domain, and its `media_hash` names
//!   bytes embedded inside fragment packages, never a
//!   standalone file). No file-store file is registered
//!   only there, so excluding it cannot orphan a live
//!   file — and including it would pin genuinely dead
//!   derivative files forever once their bytes were
//!   re-imported inside a fragment. (The old model's
//!   `pages.hash` / `page_variants.hash` /
//!   `versions.fragment_hash` sources left the mark set
//!   with their tables in retire batch 5.)
//! * A file is deleted only after it has been observed
//!   unreferenced continuously for the grace window
//!   (`FILE_GC_GRACE_MS`): the first sweep that finds it
//!   unreferenced records it as a candidate (settings
//!   `file_gc_candidates_v1`, hash → first-seen ms); a
//!   later sweep deletes it only if it is still
//!   unreferenced and the window has elapsed, and drops
//!   it from the candidates the moment any reference
//!   reappears. Because several clients may hold one
//!   library open, the mark set is re-read before any
//!   expired candidate is actually deleted (in batches,
//!   so a mass expiry does not rescan per file): a hash
//!   another client re-referenced after the mark phase
//!   — a revived recipe's shared part above all, where
//!   one deletion would break a batch of pages — is
//!   rescued instead of deleted on a stale mark. The
//!   window replaces file mtimes as the
//!   clock (mtimes lie after library copies and backup
//!   restores; the candidate ledger is the honest
//!   record) and swallows every put→register race —
//!   registration is synchronous within its call, so a
//!   file unreferenced for a full week is not in flight
//!   anywhere, and no session-scoped undo snapshot can
//!   still be holding it.
//!
//! Trigger: `Store::open` runs the sweep best-effort,
//! throttled to once per `FILE_GC_SWEEP_INTERVAL_MS`
//! per library (settings `file_gc_last_sweep_ms`),
//! in the same posture as the other open-time
//! maintenance — a failed sweep leaves an eprintln and
//! never refuses the open. The organization server
//! additionally re-triggers the sweep once after its
//! cloud backend is assembled (its open-time pass
//! necessarily ran against the local backend), and the
//! throttle slot is kept per backend kind so the two
//! passes can never starve each other.

use crate::auth::now_ms;
use crate::store::*;
use std::collections::{HashMap, HashSet};

/// How long a file must be continuously unreferenced
/// before the sweep may delete it: 7 days.
pub const FILE_GC_GRACE_MS: i64 = 7 * 24 * 3600 * 1000;

/// Minimum spacing between automatic sweeps at
/// `Store::open`: 24 hours.
pub const FILE_GC_SWEEP_INTERVAL_MS: i64 = 24 * 3600 * 1000;

const FILE_GC_LAST_SWEEP_KEY: &str = "file_gc_last_sweep_ms";
/// The cloud backend's own throttle slot (object-storage
/// E line, 2026-12-04): `Store::open`'s tail pass always
/// runs while the local backend is still installed (the
/// server swaps its cloud pool in only after open
/// returns), so a single shared slot would let the local
/// pass starve the cloud one forever — the pool would
/// never be swept. The local key keeps its historical
/// name, so existing libraries' throttle state carries
/// over untouched; the candidate ledger stays shared (it
/// is keyed by content hash, which means the same thing
/// under every backend).
const FILE_GC_LAST_SWEEP_CLOUD_KEY: &str = "file_gc_last_sweep_cloud_ms";
const FILE_GC_CANDIDATES_KEY: &str = "file_gc_candidates_v1";

/// Outcome of one sweep pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileGcReport {
    /// Content-addressed files found in the blob store.
    pub scanned: usize,
    /// Distinct hashes the mark phase found referenced.
    pub referenced: usize,
    /// Files newly recorded as orphan candidates.
    pub new_candidates: usize,
    /// Candidate files still tracked after this pass.
    pub candidates: usize,
    /// Files physically deleted in this pass.
    pub deleted: usize,
    /// Sum of the deleted files' sizes.
    pub freed_bytes: u64,
}

/// A file-store hash is a lowercase SHA-256 hex string;
/// anything else found under `files/` is not the sweep's
/// business and is never touched.
fn is_file_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Store {
    /// The mark set: every hash any live row points at a
    /// standalone file with. See the module docs for the
    /// table list and the judgment calls (media-hash
    /// columns counted in, `fragment_media` and the
    /// canonical fingerprint left out).
    pub fn referenced_file_hashes(&self) -> SResult<HashSet<String>> {
        self.physical_file_hashes(self.logical_file_hashes()?, None)
    }

    fn logical_file_hashes(&self) -> SResult<HashSet<String>> {
        const SOURCES: &[(&str, &str)] = &[
            ("exports", "deck_hash"),
            // Lazy splitting can resume after a long pause.
            ("module_pending_imports", "deck_hash"),
            ("attachments", "hash"),
            ("link_shares", "file_hash"),
            ("media_derivatives", "derived_hash"),
            // Canonical page content (module docs): a
            // canonical page entity's content package is
            // registered only in these two columns —
            // `module_pages` carries it for every entity,
            // `module_page_contents` for entities whose
            // content the canonical model itself owns.
            ("module_pages", "content_hash"),
            ("module_page_contents", "content_hash"),
            // Complete-freeze manifest (line B2b): a
            // frozen page's content package and speaker
            // notes stand by hash reference alone once
            // the source entity moves to new bytes —
            // without these two sources the sweep would
            // reclaim exactly the bytes the freeze exists
            // to keep presenting.
            ("module_index_frozen_pages", "content_hash"),
            ("module_index_frozen_pages", "notes_hash"),
            // Page revision ledger (line B1): a history or
            // pending-publish state's bytes must survive
            // while its row stands, or restore / publish
            // would land on swept content.
            ("module_page_revisions", "content_hash"),
            // Conservative (module docs): media originals
            // are not standalone files today, but a hash in
            // this domain is treated as in use on doubt.
            ("media_derivatives", "orig_hash"),
            ("media_inplace_log", "new_hash"),
        ];
        let mut set = HashSet::new();
        for (table, col) in SOURCES {
            let sql = format!("SELECT DISTINCT {col} FROM {table}");
            let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for v in rows {
                let v = v.map_err(db_err)?;
                if is_file_hash(&v) {
                    set.insert(v);
                }
            }
        }
        {
            // Existing audit rows and normal in-place compression stay
            // conservative. Only the explicit permanent path writes 0;
            // all other tables still mark their own protected references.
            let has_keep_source: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('media_inplace_log')
                               WHERE name='keep_source')",
                [],
                |r| r.get(0),
            ).map_err(db_err)?;
            let sql = if has_keep_source {
                "SELECT DISTINCT orig_hash FROM media_inplace_log WHERE keep_source<>0"
            } else {
                // Read-only opens of older libraries do not apply migrations.
                "SELECT DISTINCT orig_hash FROM media_inplace_log"
            };
            let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(db_err)?;
            for row in rows {
                let hash = row.map_err(db_err)?;
                if is_file_hash(&hash) {
                    set.insert(hash);
                }
            }
        }
        // Share snapshot packages and product file
        // materials (product snapshot line, 2026-12-15):
        // a share's snapshot blob, and every blob-form
        // file material (video / PDF / Word / 3D), stand
        // until their rows go. The manifest's inner
        // blobs (deck + file bytes) are named inside
        // the manifest JSON itself, so the manifest is
        // parsed for its blob list — a snapshot whose
        // manifest survives but whose file bytes were
        // swept would be a hollow save.
        {
            // Q3: the same snapshot package is also named by
            // library_entries.snapshot_hash (a saved share
            // stays readable after the share itself is
            // withdrawn, which deletes the shares row) and by
            // link_share_deliveries.delivered_hash (the package
            // last delivered to a claimer). Marking only
            // shares.snapshot_hash let the sweep delete a
            // saved entry's snapshot - and, through the
            // manifest, its inner blobs - one grace window
            // after withdrawal.
            let mut snapshot_hashes: Vec<String> = Vec::new();
            for (table, col) in [
                ("shares", "snapshot_hash"),
                ("library_entries", "snapshot_hash"),
                ("link_share_deliveries", "delivered_hash"),
            ] {
                let mut stmt = self
                    .conn
                    .prepare(&format!("SELECT DISTINCT {col} FROM {table}"))
                    .map_err(db_err)?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(db_err)?;
                for v in rows {
                    snapshot_hashes.push(v.map_err(db_err)?);
                }
            }
            for v in snapshot_hashes {
                if is_file_hash(&v) {
                    if let Ok(bytes) = self.file_get(&v) {
                        if let Ok(manifest) =
                            serde_json::from_slice::<serde_json::Value>(&bytes)
                        {
                            if manifest["format"].as_str()
                                == Some("qimu-product-snapshot")
                            {
                                if let Some(list) = manifest["blobs"].as_array() {
                                    for h in list {
                                        if let Some(h) = h.as_str() {
                                            if is_file_hash(h) {
                                                set.insert(h.to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    set.insert(v);
                }
            }
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT path FROM product_materials")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for v in rows {
                let v = v.map_err(db_err)?;
                if let Some((hash, _)) =
                    crate::store_misc::product_material_blob_ref(&v)
                {
                    set.insert(hash);
                }
            }
        }
        // Product cover images (user ruling 2026-12-13):
        // cover_ref `img:<hash>` points at a standalone
        // image blob; the version-id form names no file
        // and contributes nothing.
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT cover_ref FROM products")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            for v in rows {
                let v = v.map_err(db_err)?;
                if let Some(hash) = v.strip_prefix("img:") {
                    if is_file_hash(hash) {
                        set.insert(hash.to_string());
                    }
                }
            }
        }
        Ok(set)
    }

    fn file_gc_candidates(&self) -> SResult<HashMap<String, i64>> {
        let raw = self.get_setting(FILE_GC_CANDIDATES_KEY)?;
        match raw {
            Some(s) if !s.is_empty() => {
                serde_json::from_str(&s).map_err(|e| format!("file gc candidates unreadable: {e}"))
            }
            _ => Ok(HashMap::new()),
        }
    }

    /// Explicit release must not inherit an orphan age from before a file
    /// became live again. Keep unrelated candidates, and let the next
    /// ordinary sweep begin the full grace period for these files.
    pub(crate) fn reset_file_gc_candidates<'a>(
        &self,
        hashes: impl Iterator<Item = &'a String>,
    ) -> SResult<()> {
        let mut candidates = self.file_gc_candidates()?;
        let original_count = candidates.len();
        for hash in hashes {
            candidates.remove(hash);
        }
        if candidates.len() != original_count {
            let json = serde_json::to_string(&candidates).map_err(|e| e.to_string())?;
            self.set_setting(FILE_GC_CANDIDATES_KEY, &json)?;
        }
        Ok(())
    }

    /// One sweep pass at an explicit clock (the open-time
    /// trigger uses the real clock; tests drive this).
    /// Deletes only candidates that have been
    /// continuously unreferenced for the grace window;
    /// see the module docs.
    pub fn sweep_orphan_files_at(&self, now: i64) -> SResult<FileGcReport> {
        // Read roots and age orphan recipes in one database snapshot.
        // A concurrent writer makes this transaction fail rather than
        // allowing a stale mark set to remove its newly published recipe.
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        let refs = self.physical_file_hashes(self.logical_file_hashes()?, Some(now))?;
        tx.commit().map_err(db_err)?;
        let mut report = FileGcReport {
            referenced: refs.len(),
            ..Default::default()
        };
        let loaded = self.file_gc_candidates()?;
        let mut candidates = loaded.clone();

        // Enumeration, rescue checks and physical deletion
        // all go through the instance's blob backend
        // (object-storage design, 2026-12-04): the mark set
        // above stays a pure database question, and under
        // the local backend this pass behaves exactly as
        // the pre-abstraction disk walk did.
        let stored = self.blob().list()?;
        // Delete-time recheck set, read lazily before the
        // first expired candidate is deleted and refreshed
        // every batch of deletions: the mark set above is
        // a snapshot, and another client holding the same
        // library may have re-referenced a candidate
        // (re-imported the deck, revived its recipe)
        // while this pass enumerated the store. Objects
        // of recipes no sweep has aged yet count as
        // referenced too — their root may not be
        // registered by the publishing caller yet.
        let mut fresh: Option<HashSet<String>> = None;
        let mut deletions_since_fresh = 0usize;
        for hash in stored {
            report.scanned += 1;
            if refs.contains(&hash) {
                // Referenced (again): never a
                // candidate, and any standing
                // candidacy is rescued.
                candidates.remove(&hash);
                continue;
            }
            match candidates.get(&hash) {
                Some(&first_seen) if now - first_seen >= FILE_GC_GRACE_MS => {
                    if fresh.is_none() || deletions_since_fresh >= 32 {
                        let mut set = self.referenced_file_hashes()?;
                        set.extend(self.unaged_recipe_objects()?);
                        fresh = Some(set);
                        deletions_since_fresh = 0;
                    }
                    if fresh.as_ref().is_some_and(|set| set.contains(&hash)) {
                        // Re-referenced since the mark
                        // phase: rescued, candidacy ends.
                        candidates.remove(&hash);
                        continue;
                    }
                    deletions_since_fresh += 1;
                    // The freed size comes from the object
                    // itself: the backend interface has no
                    // stat call, and a post-grace orphan is
                    // cold by construction, so one read on
                    // the delete path costs nothing that
                    // matters. A read failure means the
                    // object vanished by other means — the
                    // candidacy simply ends, uncounted,
                    // exactly as the old NotFound arm did.
                    match self.blob().get(&hash) {
                        Ok(bytes) => {
                            let size = bytes.len() as u64;
                            match self.blob().delete(&hash) {
                                Ok(()) => {
                                    report.deleted += 1;
                                    report.freed_bytes += size;
                                    candidates.remove(&hash);
                                }
                                Err(e) => {
                                    eprintln!("file gc: cannot delete {hash}: {e}");
                                }
                            }
                        }
                        Err(_) => {
                            candidates.remove(&hash);
                        }
                    }
                }
                Some(_) => {}
                None => {
                    candidates.insert(hash, now);
                    report.new_candidates += 1;
                }
            }
        }
        // Candidates whose files vanished by other means
        // stop being tracked.
        candidates.retain(|h, _| self.blob().exists(h).unwrap_or(false));
        report.candidates = candidates.len();
        if candidates != loaded {
            let json = serde_json::to_string(&candidates)
                .map_err(|e| format!("file gc candidates unwritable: {e}"))?;
            self.set_setting(FILE_GC_CANDIDATES_KEY, &json)?;
        }
        if report.deleted > 0 {
            eprintln!(
                "file gc: deleted {} orphan file(s), freed {} bytes ({} candidate(s) pending)",
                report.deleted, report.freed_bytes, report.candidates
            );
        }
        Ok(report)
    }

    /// The open-time trigger: sweep at most once per
    /// `FILE_GC_SWEEP_INTERVAL_MS` per library and
    /// backend kind (see `FILE_GC_LAST_SWEEP_CLOUD_KEY`).
    /// The slot is claimed before sweeping so concurrent
    /// openers do not pile into the same pass — and so a
    /// failed sweep consumes its slot instead of being
    /// retried on every open. Returns whether a sweep
    /// actually ran.
    pub fn maybe_sweep_orphan_files(&self) -> SResult<bool> {
        let now = now_ms();
        let key = if self.blob_backend_desc() == "local" {
            FILE_GC_LAST_SWEEP_KEY
        } else {
            FILE_GC_LAST_SWEEP_CLOUD_KEY
        };
        let last: i64 = self
            .get_setting(key)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if now - last < FILE_GC_SWEEP_INTERVAL_MS {
            return Ok(false);
        }
        self.set_setting(key, &now.to_string())?;
        self.sweep_orphan_files_at(now)?;
        Ok(true)
    }
}
