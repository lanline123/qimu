//! 本地迁移域：mig_* 打包/分片计划/中继 worker、落地交换与回滚。

use super::*;


/// Extract the server's business error string from a ureq
/// status-error response body (the relay's byte calls share the
/// JSON error shape with the rest of the API).
pub(super) fn mig_http_error(r: ureq::Response) -> String {
    let text = r.into_string().unwrap_or_default();
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or(text)
}

/// Byte-body chunk PUT for the migration relay (design §4.5 —
/// the one non-JSON call shape in the client). A dedicated agent
/// with a long read timeout: the server holds the PUT while the
/// rendezvous window is full (backpressure), bounded server-side
/// to a retryable 503.
pub(super) fn mig_put_chunk_call(
    url: &str,
    token: Option<&str>,
    path: &str,
    sha256: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(90))
        .build();
    let full = format!("{}{}", normalize_url(url), path);
    let mut req = agent.put(&full).set("x-chunk-sha256", sha256);
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    match req.send_bytes(bytes) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(_, r)) => Err(mig_http_error(r)),
        Err(e) => Err(format!("请求失败: {e}")),
    }
}

/// Byte-body chunk GET for the migration relay: Ok(Some((bytes,
/// sha256-header))) when a chunk arrived, Ok(None) when the
/// server's long-poll window elapsed with no chunk (204 — the
/// caller simply polls again).
pub(super) fn mig_get_chunk_call(
    url: &str,
    token: Option<&str>,
    path: &str,
) -> Result<Option<(Vec<u8>, String)>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(40))
        .build();
    let full = format!("{}{}", normalize_url(url), path);
    let mut req = agent.get(&full);
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(r) => {
            if r.status() == 204 {
                return Ok(None);
            }
            let sha = r.header("x-chunk-sha256").unwrap_or("").to_string();
            let mut buf = Vec::new();
            use std::io::Read;
            r.into_reader()
                .read_to_end(&mut buf)
                .map_err(|e| format!("读取分片失败: {e}"))?;
            Ok(Some((buf, sha)))
        }
        Err(ureq::Error::Status(_, r)) => Err(mig_http_error(r)),
        Err(e) => Err(format!("请求失败: {e}")),
    }
}

/// Migration chunk size (design §4.5: 4 MiB of raw bytes).
pub(super) const MIG_CHUNK_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn mig_chunks_of(size: u64) -> u64 {
    size.div_ceil(MIG_CHUNK_BYTES as u64)
}

pub(super) fn mig_fmt_bytes(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1} KB", n as f64 / 1_000.0)
    } else {
        format!("{n} B")
    }
}

/// Worker → UI events for one migration run (enterprise phase 2).
pub(super) enum MigEvent {
    Phase(String),
    LinkReady { link: String, expires_ms: i64 },
    ManifestReady { manifest: Value },
    Progress { done: u64, total: u64 },
    Done { note: String },
    Landed {
        backup: String,
        blobs: usize,
        bytes: u64,
        skipped: usize,
    },
    Failed(String),
    Cancelled,
}

/// UI → worker commands: the receive decision (design §6) and
/// cancellation.
#[derive(PartialEq)]
pub(super) enum MigCmd {
    Proceed,
    Cancel,
}

/// One planned chunk of the relay stream. Both sides derive the
/// identical plan from (manifest, want): blobs in want order,
/// 4 MiB slices in blob order, one global sequence (design §4.5).
pub(super) struct MigChunkPlan {
    pub(super) seq: u64,
    pub(super) hash: String,
    pub(super) offset: u64,
    pub(super) len: usize,
    pub(super) db: bool,
}

pub(super) fn mig_stream_plan(manifest: &Value, want: &[String]) -> Vec<MigChunkPlan> {
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut plan = Vec::new();
    let mut seq = 0u64;
    for hash in want {
        let Some(b) = blobs.iter().find(|b| s(b, "hash") == *hash) else {
            continue;
        };
        let size = b.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let db = b.get("db").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut offset = 0u64;
        while offset < size {
            let len = (size - offset).min(MIG_CHUNK_BYTES as u64) as usize;
            plan.push(MigChunkPlan {
                seq,
                hash: hash.clone(),
                offset,
                len,
                db,
            });
            seq += 1;
            offset += len as u64;
        }
    }
    plan
}

pub(super) fn mig_blob_size(manifest: &Value, hash: &str) -> u64 {
    manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .and_then(|blobs| {
            blobs
                .iter()
                .find(|b| s(b, "hash") == hash)
                .and_then(|b| b.get("size").and_then(|v| v.as_u64()))
        })
        .unwrap_or(0)
}

/// The migration link (design §4.2): the host is the address the
/// source is connected to — the receiver must be connected to
/// the same server, which the receive side checks before use.
pub(super) fn mig_link(server: &str, session_id: &str, secret: &str) -> String {
    let host = normalize_url(server);
    let host = host
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    format!("qimu-migration://{host}/m/{session_id}#{secret}")
}

pub(super) fn mig_server_host(server: &str) -> String {
    let host = normalize_url(server);
    host.trim_start_matches("http://")
        .trim_start_matches("https://")
        .to_string()
}

/// Parse a migration link into (host, session_id, secret).
pub(super) fn mig_parse_link(text: &str) -> Option<(String, String, String)> {
    let rest = text.trim().strip_prefix("qimu-migration://")?;
    let (host_path, secret) = rest.split_once('#')?;
    let (host, path) = host_path.split_once('/')?;
    let session_id = path.strip_prefix("m/")?;
    if host.is_empty() || session_id.is_empty() || secret.len() < 32 {
        return None;
    }
    Some((
        host.to_string(),
        session_id.to_string(),
        secret.to_string(),
    ))
}

/// Package the local library for migration (design §5): a
/// consistent snapshot via the library's own backup machinery,
/// scaffold sessions stripped from the snapshot, then the
/// manifest — blob #0 is the database snapshot, the rest are the
/// file store's content-addressed blobs; the settings payload
/// rides inline. Returns (manifest, package dir); the caller
/// owns the package dir and deletes it when the run ends.
pub(super) fn mig_build_package(
    local: &local_store::LocalStore,
) -> Result<(Value, std::path::PathBuf), String> {
    let pkg = qimu_home().join(format!("migration-pkg-{}", std::process::id()));
    if pkg.exists() {
        let _ = std::fs::remove_dir_all(&pkg);
    }
    std::fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    local.backup_to(&pkg)?;
    // The snapshot's session rows are the source machine's
    // scaffold — meaningless on the receiver (design §5 #1).
    {
        let conn = rusqlite::Connection::open(pkg.join("qimu.db")).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM sessions", [])
            .map_err(|e| e.to_string())?;
    }
    let mut blobs = Vec::new();
    let mut total: u64 = 0;
    let db_path = pkg.join("qimu.db");
    let db_size = std::fs::metadata(&db_path).map_err(|e| e.to_string())?.len();
    let db_hash = qimu_core::store::sha256_file_hex(&db_path)?;
    blobs.push(json!({
        "hash": db_hash,
        "size": db_size,
        "chunks": mig_chunks_of(db_size),
        "db": true,
    }));
    total += db_size;
    let mut hashes: Vec<String> = Vec::new();
    fn mig_collect_bins(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    mig_collect_bins(&p, out);
                } else if p.extension().map(|e| e == "bin").unwrap_or(false) {
                    out.push(p);
                }
            }
        }
    }
    let mut bin_paths = Vec::new();
    mig_collect_bins(&pkg.join("files"), &mut bin_paths);
    for p in bin_paths {
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            if stem.len() == 64 && stem.chars().all(|c| c.is_ascii_hexdigit()) {
                hashes.push(stem.to_string());
            }
        }
    }
    hashes.sort();
    hashes.dedup();
    for hash in hashes {
        let size = std::fs::metadata(local_file_in_pkg(&pkg, &hash))
            .map(|m| m.len())
            .unwrap_or(0);
        blobs.push(json!({
            "hash": hash,
            "size": size,
            "chunks": mig_chunks_of(size),
        }));
        total += size;
    }
    // Settings payload (design §5 #3/#4): preferences travel,
    // minus the source's active-server pick (the receiver keeps
    // its own connection); cache_dir is filtered on the receiving
    // side, the only place "the path does not exist here" can be
    // judged. The connection book travels with tokens stripped —
    // live credentials never clone across machines (D4).
    let mut settings = client_settings();
    if let Some(obj) = settings.as_object_mut() {
        obj.remove("active_server");
    }
    let servers: Vec<Value> = load_conns()
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "url": c.url,
                "username": c.username,
                "anon": c.anon,
            })
        })
        .collect();
    let manifest = json!({
        "format": 1,
        "client_version": env!("CARGO_PKG_VERSION"),
        "created_ms": qimu_core::auth::now_ms(),
        "settings": {
            "client_settings": settings,
            "servers": servers,
        },
        "blobs": blobs,
        "total_bytes": total,
    });
    Ok((manifest, pkg))
}

/// A blob's file inside a migration package dir (the backup
/// machinery preserves the file store's layout).
pub(super) fn local_file_in_pkg(pkg: &std::path::Path, hash: &str) -> std::path::PathBuf {
    let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
    pkg.join("files").join(sub).join(format!("{hash}.bin"))
}

pub(super) fn mig_read_range(
    path: &std::path::Path,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Is this relay error a hard stop (gate closed, session over,
/// identity refused) rather than a transient transport flap?
pub(super) fn mig_hard_error(e: &str) -> bool {
    e.contains("未开启本地迁移")
        || e.contains("没有权限")
        || e.contains("不存在")
        || e.contains("不在传输状态")
        || e.contains("已过期")
        || e.contains("会话无效")
}

/// The source-side migration worker (design §4): package →
/// create session → present the link → wait for the (same
/// account) receiver → post the manifest → stream the wanted
/// blobs chunk by chunk through the rendezvous window → done
/// when the server's ack counter covers the want total.
#[allow(clippy::too_many_arguments)]
pub(super) fn mig_source_worker(
    server: String,
    token: Option<String>,
    local: std::sync::Arc<local_store::LocalStore>,
    tx: std::sync::mpsc::Sender<MigEvent>,
    cmd_rx: std::sync::mpsc::Receiver<MigCmd>,
    wake: Option<egui::Context>,
) {
    let send = |ev: MigEvent| {
        let _ = tx.send(ev);
        if let Some(w) = &wake {
            w.request_repaint();
        }
    };
    send(MigEvent::Phase("正在打包本地库…".into()));
    let (manifest, pkg) = match mig_build_package(&local) {
        Ok(v) => v,
        Err(e) => {
            send(MigEvent::Failed(format!("打包本地库失败：{e}")));
            return;
        }
    };
    let cleanup = |pkg: &std::path::Path| {
        let _ = std::fs::remove_dir_all(pkg);
    };
    let created = raw_call(
        &server,
        token.as_deref(),
        "POST",
        "/v1/migration/sessions",
        None,
        false,
    );
    let (session_id, secret, expires_ms) = match created {
        Ok(v) => (
            s(&v, "session_id"),
            s(&v, "secret"),
            v.get("expires_ms").and_then(|x| x.as_i64()).unwrap_or(0),
        ),
        Err(e) => {
            cleanup(&pkg);
            send(MigEvent::Failed(e));
            return;
        }
    };
    let base = format!("/v1/migration/sessions/{session_id}");
    send(MigEvent::LinkReady {
        link: mig_link(&server, &session_id, &secret),
        expires_ms,
    });
    let mut last_beat = std::time::Instant::now();
    let mut manifest_sent = false;
    let mut plan: Vec<MigChunkPlan> = Vec::new();
    let mut plan_idx = 0usize;
    let mut want_total: u64 = 0;
    'run: loop {
        if cmd_rx.try_recv() == Ok(MigCmd::Cancel) {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/finish"),
                Some(json!({ "outcome": "cancelled" })),
                false,
            );
            cleanup(&pkg);
            send(MigEvent::Cancelled);
            return;
        }
        if last_beat.elapsed() >= std::time::Duration::from_secs(15) {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/heartbeat"),
                None,
                false,
            );
            last_beat = std::time::Instant::now();
        }
        let st = match raw_call(&server, token.as_deref(), "GET", &base, None, false) {
            Ok(v) => v,
            Err(e) => {
                if mig_hard_error(&e) {
                    cleanup(&pkg);
                    send(MigEvent::Failed(e));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
                continue 'run;
            }
        };
        match s(&st, "state").as_str() {
            "done" => {
                cleanup(&pkg);
                send(MigEvent::Done {
                    note: "对方已全部接收并落地，迁移完成。".into(),
                });
                return;
            }
            "cancelled" => {
                cleanup(&pkg);
                send(MigEvent::Failed("对方已取消接收".into()));
                return;
            }
            "failed" | "expired" => {
                cleanup(&pkg);
                send(MigEvent::Failed(
                    "会话已结束（过期或失败），请重新发起".into(),
                ));
                return;
            }
            "connected" | "transferring" => {
                if !manifest_sent {
                    match raw_call(
                        &server,
                        token.as_deref(),
                        "POST",
                        &format!("{base}/manifest"),
                        Some(json!({ "manifest": manifest })),
                        false,
                    ) {
                        Ok(_) => {
                            manifest_sent = true;
                            send(MigEvent::Phase(
                                "对方已连接，等待对方确认接收…".into(),
                            ));
                        }
                        Err(e) => {
                            if mig_hard_error(&e) {
                                cleanup(&pkg);
                                send(MigEvent::Failed(e));
                                return;
                            }
                        }
                    }
                }
                let want: Vec<String> = st
                    .get("want")
                    .and_then(|w| w.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                if !want.is_empty() && plan.is_empty() {
                    want_total = st
                        .get("want_total_bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    plan = mig_stream_plan(&manifest, &want);
                    send(MigEvent::Phase("正在传输…".into()));
                }
                while plan_idx < plan.len() {
                    if cmd_rx.try_recv() == Ok(MigCmd::Cancel) {
                        let _ = raw_call(
                            &server,
                            token.as_deref(),
                            "POST",
                            &format!("{base}/finish"),
                            Some(json!({ "outcome": "cancelled" })),
                            false,
                        );
                        cleanup(&pkg);
                        send(MigEvent::Cancelled);
                        return;
                    }
                    let cp = &plan[plan_idx];
                    let path = if cp.db {
                        pkg.join("qimu.db")
                    } else {
                        local_file_in_pkg(&pkg, &cp.hash)
                    };
                    let bytes = match mig_read_range(&path, cp.offset, cp.len) {
                        Ok(b) => b,
                        Err(e) => {
                            cleanup(&pkg);
                            send(MigEvent::Failed(format!("读取迁移包失败：{e}")));
                            return;
                        }
                    };
                    let sha = qimu_core::store::sha256_hex(&bytes);
                    match mig_put_chunk_call(
                        &server,
                        token.as_deref(),
                        &format!("{base}/chunks/{}", cp.seq),
                        &sha,
                        &bytes,
                    ) {
                        Ok(()) => {
                            plan_idx += 1;
                        }
                        Err(e) if e.contains("窗口忙") => {
                            std::thread::sleep(std::time::Duration::from_millis(800));
                            continue;
                        }
                        Err(e) => {
                            cleanup(&pkg);
                            send(MigEvent::Failed(e));
                            return;
                        }
                    }
                }
                if !plan.is_empty() && plan_idx >= plan.len() {
                    let acked = st.get("acked_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                    send(MigEvent::Progress {
                        done: acked,
                        total: want_total,
                    });
                    if acked >= want_total {
                        cleanup(&pkg);
                        send(MigEvent::Done {
                            note: format!(
                                "已全部送达（{}），等待对方落地确认。",
                                mig_fmt_bytes(want_total)
                            ),
                        });
                        return;
                    }
                }
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
    }
}

/// The target-side migration worker (design §4/§6): connect with
/// the link secret → wait for the manifest → hold for the UI's
/// receive decision → back the current library up (the one and
/// only overwrite path; failure aborts untouched) → want-diff →
/// stream chunks into staging, verifying every chunk and blob →
/// stage the database + settings for the next start's swap →
/// finish.
#[allow(clippy::too_many_arguments)]
pub(super) fn mig_target_worker(
    server: String,
    token: Option<String>,
    local: std::sync::Arc<local_store::LocalStore>,
    session_id: String,
    secret: String,
    tx: std::sync::mpsc::Sender<MigEvent>,
    cmd_rx: std::sync::mpsc::Receiver<MigCmd>,
    wake: Option<egui::Context>,
) {
    let send = |ev: MigEvent| {
        let _ = tx.send(ev);
        if let Some(w) = &wake {
            w.request_repaint();
        }
    };
    let base = format!("/v1/migration/sessions/{session_id}");
    match raw_call(
        &server,
        token.as_deref(),
        "POST",
        &format!("{base}/connect"),
        Some(json!({ "secret": secret })),
        false,
    ) {
        Ok(_) => {}
        Err(e) => {
            send(MigEvent::Failed(e));
            return;
        }
    }
    send(MigEvent::Phase("已连接源机，等待迁移清单…".into()));
    // Wait for the manifest (heartbeats keep this side "online").
    let mut last_beat = std::time::Instant::now();
    let manifest = loop {
        if cmd_rx.try_recv() == Ok(MigCmd::Cancel) {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/finish"),
                Some(json!({ "outcome": "cancelled" })),
                false,
            );
            send(MigEvent::Cancelled);
            return;
        }
        if last_beat.elapsed() >= std::time::Duration::from_secs(15) {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/heartbeat"),
                None,
                false,
            );
            last_beat = std::time::Instant::now();
        }
        match raw_call(&server, token.as_deref(), "GET", &base, None, false) {
            Ok(st) => {
                match s(&st, "state").as_str() {
                    "cancelled" | "failed" | "expired" => {
                        send(MigEvent::Failed("源机已结束该会话".into()));
                        return;
                    }
                    _ => {}
                }
                if let Some(m) = st.get("manifest") {
                    if !m.is_null() {
                        break m.clone();
                    }
                }
            }
            Err(e) => {
                if mig_hard_error(&e) {
                    send(MigEvent::Failed(e));
                    return;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1500));
    };
    send(MigEvent::ManifestReady {
        manifest: manifest.clone(),
    });
    // Hold for the receive decision (design §6): nothing has been
    // written anywhere yet.
    match cmd_rx.recv() {
        Ok(MigCmd::Proceed) => {}
        _ => {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/finish"),
                Some(json!({ "outcome": "cancelled" })),
                false,
            );
            send(MigEvent::Cancelled);
            return;
        }
    }
    // Back the current library up BEFORE the want even goes out
    // (design §6/D7: backup-then-overwrite is the only path; a
    // failed backup aborts with the library untouched).
    send(MigEvent::Phase("正在备份本机现有库…".into()));
    let ts = {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("{secs}")
    };
    let backup_dir = local
        .root
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| local.root.clone())
        .join("backups")
        .join(format!("migration-{ts}"));
    if let Err(e) = local.backup_to(&backup_dir) {
        let _ = raw_call(
            &server,
            token.as_deref(),
            "POST",
            &format!("{base}/finish"),
            Some(json!({ "outcome": "failed" })),
            false,
        );
        send(MigEvent::Failed(format!(
            "备份本机库失败，迁移已中止（现行库未受影响）：{e}"
        )));
        return;
    }
    // Want-diff (design §4.6): the database snapshot always
    // travels; file blobs this library already holds (same
    // content address) are skipped exactly.
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut want: Vec<String> = Vec::new();
    for b in &blobs {
        let hash = s(b, "hash");
        let is_db = b.get("db").and_then(|v| v.as_bool()).unwrap_or(false);
        if is_db || !local.file_path_for(&hash).exists() {
            want.push(hash);
        }
    }
    let skipped = blobs.len() - want.len();
    if let Err(e) = raw_call(
        &server,
        token.as_deref(),
        "POST",
        &format!("{base}/want"),
        Some(json!({ "hashes": want })),
        false,
    ) {
        send(MigEvent::Failed(e));
        return;
    }
    send(MigEvent::Phase("正在接收…".into()));
    // Stream into staging: chunks land in per-blob part files; a
    // completed blob is digest-verified, then the database goes
    // to the swap staging and file blobs rename straight into
    // the live file store (content-addressed — an unreferenced
    // blob is inert, so an aborted run harms nothing).
    let stage_root = local.root.join("migration-incoming");
    let stage_blobs = stage_root.join("blobs");
    if let Err(e) = std::fs::create_dir_all(&stage_blobs) {
        send(MigEvent::Failed(format!("创建迁移暂存目录失败：{e}")));
        return;
    }
    let plan = mig_stream_plan(&manifest, &want);
    let want_total: u64 = want.iter().map(|h| mig_blob_size(&manifest, h)).sum();
    let mut done_bytes: u64 = 0;
    let mut cur_hash = String::new();
    let mut cur_part: Option<std::path::PathBuf> = None;
    let mut cur_file: Option<std::fs::File> = None;
    for (idx, cp) in plan.iter().enumerate() {
        if cmd_rx.try_recv() == Ok(MigCmd::Cancel) {
            let _ = raw_call(
                &server,
                token.as_deref(),
                "POST",
                &format!("{base}/finish"),
                Some(json!({ "outcome": "cancelled" })),
                false,
            );
            send(MigEvent::Cancelled);
            return;
        }
        if cp.hash != cur_hash {
            cur_hash = cp.hash.clone();
            let part = stage_blobs.join(format!("{}.part", cp.hash));
            match std::fs::File::create(&part) {
                Ok(f) => {
                    cur_file = Some(f);
                    cur_part = Some(part);
                }
                Err(e) => {
                    send(MigEvent::Failed(format!("创建暂存文件失败：{e}")));
                    return;
                }
            }
        }
        // One chunk, with bounded retries on transport flaps; the
        // server's per-chunk digest is verified before the ack,
        // so a corrupted or misrouted chunk is never confirmed.
        let mut retries = 0u32;
        let bytes = loop {
            match mig_get_chunk_call(
                &server,
                token.as_deref(),
                &format!("{base}/chunks/{}", cp.seq),
            ) {
                Ok(Some((b, sha))) => {
                    if !sha.is_empty() && qimu_core::store::sha256_hex(&b) != sha {
                        retries += 1;
                        if retries > 5 {
                            send(MigEvent::Failed("分片校验反复失败，迁移中止".into()));
                            return;
                        }
                        continue;
                    }
                    break b;
                }
                Ok(None) => {
                    if cmd_rx.try_recv() == Ok(MigCmd::Cancel) {
                        let _ = raw_call(
                            &server,
                            token.as_deref(),
                            "POST",
                            &format!("{base}/finish"),
                            Some(json!({ "outcome": "cancelled" })),
                            false,
                        );
                        send(MigEvent::Cancelled);
                        return;
                    }
                    continue;
                }
                Err(e) => {
                    if mig_hard_error(&e) {
                        send(MigEvent::Failed(e));
                        return;
                    }
                    retries += 1;
                    if retries > 10 {
                        send(MigEvent::Failed(format!("分片接收反复失败：{e}")));
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                }
            }
        };
        {
            use std::io::Write;
            let f = cur_file.as_mut().expect("part file open");
            if let Err(e) = f.write_all(&bytes) {
                send(MigEvent::Failed(format!("写入暂存失败：{e}")));
                return;
            }
        }
        let _ = raw_call(
            &server,
            token.as_deref(),
            "POST",
            &format!("{base}/ack"),
            Some(json!({ "seq": cp.seq })),
            false,
        );
        done_bytes += bytes.len() as u64;
        send(MigEvent::Progress {
            done: done_bytes,
            total: want_total,
        });
        let blob_done = idx + 1 >= plan.len() || plan[idx + 1].hash != cp.hash;
        if blob_done {
            drop(cur_file.take());
            let part = cur_part.take().expect("part path");
            match qimu_core::store::sha256_file_hex(&part) {
                Ok(h) if h == cp.hash => {}
                Ok(_) => {
                    send(MigEvent::Failed(format!(
                        "内容 {} 校验失败，迁移中止（现行库未受影响）",
                        &cp.hash[..8.min(cp.hash.len())]
                    )));
                    return;
                }
                Err(e) => {
                    send(MigEvent::Failed(e));
                    return;
                }
            }
            if cp.db {
                let dest = stage_root.join("qimu.db");
                if let Err(e) = std::fs::rename(&part, &dest) {
                    send(MigEvent::Failed(format!("数据库快照就位失败：{e}")));
                    return;
                }
            } else {
                let fin = local.file_path_for(&cp.hash);
                if fin.exists() {
                    let _ = std::fs::remove_file(&part);
                } else {
                    if let Some(parent) = fin.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(e) = std::fs::rename(&part, &fin) {
                        send(MigEvent::Failed(format!("内容落库失败：{e}")));
                        return;
                    }
                }
            }
        }
    }
    // Stage the settings payload beside the database (design
    // §5/#3/#4): client settings minus a cache_dir that does not
    // exist on THIS machine; the connection book with tokens
    // already stripped by the source, written in load_conns'
    // shape with empty tokens.
    let settings = manifest.get("settings").cloned().unwrap_or(json!({}));
    let mut cs = settings
        .get("client_settings")
        .cloned()
        .unwrap_or(json!({}));
    if let Some(obj) = cs.as_object_mut() {
        let cache_dir_gone = obj
            .get("cache_dir")
            .and_then(|v| v.as_str())
            .map(|p| !std::path::Path::new(p).exists())
            .unwrap_or(false);
        if cache_dir_gone {
            obj.remove("cache_dir");
        }
    }
    let servers_out: Vec<Value> = settings
        .get("servers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    json!({
                        "name": c.get("name").cloned().unwrap_or(json!("")),
                        "url": c.get("url").cloned().unwrap_or(json!("")),
                        "username": c.get("username").cloned().unwrap_or(json!("")),
                        "token": Value::Null,
                        "anon": c.get("anon").cloned().unwrap_or(json!(false)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let staged = (|| -> Result<(), String> {
        std::fs::write(
            stage_root.join("client-settings.json"),
            serde_json::to_string_pretty(&cs).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            stage_root.join("servers.json"),
            serde_json::to_string_pretty(&Value::Array(servers_out)).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
        // READY goes last: the startup swap only trusts a
        // staging directory whose every piece has landed.
        std::fs::write(stage_root.join("READY"), b"ok").map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = staged {
        send(MigEvent::Failed(format!("迁移设置暂存失败：{e}")));
        return;
    }
    let _ = raw_call(
        &server,
        token.as_deref(),
        "POST",
        &format!("{base}/finish"),
        Some(json!({ "outcome": "done" })),
        false,
    );
    send(MigEvent::Landed {
        backup: backup_dir.to_string_lossy().into_owned(),
        blobs: want.len(),
        bytes: want_total,
        skipped,
    });
}

/// Sidecar path for a database file (`qimu.db` -> `qimu.db-wal`).
fn mig_sidecar(db: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{}{suffix}", db.display()))
}

/// Move a database file together with its WAL sidecars. The
/// library runs in WAL mode (load-bearing, see qimu-core
/// store): renaming only `qimu.db` leaves the old `-wal`/`-shm`
/// beside whatever database lands at that path next, and SQLite
/// would replay the previous database's WAL frames over it.
/// Refuses to overwrite an existing destination or sidecar, and
/// moves sidecars back if the database rename itself fails.
fn mig_rename_db(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    if dst.exists() {
        return Err(format!("目标已存在，未覆盖：{}", dst.display()));
    }
    for suffix in ["-wal", "-shm"] {
        let side_dst = mig_sidecar(dst, suffix);
        if side_dst.exists() {
            return Err(format!("目标日志文件已存在，未覆盖：{}", side_dst.display()));
        }
    }
    let mut moved: Vec<&str> = Vec::new();
    for suffix in ["-wal", "-shm"] {
        let side_src = mig_sidecar(src, suffix);
        if side_src.exists() {
            if let Err(e) = std::fs::rename(&side_src, mig_sidecar(dst, suffix)) {
                for done in moved.iter().copied() {
                    let _ = std::fs::rename(mig_sidecar(dst, done), mig_sidecar(src, done));
                }
                return Err(format!("无法移动数据库日志 {}：{e}", side_src.display()));
            }
            moved.push(suffix);
        }
    }
    if let Err(e) = std::fs::rename(src, dst) {
        for done in moved.iter().copied() {
            let _ = std::fs::rename(mig_sidecar(dst, done), mig_sidecar(src, done));
        }
        return Err(e.to_string());
    }
    Ok(())
}

fn mig_unique_suffix() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}-{ms}", std::process::id())
}

/// Apply a staged migration landing (design §6): a completed
/// receive leaves the new database + settings under
/// `<library>/migration-incoming/` with a READY marker; the swap
/// itself runs at startup, before the library opens, where no
/// store handle exists yet. The pre-migration database is kept
/// as `qimu.db.pre-migration` (with its WAL sidecars) and is
/// never auto-deleted: a later migration archives it under a
/// unique name first. A `migration-pending.marker` brackets the
/// swap; unambiguous crash states inside that window resume
/// here, ambiguous ones stop the open with every file retained.
pub(super) fn mig_apply_staged_swap() -> Result<bool, String> {
    mig_apply_staged_swap_in(&local_store::library_dir())
}

fn mig_apply_staged_swap_in(root: &std::path::Path) -> Result<bool, String> {
    let stage = root.join("migration-incoming");
    let db = root.join("qimu.db");
    let pre = root.join("qimu.db.pre-migration");
    let pending = root.join("migration-pending.marker");
    if pending.exists() {
        // Crash inside a previous swap. While the staged
        // database still exists the incoming library was never
        // opened, so the state is unambiguous and resumable;
        // once it is gone the swap may be mid-finish or
        // mid-rollback, and only a human should pick a side.
        if stage.join("READY").exists() && stage.join("qimu.db").is_file() {
            if db.exists() && !pre.exists() {
                // Crashed before the original moved: it is
                // intact, drop the marker and apply normally.
                std::fs::remove_file(&pending)
                    .map_err(|e| format!("无法清理迁移标记：{e}"))?;
            } else if !db.exists() {
                // Crashed between moving the original aside
                // (or on a fresh install): complete the swap;
                // the open + rollback path still guards it.
                mig_rename_db(&stage.join("qimu.db"), &db)
                    .map_err(|e| format!("恢复未完成迁移失败：{e}"))?;
                return Ok(true);
            } else {
                return Err(format!(
                    "上次迁移未完成且状态不明确，已停止自动打开。原库、迁入文件与标记都保留在 {}，请勿删除，先从备份恢复或联系支持。",
                    root.display()
                ));
            }
        } else {
            return Err(format!(
                "上次迁移未完成，已停止自动打开。库目录 {} 中的文件都已保留，请勿删除标记文件，先从原库（qimu.db.pre-migration）或 backups 备份恢复。",
                root.display()
            ));
        }
    }
    if !stage.join("READY").exists() || !stage.join("qimu.db").is_file() {
        if !db.exists() && pre.exists() {
            return Err(format!("现行库缺失，已阻止创建空库。请恢复 {}", pre.display()));
        }
        return Ok(false);
    }
    if pre.exists() {
        if !db.exists() { return Err(format!("请先恢复原库 {}", pre.display())); }
        let archived = root.join(format!("qimu.db.pre-migration-{}", mig_unique_suffix()));
        mig_rename_db(&pre, &archived).map_err(|e| format!("无法保留上次备份：{e}"))?;
    }
    let had_db = db.exists();
    std::fs::OpenOptions::new().write(true).create_new(true).open(&pending)
        .map_err(|e| format!("无法记录迁移状态：{e}"))?;
    if had_db {
        if let Err(e) = mig_rename_db(&db, &pre) {
            std::fs::remove_file(&pending).map_err(|err| format!("原库未动，无法清理迁移标记：{err}"))?;
            return Err(format!("原库被占用或无法移动：{e}"));
        }
    }
    if let Err(e) = mig_rename_db(&stage.join("qimu.db"), &db) {
        if had_db {
            mig_rename_db(&pre, &db).map_err(|r| format!("新库就位失败：{e}，原库还原失败：{r}。备份 {}", pre.display()))?;
        }
        std::fs::remove_file(&pending).map_err(|err| err.to_string())?;
        return Err(format!("新库就位失败：{e}。请检查磁盘后重试。"));
    }
    Ok(true)
}

// Apply profile files only after the incoming database has opened.
// Existing profile files are backed up beside the targets
// before any overwrite, so a half-applied finish is recoverable.
pub(super) fn mig_finish_swap() -> Result<(), String> {
    mig_finish_swap_in(&local_store::library_dir(), &qimu_home())
}

fn mig_finish_swap_in(root: &std::path::Path, home: &std::path::Path) -> Result<(), String> {
    let stage = root.join("migration-incoming");
    let mut errors = Vec::new();
    for name in ["client-settings.json", "servers.json"] {
        let src = stage.join(name);
        if !src.exists() { continue; }
        let target = home.join(name);
        let result = (|| -> Result<(), String> {
            let bytes = std::fs::read(&src).map_err(|e| e.to_string())?;
            if target.exists() {
                let current = std::fs::read(&target).map_err(|e| e.to_string())?;
                if current == bytes { return Ok(()); }
                // Beside the target, uniquely named: the stage
                // directory is removed on full success, the
                // original profile must survive it.
                let backup = home.join(format!("{name}.pre-migration-{}", mig_unique_suffix()));
                std::fs::write(&backup, &current).map_err(|e| e.to_string())?;
            }
            craft_atomic::atomic_write(&target, &bytes).map_err(|e| e.to_string())
        })();
        if let Err(e) = result { errors.push(format!("{name}：{e}")); }
    }
    if let Err(e) = std::fs::remove_file(root.join("migration-pending.marker")) {
        errors.push(format!("无法结束迁移标记：{e}"));
    }
    if !errors.is_empty() {
        return Err(format!("配置未全部写入，已保留 {}，原配置备份在配置目录：{}", stage.display(), errors.join("，")));
    }
    std::fs::remove_dir_all(&stage).map_err(|e| format!("暂存目录未清理：{e}"))
}

pub(super) fn mig_rollback_swap() -> Result<(), String> {
    mig_rollback_swap_in(&local_store::library_dir())
}

fn mig_rollback_swap_in(root: &std::path::Path) -> Result<(), String> {
    let db = root.join("qimu.db");
    let pre = root.join("qimu.db.pre-migration");
    if !pre.is_file() { return Err(format!("缺少迁移前数据库，请从 {} 的 backups 恢复", root.display())); }
    let failed = root.join(format!("qimu.db.migration-failed-{}", mig_unique_suffix()));
    mig_rename_db(&db, &failed).map_err(|e| format!("无法保留迁入库：{e}"))?;
    mig_rename_db(&pre, &db).map_err(|e| format!("还原失败：{e}，原库位于 {}", pre.display()))?;
    std::fs::remove_file(root.join("migration-pending.marker")).map_err(|e| e.to_string())
}

#[cfg(test)]
mod mig_swap_tests {
    use super::*;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("qimu-mig-swap-{tag}-{}", mig_unique_suffix()));
        std::fs::create_dir_all(dir.join("migration-incoming")).unwrap();
        dir
    }
    fn write(path: &std::path::Path, bytes: &str) {
        std::fs::write(path, bytes).unwrap();
    }
    fn read(path: &std::path::Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn swap_and_rollback_move_wal_sidecars_with_their_database() {
        let root = temp_root("wal");
        write(&root.join("qimu.db"), "original");
        write(&root.join("qimu.db-wal"), "original-wal");
        write(&root.join("qimu.db-shm"), "original-shm");
        write(&root.join("migration-incoming/qimu.db"), "incoming");
        write(&root.join("migration-incoming/READY"), "ok");
        assert!(mig_apply_staged_swap_in(&root).unwrap());
        assert_eq!(read(&root.join("qimu.db")), "incoming");
        assert!(!root.join("qimu.db-wal").exists(), "old WAL must not pair with incoming db");
        assert_eq!(read(&root.join("qimu.db.pre-migration")), "original");
        assert_eq!(read(&root.join("qimu.db.pre-migration-wal")), "original-wal");
        // Incoming open creates its own WAL, then fails.
        write(&root.join("qimu.db-wal"), "incoming-wal");
        mig_rollback_swap_in(&root).unwrap();
        assert_eq!(read(&root.join("qimu.db")), "original");
        assert_eq!(read(&root.join("qimu.db-wal")), "original-wal");
        assert_eq!(read(&root.join("qimu.db-shm")), "original-shm");
        assert!(!root.join("migration-pending.marker").exists());
        let failed_wal = std::fs::read_dir(&root).unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().contains("migration-failed")
                && e.file_name().to_string_lossy().ends_with("-wal"))
            .expect("failed incoming WAL retained");
        assert_eq!(read(&failed_wal.path()), "incoming-wal");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_db_refuses_existing_destination_sidecar() {
        let root = temp_root("refuse");
        write(&root.join("qimu.db"), "original");
        write(&root.join("qimu.db-wal"), "original-wal");
        write(&root.join("qimu.db.pre-migration-wal"), "stale");
        assert!(mig_rename_db(&root.join("qimu.db"), &root.join("qimu.db.pre-migration")).is_err());
        assert_eq!(read(&root.join("qimu.db")), "original");
        assert_eq!(read(&root.join("qimu.db-wal")), "original-wal");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pending_crash_before_swap_resumes_and_between_renames_completes() {
        let root = temp_root("resume");
        write(&root.join("qimu.db"), "original");
        write(&root.join("migration-incoming/qimu.db"), "incoming");
        write(&root.join("migration-incoming/READY"), "ok");
        write(&root.join("migration-pending.marker"), "");
        assert!(mig_apply_staged_swap_in(&root).unwrap());
        assert_eq!(read(&root.join("qimu.db")), "incoming");
        assert_eq!(read(&root.join("qimu.db.pre-migration")), "original");
        let _ = std::fs::remove_dir_all(&root);

        let root = temp_root("between");
        write(&root.join("qimu.db.pre-migration"), "original");
        write(&root.join("migration-incoming/qimu.db"), "incoming");
        write(&root.join("migration-incoming/READY"), "ok");
        write(&root.join("migration-pending.marker"), "");
        assert!(mig_apply_staged_swap_in(&root).unwrap());
        assert_eq!(read(&root.join("qimu.db")), "incoming");
        assert_eq!(read(&root.join("qimu.db.pre-migration")), "original");
        assert!(root.join("migration-pending.marker").exists(), "finish/rollback still owns the marker");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finish_backs_up_existing_profile_before_overwrite() {
        let root = temp_root("finish");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        write(&home.join("client-settings.json"), "old-settings");
        write(&root.join("migration-incoming/client-settings.json"), "new-settings");
        write(&root.join("migration-pending.marker"), "");
        // Stage removal would take the backup with it on full
        // success; force the servers step to fail so the stage
        // (and backup) is retained and inspectable.
        std::fs::create_dir_all(root.join("migration-incoming/servers.json")).unwrap();
        assert!(mig_finish_swap_in(&root, &home).is_err());
        assert_eq!(read(&home.join("client-settings.json")), "new-settings");
        let backup = std::fs::read_dir(&home).unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().starts_with("client-settings.json.pre-migration-"))
            .expect("original profile backup retained beside target");
        assert_eq!(read(&backup.path()), "old-settings");
        let _ = std::fs::remove_dir_all(&root);
    }
}
impl App {
    /// Start a migration as the source (enterprise phase 2): the
    /// worker packages the local library, creates the relay
    /// session and presents the link; progress lands in
    /// SettingsState via mig_poll.
    pub(super) fn mig_start_source(&mut self) {
        // Zero-access gate (Q2 audit 2026-12-19): the
        // relay lives on the organization server and the
        // panel itself says both ends log in with the same
        // account — without a named session this start
        // would knock unauthenticated and poll the relay.
        if !self.named_session_active() {
            self.say("迁移需要先登录组织服务器（源机与接收端登录同一账号）");
            return;
        }
        let Some(local) = self.local.clone() else {
            self.say("本地库未打开，无法发起迁移");
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        self.mig_rx = Some(rx);
        self.mig_cmd_tx = Some(cmd_tx);
        self.settings.mig_running = true;
        self.settings.mig_is_source = true;
        self.settings.mig_phase = "正在打包本地库…".into();
        self.settings.mig_note.clear();
        self.settings.mig_link_out.clear();
        self.settings.mig_progress = None;
        self.settings.mig_offer = None;
        let server = self.server.clone();
        let token = self.token.clone();
        let wake = self.egui_ctx.clone();
        std::thread::spawn(move || {
            mig_source_worker(server, token, local, tx, cmd_rx, wake)
        });
    }

    /// Start a migration as the target: parse the pasted link,
    /// refuse a link minted by a different server than the one
    /// this client is connected to (design §4.2), then let the
    /// worker connect.
    pub(super) fn mig_start_target(&mut self) {
        if !self.named_session_active() {
            self.say("迁移需要先登录组织服务器（源机与接收端登录同一账号）");
            return;
        }
        let Some(local) = self.local.clone() else {
            self.say("本地库未打开，无法接收迁移");
            return;
        };
        let Some((host, session_id, secret)) = mig_parse_link(&self.settings.mig_link_in)
        else {
            self.say("链接格式不正确，请粘贴完整的迁移链接");
            return;
        };
        let mine = mig_server_host(&self.server);
        if host != mine {
            self.say(format!(
                "该链接属于服务器 {host}，与当前连接的服务器（{mine}）不一致"
            ));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        self.mig_rx = Some(rx);
        self.mig_cmd_tx = Some(cmd_tx);
        self.settings.mig_running = true;
        self.settings.mig_is_source = false;
        self.settings.mig_phase = "正在连接源机…".into();
        self.settings.mig_note.clear();
        self.settings.mig_progress = None;
        self.settings.mig_offer = None;
        let server = self.server.clone();
        let token = self.token.clone();
        let wake = self.egui_ctx.clone();
        std::thread::spawn(move || {
            mig_target_worker(server, token, local, session_id, secret, tx, cmd_rx, wake)
        });
    }

    pub(super) fn mig_cancel(&mut self) {
        if let Some(tx) = &self.mig_cmd_tx {
            let _ = tx.send(MigCmd::Cancel);
        }
        self.settings.mig_offer = None;
    }

    /// The receive decision from the panel (design §6): proceed
    /// (the worker backs the current library up first, then
    /// receives) or cancel the session outright.
    pub(super) fn mig_decide(&mut self, proceed: bool) {
        if let Some(tx) = &self.mig_cmd_tx {
            let _ = tx.send(if proceed {
                MigCmd::Proceed
            } else {
                MigCmd::Cancel
            });
        }
        self.settings.mig_offer = None;
        if proceed {
            self.settings.mig_phase = "正在备份本机库并开始接收…".into();
        }
    }

    /// Clear a finished run's panel state (the panel's 关闭/重置）.
    pub(super) fn mig_reset(&mut self) {
        self.settings.mig_running = false;
        self.settings.mig_note.clear();
        self.settings.mig_phase.clear();
        self.settings.mig_link_out.clear();
        self.settings.mig_progress = None;
        self.settings.mig_offer = None;
        self.settings.mig_backup_path.clear();
        self.mig_rx = None;
        self.mig_cmd_tx = None;
    }

    /// Drain migration worker events into the panel state.
    pub(super) fn mig_poll(&mut self) {
        if self.mig_rx.is_none() {
            return;
        }
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.mig_rx {
            loop {
                match rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for ev in events {
            match ev {
                MigEvent::Phase(text) => self.settings.mig_phase = text,
                MigEvent::LinkReady { link, expires_ms } => {
                    self.settings.mig_link_out = link;
                    self.settings.mig_link_expires_ms = expires_ms;
                    self.settings.mig_phase =
                        "链接已生成，把它抄到另一台电脑上输入（30 分钟内有效、只能用一次）…"
                            .into();
                }
                MigEvent::ManifestReady { manifest } => {
                    let counts = self.local.as_ref().map(|l| l.counts());
                    self.settings.mig_offer_local = counts;
                    // An empty local library receives directly —
                    // there is nothing to overwrite (design §6).
                    let empty = counts.map(|(u, f, i)| u + f + i == 0).unwrap_or(false);
                    if empty {
                        if let Some(tx) = &self.mig_cmd_tx {
                            let _ = tx.send(MigCmd::Proceed);
                        }
                        self.settings.mig_phase = "本机库为空，直接接收…".into();
                    } else {
                        self.settings.mig_offer = Some(manifest);
                        self.settings.mig_phase = "收到迁移清单，请确认是否接收".into();
                    }
                }
                MigEvent::Progress { done, total } => {
                    self.settings.mig_progress = Some((done, total));
                }
                MigEvent::Done { note } => {
                    self.settings.mig_running = false;
                    self.settings.mig_note = note;
                    self.settings.mig_phase.clear();
                }
                MigEvent::Landed {
                    backup,
                    blobs,
                    bytes,
                    skipped,
                } => {
                    self.settings.mig_running = false;
                    self.settings.mig_backup_path = backup.clone();
                    self.settings.mig_note = format!(
                        "已接收 {blobs} 项内容（{}），跳过本机已有的 {skipped} 项；迁入前的本机库已完整备份到 {backup}。请重启启幕，重启时自动完成落地。",
                        mig_fmt_bytes(bytes)
                    );
                    self.settings.mig_phase.clear();
                }
                MigEvent::Failed(msg) => {
                    self.settings.mig_running = false;
                    self.settings.mig_note = format!("迁移失败：{msg}");
                    self.settings.mig_phase.clear();
                }
                MigEvent::Cancelled => {
                    self.settings.mig_running = false;
                    self.settings.mig_note = "迁移已取消".into();
                    self.settings.mig_phase.clear();
                }
            }
        }
        if disconnected {
            self.mig_rx = None;
            self.mig_cmd_tx = None;
            if self.settings.mig_running {
                self.settings.mig_running = false;
                self.settings.mig_note = "迁移进程意外结束，请重试".into();
                self.settings.mig_phase.clear();
            }
        }
    }

}
