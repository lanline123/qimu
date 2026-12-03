use super::*;

// 内容域远程写（P2-A）：服务器来源模块的发布/插入写车道与回填。

/// Fill-in context for one TM-landed content write (async
/// P2-A, DESIGN ~/workspace/qimu-async/DESIGN.md §2/§5-P2):
/// everything a landing handler needs that the synchronous
/// arm used to read off its own stack — the unit the write
/// belongs to and the landing toast's payload fields. One
/// entry lives in `App::content_write_ctx` per in-flight
/// (or lane-queued) leg, keyed by the TM token; an entry
/// naming a unit IS that unit's Pending state — the
/// publish/insert controls lock while any entry names it.
pub(crate) struct ContentWriteCtx {
    pub(crate) unit_id: String,
    pub(crate) started: std::time::Instant,
    /// PublishWorking legs: the publish body and its toast.
    pub(crate) note: String,
    pub(crate) bump: String,
    pub(crate) added: usize,
    /// InsertWorkingAt legs: the insert body and its toast.
    pub(crate) base_version_id: String,
    pub(crate) base_semver: String,
    /// InsertDraggedPages leg: the insert's target and seat.
    pub(crate) target_version_id: String,
    pub(crate) at: usize,
}

impl ContentWriteCtx {
    pub(super) fn new(unit_id: &str) -> Self {
        ContentWriteCtx {
            unit_id: unit_id.to_string(),
            started: std::time::Instant::now(),
            note: String::new(),
            bump: String::new(),
            added: 0,
            base_version_id: String::new(),
            base_semver: String::new(),
            target_version_id: String::new(),
            at: 0,
        }
    }
}

impl App {
    /// Whether a #31 write act on this unit would land on
    /// the server (async P2-A's line): the local library is
    /// open but does NOT hold the unit — its detail was read
    /// through REST — and a connection is active for the TM
    /// to knock with. Everything else keeps the synchronous
    /// path bit-for-bit: held units write locally, and with
    /// no library the standing architecture wall refuses in
    /// the synchronous seat. Only the genuinely remote
    /// landing moves onto the TM write lane.
    pub(super) fn content_write_is_remote(&self, unit_id: &str) -> bool {
        self.active.is_some()
            && self
                .local
                .as_ref()
                .is_some_and(|l| !l.has_local_unit(unit_id))
    }

    /// A TM content write for this unit is in flight (or
    /// queued on its lane): its publish/insert controls stay
    /// locked until the write lands. An entry older than
    /// every timeout the engine carries is stale — its
    /// event can no longer arrive — and stops locking (the
    /// messages slot's overdue rule, same bound).
    pub(crate) fn content_write_pending(&self, unit_id: &str) -> bool {
        self.content_write_ctx.values().any(|c| {
            c.unit_id == unit_id
                && c.started.elapsed() < std::time::Duration::from_secs(150)
        })
    }

    /// Submit one leg of a content write chain on the unit's
    /// TM lane (`unit:{id}` — same-module writes serialize
    /// in submission order, other modules proceed in
    /// parallel). On a submission-point refusal nothing has
    /// queued (writes never wait out a refusal, ruling 7):
    /// the caller speaks the arm's standing failure line
    /// with the refusal's wording.
    pub(super) fn submit_content_write(
        &mut self,
        kind: RemoteKind,
        ctx: ContentWriteCtx,
        path: String,
        body: Option<Value>,
    ) -> Result<u64, String> {
        let lane = format!("unit:{}", ctx.unit_id);
        match self.remote_submit_work(kind, &lane, "POST", path, body, None) {
            SubmitResult::Flight(token) => {
                self.content_write_ctx.insert(token, ctx);
                Ok(token)
            }
            SubmitResult::Gated(f) | SubmitResult::Refused(f) => Err(f.into_string()),
        }
    }

    /// PublishWorking, remote landing: the synchronous arm's
    /// chain — mirror publish-draft / seed-then-publish /
    /// direct publish-working — as TM legs on the unit's
    /// lane. The landing handler speaks the arm's exact
    /// toasts; a unit with a write already out refuses the
    /// gesture silently (its controls are locked; the
    /// in-flight write's landing speaks for both).
    pub(super) fn start_publish_working_remote(
        &mut self,
        unit_id: &str,
        working_id: Option<String>,
        rendition_id: String,
        head_id: String,
        head_is_draft: bool,
        note: String,
        added: usize,
        bump: String,
    ) {
        if self.content_write_pending(unit_id) {
            return;
        }
        let mut ctx = ContentWriteCtx::new(unit_id);
        ctx.note = note.clone();
        ctx.bump = bump.clone();
        ctx.added = added;
        let (kind, path, body, fail_prefix) = match working_id {
            Some(wid) => (
                RemoteKind::ContentPublishWorking,
                format!("/v1/versions/{wid}/publish-working"),
                Some(json!({ "note": note, "bump": bump })),
                "发布草稿失败",
            ),
            None if head_is_draft => (
                RemoteKind::ContentPublishDraftHead,
                format!("/v1/versions/{head_id}/publish-draft"),
                Some(json!({ "note": note, "bump": bump })),
                "发布草稿失败",
            ),
            None => (
                RemoteKind::ContentSeedPublish,
                format!("/v1/renditions/{rendition_id}/seed-working"),
                Some(json!({})),
                "建立未定号草稿失败",
            ),
        };
        if let Err(e) = self.submit_content_write(kind, ctx, path, body) {
            self.msg = format!("{fail_prefix}：{e}");
        }
    }

    /// InsertWorkingAt, remote landing: the synchronous
    /// arm's chain — seed-then-insert / direct insert-at —
    /// as TM legs on the unit's lane, same lock as above.
    pub(super) fn start_insert_working_at_remote(
        &mut self,
        unit_id: &str,
        working_id: Option<String>,
        rendition_id: String,
        base_version_id: String,
        base_semver: String,
    ) {
        if self.content_write_pending(unit_id) {
            return;
        }
        let mut ctx = ContentWriteCtx::new(unit_id);
        ctx.base_version_id = base_version_id.clone();
        ctx.base_semver = base_semver;
        let (kind, path, body, fail_prefix) = match working_id {
            Some(wid) => (
                RemoteKind::ContentInsertAt,
                format!("/v1/versions/{wid}/insert-at"),
                Some(json!({ "base_version_id": base_version_id })),
                "定号插入失败",
            ),
            None => (
                RemoteKind::ContentSeedInsert,
                format!("/v1/renditions/{rendition_id}/seed-working"),
                Some(json!({})),
                "建立未定号草稿失败",
            ),
        };
        if let Err(e) = self.submit_content_write(kind, ctx, path, body) {
            self.msg = format!("{fail_prefix}：{e}");
        }
    }

    /// The landing refresh for a TM content write: the wall
    /// list re-reads through the standing dirty mark, and
    /// the open detail's snapshot reload is registered with
    /// the frame-point seat (`pending_unit_reload`) instead
    /// of being pulled synchronously here — the fill-in
    /// itself never knocks (async P2-A). A detail the user
    /// has since closed is not reopened by a landing: its
    /// next open reads fresh anyway.
    fn content_write_refresh(&mut self, unit_id: &str) {
        self.changed(Change::Units);
        let open_here = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == unit_id
        );
        if open_here {
            self.pending_unit_reload = Some(unit_id.to_string());
        }
    }

    /// Fill-in for the content write legs (async P2-A): the
    /// code that used to sit after the synchronous calls in
    /// run_detail_act's PublishWorking / InsertWorkingAt /
    /// InsertDraggedPages arms, speaking those arms' exact
    /// toasts. Seed landings submit the chain's second leg
    /// on the same lane before returning, so the unit's
    /// Pending lock never flickers between legs.
    pub(crate) fn on_content_write_landed(
        &mut self,
        kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<ContentWriteCtx>,
    ) {
        // A missing context means the identity context was
        // reset under the flight (its landing is void by the
        // generation check's own rule); nothing lands.
        let Some(ctx) = ctx else { return };
        match kind {
            RemoteKind::ContentPublishWorking => match outcome {
                Ok(resp) => {
                    let semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    self.msg = format!("已发布 {}（新增 {} 页）。", semver, ctx.added);
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("发布草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentPublishDraftHead => match outcome {
                Ok(resp) => {
                    let semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    let pages = resp
                        .get("version")
                        .map(|v| i(v, "page_count"))
                        .unwrap_or(0);
                    self.msg = format!(
                        "草稿已发布为正式最新版本 {}（{} 页）。",
                        semver, pages
                    );
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("发布草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentSeedPublish => match outcome {
                Ok(resp) => {
                    let wid = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty());
                    match wid {
                        Some(wid) => {
                            let mut next = ContentWriteCtx::new(&ctx.unit_id);
                            next.note = ctx.note.clone();
                            next.bump = ctx.bump.clone();
                            next.added = ctx.added;
                            let body =
                                Some(json!({ "note": ctx.note, "bump": ctx.bump }));
                            if let Err(e) = self.submit_content_write(
                                RemoteKind::ContentPublishWorking,
                                next,
                                format!("/v1/versions/{wid}/publish-working"),
                                body,
                            ) {
                                self.msg = format!("发布草稿失败：{e}");
                            }
                        }
                        None => self.msg = "建立未定号草稿失败".into(),
                    }
                }
                Err(e) => self.msg = format!("建立未定号草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentSeedInsert => match outcome {
                Ok(resp) => {
                    let wid = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty());
                    match wid {
                        Some(wid) => {
                            let mut next = ContentWriteCtx::new(&ctx.unit_id);
                            next.base_version_id = ctx.base_version_id.clone();
                            next.base_semver = ctx.base_semver.clone();
                            let body = Some(
                                json!({ "base_version_id": ctx.base_version_id }),
                            );
                            if let Err(e) = self.submit_content_write(
                                RemoteKind::ContentInsertAt,
                                next,
                                format!("/v1/versions/{wid}/insert-at"),
                                body,
                            ) {
                                self.msg = format!("定号插入失败：{e}");
                            }
                        }
                        None => self.msg = "建立未定号草稿失败".into(),
                    }
                }
                Err(e) => self.msg = format!("建立未定号草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentInsertAt => match outcome {
                Ok(resp) => {
                    let new_semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    let shifts: Vec<String> = resp
                        .get("shifts")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|sh| format!("{} → {}", s(sh, "from"), s(sh, "to")))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.msg = if shifts.is_empty() {
                        format!(
                            "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 落在首位，成为最新版",
                            new_semver, ctx.base_semver
                        )
                    } else {
                        format!(
                            "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 级联顺移：{}",
                            new_semver,
                            ctx.base_semver,
                            shifts.join("、")
                        )
                    };
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("定号插入失败：{}", e.into_string()),
            },
            RemoteKind::ContentInsertDragged => match outcome {
                Ok(resp) => {
                    let held_id = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| ctx.target_version_id.clone());
                    self.msg = if held_id != ctx.target_version_id {
                        "已插入页面 · 已存入未定号草稿，发布时定号".into()
                    } else {
                        format!("已插入到草稿第 {} 页之前", ctx.at + 1)
                    };
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("插入页面失败：{}", e.into_string()),
            },
            // Not a content-write kind: the drain never
            // routes other kinds here.
            _ => {}
        }
    }
}

