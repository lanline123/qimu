//! 大文件分片传输服务（旧尾 T5，2026-12-19）：分享上传/
//! 领取、组织下发共用同一通路。引擎语义在
//! qimu_core::transfer（分片计划/逐片校验/已确认续传/
//! 有界并发/重试），本文件只做 HTTP 收发、本地续传状态
//! 落盘与进度/取消注册表——进度与取消接现有 toast 提示
//! 体系（main.rs 的 toast 座读这里的注册表画进度条与
//! 取消钮），不另起一套提示面。
//!
//! 调用方都在 worker 线程（produce 的 spawn_blocking）：
//! 本服务是同步阻塞的，绝不在 UI 线程调用。未登录不建
//! 会话、不发请求——调用方本就只在实名/宾客会话下走到
//! 这里，服务器侧建会话/上传另有 auth 闸。

use super::*;
use qimu_core::transfer::{
    run_chunks, verify_file_whole, write_chunk_at, ResumeState, TransferControl,
    TransferError, TransferManifest, TransferStatus, MAX_CONCURRENCY,
};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// 进行中的一次传输：toast 座读它画进度、取消钮翻它的旗。
pub(super) struct ActiveTransfer {
    pub(super) label: String,
    pub(super) done_bytes: AtomicU64,
    pub(super) total_bytes: u64,
    pub(super) control: Arc<TransferControl>,
}

static ACTIVE: Mutex<Option<Arc<ActiveTransfer>>> = Mutex::new(None);

pub(super) fn active_transfer() -> Option<Arc<ActiveTransfer>> {
    ACTIVE.lock().unwrap().clone()
}

fn register_active(label: &str, total: u64, control: Arc<TransferControl>) -> Arc<ActiveTransfer> {
    let active = Arc::new(ActiveTransfer {
        label: label.to_string(),
        done_bytes: AtomicU64::new(0),
        total_bytes: total,
        control,
    });
    *ACTIVE.lock().unwrap() = Some(active.clone());
    active
}

fn clear_active(active: &Arc<ActiveTransfer>) {
    let mut slot = ACTIVE.lock().unwrap();
    if slot.as_ref().is_some_and(|a| Arc::ptr_eq(a, active)) {
        *slot = None;
    }
}

fn byte_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(120))
        .build()
}

fn transport_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(_, r) => mig_http_error(r),
        _ => tr("服务器不可达，请检查网络连接后重试").to_string(),
    }
}

fn put_chunk(
    server: &str,
    token: Option<&str>,
    transfer_id: &str,
    seq: u32,
    sha256: &str,
    bytes: &[u8],
) -> Result<(), TransferError> {
    let full = format!(
        "{}/v1/transfers/{transfer_id}/chunks/{seq}",
        normalize_url(server)
    );
    let mut req = byte_agent()
        .put(&full)
        .set("x-chunk-sha256", sha256)
        .set(API_HEADER, &CLIENT_API_VERSION.to_string());
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    req.send_bytes(bytes).map(|_| ()).map_err(|e| match e {
        // 422 = 服务器判该片校验失败：只重传该片。
        ureq::Error::Status(422, _) => TransferError::HashMismatch { seq },
        other => TransferError::Chunk {
            seq,
            message: transport_error(other),
        },
    })
}

fn get_chunk(
    server: &str,
    token: Option<&str>,
    transfer_id: &str,
    seq: u32,
    expect_len: u64,
) -> Result<Vec<u8>, TransferError> {
    let full = format!(
        "{}/v1/transfers/{transfer_id}/chunks/{seq}",
        normalize_url(server)
    );
    let mut req = byte_agent()
        .get(&full)
        .set(API_HEADER, &CLIENT_API_VERSION.to_string());
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    let resp = req.call().map_err(|e| TransferError::Chunk {
        seq,
        message: transport_error(e),
    })?;
    let mut buf = Vec::new();
    use std::io::Read;
    resp.into_reader()
        // One byte past the manifest length is enough to
        // fail verification; never buffer an unbounded body.
        .take(expect_len + 1)
        .read_to_end(&mut buf)
        .map_err(|e| TransferError::Chunk {
            seq,
            message: format!("读取分片失败：{e}"),
        })?;
    Ok(buf)
}

fn parse_manifest(desc: &Value) -> Result<(String, TransferManifest, BTreeSet<u32>), String> {
    let transfer_id = desc
        .get("transfer_id")
        .and_then(|v| v.as_str())
        // The id names local .part/state files: only the
        // server's own 32-hex shape may stand, never a
        // path (T-group audit fix-forward).
        .filter(|s| {
            s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .ok_or("服务器未返回传输会话")?
        .to_string();
    let manifest: TransferManifest = serde_json::from_value(json!({
        "total": desc.get("total").cloned().unwrap_or(Value::Null),
        "chunk_size": desc.get("chunk_size").cloned().unwrap_or(Value::Null),
        "chunk_sha256": desc.get("chunk_sha256").cloned().unwrap_or(Value::Null),
        "whole_sha256": desc.get("whole_sha256").cloned().unwrap_or(Value::Null),
    }))
    .map_err(|_| "传输清单解析失败".to_string())?;
    manifest.validate().map_err(|e| e.to_string())?;
    let confirmed = desc
        .get("confirmed")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_u64().map(|n| n as u32))
                .collect()
        })
        .unwrap_or_default();
    Ok((transfer_id, manifest, confirmed))
}

/// 分片上传一份载荷，返回 transfer_id。建会话即对账：
/// 服务器已确认的分片不重传（离线/取消后重来只补缺片）。
pub(super) fn upload_payload(
    server: &str,
    token: Option<&str>,
    purpose: &str,
    label: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let manifest = TransferManifest::for_bytes(bytes);
    let desc = raw_call(
        server,
        token,
        "POST",
        "/v1/transfers",
        Some(json!({
            "purpose": purpose,
            "total": manifest.total,
            "chunk_size": manifest.chunk_size,
            "chunk_sha256": manifest.chunk_sha256,
            "whole_sha256": manifest.whole_sha256,
        })),
        false,
    )?;
    let (transfer_id, server_manifest, confirmed) = parse_manifest(&desc)?;
    if server_manifest != manifest {
        return Err("传输清单与服务器不一致".into());
    }
    let control = Arc::new(TransferControl::new());
    let active = register_active(label, manifest.total, control.clone());
    active
        .done_bytes
        .store(manifest.confirmed_bytes(&confirmed), Ordering::SeqCst);
    let result = run_chunks(
        &manifest,
        &confirmed,
        &control,
        MAX_CONCURRENCY,
        |seq| {
            let (offset, len) = manifest.chunk_range(seq).unwrap();
            put_chunk(
                server,
                token,
                &transfer_id,
                seq,
                &manifest.chunk_sha256[seq as usize],
                &bytes[offset as usize..(offset + len) as usize],
            )
        },
        |_seq, progress| {
            active
                .done_bytes
                .store(progress.confirmed_bytes, Ordering::SeqCst);
        },
    );
    clear_active(&active);
    match result {
        Ok(_) => {
            let done = raw_call(
                server,
                token,
                "POST",
                &format!("/v1/transfers/{transfer_id}/complete"),
                Some(json!({})),
                false,
            )?;
            if done.get("complete").and_then(|v| v.as_bool()) == Some(true) {
                Ok(transfer_id)
            } else {
                Err("传输未完成，请重试续传".into())
            }
        }
        Err(TransferError::Cancelled) => {
            // 取消只标记状态，已确认分片保留待续传。
            let _ = raw_call(
                server,
                token,
                "POST",
                &format!("/v1/transfers/{transfer_id}/cancel"),
                Some(json!({})),
                true,
            );
            Err(TransferError::Cancelled.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// 分片下载一份载荷（描述符来自领取/下发响应）。本地
/// .part + 状态 JSON 落在 cache/transfers/：中断、离线、
/// 分享者下线后重来，只补未确认分片；逐片校验后才落位，
/// 坏片只重取该片；整包校验过才交付字节。
pub(super) fn download_payload(
    server: &str,
    token: Option<&str>,
    label: &str,
    desc: &Value,
) -> Result<Vec<u8>, String> {
    let (transfer_id, manifest, _server_confirmed) = parse_manifest(desc)?;
    let dir = cache_dir().join("transfers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建传输缓存目录失败：{e}"))?;
    let part_path = dir.join(format!("{transfer_id}.part"));
    let state_path = dir.join(format!("{transfer_id}.json"));

    let mut state = ResumeState::load(&state_path)
        .filter(|s| s.manifest == manifest)
        .unwrap_or_else(|| ResumeState::new(manifest.clone(), label));
    let part_ok = std::fs::metadata(&part_path)
        .map(|md| md.len() == manifest.total)
        .unwrap_or(false);
    if !part_ok {
        // 状态在、临时文件不在或长度对不上清单（截断/
        // 异清单残留）：已确认进度作废，从头来——否则
        // 整包校验必败且续传永远补不回（T组审计修复）。
        state.confirmed.clear();
        let file = std::fs::File::create(&part_path)
            .map_err(|e| format!("建传输临时文件失败：{e}"))?;
        file.set_len(manifest.total)
            .map_err(|e| format!("预分配传输临时文件失败：{e}"))?;
    }
    state.status = TransferStatus::Active;
    state.label = label.to_string();
    let _ = state.save(&state_path);
    let already = state.confirmed.clone();
    let state = Mutex::new(state);

    let control = Arc::new(TransferControl::new());
    let active = register_active(label, manifest.total, control.clone());
    active
        .done_bytes
        .store(manifest.confirmed_bytes(&already), Ordering::SeqCst);
    let result = run_chunks(
        &manifest,
        &already,
        &control,
        MAX_CONCURRENCY,
        |seq| {
            let expect_len = manifest.chunk_len(seq).unwrap_or(0);
            let bytes = get_chunk(server, token, &transfer_id, seq, expect_len)?;
            // 校验不过绝不落位：引擎只重取该片。
            manifest.verify_chunk(seq, &bytes)?;
            let (offset, _) = manifest.chunk_range(seq).unwrap();
            write_chunk_at(&part_path, offset, &bytes)
        },
        |seq, progress| {
            active
                .done_bytes
                .store(progress.confirmed_bytes, Ordering::SeqCst);
            let mut st = state.lock().unwrap();
            st.confirmed.insert(seq);
            let _ = st.save(&state_path);
        },
    );
    clear_active(&active);
    match result {
        Ok(_) => {
            verify_file_whole(&part_path, &manifest).map_err(|e| e.to_string())?;
            let bytes =
                std::fs::read(&part_path).map_err(|e| format!("读传输结果失败：{e}"))?;
            let mut st = state.lock().unwrap();
            st.status = TransferStatus::Complete;
            let _ = st.save(&state_path);
            Ok(bytes)
        }
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.status = if matches!(e, TransferError::Cancelled) {
                TransferStatus::Cancelled
            } else {
                TransferStatus::Failed
            };
            let _ = st.save(&state_path);
            Err(e.to_string())
        }
    }
}

/// 载荷是否值得走分片通路（大于一片）。
pub(super) fn should_transfer(bytes_len: usize) -> bool {
    bytes_len as u64 > qimu_core::transfer::TRANSFER_THRESHOLD
}
