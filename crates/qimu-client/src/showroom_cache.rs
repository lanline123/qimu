//! 演示厅离线缓存残留清理域（impl App 自 showroom.rs 拆出）。
//!
//! The offline cache bundle is retired: organization decks
//! are landed into the local library instead of cached.
//! What remains is removal of stale cache entries left by
//! older clients — the cache manager face and the local
//! shadow removal spend it, so leftover bundles can still
//! be cleaned off the disk.

use super::*;

impl App {
    /// Remove one stale cache entry and every file it owns
    /// (the deck snapshot, the bundle's index detail and
    /// block fragments with their rendered thumbnails, and
    /// any decrypted scratch copy in open/).
    pub(super) fn remove_cache(&mut self, key: &str) {
        if let Some(e) = self
            .cache_entries
            .iter()
            .find(|e| s(e, "key") == key)
            .cloned()
        {
            let _ = std::fs::remove_file(cache_dir().join(s(&e, "file")));
            // Bundle pieces (T1 cache payload) go with the deck.
            let index_file = s(&e, "index_file");
            if !index_file.is_empty() {
                let _ = std::fs::remove_file(cache_dir().join(index_file));
            }
            if let Some(blocks) = e.get("blocks").and_then(|b| b.as_array()) {
                for b in blocks {
                    let f = s(b, "file");
                    if !f.is_empty() {
                        let _ = std::fs::remove_file(cache_dir().join(f));
                    }
                    // Audit2 E-L7: the bundle's rendered thumbnails
                    // for this block version go with it — they were
                    // never counted in the entry's bytes and used to
                    // outlive every removal, unaccounted forever.
                    let vid = s(b, "version_id");
                    if !vid.is_empty() {
                        let _ = std::fs::remove_dir_all(
                            cache_dir().join("thumbs").join(vid),
                        );
                    }
                }
            }
            // Audit2 E-M6: this entry's decrypted scratch copy in
            // open/ (named by key since the M11 fix) goes too.
            let open_dir = cache_dir().join("open");
            if let Ok(rd) = std::fs::read_dir(&open_dir) {
                let prefix = format!("{}-", key);
                for ent in rd.flatten() {
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&prefix) && name.ends_with(".pptx") {
                        let _ = std::fs::remove_file(ent.path());
                    }
                }
            }
        }
        self.cache_entries.retain(|e| s(e, "key") != key);
        save_cache_index(&self.cache_entries);
        self.msg = "已移除缓存".into();
    }
}
