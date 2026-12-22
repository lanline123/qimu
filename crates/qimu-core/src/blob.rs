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
    /// Object size, `None` when the object is absent.
    /// The file GC's delete path uses this so reclaiming
    /// a large orphan never reads it into memory where
    /// the backend has a cheap stat (the local backend
    /// overrides with metadata); the default falls back
    /// to reading the object, preserving exact freed-byte
    /// accounting on stat-less backends.
    fn size(&self, hash: &str) -> SResult<Option<u64>> {
        if !self.exists(hash)? {
            return Ok(None);
        }
        Ok(Some(self.get(hash)?.len() as u64))
    }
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

    fn size(&self, hash: &str) -> SResult<Option<u64>> {
        match std::fs::metadata(self.path(hash)) {
            Ok(m) => Ok(Some(m.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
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

/// Read-through fallback composition (object-storage
/// migration tool, design §5.2 case A): a serving
/// backend in front, a read-only legacy store behind it.
/// A `get` the front cannot answer falls back to the
/// legacy store; a hit is returned and lazily backfilled
/// into the front (through the front's own write path,
/// so pool routing and the read cache apply), so each
/// legacy object crosses exactly once and later reads go
/// straight to the front. A backfill failure never fails
/// the read that found the object.
///
/// Everything else delegates to the front alone, on
/// purpose: writes never touch the legacy store (the
/// cloud-mode write semantics are the front's alone),
/// and `list` / `exists` / `delete` describe the front
/// only — the F9 sweep therefore keeps seeing exactly
/// the serving store it saw before this composition
/// existed, and legacy-store files are never reclaimed
/// through this seam (their deletion is the admin's
/// call, never a side effect of a read).
pub struct FallbackReadBlobStore {
    primary: Arc<dyn BlobStore>,
    fallback: Arc<dyn BlobStore>,
    backfill: bool,
}

impl FallbackReadBlobStore {
    pub fn new(primary: Arc<dyn BlobStore>, fallback: Arc<dyn BlobStore>) -> FallbackReadBlobStore {
        FallbackReadBlobStore { primary, fallback, backfill: true }
    }

    /// A backup must never repopulate the source from an unverified fallback.
    pub(crate) fn without_backfill(mut self) -> Self {
        self.backfill = false;
        self
    }
}

impl BlobStore for FallbackReadBlobStore {
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
        self.primary.put(hash, bytes)
    }

    fn get(&self, hash: &str) -> SResult<Vec<u8>> {
        match self.primary.get(hash) {
            Ok(bytes) => Ok(bytes),
            Err(primary_err) => match self.fallback.get(hash) {
                Ok(bytes) if !self.backfill => Ok(bytes),
                Ok(bytes) => {
                    // Lazy backfill: best effort — the
                    // read has already succeeded, and a
                    // failed backfill only means the next
                    // read walks this same path again.
                    if let Err(e) = self.primary.put(hash, &bytes) {
                        eprintln!("blob fallback: backfill of {hash} failed: {e}");
                    }
                    Ok(bytes)
                }
                // Miss in both stores is the front's own
                // miss: surface its error verbatim, never
                // a substitute object.
                Err(_) => Err(primary_err),
            },
        }
    }

    fn exists(&self, hash: &str) -> SResult<bool> {
        self.primary.exists(hash)
    }

    fn delete(&self, hash: &str) -> SResult<()> {
        self.primary.delete(hash)
    }

    fn list(&self) -> SResult<Vec<String>> {
        self.primary.list()
    }

    fn describe(&self) -> String {
        self.primary.describe()
    }

    fn presign_get(&self, hash: &str, expires_secs: u64) -> Option<String> {
        self.primary.presign_get(hash, expires_secs)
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

    /// This instance's current blob backend as a shared
    /// handle, for work that must run against the live
    /// backend without holding the store (the server's
    /// storage-migration job: it snapshots the reference
    /// set under the lock, then uploads through this
    /// handle with the lock released). The handle is the
    /// backend as of the call; a later
    /// `replace_blob_backend` does not retarget it.
    pub fn blob_backend(&self) -> Arc<dyn BlobStore> {
        self.blob()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// In-memory backend for the composition tests: a
    /// miss is an error naming the store, so a test can
    /// tell whose error surfaced.
    #[derive(Default)]
    struct MemStore {
        name: &'static str,
        objects: Mutex<HashMap<String, Vec<u8>>>,
        fail_puts: bool,
    }

    impl MemStore {
        fn named(name: &'static str) -> MemStore {
            MemStore {
                name,
                ..Default::default()
            }
        }
        fn with(self, hash: &str, bytes: &[u8]) -> MemStore {
            self.objects
                .lock()
                .unwrap()
                .insert(hash.to_string(), bytes.to_vec());
            self
        }
        fn has(&self, hash: &str) -> bool {
            self.objects.lock().unwrap().contains_key(hash)
        }
    }

    impl BlobStore for MemStore {
        fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
            if self.fail_puts {
                return Err(format!("{}: put refused", self.name));
            }
            self.objects
                .lock()
                .unwrap()
                .insert(hash.to_string(), bytes.to_vec());
            Ok(())
        }
        fn get(&self, hash: &str) -> SResult<Vec<u8>> {
            self.objects
                .lock()
                .unwrap()
                .get(hash)
                .cloned()
                .ok_or_else(|| format!("{}: file {hash}: not found", self.name))
        }
        fn exists(&self, hash: &str) -> SResult<bool> {
            Ok(self.has(hash))
        }
        fn delete(&self, hash: &str) -> SResult<()> {
            self.objects.lock().unwrap().remove(hash);
            Ok(())
        }
        fn list(&self) -> SResult<Vec<String>> {
            Ok(self.objects.lock().unwrap().keys().cloned().collect())
        }
        fn describe(&self) -> String {
            self.name.to_string()
        }
    }

    const H1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn fallback_read_backfills_into_primary() {
        let primary = Arc::new(MemStore::named("cloud"));
        let fallback = Arc::new(MemStore::named("legacy").with(H1, b"payload"));
        let store = FallbackReadBlobStore::new(primary.clone(), fallback);
        // The front misses, the legacy store answers, and
        // the object has crossed into the front afterwards.
        assert_eq!(store.get(H1).unwrap(), b"payload".to_vec());
        assert!(primary.has(H1));
        // The second read is served by the front alone.
        assert_eq!(store.get(H1).unwrap(), b"payload".to_vec());
    }

    #[test]
    fn fallback_miss_in_both_is_the_primary_error() {
        let store = FallbackReadBlobStore::new(
            Arc::new(MemStore::named("cloud")),
            Arc::new(MemStore::named("legacy")),
        );
        let err = store.get(H1).unwrap_err();
        assert!(err.starts_with("cloud:"), "primary's miss surfaces: {err}");
    }

    #[test]
    fn fallback_backfill_failure_never_fails_the_read() {
        let primary = Arc::new(MemStore {
            name: "cloud",
            fail_puts: true,
            ..Default::default()
        });
        let fallback = Arc::new(MemStore::named("legacy").with(H1, b"payload"));
        let store = FallbackReadBlobStore::new(primary, fallback);
        assert_eq!(store.get(H1).unwrap(), b"payload".to_vec());
    }

    #[test]
    fn fallback_writes_and_listings_describe_the_primary_only() {
        let primary = Arc::new(MemStore::named("cloud"));
        let fallback = Arc::new(MemStore::named("legacy").with(H1, b"old"));
        let store = FallbackReadBlobStore::new(primary.clone(), fallback.clone());
        // A write lands in the front alone.
        store.put(H1, b"new").unwrap();
        assert!(primary.has(H1));
        assert_eq!(fallback.get(H1).unwrap(), b"old".to_vec());
        // Listing and existence describe the front alone:
        // the legacy object set never leaks into the
        // serving store's enumeration.
        let h2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        fallback.objects.lock().unwrap().insert(h2.to_string(), b"x".to_vec());
        assert_eq!(store.list().unwrap(), vec![H1.to_string()]);
        assert!(!store.exists(h2).unwrap());
        assert_eq!(store.describe(), "cloud");
        // Deletion likewise reaches the front alone.
        store.delete(H1).unwrap();
        assert!(!primary.has(H1));
        assert!(fallback.has(H1));
    }
}
