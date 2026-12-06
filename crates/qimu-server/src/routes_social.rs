use super::*;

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

/// Review-queue gates (relay-model convergence, audit gap
/// G1 — the form only): every door that lists, reads or acts
/// on the review queue goes through these two named checks
/// instead of open-coded role comparisons, so the two-gate
/// chain (dept head first, admin publishes) has exactly one
/// place to land when the review-chain line widens them with
/// the department scope. Today's semantics are unchanged:
/// the queue is the admin's, and a submitter may read and
/// retract their own submissions.
pub(crate) fn require_reviewer(user: &UserRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "super" {
        Ok(())
    } else {
        Err(forbidden())
    }
}

pub(crate) fn require_reviewer_or_submitter(
    user: &UserRec,
    submitter_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "super" || user.id == submitter_id {
        Ok(())
    } else {
        Err(forbidden())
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
    Ok(Json(json!({ "items": items })))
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
    if sub.state == "expired" {
        return Err(bad(
            "该提交已过期（待审超过保留天数，暂存已清理），请让提交人重新提交",
        ));
    }
    if !review_is_pending(&sub.state) {
        return Err(bad("该提交已处理"));
    }
    // Two-gate chain (relay-model DESIGN §2.3): the row's
    // state names the gate it waits at, and the gate names
    // who may decide it — the department gate by a head of
    // the submitter's department subtree, the admin gate by
    // super only. (A super may also act at the department
    // gate — the operational fallback for a gate with no
    // head staffed; the act is recorded under their own
    // identity in the trail.) Authorization lives here;
    // the landing transaction re-checks the gate itself, so
    // an org-tier package can never skip gate one.
    let at_dept_gate = sub.state == "pending_dept";
    let gate = if at_dept_gate { "dept" } else { "admin" };
    let allowed = if at_dept_gate {
        user.role == "super"
            || store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?
    } else {
        user.role == "super"
    };
    if !allowed {
        return Err(forbidden());
    }
    let tier = scope_review_tier(&sub.scope);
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
            if at_dept_gate && tier == "org" {
                // Gate one of two: pass the package on to
                // the admin gate. Nothing lands; the staged
                // bytes stay exactly where they are, and the
                // single-slot stamp stays untouched — gate
                // one is not the row's final decision.
                store.advance_submission_dept_gate(&id).map_err(bad)?;
                store
                    .insert_review_event(&make_event("approved", note))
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
            match store.land_submission(&id, &manifest, &user.id) {
                Ok((index_id, showroom_id)) => {
                    // F5: the package's bytes now live in the
                    // landed CAS and content tables; the staging
                    // copy is a pure duplicate — remove it.
                    // (Before this fix, landed staging was kept
                    // forever.)
                    store.clear_submission_staging(&id);
                    store
                        .insert_review_event(&make_event("approved", note))
                        .map_err(bad)?;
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
            store
                .set_submission_rejected(&id, note, &user.id)
                .map_err(bad)?;
            store
                .insert_review_event(&make_event("rejected", note))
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
    // gate one too).
    let allowed = user.role == "super"
        || sub.submitter_id == user.id
        || (sub.state == "pending_dept"
            && store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?);
    if !allowed {
        return Err(forbidden());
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
    Ok(Json(json!({
        "submission": sub,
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
    // an entitled department head while at gate one.
    let allowed = user.role == "super"
        || sub.submitter_id == user.id
        || (sub.state == "pending_dept"
            && store
                .can_review_dept_gate(&user, &sub.submitter_id)
                .map_err(bad)?);
    if !allowed {
        return Err(forbidden());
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
    if sub.state == "landed" {
        return Err(bad("已落地的提交记录是落地谱系凭证，不能删除"));
    }
    require_reviewer_or_submitter(&user, &sub.submitter_id)?;
    store.delete_submission(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- trash (soft delete, prototype #trashView) ----------------
// Deleting moves an object behind the store's trash overlay: it
// disappears from the normal lists but keeps every version and
// binding, so restore is lossless. Purge is the only destructive
// step. Indexes and units are gated on `manage` for their content
// group (the lifecycle endpoint's bar); showroom items belong to
// their submitter, with super acting for anyone.

#[derive(Deserialize)]
pub(crate) struct TrashAddReq {
    kind: String, // index | unit | showroom
    object_id: String,
}

pub(crate) fn trash_origin(store: &Store, folder_id: Option<&str>, fallback: &str) -> String {
    match folder_id {
        Some(fid) => store
            .list_folders()
            .ok()
            .and_then(|fs| fs.into_iter().find(|f| f.id == fid))
            .map(|f| f.name)
            .unwrap_or_else(|| fallback.to_string()),
        None => fallback.to_string(),
    }
}

/// Resolve (title, origin) for a move-to-trash, enforcing the
/// caller's right to delete the object.
pub(crate) fn trash_check_cap(
    st: &St,
    user: &UserRec,
    kind: &str,
    object_id: &str,
) -> Result<(String, String), (StatusCode, Json<Value>)> {
    let (title, origin, gid) = {
        let store = st.store.lock().unwrap();
        match kind {
            "index" => {
                let idx = store.get_index(object_id).map_err(|_| not_found())?;
                (
                    idx.name.clone(),
                    trash_origin(&store, idx.folder_id.as_deref(), "索引页"),
                    Some(idx.group_id.clone()),
                )
            }
            "unit" => {
                let unit = store.get_unit(object_id).map_err(|_| not_found())?;
                (
                    unit.name.clone(),
                    trash_origin(&store, unit.folder_id.as_deref(), "内容页"),
                    Some(unit.group_id.clone()),
                )
            }
            "version" => {
                // A history version files under its owning block
                // (title names block + version; rights follow the
                // block's group). The pin guard rides along inside
                // Store::trash_add.
                let ver = store.get_version(object_id).map_err(|_| not_found())?;
                let rend = store
                    .get_rendition(&ver.rendition_id)
                    .map_err(|_| not_found())?;
                let unit = store.get_unit(&rend.unit_id).map_err(|_| not_found())?;
                (
                    format!("{} · v{}", unit.name, ver.semver),
                    trash_origin(&store, unit.folder_id.as_deref(), "内容页"),
                    Some(unit.group_id.clone()),
                )
            }
            "showroom" => {
                let item = store
                    .get_showroom(object_id)
                    .map_err(bad)?
                    .ok_or_else(not_found)?;
                if user.role != "super" && item.submitted_by != user.id {
                    return Err(forbidden());
                }
                (item.title.clone(), "演示厅".to_string(), None)
            }
            _ => return Err(bad("unknown trash kind")),
        }
    };
    if let Some(gid) = gid {
        need_cap(st, user, &gid, "manage")?;
    }
    Ok((title, origin))
}

/// Restore / purge gate on an existing trash row: super, the person
/// who deleted it, or a `manage` holder on the object's group.
pub(crate) fn trash_row_cap(st: &St, user: &UserRec, row: &TrashRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "super" || row.deleted_by == user.id {
        return Ok(());
    }
    let gid = {
        let store = st.store.lock().unwrap();
        match row.kind.as_str() {
            "unit" => store
                .get_unit(&row.object_id)
                .map(|u| u.group_id)
                .map_err(|_| not_found())?,
            "index" => store
                .get_index(&row.object_id)
                .map(|x| x.group_id)
                .map_err(|_| not_found())?,
            "version" => {
                let ver = store
                    .get_version(&row.object_id)
                    .map_err(|_| not_found())?;
                let rend = store
                    .get_rendition(&ver.rendition_id)
                    .map_err(|_| not_found())?;
                store
                    .get_unit(&rend.unit_id)
                    .map(|u| u.group_id)
                    .map_err(|_| not_found())?
            }
            _ => return Err(forbidden()),
        }
    };
    need_cap(st, user, &gid, "manage")
}

/// Cover for a trash row: the version whose first page represents
/// the object (unit → latest version of its first rendition; index
/// → first resolved entry of the main branch head), plus its page
/// count for the preview frame.
pub(crate) fn trash_cover(store: &Store, row: &TrashRec) -> (Option<String>, i64) {
    let ver = match row.kind.as_str() {
        "unit" => store
            .list_renditions(&row.object_id)
            .ok()
            .and_then(|rs| rs.into_iter().next())
            .and_then(|r| store.latest_version(&r.id).ok().flatten()),
        // A version row's cover is the version itself (read
        // directly — list_versions hides trashed versions, which
        // is exactly what this row is).
        "version" => store.get_version(&row.object_id).ok(),
        "index" => store
            .branch_head(&row.object_id, "main")
            .ok()
            .flatten()
            .and_then(|cid| store.get_commit(&cid).ok())
            .and_then(|c| c.entries.into_iter().next())
            .and_then(|e| store.resolve_entry_version(&e).ok().flatten()),
        _ => None,
    };
    match ver {
        Some(v) => (Some(v.id), v.page_count),
        None => (None, 0),
    }
}

pub(crate) async fn list_trash(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    let rows = store.trash_list().map_err(bad)?;
    let mut items = Vec::new();
    for row in rows {
        let see = if user.role == "super" || row.deleted_by == user.id {
            true
        } else {
            let in_groups = |gid: &str| {
                visible
                    .as_ref()
                    .map(|set| set.contains(gid))
                    .unwrap_or(true)
            };
            match row.kind.as_str() {
                "unit" => store
                    .get_unit(&row.object_id)
                    .map(|u| in_groups(&u.group_id))
                    .unwrap_or(false),
                "index" => store
                    .get_index(&row.object_id)
                    .map(|x| in_groups(&x.group_id))
                    .unwrap_or(false),
                "version" => store
                    .get_version(&row.object_id)
                    .and_then(|v| store.get_rendition(&v.rendition_id))
                    .and_then(|r| store.get_unit(&r.unit_id))
                    .map(|u| in_groups(&u.group_id))
                    .unwrap_or(false),
                _ => false,
            }
        };
        if !see {
            continue;
        }
        let (cover, pages) = trash_cover(&store, &row);
        let deleter_name = store
            .user_by_id(&row.deleted_by)
            .ok()
            .map(|u| u.display_name);
        let mut v = json!(row);
        if let Some(name) = deleter_name {
            v["deleted_by"] = json!(name);
        }
        v["cover_version_id"] = json!(cover);
        v["page_count"] = json!(pages);
        items.push(v);
    }
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn add_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<TrashAddReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (title, origin) = trash_check_cap(&st, &user, &req.kind, &req.object_id)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .trash_add(
            &req.kind,
            &req.object_id,
            &title,
            &origin,
            &user.id,
        )
        .map_err(bad)?;
    Ok(Json(json!(rec)))
}

pub(crate) async fn restore_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let row = {
        let store = st.store.lock().unwrap();
        store.trash_get(&id).map_err(|_| not_found())?
    };
    trash_row_cap(&st, &user, &row)?;
    let store = st.store.lock().unwrap();
    let rec = store.trash_restore(&id).map_err(bad)?;
    Ok(Json(json!(rec)))
}

pub(crate) async fn purge_trash(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let row = {
        let store = st.store.lock().unwrap();
        store.trash_get(&id).map_err(|_| not_found())?
    };
    trash_row_cap(&st, &user, &row)?;
    let store = st.store.lock().unwrap();
    let rec = store.trash_purge(&id).map_err(bad)?;
    Ok(Json(json!(rec)))
}

pub(crate) async fn purge_all_trash(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let rows = {
        let store = st.store.lock().unwrap();
        store.trash_list().map_err(bad)?
    };
    let mut purged = 0usize;
    let mut failed: Vec<Value> = Vec::new();
    for row in rows {
        // Cap and purge failures are reported per row, not
        // swallowed: the client's EmptyTrash reads the list
        // back and tells the user which rows stayed and why
        // — a permission refusal must not read as an empty
        // bin (trash-delete diagnosis 2026-12-03). The
        // error text is the same body a single-row purge
        // would have answered with.
        let attempt = trash_row_cap(&st, &user, &row).and_then(|_| {
            let store = st.store.lock().unwrap();
            store.trash_purge(&row.id).map_err(bad)
        });
        match attempt {
            Ok(_) => purged += 1,
            Err((_, body)) => failed.push(json!({
                "id": row.id,
                "kind": row.kind,
                "title": row.title,
                "error": body
                    .0
                    .get("error")
                    .and_then(|e| e.as_str())
                    .unwrap_or_default(),
            })),
        }
    }
    Ok(Json(json!({ "purged": purged, "failed": failed })))
}

// ---------------- page-level visual editing ----------------

/// The editable text runs of one page of a version (visual editor
/// read side). Same visibility bar as `get_version`.
pub(crate) async fn version_page_text(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (ver, bytes) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        if !store.unit_access(&user, &unit).map_err(bad)? {
            return Err(not_found());
        }
        let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
        (ver, bytes)
    };
    let _ = ver;
    let page: usize = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(0);
    let pkg = Package::load(&bytes).map_err(bad)?;
    let runs = pptx::slide_text_runs(&pkg, page).map_err(bad)?;
    // v2 editor read side: the slide's element model. A parse failure
    // degrades to an empty element list (the flat run list above keeps
    // the v1 editing path alive), never to an error.
    let (slide_cx, slide_cy) = pptx::slide_size(&pkg);
    let elements = pptx::slide_elements(&pkg, page).unwrap_or_default();
    Ok(Json(json!({
        "page": page,
        "runs": runs,
        "slide_cx": slide_cx,
        "slide_cy": slide_cy,
        "elements": serde_json::to_value(&elements).unwrap_or(json!([])),
    })))
}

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

/// Sniff an image format from magic bytes (None = unrecognized).
pub(crate) fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

/// Save page-level text edits as a NEW version of the same rendition
/// (the §8 rule: saving an edit follows the existing bump dialog —
/// the client sends the chosen bump level). The fragment base is the
/// opened version; the new version becomes the rendition's latest.
pub(crate) async fn edit_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<EditPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let (ver, rend, unit, bytes) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
        (ver, rend, unit, bytes)
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    if req.ops.len() > 20_000 || req.edits.len() > 20_000 {
        return Err(bad("编辑操作过多"));
    }
    let mut pic_bytes: std::collections::HashMap<usize, (Vec<u8>, String)> =
        std::collections::HashMap::new();
    for (i, op) in req.ops.iter().enumerate() {
        let needs_picture = op.kind == "replace_pic"
            || (op.kind == "add_element" && op.element_kind.as_deref() == Some("picture"));
        if !needs_picture {
            continue;
        }
        let b64 = op
            .data_base64
            .as_deref()
            .ok_or_else(|| bad("替换图片缺少图片数据"))?;
        let bytes = b64d(b64)?;
        let sniffed =
            sniff_image_ext(&bytes).ok_or_else(|| bad("只支持 PNG / JPEG / GIF / BMP 图片"))?;
        let ext = match op.ext.as_deref().map(|e| e.to_ascii_lowercase()) {
            Some(e) if e == sniffed || (e == "jpeg" && sniffed == "jpg") => sniffed.to_string(),
            Some(_) => return Err(bad("图片扩展名与实际格式不一致")),
            None => sniffed.to_string(),
        };
        pic_bytes.insert(i, (bytes, ext));
    }
    let mut pkg = Package::load(&bytes).map_err(bad)?;
    pptx::append_blank_slides(&mut pkg, req.added_pages).map_err(bad)?;
    // Group the flat edit list by page and apply run replacements.
    let mut by_page: std::collections::BTreeMap<usize, Vec<(usize, String)>> =
        std::collections::BTreeMap::new();
    for e in &req.edits {
        by_page
            .entry(e.page)
            .or_default()
            .push((e.run, e.text.clone()));
    }
    let mut applied = req.added_pages;
    for (page, edits) in &by_page {
        applied += pptx::replace_slide_text_runs(&mut pkg, *page, edits).map_err(bad)?;
    }
    // v2 element operations, grouped by page, in request order (the
    // client emits them in an index-safe order per element).
    let mut ops_by_page: std::collections::BTreeMap<usize, Vec<pptx::SlideOp>> =
        std::collections::BTreeMap::new();
    for (i, op) in req.ops.iter().enumerate() {
        let sop = match op.kind.as_str() {
            "set_text" => pptx::SlideOp::SetText {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
                text: op.text.clone().unwrap_or_default(),
            },
            "set_style" => pptx::SlideOp::SetStyle {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
                sz: op.sz,
                b: op.b,
                color: op.color.clone(),
            },
            "add_para" => pptx::SlideOp::AddPara {
                el: op.el,
                after: op.para,
                text: op.text.clone().unwrap_or_default(),
            },
            "del_para" => pptx::SlideOp::DeletePara {
                el: op.el,
                para: op.para.unwrap_or(0),
            },
            "add_run" => pptx::SlideOp::AddRun {
                el: op.el,
                para: op.para.unwrap_or(0),
                text: op.text.clone().unwrap_or_default(),
            },
            "del_run" => pptx::SlideOp::DeleteRun {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
            },
            "move" => pptx::SlideOp::Move {
                el: op.el,
                x: op.x.unwrap_or(0),
                y: op.y.unwrap_or(0),
            },
            "resize" => pptx::SlideOp::Resize {
                el: op.el,
                cx: op.cx.unwrap_or(0),
                cy: op.cy.unwrap_or(0),
            },
            "reset_style" => pptx::SlideOp::ResetStyle {
                el: op.el,
                para: op.para.unwrap_or(0),
                run: op.run.unwrap_or(0),
            },
            "line_color" => pptx::SlideOp::LineColor {
                el: op.el,
                color: op.color.clone().ok_or_else(|| bad("缺少线条颜色"))?,
            },
            "preset" => {
                let preset = op
                    .preset
                    .clone()
                    .filter(|preset| pptx::editor_preset_allowed(preset))
                    .ok_or_else(|| bad("未知的形状预设"))?;
                pptx::SlideOp::Preset { el: op.el, preset }
            }
            "add_element" => pptx::SlideOp::AddElement(pptx::NewSlideElement {
                kind: op.element_kind.clone().ok_or_else(|| bad("缺少元素类型"))?,
                preset: op.preset.clone(),
                text: op.text.clone().unwrap_or_default(),
                x: op.x.unwrap_or(0),
                y: op.y.unwrap_or(0),
                cx: op.cx.unwrap_or(0),
                cy: op.cy.unwrap_or(0),
                picture: pic_bytes.remove(&i),
            }),
            "replace_pic" => {
                let (bytes, ext) = pic_bytes
                    .get(&i)
                    .ok_or_else(|| bad("替换图片数据丢失"))?
                    .clone();
                pptx::SlideOp::ReplacePic {
                    el: op.el,
                    bytes,
                    ext,
                }
            }
            other => return Err(bad(format!("未知编辑操作 {other}"))),
        };
        if op.parents.len() > 32 {
            return Err(bad("组合层级过深"));
        }
        let sop = if op.parents.is_empty() {
            sop
        } else {
            pptx::SlideOp::InGroup {
                parents: op.parents.clone(),
                op: Box::new(sop),
            }
        };
        ops_by_page.entry(op.page).or_default().push(sop);
    }
    for (page, ops) in &ops_by_page {
        applied += pptx::apply_slide_ops(&mut pkg, *page, ops).map_err(bad)?;
    }
    if let Some(page) = req.preview_page {
        if page >= pptx::slides(&pkg).map_err(bad)?.len() {
            return Err(bad("预览页超出范围"));
        }
        let rendered = tokio::task::spawn_blocking(move || render_page_edit_preview(&pkg, page))
            .await
            .map_err(|error| bad(error.to_string()))?
            .map_err(bad)?;
        return Ok(Json(json!({ "data_base64": b64e(&rendered) })));
    }
    if applied == 0 {
        return Err(bad("没有可应用的修改"));
    }
    let pages = pptx::slides(&pkg).map_err(bad)?.len();
    let scripts = match req.scripts {
        Some(scripts) if scripts.len() != pages => return Err(bad("讲稿数量与页面数量不匹配")),
        Some(scripts) => scripts,
        None => {
            let mut scripts = ver.scripts;
            scripts.resize(pages, String::new());
            scripts
        }
    };
    let frag = pkg.to_bytes().map_err(bad)?;
    let store = st.store.lock().unwrap();
    let basis = if req.new_revision.unwrap_or(false) {
        store.bump_unit_revision(&unit.id).map_err(bad)?
    } else {
        unit.current_revision
    };
    let latest = store.latest_version(&rend.id).map_err(bad)?;
    let inc = match req.bump.as_deref() {
        Some("major") => Increment::Major,
        Some("patch") => Increment::Patch,
        _ => Increment::Minor,
    };
    let next = match latest {
        Some(v) => SemVer::parse(&v.semver).map_err(bad)?.bumped(inc),
        None => SemVer::new(1, 0, 0),
    };
    let new_ver = store
        .insert_version_with_scripts(
            &rend.id,
            next,
            basis,
            &user.display_name,
            req.note.as_deref().unwrap_or(""),
            &frag,
            "normal",
            Some(&scripts),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "version": new_ver })))
}

#[derive(Deserialize)]
pub(crate) struct ReplaceContentReq {
    data_base64: String,
}

/// The normal view's overwrite save (publish governance): replace
/// a draft / working version's whole content with the edited
/// fragment, in place — the row keeps its identity, number and
/// status. The store refuses closed versions (published /
/// recalled / rejected), so a published version can never be
/// rewritten through here; the client lands those edits on the
/// working draft instead (seed-working, then this route).
pub(crate) async fn replace_version_content(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReplaceContentReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let frag = b64d(&req.data_base64)?;
    // sanity: it must be a valid PPTX fragment
    Package::load(&frag).map_err(bad)?;
    let store = st.store.lock().unwrap();
    let ver = store.replace_draft_content(&id, &frag).map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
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
        return Err(forbidden());
    }
    store
        .remove_custom_group_member(&id, &req.user_id)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ShareReq {
    item_kind: String, // showroom | assembly | unit | index | module_index | product
    item_id: String,
    target_kind: String, // user | dept | group
    target_id: String,
    note: Option<String>,
    // Group-share lifetime in days (share-code ruling
    // 2026-11-30): absent or non-positive = never expires.
    // Only group shares carry an expiry in this phase.
    valid_days: Option<i64>,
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
            item.title.clone()
        }
        "assembly" => {
            let mine = store.list_assemblies(&user.id).map_err(bad)?;
            let a = mine
                .iter()
                .find(|a| a["id"] == req.item_id)
                .ok_or_else(|| not_found())?;
            a["name"].as_str().unwrap_or("组装").to_string()
        }
        "unit" => {
            let unit = store
                .list_units(None)
                .map_err(bad)?
                .into_iter()
                .find(|u| u.id == req.item_id)
                .ok_or_else(|| not_found())?;
            if !store.unit_access(&user, &unit).map_err(bad)? {
                return Err(forbidden());
            }
            unit.name.clone()
        }
        "index" => {
            let index = store
                .list_indexes(None)
                .map_err(bad)?
                .into_iter()
                .find(|x| x.id == req.item_id)
                .ok_or_else(|| not_found())?;
            if !store.index_access(&user, &index).map_err(bad)? {
                return Err(forbidden());
            }
            index.name.clone()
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
            if !store.product_access(&user, &p).map_err(bad)? {
                return Err(forbidden());
            }
            p.name.clone()
        }
        _ => return Err(bad("item_kind 只能是 showroom、assembly、unit、index、module_index 或 product")),

    };
    validate_share_target(&store, &user, &req.target_kind, &req.target_id)?;
    // Share expiry (share-code ruling 2026-11-30): only group
    // shares carry one — the client's presets are 1 / 5 / 7 /
    // 30 days, absent or non-positive keeps the share open.
    // Person / dept shares never expire in this phase, and
    // the link form has no server record at all.
    let expires_ms = if req.target_kind == "group" {
        match req.valid_days {
            Some(d) if d > 0 => qimu_core::auth::now_ms() + d.min(3650) * 86_400_000,
            _ => 0,
        }
    } else {
        0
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
    Ok(Json(json!({ "share_id": id, "code": code, "expires_ms": expires_ms })))
}

/// Revalidate a share's payload at read / accept time: the share
/// record alone is not proof the content is still there. Showroom
/// items must still exist and pass the same access funnel the read
/// surfaces use (`showroom_item_access` — a rejected, deleted or
/// no-longer-reachable item fails it); assemblies must still exist
/// in their owner's list (the share itself is the access grant);
/// units and indexes must still exist (not deleted or trashed) —
/// for them, too, the share itself is the access grant, and their
/// read funnels count it (`unit_access` / `index_access`). A
/// canonical index share (`module_index`, line SR3-d) revalidates
/// the same way against the module index's existence; its grant
/// is counted by `module_index_access`.
pub(crate) fn share_item_still_valid(store: &Store, user: &UserRec, share: &Value) -> SResult<bool> {
    let item_id = share["item_id"].as_str().unwrap_or("");
    match share["item_kind"].as_str() {
        Some("product") => {
            // Existence only (assembly-style): the share itself
            // is the access grant, and product_access honors it
            // at read time.
            Ok(store.get_product(item_id).is_ok())
        }
        Some("assembly") => {
            let from = share["from_user"].as_str().unwrap_or("");
            Ok(store
                .list_assemblies(from)?
                .iter()
                .any(|a| a["id"] == item_id))
        }
        Some("unit") => Ok(store
            .list_units(None)?
            .iter()
            .any(|u| u.id == item_id)),
        Some("index") => Ok(store
            .list_indexes(None)?
            .iter()
            .any(|x| x.id == item_id)),
        Some("module_index") => Ok(store.get_module_index(item_id)?.is_some()),
        _ => match store.get_showroom(item_id)? {
            Some(item) => store.showroom_item_access(user, &item),
            None => Ok(false),
        },
    }
}

/// Shares landing in my inbox: targeted at me directly, or at a
/// department I belong to (incl. sub-department reach). Group shares
/// live in the group space instead.
pub(crate) async fn list_inbox(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let my_depts = store.user_dept_ids(&user.id).map_err(bad)?;
    let library = store.list_library(&user.id).map_err(bad)?;
    let mut out = Vec::new();
    for s in store.list_shares().map_err(bad)? {
        if s["from_user"] == user.id {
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
            _ => false,
        };
        if visible && !share_expired(&s) && share_item_still_valid(&store, &user, &s).map_err(bad)? {
            let mut s = s;
            s["in_library"] = json!(library.iter().any(|e| e["item_id"] == s["item_id"]));
            out.push(s);
        }
    }
    Ok(Json(json!({ "shares": out })))
}

pub(crate) fn group_space_items(store: &Store, user: &UserRec) -> SResult<Vec<Value>> {
    let groups = store.list_custom_groups_for(&user.id)?;
    let shares = store.list_shares()?;
    let mut out = Vec::new();
    for g in &groups {
        let mut items = Vec::new();
        for s in &shares {
            if s["target_kind"] == "group"
                && s["target_id"] == g["id"]
                && !share_expired(s)
                && share_item_still_valid(store, user, s)?
            {
                items.push(s.clone());
            }
        }
        out.push(json!({ "group": g, "items": items }));
    }
    Ok(out)
}

/// Group space: shares targeted at custom groups I belong to, grouped.
pub(crate) async fn group_space(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let out = group_space_items(&store, &user).map_err(bad)?;
    Ok(Json(json!({ "spaces": out })))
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
    // must be a legitimate recipient (same rules as inbox / group space)
    let my_depts = store.user_dept_ids(&user.id).map_err(bad)?;
    let recipient = match share["target_kind"].as_str() {
        Some("user") => share["target_id"] == user.id,
        Some("dept") => {
            let t = share["target_id"].as_str().unwrap_or("");
            let mut v = false;
            for d in &my_depts {
                if store.dept_within(d, t).map_err(bad)? {
                    v = true;
                    break;
                }
            }
            v
        }
        Some("group") => store
            .custom_group_members(share["target_id"].as_str().unwrap_or(""))
            .map_err(bad)?
            .iter()
            .any(|m| m == &user.id),
        _ => false,
    };
    // A user who resolved this share by its code claimed it
    // (resolve_share records the claim): the code is the
    // credential, so a claimer accepts on the same footing
    // as a targeted recipient.
    let recipient = recipient || store.share_claimed_by(&id, &user.id).map_err(bad)?;
    if !recipient {
        return Err(forbidden());
    }
    // The share record alone is not proof: revalidate the payload
    // the way save_to_library does — gone is 404, unreachable is 403.
    match share["item_kind"].as_str() {
        Some("assembly" | "unit" | "index" | "module_index" | "product") => {
            if !share_item_still_valid(&store, &user, &share).map_err(bad)? {
                return Err(not_found());
            }
        }
        _ => {
            let item = store
                .get_showroom(share["item_id"].as_str().unwrap_or(""))
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            if !store.showroom_item_access(&user, &item).map_err(bad)? {
                return Err(forbidden());
            }
        }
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
    Ok(Json(json!({ "library_id": lib_id })))
}

#[derive(Deserialize)]
pub(crate) struct ResolveShareReq {
    code: String,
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
    // The payload must still exist. Existence only — access
    // is what the code itself grants, so the recipient-based
    // funnels do not apply here.
    let item_id = share["item_id"].as_str().unwrap_or("");
    let exists = match share["item_kind"].as_str() {
        Some("assembly") => store
            .list_assemblies(share["from_user"].as_str().unwrap_or(""))
            .map_err(bad)?
            .iter()
            .any(|a| a["id"] == item_id),
        Some("unit") => store
            .list_units(None)
            .map_err(bad)?
            .iter()
            .any(|u| u.id == item_id),
        Some("index") => store
            .list_indexes(None)
            .map_err(bad)?
            .iter()
            .any(|x| x.id == item_id),
        Some("module_index") => store
            .get_module_index(item_id)
            .map_err(bad)?
            .is_some(),
        _ => store.get_showroom(item_id).map_err(bad)?.is_some(),
    };
    if !exists {
        return Err(bad("分享内容已不存在"));
    }
    store
        .claim_share(share["id"].as_str().unwrap_or(""), &user.id)
        .map_err(bad)?;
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
    kind: String, // deck | index | version | pages | product
    note: Option<String>,
    file_name: Option<String>,
    data_base64: String,
}

pub(crate) async fn create_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateLinkShareReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !matches!(
        req.kind.as_str(),
        "deck" | "index" | "version" | "pages" | "product"
    ) {
        return Err(bad("kind 只能是 deck、index、version、pages 或 product"));
    }
    let bytes = b64d(&req.data_base64)?;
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
    let file_hash = store.file_put(&bytes).map_err(bad)?;
    let token = qimu_core::auth::new_link_token();
    let token_hash = qimu_core::store::sha256_hex(token.as_bytes());
    let expires_ms = qimu_core::auth::now_ms() + LINK_SHARE_TTL_MS;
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
    // Lazy expiry sweep (DESIGN §3): creation keeps the
    // table clean without a background job.
    let _ = store.sweep_expired_link_shares();
    Ok(Json(json!({
        "link": format!("qimu://s/{token}"),
        "token": token,
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LinkTokenReq {
    token: String,
}

/// Shared lookup for resolve / claim: extract the token,
/// hash it, load the row, and enforce expiry (an expired
/// link is deleted on first touch and answers as expired,
/// DESIGN §3).
pub(crate) fn live_link_share(store: &Store, raw: &str) -> Result<(String, Value), (StatusCode, Json<Value>)> {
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
    Ok((token, share))
}

/// Resolve a true link to its summary (DESIGN §2): the
/// token is the credential; any named org member holding
/// it may resolve. Nothing is recorded — possession is
/// the whole grant, and claiming is the download itself.
pub(crate) async fn resolve_link_share(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LinkTokenReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_token, share) = live_link_share(&store, &req.token)?;
    Ok(Json(json!({
        "share": {
            "title": share["title"],
            "kind": share["kind"],
            "note": share["note"],
            "from_name": share["from_name"],
            "size": share["size"],
            "created_ms": share["created_ms"],
            "expires_ms": share["expires_ms"],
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
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let (_token, share) = live_link_share(&store, &req.token)?;
    let bytes = store
        .file_get(share["file_hash"].as_str().unwrap_or(""))
        .map_err(bad)?;
    Ok(Json(json!({
        "title": share["title"],
        "kind": share["kind"],
        "file_name": share["file_name"],
        "data_base64": b64e(&bytes),
    })))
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

/// The export entries behind one showroom item, in the shape
/// its carrier dictates (lines SR1-a/SR1-c), with the source
/// reference naming the anchor the deck is assembled from. A
/// canon-anchored item exports the presentation its canonical
/// pin board resolves through the unified chain — literally
/// the read the published face serves, at the chain's default
/// landing (no requested language: the base-language order
/// steers, exactly as the publish freeze read it) — while a
/// legacy item exports its commit's entries with the item's
/// publish pins applied, as it always has.
pub(crate) enum ShowroomExportEntries {
    Legacy(Vec<IndexEntry>),
    Canon(Vec<qimu_core::module_model::ModuleIndexEntry>),
}

pub(crate) fn showroom_export_entries(
    store: &Store,
    item: &ShowroomRec,
) -> Result<(ShowroomExportEntries, SourceRef), (StatusCode, Json<Value>)> {
    if let Some(canon_index_id) = &item.canon_index_id {
        let entries = store
            .read_showroom_canon_entries(canon_index_id, item.canon_commit_id.as_deref(), None)
            .map_err(bad)?;
        let source = SourceRef {
            index_id: canon_index_id.clone(),
            branch: "main".to_string(),
            commit_id: item.canon_commit_id.clone().unwrap_or_default(),
            tag: None,
        };
        return Ok((ShowroomExportEntries::Canon(entries), source));
    }
    let idx_id = item
        .source_index_id
        .clone()
        .ok_or_else(|| bad("该条目没有来源索引"))?;
    let commit = match &item.commit_id {
        Some(cid) => store.get_commit(cid).map_err(bad)?,
        None => {
            let head = store
                .branch_head(&idx_id, "main")
                .map_err(bad)?
                .ok_or_else(|| bad("来源索引尚无提交"))?;
            store.get_commit(&head).map_err(bad)?
        }
    };
    // Publish pins applied: the export assembles the
    // formal version the push confirmed, not whatever the
    // entries would resolve to today.
    let entries = store.pinned_commit_entries(item, &commit).map_err(bad)?;
    let source = SourceRef {
        index_id: idx_id,
        branch: "main".to_string(),
        commit_id: commit.id.clone(),
        tag: None,
    };
    Ok((ShowroomExportEntries::Legacy(entries), source))
}

/// Export a showroom item's deck at item level: live item + (source
/// group visible OR item shared to me / in my library / mine). A
/// guest session exports a live org_public item through the same
/// funnel, always as the company edition (org-model G2).
pub(crate) async fn export_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let guest = has_guest_session(&st, &headers);
    let (entries, source, exporter, kind) = {
        let store = st.store.lock().unwrap();
        let item = store
            .get_showroom(&id)
            .map_err(bad)?
            .ok_or_else(|| not_found())?;
        let exporter: Option<UserRec> = match auth_res {
            Ok(user) => {
                if !store.showroom_item_access(&user, &item).map_err(bad)? {
                    return Err(not_found());
                }
                Some(user)
            }
            Err(e) => {
                if !guest || !store.guest_item_visible(&item) {
                    return Err(e);
                }
                None
            }
        };
        let (entries, source) = showroom_export_entries(&store, &item)?;
        // Guests always receive the company edition; named
        // exporters keep their choice of kind.
        let kind = if exporter.is_some() {
            req.kind.as_deref().unwrap_or("personal")
        } else {
            "company"
        };
        (entries, source, exporter, kind)
    };
    let (deck, manifest, page_count) = match &entries {
        ShowroomExportEntries::Legacy(entries) => build_export(
            &st,
            exporter.as_ref(),
            entries,
            Some(source),
            kind,
            req.include_notes.unwrap_or(false),
        )?,
        ShowroomExportEntries::Canon(entries) => build_export_canon(
            &st,
            exporter.as_ref(),
            entries,
            Some(source),
            kind,
            req.include_notes.unwrap_or(false),
        )?,
    };
    Ok(Json(json!({
        "page_count": page_count,
        "manifest": manifest,
        "data_base64": b64e(&deck),
    })))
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
    kind: Option<String>,
    form: Option<String>,
    page: Option<usize>,
    include_notes: Option<bool>,
}

/// Export a showroom item's deck as PDF (Q21): the same access funnel
/// as export_showroom (named users by item access; a guest session
/// only for a live org_public item, always the company edition), then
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
    let auth_res = auth(&st, &headers);
    let guest = has_guest_session(&st, &headers);
    let (entries, source, exporter, kind) = {
        let store = st.store.lock().unwrap();
        let item = store
            .get_showroom(&id)
            .map_err(bad)?
            .ok_or_else(|| not_found())?;
        let exporter: Option<UserRec> = match auth_res {
            Ok(user) => {
                if !store.showroom_item_access(&user, &item).map_err(bad)? {
                    return Err(not_found());
                }
                Some(user)
            }
            Err(e) => {
                if !guest || !store.guest_item_visible(&item) {
                    return Err(e);
                }
                None
            }
        };
        let (entries, source) = showroom_export_entries(&store, &item)?;
        // Guests always receive the company edition; named
        // exporters keep their choice of kind.
        let kind = if exporter.is_some() {
            req.kind.as_deref().unwrap_or("personal")
        } else {
            "company"
        };
        (entries, source, exporter, kind)
    };
    // The notes form is pointless without the speaker scripts written
    // back into the deck's notes pages, so it implies include_notes.
    let include_notes = req.include_notes.unwrap_or(form == "notes");
    let (deck, _manifest, page_count) = match &entries {
        ShowroomExportEntries::Legacy(entries) => build_export(
            &st,
            exporter.as_ref(),
            entries,
            Some(source),
            kind,
            include_notes,
        )?,
        ShowroomExportEntries::Canon(entries) => build_export_canon(
            &st,
            exporter.as_ref(),
            entries,
            Some(source),
            kind,
            include_notes,
        )?,
    };
    if let Some(p) = req.page {
        if (p as i64) >= page_count {
            return Err(bad("页码超出演示稿页数"));
        }
    }
    // The in-process export is CPU-heavy: keep it off the async
    // runtime's threads (the subprocess era paid an exec instead).
    let pdf_form = form.clone();
    let pdf = tokio::task::spawn_blocking(move || deck_to_pdf(&deck, &pdf_form, req.page))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    Ok(Json(json!({
        "page_count": if req.page.is_some() { 1 } else { page_count },
        "form": form,
        "data_base64": b64e(&pdf),
    })))
}

#[derive(Deserialize)]
pub(crate) struct AssemblyReq {
    pub(crate) name: String,
    pub(crate) entries: Vec<IndexEntry>,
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
            translate_jobs: std::sync::Mutex::new(std::collections::HashMap::new()),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            guest_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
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
            }),
        )
        .await?;
        Ok(value)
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
            crate::routes_module_indexes::export_module_index_h(State(st.clone()), headers(&carol_token), Path(index_id.clone()))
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
            Json(ResolveShareReq { code: index_code }),
        )
        .await
        .unwrap();
        assert_eq!(resolved["share"]["item_kind"], "module_index");
        assert_eq!(resolved["share"]["item_id"], index_id);
        let Json(resolved) = resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq { code: deck_code }),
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
        )
        .await
        .unwrap();
        assert_eq!(exported["page_count"], 2);

        // Final state: bob's library carries both canonical
        // references; the deck never grew legacy pins; no
        // legacy index rows exist anywhere.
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
        assert!(
            store.showroom_pins(&item_id).unwrap().is_empty(),
            "a canonical deck share must not write legacy pins"
        );
        assert!(
            store.list_indexes(None).unwrap().is_empty(),
            "the canonical share chain must not create legacy indexes"
        );
        assert!(store.get_module_index(&index_id).unwrap().is_some());
    }

    /// Stock shares of legacy indexes keep the legacy door
    /// (line SR3-d's stated caliber for old shares): they
    /// still create, resolve and accept through the `index`
    /// kind exactly as before — the canonical kind is an
    /// addition, never an alias.
    #[tokio::test]
    async fn legacy_index_shares_keep_the_legacy_door() {
        let (st, group_id, root_token, bob_token, _carol_token, bob_id, _index_id, _item_id) =
            fixture("legacy");
        let legacy_id = {
            let store = st.store.lock().unwrap();
            store
                .create_index("旧索引", None, &group_id, "root", "company", Vec::new())
                .unwrap()
                .id
        };
        let share = create_share_h(&st, &root_token, "index", &legacy_id, &bob_id)
            .await
            .unwrap();
        let code = share["code"].as_str().unwrap().to_string();
        let share_id = share["share_id"].as_str().unwrap().to_string();
        let Json(resolved) = resolve_share(
            State(st.clone()),
            headers(&bob_token),
            Json(ResolveShareReq { code }),
        )
        .await
        .unwrap();
        assert_eq!(resolved["share"]["item_kind"], "index");
        assert_eq!(resolved["share"]["item_id"], legacy_id);
        accept_share(
            State(st.clone()),
            headers(&bob_token),
            Path(share_id),
            Json(AcceptReq { folder: None }),
        )
        .await
        .unwrap();
        let store = st.store.lock().unwrap();
        let library = store.list_library(&bob_id).unwrap();
        assert!(
            library.iter().any(|e| e["item_kind"] == "index" && e["item_id"] == legacy_id),
            "the legacy share must land in the library under its own kind: {library:?}"
        );
    }
}
