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
//!   `pages.hash`, `page_variants.hash`,
//!   `versions.fragment_hash`, `exports.deck_hash`,
//!   `pending_imports.deck_hash`, `attachments.hash`,
//!   `link_shares.file_hash` and
//!   `media_derivatives.derived_hash`. Because trash is
//!   a marker (rows stay), historical/withdrawn version
//!   rows stay, and pins/entries resolve through version
//!   rows, every still-reachable reference is in one of
//!   these columns. Three media-hash columns are counted
//!   as references beyond their strict need —
//!   `media_derivatives.orig_hash` and
//!   `media_inplace_log`'s two hashes: original media
//!   bytes are not stored standalone today (they live
//!   inside fragment packages), but if any legacy build
//!   ever put one, deleting it would be unrecoverable,
//!   so the doubt resolves to "in use".
//! * `fragment_media` is deliberately NOT a reference
//!   source: it is a derived scan cache over fragment
//!   contents (its `fragment_hash` duplicates the
//!   versions/pages domain, and its `media_hash` names
//!   bytes embedded inside fragment packages, never a
//!   standalone file). No file-store file is registered
//!   only there, so excluding it cannot orphan a live
//!   file — and including it would pin genuinely dead
//!   derivative files forever once their bytes were
//!   re-imported inside a fragment.
//! * A file is deleted only after it has been observed
//!   unreferenced continuously for the grace window
//!   (`FILE_GC_GRACE_MS`): the first sweep that finds it
//!   unreferenced records it as a candidate (settings
//!   `file_gc_candidates_v1`, hash → first-seen ms); a
//!   later sweep deletes it only if it is still
//!   unreferenced and the window has elapsed, and drops
//!   it from the candidates the moment any reference
//!   reappears. The window replaces file mtimes as the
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
//! never refuses the open.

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
const FILE_GC_CANDIDATES_KEY: &str = "file_gc_candidates_v1";

/// Outcome of one sweep pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileGcReport {
    /// Content-addressed files found on disk.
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
    /// table list and the two judgment calls (media-hash
    /// columns counted in, `fragment_media` left out).
    pub fn referenced_file_hashes(&self) -> SResult<HashSet<String>> {
        const SOURCES: &[(&str, &str)] = &[
            ("pages", "hash"),
            ("page_variants", "hash"),
            ("versions", "fragment_hash"),
            ("exports", "deck_hash"),
            ("pending_imports", "deck_hash"),
            ("attachments", "hash"),
            ("link_shares", "file_hash"),
            ("media_derivatives", "derived_hash"),
            // Conservative (module docs): media originals
            // are not standalone files today, but a hash in
            // this domain is treated as in use on doubt.
            ("media_derivatives", "orig_hash"),
            ("media_inplace_log", "orig_hash"),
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

    /// One sweep pass at the current time.
    pub fn sweep_orphan_files(&self) -> SResult<FileGcReport> {
        self.sweep_orphan_files_at(now_ms())
    }

    /// One sweep pass at an explicit clock (the open-time
    /// trigger uses the real clock; tests drive this).
    /// Deletes only candidates that have been
    /// continuously unreferenced for the grace window;
    /// see the module docs.
    pub fn sweep_orphan_files_at(&self, now: i64) -> SResult<FileGcReport> {
        let refs = self.referenced_file_hashes()?;
        let mut report = FileGcReport {
            referenced: refs.len(),
            ..Default::default()
        };
        let loaded = self.file_gc_candidates()?;
        let mut candidates = loaded.clone();

        let files_dir = self.root.join("files");
        if let Ok(subs) = std::fs::read_dir(&files_dir) {
            for sub in subs.flatten() {
                if !sub.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(sub.path()) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let Some(stem) = name.strip_suffix(".bin") else {
                        continue;
                    };
                    if !is_file_hash(stem) {
                        continue;
                    }
                    report.scanned += 1;
                    let hash = stem.to_string();
                    if refs.contains(&hash) {
                        // Referenced (again): never a
                        // candidate, and any standing
                        // candidacy is rescued.
                        candidates.remove(&hash);
                        continue;
                    }
                    match candidates.get(&hash) {
                        Some(&first_seen) if now - first_seen >= FILE_GC_GRACE_MS => {
                            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                            match std::fs::remove_file(entry.path()) {
                                Ok(()) => {
                                    report.deleted += 1;
                                    report.freed_bytes += size;
                                    candidates.remove(&hash);
                                }
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    candidates.remove(&hash);
                                }
                                Err(e) => {
                                    eprintln!("file gc: cannot delete {hash}: {e}");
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
            }
        }
        // Candidates whose files vanished by other means
        // stop being tracked.
        candidates.retain(|h, _| self.file_path(h).exists());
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
    /// `FILE_GC_SWEEP_INTERVAL_MS` per library. The slot
    /// is claimed before sweeping so concurrent openers
    /// do not pile into the same pass. Returns whether a
    /// sweep actually ran.
    pub fn maybe_sweep_orphan_files(&self) -> SResult<bool> {
        let now = now_ms();
        let last: i64 = self
            .get_setting(FILE_GC_LAST_SWEEP_KEY)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if now - last < FILE_GC_SWEEP_INTERVAL_MS {
            return Ok(false);
        }
        self.set_setting(FILE_GC_LAST_SWEEP_KEY, &now.to_string())?;
        self.sweep_orphan_files_at(now)?;
        Ok(true)
    }
}
