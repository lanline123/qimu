//! Content-addressed blob storage backends (server object
//! storage, user ruling 2026-12-04; design
//! `~/workspace/qimu-objstorage/DESIGN.md` §2).
//!
//! Every content byte in the product moves through one
//! pair of primitives, `Store::file_put` / `Store::file_get`,
//! and this module is the seam behind them: a synchronous
//! `BlobStore` trait held as a per-`Store`-instance field.
//! `Store::open` always installs the local backend, so the
//! client and the CLI — which share this `Store` over their
//! own local libraries — never see anything else; only the
//! organization server swaps its own instance's backend for
//! a cloud one at startup assembly
//! (`Store::replace_blob_backend`). The backend is an
//! instance field, never a global switch: a process-wide
//! one would drag every local library in the process along.
//!
//! The trait is synchronous on purpose. Core is a
//! synchronous architecture (rusqlite + std::fs) and the
//! server calls file operations while holding its store
//! mutex, so a cloud backend must present blocking calls
//! (a small hand-written S3 client over a blocking HTTP
//! stack), never an async runtime.
//!
//! Object keys mirror the local layout —
//! `<prefix><first-2-hex>/<hash>.bin` — so local↔cloud
//! migration, GC enumeration parsing and manual inspection
//! all share one shape. The local backend's prefix is
//! empty and its root is `<data root>/files`.

use crate::store::{SResult, Store};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One content-addressed object store. Objects are named
/// by their SHA-256 hash; each implementation owns the key
/// shape behind that name.
pub trait BlobStore: Send + Sync {
    /// Store `bytes` under `hash`. Writing a hash that is
    /// already present is a no-op success (content
    /// addressing makes the write idempotent).
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()>;
    /// Read the whole object. A missing object is an error.
    fn get(&self, hash: &str) -> SResult<Vec<u8>>;
    fn exists(&self, hash: &str) -> SResult<bool>;
    /// Remove the object. Deleting a missing hash is a
    /// no-op success — the F9 sweep treats an object that
    /// vanished by other means as already reclaimed.
    fn delete(&self, hash: &str) -> SResult<()>;
    /// Enumerate every object hash in the store. Only the
    /// F9 sweep and the migration tool call this; the local
    /// implementation scans the disk, a cloud one pages
    /// ListObjectsV2.
    fn list(&self) -> SResult<Vec<String>>;
    /// One-line backend self-description for logs and the
    /// settings surface: `"local"` for the local backend,
    /// e.g. `"s3:oss/cn-hangzhou/<bucket>"` for a cloud
    /// one. Never contains credentials.
    fn describe(&self) -> String;
    /// Signed direct-download URL for one object, when the
    /// backend can mint one. The read path is a setting
    /// (user ruling 2026-12-04, amending the design's
    /// fixed proxy-only point 2): server proxy by default,
    /// an admin may switch to signed direct links — the
    /// capability lives here so that setting never needs
    /// the abstraction reopened. Backends that cannot sign
    /// keep the default `None` and callers fall back to the
    /// proxy path. The local backend never signs.
    fn presign_get(&self, _hash: &str, _expires_secs: u64) -> Option<String> {
        None
    }
}

/// The local backend: the pre-abstraction file store moved
/// verbatim — `<root>/files/<first-2-hex>/<hash>.bin`,
/// craft-atomic crash-safe writes, the same error strings.
/// Local mode is byte-for-byte the behavior the product has
/// always had.
pub struct LocalBlobStore {
    files_dir: PathBuf,
}

impl LocalBlobStore {
    pub fn new(root: &Path) -> LocalBlobStore {
        LocalBlobStore {
            files_dir: root.join("files"),
        }
    }

    fn path(&self, hash: &str) -> PathBuf {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.files_dir.join(sub).join(format!("{hash}.bin"))
    }
}

impl BlobStore for LocalBlobStore {
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
        let path = self.path(hash);
        if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            // Crash-safe write via craft-atomic (storytold/craft-libs,
            // MIT OR Apache-2.0): content-addressed readers never see a
            // partially written file.
            craft_atomic::atomic_write(&path, bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn get(&self, hash: &str) -> SResult<Vec<u8>> {
        std::fs::read(self.path(hash)).map_err(|e| format!("file {hash}: {e}"))
    }

    fn exists(&self, hash: &str) -> SResult<bool> {
        Ok(self.path(hash).exists())
    }

    fn delete(&self, hash: &str) -> SResult<()> {
        match std::fs::remove_file(self.path(hash)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn list(&self) -> SResult<Vec<String>> {
        // The pre-abstraction sweep's disk walk, moved:
        // unreadable directories are skipped silently and
        // only well-formed content files count — anything
        // else under files/ is not the store's business.
        let mut out = Vec::new();
        if let Ok(subs) = std::fs::read_dir(&self.files_dir) {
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
                    if is_blob_hash(stem) {
                        out.push(stem.to_string());
                    }
                }
            }
        }
        Ok(out)
    }

    fn describe(&self) -> String {
        "local".to_string()
    }
}

/// A blob hash is a lowercase SHA-256 hex string; anything
/// else in a store listing is not a content object. (The
/// same shape rule the F9 sweep applies to its mark set.)
fn is_blob_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Store {
    /// This instance's current blob backend (an Arc clone;
    /// the lock is held only for the clone).
    pub(crate) fn blob(&self) -> Arc<dyn BlobStore> {
        self.blob.read().unwrap().clone()
    }

    /// Swap this instance's blob backend. Only the
    /// organization server calls this — at startup assembly
    /// and on a storage-settings save. `Store::open` itself
    /// always installs the local backend, so the client, the
    /// CLI and every test keep the local store they have
    /// always had.
    pub fn replace_blob_backend(&self, backend: Arc<dyn BlobStore>) {
        *self.blob.write().unwrap() = backend;
    }

    /// The current backend's self-description (see
    /// `BlobStore::describe`), for the server log and the
    /// storage settings surface.
    pub fn blob_backend_desc(&self) -> String {
        self.blob().describe()
    }
}
