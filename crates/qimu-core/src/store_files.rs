//! Content-addressed file store (neutral home, phase-6 line
//! R0): `Store::file_put` / `file_get` / `file_path`, the one
//! byte warehouse every face shares — the canonical model
//! included (module_model.rs reads and writes page content
//! through these). Split out of `store_pages.rs`, whose
//! remaining body is the OLD page-entity model; the methods
//! themselves are byte-identical and no call site changes
//! (they are `Store` methods). The blob backend seam behind
//! them lives in `blob.rs`.

use crate::store::*;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

impl Store {
    // ---------- file store ----------

    pub fn file_put(&self, bytes: &[u8]) -> SResult<String> {
        let mut h = Sha256::new();
        h.update(bytes);
        let hash = format!("{:x}", h.finalize());
        // The write itself goes through the instance's blob
        // backend (object-storage design, 2026-12-04); under
        // the local backend this is the pre-abstraction
        // behavior byte-for-byte — exists short-circuit,
        // then the crash-safe write inside the backend.
        let blob = self.blob();
        if !blob.exists(&hash)? {
            blob.put(&hash, bytes)?;
        }
        Ok(hash)
    }

    pub fn file_get(&self, hash: &str) -> SResult<Vec<u8>> {
        self.blob().get(hash)
    }

    pub fn file_path(&self, hash: &str) -> PathBuf {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.root
            .join("files")
            .join(sub)
            .join(format!("{hash}.bin"))
    }
}
