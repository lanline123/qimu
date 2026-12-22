//! A backup is published only after its own database and its objects agree.
//! Content is immutable and additive. The final database rename is the commit.
use crate::blob::{BlobStore, FallbackReadBlobStore, LocalBlobStore};
use crate::store::{db_err, is_sha256_hex, sha256_file_hex, sha256_hex, SResult, Store};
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

    pub(crate) fn publish(self, database: &Path) -> SResult<()> {
        File::options()
            .write(true)
            .open(&self.0)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("数据库写入失败：{e}"))?;
        // Move any old WAL aside, preserving it for rollback on rename failure.
        let mut moved = Vec::new();
        let result = (|| -> io::Result<()> {
            for suffix in ["-wal", "-shm"] {
                let side = database.with_file_name(format!("qimu.db{suffix}"));
                if side.try_exists()? {
                    let displaced = self.0.with_file_name(format!(
                        "{}{suffix}.old",
                        self.0.file_name().unwrap().to_string_lossy()
                    ));
                    fs::rename(&side, &displaced)?;
                    moved.push((side, displaced));
                }
            }
            fs::rename(&self.0, database)
        })();
        if let Err(e) = result {
            for (side, displaced) in moved.into_iter().rev() {
                fs::rename(&displaced, &side).map_err(|err| {
                    format!(
                        "数据库换入失败：{e}，日志还原失败：{err}，已保留 {}",
                        displaced.display()
                    )
                })?;
            }
            return Err(format!("数据库换入失败：{e}"));
        }
        for (_, displaced) in moved {
            let _ = fs::remove_file(displaced);
        }
        Ok(())
    }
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
            merge_objects(&self.source.join("files"), dest, &mut progress)?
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

/// Walk only the content-addressed layout. Ignore scratch files and never
/// follow directory links supplied in a backup.
pub(crate) fn merge_objects(
    files: &Path,
    destination: &Path,
    progress: &mut impl FnMut(BackupProgress) -> SResult<()>,
) -> SResult<usize> {
    let mut count = 0;
    if !files.try_exists().map_err(|e| e.to_string())? {
        return Ok(0);
    }
    if !files
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("备份文件目录无效".into());
    }
    let mut buf = vec![0_u8; 128 * 1024];
    for dir in fs::read_dir(files).map_err(|e| e.to_string())? {
        let dir = dir.map_err(|e| e.to_string())?;
        if !dir.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        for entry in fs::read_dir(dir.path()).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(hash) = name.to_str().and_then(|n| n.strip_suffix(".bin")) else {
                continue;
            };
            if !is_sha256_hex(hash)
                || dir.file_name() != &hash[..2]
                || !entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                continue;
            }
            let path = object_path(destination, hash);
            if path.is_file() && sha256_file_hex(&path).as_deref() == Ok(hash) {
                continue;
            }
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            // Validate inside the atomic write. A failed copy cannot replace
            // an existing file or leave a partial file at its content address.
            craft_atomic::atomic_write_with(&path, |out| {
                use sha2::{Digest, Sha256};
                let mut input = File::open(entry.path())?;
                let mut digest = Sha256::new();
                loop {
                    let n = input.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    digest.update(&buf[..n]);
                    out.write_all(&buf[..n])?;
                }
                if format!("{:x}", digest.finalize()) != hash {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "内容校验失败"));
                }
                Ok(())
            })
            .map_err(|e| format!("复制对象 {hash} 失败：{e}"))?;
            count += 1;
            progress(BackupProgress::Copying(count))?;
        }
    }
    Ok(count)
}

pub(crate) fn verify_contents(
    db: &Path,
    root: &Path,
    progress: &mut impl FnMut(BackupProgress) -> SResult<()>,
) -> SResult<()> {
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
    Ok(())
}
