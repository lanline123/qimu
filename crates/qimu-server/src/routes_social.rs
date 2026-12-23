use super::*;

/// 大文件分片通路（旧尾 T5）：客户端声明要分片且载荷
/// 大于一片时，响应只带 transfer 描述符（客户端逐片
/// 下载、断点续传）；否则保持既有 data_base64 整包形状，
/// 旧客户端/小包互通不变。物化失败回退整包并记日志，
/// 不让分片通路的故障变成领取失败。会话绑源
/// (source_kind, source_id)：下载前按源现行状态复检，
/// 分享撤回/下架后描述符失效（T5 安全修复）。
pub(crate) fn transfer_or_b64(
    st: &St,
    owner: &str,
    purpose: &str,
    source_kind: &str,
    source_id: &str,
    bytes: &[u8],
    want_transfer: bool,
) -> (Value, String) {
    if want_transfer
        && bytes.len() as u64 > qimu_core::transfer::TRANSFER_THRESHOLD
    {
        match materialize_transfer(st, owner, purpose, source_kind, source_id, bytes) {
            Ok(desc) => return (desc, String::new()),
            Err(e) => {
                eprintln!("[qimu-server] transfer materialize failed: {e}");
            }
        }
    }
    (Value::Null, b64e(bytes))
}

// ---------------- submissions (local-first P3, design §6.3) ----------------
// The real-byte submission chain, replacing reference-style
// showroom submission for content that lives in a submitter's
// local library: the client uploads the content package itself
// (manifest + fragment bytes), the package waits in the isolated
// staging zone (submissions table + `<data root>/staging/<id>/` —
// never the landed store's tables or its CAS), and only a super's
// approval runs the landing transaction that rebuilds it as
// organization content with a live showroom entry. The
// reference-style POST /v1/showroom above stays for one cycle for
// content that already lives on this server (design §8.3); the
// approval face distinguishes the two sources.

#[derive(Deserialize)]
pub(crate) struct SubmissionReq {
    title: String,
    intro: Option<String>,
    /// The submitter's note riding with the package.
    note: Option<String>,
    /// A rejected submission of the caller's that this one
    /// replaces (resubmission link).
    supersedes: Option<String>,
    /// The submitter-side local index id (provenance for the
    /// submitter's own client; never resolved server-side).
    source_index_id: Option<String>,
    /// The source server/library the package's modules came
    /// from (line B3 source mapping; restored by T-group
    /// audit fix-forward — the T5 stale-base overlay had
    /// dropped the field and hardcoded it empty, so every
    /// submission lost its source identity); absent/empty
    /// = the submitter's own local library.
    source_server: Option<String>,
    /// Showroom folder to file the landed item under.
    folder_id: Option<String>,
    /// The folder NAME the content lived under on the
    /// submitter's side (relay-model filing, user ruling
    /// 2026-12-04): when no folder id is pointed at, the
    /// name rides on the submission record and the landing
    /// resolves it against this server's folder trees;
    /// unmatched names land in 「未分类」.
    folder_name: Option<String>,
    /// Publication scope (§7.8), carried to the landing item.
    scope: Option<String>,
    /// Legacy upload intent (line B3b), abolished by the
    /// 2026-12-20 upload model: a local modification upload
    /// is always "submit a new version of the module"
    /// through the standing submission/review chain (every
    /// submitter is reviewed, super admins included), so
    /// the four old intents
    /// (`new_enterprise_module` / `update_existing_module` /
    /// `independent_copy` / `reference_standard_module`)
    /// no longer discriminate anything. The field stays on
    /// the wire for old clients and is received but
    /// IGNORED — any spelling (or none) maps to the one
    /// submit-new-version behaviour and is never a reason
    /// to refuse the package.
    #[serde(default, rename = "upload_intent")]
    _upload_intent: Option<String>,
    /// Legacy target of an update/reference intent (line
    /// B3b), likewise received but ignored under the
    /// 2026-12-20 model: which enterprise module a package
    /// version joins is decided by the source mapping at
    /// landing (same source → same module, new version in
    /// its chain), never by a client-named target, and a
    /// missing/empty target refuses nothing.
    #[serde(default, rename = "target_module_id")]
    _target_module_id: Option<String>,
    /// Publish strategy tier chosen at submit time (line
    /// B2): `latest` （始终最新， the default) / `reviewed`
    /// （跟随审核版） / `frozen` （完全冻结）. Absent reads as the
    /// default tier, so pre-B2 clients publish exactly as
    /// before; an unknown spelling is refused by name.
    publish_strategy: Option<String>,
    manifest: CanonSubmissionManifest,
    /// Page package bytes by SHA-256 content hash, base64 —
    /// the manifest's pages name the hashes they need.
    files: HashMap<String, String>,
}

/// F5 quotas: the staging zone is bounded per submitter, so one
/// account cannot fill the server's disk with pending packages.
/// The package cap sits well under the global 512 MiB body limit
/// (base64 inflates bytes by ~4/3 on the wire). Staged bytes of
/// decided submissions are removed at decision time (review
/// handler), so the byte quota only ever counts pending work.
pub(crate) const MAX_PENDING_SUBMISSIONS_PER_USER: usize = 20;
pub(crate) const MAX_STAGED_BYTES_PER_USER: u64 = 1 << 30; // 1 GiB
pub(crate) const MAX_SUBMISSION_PACKAGE_BYTES: u64 = 256 << 20; // 256 MiB

/// Decoded size of a base64 string (exact for well-formed input;
/// malformed input fails later at decode time in the staging
/// loop, so an approximation there is harmless for quota math).
pub(crate) fn b64_decoded_len(s: &str) -> u64 {
    let n = s.len() as u64;
    let pad = if s.ends_with("==") {
        2
    } else if s.ends_with('=') {
        1
    } else {
        0
    };
    (n / 4 * 3).saturating_sub(pad)
}

/// Parse a stored submission manifest (format 2, canonical).
/// A format-1 package still sitting in staging is refused by
/// name — staged legacy packages are not migrated and not
/// read compatibly (line SR3-a manifest refactor; see the
/// manifest type's format-history note): the caller surfaces
/// the explicit re-submit reason, never a bare parse error
/// or a silent skip.
fn parse_stored_manifest(
    manifest_json: &str,
) -> Result<CanonSubmissionManifest, (StatusCode, Json<Value>)> {
    let format = serde_json::from_str::<Value>(manifest_json)
        .ok()
        .and_then(|v| {
            v.get("format")
                .and_then(|f| f.as_u64())
        });
    match format {
        Some(1) => Err(bad(
            "提交包为旧格式（format 1），当前版本已不受理，请提交人用当前客户端重新提交",
        )),
        Some(2) => serde_json::from_str(manifest_json)
            .map_err(|e| bad(format!("提交包清单无法解析：{e}"))),
        _ => Err(bad("提交包格式版本不受支持")),
    }
}

pub(crate) async fn create_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SubmissionReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let manifest = &req.manifest;
    if manifest.format == 1 {
        return Err(bad(
            "提交包为旧格式（format 1），当前版本已不受理，请用当前客户端重新提交",
        ));
    }
    if manifest.format != 2 {
        return Err(bad("提交包格式版本不受支持"));
    }
    // No upload-intent validation (2026-12-20 upload
    // model): the four intents are abolished and every
    // upload is the one submit-new-version flow, so a
    // legacy client's `upload_intent` / `target_module_id`
    // (any spelling, target present or missing) is
    // accepted and ignored above — never refused here.
    if manifest.commit.entries.is_empty() {
        return Err(bad("提交包没有任何条目"));
    }
    // The file set must cover exactly the page packages the
    // manifest's versions name — no missing pages, no
    // undeclared bytes.
    let mut want: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for v in &manifest.versions {
        for g in &v.groups {
            for pg in &g.pages {
                want.insert(pg.content_hash.as_str());
            }
        }
    }
    for h in req.files.keys() {
        if !want.contains(h.as_str()) {
            return Err(bad("提交包包含清单外文件"));
        }
    }
    for h in &want {
        if !req.files.contains_key(*h) {
            return Err(bad("提交包缺少片段文件"));
        }
    }
    let store = st.store.lock().unwrap();
    // Per-user pending quota (audit M8): staged packages occupy
    // real disk until reviewed; one account may hold at most 20
    // awaiting review at a time.
    let pending = store
        .list_submissions_by_submitter(&user.id)
        .map_err(bad)?
        .into_iter()
        .filter(|s| review_is_pending(&s.state))
        .count();
    if pending >= 20 {
        return Err(bad("待审核的提交已达上限（20），请等审核完成后再提交"));
    }
    if let Some(prev_id) = &req.supersedes {
        let prev = store
            .get_submission(prev_id)
            .map_err(bad)?
            .ok_or_else(|| bad("重提指向的原提交不存在"))?;
        if prev.submitter_id != user.id {
            return Err(bad("重提必须指向自己的提交"));
        }
        if prev.state != "rejected" && prev.state != "expired" {
            return Err(bad("只有被驳回或已过期的提交可以被重提取代"));
        }
    }
    // F9: at most one pending package per (submitter, source
    // index). Two pendings for the same source fork the review
    // state — whichever approval lands second silently replaces
    // the first one's formal version. A resubmission that
    // supersedes a REJECTED row is unaffected (that row is not
    // pending); replacing a pending package goes through
    // withdraw (DELETE) first, deliberately, so a failed
    // replacement can never take the standing package down
    // with it.
    if let Some(src) = req.source_index_id.as_deref().filter(|s| !s.is_empty()) {
        let clash = store
            .list_submissions_by_submitter(&user.id)
            .map_err(bad)?
            .into_iter()
            .any(|s| {
                review_is_pending(&s.state)
                    && s.source_index_id.as_deref() == Some(src)
            });
        if clash {
            return Err(bad(
                "该索引已有一份待审提交，请先撤回或等待审批完成",
            ));
        }
    }
    // F5 quota (see the constants above): package size first
    // (cheap), then the caller's pending count / staged bytes.
    let package_bytes: u64 = req.files.values().map(|b| b64_decoded_len(b)).sum();
    if package_bytes > MAX_SUBMISSION_PACKAGE_BYTES {
        return Err(bad(format!(
            "提交包过大（{} MiB，上限 {} MiB）",
            package_bytes >> 20,
            MAX_SUBMISSION_PACKAGE_BYTES >> 20
        )));
    }
    let (pending_count, staged_bytes) =
        store.pending_submission_usage(&user.id).map_err(bad)?;
    if pending_count >= MAX_PENDING_SUBMISSIONS_PER_USER {
        return Err(bad(format!(
            "待审提交已达上限（{MAX_PENDING_SUBMISSIONS_PER_USER} 份），请先撤回或等待审批"
        )));
    }
    if staged_bytes + package_bytes > MAX_STAGED_BYTES_PER_USER {
        return Err(bad(format!(
            "待审提交暂存总量已达上限（{} GiB），请先撤回部分待审提交",
            MAX_STAGED_BYTES_PER_USER >> 30
        )));
    }
    let id = qimu_core::auth::new_id("sub");
    let page_count: i64 = manifest
        .versions
        .iter()
        .map(|v| {
            v.groups
                .iter()
                .map(|g| g.pages.len() as i64)
                .sum::<i64>()
        })
        .sum();
    // The publish dialog's two choices travel with the package: the
    // approved landing then files the item where the submitter aimed
    // and publishes it to the audience they picked, instead of
    // defaulting both at approval time.
    let folder_id = match req.folder_id.as_deref() {
        Some(f) if !f.is_empty() => {
            if !store.showroom_folder_ok(f).map_err(bad)? {
                return Err(bad("目标文件夹不存在（须为演示厅目录）".to_string()));
            }
            Some(f.to_string())
        }
        _ => None,
    };
    let folder_name = req
        .folder_name
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let scope = store
        .validate_showroom_scope(
            req.scope
                .as_deref()
                .unwrap_or(qimu_core::store::SCOPE_ORG_PUBLIC),
            &user.id,
        )
        .map_err(bad)?;
    // Two-gate chain (relay-model DESIGN §2.3): the scope
    // and the submitter decide which gate the package
    // enters at — the department gate, or straight to the
    // admin queue when no department gate applies.
    let initial_state = store
        .review_initial_state(&scope, &user)
        .map_err(bad)?;
    let rec = SubmissionRec {
        id: id.clone(),
        title: req.title.clone(),
        intro: req.intro.clone().unwrap_or_default(),
        submitter_id: user.id.clone(),
        submitter_name: user.display_name.clone(),
        state: initial_state.clone(),
        note: req.note.clone().unwrap_or_default(),
        review_note: String::new(),
        reviewed_by: String::new(),
        reviewed_ms: 0,
        created_ms: qimu_core::auth::now_ms(),
        supersedes: req.supersedes.clone(),
        source_index_id: req.source_index_id.clone(),
        landed_index_id: None,
        landed_showroom_id: None,
        entry_count: manifest.commit.entries.len() as i64,
        page_count,
        land_error: String::new(),
        folder_id,
        folder_name,
        scope,
        source_server: req
            .source_server
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string(),
        publish_strategy: qimu_core::module_model::PublishStrategy::parse(
            if matches!(user.role.as_str(),"super"|"dept_admin") {
                req.publish_strategy.as_deref().unwrap_or("reviewed")
            }else{"reviewed"},
        )
        .map_err(bad)?
        .as_str()
        .to_string(),
    };
    let manifest_json =
        serde_json::to_string(manifest).map_err(|e| bad(e.to_string()))?;
    // Stage the bytes first (hash-verified inside core); the row
    // insert is the commit point — a failure before it leaves no
    // submission behind, and the error path removes the staging
    // directory again.
    let staged = (|| -> Result<(), (StatusCode, Json<Value>)> {
        for (hash, b64) in &req.files {
            let bytes = b64d(b64)?;
            store.stage_submission_file(&id, hash, &bytes).map_err(bad)?;
        }
        store.insert_submission(&rec, &manifest_json).map_err(bad)?;
        Ok(())
    })();
    if let Err(e) = staged {
        store.clear_submission_staging(&id);
        return Err(e);
    }
    // Message center: the gate the package entered at names
    // its reviewer set — the submitter's department heads
    // for the department gate, every super admin for the
    // admin gate. Best-effort — the submission itself
    // already committed.
    if initial_state == "pending_dept" {
        store.notify_dept_reviewers(
            &user.id,
            "pending_review",
            "新的投稿待部门审核",
            &format!(
                "{} 提交了《{}》，等待本部门审核。",
                user.display_name, req.title
            ),
            "submission",
            &id,
        );
    } else {
        store.notify_supers(
            "pending_review",
            "新的投稿待审批",
            &format!("{} 提交了《{}》，等待审批。", user.display_name, req.title),
            "submission",
            &id,
        );
    }
    Ok(Json(json!(rec)))
}

/// Message center pull face (full version, 2026-11-25): the
/// caller's own notification rows, newest first. `since` is an
/// incremental created_ms cursor; clients merge by id into
/// their local mirror, so overlaps are harmless. There is
/// deliberately NO delete face here: deletion is a local-copy
/// right (ruling C2) and the server row stays as the record.
/// Guests never reach this handler — `auth` requires a named
/// identity, and guests hold no user id to notify.
pub(crate) async fn list_notifications(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let since: i64 = q
        .get("since")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let store = st.store.lock().unwrap();
    let items = store.list_notifications(&user.id, since).map_err(bad)?;
    Ok(Json(json!({ "items": items })))
}

/// Instant push channel (tail D, 2026-12-15): the
/// wake every notification-producing seat rings so a
/// parked long-poll returns at once instead of riding
/// the client's message-pull beat. A process-wide
/// Notify, not AppState state: producers sit in core
/// fan-outs and route handlers alike, and a missed
/// ring is harmless — the wait handler also re-checks
/// the store on a short tick, so the worst case is
/// that tick, never the old sweep cadence.
pub(crate) static NOTIFY_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(crate) fn wake_notifications() {
    NOTIFY_WAKE.notify_waiters();
}

/// GET /v1/notifications/wait?since_seq=N&wait_ms=M —
/// the long-poll face of the instant channel. Holds
/// the request (default 25 s, capped 30 s) until a
/// notification row stands after the client's seq
/// cursor, then answers with those rows; an empty
/// answer means the window closed quietly and the
/// client re-arms at once. Auth is the pull face's
/// own named identity; guests never reach here.
pub(crate) async fn wait_notifications(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let since_seq: i64 = q
        .get("since_seq")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let wait_ms: u64 = q
        .get("wait_ms")
        .and_then(|v| v.parse().ok())
        .unwrap_or(25_000)
        .min(30_000);
    let deadline =
        tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        // Register the wake BEFORE the store check, so
        // a notification landing between check and park
        // still rings this waiter.
        let notified = NOTIFY_WAKE.notified();
        tokio::pin!(notified);
        let _ = notified.as_mut().enable();
        {
            let store = st.store.lock().unwrap();
            let items = store
                .list_notifications_after_seq(&user.id, since_seq)
                .map_err(bad)?;
            if !items.is_empty() {
                return Ok(Json(json!({ "items": items })));
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(Json(json!({ "items": [] })));
        }
        let tick = std::time::Duration::from_millis(500)
            .min(deadline.saturating_duration_since(now));
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(tick) => {}
        }
    }
}

/// Follow-latest sweep (tail D): the detection half
/// of instant share push. Source edits land through
/// dozens of doors, so no single mutation seat can
/// ring the bell; instead this task re-asks every
/// live share / link share whether its source
/// fingerprint moved (the standing lazy-refresh
/// seats, run proactively), and a real change fans
/// the share_update notification out and rings the
/// instant channel — recipients see the update
/// within one sweep tick plus the wake, with no
/// manual refresh and no read seat needing to touch
/// the share first. Five seconds: fingerprint reads
/// are entry/version facts, cheap next to the deck
/// assembly only a real change pays for.
///
/// Lock discipline (opt A5): the sweep used to take
/// the one global store lock once per tick and hold
/// it across the whole scan — both list reads, every
/// fingerprint, and, on a change, the deck assembly,
/// blob write and notification fan-out — so every
/// handler queued behind the full sweep. Now:
/// - an idle database costs one brief lock per tick:
///   `Store::change_stamp` (this connection's row
///   changes + SQLite data_version for other
///   connections) gates the scan, because every fact
///   a fingerprint hashes lives in the database, so
///   an unmoved stamp means no fingerprint moved.
///   A forced full sweep every
///   `FOLLOW_FALLBACK_TICKS` ticks bounds the damage
///   if that reasoning ever misses a writer;
/// - the work list is snapshotted under short locks
///   and filtered (expired / legacy kinds whose
///   fingerprint is empty by construction) outside
///   the lock;
/// - detection runs in time-boxed batches, dropping
///   the lock and yielding between them, with one
///   fingerprint computation per distinct source no
///   matter how many shares / links follow it;
/// - only rows detection found changed pay the
///   refresh seats, each under its own lock
///   acquisition, so one deck assembly never queues
///   behind another (a single assembly is still
///   indivisible — it reads the store throughout);
/// - the whole sweep runs on a blocking thread, so
///   assembly never parks a tokio worker.
/// The stamp remembered is the one read BEFORE the
/// sweep: a write landing mid-sweep (or the sweep's
/// own snapshot / notification writes) moves the
/// stamp past it, so the next tick re-scans instead
/// of trusting a scan that may have raced the edit.
const FOLLOW_TICK_SECS: u64 = 5;
/// Forced full sweep cadence when the stamp gate
/// keeps skipping: 12 ticks x 5 s = 60 s.
const FOLLOW_FALLBACK_TICKS: u32 = 12;
/// Detection batch bounds: at most this many rows,
/// and stop the batch once it has held the lock
/// this long (one row always runs, so a single slow
/// fingerprint cannot stall the sweep).
const FOLLOW_BATCH_MAX_ROWS: usize = 16;
const FOLLOW_BATCH_MAX_MS: u64 = 20;
/// Lock-free pause between batches / applies, long
/// enough for queued handlers to take the lock.
const FOLLOW_YIELD_MS: u64 = 2;

pub(crate) async fn share_follow_task(st: St) {
    let mut last_stamp: Option<(u64, i64)> = None;
    let mut ticks_since_sweep: u32 = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(FOLLOW_TICK_SECS)).await;
        ticks_since_sweep += 1;
        let force = ticks_since_sweep >= FOLLOW_FALLBACK_TICKS;
        let st2 = st.clone();
        match tokio::task::spawn_blocking(move || {
            share_follow_sweep(&st2, last_stamp, force)
        })
        .await
        {
            Ok((stamp, ran, changed)) => {
                last_stamp = stamp;
                if ran {
                    ticks_since_sweep = 0;
                }
                if changed {
                    wake_notifications();
                }
            }
            Err(e) => {
                eprintln!("[qimu-server] share follow sweep failed: {e}");
            }
        }
    }
}

/// One follow-latest work row, snapshotted outside
/// the lock: a share row, or a link share's token
/// hash beside its row.
enum FollowWork {
    Share(Value),
    Link(String, Value),
}

/// Whether a source kind can carry a fingerprint at
/// all — the three arms of
/// `Store::share_source_fingerprint`; every other
/// (legacy) kind hashes to empty and its refresh
/// seat is a no-op, so detection skips it outright.
fn follow_source_kind(kind: &str) -> bool {
    matches!(kind, "showroom" | "module_index" | "product")
}

/// One sweep: returns (stamp to remember, whether a
/// scan actually ran, whether any package changed).
fn share_follow_sweep(
    st: &St,
    last_stamp: Option<(u64, i64)>,
    force: bool,
) -> (Option<(u64, i64)>, bool, bool) {
    // Snapshot phase: stamp + share rows under one
    // brief lock, link rows under a second, so the
    // two list reads never share one hold. A write
    // landing between them moves the stamp past the
    // remembered one and the next tick re-scans.
    let (stamp, shares) = {
        let store = st.store.lock().unwrap();
        let stamp = store.change_stamp();
        if !force && last_stamp == Some(stamp) {
            return (last_stamp, false, false);
        }
        (stamp, store.list_shares().unwrap_or_default())
    };
    std::thread::sleep(std::time::Duration::from_millis(FOLLOW_YIELD_MS));
    let links = {
        let store = st.store.lock().unwrap();
        store.list_link_shares().unwrap_or_default()
    };
    // Filter outside the lock: expired rows and
    // legacy / source-less rows can never refresh.
    let now = qimu_core::auth::now_ms();
    let mut work: Vec<FollowWork> = Vec::new();
    for share in shares {
        let id = share["id"].as_str().unwrap_or("");
        let kind = share["item_kind"].as_str().unwrap_or("");
        let item_id = share["item_id"].as_str().unwrap_or("");
        if !id.is_empty()
            && !item_id.is_empty()
            && follow_source_kind(kind)
            && !share_expired(&share)
        {
            work.push(FollowWork::Share(share));
        }
    }
    for (token_hash, row) in links {
        let kind = row["source_kind"].as_str().unwrap_or("");
        let source_id = row["source_id"].as_str().unwrap_or("");
        let expires_ms = row["expires_ms"].as_i64().unwrap_or(0);
        if !source_id.is_empty()
            && follow_source_kind(kind)
            && !(expires_ms > 0 && expires_ms <= now)
        {
            work.push(FollowWork::Link(token_hash, row));
        }
    }
    // Detection phase: fingerprint vs stored
    // fingerprint, batched, one computation per
    // distinct source across shares and links alike.
    // This mirrors the refresh seats' own prechecks;
    // they re-validate on apply, so a row that moves
    // between detection and apply is still safe.
    let mut fingerprints: HashMap<(String, String), String> = HashMap::new();
    let mut changed_shares: Vec<Value> = Vec::new();
    let mut changed_links: Vec<String> = Vec::new();
    let mut idx = 0usize;
    while idx < work.len() {
        let batch_start = std::time::Instant::now();
        {
            let store = st.store.lock().unwrap();
            let mut rows = 0usize;
            while idx < work.len() && rows < FOLLOW_BATCH_MAX_ROWS {
                match &work[idx] {
                    FollowWork::Share(share) => {
                        let kind = share["item_kind"].as_str().unwrap_or("");
                        let item_id = share["item_id"].as_str().unwrap_or("");
                        let fingerprint = fingerprints
                            .entry((kind.to_string(), item_id.to_string()))
                            .or_insert_with(|| {
                                store.share_source_fingerprint(kind, item_id)
                            })
                            .clone();
                        if !fingerprint.is_empty() {
                            let stored = store
                                .share_snapshot(share["id"].as_str().unwrap_or(""))
                                .ok()
                                .flatten()
                                .map(|(_, _, fp)| fp)
                                .unwrap_or_default();
                            if stored != fingerprint {
                                changed_shares.push(share.clone());
                            }
                        }
                    }
                    FollowWork::Link(token_hash, row) => {
                        let kind = row["source_kind"].as_str().unwrap_or("");
                        let source_id = row["source_id"].as_str().unwrap_or("");
                        let fingerprint = fingerprints
                            .entry((kind.to_string(), source_id.to_string()))
                            .or_insert_with(|| {
                                store.share_source_fingerprint(kind, source_id)
                            })
                            .clone();
                        if !fingerprint.is_empty()
                            && fingerprint
                                != row["source_fingerprint"].as_str().unwrap_or("")
                        {
                            changed_links.push(token_hash.clone());
                        }
                    }
                }
                idx += 1;
                rows += 1;
                if batch_start.elapsed()
                    >= std::time::Duration::from_millis(FOLLOW_BATCH_MAX_MS)
                {
                    break;
                }
            }
        }
        if idx < work.len() {
            std::thread::sleep(std::time::Duration::from_millis(FOLLOW_YIELD_MS));
        }
    }
    // Apply phase: the standing refresh seats, one
    // lock acquisition per changed row.
    let mut changed = false;
    let applies = changed_shares.len() + changed_links.len();
    let mut done = 0usize;
    for share in &changed_shares {
        {
            let store = st.store.lock().unwrap();
            if refresh_share_snapshot_changed(&store, share).1 {
                changed = true;
            }
        }
        done += 1;
        if done < applies {
            std::thread::sleep(std::time::Duration::from_millis(FOLLOW_YIELD_MS));
        }
    }
    for token_hash in &changed_links {
        {
            let store = st.store.lock().unwrap();
            if refresh_link_share(&store, token_hash).1 {
                changed = true;
            }
        }
        done += 1;
        if done < applies {
            std::thread::sleep(std::time::Duration::from_millis(FOLLOW_YIELD_MS));
        }
    }
    (Some(stamp), true, changed)
}

/// The publication state of a landed submission's showroom
/// row, for the submitter/reviewer faces (fix-forward
/// 310cc53b A-D2/C-D2). The showroom state vocabulary is
/// `pending_dept|pending_admin|live|rejected|down`, and an
/// administrator takedown writes `down` — so `down` is the
/// one state that reads `removed` （已下架）; `rejected` is
/// never a takedown and keeps its own value. A row hidden by
/// the trash overlay reads `trashed` and a row that no
/// longer exists reads `missing`: neither is dressed up as
/// a plain not-yet-published `offline`. `pending` covers
/// both review gates; `offline` remains only for a state
/// outside the closed vocabulary (defensive, unreachable
/// through `set_showroom_state`).
fn publication_state(
    store: &Store,
    landed_showroom_id: &str,
) -> Result<&'static str, (StatusCode, Json<Value>)> {
    match store.get_showroom(landed_showroom_id).map_err(bad)? {
        Some(entry) => Ok(match entry.state.as_str() {
            "live" => "live",
            "down" => "removed",
            "pending_dept" | "pending_admin" | "pending" => "pending",
            "rejected" => "rejected",
            _ => "offline",
        }),
        // `get_showroom` hides trashed rows; the unfiltered
        // read tells trash apart from a row that is gone.
        None => Ok(
            if store
                .get_showroom_any(landed_showroom_id)
                .map_err(bad)?
                .is_some()
            {
                "trashed"
            } else {
                "missing"
            },
        ),
    }
}

pub(crate) async fn list_submissions(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let mut items = if q.get("mine").map(|v| v == "1").unwrap_or(false) {
        store
            .list_submissions_by_submitter(&user.id)
            .map_err(bad)?
    } else {
        // The review queues (relay-model DESIGN §2.3): one
        // endpoint, two queues, split by the caller's role —
        // a super admin staffs the admin gate (pending_admin
        // rows), a department head their department gate
        // (pending_dept rows whose submitter sits in their
        // subtree). `state=pending` names "my queue" for
        // either role; `queue=dept|admin` names a queue
        // explicitly. A head's decided records (landed /
        // rejected) are the rows carrying their review
        // events — the single-slot stamp names only the
        // LAST decider, so it cannot express this set.
        let state = q.get("state").map(|s| s.as_str());
        let queue = q.get("queue").map(|s| s.as_str());
        match user.role.as_str() {
            "super" => {
                let want = if queue == Some("dept") {
                    Some("pending_dept")
                } else if queue == Some("admin") || state == Some("pending") {
                    Some("pending_admin")
                } else {
                    state
                };
                store.list_submissions(want).map_err(bad)?
            }
            "dept_admin" => {
                if matches!(state, Some("landed") | Some("rejected")) {
                    let decided = store
                        .decided_subject_ids(&user.id, "submission")
                        .map_err(bad)?;
                    store
                        .list_submissions(state)
                        .map_err(bad)?
                        .into_iter()
                        .filter(|s| decided.contains(&s.id))
                        .collect()
                } else if queue == Some("admin") {
                    Vec::new()
                } else {
                    store
                        .list_submissions(Some("pending_dept"))
                        .map_err(bad)?
                        .into_iter()
                        .filter(|s| {
                            store
                                .can_review_dept_gate(&user, &s.submitter_id)
                                .unwrap_or(false)
                        })
                        .collect()
                }
            }
            _ => return Err(forbidden()),
        }
    };
    // Wire presentation of the final reviewer (DESIGN
    // §2.4): chain-written rows store the reviewer's user
    // id in reviewed_by; clients keep seeing the display
    // name. Stock rows stamped with a display name resolve
    // to no id and pass through unchanged (both forms are
    // read, only new writes store ids).
    let names: HashMap<String, String> = store
        .list_users()
        .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
        .unwrap_or_default();
    for it in items.iter_mut() {
        if let Some(name) = names.get(&it.reviewed_by) {
            it.reviewed_by = name.clone();
        }
    }
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        let mut row = json!(item);
        if let Some(id) = item.landed_showroom_id.as_deref() {
            row["publication_state"] = json!(publication_state(&store, id)?);
        }
        rows.push(row);
    }
    Ok(Json(json!({ "items": rows })))
}

pub(crate) async fn review_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReviewReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let note = req.note.as_deref().unwrap_or("");
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // Two-gate chain (relay-model DESIGN §2.3): the row's
    // state names the gate it waits at, and the gate names
    // who may decide it — the department gate by a head
    // standing at or above the submitter's level (their
    // own level and below is their scope; identity model,
    // user ruling 2026-12-20), the admin gate by super
    // only. (A super may also act at the department
    // gate — the operational fallback for a gate with no
    // head staffed; the act is recorded under their own
    // identity in the trail.) Authorization lives here;
    // the landing transaction re-checks the gate itself, so
    // an org-tier package can never skip gate one.
    // The permit is asked BEFORE the state answers below:
    // a caller outside the gate — a peer-subtree head, a
    // member, a guest never reaches here — gets the same
    // 404 as a missing id, never an existence/state oracle
    // (expired vs already-decided vs forbidden).
    let at_dept_gate = sub.state == "pending_dept";
    let gate = if at_dept_gate { "dept" } else { "admin" };
    let allowed = if at_dept_gate {
        user.role == "super"
            || store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?
    } else if review_is_pending(&sub.state) {
        user.role == "super"
    } else {
        // Already decided / expired: only the super and
        // the submitter may learn that state from this
        // door; everyone else reads not-found.
        user.role == "super" || sub.submitter_id == user.id
    };
    if !allowed {
        return Err(not_found());
    }
    if sub.state == "expired" {
        return Err(bad(
            "该提交已过期（待审超过保留天数，暂存已清理），请让提交人重新提交",
        ));
    }
    if !review_is_pending(&sub.state) {
        return Err(bad("该提交已处理"));
    }
    let tier = scope_review_tier(&sub.scope);
    // Admin-owns-published (user ruling 2026-12-20): a
    // package refreshing an entry already published at an
    // org tier travels the admin gate too, even when its
    // own scope is dept-tier — the submitter cannot narrow
    // or re-content an admin-owned entry on a department
    // approval alone. The landing re-checks this itself.
    let refreshes_org_entry = store
        .submission_refreshes_org_entry(
            &sub.submitter_id,
            sub.source_index_id.as_deref(),
        )
        .map_err(bad)?;
    // The decision-moment version snapshot for the review
    // trail (DESIGN §2.4): the manifest's version set —
    // exactly what the reviewer saw.
    let manifest_json = store.submission_manifest(&id).map_err(bad)?;
    let manifest = parse_stored_manifest(&manifest_json)?;
    let versions_json = serde_json::to_string(
        &manifest
            .versions
            .iter()
            .map(|v| json!({ "id": v.id, "number": v.number }))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".to_string());
    let make_event = |decision: &str, note: &str| ReviewEvent {
        id: qimu_core::auth::new_id("rev"),
        subject_kind: "submission".to_string(),
        subject_id: id.clone(),
        gate: gate.to_string(),
        actor_id: user.id.clone(),
        actor_name: user.display_name.clone(),
        decision: decision.to_string(),
        note: note.to_string(),
        scope: sub.scope.clone(),
        versions_json: versions_json.clone(),
        at_ms: qimu_core::auth::now_ms(),
    };
    match req.state.as_str() {
        "live" => {
            if at_dept_gate && (tier == "org" || refreshes_org_entry) {
                // Gate one of two: pass the package on to
                // the admin gate. Nothing lands; the staged
                // bytes stay exactly where they are, and the
                // single-slot stamp stays untouched — gate
                // one is not the row's final decision.
                // State flip + trail row in one transaction
                // (A3): a failure between them used to advance
                // the gate with no audit record, unrecoverable
                // by retry.
                store
                    .advance_submission_dept_gate_with_event(
                        &id,
                        &make_event("approved", note),
                    )
                    .map_err(bad)?;
                store.notify_supers(
                    "pending_review",
                    "投稿已过部门审核，待管理员发布",
                    &format!(
                        "{} 提交的《{}》已通过部门审核，等待发布。",
                        sub.submitter_name, sub.title
                    ),
                    "submission",
                    &id,
                );
                return Ok(Json(json!({ "ok": true, "stage": "pending_admin" })));
            }
            // Landing + trail row in one transaction (A3):
            // the event is written inside the landing itself,
            // so published content can never end up without
            // its approval record.
            match store.land_submission_with_event(
                &id,
                &manifest,
                &user.id,
                &make_event("approved", note),
            ) {
                Ok((index_id, showroom_id)) => {
                    // F5: the package's bytes now live in the
                    // landed CAS and content tables; the staging
                    // copy is a pure duplicate — remove it.
                    // (Before this fix, landed staging was kept
                    // forever.)
                    store.clear_submission_staging(&id);
                    // Message center: the submitter is notified
                    // of the approval + landing. Best-effort —
                    // the landing already committed.
                    let _ = store.notify_user(
                        &sub.submitter_id,
                        "approved",
                        "投稿已通过并落地",
                        &format!("《{}》已通过审批并落地发布。", sub.title),
                        "submission",
                        &id,
                    );
                    Ok(Json(json!({
                        "ok": true,
                        "landed_index_id": index_id,
                        "landed_showroom_id": showroom_id
                    })))
                }
                Err(e) => {
                    // The landing rolled back: the submission
                    // stays pending with the reason recorded.
                    let _ = store.set_submission_land_error(&id, &e);
                    Err(bad(format!("落地失败（提交仍在待审区）：{e}")))
                }
            }
        }
        "rejected" => {
            if note.trim().is_empty() {
                return Err(bad("驳回必须填写理由（会原样回到提交人）"));
            }
            // The stamp now stores the reviewer's user id
            // (DESIGN §2.4); list responses resolve it back
            // to the display name for the wire.
            // Rejected stamp + trail row in one transaction
            // (A3), same reasoning as the approval arms.
            store
                .set_submission_rejected_with_event(
                    &id,
                    note,
                    &user.id,
                    &make_event("rejected", note),
                )
                .map_err(bad)?;
            // F5: a rejected package never lands, so its staged
            // bytes have no further reader — remove them. The
            // manifest stays on the submission row for the
            // record (and for the review preview's structure).
            store.clear_submission_staging(&id);
            // Message center: the rejection reason travels back
            // to the submitter as a notification, verbatim like
            // the review_note itself. Best-effort.
            let _ = store.notify_user(
                &sub.submitter_id,
                "rejected",
                "投稿被驳回",
                &format!("《{}》未通过审批。驳回理由：{note}", sub.title),
                "submission",
                &id,
            );
            Ok(Json(json!({ "ok": true })))
        }
        _ => Err(bad("未知审批结果")),
    }
}

/// F1 (blind review): the review face's read side — one
/// submission's row plus its stored package manifest, so a
/// reviewer can see exactly what an approval would land
/// （所见即所审）. The data comes from the staged package itself,
/// never from the submitter's source library, whose current
/// state may already have moved on. Supers (the reviewer role)
/// and the submitter may read it; nobody else.
pub(crate) async fn submission_manifest_view(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let mut sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // Gate: the submitter, a super admin, or — while the
    // package waits at the department gate — a department
    // head entitled to review it (blind review must work at
    // gate one too). Anyone else — a peer-subtree head
    // included — reads the same 404 as a missing id: the
    // review queue's contents are not an existence oracle
    // outside the gate (identity model, 2026-12-20).
    let allowed = user.role == "super"
        || sub.submitter_id == user.id
        || (sub.state == "pending_dept"
            && store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?);
    if !allowed {
        return Err(not_found());
    }
    // Same reviewed_by id→name wire presentation as the
    // list face (DESIGN §2.4).
    if let Ok(users) = store.list_users() {
        if let Some(u) = users.iter().find(|u| u.id == sub.reviewed_by) {
            sub.reviewed_by = u.display_name.clone();
        }
    }
    let manifest_json = store.submission_manifest(&id).map_err(bad)?;
    let manifest: Value = serde_json::from_str(&manifest_json)
        .map_err(|e| bad(format!("提交包清单无法解析：{e}")))?;
    // The full review trail rides along, so the detail face
    // renders every gate decision, not only the final stamp.
    let events = store
        .list_review_events("submission", &id)
        .map_err(bad)?;
    // The detail face carries the same `publication_state`
    // the list injects (fix-forward 310cc53b C-D2): without
    // it the detail badge could only fall back to the
    // generic landed wording and contradicted the list.
    let mut sub_value = json!(sub);
    if let Some(landed_id) = sub.landed_showroom_id.as_deref() {
        sub_value["publication_state"] =
            json!(publication_state(&store, landed_id)?);
    }
    Ok(Json(json!({
        "submission": sub_value,
        "manifest": manifest,
        "review_events": events,
    })))
}

/// F1: one staged package file by hash — the review preview
/// renders pages from these bytes. The hash must be one the
/// package's own manifest declares, so the staging zone is
/// never browsable beyond the package under review (this also
/// keeps unvalidated hashes away from the staging read path).
/// Staged bytes exist only while the submission is pending:
/// a decision clears the staging zone (F5), after which the
/// manifest above stays readable but fragments are gone.
pub(crate) async fn submission_staged_file(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, hash)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // Same gate as the manifest view: submitter, super, or
    // an entitled department head while at gate one;
    // anyone else reads not-found, as there.
    let allowed = user.role == "super"
        || sub.submitter_id == user.id
        || (sub.state == "pending_dept"
            && store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?);
    if !allowed {
        return Err(not_found());
    }
    let manifest_json = store.submission_manifest(&id).map_err(bad)?;
    let manifest = parse_stored_manifest(&manifest_json)?;
    if !manifest.versions.iter().any(|v| {
        v.groups
            .iter()
            .any(|g| g.pages.iter().any(|pg| pg.content_hash == hash))
    }) {
        return Err(not_found());
    }
    let bytes = store.staged_file_get(&id, &hash).map_err(bad)?;
    Ok(Json(json!({ "hash": hash, "data_base64": b64e(&bytes) })))
}

pub(crate) async fn delete_submission(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let sub = store
        .get_submission(&id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    // Withdraw (pending) and cleanup (rejected) belong to the
    // submitter, with a super able to remove those too. A landed
    // submission's record is NOT removable by anyone (F2): the
    // row itself is the lineage mapping the landing chain reads
    // (landed_source_target), so deleting one breaks the mapping
    // — and deleting only the newest landed row silently
    // re-points it at an older landed index, forking the
    // source's lineage. The landed content is a separate object
    // and is never touched here either way.
    // The permit first, the landed answer second: a
    // caller who is neither super nor submitter reads
    // the same 404 as a missing id, never the row's
    // state (identity model, 2026-12-20).
    if user.role != "super" && sub.submitter_id != user.id {
        return Err(not_found());
    }
    if sub.state == "landed" {
        return Err(bad("已落地的提交记录是落地谱系凭证，不能删除"));
    }
    store.delete_submission(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- page-level visual editing ----------------

#[derive(Deserialize)]
pub(crate) struct PageRunEdit {
    page: usize,
    run: usize,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct EditPagesReq {
    #[serde(default)]
    edits: Vec<PageRunEdit>,
    #[serde(default)]
    added_pages: usize,
    preview_page: Option<usize>,
    scripts: Option<Vec<String>>,
    /// v2 element operations (visual editor): text/style per run,
    /// paragraph & run insertion/deletion, element move/resize and
    /// picture replacement. Applied after the legacy run edits.
    #[serde(default)]
    ops: Vec<PageOpReq>,
    bump: Option<String>, // major | minor | patch (default minor)
    note: Option<String>,
    new_revision: Option<bool>,
}

/// One v2 element operation. `kind` selects the operation; the rest
/// are its parameters (see pptx::SlideOp for semantics). Picture
/// replacement carries the new image as base64 — the same upload
/// shape as fragment publishing — and the server stores it through
/// the content-addressed file layer before it enters the package.
#[derive(Deserialize)]
pub(crate) struct PageOpReq {
    kind: String,
    page: usize,
    el: usize,
    #[serde(default)]
    parents: Vec<usize>,
    preset: Option<String>,
    element_kind: Option<String>,
    para: Option<usize>,
    run: Option<usize>,
    text: Option<String>,
    sz: Option<f32>,
    b: Option<bool>,
    color: Option<String>,
    x: Option<i64>,
    y: Option<i64>,
    cx: Option<i64>,
    cy: Option<i64>,
    data_base64: Option<String>,
    ext: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ReplaceContentReq {
    data_base64: String,
}

pub(crate) fn render_page_edit_preview(pkg: &Package, page: usize) -> Result<Vec<u8>, String> {
    // In-process (qimu-render): the very call the deckcraft-cli
    // `render --slide N --scale 1 --edit` subprocess wrapped —
    // render_png_with(doc, page, 1.0, edit=true, transparent=false).
    qimu_render::render_edit_preview(&pkg.to_bytes()?, page)
}

// ---------------- custom groups / shares / library (§3.17, §7.7) ----------------

#[derive(Deserialize)]
pub(crate) struct CGroupReq {
    name: String,
}

pub(crate) async fn create_custom_group(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CGroupReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let id = store
        .create_custom_group(&user.id, &req.name)
        .map_err(bad)?;
    Ok(Json(json!({ "id": id })))
}

pub(crate) async fn list_custom_groups(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let groups = store.list_custom_groups_for(&user.id).map_err(bad)?;
    Ok(Json(json!({ "groups": groups })))
}

#[derive(Deserialize)]
pub(crate) struct MemberReq {
    user_id: String,
}

pub(crate) async fn add_custom_group_member(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MemberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_, owner) = store
        .custom_group(&id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if owner != user.id && user.role != "super" {
        // A group is its owner's to keep (a dept_admin
        // covering the owner holds no group-management
        // right — the group is not a department level).
        // An outsider reads the same 404 as a missing
        // group; a member who is not the owner knows the
        // group exists and reads 403.
        let members = store.custom_group_members(&id).map_err(bad)?;
        if !members.iter().any(|m| m == &user.id) {
            return Err(not_found());
        }
        return Err(forbidden());
    }
    store
        .add_custom_group_member(&id, &req.user_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn remove_custom_group_member(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MemberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_, owner) = store
        .custom_group(&id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if owner != user.id && user.id != req.user_id && user.role != "super" {
        let members = store.custom_group_members(&id).map_err(bad)?;
        if !members.iter().any(|m| m == &user.id) {
            return Err(not_found());
        }
        return Err(forbidden());
    }
    store
        .remove_custom_group_member(&id, &req.user_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ShareReq {
    item_kind: String, // showroom | assembly | module_index | product
    item_id: String,
    target_kind: String, // user | dept | group
    target_id: String,
    note: Option<String>,
    // Share lifetime in days (share architecture,
    // 2026-12-15): every target kind may carry one —
    // absent or non-positive = never expires.
    valid_days: Option<i64>,
    // Optional acquisition password: gates the
    // code/link channel (identity-addressed inbox
    // delivery does not re-ask it). Stored as an
    // Argon2 hash only.
    password: Option<String>,
}

pub(crate) fn validate_share_target(
    store: &Store,
    user: &UserRec,
    target_kind: &str,
    target_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    match target_kind {
        "user" => {
            if !store
                .list_users()
                .map_err(bad)?
                .iter()
                .any(|u| u.id == target_id)
            {
                return Err(bad("目标用户不存在"));
            }
        }
        "dept" => {
            if !store
                .list_departments()
                .map_err(bad)?
                .iter()
                .any(|d| d.id == target_id)
            {
                return Err(bad("目标部门不存在"));
            }
        }
        "group" => {
            let members = store.custom_group_members(target_id).map_err(bad)?;
            if !members.iter().any(|m| m == &user.id) {
                return Err(forbidden());
            }
        }
        _ => return Err(bad("target_kind 只能是 user、dept 或 group")),
    }
    Ok(())
}

pub(crate) async fn create_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // the sharer must actually hold the item
    let title = match req.item_kind.as_str() {
        "showroom" => {
            let item = store
                .get_showroom(&req.item_id)
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            if !store.showroom_item_access(&user, &item).map_err(bad)? {
                return Err(forbidden());
            }
            // Q1 revalidation: the funnel passes the
            // submitter / a super for their own pending,
            // rejected or taken-down row — sharing it
            // would hand unpublished content to
            // recipients (snapshot included). Only a
            // published (live) item may be shared.
            if item.state != "live" {
                return Err(bad("待审、驳回或已下架的演示不能分享；发布通过后才能分享"));
            }
            // A legacy-anchored item (no canonical index)
            // cannot be opened by any recipient; refuse
            // instead of minting a reference-only share
            // whose snapshot assembly must fail (audit S1).
            if item.canon_index_id.is_none() {
                return Err(bad("演示缺少发布索引，无法分享"));
            }
            item.title.clone()
        }
        "module_index" => {
            // Canonical index (line SR3-d): the referent is
            // the module index; the sharer must hold it under
            // the canonical twin of the legacy index funnel.
            let index = store
                .get_module_index(&req.item_id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.module_index_access(&user, &index).map_err(bad)? {
                return Err(forbidden());
            }
            index.name.clone()
        }
        "product" => {
            // Product module phase 1: the sharer must hold the
            // product under the same funnel its reads use
            // (owner / dispatched / a share reaching them).
            let p = match store.get_product(&req.item_id) {
                Ok(p) => p,
                Err(_) => return Err(not_found()),
            };
            if p.origin == "admin" && user.role != "super" {
                let (_subscribed, effective) = enterprise_effective(&store);
                let dispatched_on = effective
                    .get("products")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !dispatched_on {
                    return Err(forbidden());
                }
            }
            if !store.product_access(&user, &p).map_err(bad)? {
                return Err(forbidden());
            }
            // Q1: an off-shelf dispatched product is
            // taken down for the whole organization; the
            // owner / super arm of product_access must
            // not re-issue it through a share.
            if p.origin == "admin" && p.status == "off" {
                return Err(bad("已下架的产品不能分享"));
            }
            p.name.clone()
        }
        _ => return Err(bad("item_kind 只能是 showroom、module_index 或 product")),
    };
    validate_share_target(&store, &user, &req.target_kind, &req.target_id)?;
    // Share expiry (share architecture, 2026-12-15):
    // every form may carry one — person, department,
    // group and link alike; the client's presets are
    // 长期 / 1 / 5 / 7 / 30 days, absent or
    // non-positive keeps the share open.
    let expires_ms = match req.valid_days {
        Some(d) if d > 0 => qimu_core::auth::now_ms() + d.min(3650) * 86_400_000,
        _ => 0,
    };
    let (id, code) = store
        .create_share_coded(
            &req.item_kind,
            &req.item_id,
            &title,
            &user.id,
            &req.target_kind,
            &req.target_id,
            req.note.as_deref().unwrap_or("").trim(),
            expires_ms,
        )
        .map_err(bad)?;
    if let Some(pw) = req.password.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let hash = qimu_core::auth::hash_password(pw).map_err(bad)?;
        store.set_share_password(&id, &hash).map_err(bad)?;
    }
    // Server snapshot (share architecture, 2026-12-15):
    // the corresponding version's deck package lands in
    // the server's content-addressed store at share
    // time — group members (and every other recipient)
    // can open/save it while the sharer is offline, and
    // it stands even after the source itself is gone,
    // until withdraw/expiry closes the share. One seat
    // for every target kind; a source that presents no
    // pages simply leaves the share reference-only.
    let mut has_snapshot = false;
    match store.share_snapshot_bytes(&req.item_kind, &req.item_id) {
        Ok(Some(bytes)) => match store.put_pptx(&bytes) {
            Ok(file_hash) => {
                let fingerprint = store.share_source_fingerprint(&req.item_kind, &req.item_id);
                let _ = store.set_share_snapshot(
                    &id,
                    &file_hash,
                    &share_snapshot_name(&req.item_kind, &title),
                    &fingerprint,
                );
                has_snapshot = true;
            }
            // Soft failure, but never silent: the share
            // stands reference-only and recipients may
            // not reach the content while the sharer is
            // offline.
            Err(e) => eprintln!(
                "[qimu-server] share {id} snapshot store failed, share is reference-only: {e}"
            ),
        },
        Ok(None) => {}
        Err(e) => eprintln!(
            "[qimu-server] share {id} snapshot assembly failed, share is reference-only: {e}"
        ),
    }
    // Instant delivery (tail D): identity recipients
    // learn of the share at once through the instant
    // channel, not on their next inbox sweep. A
    // password share's notice names the gate; the
    // content itself stays shut until unlock.
    if let Ok(Some(share)) = store
        .list_shares()
        .map(|rows| rows.into_iter().find(|s| s["id"] == id.as_str()))
    {
        if let Ok(recipients) = store.share_recipients(&share) {
            for uid in recipients {
                let _ = store.notify_user(
                    &uid,
                    "share_received",
                    &format!("收到分享：{title}"),
                    if share["has_password"] == true {
                        "对方分享了内容给你，打开时需输入分享密码。"
                    } else {
                        "对方分享了内容给你，可在收件箱打开或保存到我的库。"
                    },
                    "share",
                    &id,
                );
            }
        }
    }
    drop(store);
    wake_notifications();
    Ok(Json(json!({
        "share_id": id,
        "code": code,
        "expires_ms": expires_ms,
        "has_snapshot": has_snapshot,
    })))
}

/// A snapshot package's standing file name: a product
/// snapshot is the manifest (every material kind), the
/// rest are deck packages.
pub(crate) fn share_snapshot_name(item_kind: &str, title: &str) -> String {
    if item_kind == "product" {
        format!("{title}.qimu-product.json")
    } else {
        format!("{title}.pptx")
    }
}

/// Follow-latest refresh of one share's server snapshot
/// (share architecture, 2026-12-15): when the source's
/// fingerprint moved since the snapshot was assembled,
/// re-assemble the package from the latest, advance
/// the library entries saved from this share, and push
/// a `share_update` notification to every current
/// recipient — the update arrives through the message
/// channel, no manual refresh. Runs at the read seats
/// (inbox / resolve / accept / snapshot claim), one
/// seat for all of them; an unchanged fingerprint, a
/// vanished source, or an expired share leaves the
/// standing snapshot untouched. Returns the share row
/// as it now stands.
pub(crate) fn refresh_share_snapshot(store: &Store, share: &Value) -> Value {
    refresh_share_snapshot_changed(store, share).0
}

/// The same refresh, also reporting whether the
/// snapshot actually advanced (the follow sweep and
/// the instant channel ring only on a real change).
pub(crate) fn refresh_share_snapshot_changed(
    store: &Store,
    share: &Value,
) -> (Value, bool) {
    let share_id = share["id"].as_str().unwrap_or("");
    if share_id.is_empty() || share_expired(share) {
        return (share.clone(), false);
    }
    let item_kind = share["item_kind"].as_str().unwrap_or("");
    let item_id = share["item_id"].as_str().unwrap_or("");
    // Q1: follow-latest never advances a snapshot from
    // a source that is no longer published (pending /
    // rejected / taken down / off shelf) or that the
    // sharer no longer holds — the standing snapshot
    // simply stands, exactly as for a vanished source.
    if !share_source_refreshable(
        store,
        item_kind,
        item_id,
        share["from_user"].as_str().unwrap_or(""),
    ) {
        return (share.clone(), false);
    }
    let fingerprint = store.share_source_fingerprint(item_kind, item_id);
    if fingerprint.is_empty() {
        return (share.clone(), false);
    }
    let stored = store
        .share_snapshot(share_id)
        .ok()
        .flatten()
        .map(|(_, _, fp)| fp)
        .unwrap_or_default();
    if stored == fingerprint {
        return (share.clone(), false);
    }
    let bytes = match store.share_snapshot_bytes(item_kind, item_id) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return (share.clone(), false),
        Err(e) => {
            eprintln!("[qimu-server] share {share_id} snapshot refresh assembly failed, standing snapshot kept: {e}");
            return (share.clone(), false);
        }
    };
    let file_hash = match store.put_pptx(&bytes) {
        Ok(file_hash) => file_hash,
        Err(e) => {
            eprintln!("[qimu-server] share {share_id} snapshot refresh store failed, standing snapshot kept: {e}");
            return (share.clone(), false);
        }
    };
    let title = share["title"].as_str().unwrap_or("");
    match store.set_share_snapshot(
        share_id,
        &file_hash,
        &share_snapshot_name(item_kind, title),
        &fingerprint,
    ) {
        Ok(changed) => {
            let fresh = store
                .list_shares()
                .ok()
                .and_then(|rows| rows.into_iter().find(|s| s["id"] == share_id))
                .unwrap_or_else(|| share.clone());
            if changed {
                store.notify_share_update(&fresh);
                wake_notifications();
            }
            (fresh, changed)
        }
        Err(_) => (share.clone(), false),
    }
}

/// Whether a share's source may still feed a follow-latest
/// refresh (Q1): the source exists, is published (a live
/// showroom item; a dispatched product on shelf), and the
/// sharer still holds it under the same funnel creation
/// used. A source that was rejected / taken down / taken
/// off shelf after sharing, or that the sharer has since
/// lost, stops advancing the snapshot — the standing
/// package is never refreshed from unpublished or
/// no-longer-held content.
pub(crate) fn share_source_refreshable(
    store: &Store,
    item_kind: &str,
    item_id: &str,
    from_user_id: &str,
) -> bool {
    let Ok(sharer) = store.user_by_id(from_user_id) else {
        return false;
    };
    if sharer.disabled {
        return false;
    }
    match item_kind {
        "showroom" => match store.get_showroom(item_id) {
            Ok(Some(item)) => {
                item.state == "live"
                    && store
                        .showroom_item_access(&sharer, &item)
                        .unwrap_or(false)
            }
            _ => false,
        },
        "module_index" => match store.get_module_index(item_id) {
            Ok(Some(index)) => store
                .module_index_access(&sharer, &index)
                .unwrap_or(false),
            _ => false,
        },
        "product" => match store.get_product(item_id) {
            Ok(p) => {
                !(p.origin == "admin" && p.status == "off")
                    && store.product_access(&sharer, &p).unwrap_or(false)
            }
            Err(_) => false,
        },
        _ => false,
    }
}

/// Whether a share's payload is published at all, without
/// asking who is looking (Q1): the code-resolve seat,
/// where the code itself is the credential and the
/// claimer is not a recipient yet. A showroom payload
/// must be live, a dispatched product on shelf; a
/// vanished source stands only on its server snapshot
/// (share architecture, 2026-12-15). Legacy kinds fail.
pub(crate) fn share_payload_published(store: &Store, share: &Value) -> SResult<bool> {
    let item_id = share["item_id"].as_str().unwrap_or("");
    let has_snapshot = share["has_snapshot"] == true;
    Ok(match share["item_kind"].as_str() {
        Some("showroom") => match store.get_showroom(item_id)? {
            Some(item) => item.state == "live",
            None => has_snapshot,
        },
        Some("product") => match store.get_product(item_id) {
            Ok(p) => !(p.origin == "admin" && p.status == "off"),
            Err(_) => has_snapshot,
        },
        Some("module_index") => {
            store.get_module_index(item_id)?.is_some() || has_snapshot
        }
        _ => false,
    })
}

/// Revalidate a share's payload at read / accept time (Q1):
/// the share record alone is not proof the content is
/// still there, still published, and still reachable by
/// this user. A showroom item that still exists must be
/// live — pending / rejected / taken-down content is
/// never displayed to or received by a recipient, server
/// snapshot or not (the snapshot stands only when the
/// source itself is gone, per the 2026-12-15 share
/// architecture). A dispatched product off shelf is
/// likewise closed to everyone but its owner / a super.
/// Reachability is the read funnel OR being a current
/// recipient of this very share (targeted, department,
/// group, or code claimer — `share_recipient_ok`), so a
/// password-locked card still stands in the inbox for
/// its unlock while a recipient who left the group /
/// department loses the share with the membership.
/// Stock legacy unit/index shares fail explicitly
/// (retire batch 5).
pub(crate) fn share_item_still_valid(store: &Store, user: &UserRec, share: &Value) -> SResult<bool> {
    let item_id = share["item_id"].as_str().unwrap_or("");
    let has_snapshot = share["has_snapshot"] == true;
    match share["item_kind"].as_str() {
        Some("product") => match store.get_product(item_id) {
            Ok(p) => {
                if p.origin == "admin"
                    && p.status == "off"
                    && user.role != "super"
                    && p.owner_id != user.id
                {
                    return Ok(false);
                }
                Ok(store.product_access(user, &p)?
                    || share_recipient_ok(store, user, share)?)
            }
            Err(_) => Ok(has_snapshot),
        },
        Some("module_index") => match store.get_module_index(item_id)? {
            Some(index) => Ok(store.module_index_access(user, &index)?
                || share_recipient_ok(store, user, share)?),
            None => Ok(has_snapshot),
        },
        Some("showroom") => match store.get_showroom(item_id)? {
            Some(item) => {
                if item.state != "live" {
                    return Ok(false);
                }
                Ok(store.showroom_item_access(user, &item)?
                    || share_recipient_ok(store, user, share)?)
            }
            None => Ok(has_snapshot),
        },
        // Stock legacy kinds (unit / index) and anything
        // unknown: explicitly invalid, never a fallthrough
        // into the showroom arm.
        _ => Ok(false),
    }
}

/// Shares landing in my inbox: targeted at me directly, at a
/// department I belong to (incl. sub-department reach), or at a
/// custom group I belong to (line VX — the group space's share
/// deliveries moved here when the group zone re-sourced to
/// group-scope publications).
pub(crate) async fn list_inbox(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let my_depts = store.user_dept_ids(&user.id).map_err(bad)?;
    let library = store.list_library(&user.id).map_err(bad)?;
    // Share records this user deleted: gone from the
    // inbox and delivering no updates (2026-12-15).
    let dismissed = store.dismissed_share_ids(&user.id).map_err(bad)?;
    let mut out = Vec::new();
    for s in store.list_shares().map_err(bad)? {
        if s["from_user"] == user.id {
            continue;
        }
        if dismissed.contains(s["id"].as_str().unwrap_or("")) {
            continue;
        }
        let visible = match s["target_kind"].as_str() {
            Some("user") => s["target_id"] == user.id,
            Some("dept") => {
                let t = s["target_id"].as_str().unwrap_or("");
                let mut v = false;
                for d in &my_depts {
                    if store.dept_within(d, t).map_err(bad)? {
                        v = true;
                        break;
                    }
                }
                v
            }
            // Group shares land in the inbox too (line VX):
            // the group zone now presents group-SCOPE
            // publications, so the share channel's group
            // deliveries keep their one landing here — the
            // inbox is the share channel's landing face for
            // personal, department and group shares alike
            // (plan VG item 5).
            Some("group") => store
                .custom_group_members(s["target_id"].as_str().unwrap_or(""))
                .map_err(bad)?
                .iter()
                .any(|m| m == &user.id),
            _ => false,
        };
        if visible && !share_expired(&s) {
            // Follow-latest: the snapshot advances to the
            // source's latest here, and a real change
            // pushes share_update to every recipient.
            let s = refresh_share_snapshot(&store, &s);
            if !share_item_still_valid(&store, &user, &s).map_err(bad)? {
                continue;
            }
            let mut s = s;
            s["in_library"] = json!(library.iter().any(|e| e["item_id"] == s["item_id"]));
            // Inbox password gate (tail D): the card
            // stands, but a locked share shows no note
            // and grants nothing until the recipient
            // presents the password (unlock door).
            let gate_ok = store
                .share_password_gate_ok(&s, &user)
                .map_err(bad)?;
            s["password_unlocked"] = json!(gate_ok);
            if !gate_ok {
                s["note"] = json!("");
            }
            out.push(s);
        }
    }
    Ok(Json(json!({ "shares": out })))
}

/// Whether `user` is a legitimate recipient of this
/// share — targeted directly, by department subtree,
/// by group membership, or by an earlier code claim.
/// The one recipient test accept / unlock share.
pub(crate) fn share_recipient_ok(
    store: &Store,
    user: &UserRec,
    share: &Value,
) -> SResult<bool> {
    let my_depts = store.user_dept_ids(&user.id)?;
    let recipient = match share["target_kind"].as_str() {
        Some("user") => share["target_id"] == user.id,
        Some("dept") => {
            let t = share["target_id"].as_str().unwrap_or("");
            let mut v = false;
            for d in &my_depts {
                if store.dept_within(d, t)? {
                    v = true;
                    break;
                }
            }
            v
        }
        Some("group") => store
            .custom_group_members(share["target_id"].as_str().unwrap_or(""))?
            .iter()
            .any(|m| m == &user.id),
        _ => false,
    };
    Ok(recipient
        || store.share_claimed_by(share["id"].as_str().unwrap_or(""), &user.id)?)
}

#[derive(Deserialize)]
pub(crate) struct UnlockShareReq {
    password: Option<String>,
}

/// POST /v1/shares/:id/unlock — present the share
/// password from the inbox (tail D). Only a
/// legitimate recipient may try; a correct password
/// records the per-user unlock that accept /
/// snapshot / content access then honor. The sender
/// and a super admin need no unlock.
pub(crate) async fn unlock_share(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UnlockShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| not_found())?;
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    if share["from_user"] != user.id.as_str()
        && user.role != "super"
        && !share_recipient_ok(&store, &user, &share).map_err(bad)?
    {
        return Err(forbidden());
    }
    // Q1: a recipient who deleted their share record
    // receives no updates through it (2026-12-15) — the
    // unlock door does not resurrect it.
    if store
        .dismissed_share_ids(&user.id)
        .map_err(bad)?
        .contains(&id)
    {
        return Err(forbidden());
    }
    let presented = req.password.as_deref().unwrap_or("");
    if !store.share_password_ok(&id, presented).map_err(bad)? {
        return Err(bad(if presented.is_empty() {
            "该分享需要密码，请输入分享密码"
        } else {
            "分享密码不正确"
        }));
    }
    store.unlock_share(&id, &user.id).map_err(bad)?;
    Ok(Json(json!({ "ok": true, "password_unlocked": true })))
}

#[derive(Deserialize)]
pub(crate) struct AcceptReq {
    folder: Option<String>,
}

pub(crate) async fn accept_share(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<AcceptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| not_found())?;
    // An expired share is closed (share-code ruling
    // 2026-11-30): the row stays for the record, but it can
    // no longer be accepted — by targeted recipients or by
    // code claimers alike.
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    let share = refresh_share_snapshot(&store, &share);
    // Must be a legitimate recipient (same rules as
    // inbox / group space; a code claimer stands on
    // the same footing — the code is the credential).
    if !share_recipient_ok(&store, &user, &share).map_err(bad)? {
        return Err(forbidden());
    }
    // Q1: a deleted share record receives nothing —
    // accepting by bare id does not resurrect it.
    if store
        .dismissed_share_ids(&user.id)
        .map_err(bad)?
        .contains(&id)
    {
        return Err(forbidden());
    }
    // Inbox password gate (tail D): identity delivery
    // no longer bypasses the share password.
    if !store.share_password_gate_ok(&share, &user).map_err(bad)? {
        return Err(bad("该分享需要密码，请先在收件箱输入分享密码解锁"));
    }
    // The share record alone is not proof (Q1):
    // revalidate existence, published state and current
    // reachability — gone without a snapshot is 404,
    // unpublished / off-shelf / no-longer-reachable is
    // 403. A snapshot stands only for a vanished source.
    if !share_item_still_valid(&store, &user, &share).map_err(bad)? {
        let item_id = share["item_id"].as_str().unwrap_or("");
        let exists = match share["item_kind"].as_str() {
            Some("showroom") => store.get_showroom(item_id).map_err(bad)?.is_some(),
            Some("product") => store.get_product(item_id).is_ok(),
            Some("module_index") => {
                store.get_module_index(item_id).map_err(bad)?.is_some()
            }
            _ => false,
        };
        return Err(if exists { forbidden() } else { not_found() });
    }
    let lib_id = store
        .add_library_entry(
            &user.id,
            share["item_kind"].as_str().unwrap_or("showroom"),
            share["item_id"].as_str().unwrap_or(""),
            share["title"].as_str().unwrap_or(""),
            req.folder.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    // Follow-latest seat: the saved entry remembers the
    // share it came from and the snapshot it last saw;
    // updates advance it and push to its owner, while
    // either side's own library edits never write into
    // the other.
    let snapshot_hash = store
        .share_snapshot(&id)
        .ok()
        .flatten()
        .map(|(h, _, _)| h)
        .unwrap_or_default();
    let _ = store.link_library_entry_to_share(&lib_id, &id, &snapshot_hash);
    Ok(Json(json!({ "library_id": lib_id })))
}

/// POST /v1/shares/:id/snapshot — claim the share's
/// server snapshot package (share architecture,
/// 2026-12-15): the recipient (or the sender, or a
/// super admin managing it) downloads the corresponding
/// version's deck as it stands on the server — sharer
/// offline or source gone makes no difference. The
/// client lands it through its import pipeline into
/// the recipient's own library, an own copy from then
/// on. Follow-latest refresh runs first, so the
/// package is the latest the source presents.
pub(crate) async fn claim_share_snapshot(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| not_found())?;
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    let share = refresh_share_snapshot(&store, &share);
    let allowed = share["from_user"] == user.id.as_str()
        || user.role == "super"
        || store
            .share_recipients(&share)
            .map_err(bad)?
            .iter()
            .any(|uid| uid == &user.id);
    if !allowed {
        return Err(forbidden());
    }
    if !store.share_password_gate_ok(&share, &user).map_err(bad)? {
        return Err(bad("该分享需要密码，请先在收件箱输入分享密码解锁"));
    }
    // Q1: claiming the package is receiving the content
    // — a recipient revalidates like accept does (the
    // sender and a managing super claim their own /
    // managed snapshot as before). A source since
    // rejected, taken down or taken off shelf no longer
    // delivers through its snapshot.
    if share["from_user"] != user.id.as_str()
        && user.role != "super"
        && !share_item_still_valid(&store, &user, &share).map_err(bad)?
    {
        return Err(forbidden());
    }
    let (file_hash, file_name, _) = store
        .share_snapshot(&id)
        .map_err(bad)?
        .filter(|(h, _, _)| !h.is_empty())
        .ok_or_else(|| bad("这份分享没有服务器快照"))?;
    let bytes = store.file_get(&file_hash).map_err(bad)?;
    // A product snapshot is the manifest (product
    // snapshot line): the claim carries it whole —
    // every material kind, file bytes by blob, links
    // and intros verbatim — and the canonical PPT
    // deck rides data_base64 exactly as before, so
    // the deck import landing does not regress. A
    // product with no PPT material claims with an
    // empty deck and the manifest alone.
    if share["item_kind"].as_str() == Some("product") {
        if let Ok(manifest) =
            serde_json::from_slice::<Value>(&bytes)
        {
            if manifest["format"].as_str() == Some("qimu-product-snapshot") {
                let mut blobs = serde_json::Map::new();
                if let Some(list) = manifest["blobs"].as_array() {
                    for h in list {
                        if let Some(h) = h.as_str() {
                            if let Ok(b) = store.file_get(h) {
                                blobs.insert(h.to_string(), json!(b64e(&b)));
                            }
                        }
                    }
                }
                let deck_hash =
                    manifest["deck_hash"].as_str().unwrap_or("");
                let deck = if deck_hash.is_empty() {
                    Vec::new()
                } else {
                    store.file_get(deck_hash).unwrap_or_default()
                };
                let (transfer, data_base64) = transfer_or_b64(
                    &st,
                    &user.id,
                    "share_snapshot",
                    "share",
                    &id,
                    &deck,
                    q.get("transfer").map(|v| v == "1").unwrap_or(false),
                );
                return Ok(Json(json!({
                    "title": share["title"],
                    "file_name": format!("{}.pptx", share["title"].as_str().unwrap_or("产品")),
                    "data_base64": data_base64,
                    "transfer": transfer,
                    "product_snapshot": manifest,
                    "blobs": Value::Object(blobs),
                })));
            }
        }
    }
    let (transfer, data_base64) = transfer_or_b64(
        &st,
        &user.id,
        "share_snapshot",
        "share",
        &id,
        &bytes,
        q.get("transfer").map(|v| v == "1").unwrap_or(false),
    );
    Ok(Json(json!({
        "title": share["title"],
        "file_name": file_name,
        "data_base64": data_base64,
        "transfer": transfer,
    })))
}

/// POST /v1/shares/:id/dismiss — the recipient deletes
/// their share record (user ruling 2026-12-15): per-user
/// dismissal, so a dept/group share keeps reaching
/// everyone else, while this user stops receiving its
/// updates (inbox + access grant, core's dismiss_share).
/// Saved/cached copies stand. The sender deleting
/// their issued share is the withdraw door below, and
/// an approved publication's delete is the admin
/// takedown — share and publication stay separate.
pub(crate) async fn dismiss_share(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !store.dismiss_share(&id, &user.id).map_err(bad)? {
        return Err(not_found());
    }
    drop(store);
    // 删记录即停收（2026-12-15）：本人凭这份分享
    // 物化的下载会话当场失效，他人的不受影响；
    // 已缓存副本不动。
    revoke_source_transfers(&st, "share", &id, Some(&user.id));
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/shares/:id/withdraw — withdraw an issued
/// share (2026-12-15 share model): the sender, or the
/// group owner / a super admin for a share issued into
/// the group. Uncached recipients can no longer receive
/// it, cached copies stand, updates stop.
pub(crate) async fn withdraw_share(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Recipients learn of the withdrawal at once
    // (tail D instant channel); cached copies stand.
    let share = store
        .list_shares()
        .ok()
        .and_then(|rows| rows.into_iter().find(|s| s["id"] == id.as_str()));
    match store.withdraw_share(&id, &user).map_err(bad)? {
        // No withdraw right and no such share answer
        // alike: a share id is not an existence oracle
        // for callers outside its management scope
        // (sender / group owner / covering administrator
        // / super — identity model, 2026-12-20).
        None => Err(not_found()),
        Some(false) => Err(not_found()),
        Some(true) => {
            if let Some(share) = share {
                if let Ok(recipients) = store.share_recipients(&share) {
                    for uid in recipients {
                        let _ = store.notify_user(
                            &uid,
                            "share_update",
                            &format!(
                                "分享已撤回：{}",
                                share["title"].as_str().unwrap_or("")
                            ),
                            "分享方撤回了这份分享；你已保存的副本不受影响。",
                            "share",
                            &id,
                        );
                    }
                }
            }
            drop(store);
            // 撤回即失效（T5 安全修复）：凭这份分享
            // 物化的全部下载会话当场清掉，未缓存的
            // 接收方再也下不到；已缓存副本不受影响。
            revoke_source_transfers(&st, "share", &id, None);
            wake_notifications();
            Ok(Json(json!({ "ok": true })))
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct WithdrawItemReq {
    item_kind: String,
    item_id: String,
}

/// POST /v1/shares/withdraw-item — the sender withdraws
/// every share they issued of one item (their own
/// card's seat); the count answers.
pub(crate) async fn withdraw_my_shares(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<WithdrawItemReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let share_ids: Vec<String> = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .filter(|s| {
            s["from_user"] == user.id.as_str()
                && s["item_kind"] == req.item_kind.as_str()
                && s["item_id"] == req.item_id.as_str()
        })
        .filter_map(|s| s["id"].as_str().map(|v| v.to_string()))
        .collect();
    let n = store
        .withdraw_my_shares_of(&req.item_kind, &req.item_id, &user)
        .map_err(bad)?;
    drop(store);
    for share_id in &share_ids {
        revoke_source_transfers(&st, "share", share_id, None);
    }
    Ok(Json(json!({ "ok": true, "withdrawn": n })))
}

#[derive(Deserialize)]
pub(crate) struct ResolveShareReq {
    code: String,
    password: Option<String>,
}

/// Normalize a typed share code: case-insensitive, with
/// grouping separators (hyphens, spaces) ignored.
pub(crate) fn normalize_share_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// Resolve a share by its code (share-code ruling
/// 2026-11-30): any signed-in org member holding the code
/// may resolve it — the code is the credential. Resolving
/// claims the share for the caller, after which it reaches
/// them exactly like a targeted share (open + accept run
/// through the usual funnels). Expired codes answer with
/// the named cause; the share row itself is never deleted.
pub(crate) async fn resolve_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ResolveShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let code = normalize_share_code(&req.code);
    if code.len() < 6 {
        return Err(bad("分享码无效"));
    }
    let share = store
        .list_shares()
        .map_err(bad)?
        .into_iter()
        .find(|s| s["code"].as_str() == Some(code.as_str()));
    let Some(share) = share else {
        return Err(bad("分享码无效"));
    };
    if share_expired(&share) {
        return Err(bad("分享已过期"));
    }
    // Optional acquisition password (share architecture,
    // 2026-12-15): the code alone no longer opens a
    // password-carrying share.
    let presented = req.password.as_deref().unwrap_or("");
    if !store
        .share_password_ok(share["id"].as_str().unwrap_or(""), presented)
        .map_err(bad)?
    {
        return Err(bad(if presented.is_empty() {
            "该分享需要密码，请输入分享密码"
        } else {
            "分享密码不正确"
        }));
    }
    let share = refresh_share_snapshot(&store, &share);
    // The payload must still exist and still be
    // published (Q1). Access is what the code itself
    // grants, so the recipient-based funnels do not
    // apply here — but a pending / rejected /
    // taken-down showroom item or an off-shelf product
    // is not claimable by code either, snapshot or not.
    if !share_payload_published(&store, &share).map_err(bad)? {
        return Err(bad("分享内容已不存在或未发布"));
    }
    store
        .claim_share(share["id"].as_str().unwrap_or(""), &user.id)
        .map_err(bad)?;
    // The password was presented here; record the
    // unlock beside the claim (tail D).
    let _ = store.unlock_share(share["id"].as_str().unwrap_or(""), &user.id);
    Ok(Json(json!({ "share": share })))
}

// ---------------- true-link shares (token links, 2026-11-30) ----------------
//
// The link channel's real form (true-link ruling
// 2026-11-30, DESIGN in qimu-truelink): the sender uploads
// the share package, the server holds it in the
// content-addressed file store, and the shareable string
// is `qimu://s/<token>` — the token is the credential.
// All three doors sit behind the same named `auth()` as
// the share-code channel (DESIGN §4): the token works for
// any org member who holds it, and for nobody else.

/// True-link lifetime: a fixed 30 days (DESIGN §3).
pub(crate) const LINK_SHARE_TTL_MS: i64 = 30 * 86_400_000;

/// Decoded package cap for one link share (DESIGN §2).
pub(crate) const LINK_SHARE_MAX_BYTES: usize = 200 * 1024 * 1024;

/// Extract the token from whatever the caller pasted: the
/// full `qimu://s/<token>` string or the bare token. The
/// stored form is validated by shape (32 lowercase hex).
pub(crate) fn link_token_of(raw: &str) -> Option<String> {
    let text = raw.trim();
    let candidate = match text.find("qimu://s/") {
        Some(at) => text[at + "qimu://s/".len()..]
            .split_whitespace()
            .next()
            .unwrap_or(""),
        None => text.split_whitespace().next().unwrap_or(""),
    };
    let token = candidate.trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ','));
    if token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(token.to_lowercase())
    } else {
        None
    }
}

#[derive(Deserialize)]
pub(crate) struct CreateLinkShareReq {
    title: String,
    kind: String, // deck | module_index | module_version | pages | product
    note: Option<String>,
    file_name: Option<String>,
    // 大文件分片通路（旧尾 T5）：大包先分片上传，建分享
    // 时凭 transfer_id 取整包；小包仍走 data_base64。
    data_base64: Option<String>,
    transfer_id: Option<String>,
    // Share architecture (2026-12-15): optional
    // lifetime in days (absent = the standing 30 days,
    // non-positive = never expires), optional
    // acquisition password, and the source identity
    // the server package follows to the latest.
    valid_days: Option<i64>,
    password: Option<String>,
    source_kind: Option<String>,
    source_id: Option<String>,
}

pub(crate) async fn create_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateLinkShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Canonical kind labels (retire batch 5): the client's
    // producers name a canonical index `module_index` and a
    // canonical module version `module_version`; the legacy
    // `index` / `version` labels retired with their subjects.
    if !matches!(
        req.kind.as_str(),
        "deck" | "module_index" | "module_version" | "pages" | "product"
    ) {
        return Err(bad(
            "kind 只能是 deck、module_index、module_version、pages 或 product",
        ));
    }
    let bytes = match req.transfer_id.as_deref().filter(|s| !s.is_empty()) {
        Some(tid) => read_completed_transfer(&st, &user.id, tid).map_err(bad)?,
        None => b64d(req.data_base64.as_deref().unwrap_or(""))?,
    };
    if bytes.is_empty() {
        return Err(bad("分享包为空"));
    }
    if bytes.len() > LINK_SHARE_MAX_BYTES {
        return Err(bad("分享包超过 200 MB 上限"));
    }
    // The structural second line (PPTX exits audit): the
    // stored package is consumed by the receiver's import,
    // which judges it at the Structural scope — so an
    // upload whose bytes no package reader can open, or
    // that the structural families refuse, is rejected
    // here rather than stored for a stranger's import to
    // discover. (The Export scope stays the producing
    // client's own gate: its strict families judge Qimu's
    // assembly conventions, which an uploader's deck is
    // not required to follow — only readability and the
    // structural floor are the server's business.)
    {
        let pkg = qimu_core::pptx::Package::load(&bytes)
            .map_err(|e| bad(format!("分享包结构不可读：{e}")))?;
        let errs = qimu_core::pptx::structural_errors(&pkg);
        if !errs.is_empty() {
            return Err(bad(format!(
                "分享包结构校验未通过：{}",
                errs.join("；")
            )));
        }
    }
    let store = st.store.lock().unwrap();
    let file_hash = store.put_pptx(&bytes).map_err(bad)?;
    let token = qimu_core::auth::new_link_token();
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let expires_ms = match req.valid_days {
        Some(d) if d > 0 => qimu_core::auth::now_ms() + d.min(3650) * 86_400_000,
        Some(_) => 0,
        None => qimu_core::auth::now_ms() + LINK_SHARE_TTL_MS,
    };
    let file_name = req
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("share.pptx")
        .to_string();
    store
        .create_link_share(
            &token_hash,
            req.title.trim(),
            &req.kind,
            req.note.as_deref().unwrap_or("").trim(),
            &user.id,
            &file_hash,
            &file_name,
            bytes.len() as i64,
            expires_ms,
        )
        .map_err(bad)?;
    // Password + follow source (share architecture,
    // 2026-12-15). Only a source the server can present
    // (showroom / module_index / product) is recorded;
    // anything else leaves the package standing as
    // uploaded.
    let source_kind = req.source_kind.as_deref().unwrap_or("").trim();
    let source_id = req.source_id.as_deref().unwrap_or("").trim();
    // Q1: the follow source is a standing pull from the
    // server's content — record it only when the
    // creator actually holds that source, published,
    // under the same funnel share creation uses.
    // Naming someone else's (or an unpublished) source
    // leaves the uploaded package standing as uploaded,
    // following nothing.
    let (source_kind, source_id) =
        if share_source_refreshable(&store, source_kind, source_id, &user.id) {
            (source_kind, source_id)
        } else {
            ("", "")
        };
    let password_hash = match req.password.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(pw) => qimu_core::auth::hash_password(pw).map_err(bad)?,
        None => String::new(),
    };
    let fingerprint = if source_kind.is_empty() {
        String::new()
    } else {
        store.share_source_fingerprint(source_kind, source_id)
    };
    store
        .set_link_share_options(
            &token_hash,
            &password_hash,
            source_kind,
            source_id,
            &fingerprint,
        )
        .map_err(bad)?;
    // Lazy expiry sweep (DESIGN §3): creation keeps the
    // table clean without a background job.
    let _ = store.sweep_expired_link_shares();
    Ok(Json(json!({
        "link": format!("qimu://s/{token}"),
        "owner_id": user.id,
        // A recorded follow source means the server refresh
        // sweep owns this package; the client must not also
        // track it for local sync (92165bde audit).
        "server_follow": !source_kind.is_empty(),
        "token": token,
        "expires_ms": expires_ms,
        "has_password": !password_hash.is_empty(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct LinkTokenReq {
    token: String,
    password: Option<String>,
    transfer: Option<bool>,
}

/// Shared lookup for resolve / claim: extract the token,
/// hash it, load the row, and enforce expiry (an expired
/// link is deleted on first touch and answers as expired,
/// DESIGN §3).
pub(crate) fn live_link_share(
    store: &Store,
    raw: &str,
    password: &str,
) -> Result<(String, Value), (StatusCode, Json<Value>)> {
    let token = link_token_of(raw).ok_or_else(|| bad("链接无效"))?;
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let share = store
        .get_link_share(&token_hash)
        .map_err(bad)?
        .ok_or_else(|| bad("链接无效或已被删除"))?;
    if share["expires_ms"].as_i64().unwrap_or(0) > 0
        && share["expires_ms"].as_i64().unwrap_or(0) <= qimu_core::auth::now_ms()
    {
        let _ = store.delete_link_share(&token_hash);
        return Err(bad("分享已过期"));
    }
    // Optional acquisition password (share architecture,
    // 2026-12-15): the token alone no longer opens a
    // password-carrying link.
    if !store
        .link_share_password_ok(&token_hash, password)
        .map_err(bad)?
    {
        return Err(bad(if password.is_empty() {
            "该分享需要密码，请输入分享密码"
        } else {
            "分享密码不正确"
        }));
    }
    let (fresh, _changed) = refresh_link_share(&store, &token_hash);
    Ok((token, fresh.unwrap_or(share)))
}

/// Follow-latest refresh of one link share's server
/// package (share architecture 2026-12-15, tail D
/// sweep): a link recorded against a
/// server-presentable source advances to the source's
/// latest, and recorded claimers get the share_update
/// push (core's update seat). A vanished source, an
/// expired link, or an unmoved fingerprint leaves the
/// standing package. Returns (row as it now stands,
/// whether the package actually changed).
pub(crate) fn refresh_link_share(
    store: &Store,
    token_hash: &str,
) -> (Option<Value>, bool) {
    let Ok(Some(share)) = store.get_link_share(token_hash) else {
        return (None, false);
    };
    if share["expires_ms"].as_i64().unwrap_or(0) > 0
        && share["expires_ms"].as_i64().unwrap_or(0) <= qimu_core::auth::now_ms()
    {
        return (Some(share), false);
    }
    let source_kind = share["source_kind"].as_str().unwrap_or("");
    let source_id = share["source_id"].as_str().unwrap_or("");
    if source_kind.is_empty() || source_id.is_empty() {
        return (Some(share), false);
    }
    // Q1: same refresh seat rule as identity shares —
    // no advancing from an unpublished source or one
    // the link's creator no longer holds.
    if !share_source_refreshable(
        store,
        source_kind,
        source_id,
        share["from_user"].as_str().unwrap_or(""),
    ) {
        return (Some(share), false);
    }
    let fingerprint = store.share_source_fingerprint(source_kind, source_id);
    if fingerprint.is_empty()
        || fingerprint == share["source_fingerprint"].as_str().unwrap_or("")
    {
        return (Some(share), false);
    }
    let bytes = match store.share_deck_bytes(source_kind, source_id) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return (Some(share), false),
        Err(e) => {
            eprintln!("[qimu-server] link share snapshot refresh assembly failed, standing package kept: {e}");
            return (Some(share), false);
        }
    };
    let file_hash = match store.put_pptx(&bytes) {
        Ok(file_hash) => file_hash,
        Err(e) => {
            eprintln!("[qimu-server] link share snapshot refresh store failed, standing package kept: {e}");
            return (Some(share), false);
        }
    };
    let changed = store
        .update_link_share_package(
            token_hash,
            &file_hash,
            bytes.len() as i64,
            &fingerprint,
        )
        .unwrap_or(false);
    if changed {
        wake_notifications();
    }
    let fresh = store.get_link_share(token_hash).ok().flatten();
    (fresh.or(Some(share)), changed)
}

/// Per-device progress is independent of the statistics installation identifier.
pub(crate) fn device_id_of(store: &Store, headers: &HeaderMap) -> String {
    bearer_token(headers)
        .and_then(|token| store.session_by_token(&token).ok().flatten())
        .and_then(|session| session.device_id)
        .unwrap_or_default()
}

pub(crate) fn link_delivered_of(
    store: &Store,
    headers: &HeaderMap,
    token_hash: &str,
    user_id: &str,
) -> qimu_core::store::SResult<Option<String>> {
    store.link_claim_delivered(token_hash, user_id, &device_id_of(store, headers))
}

/// Resolve a true link to its summary (DESIGN §2): the
/// token is the credential; any named org member holding
/// it may resolve. Nothing is recorded — possession is
/// the whole grant, and claiming is the download itself.
pub(crate) async fn sync_link_source(
    State(st): State<St>, headers: HeaderMap, Json(req): Json<Value>,
) -> Api<Value> {
    let user=auth(&st,&headers)?;
    let hash=req["hash"].as_str().ok_or_else(||bad("缺少分享标识"))?;
    let revoke=req["revoke"]==true;
    let package=if revoke {None} else {
        let bytes=match req["transfer_id"].as_str(){
            Some(id)=>read_completed_transfer(&st,&user.id,id).map_err(bad)?,
            None=>b64d(req["data_base64"].as_str().unwrap_or_default())?,
        };
        if bytes.is_empty()||bytes.len()>LINK_SHARE_MAX_BYTES{return Err(bad("分享包大小异常"))}
        let package=qimu_core::pptx::Package::load(&bytes).map_err(|e|bad(e.to_string()))?;
        if !qimu_core::pptx::structural_errors(&package).is_empty(){return Err(bad("分享包结构异常"))}
        Some(bytes)
    };
    let store=st.store.lock().unwrap();
    let Some(link)=store.get_link_share(hash).map_err(bad)? else{return Ok(Json(json!({"gone":true})))};
    if link["from_user"]!=user.id{return Err(forbidden())}
    let expiry=link["expires_ms"].as_i64().unwrap_or(0);
    if let Some(bytes)=package.filter(|_|expiry<=0||expiry>qimu_core::auth::now_ms()){
        // Server-follow links refresh through the sweep, not
        // the client: answer gone so a client that tracked
        // one (created before server_follow was reported)
        // drops its tracking row instead of re-uploading
        // into a forbidden every sync tick. The link itself
        // stands; only a revoke deletes it.
        if !link["source_kind"].as_str().unwrap_or_default().is_empty(){
            return Ok(Json(json!({"gone":true})));
        }
        if link["kind"]!="deck"{return Err(forbidden())}
        let file=store.put_pptx(&bytes).map_err(bad)?;
        store.update_link_share_package(hash,&file,bytes.len() as i64,&file).map_err(bad)?;
        return Ok(Json(json!({"ok":true})))
    }
    store.delete_link_share(hash).map_err(bad)?;
    drop(store);
    revoke_source_transfers(&st,"link_share",hash,None);
    Ok(Json(json!({"gone":true})))
}

pub(crate) async fn resolve_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkTokenReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_token, share) =
        live_link_share(&store, &req.token, req.password.as_deref().unwrap_or(""))?;
    Ok(Json(json!({
        "share": {
            "title": share["title"],
            "kind": share["kind"],
            "note": share["note"],
            "from_name": share["from_name"],
            "size": share["size"],
            "created_ms": share["created_ms"],
            "expires_ms": share["expires_ms"],
            "has_password": share["has_password"],
            "updated_ms": share["updated_ms"],
        }
    })))
}

/// Claim a true link: download the package (DESIGN §2).
/// The client lands it through its local import pipeline,
/// the same door a pasted file link takes.
pub(crate) async fn claim_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkTokenReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (token, share) =
        live_link_share(&store, &req.token, req.password.as_deref().unwrap_or(""))?;
    // Register the claimer (the follow-latest push's
    // addressee) WITHOUT advancing the delivery
    // cursor (T5 安全修复): the cursor moves only
    // when the client acks a landed download
    // (claim-ack below), so cancelling or failing
    // this download never loses the package — the
    // next claim / claim-update offers it again.
    // An existing cursor (re-claim by token) stands.
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let device_id = device_id_of(&store, &headers);
    let standing = link_delivered_of(&store, &headers, &token_hash, &user.id)
        .ok()
        .flatten()
        .unwrap_or_default();
    let _ = store.claim_link_share_record(
        &token_hash,
        &user.id,
        &device_id,
        &standing,
    );
    let bytes = store
        .file_get(share["file_hash"].as_str().unwrap_or(""))
        .map_err(bad)?;
    let (transfer, data_base64) = transfer_or_b64(
        &st,
        &user.id,
        "share_claim",
        "link_share",
        &token_hash,
        &bytes,
        req.transfer.unwrap_or(false),
    );
    Ok(Json(json!({
        "title": share["title"],
        "kind": share["kind"],
        "file_name": share["file_name"],
        "data_base64": data_base64,
        "transfer": transfer,
        "ref_id": token_hash,
        "file_hash": share["file_hash"],
    })))
}

#[derive(Deserialize)]
pub(crate) struct LinkUpdateClaimReq {
    ref_id: String,
    transfer: Option<bool>,
}

/// POST /v1/link-shares/claim-update — the saved
/// copy's auto-update door (tail D). A recorded
/// claimer (they presented link + password at the
/// first claim and saved the copy) fetches the
/// follow-latest package by identity alone: no link
/// re-paste, no password re-ask. The notification's
/// ref_id names the link; only a claimer of THAT
/// link may use it, and each new package is
/// delivered exactly once PER DEVICE (old-tail T6)
/// once the client acks the landed download
/// (claim-ack; T5 安全修复 — claiming alone never
/// advances the cursor, so a cancelled/failed
/// download is offered again):
/// the same account's other machines keep their own
/// cursor, so the first machine to claim never
/// consumes the update for the rest, and a machine
/// that was offline claims it when it returns.
/// The client lands the new package through its
/// import pipeline as a fresh copy — the copy the
/// user already edits is never overwritten (each
/// side edits its own library).
pub(crate) async fn claim_link_share_update(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkUpdateClaimReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let token_hash = req.ref_id.trim();
    let delivered = link_delivered_of(&store, &headers, token_hash, &user.id)
        .map_err(bad)?
        .ok_or_else(|| forbidden())?;
    let (share, _changed) = refresh_link_share(&store, token_hash);
    let share = share.ok_or_else(|| bad("链接无效或已被删除"))?;
    if share["expires_ms"].as_i64().unwrap_or(0) > 0
        && share["expires_ms"].as_i64().unwrap_or(0) <= qimu_core::auth::now_ms()
    {
        let _ = store.delete_link_share(token_hash);
        return Err(bad("分享已过期"));
    }
    let file_hash = share["file_hash"].as_str().unwrap_or("");
    if file_hash == delivered {
        return Ok(Json(json!({ "updated": false, "title": share["title"] })));
    }
    let bytes = store.file_get(file_hash).map_err(bad)?;
    // No cursor advance here (T5 安全修复): the
    // package is only offered; claim-ack after the
    // client's landed download moves the cursor.
    // Cancel/failure leaves `delivered` standing, so
    // the next claim-update offers the same package.
    let (transfer, data_base64) = transfer_or_b64(
        &st,
        &user.id,
        "share_claim",
        "link_share",
        token_hash,
        &bytes,
        req.transfer.unwrap_or(false),
    );
    Ok(Json(json!({
        "updated": true,
        "title": share["title"],
        "kind": share["kind"],
        "file_name": share["file_name"],
        "data_base64": data_base64,
        "transfer": transfer,
        "ref_id": token_hash,
        "file_hash": file_hash,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LinkClaimAckReq {
    ref_id: String,
    file_hash: String,
}

/// POST /v1/link-shares/claim-ack — the landed-
/// download acknowledgement (T5 安全修复): only
/// now does this device's delivery cursor advance
/// to the acked package. Claiming (claim /
/// claim-update) merely offers the package; a
/// cancelled or failed download never acks, so the
/// new version is offered again instead of being
/// silently consumed. Only a recorded claimer of
/// THAT link may ack, and only while the link
/// stands unexpired; acking an older package than
/// the standing one is honest (the package advanced
/// mid-download) — the next claim-update then
/// offers the newer one.
pub(crate) async fn ack_link_share_claim(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkClaimAckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let token_hash = req.ref_id.trim();
    let file_hash = req.file_hash.trim();
    if file_hash.is_empty() {
        return Err(bad("file_hash 为空"));
    }
    let device_id = device_id_of(&store, &headers);
    if link_delivered_of(&store, &headers, token_hash, &user.id)
        .map_err(bad)?
        .is_none()
    {
        return Err(forbidden());
    }
    let share = store
        .get_link_share(token_hash)
        .map_err(bad)?
        .ok_or_else(|| bad("链接无效或已被删除"))?;
    if share["expires_ms"].as_i64().unwrap_or(0) > 0
        && share["expires_ms"].as_i64().unwrap_or(0) <= qimu_core::auth::now_ms()
    {
        let _ = store.delete_link_share(token_hash);
        drop(store);
        revoke_source_transfers(&st, "link_share", token_hash, None);
        return Err(bad("分享已过期"));
    }
    store
        .claim_link_share_record(token_hash, &user.id, &device_id, file_hash)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct SaveLibraryReq {
    item_kind: String, // showroom only, for now
    item_id: String,
    folder: Option<String>,
}

/// Save a showroom item into my library — the same library entry
/// the share-accept path creates, for items that reached me
/// through the plaza or a group space rather than an inbox share
/// (the deck detail's 保存到我的库 button). The access gate is
/// the showroom access funnel, identical to share creation and
/// item export: anything I may open, I may save. Idempotent —
/// an existing entry is returned unchanged.
pub(crate) async fn save_to_library(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SaveLibraryReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if req.item_kind != "showroom" {
        return Err(bad("item_kind 只能是 showroom"));
    }
    let store = st.store.lock().unwrap();
    let item = store
        .get_showroom(&req.item_id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    if !store.showroom_item_access(&user, &item).map_err(bad)? {
        return Err(forbidden());
    }
    // A legacy-anchored item (no canonical index) can
    // never be opened from the library; refuse instead
    // of planting a dead entry (audit S1).
    if item.canon_index_id.is_none() {
        return Err(bad("演示缺少发布索引，无法保存到我的库"));
    }
    if let Some(e) = store
        .list_library(&user.id)
        .map_err(bad)?
        .iter()
        .find(|e| e["item_kind"] == "showroom" && e["item_id"] == req.item_id)
    {
        return Ok(Json(json!({ "library_id": e["id"] })));
    }
    let lib_id = store
        .add_library_entry(
            &user.id,
            "showroom",
            &item.id,
            &item.title,
            req.folder.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "library_id": lib_id })))
}

pub(crate) async fn list_library(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let entries = store.list_library(&user.id).map_err(bad)?;
    Ok(Json(json!({ "entries": entries })))
}

pub(crate) async fn remove_library_entry(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store.remove_library_entry(&id, &user.id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// The decided export material behind one showroom item, with the
/// source reference naming the anchor the deck is assembled
/// from (lines SR1-a/SR1-c). A canon-anchored item exports
/// the presentation its canonical pin board resolves through
/// the unified chain — literally the read the published face
/// serves, at the chain's default landing (no requested
/// language: the base-language order steers, exactly as the
/// publish freeze read it). Legacy-anchored items no longer
/// export: their arm was retired with the pin stack (line
/// R6, ruling D6).

pub(crate) fn showroom_export_material(
    store: &Store,
    item: &ShowroomRec,
    language: Option<&str>,
) -> Result<
    (qimu_core::frozen_manifest::ExportMaterial, SourceRef),
    (StatusCode, Json<Value>),
> {
    let Some(canon_index_id) = &item.canon_index_id else {
        return Err(bad("演示缺少发布索引，无法导出"));
    };
    // Explicit material, decided in this lock
    // (fix-forward 310cc53b A-D4): entry resolution
    // and the frozen/entries decision — including
    // capturing the frozen manifest material — all
    // happen under the caller's one store lock, and
    // assembly consumes the variant without
    // re-checking the strategy under a second lock.
    // A strategy flip between here and assembly
    // therefore cannot swap resolved entries for
    // the manifest or the reverse. An empty
    // language means no requested language, exactly
    // as on the local leg (C-D4) — never a literal
    // "" lookup.
    let language = language.filter(|s| !s.is_empty());
    let entries = store
        .read_showroom_canon_entries(
            canon_index_id,
            item.canon_commit_id.as_deref(),
            language,
        )
        .map_err(bad)?;
    let material = store
        .decide_export_material(canon_index_id, entries)
        .map_err(bad)?;
    let source = SourceRef {
        index_id: canon_index_id.clone(),
        branch: "main".to_string(),
        commit_id: item.canon_commit_id.clone().unwrap_or_default(),
        tag: None,
    };
    Ok((material, source))
}

/// Export a showroom item's deck at item level: live item + (source
/// group visible OR item shared to me / in my library / mine).
/// Named sessions only (user ruling 2026-12-20 01:38: guests
/// get zero server content), so the export door refuses
/// guest sessions and tokenless requests alike.
pub(crate) async fn export_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    showroom_pptx_request(st, headers, id, req, false).await
}

pub(crate) async fn estimate_showroom_pptx(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    showroom_pptx_request(st, headers, id, req, true).await
}

async fn showroom_pptx_request(
    st: St,
    headers: HeaderMap,
    id: String,
    req: ExportReq,
    estimate_only: bool,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let image_quality = parse_image_quality(req.image_quality.as_ref())?;
    let estimate_slot = reserve_pptx_estimate(estimate_only, &user.id)?;
    let estimate_cancel = estimate_slot.as_ref().map(|g| g.cancel.clone());
    let _cancel_on_drop = estimate_cancel.clone().map(EstimateCancelOnDrop);
    let handle = tokio::task::spawn_blocking(move || {
        // Keep the permit in the worker, not the HTTP future, so a disconnected
        // requester can't leave an uncounted blocking job behind.
        let estimate_slot = estimate_slot;
        let (material, source) = {
            let store = st.store.lock().unwrap();
            let item = store
                .get_showroom(&id)
                .map_err(bad)?
                .ok_or_else(not_found)?;
            if !store.showroom_item_access(&user, &item).map_err(bad)? {
                return Err(not_found());
            }
            showroom_export_material(&store, &item, req.language.as_deref())?
        };
        let kind = req.kind.as_deref().unwrap_or("personal");
        let include_notes = req.include_notes.unwrap_or(false);
        check_estimate_cancelled(&estimate_slot)?;
        if estimate_only {
            return estimate_export_canon(
                &st, Some(&user), material, Some(source), kind, include_notes, req.keep_layouts, image_quality,
            );
        }
        let (deck, manifest, page_count, degraded, safety) = build_export_canon(
            &st,
            Some(&user),
            material,
            Some(source),
            kind,
            include_notes,
            req.keep_layouts,
            image_quality,
        )?;
        Ok(Json(json!({
            "page_count": page_count,
            "manifest": manifest,
            "image_quality_degraded": degraded,
            "safety_kept_reasons": safety,
            "keep_layouts_applied": req.keep_layouts,
            "image_quality_applied": image_quality_key(image_quality)?,
            "data_base64": b64e(&deck),
        })))
    });
    await_export_worker(estimate_only, estimate_cancel, handle).await?
}

/// Convert an assembled deck PPTX to PDF in-process (qimu-render's
/// `export_pdf`: the same `pdf_options` + `deckcraft_pdf::export`
/// the deckcraft-cli `run --export` subprocess wrapped, with the
/// params JSON built identically). `form` picks the file.export
/// layout — "slides" (one slide per page), "handout" (6 slides per
/// sheet), "notes" (slide + speaker notes per page); `page`
/// restricts the export to one 0-based deck page. textLayer is
/// pinned on: the PDF carries a real (invisible) text layer over
/// the rasterised slide artwork, so text stays selectable/
/// searchable — the artwork itself is raster at file.export's
/// default 200 dpi, not vector paths (deckcraft-pdf's own model;
/// tools/verify_pdf_export.py is the CI-side evidence gate for
/// exactly this distinction). The exporter's TextLoss now arrives
/// as structured data instead of a subprocess stderr line; the net
/// effect is unchanged — the export fails and says what would be
/// lost.
pub(crate) fn deck_to_pdf(deck: &[u8], form: &str, page: Option<usize>) -> Result<Vec<u8>, String> {
    let bytes = qimu_render::export_pdf(deck, form, page, true).map_err(|e| match e {
        qimu_render::PdfFail::TextLoss { count, sample } => {
            format!("PDF 导出失败：{count} 处文字无法写入文本层（示例：{sample}）")
        }
        qimu_render::PdfFail::Other(msg) => format!("PDF 导出失败：{msg}"),
    })?;
    if bytes.is_empty() {
        return Err("DeckCraft 导出未产出 PDF".into());
    }
    Ok(bytes)
}

#[derive(Deserialize)]
pub(crate) struct PdfExportReq {
    language: Option<String>,
    kind: Option<String>,
    form: Option<String>,
    page: Option<usize>,
    include_notes: Option<bool>,
    #[serde(default)]
    image_quality: Option<Value>,
}

/// Export a showroom item's deck as PDF (Q21): the same access funnel
/// as export_showroom (named users by item access; guests
/// refused, ruling 2026-12-20 01:38), then
/// the assembled deck goes through DeckCraft file.export. `form`:
/// "slides" (default) | "handout" | "notes"; `page`: one 0-based
/// deck-global page instead of the whole deck. Coexists with the
/// PPTX export — build_export is shared, neither path touches the
/// other's output.
pub(crate) async fn export_showroom_pdf(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PdfExportReq>,
) -> Api<Value> {
    let form = match req.form.as_deref().unwrap_or("slides") {
        f @ ("slides" | "handout" | "notes") => f.to_string(),
        other => return Err(bad(format!("未知 PDF 版式：{other}"))),
    };
    let user = auth(&st, &headers)?;
    // The notes form is pointless without the speaker scripts written
    // back into the deck's notes pages, so it implies include_notes.
    let include_notes = req.include_notes.unwrap_or(form == "notes");
    let kind = req.kind.clone().unwrap_or_else(|| "personal".to_string());
    let language = req.language.clone();
    let image_quality_raw = req.image_quality.clone();
    let pdf_form = form.clone();
    let page_opt = req.page;
    let (pdf, page_count, degraded, image_quality_applied) =
        tokio::task::spawn_blocking(
            move || -> Result<(Vec<u8>, i64, usize, &'static str), (StatusCode, Json<Value>)> {
            // Access, entry resolution, the frozen/entries
            // decision and the frozen material capture all
            // run under this one store lock, off the async
            // thread (A-D4); assembly then consumes the
            // decided variant without re-checking strategy.
            let (material, source) = {
                let store = st.store.lock().unwrap();
                let item = store
                    .get_showroom(&id)
                    .map_err(bad)?
                    .ok_or_else(|| not_found())?;
                if !store.showroom_item_access(&user, &item).map_err(bad)? {
                    return Err(not_found());
                }
                showroom_export_material(&store, &item, language.as_deref())?
            };
            let image_quality = parse_image_quality(image_quality_raw.as_ref())?;
            let (deck, _manifest, page_count, degraded, _safety) = build_export_canon(
                &st,
                Some(&user),
                material,
                Some(source),
                &kind,
                include_notes,
                false,
                image_quality,
            )?;
            if let Some(p) = page_opt {
                if (p as i64) >= page_count {
                    return Err(bad("页码超出演示稿页数"));
                }
            }
            let pdf = deck_to_pdf(&deck, &pdf_form, page_opt).map_err(bad)?;
            // The tier actually applied to the source deck,
            // resolved in here (after the access check) and
            // carried out for the response below.
            let image_quality_applied = image_quality_key(image_quality)?;
            Ok((pdf, page_count, degraded, image_quality_applied))
        },
    )
    .await
    .map_err(|e| bad(e.to_string()))??;
    Ok(Json(json!({
        "page_count": if req.page.is_some() { 1 } else { page_count },
        "form": form,
        // Honest PDF quality semantics: the tier is applied to
        // the source PPTX images before rendering; the PDF
        // itself is rasterised slide artwork at the renderer's
        // default ~200 dpi, so a 220 tier cannot make the PDF
        // sharper than that raster, and `image_quality_degraded`
        // counts previously-compressed images in the source
        // deck, not a PDF-side measurement.
        "image_quality_degraded": degraded,
        "image_quality_applied": image_quality_applied,
        "pdf_raster_dpi": 200,
        "image_quality_note": "图片品质档作用于渲染前的 PPTX 图片；PDF 为约 200 dpi 光栅渲染，档位不改变 PDF 本身的渲染分辨率",
        "data_base64": b64e(&pdf),
    })))
}

#[cfg(test)]
mod share_route_tests {
    use super::*;
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;
    use qimu_core::store::Store;

    /// One slide package in the client scaffold's shape
    /// (line SR1-c's page_package, part for part): a valid
    /// one-slide deck the canonical assembly can load.
        fn page_package(text: &str) -> Vec<u8> {
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        );
        let parts: Vec<(&str, &str)> = vec![
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
            ),
            (
                "ppt/presentation.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            ("ppt/slides/slide1.xml", &slide),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#,
            ),
            (
                // The minimal body-placeholder notes page
                // (the shape set_notes_text_or_create builds):
                // the export funnel's best-effort notes writer
                // fills an existing page like this one and
                // never creates one.
                "ppt/notesSlides/notesSlide1.xml",
                r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/></p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#,
            ),
            (
                "ppt/notesSlides/_rels/notesSlide1.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slideLayouts/slideLayout1.xml",
                r#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
            ),
            (
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slideMasters/slideMaster1.xml",
                r#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
            ),
            (
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
            ),
            (
                "ppt/theme/theme1.xml",
                r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#,
            ),
        ];
        let mut pkg = qimu_core::pptx::Package {
            parts: std::collections::BTreeMap::new(),
        };
        for (name, body) in &parts {
            pkg.parts.insert(name.to_string(), body.as_bytes().to_vec());
        }
        pkg.to_bytes().unwrap()
    }


    /// Server fixture for the share value domain (line
    /// SR3-d): a fresh store, one group, a super user (the
    /// sharer), two members with no grants at all (the
    /// receiver and a bystander), one canonical index with
    /// a two-page formal version committed and pinned, and
    /// one live org_public showroom item anchored on it.
    /// Returns (state, group_id, root token, bob token,
    /// carol token, bob id, canonical index id, item id).
    #[allow(clippy::too_many_arguments)]
    fn fixture(
        tag: &str,
    ) -> (St, String, String, String, String, String, String, String) {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-share-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        let group = store.create_group("工作组").unwrap();
        let root_user = store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        store
            .create_user("carol", "Carol", "test-password", None, "member")
            .unwrap();
        let (root_token, _) = store.login("root", "test-password").unwrap();
        let (bob_token, _) = store.login("bob", "test-password").unwrap();
        let (carol_token, _) = store.login("carol", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            shutdown: shutdown_tx,
            migration: MigHub {
                sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
                notify: tokio::sync::Notify::new(),
            },
            stats_last: std::sync::Mutex::new(None),
            storage_apply_error: std::sync::Mutex::new(None),
            storage_migration: std::sync::Mutex::new(None),
            http_port: std::sync::atomic::AtomicU16::new(8730),
        });
        // The canonical content, built through core exactly
        // as the canonical faces build it.
        let (index_id, item_id) = {
            let mut store = st.store.lock().unwrap();
            let module = store.create_module_record("模块甲", "").unwrap();
            let draft = store
                .create_module_version(&module.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("分享甲页"),
                    "fp-share-a",
                    "分享甲页",
                    "",
                    "",
                )
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("分享乙页"),
                    "fp-share-b",
                    "分享乙页",
                    "",
                    "",
                )
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Patch)
                .unwrap();
            let index = store
                .create_module_index_in_group("分享索引", &group.id, "")
                .unwrap();
            let entry = ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: "zh".to_string(),
                policy_json: "{\"mode\":\"fixed\"}".to_string(),
                entry_json: serde_json::json!({
                    "entry_id": "e-share",
                    "module_id": module.id,
                    "version_id": formal.id,
                })
                .to_string(),
            };
            let commit = store
                .commit_module_index_entries(&index.id, "main", "root", "c1", &[entry])
                .unwrap();
            store.set_module_index_pins(&index.id, &commit).unwrap();
            let item = store
                .insert_showroom_canonical(
                    "分享演示",
                    "",
                    &index.id,
                    &commit,
                    &root_user.id,
                    "live",
                    None,
                    "org_public",
                )
                .unwrap();
            (index.id, item.id)
        };
        (
            st,
            group.id,
            root_token,
            bob_token,
            carol_token,
            bob.id,
            index_id,
            item_id,
        )
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    /// Legacy upload-intent compatibility (2026-12-20
    /// upload model): the four intents are abolished and
    /// every upload is submit-new-version, so an old
    /// client's `upload_intent` / `target_module_id` is
    /// received but ignored — an update/reference intent
    /// naming no target, and even an unknown spelling,
    /// must be accepted into review exactly like a
    /// current client's intent-free package, never
    /// refused. The submitter here is the super admin:
    /// approval is universal under the new model, so the
    /// package still lands in the pending queue.
    #[tokio::test]
    async fn legacy_upload_intent_is_ignored_never_refused() {
        let (st, _group, root_token, _bob_token, _carol_token, _bob_id, _index_id, _item_id) =
            fixture("intent-compat");
        let body = |intent: Option<&str>, source: &str| {
            let mut v = json!({
                "title": "旧客户端提交",
                "source_index_id": source,
                "manifest": {
                    "format": 2,
                    "index_name": "落地索引",
                    "commit": {
                        "branch": "main",
                        "message": "",
                        "entries": [{
                            "version_id": "v-1",
                            "language": "zh",
                            "policy_json": "{\"mode\":\"locked\"}",
                            "entry_json": "{}"
                        }]
                    },
                    "modules": [{ "id": "m-1", "name": "模块甲", "description": "" }],
                    "versions": [{
                        "id": "v-1",
                        "module_id": "m-1",
                        "number": "1.0",
                        "created_ms": 1,
                        "groups": [{ "language": "zh", "pages": [] }]
                    }]
                },
                "files": {}
            });
            if let Some(intent) = intent {
                v["upload_intent"] = json!(intent);
            }
            v
        };
        // Update/reference intents without a target, an
        // unknown spelling, and no intent at all: all four
        // enter review; none is refused for its intent.
        for (intent, source) in [
            (Some("update_existing_module"), "src-intent-1"),
            (Some("reference_standard_module"), "src-intent-2"),
            (Some("some_future_spelling"), "src-intent-3"),
            (None, "src-intent-4"),
        ] {
            let req: SubmissionReq =
                serde_json::from_value(body(intent, source)).unwrap();
            let Json(rec) = create_submission(
                State(st.clone()),
                headers(&root_token),
                Json(req),
            )
            .await
            .unwrap_or_else(|_| panic!("intent {intent:?} must be accepted"));
            assert_eq!(rec["state"], "pending_admin", "intent {intent:?}");
        }
    }


    /// Fix-forward 310cc53b A-D2/C-D2: a landed submission
    /// reports the showroom row's real publication state on
    /// BOTH faces. An administrator takedown writes `down`
    /// and must read `removed` (never `offline`); `rejected`
    /// is not a takedown and must not read `removed`; the
    /// detail door injects the same field the list does.
    #[tokio::test]
    async fn landed_submission_publication_state_follows_takedown_on_list_and_detail() {
        let (st, _group, root_token, _bob, _carol, _bob_id, index_id, item_id) =
            fixture("publication-state");
        let sub_id = "sub-publication-state".to_string();
        {
            let store = st.store.lock().unwrap();
            let root = store
                .list_users()
                .unwrap()
                .into_iter()
                .find(|u| u.role == "super")
                .unwrap();
            let rec = SubmissionRec {
                id: sub_id.clone(),
                title: "上架状态投稿".to_string(),
                intro: String::new(),
                submitter_id: root.id.clone(),
                submitter_name: root.display_name.clone(),
                state: "landed".to_string(),
                note: String::new(),
                review_note: String::new(),
                reviewed_by: String::new(),
                reviewed_ms: 0,
                created_ms: qimu_core::auth::now_ms(),
                supersedes: None,
                source_index_id: None,
                landed_index_id: Some(index_id.clone()),
                landed_showroom_id: Some(item_id.clone()),
                entry_count: 1,
                page_count: 2,
                land_error: String::new(),
                folder_id: None,
                folder_name: String::new(),
                scope: "org_public".to_string(),
                source_server: String::new(),
                publish_strategy: "latest".to_string(),
            };
            store.insert_submission(&rec, "{}").unwrap();
        }
        let list_state = |st: St, token: String| async move {
            let mut q = HashMap::new();
            q.insert("mine".to_string(), "1".to_string());
            let Json(value) =
                list_submissions(State(st), headers(&token), Query(q))
                    .await
                    .unwrap();
            value["items"][0]["publication_state"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        let detail_state = |st: St, token: String, id: String| async move {
            let Json(value) = submission_manifest_view(
                State(st),
                headers(&token),
                Path(id),
            )
            .await
            .unwrap();
            value["submission"]["publication_state"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        // Live after landing, on both faces.
        assert_eq!(
            list_state(st.clone(), root_token.clone()).await,
            "live"
        );
        assert_eq!(
            detail_state(st.clone(), root_token.clone(), sub_id.clone()).await,
            "live"
        );
        // Administrator takedown: `down` reads `removed`.
        {
            let store = st.store.lock().unwrap();
            store.takedown_showroom(&item_id).unwrap();
        }
        assert_eq!(
            list_state(st.clone(), root_token.clone()).await,
            "removed"
        );
        assert_eq!(
            detail_state(st.clone(), root_token.clone(), sub_id.clone()).await,
            "removed"
        );
        // `rejected` is not a takedown: never `removed`.
        {
            let store = st.store.lock().unwrap();
            store.set_showroom_state(&item_id, "rejected").unwrap();
        }
        assert_eq!(
            list_state(st.clone(), root_token.clone()).await,
            "rejected"
        );
        // Trashed row and missing row are their own values,
        // not a plain `offline`.
        {
            let store = st.store.lock().unwrap();
            store.set_showroom_state(&item_id, "live").unwrap();
            store
                .trash_add("showroom", &item_id, "分享演示", "", "")
                .unwrap();
            assert_eq!(
                publication_state(&store, &item_id).unwrap(),
                "trashed"
            );
            assert_eq!(
                publication_state(&store, "showroom-no-such-row").unwrap(),
                "missing"
            );
        }
        let dir = st.data_dir.clone();
        drop(st);
        let _ = std::fs::remove_dir_all(dir);
    }

    async fn create_share_h(
        st: &St,
        token: &str,
        item_kind: &str,
        item_id: &str,
        target_id: &str,
    ) -> Result<Value, (StatusCode, Json<Value>)> {
        let Json(value) = create_share(
            State(st.clone()),
            headers(token),
            Json(ShareReq {
                item_kind: item_kind.to_string(),
                item_id: item_id.to_string(),
                target_kind: "user".to_string(),
                target_id: target_id.to_string(),
                note: None,
                valid_days: None,
                password: None,
            }),
        )
        .await?;
        Ok(value)
    }

    #[tokio::test]
    async fn pptx_estimates_obey_export_access_and_measure_the_actual_package() {
        let (st, _, root, _, carol, _, index_id, item_id) = fixture("pptx-estimate");
        let request = || Json(ExportReq {
            keep_layouts: false,
            language: None,
            kind: Some("company".to_string()),
            include_notes: Some(true),
            image_quality: Some(json!("150")),
        });
        assert!(
            crate::routes_module_indexes::estimate_module_index_h(
                State(st.clone()), headers(&carol), Path(index_id.clone()), None,
            ).await.is_err()
        );
        let index_request = || Some(Json(serde_json::from_value(json!({
            "pins": true, "language": "zh", "image_quality": "150"
        })).unwrap()));
        let Json(index_estimate) = crate::routes_module_indexes::estimate_module_index_h(
            State(st.clone()), headers(&root), Path(index_id.clone()), index_request(),
        ).await.unwrap();
        let Json(index_export) = crate::routes_module_indexes::export_module_index_h(
            State(st.clone()), headers(&root), Path(index_id), index_request(),
        ).await.unwrap();
        assert!(index_estimate.get("snapshot").is_none());
        assert_eq!(index_export["snapshot"]["entries"][0]["language"], "zh");
        let Json(showroom_estimate) = estimate_showroom_pptx(
            State(st.clone()), headers(&root), Path(item_id.clone()), request(),
        ).await.unwrap();
        let Json(showroom_export) = export_showroom(
            State(st.clone()), headers(&root), Path(item_id), request(),
        ).await.unwrap();
        for (label, preview, export) in [
            ("index", index_estimate, index_export),
            ("showroom", showroom_estimate, showroom_export),
        ] {
            assert!(preview.get("data_base64").is_none());
            let bytes = b64d(export["data_base64"].as_str().unwrap()).unwrap();
            let original = preview["estimate"]["original_bytes"].as_u64().unwrap();
            let estimate = preview["estimate"]["estimated_bytes"].as_u64().unwrap();
            assert_eq!(estimate, original, "{label}");
            // Byte-exact, no tolerance: the estimate runs the same
            // assembly + manifest embed as the export (fresh deck
            // ID / timestamp / fingerprints, all fixed-length), and
            // the package ZIP is stored uncompressed with DOS-epoch
            // timestamps, so equal part lengths mean equal totals.
            assert_eq!(
                estimate,
                bytes.len() as u64,
                "{label}: estimate must measure the actual package"
            );
            assert_eq!(preview["estimate"]["image_quality_degraded"], 0);
            assert_eq!(preview["image_quality_applied"], "150");
            assert_eq!(export["image_quality_applied"], "150");
            assert_eq!(export["manifest"]["image_quality"], "150");
        }
        let dir = st.data_dir.clone();
        drop(st);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The full share chain over canonical objects (line
    /// SR3-d): a canonical index and a canonical-anchored
    /// deck are shared by reference, resolved by code by
    /// another identity, accepted into that identity's
    /// library — and the deck's export gate follows the
    /// share grant. The final state carries no legacy pins
    /// and no legacy index rows.
    #[tokio::test]
    async fn canonical_shares_run_the_full_chain_without_legacy_rows() {
        let (st, _group, root_token, bob_token, carol_token, bob_id, index_id, item_id) =
            fixture("chain");

        // The bystander holds nothing: creating a share of
        // the canonical index is refused, and so is the
        // index export — she has no grant of any kind.
        assert!(
            create_share_h(&st, &carol_token, "module_index", &index_id, &bob_id)
                .await
                .is_err(),
            "a member without the index must not share it"
        );
        assert!(
            crate::routes_module_indexes::export_module_index_h(State(st.clone()), headers(&carol_token), Path(index_id.clone()), None)
                .await
                .is_err(),
            "a member without the index must not export it"
        );

        // The sharer shares both canonical objects to bob.
        let index_share = create_share_h(&st, &root_token, "module_index", &index_id, &bob_id)
            .await
            .unwrap();
        let index_code = index_share["code"].as_str().unwrap().to_string();
        let index_share_id = index_share["share_id"].as_str().unwrap().to_string();
        let deck_share = create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
            .await
            .unwrap();
        let deck_code = deck_share["code"].as_str().unwrap().to_string();
        let deck_share_id = deck_share["share_id"].as_str().unwrap().to_string();

        // A share of a canonical index that does not exist
        // is a 404, never a row.
        assert!(
            create_share_h(&st, &root_token, "module_index", "no-such-index", &bob_id)
                .await
                .is_err()
        );

        // Bob resolves both shares by their codes: the code
        // is the credential, and the resolved rows name the
        // canonical value domain.
        let Json(resolved) = resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq { code: index_code, password: None }),
        )
        .await
        .unwrap();
        assert_eq!(resolved["share"]["item_kind"], "module_index");
        assert_eq!(resolved["share"]["item_id"], index_id);
        let Json(resolved) = resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq { code: deck_code, password: None }),
        )
        .await
        .unwrap();
        assert_eq!(resolved["share"]["item_kind"], "showroom");
        assert_eq!(resolved["share"]["item_id"], item_id);

        // The bystander is not a recipient of either share
        // and has claimed nothing: accepting is refused.
        assert!(
            accept_share(
                State(st.clone()),
                headers(&carol_token),
                Path(index_share_id.clone()),
                Json(AcceptReq { folder: None }),
            )
            .await
            .is_err()
        );

        // Bob accepts both: his library now references the
        // canonical index and the canonical deck.
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(index_share_id.clone()),
            Json(AcceptReq { folder: Some("收件夹".to_string()) }),
        )
        .await
        .unwrap();
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(deck_share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .unwrap();

        // The targeted share is itself bob's export grant
        // for the index's link-form bytes: two real pages.
        let Json(exported) = crate::routes_module_indexes::export_module_index_h(
            State(st.clone()),
            headers(&bob_token),
            Path(index_id.clone()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(exported["page_count"], 2);

        // Final state: bob's library carries both canonical
        // references; the deck never grew legacy pins. (The
        // no-legacy-index-rows assertion retired with the
        // list_indexes borrow, batch 5: the chain's canonical
        // value domain is asserted on the resolved rows
        // above.)
        let store = st.store.lock().unwrap();
        let library = store.list_library(&bob_id).unwrap();
        assert!(
            library.iter().any(|e| e["item_kind"] == "module_index" && e["item_id"] == index_id),
            "bob's library must reference the canonical index: {library:?}"
        );
        assert!(
            library.iter().any(|e| e["item_kind"] == "showroom" && e["item_id"] == item_id),
            "bob's library must reference the canonical deck: {library:?}"
        );
        assert!(store.get_module_index(&index_id).unwrap().is_some());
    }

    /// Share architecture (2026-12-15): a group share
    /// lands its server snapshot at creation, carries
    /// its chosen lifetime and acquisition password on
    /// every form, the snapshot claims for a group
    /// member (not a bystander), and accepting ties the
    /// library entry to the share it follows.
    #[tokio::test]
    async fn group_share_snapshot_password_and_follow_seat() {
        let (st, _group, root_token, bob_token, carol_token, bob_id, index_id, _item_id) =
            fixture("arch");
        let team_id = {
            let store = st.store.lock().unwrap();
            let root_id = store
                .list_users()
                .unwrap()
                .iter()
                .find(|u| u.username == "root")
                .unwrap()
                .id
                .clone();
            let team = store.create_custom_group(&root_id, "项目组").unwrap();
            store.add_custom_group_member(&team, &bob_id).unwrap();
            team
        };
        let Json(created) = create_share(
            State(st.clone()),
            headers(&root_token),
            Json(ShareReq {
                item_kind: "module_index".to_string(),
                item_id: index_id.clone(),
                target_kind: "group".to_string(),
                target_id: team_id,
                note: None,
                valid_days: Some(7),
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(created["has_snapshot"], true, "group share must snapshot: {created}");
        assert!(created["expires_ms"].as_i64().unwrap() > 0);
        let code = created["code"].as_str().unwrap().to_string();
        let share_id = created["share_id"].as_str().unwrap().to_string();

        // The code alone no longer opens it.
        assert!(resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq { code: code.clone(), password: None }),
        )
        .await
        .is_err());
        assert!(resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq {
                code: code.clone(),
                password: Some("wrong".to_string()),
            }),
        )
        .await
        .is_err());
        let Json(resolved) = resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq {
                code,
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(resolved["share"]["has_snapshot"], true);
        assert_eq!(resolved["share"]["has_password"], true);

        // The snapshot package claims for the group
        // member, never for the bystander.
        let Json(snap) = claim_share_snapshot(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert!(!snap["data_base64"].as_str().unwrap().is_empty());
        assert!(claim_share_snapshot(
            State(st.clone()),
            headers(&carol_token),
            Path(share_id.clone()),
            Query(HashMap::new()),
        )
        .await
        .is_err());

        // Accepting ties the library entry to the share.
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .unwrap();
        let store = st.store.lock().unwrap();
        let library = store.list_library(&bob_id).unwrap();
        assert!(
            library.iter().any(|e| e["share_id"] == share_id.as_str()
                && !e["snapshot_hash"].as_str().unwrap_or("").is_empty()),
            "library entry must follow the share: {library:?}"
        );
    }

    /// Tail D (2026-12-15): the password gates
    /// identity-addressed inbox delivery, a saved
    /// link copy auto-claims its follow-latest package
    /// by identity exactly once, and the instant
    /// channel's wait answers by seq cursor.
    #[tokio::test]
    async fn tail_d_password_inbox_link_auto_update_and_wait() {
        let (st, _group, root_token, bob_token, carol_token, bob_id, index_id, _item_id) =
            fixture("taild");

        // A password share delivered straight to bob's
        // inbox: the card stands locked.
        let Json(created) = create_share(
            State(st.clone()),
            headers(&root_token),
            Json(ShareReq {
                item_kind: "module_index".to_string(),
                item_id: index_id.clone(),
                target_kind: "user".to_string(),
                target_id: bob_id.clone(),
                note: Some("秘密备注".to_string()),
                valid_days: None,
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .unwrap();
        let share_id = created["share_id"].as_str().unwrap().to_string();

        let Json(inbox) = list_inbox(State(st.clone()), headers(&bob_token))
            .await
            .unwrap();
        let row = inbox["shares"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == share_id.as_str())
            .expect("share must land in bob's inbox")
            .clone();
        assert_eq!(row["has_password"], true);
        assert_eq!(row["password_unlocked"], false);
        assert_eq!(row["note"], "", "locked share must not show its note");

        // Locked: accept and snapshot both refuse, and
        // a bystander cannot even try the password.
        assert!(accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .is_err());
        assert!(claim_share_snapshot(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Query(HashMap::new()),
        )
        .await
        .is_err());
        assert!(unlock_share(
            State(st.clone()),
            headers(&carol_token),
            Path(share_id.clone()),
            Json(UnlockShareReq {
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .is_err());
        // Wrong password refuses; the right one unlocks
        // for bob alone and accept proceeds.
        assert!(unlock_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(UnlockShareReq {
                password: Some("wrong".to_string()),
            }),
        )
        .await
        .is_err());
        unlock_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(UnlockShareReq {
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .unwrap();
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .unwrap();

        // Instant channel: bob's share_received notice
        // stands after seq 0, and a wait past the last
        // seq closes quietly instead of hanging.
        let Json(waited) = wait_notifications(
            State(st.clone()),
            headers(&bob_token),
            Query(std::collections::HashMap::from([
                ("since_seq".to_string(), "0".to_string()),
                ("wait_ms".to_string(), "10".to_string()),
            ])),
        )
        .await
        .unwrap();
        let items = waited["items"].as_array().unwrap();
        assert!(
            items.iter().any(|m| m["kind"] == "share_received"),
            "instant channel must carry the delivery: {waited}"
        );
        let max_seq = items.iter().map(|m| m["seq"].as_i64().unwrap_or(0)).max().unwrap();
        assert!(max_seq > 0);
        let Json(quiet) = wait_notifications(
            State(st.clone()),
            headers(&bob_token),
            Query(std::collections::HashMap::from([
                ("since_seq".to_string(), max_seq.to_string()),
                ("wait_ms".to_string(), "10".to_string()),
            ])),
        )
        .await
        .unwrap();
        assert_eq!(quiet["items"].as_array().unwrap().len(), 0);

        // Link auto-update: root mints a password link
        // over the index; bob claims it once with link
        // + password, then the follow package advances
        // and bob claims the new package by identity
        // alone, exactly once. Carol, who never
        // claimed, is refused.
        let pkg = page_package("链接页");
        let Json(link) = create_link_share(
            State(st.clone()),
            headers(&root_token),
            Json(CreateLinkShareReq {
                title: "链接分享".to_string(),
                kind: "module_index".to_string(),
                note: None,
                file_name: Some("链接分享.pptx".to_string()),
                data_base64: Some(b64e(&pkg)),
                transfer_id: None,
                valid_days: Some(0),
                password: Some("link-pw".to_string()),
                source_kind: Some("module_index".to_string()),
                source_id: Some(index_id.clone()),
            }),
        )
        .await
        .unwrap();
        let token = link["token"].as_str().unwrap().to_string();
        let Json(claimed) = claim_link_share(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkTokenReq {
                token: token.clone(),
                password: Some("link-pw".to_string()),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
        // T5: the first claim only OFFERED the package —
        // until the landed download acks, the auto door
        // offers the same package again (a cancelled or
        // failed first download never loses it).
        let Json(reoffered) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(reoffered["updated"], true);
        assert_eq!(reoffered["file_hash"], claimed["file_hash"]);
        // The client lands the first package and acks
        // (produce.rs LinkClaim); only then is the
        // cursor at the standing package.
        ack_link_share_claim(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkClaimAckReq {
                ref_id: token_hash.clone(),
                file_hash: claimed["file_hash"].as_str().unwrap().to_string(),
            }),
        )
        .await
        .unwrap();
        // Nothing new yet: the auto door answers quiet.
        let Json(none) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(none["updated"], false);
        // The follow package advances (the sweep's
        // landing seat, driven directly here).
        {
            let store = st.store.lock().unwrap();
            let bytes = page_package("链接新版页");
            let hash = store.put_pptx(&bytes).unwrap();
            assert!(store
                .update_link_share_package(&token_hash, &hash, bytes.len() as i64, "fp-new")
                .unwrap());
        }
        assert!(claim_link_share_update(
            State(st.clone()),
            headers(&carol_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .is_err());
        let Json(upd) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(upd["updated"], true);
        assert!(!upd["data_base64"].as_str().unwrap().is_empty());
        // Exactly once: the landed download acks and
        // only then the cursor advances (T5 安全修复).
        ack_link_share_claim(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkClaimAckReq {
                ref_id: token_hash.clone(),
                file_hash: upd["file_hash"].as_str().unwrap().to_string(),
            }),
        )
        .await
        .unwrap();
        let Json(again) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash,
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(again["updated"], false);
    }

    /// Old-tail T6: the same account on two machines
    /// lands a link share's new package on BOTH. The
    /// delivery cursor is per device (the business
    /// deviceId each session logged in from — both
    /// machines deliberately share one installId here,
    /// proving the statistics id no longer keys the
    /// cursor), so the first
    /// machine to claim never consumes the update for
    /// the second — including a second machine that
    /// was offline and only returns after the first
    /// already claimed — and each machine's repeat
    /// claim stays idempotent.
    #[tokio::test]
    async fn link_update_claims_per_device_same_account() {
        let (st, _group, root_token, _bob_token, carol_token, _bob_id, index_id, _item_id) =
            fixture("t6-devices");
        // Bob's two machines: same account, two
        // installations carried in at login.
        let (bob_a, bob_b) = {
            let store = st.store.lock().unwrap();
            let (a, _) = store
                .login_with_ip_carry(
                    "bob",
                    "test-password",
                    None,
                    Some(InstallCarry {
                        install_id: "inst-bob-shared",
                        app_version: "0",
                        os: "test",
                        device_id: "dev-bob-a",
                    }),
                )
                .unwrap();
            let (b, _) = store
                .login_with_ip_carry(
                    "bob",
                    "test-password",
                    None,
                    Some(InstallCarry {
                        install_id: "inst-bob-shared",
                        app_version: "0",
                        os: "test",
                        device_id: "dev-bob-b",
                    }),
                )
                .unwrap();
            (a, b)
        };
        let pkg = page_package("双机链接页");
        let Json(link) = create_link_share(
            State(st.clone()),
            headers(&root_token),
            Json(CreateLinkShareReq {
                title: "双机链接分享".to_string(),
                kind: "module_index".to_string(),
                note: None,
                file_name: Some("双机链接分享.pptx".to_string()),
                data_base64: Some(b64e(&pkg)),
                transfer_id: None,
                valid_days: Some(0),
                password: None,
                source_kind: Some("module_index".to_string()),
                source_id: Some(index_id.clone()),
            }),
        )
        .await
        .unwrap();
        let token = link["token"].as_str().unwrap().to_string();
        // Machine A makes the first claim with the link.
        let Json(claimed_a) = claim_link_share(
            State(st.clone()),
            headers(&bob_a),
            Json(LinkTokenReq {
                token: token.clone(),
                password: None,
                transfer: None,
            }),
        )
        .await
        .unwrap();
        let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
        // A lands the first package and acks it (T5:
        // claiming alone never advances the cursor).
        ack_link_share_claim(
            State(st.clone()),
            headers(&bob_a),
            Json(LinkClaimAckReq {
                ref_id: token_hash.clone(),
                file_hash: claimed_a["file_hash"].as_str().unwrap().to_string(),
            }),
        )
        .await
        .unwrap();
        // Nothing new yet on the claiming machine.
        let Json(none) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_a),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(none["updated"], false);
        // The follow package advances while B is away.
        {
            let store = st.store.lock().unwrap();
            let bytes = page_package("双机链接新版页");
            let hash = store.put_pptx(&bytes).unwrap();
            assert!(store
                .update_link_share_package(&token_hash, &hash, bytes.len() as i64, "fp-t6")
                .unwrap());
        }
        // A claims the new package first...
        let Json(upd_a) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_a),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(upd_a["updated"], true);
        // ...and B, returning later, still claims it:
        // A's claim did not consume B's copy.
        let Json(upd_b) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_b),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            upd_b["updated"], true,
            "second device of the same account must still land the new package"
        );
        assert_eq!(upd_a["data_base64"], upd_b["data_base64"]);
        // Both machines ack their landed download;
        // repeat claims are then idempotent (T5).
        for tok in [&bob_a, &bob_b] {
            ack_link_share_claim(
                State(st.clone()),
                headers(tok),
                Json(LinkClaimAckReq {
                    ref_id: token_hash.clone(),
                    file_hash: upd_a["file_hash"].as_str().unwrap().to_string(),
                }),
            )
            .await
            .unwrap();
        }
        for tok in [&bob_a, &bob_b] {
            let Json(again) = claim_link_share_update(
                State(st.clone()),
                headers(tok),
                Json(LinkUpdateClaimReq {
                    ref_id: token_hash.clone(),
                    transfer: None,
                }),
            )
            .await
            .unwrap();
            assert_eq!(again["updated"], false);
        }
        // An account that never claimed is still refused,
        // on any device.
        assert!(claim_link_share_update(
            State(st.clone()),
            headers(&carol_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash,
                transfer: None,
            }),
        )
        .await
        .is_err());
    }

    /// Q1 permission-revalidation sweep: unpublished
    /// content is never shared, displayed or received.
    /// A live item shared (snapshot landed) and then
    /// rejected / taken down leaves the recipient's
    /// inbox and refuses accept, snapshot claim and
    /// code resolve; creating a share of a pending or
    /// rejected item refuses at the door. A
    /// password-locked private share's card still
    /// stands in the inbox for its unlock, and a
    /// dismissed share record cannot be accepted or
    /// unlocked back to life by bare id.
    #[tokio::test]
    async fn q1_unpublished_share_never_reaches_recipient() {
        let (st, _group, root_token, bob_token, carol_token, bob_id, index_id, item_id) =
            fixture("q1reval");

        let created = create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
            .await
            .unwrap();
        assert_eq!(created["has_snapshot"], true);
        let share_id = created["share_id"].as_str().unwrap().to_string();
        let code = created["code"].as_str().unwrap().to_string();

        // The item is rejected after sharing: every
        // recipient seat closes despite the snapshot.
        st.store
            .lock()
            .unwrap()
            .set_showroom_state(&item_id, "rejected")
            .unwrap();
        let Json(inbox) = list_inbox(State(st.clone()), headers(&bob_token))
            .await
            .unwrap();
        assert!(
            inbox["shares"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["id"] != share_id.as_str()),
            "rejected share must leave the inbox: {inbox}"
        );
        assert!(accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .is_err());
        assert!(claim_share_snapshot(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Query(HashMap::new()),
        )
        .await
        .is_err());
        assert!(resolve_share(
            State(st.clone()),
            headers(&carol_token),
            Json(ResolveShareReq {
                code: code.clone(),
                password: None
            }),
        )
        .await
        .is_err());
        // And a fresh share of the rejected (or pending)
        // item refuses at creation, submitter/super
        // funnel notwithstanding.
        assert!(
            create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
                .await
                .is_err()
        );
        st.store
            .lock()
            .unwrap()
            .set_showroom_state(&item_id, "pending_admin")
            .unwrap();
        assert!(
            create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
                .await
                .is_err()
        );

        // Back to live: the standing share reaches bob
        // again without re-sharing.
        st.store
            .lock()
            .unwrap()
            .set_showroom_state(&item_id, "live")
            .unwrap();
        let Json(inbox) = list_inbox(State(st.clone()), headers(&bob_token))
            .await
            .unwrap();
        assert!(inbox["shares"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == share_id.as_str()));
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id.clone()),
            Json(AcceptReq { folder: None }),
        )
        .await
        .unwrap();

        // A password-locked share of a private live item:
        // the card stands locked in the inbox (the
        // recipient test, not the password-skipping
        // funnel, carries it), the note stays hidden,
        // and unlock + accept proceed.
        let private_id = {
            let store = st.store.lock().unwrap();
            let item = store.get_showroom(&item_id).unwrap().unwrap();
            let root_id = store
                .list_users()
                .unwrap()
                .iter()
                .find(|u| u.username == "root")
                .unwrap()
                .id
                .clone();
            store
                .insert_showroom_canonical(
                    "私有演示",
                    "",
                    &index_id,
                    item.canon_commit_id.as_deref().unwrap_or(""),
                    &root_id,
                    "live",
                    None,
                    "private",
                )
                .unwrap()
                .id
        };
        let Json(created) = create_share(
            State(st.clone()),
            headers(&root_token),
            Json(ShareReq {
                item_kind: "showroom".to_string(),
                item_id: private_id,
                target_kind: "user".to_string(),
                target_id: bob_id.clone(),
                note: Some("秘密备注".to_string()),
                valid_days: None,
                password: Some("open-sesame".to_string()),
            }),
        )
        .await
        .unwrap();
        let locked_id = created["share_id"].as_str().unwrap().to_string();
        let Json(inbox) = list_inbox(State(st.clone()), headers(&bob_token))
            .await
            .unwrap();
        let row = inbox["shares"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == locked_id.as_str())
            .expect("locked private share card must stand in the inbox")
            .clone();
        assert_eq!(row["password_unlocked"], false);
        assert_eq!(row["note"], "");

        // Dismissing the record closes accept and unlock
        // by bare id, even with the right password.
        dismiss_share(
            State(st.clone()),
            headers(&bob_token),
            Path(locked_id.clone()),
        )
        .await
        .unwrap();
        assert!(unlock_share(
            State(st.clone()),
            headers(&bob_token),
            Path(locked_id.clone()),
            Json(UnlockShareReq {
                password: Some("open-sesame".to_string())
            }),
        )
        .await
        .is_err());
        assert!(accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(locked_id),
            Json(AcceptReq { folder: None }),
        )
        .await
        .is_err());
    }
    /// T5 安全修复 route level: a materialized
    /// transfer descriptor is not a standing
    /// credential — withdrawing the share, taking
    /// the showroom item down, or letting the
    /// session expire closes chunk downloads at
    /// once (uncached recipients receive nothing;
    /// cached copies stand, untouched here), the
    /// expiry sweep reclaims the directory, and
    /// the link-claim cursor advances only on the
    /// landed-download ack, so a cancelled/failed
    /// claim is offered the new package again.
    #[tokio::test]
    async fn t5_transfer_recheck_expiry_and_claim_ack_cursor() {
        let (st, _group, root_token, bob_token, carol_token, bob_id, index_id, item_id) =
            fixture("t5fix");
        let payload = vec![7u8; 1024];

        // Identity share root -> bob; bob's snapshot
        // session downloads while the share stands,
        // a bystander never reads bob's session.
        let created = create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
            .await
            .unwrap();
        let share_id = created["share_id"].as_str().unwrap().to_string();
        let desc = materialize_transfer(
            &st, &bob_id, "share_snapshot", "share", &share_id, &payload,
        )
        .unwrap();
        let tid = desc["transfer_id"].as_str().unwrap().to_string();
        assert!(desc["expires_ms"].as_i64().unwrap() > 0);
        assert!(get_transfer_chunk(
            State(st.clone()),
            headers(&bob_token),
            Path((tid.clone(), 0)),
        )
        .await
        .is_ok());
        assert!(get_transfer_chunk(
            State(st.clone()),
            headers(&carol_token),
            Path((tid.clone(), 0)),
        )
        .await
        .is_err());

        // Withdrawal closes it at once: descriptor
        // in hand, every further chunk refuses.
        withdraw_share(
            State(st.clone()),
            headers(&root_token),
            Path(share_id.clone()),
        )
        .await
        .unwrap();
        assert!(
            get_transfer_chunk(
                State(st.clone()),
                headers(&bob_token),
                Path((tid.clone(), 0)),
            )
            .await
            .is_err(),
            "withdrawn share must not keep downloading"
        );
        assert!(get_transfer(
            State(st.clone()),
            headers(&bob_token),
            Path(tid.clone()),
        )
        .await
        .is_err());

        // Org takedown: a showroom-sourced session
        // dies when the item leaves live, even
        // though the descriptor is unexpired.
        let desc = materialize_transfer(
            &st, &bob_id, "org_fetch", "showroom", &item_id, &payload,
        )
        .unwrap();
        let org_tid = desc["transfer_id"].as_str().unwrap().to_string();
        assert!(get_transfer_chunk(
            State(st.clone()),
            headers(&bob_token),
            Path((org_tid.clone(), 0)),
        )
        .await
        .is_ok());
        st.store
            .lock()
            .unwrap()
            .set_showroom_state(&item_id, "rejected")
            .unwrap();
        assert!(
            get_transfer_chunk(
                State(st.clone()),
                headers(&bob_token),
                Path((org_tid.clone(), 0)),
            )
            .await
            .is_err(),
            "taken-down item must not keep downloading"
        );
        st.store
            .lock()
            .unwrap()
            .set_showroom_state(&item_id, "live")
            .unwrap();

        // Expiry: an already-expired session refuses
        // reads, and the sweep reclaims its directory
        // (GC), leaving nothing to fill the disk.
        let created = create_share_h(&st, &root_token, "showroom", &item_id, &bob_id)
            .await
            .unwrap();
        let share2_id = created["share_id"].as_str().unwrap().to_string();
        let desc = materialize_transfer_ttl(
            &st, &bob_id, "share_snapshot", "share", &share2_id, &payload, -1_000,
        )
        .unwrap();
        let exp_tid = desc["transfer_id"].as_str().unwrap().to_string();
        assert!(get_transfer_chunk(
            State(st.clone()),
            headers(&bob_token),
            Path((exp_tid.clone(), 0)),
        )
        .await
        .is_err());
        let exp_dir = st.data_dir.join("transfers").join(&exp_tid);
        assert!(exp_dir.exists());
        assert!(sweep_expired_transfers(&st) >= 1);
        assert!(!exp_dir.exists(), "sweep must reclaim expired session");

        // Link cursor: claim offers, ack advances.
        // A claim-update whose download is cancelled
        // or fails (no ack) is offered again.
        let pkg = page_package("T5链接页");
        let Json(link) = create_link_share(
            State(st.clone()),
            headers(&root_token),
            Json(CreateLinkShareReq {
                title: "T5链接分享".to_string(),
                kind: "module_index".to_string(),
                note: None,
                file_name: Some("T5链接分享.pptx".to_string()),
                data_base64: Some(b64e(&pkg)),
                transfer_id: None,
                valid_days: Some(0),
                password: None,
                source_kind: Some("module_index".to_string()),
                source_id: Some(index_id.clone()),
            }),
        )
        .await
        .unwrap();
        let token = link["token"].as_str().unwrap().to_string();
        let Json(claimed) = claim_link_share(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkTokenReq {
                token: token.clone(),
                password: None,
                transfer: None,
            }),
        )
        .await
        .unwrap();
        let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
        assert_eq!(claimed["ref_id"], token_hash.as_str());
        // Advance the follow package; bob is offered
        // it, "cancels" (no ack), and is offered the
        // same package again — not consumed.
        {
            let store = st.store.lock().unwrap();
            let bytes = page_package("T5链接新版页");
            let hash = store.put_pptx(&bytes).unwrap();
            assert!(store
                .update_link_share_package(&token_hash, &hash, bytes.len() as i64, "fp-t5")
                .unwrap());
        }
        let Json(upd) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(upd["updated"], true);
        let Json(reoffered) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash.clone(),
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            reoffered["updated"], true,
            "un-acked (cancelled/failed) download must be offered again"
        );
        assert_eq!(reoffered["file_hash"], upd["file_hash"]);
        // A non-claimer cannot ack (or claim) it away.
        assert!(ack_link_share_claim(
            State(st.clone()),
            headers(&carol_token),
            Json(LinkClaimAckReq {
                ref_id: token_hash.clone(),
                file_hash: upd["file_hash"].as_str().unwrap().to_string(),
            }),
        )
        .await
        .is_err());
        // Landed download acks: now exactly once.
        ack_link_share_claim(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkClaimAckReq {
                ref_id: token_hash.clone(),
                file_hash: upd["file_hash"].as_str().unwrap().to_string(),
            }),
        )
        .await
        .unwrap();
        let Json(again) = claim_link_share_update(
            State(st.clone()),
            headers(&bob_token),
            Json(LinkUpdateClaimReq {
                ref_id: token_hash,
                transfer: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(again["updated"], false);
    }

}
