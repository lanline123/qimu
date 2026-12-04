//! 组织/演示域写操作的 TM 回填机（async P2-C，设计
//! ~/workspace/qimu-async/DESIGN.md §2/§5-P2）。
//!
//! The organization structure, settings, share and showroom
//! surfaces shared one synchronous shape: a click gated by
//! `require_org_online`, one `call` / `call_work`, and a
//! landing that spoke a verdict line, cleared the form that
//! fed it and marked the world dirty for a re-read. This
//! module carries that shape onto the TaskManager: the
//! click submits through a per-resource write lane (writes
//! for one resource serialize in submission order, other
//! resources proceed concurrently), and everything the
//! synchronous landing read off its own stack rides in
//! `OrgWriteCtx` until the event lands.
//!
//! Standing rulings, as landed: writes never auto-retry; a
//! submission-point refusal is presented on the spot in the
//! synchronous failure's own words (nothing queues behind a
//! refusal); a write submitted during transport backoff
//! knocks at once rather than queueing (only GETs gate);
//! a queued write whose session generation went stale is
//! dropped unexecuted by the lane pump (L0). The audited
//! full-overwrite saves additionally coalesce (write
//! coalescing line): a newer save of the same resource
//! supersedes a still-queued one, which settles at once
//! as Superseded — never flown, never spoken for —
//! instead of flying stale state behind its replacement.
//! The review
//! acts' contexts live in review.rs (`ReviewWriteCtx`); the
//! dialog-state landings for the share and push dialogs
//! live in prototype_dialogs.rs, whose state fields are
//! module-private — this module calls those landings, it
//! does not reach into the states.

use super::*;

/// Which road an org write travels: the pure-REST submit
/// (its synchronous seat was `App::call`), the local-first
/// work submit (`App::call_work`, refused while no
/// connection is active), or the work submit under
/// `call_work`'s own both-absent guard (for the one write
/// whose lawful landings include the local library
/// answering with no session attached — the language-list
/// save's local arm).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OrgChannel {
    Rest,
    Work,
    WorkAny,
}

/// A form field an org write's landing clears — always
/// guarded by the submitted snapshot: the field is cleared
/// only when it still holds exactly what was submitted, so
/// a landing never eats an edit the user typed while the
/// write was in flight (the synchronous seat cleared
/// unconditionally because no edit could interleave; the
/// guard is what keeps that true asynchronously).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OrgField {
    DeptName,
    GroupName,
    EditUserId,
    UserName,
    UserDisplay,
    UserPassword,
    PdNewName,
    PdNewIntro,
    PdFolderName,
    PdEditId,
    MatTitle,
    MatRef,
    AiKey,
    /// The LOCAL AI card's key field (AI-translation
    /// localization 2026-12-04): same guarded clear as
    /// AiKey, against the local card's own buffer.
    AiKeyLocal,
    PwOld,
    PwNew,
    PwNew2,
    TeamName,
}

/// What an org write's success re-reads, in the synchronous
/// landing's own terms: the standing full refresh, the
/// grants list's loaded-flag (whose next frame re-reads
/// through the P1-B door), the dispatched-product admin
/// reload, or the enterprise status re-read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OrgRefresh {
    None,
    All,
    GrantsFlag,
    PdReload,
    EntStatus,
}

/// The landing shapes that do not fit the plain
/// clear/refresh/speak mould: each carries exactly the
/// extra state its synchronous landing consumed.
pub(super) enum OrgShape {
    /// clear (guarded) → refresh → speak, or the bare
    /// error line on failure.
    Plain,
    /// Server backup: the response value rebuilds
    /// `server_backup_info` (its standing `data_dir`
    /// carried over) before the verdict speaks.
    Backup,
    /// Cache policy: the submitted policy applies to the
    /// local mirror on success, and a forbidding policy
    /// also retires the auto-cache preference.
    CachePolicy {
        allowed: bool,
        mode: String,
        max_mb: i64,
    },
    /// AI settings: a submitted key flips `ai_has_key` on
    /// success, and the save chains the silent status
    /// re-read the synchronous seat folded in.
    AiSave { key_sent: bool },
    /// LOCAL AI settings (AI-translation localization
    /// 2026-12-04): a submitted key flips `loc_ai_has_key`
    /// on success. No status chain — the local card's badge
    /// is computed from its own fields, there is no server
    /// status to re-read.
    AiLocalSave { key_sent: bool },
    /// Object-storage settings save (settings_ui/
    /// objstore.rs): the response carries the standing
    /// config, which rebuilds the section's working copy
    /// wholesale (key buffers clear with it, has_* and the
    /// effective-backend status refresh); a refusal parks
    /// its line in the section, where the force-save
    /// affordance reads it.
    StorageSave,
    /// Password change: failures land in `pw_status`, not
    /// the status line; success sets both.
    Password,
    /// Team creation: success also closes the inline
    /// create editor.
    TeamCreate,
    /// Share creation: the response's code decides between
    /// the plain sent line and the code dialog (the landing
    /// itself lives in prototype_dialogs.rs).
    ShareCreate { valid_days: i64, group: bool },
    /// Pull-into-library save: the success line names the
    /// chosen folder.
    PullSave { folder: String },
    /// Plaza folder assignment: success patches the
    /// server row and retires the local fallback mapping;
    /// ANY failure (or refusal) writes the local mapping
    /// instead — the synchronous seat's two branches.
    PlazaFolder { item_id: String, folder_id: String },
    /// Admin in-place deck rename (relay model, user
    /// ruling 2026-12-04): the rename flies straight at the
    /// server row (the local dispatch's rename arm never
    /// falls through, so this write rides the REST channel
    /// by construction); success writes the new title into
    /// every in-memory clone, failure speaks the standing
    /// rename-failure line.
    AdminDeckRename { item_id: String, name: String },
    /// Push-dialog folder creation: the landing writes
    /// back into the still-open dialog (or its inline
    /// error) and chains the folder-list re-read — both
    /// dialog landings live in prototype_dialogs.rs.
    PushFolderCreate { index_id: String },
    /// Language-list save (manager card): BOTH outcomes
    /// re-read the list — the re-read is the write's own
    /// verification tail (a refused write must show the
    /// standing truth, not the intent) — and a failure
    /// additionally speaks its error. `work_route` keeps
    /// the save's channel choice for the tail: the
    /// server's list while a session token stands, the
    /// local library's otherwise.
    LangMgmtSave { work_route: bool },
    /// Base-language order save (base card, user ruling
    /// 2026-12-05 01:37): the same landing shape as
    /// LangMgmtSave — both outcomes re-read the order,
    /// a failure additionally speaks.
    BaseLangSave { work_route: bool },
}

/// Fill-in context for one TM org/showroom write (async
/// P2-C): everything the landing handler needs that the
/// synchronous seat read off its own stack. One entry lives
/// in `App::org_write_ctx` per in-flight (or lane-queued)
/// write, keyed by the TM token; the entry retires when its
/// event lands (or is voided at the drain's door).
pub(super) struct OrgWriteCtx {
    pub(super) lane: String,
    pub(super) started: std::time::Instant,
    pub(super) shape: OrgShape,
    /// Whether this write is one of the audited
    /// full-overwrite saves (write coalescing line): its
    /// payload is the addressed resource's complete new
    /// state, so a newer save of the same resource may
    /// supersede it while it is still queued. The submit
    /// builds the merge key from lane + method + path —
    /// two saves coalesce only when all three agree, so
    /// different resources sharing a lane (and different
    /// operations sharing a resource) can never merge.
    pub(super) merge: bool,
    /// The success line, when the landing speaks one.
    pub(super) ok_text: Option<String>,
    /// Whether the success line goes through `say` (toast
    /// re-stamp) or a plain `msg` assignment — each surface
    /// keeps the synchronous seat's own choice.
    pub(super) ok_say: bool,
    pub(super) refresh: OrgRefresh,
    /// (field, submitted snapshot) pairs to clear on
    /// success, each guarded by its snapshot.
    pub(super) clears: Vec<(OrgField, String)>,
    /// Failure-line prefix: `保存失败：`-style wordings the
    /// synchronous seat formatted around the error. None
    /// speaks the bare error, as the settings seats did.
    pub(super) err_prefix: Option<String>,
}

impl OrgWriteCtx {
    pub(super) fn new(lane: &str) -> Self {
        OrgWriteCtx {
            lane: lane.to_string(),
            started: std::time::Instant::now(),
            shape: OrgShape::Plain,
            merge: false,
            ok_text: None,
            ok_say: false,
            refresh: OrgRefresh::None,
            clears: Vec::new(),
            err_prefix: None,
        }
    }

    pub(super) fn say(mut self, text: impl Into<String>) -> Self {
        self.ok_text = Some(text.into());
        self.ok_say = true;
        self
    }

    pub(super) fn plain(mut self, text: impl Into<String>) -> Self {
        self.ok_text = Some(text.into());
        self.ok_say = false;
        self
    }

    pub(super) fn refresh(mut self, refresh: OrgRefresh) -> Self {
        self.refresh = refresh;
        self
    }

    pub(super) fn clear(mut self, field: OrgField, snapshot: String) -> Self {
        self.clears.push((field, snapshot));
        self
    }

    pub(super) fn err_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.err_prefix = Some(prefix.into());
        self
    }

    pub(super) fn shape(mut self, shape: OrgShape) -> Self {
        self.shape = shape;
        self
    }

    /// Mark this write as an audited full-overwrite save
    /// (see the `merge` field): while it is still queued,
    /// a newer save of the same resource supersedes it and
    /// it settles as Superseded instead of flying.
    pub(super) fn mergeable(mut self) -> Self {
        self.merge = true;
        self
    }
}

impl App {
    /// Submit one org/showroom write through the TM
    /// (async P2-C): the write rides its resource lane —
    /// same-resource writes serialize in submission order,
    /// other resources proceed concurrently. On a
    /// submission-point refusal nothing has queued: the
    /// landing runs on the spot with the refusal as its
    /// failure, worded exactly as a synchronous failure of
    /// the call would have been (P2-B's submission-point
    /// rule, applied to the org face).
    pub(super) fn org_write_submit(
        &mut self,
        channel: OrgChannel,
        method: &str,
        path: String,
        body: Option<Value>,
        ctx: OrgWriteCtx,
    ) {
        let lane = ctx.lane.clone();
        // The coalescing key of an audited full-overwrite
        // save (write coalescing line); every other org
        // write passes `None` and never merges.
        let merge_key = ctx
            .merge
            .then(|| format!("{lane}|{method}|{path}"));
        let submitted = match channel {
            OrgChannel::Rest => self.remote_submit_rest(
                RemoteKind::OrgRestWrite,
                &lane,
                method,
                path,
                body,
                merge_key.as_deref(),
            ),
            OrgChannel::Work => self.remote_submit_work(
                RemoteKind::OrgWorkWrite,
                &lane,
                method,
                path,
                body,
                merge_key.as_deref(),
            ),
            OrgChannel::WorkAny => self.remote_submit_work_any(
                RemoteKind::OrgWorkWrite,
                &lane,
                method,
                path,
                body,
                merge_key.as_deref(),
            ),
        };
        match submitted {
            SubmitResult::Flight(token) => {
                self.org_write_ctx.insert(token, ctx);
            }
            SubmitResult::Gated(f) | SubmitResult::Refused(f) => {
                let kind = match channel {
                    OrgChannel::Rest => RemoteKind::OrgRestWrite,
                    OrgChannel::Work | OrgChannel::WorkAny => RemoteKind::OrgWorkWrite,
                };
                self.on_org_write_landed(kind, Err(f), Some(ctx));
            }
        }
    }

    /// Whether a write for this lane is in flight (or
    /// queued on it) under the current identity: the org
    /// face's Pending probe. An entry older than every
    /// timeout the engine carries is stale — its event can
    /// no longer arrive — and stops counting (the content
    /// writes' overdue rule, same bound).
    pub(super) fn org_write_in_flight(&self, lane: &str) -> bool {
        self.org_write_ctx.values().any(|c| {
            c.lane == lane
                && c.started.elapsed() < std::time::Duration::from_secs(150)
        })
    }

    /// Fill-in for an org/showroom write (async P2-C): the
    /// synchronous landing, replayed against the landed
    /// outcome — same words, same clears, same refresh.
    pub(super) fn on_org_write_landed(
        &mut self,
        _kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<OrgWriteCtx>,
    ) {
        // A missing context means the identity context was
        // reset under the flight (its landing is void by the
        // generation check's own rule); nothing lands.
        let Some(ctx) = ctx else { return };
        match ctx.shape {
            OrgShape::LangMgmtSave { work_route } => {
                if let Err(e) = &outcome {
                    self.msg = e.clone().into_string();
                }
                // Both outcomes re-read (see the shape's
                // note): a fresh, unmerged read, so the
                // verification observes the world after the
                // write rather than sharing a flight opened
                // before it. Its landing is the standing
                // `SettingsLanguages` fill-in; a gated or
                // refused tail simply does not land, exactly
                // as the synchronous re-read's failure
                // applied nothing.
                let _ = self.remote_submit_read_fresh(
                    RemoteKind::SettingsLanguages,
                    "settings",
                    "/v1/settings/languages".to_string(),
                    work_route,
                );
            }
            OrgShape::BaseLangSave { work_route } => {
                if let Err(e) = &outcome {
                    self.msg = e.clone().into_string();
                }
                let _ = self.remote_submit_read_fresh(
                    RemoteKind::SettingsBaseLanguages,
                    "settings",
                    "/v1/settings/base-languages".to_string(),
                    work_route,
                );
            }
            OrgShape::StorageSave => match outcome {
                Ok(v) => {
                    self.storage_save_landed(&v);
                    if let Some(text) = &ctx.ok_text {
                        if ctx.ok_say {
                            self.say(text.clone());
                        } else {
                            self.msg = text.clone();
                        }
                    }
                }
                Err(e) => {
                    let text = e.into_string();
                    self.storage_save_failed(&text);
                    self.msg = text;
                }
            },
            OrgShape::Password => match outcome {
                Ok(_) => {
                    self.org_write_apply_clears(&ctx);
                    self.settings.pw_status = "密码已修改".into();
                    if let Some(text) = &ctx.ok_text {
                        self.say(text.clone());
                    }
                }
                Err(e) => {
                    self.settings.pw_status = format!("修改失败：{}", e.into_string());
                }
            },
            OrgShape::PlazaFolder {
                ref item_id,
                ref folder_id,
            } => {
                let (item_id, folder_id) = (item_id.clone(), folder_id.clone());
                match outcome {
                    Ok(_) => self.plaza_folder_apply_server(&item_id, &folder_id),
                    Err(_) => self.plaza_folder_apply_local(&item_id, &folder_id),
                }
            }
            OrgShape::AdminDeckRename {
                ref item_id,
                ref name,
            } => {
                let (item_id, name) = (item_id.clone(), name.clone());
                match outcome {
                    Ok(_) => {
                        self.apply_deck_title(&item_id, &name);
                        self.msg = "已重命名".into();
                    }
                    Err(e) => {
                        self.msg =
                            format!("重命名失败：{}", e.into_string());
                    }
                }
            }
            OrgShape::ShareCreate { valid_days, group } => match outcome {
                Ok(v) => self.share_created_landed(&v, valid_days, group),
                Err(e) => self.org_write_speak_err(&ctx, e),
            },
            OrgShape::PushFolderCreate { ref index_id } => {
                let index_id = index_id.clone();
                match outcome {
                    Ok(v) => {
                        self.push_dialog_folder_created(&index_id, &v);
                        let _ = self.remote_submit_work_get(
                            RemoteKind::OrgPushFolders,
                            "folders:showroom",
                            "/v1/folders?scope=showroom".to_string(),
                        );
                    }
                    Err(e) => {
                        self.push_dialog_folder_failed(&index_id, &e.into_string());
                    }
                }
            }
            _ => match outcome {
                Ok(v) => {
                    self.org_write_apply_clears(&ctx);
                    match ctx.shape {
                        OrgShape::Backup => {
                            let path = s(&v, "path");
                            let files = i(&v, "files");
                            self.settings.server_backup_info = Some(json!({
                                "host_name": s(&v, "host_name"),
                                "data_dir": self.settings.server_backup_info
                                    .as_ref().map(|x| s(x, "data_dir")).unwrap_or_default(),
                                "last_at_ms": i(&v, "at_ms"),
                                "last_path": path,
                                "last_files": files,
                            }));
                        }
                        OrgShape::CachePolicy {
                            allowed,
                            ref mode,
                            max_mb,
                        } => {
                            self.cache_policy = json!({
                                "allowed": allowed,
                                "mode": mode,
                                "max_mb": max_mb
                            });
                            if !allowed && self.cache_auto {
                                self.cache_auto = false;
                                save_client_settings(json!({ "auto_cache": false }));
                            }
                        }
                        OrgShape::AiSave { key_sent } => {
                            if key_sent {
                                self.settings.ai_has_key = true;
                            }
                            // The synchronous seat folded a
                            // quiet status read into the
                            // save; its landing only refreshes
                            // `ai_status` and never speaks
                            // (the silent kind), and its
                            // failure was swallowed by `.ok()`
                            // exactly as a refused submit is
                            // swallowed here.
                            let _ = self.remote_submit_get(
                                RemoteKind::SettingsAiStatusSilent,
                                "settings",
                                "/v1/ai/status".to_string(),
                            );
                        }
                        OrgShape::AiLocalSave { key_sent } => {
                            if key_sent {
                                self.settings.loc_ai_has_key = true;
                            }
                        }
                        OrgShape::TeamCreate => {
                            self.team_create_open = false;
                        }
                        OrgShape::PullSave { ref folder } => {
                            self.msg = format!("已保存到「{folder}」（引用 · 跟随来源）");
                        }
                        _ => {}
                    }
                    self.org_write_apply_refresh(ctx.refresh);
                    if let Some(text) = &ctx.ok_text {
                        if ctx.ok_say {
                            self.say(text.clone());
                        } else {
                            self.msg = text.clone();
                        }
                    }
                }
                Err(e) => self.org_write_speak_err(&ctx, e),
            },
        }
    }

    /// The Superseded landing of an org write (write
    /// coalescing line): a queued full-overwrite save that
    /// a newer save of the same resource replaced before
    /// it ever flew. Its context has already retired at
    /// the drain's door — that retirement is the unlock —
    /// and this settle is its whole landing, deliberately
    /// silent. The write neither succeeded (nothing of it
    /// reached the server) nor failed (the user's intent
    /// rides on in the surviving save, whose own landing
    /// clears, refreshes and speaks exactly as a lone
    /// save's would). Any shape side effect here would
    /// misreport: a success branch would speak for a value
    /// the server has not seen, a failure branch would
    /// file PlazaFolder's local mapping for an assignment
    /// that was never refused, and LangMgmtSave's re-read
    /// would verify a world its write never touched. The
    /// seat exists so the outcome has a name and a home if
    /// a surface ever needs to speak it.
    pub(super) fn on_org_write_superseded(&mut self, _ctx: Option<OrgWriteCtx>) {}

    /// The failure line of an org write: the bare error, or
    /// the surface's own prefix formatted around it — the
    /// synchronous seat's words either way.
    fn org_write_speak_err(&mut self, ctx: &OrgWriteCtx, e: CallFail) {
        let text = e.into_string();
        self.msg = match &ctx.err_prefix {
            Some(prefix) => format!("{prefix}{text}"),
            None => text,
        };
    }

    fn org_write_apply_refresh(&mut self, refresh: OrgRefresh) {
        match refresh {
            OrgRefresh::None => {}
            OrgRefresh::All => self.refresh_all(),
            OrgRefresh::GrantsFlag => self.settings.grants_loaded = false,
            OrgRefresh::PdReload => self.pd_admin_reload(),
            OrgRefresh::EntStatus => self.reread_enterprise_status(),
        }
    }

    /// Clear the submitted form fields whose current value
    /// still equals the submitted snapshot (see `OrgField`).
    fn org_write_apply_clears(&mut self, ctx: &OrgWriteCtx) {
        for (field, snapshot) in &ctx.clears {
            let cur: &mut String = match field {
                OrgField::DeptName => &mut self.settings.dept_name,
                OrgField::GroupName => &mut self.settings.group_name,
                OrgField::EditUserId => &mut self.settings.edit_user_id,
                OrgField::UserName => &mut self.settings.user_name,
                OrgField::UserDisplay => &mut self.settings.user_display,
                OrgField::UserPassword => &mut self.settings.user_password,
                OrgField::PdNewName => &mut self.settings.pd_admin_new_name,
                OrgField::PdNewIntro => &mut self.settings.pd_admin_new_intro,
                OrgField::PdFolderName => &mut self.settings.pd_admin_folder_name,
                OrgField::PdEditId => &mut self.settings.pd_admin_edit_id,
                OrgField::MatTitle => &mut self.settings.pd_admin_mat_title,
                OrgField::MatRef => &mut self.settings.pd_admin_mat_ref,
                OrgField::AiKey => &mut self.settings.ai_key,
                OrgField::AiKeyLocal => &mut self.settings.loc_ai_key,
                OrgField::PwOld => &mut self.settings.pw_old,
                OrgField::PwNew => &mut self.settings.pw_new,
                OrgField::PwNew2 => &mut self.settings.pw_new2,
                OrgField::TeamName => &mut self.new_team_name,
            };
            if *cur == *snapshot {
                cur.clear();
            }
        }
    }

    /// The plaza folder assignment's server branch (async
    /// P2-C, from `set_plaza_item_folder`): the server
    /// column answered, so the live row patches in place
    /// and the local fallback mapping retires.
    pub(super) fn plaza_folder_apply_server(&mut self, item_id: &str, folder_id: &str) {
        if let Some(item) = self
            .showroom_live
            .iter_mut()
            .find(|x| s(x, "id") == item_id)
        {
            item["folder_id"] = if folder_id.is_empty() {
                Value::Null
            } else {
                json!(folder_id)
            };
        }
        if self.plaza_item_folders.remove(item_id).is_some() {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// The plaza folder assignment's local branch: the
    /// filing falls back to the client-side mapping (the
    /// item is someone else's, or the server could not be
    /// reached — the copy rule's "never blocked by an
    /// unreachable server", applied to the light case).
    pub(super) fn plaza_folder_apply_local(&mut self, item_id: &str, folder_id: &str) {
        let changed = if folder_id.is_empty() {
            self.plaza_item_folders.remove(item_id).is_some()
        } else {
            self.plaza_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// The AI save's silent status re-read landing (async
    /// P2-C): refresh `ai_status` only — this read never
    /// speaks (see `RemoteKind::SettingsAiStatusSilent`).
    pub(super) fn on_ai_status_silent_landed(&mut self, outcome: Result<Value, CallFail>) {
        if let Ok(v) = outcome {
            self.ai_status = Some(v);
        }
    }

    /// The push dialog's folder-list re-read landing (async
    /// P2-C): replace the open dialog's folder rows; any
    /// failure leaves the standing rows, as the synchronous
    /// chain's `if let Ok` did.
    pub(super) fn on_push_folders_landed(&mut self, outcome: Result<Value, CallFail>) {
        if let Ok(v) = outcome {
            self.push_dialog_folders_refreshed(&v);
        }
    }
}
