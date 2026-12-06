//! 审批域：审批队列/详情、投稿记录、我的提交与草稿发布。

use super::*;

/// Is this review-chain state word a waiting state? The
/// two-gate chain (relay-model DESIGN §2.3) waits at
/// `pending_dept` or `pending_admin`; the bare `pending`
/// is what a pre-chain server still answers, and stays
/// recognized so a new client keeps working against one.
pub(super) fn review_state_is_pending(state: &str) -> bool {
    matches!(state, "pending" | "pending_dept" | "pending_admin")
}

/// Does an entry's pin policy keep it following the latest
/// formal version? Read leniently, like the core's own
/// policy reads: only a well-formed "latest" policy is
/// latest — anything else (a fixed pin, an empty or damaged
/// payload) is a lock. The review face cannot see the
/// canonical face's own copy of this read (it is index-local),
/// so the same lenient rule stands here beside the review
/// helpers it feeds.
pub(super) fn canon_policy_is_latest(policy_json: &str) -> bool {
    serde_json::from_str::<Value>(policy_json)
        .ok()
        .and_then(|v| v.get("mode").and_then(Value::as_str).map(str::to_string))
        .as_deref()
        == Some("latest")
}

/// Approval-queue frames (prototype settings 审批 section). The
/// detail frame owns the rejection draft: the reason text lives and
/// dies with the frame — popping the frame abandons the draft,
/// which is deliberate (a half-written rejection must never leak
/// into another item's decision).
pub(super) enum ReviewFrame {
    Queue(ReviewQueueState),
    Detail(ReviewDetailState),
    /// F1: a P3 submission package's content preview. The
    /// manifest and page renders come from the staged package
    /// itself (GET /v1/submissions/:id/manifest + /files/:hash),
    /// never from the submitter's source library — what the
    /// reviewer sees is exactly what an approval would land.
    Submission(SubmissionDetailState),
}

pub(super) struct SubmissionDetailState {
    pub(super) sub_id: String,
    /// The endpoint's `{submission, manifest}` payload.
    pub(super) manifest: Option<Value>,
    pub(super) loaded: bool,
    /// Async P1-B: the manifest read is in flight (the
    /// frame renders its standing empty body meanwhile).
    pub(super) manifest_pending: bool,
    pub(super) load_error: String,
    pub(super) reject_open: bool,
    pub(super) reject_text: String,
}

#[derive(Default)]
pub(super) struct ReviewQueueState {
    pub(super) tab: usize, // 0 pending | 1 processed records
    /// The queue card the reviewer's single click last
    /// selected (line WS): the standard card's select
    /// signal made visible — the card wears the accent
    /// outline, and a double click opens its detail, the
    /// site-wide card caliber. Keyed "sub:<id>" /
    /// "item:<id>" / "rec:<id>" so the queue's three card
    /// sets never collide on one id.
    pub(super) selected: Option<String>,
}

pub(super) struct ReviewDetailState {
    pub(super) item_id: String,
    pub(super) reject_open: bool,
    pub(super) reject_text: String,
    /// Whether this frame's one content load has run.
    pub(super) content_loaded: bool,
    /// Canonical presentation rows (line SR3-c): built once
    /// per detail frame from the item's `canon_entries`.
    /// A legacy-anchored item carries no canonical entries
    /// and loads as an empty row set (line VK): the approval
    /// face reads canonical content only — its old index
    /// source read is retired with the old-format stock.
    /// None only before the frame's load has run.
    pub(super) canon_rows: Option<Vec<Value>>,
}

pub(super) struct ReviewState {
    pub(super) stack: NavStack<ReviewFrame>,
    pub(super) records: Vec<Value>,
    pub(super) records_loaded: bool,
    /// Async P1-B: the standing records load's slot, its
    /// per-leg landed rows (keyed by leg: "live" /
    /// "rejected" / "sub:rejected" / "sub:expired") and the
    /// legs still out — the load assembles in fixed leg
    /// order when the last leg lands.
    pub(super) records_state: CallState<()>,
    pub(super) records_leg_rows: std::collections::HashMap<String, Vec<Value>>,
    pub(super) records_pending: usize,
    /// Cross-page deep-jump source (nav ruler 3): the showroom
    /// review bar's reject action lands on the detail frame here;
    /// at the queue root a back row returns to the source page.
    pub(super) jump_source: Option<Page>,
    /// Each review card's frame rect from the previous
    /// render (line XF), keyed by the card's queue key
    /// ("sub:…" / "item:…" / "rec:…") or "mine:<id>" for
    /// the my-submissions cards. The standard card's
    /// gesture signals are read over the WHOLE card, and
    /// that read must be allocated before the card's own
    /// buttons exist — the fork's hit test hands a click
    /// to the last widget created over the point
    /// (hit_test's tie rule), so a whole-card interact
    /// allocated after the card would sit on top of
    /// 通过 / 驳回 / 查看 (and the reject draft's text
    /// field) and take their clicks. The previous
    /// frame's rect is the seat — the same previous-pass
    /// basis egui's own hit test reads — refreshed from
    /// the card's frame response after every render and
    /// pruned against each list as it renders.
    pub(super) card_rects: std::collections::HashMap<String, egui::Rect>,
}

impl ReviewState {
    pub(super) fn new() -> Self {
        Self {
            stack: NavStack::new(ReviewFrame::Queue(ReviewQueueState::default())),
            records: vec![],
            records_loaded: false,
            records_state: CallState::Idle,
            records_leg_rows: Default::default(),
            records_pending: 0,
            jump_source: None,
            card_rects: std::collections::HashMap::new(),
        }
    }
}

/// What a review write's success settles beyond its
/// verdict line (async P2-C): the synchronous acts returned
/// a bool and each caller settled its own surface — the
/// detail frames popped, the queue's rejection draft
/// cleared. The landing now runs in the fill-in, so the
/// settlement rides in the context and is applied only
/// when the frame it names is still the one on top.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReviewAfter {
    None,
    PopDetail,
    PopSubmission,
    ClearSubReject,
}

/// Fill-in context for one TM review write (async P2-C,
/// DESIGN ~/workspace/qimu-async/DESIGN.md §2/§5-P2):
/// everything the landing handler needs that the
/// synchronous acts read off their own stack. One entry
/// lives in `App::review_write_ctx` per in-flight (or
/// lane-queued) write, keyed by the TM token; the entry
/// retires when its event lands (or is voided at the
/// drain's door).
pub(super) struct ReviewWriteCtx {
    pub(super) target_id: String,
    /// Submission-family writes (a submission's review, a
    /// submission's withdrawal) share the `submission:{id}`
    /// lane; showroom decisions ride `showroom-item:{id}`.
    pub(super) submission: bool,
    pub(super) started: std::time::Instant,
    /// The success line, word for word as the synchronous
    /// seat spoke it. None for the silent wall act, whose
    /// synchronous seat discarded the result entirely.
    pub(super) ok_text: Option<String>,
    /// Failure-line prefix: `审批失败：` for the acts,
    /// `撤回失败：` for the withdrawal.
    pub(super) err_prefix: &'static str,
    pub(super) after: ReviewAfter,
    /// The showroom wall's one-click approve: its
    /// synchronous seat ignored the outcome and refreshed
    /// unconditionally — the landing does exactly that and
    /// nothing else.
    pub(super) silent: bool,
    /// The acts invalidate the handled-records snapshot on
    /// success; the withdrawal never did.
    pub(super) records: bool,
}

impl App {
    /// The review detail's canonical presentation rows
    /// (line SR3-c): one row per entry of a canon-anchored
    /// item's `canon_entries` — the set the list read
    /// resolved through the unified chain, the #20.1.3
    /// published face's own read — enriched with the
    /// version's own facts (its module's name, its number)
    /// and its landed language's page titles, read through
    /// the same per-version doors the canonical faces read
    /// (`/v1/module-versions/{id}` and its pages list). An
    /// approval publishes exactly the set these rows show.
    /// A version door that does not answer leaves the row
    /// standing on the entry's own facts (policy, language)
    /// with an empty number and no pages — the entry set
    /// itself never depends on the enrichment.
    pub(super) fn review_canon_rows(&self, item: &Value) -> Vec<Value> {
        let entries = item["canon_entries"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in &entries {
            let version_id = s(entry, "version_id");
            let language = s(entry, "language");
            let detail = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}"),
                    None,
                )
                .ok();
            let module_name = detail
                .as_ref()
                .and_then(|d| d.get("module"))
                .map(|m| s(m, "name"))
                .unwrap_or_default();
            let number = detail
                .as_ref()
                .and_then(|d| d.get("version"))
                .map(|v| s(v, "number"))
                .unwrap_or_default();
            let pages = self
                .call_work(
                    "GET",
                    &format!(
                        "/v1/module-versions/{version_id}/pages?language={language}"
                    ),
                    None,
                )
                .ok();
            let page_list = pages
                .as_ref()
                .and_then(|p| p.get("pages").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            rows.push(json!({
                "module_name": module_name,
                "version_id": version_id,
                "number": number,
                "language": language,
                "is_latest": canon_policy_is_latest(&s(entry, "policy_json")),
                "page_count": page_list.len(),
                "page_titles": page_list
                    .iter()
                    .take(3)
                    .map(|pg| s(pg, "title"))
                    .collect::<Vec<_>>(),
            }));
        }
        rows
    }

    /// Whether a review-family write for this target is in
    /// flight (or queued on its lane): while one is, a
    /// second decision for the same target is refused at
    /// the act — its premise (the standing pending row)
    /// settles with the first landing, which speaks for
    /// both. The overdue bound is the standing 150 s rule.
    fn review_write_in_flight(&self, submission: bool, target_id: &str) -> bool {
        self.review_write_ctx.values().any(|c| {
            c.submission == submission
                && c.target_id == target_id
                && c.started.elapsed() < std::time::Duration::from_secs(150)
        })
    }

    /// Send one review write on the TM (async P2-C): the
    /// target's lane serializes its writes in submission
    /// order. On a submission-point refusal nothing has
    /// queued — the landing runs on the spot with the
    /// refusal as its failure, in the synchronous failure's
    /// own words.
    fn review_write_submit(
        &mut self,
        kind: RemoteKind,
        method: &str,
        path: String,
        body: Option<Value>,
        ctx: ReviewWriteCtx,
    ) {
        let lane = if ctx.submission {
            format!("submission:{}", ctx.target_id)
        } else {
            format!("showroom-item:{}", ctx.target_id)
        };
        match self.remote_submit_rest(kind, &lane, method, path, body, None) {
            SubmitResult::Flight(token) => {
                self.review_write_ctx.insert(token, ctx);
            }
            SubmitResult::Gated(f) | SubmitResult::Refused(f) => {
                self.on_review_write_landed(kind, Err(f), Some(ctx));
            }
        }
    }

    /// Fill-in for a review write (async P2-C): the
    /// synchronous landing, replayed against the landed
    /// outcome — same verdict line, same records
    /// invalidation, same refresh, and the caller's
    /// settlement (frame pop / draft clear) applied only
    /// when the surface it names is still the standing one.
    pub(super) fn on_review_write_landed(
        &mut self,
        _kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<ReviewWriteCtx>,
    ) {
        // A missing context means the identity context was
        // reset under the flight (its landing is void by the
        // generation check's own rule); nothing lands.
        let Some(ctx) = ctx else { return };
        if ctx.silent {
            self.refresh_all();
            return;
        }
        match outcome {
            Ok(_) => {
                if let Some(text) = &ctx.ok_text {
                    self.msg = text.clone();
                }
                if ctx.records {
                    self.review.records_loaded = false;
                }
                self.refresh_all();
                match ctx.after {
                    ReviewAfter::None => {}
                    ReviewAfter::PopDetail => {
                        if matches!(self.review.stack.top(),
                            ReviewFrame::Detail(d) if d.item_id == ctx.target_id)
                        {
                            self.review.stack.pop();
                        }
                    }
                    ReviewAfter::PopSubmission => {
                        if matches!(self.review.stack.top(),
                            ReviewFrame::Submission(d) if d.sub_id == ctx.target_id)
                        {
                            self.review.stack.pop();
                        }
                    }
                    ReviewAfter::ClearSubReject => {
                        if self
                            .sub_reject
                            .as_ref()
                            .is_some_and(|(id, _)| *id == ctx.target_id)
                        {
                            self.sub_reject = None;
                        }
                    }
                }
            }
            Err(e) => {
                self.msg = format!("{}{}", ctx.err_prefix, e.into_string());
            }
        }
    }

    /// One review decision against the server's manual approval
    /// flow. Rejection requires a reason (server-enforced).
    /// Async P2-C: the gates stay on this seat and speak as
    /// before; the POST rides the TM and its verdict lands
    /// in `on_review_write_landed`.
    pub(super) fn review_act(
        &mut self,
        item_id: &str,
        state: &str,
        note: &str,
        after: ReviewAfter,
    ) {
        if !self.require_org_online("审批演示厅投稿") {
            return;
        }
        if !self.need_identity("审批演示厅投稿") {
            return;
        }
        if self.review_write_in_flight(false, item_id) {
            return;
        }
        let mut body = json!({ "state": state });
        if !note.is_empty() {
            body["note"] = json!(note);
        }
        let ctx = ReviewWriteCtx {
            target_id: item_id.to_string(),
            submission: false,
            started: std::time::Instant::now(),
            ok_text: Some(if state == "live" {
                "已通过".into()
            } else {
                "已驳回".into()
            }),
            err_prefix: "审批失败：",
            after,
            silent: false,
            records: true,
        };
        self.review_write_submit(
            RemoteKind::ReviewShowroomAct,
            "POST",
            format!("/v1/showroom/{item_id}/review"),
            Some(body),
            ctx,
        );
    }

    /// The showroom wall's one-click approve (async P2-C):
    /// the synchronous seat discarded the call's result and
    /// refreshed unconditionally, with no gate beyond the
    /// button's own identity check — the TM act keeps
    /// exactly that shape (see `ReviewWriteCtx::silent`).
    pub(super) fn review_act_silent(&mut self, item_id: &str) {
        if self.review_write_in_flight(false, item_id) {
            return;
        }
        let ctx = ReviewWriteCtx {
            target_id: item_id.to_string(),
            submission: false,
            started: std::time::Instant::now(),
            ok_text: None,
            err_prefix: "",
            after: ReviewAfter::None,
            silent: true,
            records: false,
        };
        self.review_write_submit(
            RemoteKind::ReviewShowroomAct,
            "POST",
            format!("/v1/showroom/{item_id}/review"),
            Some(json!({ "state": "live" })),
            ctx,
        );
    }

    /// One review decision on a P3 submission. Approval runs the
    /// server-side landing transaction — the response only comes
    /// back once the content has actually landed (or rolled back,
    /// leaving the submission pending with the reason recorded).
    /// Rejection requires a reason (server-enforced, returned to
    /// the submitter verbatim). Async P2-C: as `review_act`.
    pub(super) fn review_submission_act(
        &mut self,
        sub_id: &str,
        state: &str,
        note: &str,
        after: ReviewAfter,
    ) {
        if !self.require_org_online("审批演示厅投稿") {
            return;
        }
        if !self.need_identity("审批演示厅投稿") {
            return;
        }
        if self.review_write_in_flight(true, sub_id) {
            return;
        }
        let mut body = json!({ "state": state });
        if !note.is_empty() {
            body["note"] = json!(note);
        }
        let ctx = ReviewWriteCtx {
            target_id: sub_id.to_string(),
            submission: true,
            started: std::time::Instant::now(),
            ok_text: Some(if state == "live" {
                "已通过并落地".into()
            } else {
                "已驳回".into()
            }),
            err_prefix: "审批失败：",
            after,
            silent: false,
            records: true,
        };
        self.review_write_submit(
            RemoteKind::ReviewSubmissionAct,
            "POST",
            format!("/v1/submissions/{sub_id}/review"),
            Some(body),
            ctx,
        );
    }

    /// Withdraw one of my submissions (async P2-C,
    /// handed over from the P2-B line: the DELETE belongs
    /// to the submission lifecycle and this surface owns
    /// it). Rides the submission's own lane behind any
    /// in-flight decision for it — both are deliberate
    /// gestures and the lane keeps their order.
    pub(super) fn submission_withdraw(&mut self, sub_id: &str) {
        let ctx = ReviewWriteCtx {
            target_id: sub_id.to_string(),
            submission: true,
            started: std::time::Instant::now(),
            ok_text: Some("已撤回".into()),
            err_prefix: "撤回失败：",
            after: ReviewAfter::None,
            silent: false,
            records: false,
        };
        self.review_write_submit(
            RemoteKind::ReviewWithdraw,
            "DELETE",
            format!("/v1/submissions/{sub_id}"),
            None,
            ctx,
        );
    }

    /// Handled records = approved + rejected items that carry a
    /// review stamp (reviewer / time / reason).
    pub(super) fn review_records_load(&mut self) {
        // Async P1-B (DESIGN §1.4 A class): the records legs
        // ride the TM in parallel — the two showroom states,
        // plus the two submission states for a super — and
        // `review_records_leg` assembles them in the
        // synchronous version's fixed order when the last
        // leg lands. A failed leg contributes nothing, as
        // its `if let Ok` did.
        if matches!(self.review.records_state, CallState::Pending { .. }) {
            return;
        }
        self.review.records_leg_rows.clear();
        let mut legs: Vec<(&'static str, String)> = vec![
            ("live", "/v1/showroom?state=live".to_string()),
            ("rejected", "/v1/showroom?state=rejected".to_string()),
        ];
        if self.role() == "super" {
            legs.push((
                "sub:rejected",
                "/v1/submissions?state=rejected".to_string(),
            ));
            legs.push((
                "sub:expired",
                "/v1/submissions?state=expired".to_string(),
            ));
        } else if self.role() == "dept_admin" {
            // A department head's handled records include
            // the submissions carrying their decisions; the
            // server scopes this leg to exactly those rows.
            legs.push((
                "sub:rejected",
                "/v1/submissions?state=rejected".to_string(),
            ));
        }
        self.review.records_pending = legs.len();
        self.review.records_state = CallState::Pending {
            token: 0,
            started: std::time::Instant::now(),
        };
        for (leg, path) in legs {
            match self.remote_submit_get(RemoteKind::ReviewRecords, leg, path) {
                SubmitResult::Flight(_) => {}
                SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                    self.review_records_leg(leg, Err(fail));
                }
            }
        }
    }

    /// One records leg's landing (async P1-B): transform and
    /// stash the leg's rows; when the last leg lands,
    /// assemble the records in fixed leg order (the
    /// synchronous concatenation order), sorted by review
    /// time, and mark the load done.
    fn review_records_leg(&mut self, leg: &str, outcome: Result<Value, CallFail>) {
        if !matches!(self.review.records_state, CallState::Pending { .. }) {
            return;
        }
        let mut rows: Vec<Value> = Vec::new();
        if let Ok(v) = outcome {
            if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                if let Some(sub_state) = leg.strip_prefix("sub:") {
                    // P3 submissions: a rejected submission produces no
                    // showroom row, so its processed record comes from the
                    // submissions table itself (landed submissions are already
                    // represented by their live showroom records above — never
                    // counted twice).
                    for sub in arr {
                        rows.push(json!({
                            "id": s(sub, "id"),
                            "title": s(sub, "title"),
                            "state": sub_state,
                            "submitted_by": s(sub, "submitter_name"),
                            "reviewed_by": s(sub, "reviewed_by"),
                            "reviewed_ms": i(sub, "reviewed_ms"),
                            "review_note": s(sub, "review_note"),
                        }));
                    }
                } else {
                    rows = arr
                        .iter()
                        .cloned()
                        .filter(|x| i(x, "reviewed_ms") > 0)
                        .collect();
                }
            }
        }
        self.review.records_leg_rows.insert(leg.to_string(), rows);
        self.review.records_pending = self.review.records_pending.saturating_sub(1);
        if self.review.records_pending == 0 {
            let mut all: Vec<Value> = Vec::new();
            for leg in ["live", "rejected", "sub:rejected", "sub:expired"] {
                if let Some(rows) = self.review.records_leg_rows.get(leg) {
                    all.extend(rows.iter().cloned());
                }
            }
            all.sort_by_key(|x| -i(x, "reviewed_ms"));
            self.review.records = all;
            self.review.records_loaded = true;
            self.review.records_state = CallState::Idle;
            self.review.records_leg_rows.clear();
        }
    }

    /// The review surfaces' TM fill-in (async P1-B): the
    /// records legs and the submission manifest read.
    pub(super) fn on_review_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::ReviewRecords => {
                self.review_records_leg(&ev.res_key.clone(), ev.outcome);
            }
            RemoteKind::ReviewManifest => {
                let sub_id = ev.res_key.clone();
                if let ReviewFrame::Submission(d) = self.review.stack.top_mut() {
                    if d.sub_id == sub_id && d.manifest_pending {
                        d.manifest_pending = false;
                        match ev.outcome {
                            Ok(v) => d.manifest = Some(v),
                            Err(e) => d.load_error = e.into_string(),
                        }
                        d.loaded = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// 「我的提交」 (Settings, named users): the submitter's own
    /// P3 submissions with their review state — pending in the
    /// server's staging zone, landed (as organization content +
    /// a live showroom entry), or rejected with the reviewer's
    /// reason verbatim. A pending submission can be withdrawn
    /// here; resubmission happens from the index detail, where it
    /// automatically supersedes the rejected row.
    pub(super) fn my_submissions_body(&mut self, ui: &mut egui::Ui) {
        let subs = self.my_submissions.clone();
        if subs.is_empty() {
            return;
        }
        let mut withdraw: Option<String> = None;
        let mut goto_showroom = false;
        let online = self.org_online();
        for sub in &subs {
            let state = s(sub, "state");
            let sub_id = s(sub, "id");
            let card_key = format!("mine:{sub_id}");
            // The whole-card gesture read (line XF),
            // allocated BEFORE the card so the card's own
            // buttons keep their own rects in the hit
            // test; the rect is the previous frame's
            // (ReviewState::card_rects). This face reads
            // no select/open signal — the read exists to
            // carry the right-click menu below, which
            // until now hung on the frame's hover-only
            // response and could never open.
            let signals = self.review.card_rects.get(&card_key).map(|rect| {
                std_card_signals(
                    ui,
                    *rect,
                    ui.id().with(("review_mine_card", sub_id.as_str())),
                    egui::Sense::click(),
                )
            });
            let resp = standard_card_v(
                ui,
                false,
                None,
                false,
                if state == "rejected" || state == "expired" {
                    CardVariant::Rejected
                } else {
                    CardVariant::Normal
                },
                |ui| {
                    // Fill the settings content area like the
                    // settings_card sections do (user ruling
                    // 2026-11-30): this body lives outside
                    // settings_ui.rs, and without the pin its
                    // card shrinks to the widest text row.
                    ui.set_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(s(sub, "title"))
                            .size(13.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    // The standard card's structure (line
                    // WS): the state pill rides the tag row
                    // as a caller chip, the facts sit below
                    // the dashed rule in the meta slot.
                    card_tag_row(ui, &CardTags::default(), |ui| {
                        match state.as_str() {
                            "pending_dept" => {
                                badge(ui, tr("待部门审核"), BadgeTone::Warn)
                            }
                            "pending_admin" => {
                                badge(ui, tr("待管理员发布"), BadgeTone::Warn)
                            }
                            "pending" => badge(ui, tr("待审"), BadgeTone::Warn),
                            "landed" => badge(ui, tr("已落地"), BadgeTone::Ok),
                            "expired" => badge(ui, tr("已过期"), BadgeTone::Bad),
                            _ => badge(ui, tr("被驳回"), BadgeTone::Bad),
                        }
                    });
                    std_list_card_meta(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {} {} · {} {}",
                                fmt_time(i(sub, "created_ms")),
                                i(sub, "entry_count"),
                                tr("个模块"),
                                i(sub, "page_count"),
                                tr("页")
                            ))
                            .size(11.0)
                            .color(palette_color(TEXT_FAINT)),
                        );
                        let note = s(sub, "note");
                        if !note.is_empty() {
                            ui.label(
                                egui::RichText::new(format!("{}：{}", tr("提交说明"), note))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        if state == "rejected" {
                            let reason = s(sub, "review_note");
                            if !reason.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}：{}",
                                        tr("驳回理由"),
                                        reason
                                    ))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            ui.label(
                                egui::RichText::new(tr(
                                    "修改后在索引详情重新提交即可（会自动关联本次驳回）",
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_FAINT)),
                            );
                        }
                        if state == "expired" {
                            // The sweep stamps the explanation into
                            // review_note; show it verbatim, then the
                            // way back in (a fresh submission from the
                            // index detail supersedes this row).
                            let reason = s(sub, "review_note");
                            if !reason.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}：{}",
                                        tr("过期说明"),
                                        reason
                                    ))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            ui.label(
                                egui::RichText::new(tr(
                                    "在索引详情重新提交即可（会自动关联本次过期）",
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_FAINT)),
                            );
                        }
                        ui.horizontal(|ui| {
                            if review_state_is_pending(&state)
                                && online
                                && btn_danger(ui, tr("撤回")).clicked()
                            {
                                withdraw = Some(s(sub, "id"));
                            }
                            if state == "landed"
                                && btn_default(ui, tr("去演示厅查看")).clicked()
                            {
                                goto_showroom = true;
                            }
                        });
                    });
                },
            );
            // Right-click mirror (line WS): the card's two
            // standing actions under the shared menu
            // construction, gated exactly as the card-face
            // buttons above are.
            let mut nodes: Vec<CardMenuNode> = Vec::new();
            if review_state_is_pending(&state) && online {
                nodes.push(CardMenuNode::item(0, tr("撤回")));
            }
            if state == "landed" {
                nodes.push(CardMenuNode::item(1, tr("去演示厅查看")));
            }
            if !nodes.is_empty() {
                if let Some(signals) = &signals {
                    match card_context_menu(&signals.response, 160.0, &nodes) {
                        Some(0) => withdraw = Some(s(sub, "id")),
                        Some(1) => goto_showroom = true,
                        _ => {}
                    }
                }
            }
            self.review.card_rects.insert(card_key, resp.response.rect);
            ui.add_space(8.0);
        }
        // Prune the gesture rects of cards that left
        // this list (line XF); the queue faces' keys
        // ride along untouched.
        self.review.card_rects.retain(|k, _| {
            !k.starts_with("mine:")
                || subs
                    .iter()
                    .any(|sub| *k == format!("mine:{}", s(sub, "id")))
        });
        if let Some(id) = withdraw {
            self.submission_withdraw(&id);
        }
        if goto_showroom {
            self.page = Page::Showroom;
            self.showroom.zone = "org".into();
            self.showroom.folder = None;
            self.showroom.folder_anchor = None;
        }
    }

    /// Approval queue (Settings, super only): the GUI face of the
    /// server's manual review flow, on a drill-down stack — Queue
    /// frame (待审批 / 已处理记录 tabs) → Detail frame (source pages
    /// + approve / reject-with-reason). Governance settings are a
    /// later phase (route plan); this is the queue only.
    /// Human text for a publication scope (§7.8). One place, so the
    /// approval card and the publish dialog word the same tier the
    /// same way — an approver must be able to read "who will see this"
    /// off the card without opening anything.
    pub(super) fn scope_label(&self, scope: &str) -> String {
        let scope = if scope.is_empty() {
            qimu_core::store::SCOPE_ORG_PUBLIC
        } else {
            scope
        };
        match scope {
            "org_public" => tr("全公司").to_string(),
            "parent_org" => tr("上级组织").to_string(),
            "dept_sub" => tr("本部门及子部门").to_string(),
            "dept" => tr("仅本部门").to_string(),
            "private" => tr("未公开").to_string(),
            other => match other.strip_prefix(qimu_core::store::SCOPE_GROUP_PREFIX) {
                Some(gid) => {
                    let name = self
                        .my_teams
                        .iter()
                        .find(|g| s(g, "id") == gid)
                        .map(|g| s(g, "name"))
                        .unwrap_or_else(|| tr("群组").to_string());
                    format!("{}：{name}", tr("群组"))
                }
                None => tr("未公开").to_string(),
            },
        }
    }

    /// The showroom folder an item is filed under, as a display name.
    pub(super) fn showroom_folder_label(&self, folder_id: &str) -> String {
        if folder_id.is_empty() {
            return tr("未分类").to_string();
        }
        self.folders
            .iter()
            .find(|f| s(*f, "id") == folder_id)
            .map(|f| s(f, "name"))
            .unwrap_or_else(|| tr("未分类").to_string())
    }

    pub(super) fn review_queue_body(&mut self, ui: &mut egui::Ui) {
        if matches!(self.review.stack.top(), ReviewFrame::Detail(_)) {
            self.review_detail_body(ui);
            return;
        }
        if matches!(self.review.stack.top(), ReviewFrame::Submission(_)) {
            self.submission_detail_body(ui);
            return;
        }
        // Cross-page deep jump (nav ruler 3): this stack was
        // entered from the showroom review bar. No back link
        // at the root: the jump's return is the bottom bar's
        // back button, whose Settings arm takes the jump's
        // landing at the queue root (back convergence, user
        // ruling 2026-12-06 17:50).
        let tab = match self.review.stack.top() {
            ReviewFrame::Queue(q) => q.tab,
            _ => 0,
        };
        let queue_selected = match self.review.stack.top() {
            ReviewFrame::Queue(q) => q.selected.clone(),
            _ => None,
        };
        if tab == 1 && !self.review.records_loaded {
            self.review_records_load();
        }
        let mut new_tab: Option<usize> = None;
        if let Some(t) = segmented(ui, &[tr("待审批"), tr("已处理记录")], tab, SegStyle::Soft)
        {
            new_tab = Some(t);
        }
        ui.add_space(10.0);
        let mut open_detail: Option<(String, bool)> = None;
        let mut approve: Option<String> = None;
        // A queue card's select signal (line WS), written
        // back to the queue state after the render.
        let mut select_key: Option<String> = None;
        if tab == 0 {
            let pending = self.showroom_pending.clone();
            let subs = self.submissions_pending.clone();
            let mut approve_sub: Option<String> = None;
            let mut open_sub: Option<String> = None;
            let mut confirm_sub_reject: Option<(String, String)> = None;
            let mut cancel_sub_reject = false;
            let mut reject_draft = self.sub_reject.clone();
            for sub in &subs {
                let sid = s(sub, "id");
                let title = s(sub, "title");
                let landing = format!(
                    "{} {} · {} {}",
                    tr("发布到"),
                    self.showroom_folder_label(&s(sub, "folder_id")),
                    tr("公开范围"),
                    self.scope_label(&s(sub, "scope"))
                );
                let sub_key = format!("sub:{sid}");
                // The whole-card gesture read (line XF),
                // allocated BEFORE the card so the card's
                // own buttons (and the reject draft's text
                // field) keep their own rects in the hit
                // test; the rect is the previous frame's
                // (ReviewState::card_rects).
                let signals = self.review.card_rects.get(&sub_key).map(|rect| {
                    std_card_signals(
                        ui,
                        *rect,
                        ui.id().with(("review_sub_card", sid.as_str())),
                        egui::Sense::click(),
                    )
                });
                let resp = std_list_card(
                    ui,
                    queue_selected.as_deref() == Some(sub_key.as_str()),
                    |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&title).size(13.0).color(palette_color(TEXT_MAIN)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            ui.vertical(|ui| {
                                if btn_primary(ui, tr("通过")).clicked() {
                                    approve_sub = Some(sid.clone());
                                }
                                if btn_danger(ui, tr("驳回…")).clicked() {
                                    reject_draft = Some((sid.clone(), String::new()));
                                }
                                if btn_default(ui, tr("查看内容")).clicked() {
                                    open_sub = Some(sid.clone());
                                }
                            });
                        });
                    });
                    // The standard card's tag row (line WS):
                    // the state pill and the package mark as
                    // caller chips, above the meta slot.
                    card_tag_row(ui, &CardTags::default(), |ui| {
                        match s(sub, "state").as_str() {
                            "pending_dept" => {
                                badge(ui, tr("待部门审核"), BadgeTone::Warn)
                            }
                            "pending_admin" => badge(
                                ui,
                                tr("待管理员发布"),
                                BadgeTone::Warn,
                            ),
                            _ => badge(ui, tr("待审"), BadgeTone::Warn),
                        }
                        badge(ui, tr("提交包"), BadgeTone::Info);
                    });
                    std_list_card_meta(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} · {} · {} {} · {} {}",
                                tr("提交人"),
                                s(sub, "submitter_name"),
                                fmt_time(i(sub, "created_ms")),
                                i(sub, "entry_count"),
                                tr("个模块"),
                                i(sub, "page_count"),
                                tr("页")
                            ))
                            .size(11.0)
                            .color(palette_color(TEXT_FAINT)),
                        );
                        ui.label(
                            egui::RichText::new(&landing)
                                .size(11.0)
                                .color(palette_color(TEXT_FAINT)),
                        );
                    });
                    let note = s(sub, "note");
                    if !note.is_empty() {
                        ui.label(
                            egui::RichText::new(format!("{}：{}", tr("提交说明"), note))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    if reject_draft.as_ref().map(|(rid, _)| rid) == Some(&sid) {
                        if let Some((_, draft)) = &mut reject_draft {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(tr("驳回理由（必填，会原样回到提交人）"))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.text_edit_singleline(draft);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !draft.trim().is_empty(),
                                        egui::Button::new(tr("确认驳回")),
                                    )
                                    .clicked()
                                {
                                    confirm_sub_reject = Some((sid.clone(), draft.clone()));
                                }
                                if ui.button(tr("取消")).clicked() {
                                    cancel_sub_reject = true;
                                }
                            });
                        }
                    }
                    },
                );
                // The standard card's gestures + the
                // right-click mirror (line WS), read over
                // the whole card (line XF): a single click
                // selects, a double click opens the package
                // preview — the 查看内容 button's landing,
                // except while this card's reject draft is
                // being edited, when the double click
                // belongs to the editor. The menu mirrors
                // the card-face buttons with their exact
                // acts (驳回… opens the in-card reason
                // draft, as the button does).
                self.review
                    .card_rects
                    .insert(sub_key.clone(), resp.response.rect);
                if let Some(signals) = &signals {
                    if signals.open
                        && reject_draft.as_ref().map(|(rid, _)| rid) != Some(&sid)
                    {
                        open_sub = Some(sid.clone());
                    } else if signals.select {
                        select_key = Some(sub_key.clone());
                    }
                    match card_context_menu(
                        &signals.response,
                        160.0,
                        &[
                            CardMenuNode::item(0, tr("通过")),
                            CardMenuNode::item(1, tr("驳回…")),
                            CardMenuNode::item(2, tr("查看内容")),
                        ],
                    ) {
                        Some(0) => approve_sub = Some(sid.clone()),
                        Some(1) => {
                            reject_draft = Some((sid.clone(), String::new()))
                        }
                        Some(2) => open_sub = Some(sid.clone()),
                        _ => {}
                    }
                }
                ui.add_space(8.0);
            }
            for item in &pending {
                let iid = s(item, "id");
                // The cover (line WU): a canon item covers
                // from its presentation's first page, served
                // by the server's presentation thumb channel
                // — the anchor lives in the organization's
                // store, so the module-version thumb chain
                // this card used before could only ever
                // answer the placeholder for org-hosted
                // content (and the local leg only helped a
                // reviewer whose own library held the item).
                // A legacy-anchored item has no canonical
                // cover: the approval face does not read the
                // old index cover chain (line VK), so its card
                // stands coverless and the placeholder renders
                // its title.
                let tex = if s(item, "canon_index_id").is_empty() {
                    None
                } else {
                    self.presentation_thumb(&iid, 0)
                };
                let title = s(item, "title");
                let src_name = self
                    .indexes
                    .iter()
                    .find(|x| s(x, "id") == s(item, "source_index_id"))
                    .map(|x| s(x, "name"))
                    .unwrap_or_else(|| s(item, "source_index_id"));
                let landing = format!(
                    "{} {} · {} {}",
                    tr("发布到"),
                    self.showroom_folder_label(&s(item, "folder_id")),
                    tr("公开范围"),
                    self.scope_label(&s(item, "scope"))
                );
                let item_key = format!("item:{iid}");
                // The whole-card gesture read (line XF),
                // allocated BEFORE the card so the card's
                // own buttons keep their own rects in the
                // hit test; the rect is the previous
                // frame's (ReviewState::card_rects).
                let signals = self.review.card_rects.get(&item_key).map(|rect| {
                    std_card_signals(
                        ui,
                        *rect,
                        ui.id().with(("review_item_card", iid.as_str())),
                        egui::Sense::click(),
                    )
                });
                let resp = std_list_card(
                    ui,
                    queue_selected.as_deref() == Some(item_key.as_str()),
                    |ui| {
                    ui.horizontal(|ui| {
                        slide_cover(ui, tex, tr("演示稿"), &title, "", 84.0);
                        ui.label(
                            egui::RichText::new(&title)
                                .size(13.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            ui.vertical(|ui| {
                                if btn_primary(ui, tr("通过")).clicked() {
                                    approve = Some(iid.clone());
                                }
                                if btn_danger(ui, tr("驳回…")).clicked() {
                                    open_detail = Some((iid.clone(), true));
                                }
                                if btn_default(ui, tr("查看")).clicked() {
                                    open_detail = Some((iid.clone(), false));
                                }
                            });
                        });
                    });
                    // The standard card's tag row (line
                    // WS): the state pill as a caller chip,
                    // above the meta slot.
                    card_tag_row(ui, &CardTags::default(), |ui| {
                        match s(item, "state").as_str() {
                            "pending_dept" => {
                                badge(ui, tr("待部门审核"), BadgeTone::Warn)
                            }
                            "pending_admin" => badge(
                                ui,
                                tr("待管理员发布"),
                                BadgeTone::Warn,
                            ),
                            _ => badge(ui, tr("待审"), BadgeTone::Warn),
                        }
                    });
                    std_list_card_meta(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} · {} · {} {}",
                                tr("提交人"),
                                s(item, "submitted_by"),
                                fmt_time(i(item, "created_ms")),
                                tr("来源索引"),
                                src_name
                            ))
                            .size(11.0)
                            .color(palette_color(TEXT_FAINT)),
                        );
                        ui.label(
                            egui::RichText::new(&landing)
                                .size(11.0)
                                .color(palette_color(TEXT_FAINT)),
                        );
                    });
                    },
                );
                // The standard card's gestures + the
                // right-click mirror (line WS), read over
                // the whole card (line XF): a single click
                // selects, a double click opens the detail
                // — the 查看 button's landing. The menu
                // mirrors the card-face buttons with their
                // exact acts (驳回… opens the detail with
                // its reject form raised, as the button
                // does).
                self.review
                    .card_rects
                    .insert(item_key.clone(), resp.response.rect);
                if let Some(signals) = &signals {
                    if signals.open {
                        open_detail = Some((iid.clone(), false));
                    } else if signals.select {
                        select_key = Some(item_key.clone());
                    }
                    match card_context_menu(
                        &signals.response,
                        160.0,
                        &[
                            CardMenuNode::item(0, tr("通过")),
                            CardMenuNode::item(1, tr("驳回…")),
                            CardMenuNode::item(2, tr("查看")),
                        ],
                    ) {
                        Some(0) => approve = Some(iid.clone()),
                        Some(1) => open_detail = Some((iid.clone(), true)),
                        Some(2) => open_detail = Some((iid.clone(), false)),
                        _ => {}
                    }
                }
                ui.add_space(8.0);
            }
            // Prune the gesture rects of queue cards
            // that left the pending lists (line XF); the
            // records' and my-submissions' keys ride
            // along untouched.
            self.review.card_rects.retain(|k, _| {
                !(k.starts_with("sub:") || k.starts_with("item:"))
                    || subs.iter().any(|sub| *k == format!("sub:{}", s(sub, "id")))
                    || pending
                        .iter()
                        .any(|item| *k == format!("item:{}", s(item, "id")))
            });
            if let Some(sid) = open_sub {
                self.review.stack.push(ReviewFrame::Submission(SubmissionDetailState {
                    sub_id: sid,
                    manifest: None,
                    loaded: false,
                    manifest_pending: false,
                    load_error: String::new(),
                    reject_open: false,
                    reject_text: String::new(),
                }));
            }
            if let Some(sid) = approve_sub {
                self.review_submission_act(&sid, "live", "", ReviewAfter::None);
            }
            if let Some((sid, note)) = confirm_sub_reject {
                // Async P2-C: the draft clears in the act's
                // landing on success (ReviewAfter::ClearSubReject);
                // the local draft bookkeeping below only mirrors
                // this frame's own editing state.
                self.review_submission_act(&sid, "rejected", &note, ReviewAfter::ClearSubReject);
            }
            if cancel_sub_reject {
                reject_draft = None;
            }
            self.sub_reject = reject_draft;
        } else {
            let records = self.review.records.clone();
            for item in &records {
                let rejected = s(item, "state") == "rejected";
                let expired = s(item, "state") == "expired";
                let rec_key = format!("rec:{}", s(item, "id"));
                let resp = standard_card_v(
                    ui,
                    queue_selected.as_deref() == Some(rec_key.as_str()),
                    None,
                    false,
                    if rejected || expired {
                        CardVariant::Rejected
                    } else {
                        CardVariant::Normal
                    },
                    |ui| {
                        ui.label(
                            egui::RichText::new(s(item, "title"))
                                .size(13.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        // The standard card's structure
                        // (line WS): the outcome pill rides
                        // the tag row, the facts sit in the
                        // meta slot below the dashed rule.
                        card_tag_row(ui, &CardTags::default(), |ui| {
                            badge(
                                ui,
                                if expired {
                                    tr("已过期")
                                } else if rejected {
                                    tr("已驳回")
                                } else {
                                    tr("已通过")
                                },
                                if rejected || expired {
                                    BadgeTone::Bad
                                } else {
                                    BadgeTone::Ok
                                },
                            );
                        });
                        std_list_card_meta(ui, |ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {} · {}",
                                    tr("审批人"),
                                    s(item, "reviewed_by"),
                                    fmt_time(i(item, "reviewed_ms"))
                                ))
                                .size(11.0)
                                .color(palette_color(TEXT_FAINT)),
                            );
                            let note = s(item, "review_note");
                            if !note.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}：{}",
                                        tr("理由"),
                                        note
                                    ))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        });
                    },
                );
                // The standard card's select signal
                // (line WS): a single click selects the
                // record card; a double click is consumed
                // with no landing — a processed record has
                // no drill face — and the open-first chain
                // keeps its second press from also landing
                // as the selection (the bin's discipline).
                // Read over the whole card (line XF): this
                // card carries no interactive widget of
                // its own (labels only), so the read takes
                // the #31 seat — after the card, over its
                // frame rect.
                let signals = std_card_signals(
                    ui,
                    resp.response.rect,
                    ui.id().with(("review_rec_card", s(item, "id"))),
                    egui::Sense::click(),
                );
                if signals.open {
                    // Consumed, no landing.
                } else if signals.select {
                    select_key = Some(rec_key.clone());
                }
                ui.add_space(8.0);
            }
            // Prune the gesture rects of records that
            // left the list (line XF); the pending
            // faces' keys ride along untouched.
            self.review.card_rects.retain(|k, _| {
                !k.starts_with("rec:")
                    || records
                        .iter()
                        .any(|item| *k == format!("rec:{}", s(item, "id")))
            });
        }
        if let Some(key) = select_key {
            if let ReviewFrame::Queue(q) = self.review.stack.top_mut() {
                q.selected = Some(key);
            }
        }
        if let Some(t) = new_tab {
            if let ReviewFrame::Queue(q) = self.review.stack.top_mut() {
                q.tab = t;
            }
        }
        if let Some(iid) = approve {
            self.review_act(&iid, "live", "", ReviewAfter::None);
        }
        if let Some((iid, reject)) = open_detail {
            self.review
                .stack
                .push(ReviewFrame::Detail(ReviewDetailState {
                    item_id: iid,
                    reject_open: reject,
                    reject_text: String::new(),
                    content_loaded: false,
                    canon_rows: None,
                }));
        }
    }

    pub(super) fn review_detail_body(&mut self, ui: &mut egui::Ui) {
        let item_id = match self.review.stack.top() {
            ReviewFrame::Detail(d) => d.item_id.clone(),
            _ => return,
        };
        if self.find_showroom_item(&item_id).is_none() && !self.review.records_loaded {
            self.review_records_load();
        }
        // Load the source presentation once per detail frame.
        let need_content = match self.review.stack.top() {
            ReviewFrame::Detail(d) => !d.content_loaded,
            _ => false,
        };
        if need_content {
            let item0 = self.find_showroom_item(&item_id);
            // Canon-anchored items (line SR1-a) carry no legacy
            // source index: their presentation is the item's
            // own `canon_entries` — the pin board read through
            // the unified resolution chain, literally the
            // #20.1.3 published face's read — enriched per
            // entry with the version's own facts (line SR3-c).
            // A legacy-anchored item has no canonical entries
            // to present: its row set is empty, the same empty
            // presentation the server list gives it (line R6).
            // The approval face no longer reads the item's old
            // index source (line VK) — that read was the last
            // approval-side consumer of the old index chain.
            let canon_rows = match &item0 {
                Some(it) if !s(it, "canon_index_id").is_empty() => {
                    self.review_canon_rows(it)
                }
                _ => Vec::new(),
            };
            if let ReviewFrame::Detail(d) = self.review.stack.top_mut() {
                d.canon_rows = Some(canon_rows);
                d.content_loaded = true;
            }
        }
        let item = self.find_showroom_item(&item_id);
        let (canon_rows, reject_open) = match self.review.stack.top() {
            ReviewFrame::Detail(d) => (d.canon_rows.clone(), d.reject_open),
            _ => (None, false),
        };
        let mut approve = false;
        let mut open_reject = false;
        let mut cancel_reject = false;
        let mut confirm_reject = false;
        // Resolved before the scroll closure borrows `self`: the
        // approver decides here, so the two choices the submitter froze
        // — where it lands and who sees it — belong on this card.
        let landing: Option<String> = item.as_ref().map(|it| {
            format!(
                "{} {} · {} {}",
                tr("发布到"),
                self.showroom_folder_label(&s(it, "folder_id")),
                tr("公开范围"),
                self.scope_label(&s(it, "scope"))
            )
        });
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            let title = item
                .as_ref()
                .map(|it| s(it, "title"))
                .unwrap_or_else(|| item_id.clone());
            crumb_bar(ui, &[tr("审批队列"), &title]);
            ui.add_space(10.0);
            let Some(it) = &item else {
                ui.label(
                    egui::RichText::new(tr("这条提交已不在队列中（可能已被处理或删除）。"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            };
            let state = s(it, "state");
            // The detail header wears the standard list
            // card (line WS): title, the state pill in the
            // tag row, the facts in the meta slot — the
            // queue cards' own structure.
            std_list_card(ui, false, |ui| {
                ui.label(
                    egui::RichText::new(s(it, "title"))
                        .size(14.0)
                        .color(palette_color(TEXT_MAIN)),
                );
                card_tag_row(ui, &CardTags::default(), |ui| {
                    match state.as_str() {
                        "pending_dept" => {
                            badge(ui, tr("待部门审核"), BadgeTone::Warn)
                        }
                        "pending_admin" => {
                            badge(ui, tr("待管理员发布"), BadgeTone::Warn)
                        }
                        "pending" => badge(ui, tr("待审"), BadgeTone::Warn),
                        "live" => badge(ui, tr("已通过"), BadgeTone::Ok),
                        "rejected" => badge(ui, tr("已驳回"), BadgeTone::Bad),
                        "expired" => badge(ui, tr("已过期"), BadgeTone::Bad),
                        _ => {}
                    }
                });
                std_list_card_meta(ui, |ui| {
                    let intro = s(it, "intro");
                    if !intro.is_empty() {
                        ui.label(
                            egui::RichText::new(intro)
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} · {}",
                            tr("提交人"),
                            s(it, "submitted_by"),
                            fmt_time(i(it, "created_ms"))
                        ))
                        .size(11.0)
                        .color(palette_color(TEXT_FAINT)),
                    );
                    if let Some(landing) = &landing {
                        ui.label(
                            egui::RichText::new(landing)
                                .size(11.0)
                                .color(palette_color(TEXT_FAINT)),
                        );
                    }
                    if !review_state_is_pending(&state) && i(it, "reviewed_ms") > 0 {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} · {}",
                                tr("审批人"),
                                s(it, "reviewed_by"),
                                fmt_time(i(it, "reviewed_ms"))
                            ))
                            .size(11.0)
                            .color(palette_color(TEXT_FAINT)),
                        );
                        let note = s(it, "review_note");
                        if !note.is_empty() {
                            ui.label(
                                egui::RichText::new(format!("{}：{}", tr("理由"), note))
                                    .size(11.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                });
            });
            ui.add_space(12.0);
            // Source content: the item's resolved canonical
            // entries (line SR3-c) — module, version, policy,
            // landed language and page titles per entry, the
            // #20.1.3 published face's own card facts. A
            // legacy-anchored item's row set is empty (its
            // load above reads no old index source, line VK),
            // so it lands on the same no-entries notice.
            if let Some(rows) = &canon_rows {
                if rows.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("该演示的条目暂不可用，无法预览内容。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                for (n, row) in rows.iter().enumerate() {
                    let policy = if row["is_latest"].as_bool().unwrap_or(false) {
                        tr("保持最新")
                    } else {
                        tr("版本锁定")
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}. {} · v{} · {}",
                                n + 1,
                                s(row, "module_name"),
                                s(row, "number"),
                                policy,
                            ))
                            .size(13.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                        );
                        // The one 缺译 mark (ruling 2026-12-06
                        // 00:19): the entry landed in a language
                        // other than the reviewer's preference.
                        let landed = s(row, "language");
                        let pref = self.pref_lang();
                        if !pref.is_empty()
                            && !landed.is_empty()
                            && lang_code_of(&landed) != pref
                        {
                            badge(ui, tr("缺译"), BadgeTone::Bad);
                        }
                    });
                    let titles: Vec<&str> = row["page_titles"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|t| t.as_str()).collect())
                        .unwrap_or_default();
                    let mut meta = format!("{} {}", i(row, "page_count"), tr("页"));
                    if !titles.is_empty() {
                        meta.push_str(&format!("：{}", titles.join("、")));
                    }
                    ui.label(
                        egui::RichText::new(meta)
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    ui.add_space(4.0);
                }
            } else {
                ui.label(
                    egui::RichText::new(tr("该演示的条目暂不可用，无法预览内容。"))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            ui.add_space(14.0);
            if review_state_is_pending(&state) {
                ui.horizontal(|ui| {
                    if btn_primary(ui, tr("通过")).clicked() {
                        approve = true;
                    }
                    if !reject_open && btn_danger(ui, tr("驳回…")).clicked() {
                        open_reject = true;
                    }
                });
                if reject_open {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr("驳回理由（必填，将随结果一并记录）"))
                            .size(12.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    if let ReviewFrame::Detail(d) = self.review.stack.top_mut() {
                        ui.add(
                            egui::TextEdit::multiline(&mut d.reject_text)
                                .desired_width(420.0)
                                .desired_rows(3),
                        );
                    }
                    ui.horizontal(|ui| {
                        let empty = match self.review.stack.top() {
                            ReviewFrame::Detail(d) => d.reject_text.trim().is_empty(),
                            _ => true,
                        };
                        if ui
                            .add_enabled(!empty, egui::Button::new(tr("确认驳回")))
                            .clicked()
                        {
                            confirm_reject = true;
                        }
                        if btn_default(ui, tr("取消")).clicked() {
                            cancel_reject = true;
                        }
                    });
                }
            }
            ui.add_space(14.0);
        });
        if open_reject {
            if let ReviewFrame::Detail(d) = self.review.stack.top_mut() {
                d.reject_open = true;
            }
        }
        if cancel_reject {
            if let ReviewFrame::Detail(d) = self.review.stack.top_mut() {
                d.reject_open = false;
            }
        }
        if approve {
            self.review_act(&item_id, "live", "", ReviewAfter::PopDetail);
        }
        if confirm_reject {
            let note = match self.review.stack.top() {
                ReviewFrame::Detail(d) => d.reject_text.trim().to_string(),
                _ => String::new(),
            };
            if !note.is_empty() {
                self.review_act(&item_id, "rejected", &note, ReviewAfter::PopDetail);
            }
        }
    }

    /// F1: the submission-package preview (approval-queue detail
    /// frame for a P3 package). Everything shown comes from the
    /// staged package itself: the manifest from
    /// GET /v1/submissions/:id/manifest, page renders from the
    /// package's own fragment bytes — never from the submitter's
    /// source library, whose current state may already have
    /// moved on. This is the face that makes review non-blind:
    /// approve / reject act from here exactly like the queue
    /// cards, on the content the reviewer is looking at.
    pub(super) fn submission_detail_body(&mut self, ui: &mut egui::Ui) {
        let sub_id = match self.review.stack.top() {
            ReviewFrame::Submission(d) => d.sub_id.clone(),
            _ => return,
        };
        // Load the manifest once per detail frame.
        let need = match self.review.stack.top() {
            ReviewFrame::Submission(d) => !d.loaded,
            _ => false,
        };
        if need {
            // Async P1-B: the manifest read rides the TM; the
            // frame renders its standing body until the
            // fill-in (`on_review_read_landed`) lands the
            // payload or the error, marking the frame loaded
            // either way — the synchronous outcome set.
            let mut submit = false;
            if let ReviewFrame::Submission(d) = self.review.stack.top_mut() {
                if !d.manifest_pending {
                    d.manifest_pending = true;
                    submit = true;
                }
            }
            if submit {
                match self.remote_submit_get(
                    RemoteKind::ReviewManifest,
                    &sub_id,
                    format!("/v1/submissions/{sub_id}/manifest"),
                ) {
                    SubmitResult::Flight(_) => {}
                    SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                        self.on_review_read_landed(RemoteEvent {
                            token: 0,
                            kind: RemoteKind::ReviewManifest,
                            res_key: sub_id.clone(),
                            session_gen: self.session_gen,
                            knocked: false,
                            outcome: Err(fail),
                        });
                    }
                }
            }
        }
        let (payload, load_error, reject_open) = match self.review.stack.top() {
            ReviewFrame::Submission(d) => {
                (d.manifest.clone(), d.load_error.clone(), d.reject_open)
            }
            _ => (None, String::new(), false),
        };
        let mut approve = false;
        let mut open_reject = false;
        let mut cancel_reject = false;
        let mut confirm_reject = false;
        // Same two frozen choices as the reference-submission card, read
        // off the package's own submission row before the scroll closure
        // borrows `self`.
        let landing: Option<String> = payload.as_ref().map(|p| {
            let sub = &p["submission"];
            format!(
                "{} {} · {} {}",
                tr("发布到"),
                self.showroom_folder_label(&s(sub, "folder_id")),
                tr("公开范围"),
                self.scope_label(&s(sub, "scope"))
            )
        });
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            let sub = payload
                .as_ref()
                .map(|p| p["submission"].clone())
                .unwrap_or(Value::Null);
            let title = {
                let t = s(&sub, "title");
                if t.is_empty() {
                    sub_id.clone()
                } else {
                    t
                }
            };
            crumb_bar(ui, &[tr("审批队列"), &title]);
            ui.add_space(10.0);
            if !load_error.is_empty() {
                ui.label(
                    egui::RichText::new(format!("{}：{}", tr("读取提交包失败"), load_error))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            }
            let Some(payload) = &payload else {
                ui.label(
                    egui::RichText::new(tr("正在读取提交包…"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            };
            let manifest = &payload["manifest"];
            let state = s(&sub, "state");
            // The detail header wears the standard list
            // card (line WS), the queue cards' structure:
            // title, the state + package pills in the tag
            // row, the facts in the meta slot.
            std_list_card(ui, false, |ui| {
                ui.label(
                    egui::RichText::new(s(&sub, "title"))
                        .size(14.0)
                        .color(palette_color(TEXT_MAIN)),
                );
                card_tag_row(ui, &CardTags::default(), |ui| {
                    match state.as_str() {
                        "pending_dept" => {
                            badge(ui, tr("待部门审核"), BadgeTone::Warn)
                        }
                        "pending_admin" => {
                            badge(ui, tr("待管理员发布"), BadgeTone::Warn)
                        }
                        "pending" => badge(ui, tr("待审"), BadgeTone::Warn),
                        "landed" => badge(ui, tr("已落地"), BadgeTone::Ok),
                        "rejected" => badge(ui, tr("已驳回"), BadgeTone::Bad),
                        "expired" => badge(ui, tr("已过期"), BadgeTone::Bad),
                        _ => {}
                    }
                    badge(ui, tr("提交包"), BadgeTone::Info);
                });
                std_list_card_meta(ui, |ui| {
                    let intro = s(&sub, "intro");
                    if !intro.is_empty() {
                        ui.label(
                            egui::RichText::new(intro)
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} · {} · {} {} · {} {}",
                            tr("提交人"),
                            s(&sub, "submitter_name"),
                            fmt_time(i(&sub, "created_ms")),
                            i(&sub, "entry_count"),
                            tr("个模块"),
                            i(&sub, "page_count"),
                            tr("页")
                        ))
                        .size(11.0)
                        .color(palette_color(TEXT_FAINT)),
                    );
                    let note = s(&sub, "note");
                    if !note.is_empty() {
                        ui.label(
                            egui::RichText::new(format!("{}：{}", tr("提交说明"), note))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    let land_error = s(&sub, "land_error");
                    if !land_error.is_empty() {
                        ui.label(
                            egui::RichText::new(format!("{}：{}", tr("上次落地失败"), land_error))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    // Format 2 carries no index scope (line
                    // SR3-a): the scope is chosen at publish time
                    // and rides the submission row itself — the
                    // landing line below is its one presentation.
                    ui.label(
                        egui::RichText::new(format!(
                            "{}：{}",
                            tr("落地索引"),
                            s(manifest, "index_name")
                        ))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    if let Some(landing) = &landing {
                        ui.label(
                            egui::RichText::new(landing)
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
            });
            // The review trail (relay-model DESIGN §2.4):
            // every gate decision on this package, oldest
            // first — which gate, who decided, what they
            // decided, and the note they left. The manifest
            // payload carries it; a pre-chain server simply
            // has none to show.
            if let Some(events) = payload["review_events"].as_array() {
                if !events.is_empty() {
                    ui.add_space(10.0);
                    ui.label(mini_title_text(tr("审核记录")));
                    for ev in events {
                        let gate = match s(ev, "gate").as_str() {
                            "dept" => tr("部门审核"),
                            "admin" => tr("管理员发布"),
                            _ => tr("审核"),
                        };
                        let decision = match s(ev, "decision").as_str() {
                            "approved" => tr("通过"),
                            "rejected" => tr("驳回"),
                            "published" => tr("已发布"),
                            "withdrawn" => tr("下线"),
                            _ => tr("处理"),
                        };
                        let mut line = format!(
                            "{} · {} {} · {}",
                            gate,
                            s(ev, "actor_name"),
                            decision,
                            fmt_time(i(ev, "at_ms"))
                        );
                        let ev_note = s(ev, "note");
                        if !ev_note.is_empty() {
                            line.push_str(&format!(" · {ev_note}"));
                        }
                        ui.label(
                            egui::RichText::new(line)
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                }
            }
            ui.add_space(12.0);
            // The package's entries, in commit order, each with
            // its version's pages and speaker notes in the
            // entry's landed language — the exact set an
            // approval lands. The manifest is format 2
            // (canonical, line SR3-a): entries stand in the
            // ModuleIndexEntry shape, versions are
            // multi-language bundles, and every page's render
            // bytes travel under its own content hash (a
            // single-page package, rendered at page 0 through
            // the same staged-file door as before). A format-1
            // package still sitting in staging is refused by
            // name — never read compatibly, never rendered:
            // the notice below is the same refusal the submit,
            // review and landing doors answer with.
            let format = i(manifest, "format");
            if format == 1 {
                ui.label(
                    egui::RichText::new(tr(
                        "提交包为旧格式（format 1），当前版本已不受理，请提交人用当前客户端重新提交",
                    ))
                    .size(12.5)
                    .strong()
                    .color(palette_color(TEXT_MAIN)),
                );
            } else if format != 2 {
                ui.label(
                    egui::RichText::new(tr("提交包格式版本不受支持"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            } else {
                let find_in = |arr: &Value, id: &str| -> Value {
                    arr.as_array()
                        .into_iter()
                        .flatten()
                        .find(|x| s(x, "id") == id)
                        .cloned()
                        .unwrap_or(Value::Null)
                };
                let entries = manifest["commit"]["entries"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                for (n, e) in entries.iter().enumerate() {
                    let ver = find_in(&manifest["versions"], &s(e, "version_id"));
                    let module = find_in(&manifest["modules"], &s(&ver, "module_id"));
                    let policy = if canon_policy_is_latest(&s(e, "policy_json")) {
                        tr("保持最新（落地钉为审核版本）")
                    } else {
                        tr("版本锁定")
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "{}. {} · v{} · {}",
                            n + 1,
                            s(&module, "name"),
                            s(&ver, "number"),
                            policy
                        ))
                        .size(13.0)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                    );
                    let language = s(e, "language");
                    let groups = ver["groups"].as_array().cloned().unwrap_or_default();
                    let pages = groups
                        .iter()
                        .find(|g| s(g, "language") == language)
                        .and_then(|g| g["pages"].as_array().cloned())
                        .unwrap_or_default();
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} · {} {}",
                            tr("条目语言"),
                            language,
                            pages.len(),
                            tr("页")
                        ))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (p, page) in pages.iter().enumerate() {
                            ui.vertical(|ui| {
                                ui.set_max_width(216.0);
                                self.sub_thumb_ui(
                                    ui,
                                    &sub_id,
                                    &s(page, "content_hash"),
                                    0,
                                    216.0,
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} {} {}",
                                        tr("第"),
                                        p + 1,
                                        tr("页")
                                    ))
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                                );
                                let notes = s(page, "notes_text");
                                if !notes.is_empty() {
                                    ui.label(
                                        egui::RichText::new(notes)
                                            .size(11.0)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                }
                            });
                        }
                    });
                    ui.add_space(12.0);
                }
            }
            if review_state_is_pending(&state) {
                ui.horizontal(|ui| {
                    if btn_primary(ui, tr("通过")).clicked() {
                        approve = true;
                    }
                    if !reject_open && btn_danger(ui, tr("驳回…")).clicked() {
                        open_reject = true;
                    }
                });
                if reject_open {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(tr("驳回理由（必填，会原样回到提交人）"))
                            .size(12.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    if let ReviewFrame::Submission(d) = self.review.stack.top_mut() {
                        ui.add(
                            egui::TextEdit::multiline(&mut d.reject_text)
                                .desired_width(420.0)
                                .desired_rows(3),
                        );
                    }
                    ui.horizontal(|ui| {
                        let empty = match self.review.stack.top() {
                            ReviewFrame::Submission(d) => {
                                d.reject_text.trim().is_empty()
                            }
                            _ => true,
                        };
                        if ui
                            .add_enabled(!empty, egui::Button::new(tr("确认驳回")))
                            .clicked()
                        {
                            confirm_reject = true;
                        }
                        if btn_default(ui, tr("取消")).clicked() {
                            cancel_reject = true;
                        }
                    });
                }
            }
            ui.add_space(14.0);
        });
        if open_reject {
            if let ReviewFrame::Submission(d) = self.review.stack.top_mut() {
                d.reject_open = true;
            }
        }
        if cancel_reject {
            if let ReviewFrame::Submission(d) = self.review.stack.top_mut() {
                d.reject_open = false;
            }
        }
        if approve {
            self.review_submission_act(&sub_id, "live", "", ReviewAfter::PopSubmission);
        }
        if confirm_reject {
            let note = match self.review.stack.top() {
                ReviewFrame::Submission(d) => d.reject_text.trim().to_string(),
                _ => String::new(),
            };
            if !note.is_empty() {
                self.review_submission_act(
                    &sub_id,
                    "rejected",
                    &note,
                    ReviewAfter::PopSubmission,
                );
            }
        }
    }

}
