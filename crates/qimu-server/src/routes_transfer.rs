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
//!
//! 会话不是长期凭据（T5 安全修复，2026-12-20）：每个会话
//! 带过期时刻（72 小时），物化下发的会话还绑源（身份
//! 分享 / 链接分享 / 组织演示），下载每一片前按源的
//! 现行状态复检——分享撤回/过期、演示下架、成员失权后
//! 描述符立即失效（与「删分享=撤回、未缓存收不到；
//! 管理员删=下架」的分享语义一致，已缓存副本不受
//! 影响）。撤回/删除记录的入口还会主动清掉对应会话。
//! 过期会话由建会话/物化时的惰性清扫回收（GC），新
//! 会话受每 owner 与全局的会话数/预留字节配额约束，
//! 任一登录用户建再多会话也填不满盘。升级前落盘的
//! 旧 meta 没有过期/源字段：一律按已过期处理，重新
//! 领取/重建会话即得新描述符（fail-closed，不给旧
//! 描述符续命）。

use super::*;
use qimu_core::transfer::{
    sha256_hex, verify_file_whole, TransferManifest, TransferStatus,
};
use std::collections::BTreeSet;
use std::io::Write;

/// 会话寿命：72 小时。断点续传的窗口足够宽（离线一周
/// 内回来续），又不让描述符成为长期凭据；过期后重新
/// 领取/重建即续（源仍有效时分片可保留，见
/// create/materialize 的刷新路径）。
pub(crate) const TRANSFER_TTL_MS: i64 = 72 * 3_600_000;
/// 每 owner 同时存在的会话数上限（guest 共用一桶，
/// 与其共用 owner 的既有口径一致）。
const MAX_SESSIONS_PER_OWNER: usize = 64;
/// 全局会话数上限。
const MAX_SESSIONS_TOTAL: usize = 512;
/// 每 owner 预留字节上限（按清单总量计，chunks 与
/// 组装 payload 的实际占盘至多约为其两倍，仍有界）。
const MAX_BYTES_PER_OWNER: u64 = 16 * 1024 * 1024 * 1024;
/// 全局预留字节上限。
const MAX_BYTES_TOTAL: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(crate) struct TransferMeta {
    owner: String,
    purpose: String,
    manifest: TransferManifest,
    status: TransferStatus,
    /// 建会话/最近一次刷新时刻（旧 meta 缺省 0）。
    #[serde(default)]
    created_ms: i64,
    /// 过期时刻：到点即失效待清扫（旧 meta 缺省 0 =
    /// 已过期，fail-closed）。
    #[serde(default)]
    expires_ms: i64,
    /// 源种类："" = 上传会话（无源，owner 本人）；
    /// "share" = 身份分享快照；"link_share" = 链接
    /// 分享领取；"showroom" = 组织演示下发。
    #[serde(default)]
    source_kind: String,
    /// 源 id（分享 id / 链接 token_hash / 演示 id）。
    /// 只落服务器 meta，绝不进描述符。
    #[serde(default)]
    source_id: String,
}

use serde::Serialize;

fn valid_purpose(purpose: &str) -> bool {
    !purpose.is_empty()
        && purpose.len() <= 32
        && purpose
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 会话 id 由 (owner, purpose, 源, 整包哈希) 确定性
/// 派生：同一内容同一源重建会话必然落回同一目录，
/// 已确认分片天然续上；同一内容经两个不同分享领取
/// 是两个会话，一份分享撤回只失效它自己的会话。
fn transfer_id(
    owner: &str,
    purpose: &str,
    source_kind: &str,
    source_id: &str,
    whole_sha256: &str,
) -> String {
    sha256_hex(
        format!("{owner}|{purpose}|{source_kind}|{source_id}|{whole_sha256}")
            .as_bytes(),
    )[..32]
        .to_string()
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

fn unique_tmp(dir: &std::path::Path, stem: &str) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    dir.join(format!("{stem}.tmp-{}-{n}", std::process::id()))
}

fn save_meta(dir: &std::path::Path, meta: &TransferMeta) -> Result<(), String> {
    std::fs::create_dir_all(dir.join("chunks"))
        .map_err(|e| format!("建传输目录失败：{e}"))?;
    let tmp = unique_tmp(dir, "meta.json");
    let text =
        serde_json::to_string(meta).map_err(|e| format!("传输清单序列化失败：{e}"))?;
    std::fs::write(&tmp, text).map_err(|e| format!("写传输清单失败：{e}"))?;
    std::fs::rename(&tmp, dir.join("meta.json"))
        .map_err(|e| format!("落传输清单失败：{e}"))?;
    Ok(())
}

fn meta_expired(meta: &TransferMeta, now_ms: i64) -> bool {
    meta.expires_ms <= now_ms
}

/// 全部现存会话 (id, 目录, meta)；meta 缺失/损坏的
/// 目录不计入（清扫按目录年龄另行回收）。
fn list_sessions(st: &St) -> Vec<(String, std::path::PathBuf, TransferMeta)> {
    let root = st.data_dir.join("transfers");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return out;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|n| n.to_string())
        else {
            continue;
        };
        if let Some(meta) = load_meta(&dir) {
            out.push((id, dir, meta));
        }
    }
    out
}

/// GC：清扫过期会话（含无过期字段的旧 meta）与
/// meta 缺失/损坏且目录已老于会话寿命的孤儿目录。
/// 建会话/物化前惰性跑，不需要后台任务。
pub(crate) fn sweep_expired_transfers(st: &St) -> usize {
    sweep_expired_transfers_except(st, "")
}

/// 清扫过期会话，豁免一个 id（正在重建续传的本
/// 会话刷新过期而不是被清；空串不豁免任何会话，
/// 会话 id 恒为 32 位 hex）。
fn sweep_expired_transfers_except(st: &St, keep_id: &str) -> usize {
    let now = qimu_core::auth::now_ms();
    let root = st.data_dir.join("transfers");
    let Ok(entries) = std::fs::read_dir(&root) else {
        return 0;
    };
    let mut swept = 0;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if dir.file_name().and_then(|n| n.to_str()) == Some(keep_id)
            && !keep_id.is_empty()
        {
            continue;
        }
        let dead = match load_meta(&dir) {
            Some(meta) => meta_expired(&meta, now),
            None => entry
                .metadata()
                .and_then(|md| md.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|age| age.as_millis() as i64 > TRANSFER_TTL_MS)
                .unwrap_or(false),
        };
        if dead && std::fs::remove_dir_all(&dir).is_ok() {
            swept += 1;
        }
    }
    swept
}

/// 主动失效一源的全部会话（分享撤回/接收方删记录
/// 时调用）：不等下一片复检，目录当场清掉。
/// owner 为 Some 时只清该 owner 的。
pub(crate) fn revoke_source_transfers(
    st: &St,
    source_kind: &str,
    source_id: &str,
    owner: Option<&str>,
) -> usize {
    let mut revoked = 0;
    for (_id, dir, meta) in list_sessions(st) {
        if meta.source_kind == source_kind
            && meta.source_id == source_id
            && owner.map(|o| o == meta.owner).unwrap_or(true)
            && std::fs::remove_dir_all(&dir).is_ok()
        {
            revoked += 1;
        }
    }
    revoked
}

/// 配额闸：新会话不得突破每 owner / 全局的会话数
/// 与预留字节上限。调用前先清扫过期。
fn ensure_quota(st: &St, owner: &str, add_bytes: u64) -> Result<(), String> {
    let mut owner_sessions = 0usize;
    let mut total_sessions = 0usize;
    let mut owner_bytes = 0u64;
    let mut total_bytes = 0u64;
    for (_id, _dir, meta) in list_sessions(st) {
        total_sessions += 1;
        total_bytes = total_bytes.saturating_add(meta.manifest.total);
        if meta.owner == owner {
            owner_sessions += 1;
            owner_bytes = owner_bytes.saturating_add(meta.manifest.total);
        }
    }
    if owner_sessions >= MAX_SESSIONS_PER_OWNER
        || total_sessions >= MAX_SESSIONS_TOTAL
    {
        return Err("传输会话数已达上限，请等已有传输完成或过期后再试".into());
    }
    if owner_bytes.saturating_add(add_bytes) > MAX_BYTES_PER_OWNER
        || total_bytes.saturating_add(add_bytes) > MAX_BYTES_TOTAL
    {
        return Err("传输预留空间已达上限，请等已有传输完成或过期后再试".into());
    }
    Ok(())
}

/// 已确认集合：落盘且长度对上清单的分片。PUT 时已逐片
/// 验过哈希才原子落位，这里只核长度即可信；物化与
/// 下载发片另有逐片哈希复核与自愈。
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
        "expires_ms": meta.expires_ms,
    })
}

fn write_chunk_file(
    dir: &std::path::Path,
    seq: u32,
    bytes: &[u8],
) -> Result<(), String> {
    let chunks = dir.join("chunks");
    std::fs::create_dir_all(&chunks).map_err(|e| format!("建分片目录失败：{e}"))?;
    let tmp = unique_tmp(&chunks, &seq.to_string());
    std::fs::write(&tmp, bytes).map_err(|e| format!("写分片失败：{e}"))?;
    std::fs::rename(&tmp, chunks.join(seq.to_string()))
        .map_err(|e| format!("落分片失败：{e}"))?;
    Ok(())
}

/// 把一份已在服务器手里的载荷物化为可分片下载的会话
/// （分享领取/快照/组织下发的下发侧）：分片落盘、状态
/// complete，返回描述符。同一内容同一源重复物化只补
/// 缺片并刷新过期；落盘片逐片验哈希，同长坏片当场
/// 重写自愈（审计 ⑤）。源绑定供下载前复检。
pub(crate) fn materialize_transfer(
    st: &St,
    owner: &str,
    purpose: &str,
    source_kind: &str,
    source_id: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    materialize_transfer_ttl(
        st,
        owner,
        purpose,
        source_kind,
        source_id,
        bytes,
        TRANSFER_TTL_MS,
    )
}

pub(crate) fn materialize_transfer_ttl(
    st: &St,
    owner: &str,
    purpose: &str,
    source_kind: &str,
    source_id: &str,
    bytes: &[u8],
    ttl_ms: i64,
) -> Result<Value, String> {
    let manifest = TransferManifest::for_bytes(bytes);
    let id = transfer_id(owner, purpose, source_kind, source_id, &manifest.whole_sha256);
    let dir = transfer_dir(st, &id).ok_or("传输会话 id 非法")?;
    // 本会话过期未清时刷新保片；其余过期会话清扫
    // 腾配额。既有会话不重复占配额。
    let existing = load_meta(&dir);
    sweep_expired_transfers_except(st, &id);
    if existing.is_none() {
        ensure_quota(st, owner, manifest.total)?;
    }
    let now = qimu_core::auth::now_ms();
    let meta = TransferMeta {
        owner: owner.to_string(),
        purpose: purpose.to_string(),
        manifest: manifest.clone(),
        status: TransferStatus::Complete,
        created_ms: existing
            .as_ref()
            .map(|m| m.created_ms)
            .filter(|t| *t > 0)
            .unwrap_or(now),
        expires_ms: now + ttl_ms,
        source_kind: source_kind.to_string(),
        source_id: source_id.to_string(),
    };
    save_meta(&dir, &meta)?;
    for seq in 0..manifest.chunk_count() as u32 {
        let (offset, len) = manifest.chunk_range(seq).unwrap();
        let want = &bytes[offset as usize..(offset + len) as usize];
        let standing = std::fs::read(dir.join("chunks").join(seq.to_string()))
            .ok()
            .filter(|have| manifest.verify_chunk(seq, have).is_ok());
        if standing.is_none() {
            write_chunk_file(&dir, seq, want)?;
        }
    }
    let confirmed = confirmed_set(&dir, &manifest);
    Ok(descriptor(&id, &meta, &confirmed))
}

/// 读回一份已完成上传的载荷（分享上传侧）。组装时
/// 整包哈希校验，不过不交付。只认上传用途的未过期
/// 会话（审计 ⑦：不绑 purpose 时下载会话也能被当
/// 上传载荷读回）。
pub(crate) fn read_completed_transfer(
    st: &St,
    owner: &str,
    id: &str,
) -> Result<Vec<u8>, String> {
    let dir = transfer_dir(st, id).ok_or("传输会话不存在")?;
    let meta = load_meta(&dir).ok_or("传输会话不存在")?;
    if meta.owner != owner
        || meta.purpose != "share_upload"
        || !meta.source_kind.is_empty()
    {
        return Err("传输会话不存在".into());
    }
    if meta_expired(&meta, qimu_core::auth::now_ms()) {
        return Err("传输会话已过期，请重新上传".into());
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
    let tmp = unique_tmp(dir, "payload.bin");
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
/// 已确认分片，客户端只传缺片。取消/失败/过期过的
/// 会话重建即恢复 Active 并刷新过期（分片不丢）。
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
    let id = transfer_id(&user.id, &req.purpose, "", "", &manifest.whole_sha256);
    let dir = transfer_dir(&st, &id).ok_or_else(not_found)?;
    let existing = load_meta(&dir);
    sweep_expired_transfers_except(&st, &id);
    if existing.is_none() {
        ensure_quota(&st, &user.id, manifest.total).map_err(bad)?;
    }
    let now = qimu_core::auth::now_ms();
    let mut meta = match existing {
        Some(existing) => {
            if existing.owner != user.id
                || existing.manifest != manifest
                || !existing.source_kind.is_empty()
            {
                return Err(bad("传输会话清单不一致"));
            }
            existing
        }
        None => TransferMeta {
            owner: user.id.clone(),
            purpose: req.purpose.clone(),
            manifest,
            status: TransferStatus::Active,
            created_ms: now,
            expires_ms: now + TRANSFER_TTL_MS,
            source_kind: String::new(),
            source_id: String::new(),
        },
    };
    if meta.status != TransferStatus::Complete {
        meta.status = TransferStatus::Active;
    }
    meta.expires_ms = now + TRANSFER_TTL_MS;
    if meta.created_ms <= 0 {
        meta.created_ms = now;
    }
    save_meta(&dir, &meta).map_err(bad)?;
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}

/// 源复检：下载会话的源现在是否仍允许这个 owner
/// 领取。镜像各领取入口的闸（claim_share_snapshot /
/// claim_link_share(+update) / presentation fetch）。
/// 上传会话（无源）只认 owner 本人。
/// Err = 复检本身失败：拒绝但不清会话；
/// Ok(false) = 源已关闭：清会话。
fn source_still_valid(
    st: &St,
    headers: &HeaderMap,
    user: &Option<UserRec>,
    meta: &TransferMeta,
) -> Result<bool, String> {
    if meta.source_kind.is_empty() {
        return Ok(user
            .as_ref()
            .map(|u| u.id == meta.owner)
            .unwrap_or(false));
    }
    let store = st.store.lock().unwrap();
    match meta.source_kind.as_str() {
        "share" => {
            let Some(user) = user else {
                return Ok(false);
            };
            if user.disabled {
                return Ok(false);
            }
            let Some(share) = store
                .list_shares()?
                .into_iter()
                .find(|s| s["id"] == meta.source_id.as_str())
            else {
                return Ok(false);
            };
            if share_expired(&share) {
                return Ok(false);
            }
            if share["from_user"] == user.id.as_str() || user.role == "super" {
                return Ok(true);
            }
            if store
                .dismissed_share_ids(&user.id)?
                .contains(&meta.source_id)
            {
                return Ok(false);
            }
            let recipient = store
                .share_recipients(&share)?
                .iter()
                .any(|uid| uid == &user.id);
            if !recipient {
                return Ok(false);
            }
            if !store.share_password_gate_ok(&share, user)? {
                return Ok(false);
            }
            share_item_still_valid(&store, user, &share)
        }
        "link_share" => {
            let Some(user) = user else {
                return Ok(false);
            };
            if user.disabled {
                return Ok(false);
            }
            let Some(share) = store.get_link_share(&meta.source_id)? else {
                return Ok(false);
            };
            let expires_ms = share["expires_ms"].as_i64().unwrap_or(0);
            if expires_ms > 0 && expires_ms <= qimu_core::auth::now_ms() {
                return Ok(false);
            }
            let device_id = device_id_of(&store, headers);
            Ok(store
                .link_claim_delivered(&meta.source_id, &user.id, &device_id)?
                .is_some())
        }
        "showroom" => {
            let Some(item) = store.get_showroom_any(&meta.source_id)? else {
                return Ok(false);
            };
            if item.canon_index_id.is_none() {
                return Ok(false);
            }
            match user {
                // Guests never receive transfer bundles
                // (ruling 2026-12-20: read-only browsing, no
                // source download).
                None => Ok(false),
                Some(u) => {
                    if u.disabled {
                        return Ok(false);
                    }
                    store.showroom_item_access(u, &item)
                }
            }
        }
        _ => Ok(false),
    }
}

/// 下载侧的读闸：实名读自己的会话；游客一律拒绝
/// （2026-12-20 裁定：只读浏览，不下载源文件）。
/// 再过过期闸与源复检。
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
        None => false,
    };
    if !allowed {
        return Err(not_found());
    }
    if meta_expired(&meta, qimu_core::auth::now_ms()) {
        return Err(not_found());
    }
    match source_still_valid(st, headers, &user, &meta) {
        Ok(true) => Ok((dir, meta)),
        Ok(false) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(not_found())
        }
        Err(_) => Err(not_found()),
    }
}

/// 上传侧的写闸：实名 owner + 未过期。
fn transfer_for_write(
    st: &St,
    headers: &HeaderMap,
    id: &str,
) -> Result<(UserRec, std::path::PathBuf, TransferMeta), (StatusCode, Json<Value>)> {
    let user = auth(st, headers)?;
    let dir = transfer_dir(st, id).ok_or_else(not_found)?;
    let meta = load_meta(&dir).ok_or_else(not_found)?;
    if meta.owner != user.id || meta_expired(&meta, qimu_core::auth::now_ms()) {
        return Err(not_found());
    }
    Ok((user, dir, meta))
}

/// GET /v1/transfers/:id — 会话状态与已确认集合。
pub(crate) async fn get_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let (dir, meta) = transfer_for_read(&st, &headers, &id)?;
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}

/// PUT /v1/transfers/:id/chunks/:seq — 上传一片。
pub(crate) async fn put_transfer_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u32)>,
    body: axum::body::Bytes,
) -> Api<Value> {
    let (_user, dir, meta) = transfer_for_write(&st, &headers, &id)?;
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

/// GET /v1/transfers/:id/chunks/:seq — 下载一片。
/// 发片前过过期+源复检，且逐片验哈希：同长坏片
/// 不下发，删掉该片让重新领取的物化自愈补片。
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
    let path = dir.join("chunks").join(seq.to_string());
    let bytes = std::fs::read(&path).map_err(|_| not_found())?;
    if meta.manifest.verify_chunk(seq, &bytes).is_err() {
        let _ = std::fs::remove_file(&path);
        return Err(not_found());
    }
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

/// POST /v1/transfers/:id/complete — 组装并整包校验。
pub(crate) async fn complete_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let (_user, dir, mut meta) = transfer_for_write(&st, &headers, &id)?;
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

/// POST /v1/transfers/:id/cancel — 标记取消；分片保留。
pub(crate) async fn cancel_transfer(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let (_user, dir, mut meta) = transfer_for_write(&st, &headers, &id)?;
    if meta.status != TransferStatus::Complete {
        meta.status = TransferStatus::Cancelled;
        save_meta(&dir, &meta).map_err(bad)?;
    }
    let confirmed = confirmed_set(&dir, &meta.manifest);
    Ok(Json(descriptor(&id, &meta, &confirmed)))
}
