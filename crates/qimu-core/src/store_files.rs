//! Physical objects retain byte-for-byte CAS semantics. A logical PPTX
//! can instead name a lossless assembly of physical objects.

use crate::blob::BlobStore;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use crate::store::*;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) fn ensure_blob(blob: &dyn BlobStore, hash: &str, bytes: &[u8]) -> SResult<()> {
    if blob.exists(hash)? {
        // A transient read error must not trigger a destructive repair.
        if blob.get(hash)? == bytes { return Ok(()); }
        eprintln!("[qimu-core] repairing corrupt file object {hash}");
        blob.delete(hash)?;
    }
    blob.put(hash, bytes)
}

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
        self.file_reader(hash)?.read()
    }

    pub fn file_path(&self, hash: &str) -> PathBuf {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.root
            .join("files")
            .join(sub)
            .join(format!("{hash}.bin"))
    }
}

// Offsets refer to the original ZIP. The skeleton contains every byte
// outside the selected payloads, including headers, names, relationships,
// CRCs and the central directory. Reassembly never rewrites XML or ZIP.
#[derive(Serialize, Deserialize)]
struct Resource {
    // Older recipes did not retain the part name; they remain readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    offset: usize,
    size: usize,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct Recipe {
    skeleton: String,
    size: usize,
    resources: Vec<Resource>,
}

impl Recipe {
    fn objects(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.skeleton.as_str())
            .chain(self.resources.iter().map(|part| part.hash.as_str()))
    }

    fn decode(json: &str) -> SResult<Self> {
        let recipe: Self = serde_json::from_str(json)
            .map_err(|e| format!("PPTX 资源清单损坏：{e}"))?;
        if recipe.objects().any(|key| key.len() != 64 || !key.bytes().all(|b|
            b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
            return Err("PPTX 资源标识无效".into());
        }
        let mut end = 0;
        for part in &recipe.resources {
            if part.offset < end || part.offset > recipe.size || part.size == 0
                || part.size > recipe.size - part.offset {
                return Err("PPTX 资源位置无效".into());
            }
            end = part.offset + part.size;
        }
        Ok(recipe)
    }

    fn assemble(&self, backend: &dyn BlobStore, hash: &str) -> SResult<Vec<u8>> {
        let skeleton = backend.get(&self.skeleton)?;
        let mut remainder = skeleton.as_slice();
        let mut output = Vec::new();
        output.try_reserve_exact(self.size).map_err(|e| format!("无法分配 PPTX 读取空间：{e}"))?;
        for part in &self.resources {
            let gap = part.offset - output.len();
            if gap > remainder.len() {
                return Err("PPTX 结构数据不完整".into());
            }
            output.extend_from_slice(&remainder[..gap]);
            remainder = &remainder[gap..];
            let label = part.name.as_deref().unwrap_or(&part.hash);
            let bytes = backend.get(&part.hash)
                .map_err(|e| format!("无法读取 PPTX 资源 {label}：{e}"))?;
            if bytes.len() != part.size {
                return Err(format!("PPTX 资源长度不符：{label}"));
            }
            output.extend_from_slice(&bytes);
        }
        if remainder.len() != self.size - output.len() {
            return Err("PPTX 结构长度不符".into());
        }
        output.extend_from_slice(remainder);
        if sha256_hex(&output) != hash {
            return Err(format!("PPTX 重建校验失败：{hash}"));
        }
        Ok(output)
    }
}

/// Capture metadata while the Store is locked, then do all I/O lock-free.
pub struct FileReader {
    backend: Arc<dyn BlobStore>,
    hash: String,
    recipe: Option<Recipe>,
    // A recipe row that no longer decodes. The read still
    // tries the whole-file object first (it survives the
    // conversion grace window, and any library that ever
    // held the file whole) and only reports this error
    // when no verified whole file stands either.
    recipe_error: Option<String>,
}

impl FileReader {
    /// Statistics only need a length. A split deck already records its
    /// original byte count, so no reassembly or media allocation is needed.
    pub fn stored_size(&self) -> Option<u64> {
        if let Some(recipe) = &self.recipe {
            if recipe.objects().all(|hash| self.backend.exists(hash).unwrap_or(false)) {
                return Some(recipe.size as u64);
            }
        }
        self.backend.size(&self.hash).ok().flatten()
    }

    pub fn read(&self) -> SResult<Vec<u8>> {
        let assembled = match (&self.recipe, &self.recipe_error) {
            (Some(recipe), _) => recipe.assemble(self.backend.as_ref(), &self.hash),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => return self.backend.get(&self.hash),
        };
        match assembled {
            Ok(bytes) => Ok(bytes),
            Err(error) => {
                // Read fallback: a missing/corrupt part or a
                // damaged recipe must not make the page
                // unreadable while the original whole file
                // is still in the store (conversion grace
                // window, or a whole copy from before the
                // recipe existed). The fallback is accepted
                // only when it hashes to the logical hash;
                // otherwise the assembly error stands.
                if let Ok(bytes) = self.backend.get(&self.hash) {
                    if sha256_hex(&bytes) == self.hash {
                        return Ok(bytes);
                    }
                }
                Err(error)
            }
        }
    }
}

/// Whether a logical file's bytes actually stand in the
/// local file store: the whole-file object, or every part
/// of its recipe. A recipe row alone proves nothing -- the
/// row survives the blobs it names -- so reuse decisions
/// probe through here instead of trusting a recorded hash.
/// Takes the caller's connection (a transaction's, during
/// an import plan) and the library root, so a caller that
/// cannot borrow the whole `Store` can still probe.
pub(crate) fn blob_present_locally(
    conn: &rusqlite::Connection,
    root: &std::path::Path,
    hash: &str,
) -> bool {
    if hash.is_empty() {
        return false;
    }
    let present = |key: &str| {
        let sub = if key.len() >= 2 { &key[..2] } else { "00" };
        std::fs::metadata(root.join("files").join(sub).join(format!("{key}.bin")))
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    };
    let row = conn
        .prepare_cached("SELECT recipe FROM pptx_file_recipes WHERE file_hash=?1")
        .and_then(|mut stmt| stmt.query_row([hash], |r| r.get::<_, String>(0)).optional());
    match row {
        // The whole file counts as well: the read falls
        // back to it when a part is missing.
        Ok(Some(json)) => match Recipe::decode(&json) {
            Ok(recipe) => present(hash) || recipe.objects().all(present),
            Err(_) => present(hash),
        },
        Ok(None) => present(hash),
        Err(_) => false,
    }
}

// Only inspect the directory and raw payload offsets. Even deflated parts
// can share identical encoded streams. The canonical split writer uses
// Store, so its media and template bytes share across source encodings.
fn resource_ranges(bytes: &[u8]) -> Option<Vec<(std::ops::Range<usize>, String)>> {
    if !bytes.starts_with(b"PK\x03\x04") { return None; }
    let mut zip = zip9::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut ranges = Vec::new();
    let mut pptx = false;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).ok()?;
        let name = entry.name().ok()?;
        if &*name == "ppt/presentation.xml" { pptx = true; }
        if entry.compressed_size() == 0 || ![
            "ppt/media/", "ppt/embeddings/", "ppt/slideMasters/", "ppt/slideLayouts/",
            "ppt/theme/", "ppt/notesMasters/", "ppt/handoutMasters/", "ppt/fonts/",
        ].iter().any(|prefix| name.starts_with(*prefix)) { continue; }
        let start = usize::try_from(entry.data_start()?).ok()?;
        let end = start.checked_add(usize::try_from(entry.compressed_size()).ok()?)?;
        if end > bytes.len() { return None; }
        ranges.push((start..end, name.to_string()));
    }
    ranges.sort_unstable_by_key(|(range, _)| range.start);
    if !pptx || ranges.is_empty() || ranges.windows(2).any(|w| w[0].0.end > w[1].0.start) {
        return None;
    }
    // The split writer sorts parts by path. Share a contiguous template
    // directory (including the intervening ZIP headers) across all pages
    // instead of storing one recipe row and reading one blob per layout.
    // Keep media independent. Never absorb an unknown part or an extra
    // field from another ZIP writer into the shared range.
    let mut grouped: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (range, name) in ranges {
        if let Some((previous, first)) = grouped.last_mut() {
            let gap = &bytes[previous.end..range.start];
            let same_folder = name.rsplit_once('/').map(|v| v.0) == first.rsplit_once('/').map(|v| v.0);
            if same_folder && (name.starts_with("ppt/slideLayouts/") || name.starts_with("ppt/slideMasters/"))
                && gap.len() == 30 + name.len() && gap.starts_with(b"PK\x03\x04")
                && gap[30..] == *name.as_bytes() && range.end - previous.start <= 2 * 1024 * 1024
            {
                previous.end = range.end;
                continue;
            }
        }
        grouped.push((range, name));
    }
    Some(grouped)
}

impl Store {
    /// Store one physical object, verifying any object
    /// already standing under its hash. The plain CAS
    /// exists-short-circuit would publish a recipe over a
    /// corrupt or truncated part and only fail at read
    /// time, where one bad shared part breaks every page
    /// naming it; here a mismatched standing object is
    /// replaced with the bytes in hand (delete first:
    /// the local backend's put is a no-op over an
    /// existing object).
    pub(crate) fn ensure_object(&self, bytes: &[u8]) -> SResult<String> {
        let hash = sha256_hex(bytes);
        ensure_blob(self.blob().as_ref(), &hash, bytes)?;
        Ok(hash)
    }

    /// Publish a recipe only after every object is available. Identical
    /// payloads reuse the existing object even when a slide renamed them.
    pub fn put_pptx(&self, bytes: &[u8]) -> SResult<String> {
        let Some(ranges) = resource_ranges(bytes) else { return self.file_put(bytes) };
        let hash = sha256_hex(bytes);
        let mut skeleton = Vec::new();
        let mut resources = Vec::with_capacity(ranges.len());
        let mut cursor = 0;
        for (range, name) in &ranges {
            skeleton.extend_from_slice(&bytes[cursor..range.start]);
            cursor = range.end;
            resources.push(Resource {
                name: Some(name.clone()),
                offset: range.start,
                size: range.len(),
                hash: self.ensure_object(&bytes[range.clone()])?,
            });
        }
        skeleton.extend_from_slice(&bytes[cursor..]);
        let recipe = Recipe {
            size: bytes.len(), resources, skeleton: self.ensure_object(&skeleton)?,
        };
        let json = serde_json::to_string(&recipe).map_err(|e| e.to_string())?;
        self.conn.execute(
            "INSERT INTO pptx_file_recipes(file_hash,recipe) VALUES(?1,?2)
             ON CONFLICT(file_hash) DO UPDATE SET recipe=excluded.recipe,unused_since=NULL
             WHERE recipe<>excluded.recipe OR unused_since IS NOT NULL",
            rusqlite::params![hash, json],
        ).map_err(db_err)?;
        // Publish-then-verify: a concurrent client's sweep
        // may have reclaimed a long-orphaned part between
        // the ensure above and this recipe landing (the
        // part was an expired candidate and this revival
        // was not yet visible to its mark set). Re-ensure
        // every object now that the recipe stands, so the
        // sweep's delete-time recheck and this repair
        // close the race from both sides.
        for (range, _) in &ranges {
            self.ensure_object(&bytes[range.clone()])?;
        }
        self.ensure_object(&skeleton)?;
        Ok(hash)
    }

    pub fn file_reader(&self, hash: &str) -> SResult<FileReader> {
        let mut recipe = None;
        let mut recipe_error = None;
        let row = self.conn.prepare_cached("SELECT recipe FROM pptx_file_recipes WHERE file_hash=?1")
            .map_err(db_err)?.query_row([hash], |r| r.get::<_, String>(0))
            .optional().map_err(db_err)?;
        if let Some(json) = row {
            match Recipe::decode(&json) {
                Ok(decoded) => recipe = Some(decoded),
                // Not raised here: the read falls back
                // to a verified whole file when one
                // stands (see FileReader::read).
                Err(error) => recipe_error = Some(error),
            }
        }
        Ok(FileReader { backend: self.blob(), hash: hash.into(), recipe, recipe_error })
    }

    pub(crate) fn file_available_locally(&self, hash: &str) -> bool {
        blob_present_locally(&self.conn, &self.root, hash)
    }

    /// Replace logical roots with physical keys for GC, backup and migration.
    /// Parts are raw CAS objects even if their bytes themselves form a PPTX.
    pub(crate) fn physical_file_hashes(
        &self,
        mut roots: HashSet<String>,
        sweep_time: Option<i64>,
    ) -> SResult<HashSet<String>> {
        let mut parts = HashSet::new();
        let mut ages = Vec::new();
        let mut stmt = self.conn.prepare("SELECT file_hash,recipe,unused_since FROM pptx_file_recipes").map_err(db_err)?;
        let mut rows = stmt.query([]).map_err(db_err)?;
        while let Some(row) = rows.next().map_err(db_err)? {
            let hash: String = row.get(0).map_err(db_err)?;
            let live = roots.remove(&hash);
            if let Some(now) = sweep_time {
                let since: Option<i64> = row.get(2).map_err(db_err)?;
                match (live, since) {
                    (true, Some(_)) => ages.push((hash.clone(), None)),
                    (false, None) => ages.push((hash.clone(), Some(now))),
                    _ => {}
                }
            }
            if live {
                // One damaged live recipe must not stall
                // the whole sweep or fail a cloud backup:
                // log it, keep the logical hash itself
                // referenced (protecting a standing whole
                // file, which the read path falls back
                // to), and expand every other recipe as
                // usual. Its parts are unknown, so they
                // age as ordinary candidates.
                match row.get::<_, String>(1).map_err(db_err)
                    .and_then(|json| Recipe::decode(&json)) {
                    Ok(recipe) => parts.extend(recipe.objects().map(str::to_owned)),
                    Err(error) => {
                        eprintln!("[qimu-core] damaged PPTX recipe {hash} isolated: {error}");
                        parts.insert(hash);
                    }
                }
            }
        }
        drop(rows);
        drop(stmt);
        if let Some(now) = sweep_time {
            for (hash, since) in ages {
                self.conn.execute("UPDATE pptx_file_recipes SET unused_since=?2 WHERE file_hash=?1",
                    rusqlite::params![hash, since]).map_err(db_err)?;
            }
            self.conn.execute("DELETE FROM pptx_file_recipes WHERE unused_since<=?1",
                [now.saturating_sub(crate::store_gc::FILE_GC_GRACE_MS)]).map_err(db_err)?;
        }
        roots.extend(parts);
        Ok(roots)
    }

    /// Objects named by recipes no sweep has aged yet
    /// (`unused_since IS NULL`): a recipe published or
    /// revived moments ago whose logical root may not be
    /// registered by its caller yet. The sweep's
    /// delete-time recheck treats these as referenced,
    /// so a part that was an expired orphan candidate
    /// survives its own revival. A damaged recipe is
    /// logged and skipped, never fatal.
    pub(crate) fn unaged_recipe_objects(&self) -> SResult<HashSet<String>> {
        let mut objects = HashSet::new();
        let mut stmt = self.conn.prepare(
            "SELECT file_hash,recipe FROM pptx_file_recipes WHERE unused_since IS NULL",
        ).map_err(db_err)?;
        let mut rows = stmt.query([]).map_err(db_err)?;
        while let Some(row) = rows.next().map_err(db_err)? {
            let hash: String = row.get(0).map_err(db_err)?;
            match row.get::<_, String>(1).map_err(db_err)
                .and_then(|json| Recipe::decode(&json)) {
                Ok(recipe) => objects.extend(recipe.objects().map(str::to_owned)),
                Err(error) => {
                    eprintln!("[qimu-core] damaged PPTX recipe {hash} isolated: {error}");
                }
            }
        }
        Ok(objects)
    }
}

impl Store {
    /// Optional upgrade for an existing library. Commit one verified mapping
    /// at a time. Never unlink the original: normal GC handles it after grace.
    /// A single missing or damaged page never stalls the
    /// batch: it is reported in the third return value
    /// (`"<hash>: <reason>"`) and the rest continue, so a
    /// rerun converts whatever remains convertible instead
    /// of hitting the same bad hash forever. The second
    /// value counts pages with nothing to split out.
    pub fn dedup_existing_pages(&self) -> SResult<(usize, usize, Vec<String>)> {
        let hashes = self.conn.prepare(
            "SELECT content_hash FROM module_pages
             UNION SELECT content_hash FROM module_page_contents
             UNION SELECT content_hash FROM module_page_revisions
             UNION SELECT content_hash FROM module_index_frozen_pages
             EXCEPT SELECT file_hash FROM pptx_file_recipes
             ORDER BY 1"
        ).map_err(db_err)?.query_map([], |r| r.get::<_, String>(0)).map_err(db_err)?
            .collect::<Result<Vec<_>, _>>().map_err(db_err)?;
        let mut converted = 0;
        let mut skipped = 0;
        let mut failed: Vec<String> = Vec::new();
        for hash in hashes {
            // Logical hashes are lowercase hex; anything
            // else (including uppercase, which can never
            // match the recomputed hash) is reported, not
            // silently counted as nothing-to-split.
            if hash.len() != 64 || !hash.bytes().all(|b|
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                failed.push(format!("{hash}: 不是小写文件哈希"));
                continue;
            }
            let bytes = match self.file_get(&hash) {
                Ok(bytes) => bytes,
                Err(error) => {
                    failed.push(format!("{hash}: 原单页文件不可读：{error}"));
                    continue;
                }
            };
            if sha256_hex(&bytes) != hash {
                failed.push(format!("{hash}: 原单页文件校验失败"));
                continue;
            }
            // One page, one transaction; any failure rolls
            // this page back (dropping the transaction)
            // and the batch moves on.
            let outcome = (|| -> SResult<bool> {
                let tx = self.conn.unchecked_transaction().map_err(db_err)?;
                self.put_pptx(&bytes)?;
                let reader = self.file_reader(&hash)?;
                if reader.recipe.is_none() {
                    return Ok(false);
                }
                if reader.read()? != bytes {
                    return Err("资源重建与原文件不一致".into());
                }
                tx.commit().map_err(db_err)?;
                Ok(true)
            })();
            match outcome {
                Ok(true) => converted += 1,
                Ok(false) => skipped += 1,
                Err(error) => failed.push(format!("{hash}: {error}")),
            }
        }
        Ok((converted, skipped, failed))
    }
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use crate::module_model::VersionKind;
    use crate::store_gc::FILE_GC_GRACE_MS;

    fn slide(n: usize) -> Vec<u8> {
        let mut parts = std::collections::BTreeMap::new();
        parts.insert("ppt/presentation.xml".into(), b"<presentation/>".to_vec());
        parts.insert(format!("ppt/slides/slide{n}.xml"), format!("<slide id='{n}'/>").into_bytes());
        parts.insert(format!("ppt/media/image{n}.png"), b"shared picture".to_vec());
        parts.insert("ppt/media/movie.mp4".into(), vec![7; 128 * 1024]);
        parts.insert("ppt/slideMasters/slideMaster1.xml".into(), b"<master/>".to_vec());
        parts.insert("ppt/slideLayouts/slideLayout1.xml".into(), b"<layout/>".to_vec());
        parts.insert("ppt/theme/theme1.xml".into(), b"<theme/>".to_vec());
        crate::pptx::Package { parts }.to_bytes().unwrap()
    }

    #[test]
    fn contiguous_layouts_share_one_range_and_reconstruct_exactly() {
        let root = std::env::temp_dir().join(crate::auth::new_id("layout-recipe"));
        let store = Store::open(&root).unwrap();
        let mut hashes = Vec::new();
        for n in 1..=2 {
            let mut pkg = crate::pptx::Package::load(&slide(n)).unwrap();
            for j in 2..=12 {
                pkg.parts.insert(format!("ppt/slideLayouts/slideLayout{j}.xml"),
                    format!("<layout n='{j}'/>").into_bytes());
            }
            let bytes = pkg.to_bytes().unwrap();
            let key = store.put_pptx(&bytes).unwrap();
            let reader = store.file_reader(&key).unwrap();
            assert_eq!(reader.read().unwrap(), bytes);
            let layouts: Vec<_> = reader.recipe.unwrap().resources.into_iter()
                .filter(|r| r.name.as_deref().unwrap_or("").starts_with("ppt/slideLayouts/"))
                .collect();
            assert_eq!(layouts.len(), 1);
            hashes.push(layouts[0].hash.clone());
        }
        assert_eq!(hashes[0], hashes[1]);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_objects_survive_until_the_last_reference_expires() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-parts"));
        let store = Store::open(&root).unwrap();
        let a = slide(1);
        let b = slide(2);
        let first = store.put_pptx(&a).unwrap();
        let second = store.put_pptx(&b).unwrap();
        assert_eq!(first, sha256_hex(&a));
        assert_eq!(second, sha256_hex(&b));
        assert_eq!(store.file_get(&first).unwrap(), a);
        assert_eq!(store.file_get(&second).unwrap(), b);
        let keys = |hash: &str| {
            let recipe = store.file_reader(hash).unwrap().recipe.unwrap();
            recipe.resources.into_iter().map(|p| p.hash).collect::<HashSet<_>>()
        };
        let shared = keys(&first);
        assert_eq!(shared.len(), 5);
        assert_eq!(shared, keys(&second));
        assert!(!store.file_path(&first).exists());
        store.conn.execute(
            "INSERT INTO module_pending_imports(id,deck_hash,created_ms,updated_ms)
             VALUES('pending',?1,1,1)", [&second],
        ).unwrap();
        let now = crate::auth::now_ms();
        store.sweep_orphan_files_at(now).unwrap();
        store.sweep_orphan_files_at(now + FILE_GC_GRACE_MS).unwrap();
        assert!(store.file_get(&first).is_err());
        assert_eq!(store.file_get(&second).unwrap(), b);
        assert!(shared.iter().all(|h| store.file_path(h).exists()));
        store.conn.execute("DELETE FROM module_pending_imports WHERE id='pending'", []).unwrap();
        store.sweep_orphan_files_at(now + 2 * FILE_GC_GRACE_MS).unwrap();
        store.sweep_orphan_files_at(now + 3 * FILE_GC_GRACE_MS).unwrap();
        assert!(shared.iter().all(|h| !store.file_path(h).exists()));
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_picture_error_identifies_the_part_and_legacy_recipes_work() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-missing-picture"));
        let store = Store::open(&root).unwrap();
        let bytes = slide(1);
        let hash = store.put_pptx(&bytes).unwrap();
        let mut recipe = store.file_reader(&hash).unwrap().recipe.unwrap();
        let media_hash = recipe.resources.iter()
            .find(|r| r.name.as_deref() == Some("ppt/media/image1.png"))
            .unwrap().hash.clone();
        for resource in &mut recipe.resources {
            resource.name = None;
        }
        let legacy = serde_json::to_string(&recipe).unwrap();
        assert_eq!(Recipe::decode(&legacy).unwrap().assemble(store.blob().as_ref(), &hash).unwrap(), bytes);
        std::fs::remove_file(store.file_path(&media_hash)).unwrap();
        let error = store.file_get(&hash).unwrap_err();
        assert!(error.contains("ppt/media/image1.png"), "{error}");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_page_upgrade_restarts_and_preserves_hash_after_backup() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-upgrade"));
        let backup = std::env::temp_dir().join(crate::auth::new_id("pptx-backup"));
        let mut store = Store::open(&root).unwrap();
        let bytes = slide(1);
        let hash = store.file_put(&bytes).unwrap();
        let module = store.create_module_record("source", "").unwrap();
        let draft = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page(&draft.id, "zh", &hash, "slide", "").unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        assert_eq!(store.dedup_existing_pages().unwrap().0, 1);
        assert_eq!(store.dedup_existing_pages().unwrap().0, 0);
        let now = crate::auth::now_ms();
        store.sweep_orphan_files_at(now).unwrap();
        store.sweep_orphan_files_at(now + FILE_GC_GRACE_MS).unwrap();
        assert!(!store.file_path(&hash).exists());
        store.backup_to(&backup).unwrap();
        let restored = Store::open_readonly(&backup).unwrap();
        assert_eq!(restored.file_get(&hash).unwrap(), bytes);
        drop(restored);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(backup).unwrap();
    }

    #[test]
    fn damaged_part_or_recipe_falls_back_to_the_whole_file() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-fallback"));
        let store = Store::open(&root).unwrap();
        let bytes = slide(1);
        // Whole file first (the conversion-grace state),
        // then the recipe over it.
        let hash = store.file_put(&bytes).unwrap();
        assert_eq!(store.put_pptx(&bytes).unwrap(), hash);
        let part = store.file_reader(&hash).unwrap().recipe.unwrap()
            .resources[0].hash.clone();
        // A corrupt shared part: assembly fails, the
        // verified whole file answers instead.
        std::fs::write(store.file_path(&part), b"corrupt").unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        // Re-putting repairs the standing part, so the
        // page reads by assembly once the whole file is
        // reclaimed.
        store.put_pptx(&bytes).unwrap();
        std::fs::remove_file(store.file_path(&hash)).unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        // A damaged recipe row likewise falls back while
        // a whole file stands, and errors once it is gone.
        store.file_put(&bytes).unwrap();
        store.conn.execute(
            "UPDATE pptx_file_recipes SET recipe='not json' WHERE file_hash=?1",
            [&hash],
        ).unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        std::fs::remove_file(store.file_path(&hash)).unwrap();
        assert!(store.file_get(&hash).is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conversion_skips_bad_pages_reports_and_reruns() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-convert-skip"));
        let mut store = Store::open(&root).unwrap();
        let bytes = slide(1);
        let good = store.file_put(&bytes).unwrap();
        let missing = sha256_hex(&slide(2));
        let module = store.create_module_record("source", "").unwrap();
        let draft = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page(&draft.id, "zh", &good, "good", "").unwrap();
        store.append_module_page(&draft.id, "zh", &missing, "missing", "").unwrap();
        store.append_module_page(&draft.id, "zh", &"A".repeat(64), "uppercase", "").unwrap();
        let (converted, _skipped, failed) = store.dedup_existing_pages().unwrap();
        assert_eq!(converted, 1);
        assert_eq!(failed.len(), 2);
        assert!(failed.iter().any(|entry| entry.starts_with(&missing)));
        assert!(failed.iter().any(|entry| entry.starts_with(&"A".repeat(64))));
        assert_eq!(store.file_get(&good).unwrap(), bytes);
        // Rerun: nothing left to convert, the same two
        // bad pages are reported again instead of
        // stalling the batch at the first of them.
        let (converted, _skipped, failed) = store.dedup_existing_pages().unwrap();
        assert_eq!(converted, 0);
        assert_eq!(failed.len(), 2);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn damaged_live_recipe_is_isolated_from_gc_and_backup_set() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-bad-recipe"));
        let store = Store::open(&root).unwrap();
        let bytes = slide(1);
        let hash = store.file_put(&bytes).unwrap();
        store.put_pptx(&bytes).unwrap();
        store.conn.execute(
            "INSERT INTO module_pending_imports(id,deck_hash,created_ms,updated_ms)
             VALUES('pending',?1,1,1)", [&hash],
        ).unwrap();
        store.conn.execute(
            "UPDATE pptx_file_recipes SET recipe='not json' WHERE file_hash=?1",
            [&hash],
        ).unwrap();
        // Neither the backup reference set nor the sweep
        // may fail wholesale on the one damaged row; the
        // logical hash stays referenced so the standing
        // whole file is protected.
        let refs = store.referenced_file_hashes().unwrap();
        assert!(refs.contains(&hash));
        let now = crate::auth::now_ms();
        store.sweep_orphan_files_at(now).unwrap();
        store.sweep_orphan_files_at(now + FILE_GC_GRACE_MS).unwrap();
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Blob backend that revives the deck through a
    /// second Store on the same library the first time
    /// the sweep enumerates objects — i.e. after the
    /// mark phase, exactly where a concurrent client's
    /// re-import lands in the race.
    struct ReviveOnList {
        root: PathBuf,
        bytes: Vec<u8>,
        armed: std::sync::atomic::AtomicBool,
    }

    impl BlobStore for ReviveOnList {
        fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
            crate::blob::LocalBlobStore::new(&self.root).put(hash, bytes)
        }
        fn get(&self, hash: &str) -> SResult<Vec<u8>> {
            crate::blob::LocalBlobStore::new(&self.root).get(hash)
        }
        fn exists(&self, hash: &str) -> SResult<bool> {
            crate::blob::LocalBlobStore::new(&self.root).exists(hash)
        }
        fn delete(&self, hash: &str) -> SResult<()> {
            crate::blob::LocalBlobStore::new(&self.root).delete(hash)
        }
        fn list(&self) -> SResult<Vec<String>> {
            if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                let other = Store::open(&self.root).unwrap();
                let hash = other.put_pptx(&self.bytes).unwrap();
                other.conn.execute(
                    "INSERT INTO module_pending_imports(id,deck_hash,created_ms,updated_ms)
                     VALUES('revived',?1,1,1)", [&hash],
                ).unwrap();
            }
            crate::blob::LocalBlobStore::new(&self.root).list()
        }
        fn describe(&self) -> String { "local".into() }
    }

    #[test]
    fn sweep_recheck_rescues_parts_rereferenced_after_the_mark() {
        let root = std::env::temp_dir().join(crate::auth::new_id("pptx-gc-recheck"));
        let store = Store::open(&root).unwrap();
        let bytes = slide(1);
        let hash = store.put_pptx(&bytes).unwrap();
        let parts = store.file_reader(&hash).unwrap().recipe.unwrap()
            .objects().map(str::to_owned).collect::<HashSet<_>>();
        // Unreferenced: parts become candidates and the
        // recipe starts aging.
        let now = crate::auth::now_ms();
        store.sweep_orphan_files_at(now).unwrap();
        // A full grace later the candidates are expired,
        // but another client re-imports the same deck
        // after this sweep's mark phase. The delete-time
        // recheck must rescue every shared part.
        store.replace_blob_backend(std::sync::Arc::new(ReviveOnList {
            root: root.clone(),
            bytes: bytes.clone(),
            armed: std::sync::atomic::AtomicBool::new(true),
        }));
        let report = store.sweep_orphan_files_at(now + FILE_GC_GRACE_MS).unwrap();
        assert_eq!(report.deleted, 0);
        assert!(parts.iter().all(|part| store.file_path(part).exists()));
        assert_eq!(store.file_get(&hash).unwrap(), bytes);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
