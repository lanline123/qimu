//! 大文件分片传输通路（旧尾 T5，2026-12-19）：分享与组织
//! 下发共用同一套分片会话——建会话（或按已确认分片续）→
//! 逐片 PUT/GET（原始字节 + 逐片 SHA-256）→ 完成组装整包
//! 校验。会话落盘在 `<data_dir>/transfers/<id>/`，服务器
//! 重启、客户端离线、分享者下线后凭同一清单续传，只补
//! 未确认分片；校验失败的分片被拒（422），客户端只重传
//! 该片。引擎语义（清单/分片大小/并发/重试）全在
//! qimu_core::transfer，本文件只做 HTTP 与落盘。
//!
//! 鉴权：建会话/上传/完成/取消都要实名登录（auth）——未
//! 登录零服务器访问的口径不变，安装/授权握手仍是唯一
//! 例外。下载片允许宾客会话读 owner=guest 的会话（组织
//! 公开演示的下发面本就对宾客开放，描述符只在过访问闸
//! 后才发）；实名会话只能读自己的会话。

use super::*;
use qimu_core::transfer::{
    sha256_hex, verify_file_whole, TransferManifest, TransferStatus,
};
use std::collections::BTreeSet;
use std::io::Write;

#[derive(Serialize, Deserialize)]
pub(crate) struct TransferMeta {
    owner: String,
    purpose: String,
    manifest: TransferManifest,
    status: TransferStatus,
}

use serde::Serialize;

fn valid_purpose(purpose: &str) -> bool {
    !purpose.is_empty()
        && purpose.len() <= 32
        && purpose
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 会话 id 由 (owner, purpose, 整包哈希) 确定性派生：同一
/// 内容重建会话必然落回同一目录，已确认分片天然续上，
/// 不需要客户端另存会话号。
fn transfer_id(owner: &str, purpose: &str, whole_sha256: &str) -> String {
    sha256_hex(format!("{owner}|{purpose}|{whole_sha256}").as_bytes())[..32].to_string()
}

fn transfer_dir(st: &St, id: &str) -> Option<std::path::PathBuf> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(st.data_dir.join("transfers").join(id))
}

fn load_meta(dir: &std::path::Path) -> Option<TransferMeta> {
    let text = std::fs::read_to_string(dir.join("meta.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_meta(dir: &std::path::Path, meta: &TransferMeta) -> Result<(), String> {
    std::fs::create_dir_all(dir.join("chunks"))
        .map_err(|e| format!("建传输目录失败：{e}"))?;
    let tmp = dir.join("meta.json.tmp");
    let text =
        serde_json::to_string(meta).map_err(|e| format!("传输清单序列化失败：{e}"))?;
    std::fs::write(&tmp, text).map_err(|e| format!("写传输清单失败：{e}"))?;
    std::fs::rename(&tmp, dir.join("meta.json"))
        .map_err(|e| format!("落传输清单失败：{e}"))?;
    Ok(())
}

/// 已确认集合：落盘且长度对上清单的分片。PUT 时已逐片
/// 验过哈希才原子落位，这里只核长度即可信。
fn confirmed_set(dir: &std::path::Path, manifest: &TransferManifest) -> BTreeSet<u32> {
    let mut set = BTreeSet::new();
    for seq in 0..manifest.chunk_count() as u32 {
        let path = dir.join("chunks").join(seq.to_string());
        if let (Ok(md), Some(len)) = (std::fs::metadata(&path), manifest.chunk_len(seq)) {
            if md.len() == len {
                set.insert(seq);
            }
        }
    }
    set
}

fn descriptor(id: &str, meta: &TransferMeta, confirmed: &BTreeSet<u32>) -> Value {
    json!({
        "transfer_id": id,
        "purpose": meta.purpose,
        "total": meta.manifest.total,
        "chunk_size": meta.manifest.chunk_size,
        "chunk_sha256": meta.manifest.chunk_sha256,
        "whole_sha256": meta.manifest.whole_sha256,
        "confirmed": confirmed.iter().collect::<Vec<_>>(),
        "status": meta.status,
    })
}

fn write_chunk_file(
    dir: &std::path::Path,
    seq: u32,
    bytes: &[u8],
) -> Result<(), String> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let chunks = dir.join("chunks");
    std::fs::create_dir_all(&chunks).map_err(|e| format!("建分片目录失败：{e}"))?;
    let tmp = chunks.join(format!("{seq}.tmp-{}-{n}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写分片失败：{e}"))?;
    std::fs::rename(&tmp, chunks.join(seq.to_string()))
        .map_err(|e| format!("落分片失败：{e}"))?;
    Ok(())
}

/// 把一份已在服务器手里的载荷物化为可分片下载的会话
/// （分享领取/快照/组织下发的下发侧）：分片落盘、状态
/// complete，返回描述符。同一内容重复物化只补缺片。
pub(crate) fn materialize_transfer(
    st: &St,
    owner: &str,
    purpose: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    let manifest = TransferManifest::for_bytes(bytes);
    let id = transfer_id(owner, purpose, &manifest.whole_sha256);
    let dir = transfer_dir(st, &id).ok_or("传输会话 id 非法")?;
    let meta = TransferMeta {
        owner: owner.to_string(),
        purpose: purpose.to_string(),
        manifest: manifest.clone(),
        status: TransferStatus::Complete,
    };
    save_meta(&dir, &meta)?;
    let confirmed = confirmed_set(&dir, &manifest);
    for seq in manifest.missing(&confirmed) {
        let (offset, len) = manifest.chunk_range(seq).unwrap();
        write_chunk_file(
            &dir,
            seq,
            &bytes[offset as usize..(offset + len) as usize],
        )?;
    }
    let confirmed = confirmed_set(&dir, &manifest);
    Ok(descriptor(&id, &meta, &confirmed))
}

/// 读回一份已完成上传的载荷（分享上传侧：客户端分片传
/// 完后，建分享时凭 transfer_id 取整包）。组装时整包
/// 哈希校验，不过不交付。
pub(crate) fn read_completed_transfer(
    st: &St,
    owner: &str,
    id: &str,
) -> Result<Vec<u8>, String> {
    let dir = transfer_dir(st, id).ok_or("传输会话不存在")?;
    let meta = load_meta(&dir).ok_or("传输会话不存在")?;
    if meta.owner != owner {
        return Err("传输会话不存在".into());
    }
    let confirmed = confirmed_set(&dir, &meta.manifest);
    if !meta.manifest.is_complete(&confirmed) {
        return Err("传输尚未完成，请续传后再提交".into());
    }
    assemble_payload(&dir, &meta)?;
    std::fs::read(dir.join("payload.bin"))
        .map_err(|e| format!("读传输载荷失败：{e}"))
}

/// 按序组装 payload.bin 并整包校验；已组装且校验过的
/// 直接复用。
fn assemble_payload(dir: &std::path::Path, meta: &TransferMeta) -> Result<(), String> {
    let payload = dir.join("payload.bin");
    if payload.exists() && verify_file_whole(&payload, &meta.manifest).is_ok() {
        return Ok(());
    }
    let tmp = dir.join("payload.bin.tmp");
    {
        let mut out = std::fs::File::create(&tmp)
            .map_err(|e| format!("建组装文件失败：{e}"))?;
        for seq in 0..meta.manifest.chunk_count() as u32 {
            let bytes = std::fs::read(dir.join("chunks").join(seq.to_string()))
                .map_err(|e| format!("读第 {seq} 片失败：{e}"))?;
            meta.manifest
                .verify_chunk(seq, &bytes)
                .map_err(|e| e.to_string())?;
            out.write_all(&bytes)
                .map_err(|e| format!("组装写入失败：{e}"))?;
        }
    }
    verify_file_whole(&tmp, &meta.manifest).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &payload).map_err(|e| format!("落组装文件失败：{e}"))?;
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct CreateTransferReq {
    purpose: String,
    total: u64,
    chunk_size: u64,
    chunk_sha256: Vec<String>,
    whole_sha256: String,
}

/// POST /v1/transfers — 建上传会话或续已有会话：返回
/// 已确认分片，客户端只传缺片。取消/失败过的会话重建
/// 即恢复 Active（分片不丢）。
pub(crate) async fn create_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateTransferReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !valid_purpose(&req.purpose) {
        return Err(bad("purpose 非法"));
    }
    let manifest = TransferManifest {
        total: req.total,
        chunk_size: req.chunk_size,
        chunk_sha256: req.chunk_sha256,
        whole_sha256: req.whole_sha256,
    };
    manifest.validate().map_err(|e| bad(e.to_string()))?;
    let id = transfer_id(&user.id, &req.purpose, &manifest.whole_sha256);
    let dir = transfer_dir(&st, &id).ok_or_else(not_found)?;
    let mut meta = match load_meta(&dir) {
        Some(existing) => {
            if existing.owner != user.id || existing.manifest != manifest {
                return Err(bad("传输会话清单不一致"));
            }
            existing
        }
        None => TransferMeta {
            owner: user.id.clone(),
            purpose: req.purpose.clone(),
            manifest,
            status: TransferStatus::Active,
        },
    };
    if meta.status != TransferStatus::Complete {
        meta.status = TransferStatus::Active;
    }
    save_meta(&dir, &meta).map_err(bad)?;
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}

/// 下载侧的读闸：实名会话读自己的会话；宾客只读
/// owner=guest 的会话（组织公开下发）。
fn transfer_for_read(
    st: &St,
    headers: &HeaderMap,
    id: &str,
) -> Result<(std::path::PathBuf, TransferMeta), (StatusCode, Json<Value>)> {
    let user = auth_opt(st, headers)?;
    let dir = transfer_dir(st, id).ok_or_else(not_found)?;
    let meta = load_meta(&dir).ok_or_else(not_found)?;
    let allowed = match &user {
        Some(u) => meta.owner == u.id,
        None => meta.owner == "guest" && has_guest_session(st, headers),
    };
    if !allowed {
        return Err(not_found());
    }
    Ok((dir, meta))
}

/// GET /v1/transfers/:id — 会话状态与已确认集合（续传
/// 前的对账、进度恢复都读它）。
pub(crate) async fn get_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let (dir, meta) = transfer_for_read(&st, &headers, &id)?;
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}

/// PUT /v1/transfers/:id/chunks/:seq — 上传一片（原始
/// 字节）。长度/哈希对不上清单即 422，客户端只重传
/// 该片；已确认片重复 PUT 幂等成功。
pub(crate) async fn put_transfer_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u32)>,
    body: axum::body::Bytes,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let dir = transfer_dir(&st, &id).ok_or_else(not_found)?;
    let meta = load_meta(&dir).ok_or_else(not_found)?;
    if meta.owner != user.id {
        return Err(not_found());
    }
    if body.len() as u64 > qimu_core::transfer::MAX_CHUNK_SIZE {
        return Err(bad("分片超过大小上限"));
    }
    if let Err(e) = meta.manifest.verify_chunk(seq, &body) {
        return Err(err(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{e}，请重传该片"),
        ));
    }
    write_chunk_file(&dir, seq, &body).map_err(bad)?;
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(json!({
        "seq": seq,
        "confirmed_chunks": confirmed.len(),
        "total_chunks": meta.manifest.chunk_count(),
    })))
}

/// GET /v1/transfers/:id/chunks/:seq — 下载一片（原始
/// 字节 + x-chunk-sha256 头），客户端逐片校验后落位。
pub(crate) async fn get_transfer_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u32)>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    let (dir, meta) = transfer_for_read(&st, &headers, &id)?;
    let expect = meta
        .manifest
        .chunk_sha256
        .get(seq as usize)
        .ok_or_else(not_found)?
        .clone();
    let bytes = std::fs::read(dir.join("chunks").join(seq.to_string()))
        .map_err(|_| not_found())?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/octet-stream".to_string(),
            ),
            (
                axum::http::HeaderName::from_static("x-chunk-sha256"),
                expect,
            ),
        ],
        bytes,
    )
        .into_response())
}

/// POST /v1/transfers/:id/complete — 全部片齐后组装并
/// 整包校验；缺片返回已确认集合供续传对账。
pub(crate) async fn complete_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let dir = transfer_dir(&st, &id).ok_or_else(not_found)?;
    let mut meta = load_meta(&dir).ok_or_else(not_found)?;
    if meta.owner != user.id {
        return Err(not_found());
    }
    let confirmed = confirmed_set(&dir, &meta.manifest);
    if !meta.manifest.is_complete(&confirmed) {
        return Ok(Json(json!({
            "complete": false,
            "confirmed": confirmed.iter().collect::<Vec<_>>(),
            "missing": meta.manifest.missing(&confirmed),
        })));
    }
    assemble_payload(&dir, &meta).map_err(bad)?;
    meta.status = TransferStatus::Complete;
    save_meta(&dir, &meta).map_err(bad)?;
    Ok(Json(json!({ "complete": true, "transfer_id": id })))
}

/// POST /v1/transfers/:id/cancel — 标记取消；已确认
/// 分片保留，重建会话即可续传（取消不是删除）。
pub(crate) async fn cancel_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let dir = transfer_dir(&st, &id).ok_or_else(not_found)?;
    let mut meta = load_meta(&dir).ok_or_else(not_found)?;
    if meta.owner != user.id {
        return Err(not_found());
    }
    if meta.status != TransferStatus::Complete {
        meta.status = TransferStatus::Cancelled;
        save_meta(&dir, &meta).map_err(bad)?;
    }
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}
