//! A backup is published only after its own database and its objects agree.
//! Content is immutable and additive. The final database rename is the commit.
use crate::blob::{BlobStore, FallbackReadBlobStore, LocalBlobStore};
use crate::store::{db_err, is_sha256_hex, sha256_file_hex, sha256_hex, SResult, Store};
use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const LIBRARY_LOCK: &str = ".qimu-library.lock";
const GC_LOCK: &str = ".qimu-gc.lock";

fn lock_file(root: &Path, name: &str) -> SResult<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(name))
        .map_err(|e| format!("无法锁定库目录 {}：{e}", root.display()))
}

pub(crate) fn library_guard(root: &Path, exclusive: bool) -> SResult<File> {
    let file = lock_file(root, LIBRARY_LOCK)?;
    let locked = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    locked.map_err(|e| format!("库正在使用或维护中，请关闭使用该库的程序后重试：{e}"))?;
    Ok(file)
}

pub(crate) fn reader_guard(root: &Path) -> SResult<Option<File>> {
    // Read-only media and archives from older versions need no new files.
    match File::open(root.join(LIBRARY_LOCK)) {
        Ok(file) => {
            file.try_lock_shared()
                .map_err(|e| format!("库正在维护中：{e}"))?;
            Ok(Some(file))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn sweep_guard(root: &Path) -> SResult<Option<File>> {
    let file = lock_file(root, GC_LOCK)?;
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) struct StagedDatabase(pub(crate) PathBuf);

impl StagedDatabase {
    pub(crate) fn new(root: &Path) -> Self {
        Self(root.join(crate::auth::new_id(".qimu.db.partial")))
    }

    /// Swap the staged database in. Callers hold the library's
    /// exclusive guard, so no live store can be writing the
    /// target; a leftover target WAL (crash state) is merged
    /// into the target by checkpoint BEFORE the rename and the
    /// checkpoint connection is closed first. The WAL is never
    /// moved aside: the old move-aside-then-rename sequence had
    /// a crash window that left the old database in place with
    /// its WAL displaced, silently dropping committed
    /// transactions. A WAL that cannot be checkpointed aborts
    /// the publish with the log still in place — never dropped.
    pub(crate) fn publish(self, database: &Path) -> SResult<()> {
        File::options()
            .write(true)
            .open(&self.0)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("数据库写入失败：{e}"))?;
        recover_displaced_wal(database)?;
        checkpoint_target_wal(database)?;
        fs::rename(&self.0, database).map_err(|e| format!("数据库换入失败：{e}"))?;
        sync_parent_dir(database);
        Ok(())
    }
}

fn sidecar(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Merge a leftover target WAL into the target database and
/// close the connection, so the rename that follows replaces a
/// self-contained file. No WAL (or an empty one) carries no
/// transactions and needs no connection — in particular a
/// corrupt target without a WAL stays restorable-over. A
/// non-empty WAL that cannot be checkpointed (busy reader,
/// corrupt header) aborts with the log untouched in place.
fn checkpoint_target_wal(database: &Path) -> SResult<()> {
    let wal = sidecar(database, "-wal");
    let wal_len = match fs::metadata(&wal) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(format!("无法检查数据库日志 {}：{e}", wal.display())),
    };
    if wal_len > 0 {
        if !database.is_file() {
            return Err(format!(
                "数据库文件不存在但日志 {} 仍有未合并事务，已中止换入并保留日志",
                wal.display()
            ));
        }
        let conn = Connection::open_with_flags(
            database,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
        )
        .map_err(|e| {
            format!(
                "无法打开目标库合并日志 {}（{e}），已中止换入并保留日志",
                wal.display()
            )
        })?;
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(db_err)?;
        // The checkpoint must be durable before the WAL is
        // truncated: a power cut between truncate and an
        // unsynced database write would lose the transactions
        // the checkpoint just merged.
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(db_err)?;
        let (busy, _log_frames, _checkpointed): (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| {
                format!(
                    "目标库日志 {} 无法合并（{e}），已中止换入并保留日志；请先备份该日志文件再处理",
                    wal.display()
                )
            })?;
        if busy != 0 {
            return Err(format!(
                "目标库日志 {} 正被其他连接占用，无法合并，已中止换入并保留日志；请关闭使用该库的程序后重试",
                wal.display()
            ));
        }
        // Ensure the connection is fully closed before the
        // rename: on Windows an open handle blocks replacing
        // the file, and a lingering connection could write a
        // fresh WAL over the swapped-in database.
        conn.close()
            .map_err(|(_, e)| format!("关闭目标库连接失败，已中止换入：{e}"))?;
        // A writer that raced the exclusive guard could have
        // appended fresh frames after the checkpoint; replacing
        // the database now would drop them, so refuse instead.
        match fs::metadata(&wal) {
            Ok(m) if m.len() > 0 => {
                return Err(format!(
                    "目标库日志 {} 在合并后又有新事务，已中止换入并保留日志",
                    wal.display()
                ));
            }
            _ => {}
        }
    }
    // Any sidecars left now are empty/stale (a clean last close
    // deletes them; what remains carries no frames). Remove so
    // no stale wal-index is paired with the swapped-in file.
    // Best-effort: an empty WAL left behind is harmless.
    let _ = fs::remove_file(&wal);
    let _ = fs::remove_file(sidecar(database, "-shm"));
    Ok(())
}

/// Legacy recovery for the pre-checkpoint publish, which moved
/// the target WAL to `<staged>-wal.old` before renaming. A
/// crash in that window left the staged file AND its displaced
/// WAL side by side with the old database still in place: that
/// publish never committed, so the WAL still belongs to the
/// standing database and is put back for the checkpoint to
/// merge. A displaced WAL whose staged file is gone is
/// ambiguous (committed publish that crashed before cleanup,
/// or a failed rollback) — it is left untouched and logged,
/// never replayed onto what may be the new database and never
/// deleted. Callers hold the exclusive guard.
pub(crate) fn recover_displaced_wal(database: &Path) -> SResult<()> {
    let Some(parent) = database.parent() else {
        return Ok(());
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("无法扫描库目录 {}：{e}", parent.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let Some(staged_name) = name
            .to_str()
            .and_then(|n| n.strip_suffix("-wal.old"))
            .filter(|n| n.starts_with(".qimu.db.partial_"))
        else {
            continue;
        };
        let displaced = entry.path();
        if !parent.join(staged_name).is_file() {
            eprintln!(
                "displaced WAL {} has no staged database; left untouched for manual recovery",
                displaced.display()
            );
            continue;
        }
        let displaced_len = fs::metadata(&displaced).map(|m| m.len()).unwrap_or(0);
        if displaced_len == 0 {
            let _ = fs::remove_file(&displaced);
            let _ = fs::remove_file(parent.join(format!("{staged_name}-shm.old")));
            continue;
        }
        if !database.is_file() {
            return Err(format!(
                "未完成的换入留下了日志 {}，但数据库文件不存在，已中止并保留日志",
                displaced.display()
            ));
        }
        let wal = sidecar(database, "-wal");
        match fs::metadata(&wal) {
            Ok(m) if m.len() > 0 => {
                return Err(format!(
                    "未完成的换入日志 {} 与现有日志 {} 同时存在，无法判断归属，已中止并保留两者",
                    displaced.display(),
                    wal.display()
                ));
            }
            Ok(_) => {
                // Empty standing WAL carries no frames; clear it
                // and its stale index so the displaced log lands
                // on a clean slate.
                let _ = fs::remove_file(&wal);
                let _ = fs::remove_file(sidecar(database, "-shm"));
            }
            Err(_) => {}
        }
        fs::rename(&displaced, &wal).map_err(|e| {
            format!(
                "还原未完成换入的日志 {} 失败：{e}，日志仍保留在原处",
                displaced.display()
            )
        })?;
        let shm_old = parent.join(format!("{staged_name}-shm.old"));
        if shm_old.is_file() {
            // Best-effort: SQLite rebuilds a missing/mismatched
            // wal-index from the WAL itself.
            let _ = fs::rename(&shm_old, sidecar(database, "-shm"));
        }
        eprintln!(
            "recovered displaced WAL from an interrupted publish: {} -> {}",
            displaced.display(),
            wal.display()
        );
    }
    Ok(())
}

/// Make the rename itself durable. Unix fsyncs the parent
/// directory; Windows has no directory fsync (the rename goes
/// through MoveFileEx), so it is a no-op there — the same
/// posture as the atomic-write helper. Best-effort and logged:
/// the rename has already committed, so reporting failure
/// would misstate the outcome.
fn sync_parent_dir(database: &Path) {
    #[cfg(unix)]
    if let Some(parent) = database.parent() {
        match File::open(parent).and_then(|dir| dir.sync_all()) {
            Ok(()) => {}
            Err(e) => eprintln!(
                "parent directory sync after database publish failed for {}: {e}",
                parent.display()
            ),
        }
    }
    #[cfg(not(unix))]
    let _ = database;
}

impl Drop for StagedDatabase {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The snapshot and backend handle outlive the caller's store mutex.
pub struct LibraryBackup {
    staged: StagedDatabase,
    source: PathBuf,
    destination: PathBuf,
    backend: Arc<dyn BlobStore>,
    _source_guard: File,
    _destination_guard: File,
    _gc_guard: File,
}

impl Store {
    /// Keep the database lock only through VACUUM INTO. The GC guard pins the
    /// snapshot's objects across all processes until the copy has finished.
    pub fn prepare_backup(&self, dest: &Path) -> SResult<LibraryBackup> {
        let source = self.root.canonicalize().map_err(|e| e.to_string())?;
        fs::create_dir_all(dest).map_err(|e| format!("创建备份目录失败：{e}"))?;
        let destination = dest.canonicalize().map_err(|e| e.to_string())?;
        if destination.starts_with(&source) || source.starts_with(&destination) {
            return Err("备份目录和当前库目录不能相同或互相嵌套".into());
        }
        let gc = lock_file(&source, GC_LOCK)?;
        gc.try_lock()
            .map_err(|e| format!("正在备份或清理库文件，请稍后重试：{e}"))?;
        let job = LibraryBackup {
            staged: StagedDatabase::new(&destination),
            _source_guard: library_guard(&source, false)?,
            _destination_guard: library_guard(&destination, true)?,
            _gc_guard: gc,
            source,
            destination,
            backend: self.blob(),
        };
        crate::module_model::vacuum_into_verified(&self.conn, &job.staged.0).map_err(db_err)?;
        Ok(job)
    }

    pub fn backup_to(&self, dest: &Path) -> SResult<usize> {
        self.prepare_backup(dest)?.finish(|_| Ok(()))
    }

    pub fn begin_library_maintenance(root: &Path) -> SResult<File> {
        library_guard(root, true)
    }
}

impl LibraryBackup {
    /// A progress callback may cancel before publication. Report completed
    /// files while copying, then verified objects during validation.
    pub fn finish(self, mut progress: impl FnMut(BackupProgress) -> SResult<()>) -> SResult<usize> {
        let dest = &self.destination;
        let db = &self.staged.0;
        progress(BackupProgress::Copying(0))?;
        let count = if self.backend.describe() == "local" {
            // Same referenced set the remote branch copies: an
            // unreferenced orphan in the source (corrupt or not)
            // must not block the backup, and a referenced object
            // that is missing or corrupt still fails the whole
            // job inside merge_objects. The snapshot reader is
            // dropped with this block, before publish renames
            // the staged file it has open.
            let hashes = {
                let snapshot = Store::snapshot_reader(db, &self.source)?;
                snapshot.referenced_file_hashes()?
            };
            merge_objects(&self.source.join("files"), dest, &hashes, &mut progress)?
        } else {
            let snapshot = Store::snapshot_reader(db, &self.source)?;
            let backend = Arc::new(
                FallbackReadBlobStore::new(
                    self.backend.clone(),
                    Arc::new(LocalBlobStore::new(&self.source)),
                )
                .without_backfill(),
            );
            snapshot.replace_blob_backend(backend.clone());
            let hashes = snapshot.referenced_file_hashes()?;
            for (i, hash) in hashes.iter().enumerate() {
                let bytes = backend
                    .get(hash)
                    .map_err(|e| format!("备份缺少对象 {hash}：{e}"))?;
                if sha256_hex(&bytes) != *hash {
                    return Err(format!("备份对象损坏：{hash}"));
                }
                let path = object_path(dest, hash);
                fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
                craft_atomic::atomic_write(&path, &bytes).map_err(|e| e.to_string())?;
                progress(BackupProgress::Copying(i + 1))?;
            }
            hashes.len()
        };
        verify_contents(db, dest, &mut progress)?;
        self.staged.publish(&dest.join("qimu.db"))?;
        Ok(count)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum BackupProgress {
    Copying(usize),
    Verifying(usize),
}

fn object_path(root: &Path, hash: &str) -> PathBuf {
    root.join("files")
        .join(&hash[..2])
        .join(format!("{hash}.bin"))
}

/// Copy exactly the snapshot's referenced objects from a local
/// `files/` tree into the destination, repairing damaged
/// destination copies from verified source bytes. Unreferenced
/// objects in the source are never looked at: a corrupt orphan
/// cannot block a backup or a restore. A referenced object
/// that is missing, not a plain file, or whose bytes do not
/// hash to its address fails the whole merge — including when
/// the destination already holds a good copy, matching the
/// remote-backend branch, which validates every referenced
/// object it reads. Directory links supplied in a backup are
/// never followed.
pub(crate) fn merge_objects(
    files: &Path,
    destination: &Path,
    hashes: &HashSet<String>,
    progress: &mut impl FnMut(BackupProgress) -> SResult<()>,
) -> SResult<usize> {
    if hashes.is_empty() {
        return Ok(0);
    }
    match files.symlink_metadata() {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err("备份文件目录无效".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(format!(
                "缺少 {} 个被引用对象：文件目录 {} 不存在",
                hashes.len(),
                files.display()
            ));
        }
        Err(e) => return Err(e.to_string()),
    }
    // Sorted for a deterministic copy order and progress.
    let mut ordered: Vec<&String> = hashes.iter().collect();
    ordered.sort();
    let mut count = 0;
    let mut buf = vec![0_u8; 128 * 1024];
    for hash in ordered {
        if !is_sha256_hex(hash) {
            return Err(format!("被引用对象地址无效：{hash}"));
        }
        let source = files.join(&hash[..2]).join(format!("{hash}.bin"));
        let plain_file = source
            .parent()
            .and_then(|dir| dir.symlink_metadata().ok())
            .is_some_and(|m| m.is_dir())
            && source
                .symlink_metadata()
                .is_ok_and(|m| m.is_file());
        if !plain_file {
            return Err(format!("缺少被引用对象 {hash}"));
        }
        let path = object_path(destination, hash);
        if path.is_file() && sha256_file_hex(&path).as_deref() == Ok(hash.as_str()) {
            // The destination copy is good, but a corrupt
            // referenced source object still fails the job.
            if sha256_file_hex(&source).as_deref() != Ok(hash.as_str()) {
                return Err(format!("被引用对象损坏：{hash}"));
            }
            continue;
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        // Validate inside the atomic write. A failed copy cannot replace
        // an existing file or leave a partial file at its content address.
        craft_atomic::atomic_write_with(&path, |out| {
            use sha2::{Digest, Sha256};
            let mut input = File::open(&source)?;
            let mut digest = Sha256::new();
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                digest.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
            if format!("{:x}", digest.finalize()) != *hash {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "内容校验失败"));
            }
            Ok(())
        })
        .map_err(|e| format!("复制对象 {hash} 失败：{e}"))?;
        count += 1;
        progress(BackupProgress::Copying(count))?;
    }
    Ok(count)
}

/// Verify every referenced object under `root` and hand the
/// referenced set back, so a restore merges exactly the set it
/// just verified instead of recomputing it.
pub(crate) fn verify_contents(
    db: &Path,
    root: &Path,
    progress: &mut impl FnMut(BackupProgress) -> SResult<()>,
) -> SResult<HashSet<String>> {
    let snapshot = Store::snapshot_reader(db, root)?;
    let hashes = snapshot.referenced_file_hashes()?;
    progress(BackupProgress::Verifying(0))?;
    for (i, hash) in hashes.iter().enumerate() {
        let actual = sha256_file_hex(&snapshot.file_path(hash))
            .map_err(|e| format!("缺少或无法读取备份对象 {hash}：{e}"))?;
        if actual != *hash {
            return Err(format!("备份对象损坏：{hash}"));
        }
        progress(BackupProgress::Verifying(i + 1))?;
    }
    Ok(hashes)
}
