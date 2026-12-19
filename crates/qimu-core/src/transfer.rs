//! 大文件分片传输引擎（旧尾 T5，2026-12-19）：分享与组织下发
//! 共用的同一通路——分片计划、逐片 SHA-256 校验、已确认分片
//! 断点续传、有界并发、进度与取消、离线后状态可恢复。
//!
//! 此前分享领取/快照/组织演示下发都是整包 base64 塞进一个
//! JSON 响应（服务器 body 上限 512 MiB，链接分享另有 200 MB
//! 上限），中断即全量重来、无逐片校验、无进度/取消；只有
//! 本地迁移中继是分片的（4 MiB/片，顺序单流）。本模块把
//! 分片语义收敛为共享服务：客户端与服务器都只认这里的
//! manifest / 已确认集合 / 重试规则，不再各写一套。
//!
//! 参数依据：分片 4 MiB 与迁移中继既有口径一致（routes_ai
//! 的分片上限同为 4 MiB），单请求内存有界、局域网一跳的
//! 重传代价可接受；并发上限 4——局域网带宽下 4 流足够吃满
//! 千兆链路的单机吞吐，又不至于把服务器的全局 store 锁与
//! 磁盘打满；每片最多尝试 4 次（首发 + 3 次重传），校验
//! 失败只重传该片。超过阈值（> 1 片）才走分片通路，小包
//! 保持既有整包形状，旧服务器/旧客户端互通不变。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// 分片大小（原始字节）：与迁移中继 MIG_CHUNK_BYTES 同口径。
pub const CHUNK_SIZE: u64 = 4 * 1024 * 1024;
/// 分片大小下限：防恶意/误配把分片切到请求数爆炸。
pub const MIN_CHUNK_SIZE: u64 = 256 * 1024;
/// 分片大小上限：单请求内存与重传代价的界。
pub const MAX_CHUNK_SIZE: u64 = 16 * 1024 * 1024;
/// 并发上限：有界，任何调用方传入的值都会被钳到这里。
pub const MAX_CONCURRENCY: usize = 4;
/// 每片最多尝试次数（首发 + 重传）。
pub const MAX_CHUNK_ATTEMPTS: u32 = 4;
/// 单次传输总量上限（业务上限如链接分享 200 MB 仍在各自
/// 入口判，这里只是通路本身的防爆界）。
pub const MAX_TRANSFER_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// 走分片通路的阈值：大于一片才分片，小包整包直达。
pub const TRANSFER_THRESHOLD: u64 = CHUNK_SIZE;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 一次传输的清单：总量 + 分片大小 + 逐片哈希 + 整包哈希。
/// 逐片哈希使「校验失败只重传该片」与「按已确认分片续传」
/// 都不需要信任对端自报的进度。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferManifest {
    pub total: u64,
    pub chunk_size: u64,
    pub chunk_sha256: Vec<String>,
    pub whole_sha256: String,
}

impl TransferManifest {
    pub fn for_bytes(bytes: &[u8]) -> Self {
        Self::for_bytes_chunked(bytes, CHUNK_SIZE)
    }

    pub fn for_bytes_chunked(bytes: &[u8], chunk_size: u64) -> Self {
        let chunk_size = chunk_size.clamp(MIN_CHUNK_SIZE, MAX_CHUNK_SIZE);
        let chunk_sha256 = bytes
            .chunks(chunk_size as usize)
            .map(sha256_hex)
            .collect();
        TransferManifest {
            total: bytes.len() as u64,
            chunk_size,
            chunk_sha256,
            whole_sha256: sha256_hex(bytes),
        }
    }

    pub fn validate(&self) -> Result<(), TransferError> {
        if self.total > MAX_TRANSFER_BYTES {
            return Err(TransferError::Invalid(format!(
                "传输总量 {} 超过上限 {}",
                self.total, MAX_TRANSFER_BYTES
            )));
        }
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&self.chunk_size) {
            return Err(TransferError::Invalid(format!(
                "分片大小 {} 不在 {}..={} 内",
                self.chunk_size, MIN_CHUNK_SIZE, MAX_CHUNK_SIZE
            )));
        }
        let expect = self.chunk_count() as usize;
        if self.chunk_sha256.len() != expect {
            return Err(TransferError::Invalid(format!(
                "分片哈希数 {} 与计划 {} 不符",
                self.chunk_sha256.len(),
                expect
            )));
        }
        if !is_sha256_hex(&self.whole_sha256)
            || self.chunk_sha256.iter().any(|h| !is_sha256_hex(h))
        {
            return Err(TransferError::Invalid("哈希不是 SHA-256 十六进制".into()));
        }
        Ok(())
    }

    pub fn chunk_count(&self) -> u64 {
        if self.total == 0 {
            0
        } else {
            self.total.div_ceil(self.chunk_size)
        }
    }

    /// 第 seq 片的 (偏移, 长度)；越界返回 None。
    pub fn chunk_range(&self, seq: u32) -> Option<(u64, u64)> {
        let offset = seq as u64 * self.chunk_size;
        if offset >= self.total {
            return None;
        }
        Some((offset, self.chunk_size.min(self.total - offset)))
    }

    pub fn chunk_len(&self, seq: u32) -> Option<u64> {
        self.chunk_range(seq).map(|(_, len)| len)
    }

    /// 校验一片：长度与哈希都必须对上清单，否则该片作废
    /// 重传（绝不把坏片计入已确认集合）。
    pub fn verify_chunk(&self, seq: u32, bytes: &[u8]) -> Result<(), TransferError> {
        let expect_len = self
            .chunk_len(seq)
            .ok_or_else(|| TransferError::Invalid(format!("分片序号 {seq} 越界")))?;
        if bytes.len() as u64 != expect_len {
            return Err(TransferError::HashMismatch { seq });
        }
        if sha256_hex(bytes) != self.chunk_sha256[seq as usize] {
            return Err(TransferError::HashMismatch { seq });
        }
        Ok(())
    }

    /// 尚未确认的分片（续传只传这些）。
    pub fn missing(&self, confirmed: &BTreeSet<u32>) -> Vec<u32> {
        (0..self.chunk_count() as u32)
            .filter(|seq| !confirmed.contains(seq))
            .collect()
    }

    pub fn confirmed_bytes(&self, confirmed: &BTreeSet<u32>) -> u64 {
        confirmed
            .iter()
            .filter_map(|seq| self.chunk_len(*seq))
            .sum()
    }

    pub fn is_complete(&self, confirmed: &BTreeSet<u32>) -> bool {
        self.missing(confirmed).is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferError {
    /// 用户取消：已确认分片保留，状态可恢复续传。
    Cancelled,
    /// 某片校验失败（长度/哈希不符）：只重传该片。
    HashMismatch { seq: u32 },
    /// 整包哈希不符：组装结果作废。
    WholeHashMismatch,
    /// 某片传输失败且重试耗尽（离线/分享者下线等）。
    Chunk { seq: u32, message: String },
    Invalid(String),
    Io(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::Cancelled => write!(f, "传输已取消，可稍后继续"),
            TransferError::HashMismatch { seq } => {
                write!(f, "第 {seq} 片校验失败")
            }
            TransferError::WholeHashMismatch => write!(f, "整包校验失败"),
            TransferError::Chunk { seq, message } => {
                write!(f, "第 {seq} 片传输失败：{message}")
            }
            TransferError::Invalid(m) | TransferError::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for TransferError {}

/// 取消开关：UI 的取消钮与引擎 worker 共用同一面旗。
#[derive(Default)]
pub struct TransferControl {
    cancelled: AtomicBool,
}

impl TransferControl {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    pub confirmed_bytes: u64,
    pub total_bytes: u64,
    pub confirmed_chunks: u64,
    pub total_chunks: u64,
}

impl TransferProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            1.0
        } else {
            self.confirmed_bytes as f32 / self.total_bytes as f32
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Active,
    Paused,
    Cancelled,
    Failed,
    Complete,
}

/// 可落盘的续传状态：清单 + 已确认集合 + 状态。离线、分享者
/// 下线、进程重启后，凭它只补未确认分片；状态文件用
/// tmp+rename 原子替换，崩溃不留半截 JSON。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResumeState {
    pub manifest: TransferManifest,
    pub confirmed: BTreeSet<u32>,
    pub status: TransferStatus,
    #[serde(default)]
    pub label: String,
}

impl ResumeState {
    pub fn new(manifest: TransferManifest, label: impl Into<String>) -> Self {
        ResumeState {
            manifest,
            confirmed: BTreeSet::new(),
            status: TransferStatus::Active,
            label: label.into(),
        }
    }

    pub fn progress(&self) -> TransferProgress {
        TransferProgress {
            confirmed_bytes: self.manifest.confirmed_bytes(&self.confirmed),
            total_bytes: self.manifest.total,
            confirmed_chunks: self.confirmed.len() as u64,
            total_chunks: self.manifest.chunk_count(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), TransferError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TransferError::Io(format!("建传输状态目录失败：{e}")))?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string(self)
            .map_err(|e| TransferError::Io(format!("传输状态序列化失败：{e}")))?;
        std::fs::write(&tmp, text)
            .map_err(|e| TransferError::Io(format!("写传输状态失败：{e}")))?;
        std::fs::rename(&tmp, path)
            .map_err(|e| TransferError::Io(format!("落传输状态失败：{e}")))?;
        Ok(())
    }

    /// 读回状态；文件不存在/损坏/清单非法都返回 None，
    /// 调用方按全新传输处理（坏状态绝不冒充已确认进度）。
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let state: ResumeState = serde_json::from_str(&text).ok()?;
        state.manifest.validate().ok()?;
        Some(state)
    }
}

/// 分片引擎：以有界并发执行未确认分片，逐片重试，确认后
/// 回报进度。`attempt(seq)` 做一片的实际收发并必须在内部
/// 完成该片的哈希校验（校验失败返回 HashMismatch，只重传
/// 该片）；`on_confirmed(seq, progress)` 在每片确认后调用，
/// 调用方在此落盘续传状态、刷新 UI 进度。
///
/// 取消/失败时返回错误，但已确认集合经 on_confirmed 已
/// 交给调用方——续传时把集合喂回来，只补缺片。
pub fn run_chunks<A, C>(
    manifest: &TransferManifest,
    already_confirmed: &BTreeSet<u32>,
    control: &TransferControl,
    concurrency: usize,
    attempt: A,
    on_confirmed: C,
) -> Result<BTreeSet<u32>, TransferError>
where
    A: Fn(u32) -> Result<(), TransferError> + Sync,
    C: Fn(u32, TransferProgress) + Sync,
{
    manifest.validate()?;
    let missing = manifest.missing(already_confirmed);
    let confirmed = Mutex::new(already_confirmed.clone());
    let next = AtomicUsize::new(0);
    let failed: Mutex<Option<TransferError>> = Mutex::new(None);
    let workers = concurrency.clamp(1, MAX_CONCURRENCY).min(missing.len().max(1));

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if control.is_cancelled() || failed.lock().unwrap().is_some() {
                    return;
                }
                let idx = next.fetch_add(1, Ordering::SeqCst);
                let Some(&seq) = missing.get(idx) else {
                    return;
                };
                let mut last_err: Option<TransferError> = None;
                let mut done = false;
                for _ in 0..MAX_CHUNK_ATTEMPTS {
                    if control.is_cancelled() {
                        return;
                    }
                    match attempt(seq) {
                        Ok(()) => {
                            done = true;
                            break;
                        }
                        Err(TransferError::Cancelled) => return,
                        Err(e) => last_err = Some(e),
                    }
                }
                if done {
                    let progress = {
                        let mut set = confirmed.lock().unwrap();
                        set.insert(seq);
                        TransferProgress {
                            confirmed_bytes: manifest.confirmed_bytes(&set),
                            total_bytes: manifest.total,
                            confirmed_chunks: set.len() as u64,
                            total_chunks: manifest.chunk_count(),
                        }
                    };
                    on_confirmed(seq, progress);
                } else {
                    let err = match last_err {
                        Some(TransferError::HashMismatch { seq }) => {
                            TransferError::Chunk {
                                seq,
                                message: "校验反复失败".into(),
                            }
                        }
                        Some(e) => e,
                        None => TransferError::Chunk {
                            seq,
                            message: "未知失败".into(),
                        },
                    };
                    let mut slot = failed.lock().unwrap();
                    if slot.is_none() {
                        *slot = Some(err);
                    }
                    return;
                }
            });
        }
    });

    if control.is_cancelled() {
        return Err(TransferError::Cancelled);
    }
    if let Some(err) = failed.into_inner().unwrap() {
        return Err(err);
    }
    Ok(confirmed.into_inner().unwrap())
}

/// 把一片写进 .part 文件的对应偏移（下载侧组装）：文件先
/// 按总量预分配，乱序到达的分片各就其位；已确认分片的
/// 字节不因续传被重写。
pub fn write_chunk_at(path: &Path, offset: u64, bytes: &[u8]) -> Result<(), TransferError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| TransferError::Io(format!("打开传输临时文件失败：{e}")))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| TransferError::Io(format!("定位分片偏移失败：{e}")))?;
    file.write_all(bytes)
        .map_err(|e| TransferError::Io(format!("写分片失败：{e}")))?;
    Ok(())
}

/// 流式校验组装完成的整包（不把大文件读进内存）。
pub fn verify_file_whole(path: &Path, manifest: &TransferManifest) -> Result<(), TransferError> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| TransferError::Io(format!("打开传输结果失败：{e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut read_total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| TransferError::Io(format!("读传输结果失败：{e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        read_total += n as u64;
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if read_total != manifest.total || digest != manifest.whole_sha256 {
        return Err(TransferError::WholeHashMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicU32;

    fn payload(chunks: usize) -> Vec<u8> {
        // 每片内容不同，哈希互不相同；小分片走 MIN 下限。
        let mut bytes = Vec::new();
        for i in 0..chunks {
            bytes.extend(vec![i as u8 + 1; MIN_CHUNK_SIZE as usize]);
        }
        bytes
    }

    #[test]
    fn manifest_plan_and_chunk_verify() {
        let bytes = payload(3);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        m.validate().unwrap();
        assert_eq!(m.chunk_count(), 3);
        assert_eq!(m.chunk_range(2), Some((2 * MIN_CHUNK_SIZE, MIN_CHUNK_SIZE)));
        assert_eq!(m.chunk_range(3), None);
        let chunk = &bytes[MIN_CHUNK_SIZE as usize..2 * MIN_CHUNK_SIZE as usize];
        m.verify_chunk(1, chunk).unwrap();
        // 坏片/错位片/截断片都判校验失败，不进已确认集合。
        let mut bad = chunk.to_vec();
        bad[0] ^= 0xff;
        assert_eq!(
            m.verify_chunk(1, &bad),
            Err(TransferError::HashMismatch { seq: 1 })
        );
        assert_eq!(
            m.verify_chunk(0, chunk),
            Err(TransferError::HashMismatch { seq: 0 })
        );
        assert_eq!(
            m.verify_chunk(1, &chunk[..10]),
            Err(TransferError::HashMismatch { seq: 1 })
        );
    }

    #[test]
    fn interrupt_then_resume_only_missing_chunks() {
        let bytes = payload(6);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        let control = TransferControl::new();
        let confirmed = Mutex::new(BTreeSet::new());
        let attempts: Mutex<HashMap<u32, u32>> = Mutex::new(HashMap::new());
        // 中断：确认满 2 片后取消（模拟离线/分享者下线/用户取消）。
        let result = run_chunks(
            &m,
            &BTreeSet::new(),
            &control,
            1,
            |seq| {
                *attempts.lock().unwrap().entry(seq).or_default() += 1;
                Ok(())
            },
            |seq, _progress| {
                let mut set = confirmed.lock().unwrap();
                set.insert(seq);
                if set.len() >= 2 {
                    control.cancel();
                }
            },
        );
        assert_eq!(result, Err(TransferError::Cancelled));
        let saved = confirmed.lock().unwrap().clone();
        assert_eq!(saved.len(), 2);

        // 续传：只传未确认的 4 片，已确认片零重传。
        let control2 = TransferControl::new();
        let attempts2: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        let done = run_chunks(
            &m,
            &saved,
            &control2,
            2,
            |seq| {
                attempts2.lock().unwrap().push(seq);
                Ok(())
            },
            |_seq, _progress| {},
        )
        .unwrap();
        assert!(m.is_complete(&done));
        let mut sent = attempts2.lock().unwrap().clone();
        sent.sort_unstable();
        assert_eq!(sent, m.missing(&saved));
    }

    #[test]
    fn corrupt_chunk_retransmits_only_that_chunk() {
        let bytes = payload(4);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        let control = TransferControl::new();
        let attempts: Mutex<HashMap<u32, u32>> = Mutex::new(HashMap::new());
        let done = run_chunks(
            &m,
            &BTreeSet::new(),
            &control,
            1,
            |seq| {
                let n = {
                    let mut map = attempts.lock().unwrap();
                    let e = map.entry(seq).or_default();
                    *e += 1;
                    *e
                };
                // 第 2 片首发损坏：校验失败，只重传该片。
                if seq == 2 && n == 1 {
                    let mut bad = vec![9u8; MIN_CHUNK_SIZE as usize];
                    bad[0] = 1;
                    return m.verify_chunk(seq, &bad);
                }
                Ok(())
            },
            |_seq, _progress| {},
        )
        .unwrap();
        assert!(m.is_complete(&done));
        let map = attempts.lock().unwrap();
        assert_eq!(map[&2], 2, "坏片重传一次");
        for seq in [0u32, 1, 3] {
            assert_eq!(map[&seq], 1, "好片不重传");
        }
    }

    #[test]
    fn concurrency_is_bounded() {
        let bytes = payload(12);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        let control = TransferControl::new();
        let in_flight = AtomicU32::new(0);
        let peak = AtomicU32::new(0);
        // 传入超上限的并发也要被钳住。
        let done = run_chunks(
            &m,
            &BTreeSet::new(),
            &control,
            64,
            |_seq| {
                let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(5));
                in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            },
            |_seq, _progress| {},
        )
        .unwrap();
        assert!(m.is_complete(&done));
        assert!(
            peak.load(Ordering::SeqCst) <= MAX_CONCURRENCY as u32,
            "峰值并发 {} 超上限",
            peak.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn offline_failure_keeps_resumable_state_on_disk() {
        let bytes = payload(5);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        let dir = std::env::temp_dir().join(format!(
            "qimu-transfer-test-{}",
            std::process::id()
        ));
        let state_path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        let control = TransferControl::new();
        let state = Mutex::new(ResumeState::new(m.clone(), "分享包"));
        // 第 3 片起对端下线：重试耗尽后整体失败。
        let result = run_chunks(
            &m,
            &BTreeSet::new(),
            &control,
            1,
            |seq| {
                if seq >= 3 {
                    Err(TransferError::Chunk {
                        seq,
                        message: "服务器不可达".into(),
                    })
                } else {
                    Ok(())
                }
            },
            |seq, _progress| {
                let mut st = state.lock().unwrap();
                st.confirmed.insert(seq);
                st.save(&state_path).unwrap();
            },
        );
        assert!(matches!(result, Err(TransferError::Chunk { seq: 3, .. })));

        // 状态落盘可恢复：已确认 3 片，续传只补 2 片。
        let loaded = ResumeState::load(&state_path).expect("状态可恢复");
        assert_eq!(loaded.confirmed.len(), 3);
        assert_eq!(loaded.manifest.missing(&loaded.confirmed), vec![3, 4]);
        assert_eq!(loaded.progress().confirmed_chunks, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn assembled_file_whole_hash_verifies() {
        let bytes = payload(3);
        let m = TransferManifest::for_bytes_chunked(&bytes, MIN_CHUNK_SIZE);
        let dir = std::env::temp_dir().join(format!(
            "qimu-transfer-whole-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("payload.part");
        let file = std::fs::File::create(&part).unwrap();
        file.set_len(m.total).unwrap();
        drop(file);
        // 乱序写入（并发到达的形状）。
        for seq in [2u32, 0, 1] {
            let (offset, len) = m.chunk_range(seq).unwrap();
            write_chunk_at(
                &part,
                offset,
                &bytes[offset as usize..(offset + len) as usize],
            )
            .unwrap();
        }
        verify_file_whole(&part, &m).unwrap();
        // 篡改一字节，整包校验必须拦下。
        write_chunk_at(&part, 0, &[0xff]).unwrap();
        assert_eq!(
            verify_file_whole(&part, &m),
            Err(TransferError::WholeHashMismatch)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
