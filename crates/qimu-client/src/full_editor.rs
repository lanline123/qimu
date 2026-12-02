//! 106「编辑这一页」— the full DeckCraft editor page, hosted
//! (user ruling 2026-12-01: 106 replicates DeckCraft's editing
//! page wholesale; SPEC ~/workspace/qimu-106spec/SPEC.md).
//!
//! This module replaces the retired home-grown page editor
//! (the old page_editor.rs: a degraded per-page element model
//! loaded from the server's page-text endpoint and saved as an
//! ops payload). The editor is now
//! `hosted_show::EmbeddedFullEditor` — DeckCraft's own editor
//! (title bar, ribbon, status bar, task pane, thumbnail pane,
//! canvas, notes pane, dialogs, command palette) over a live
//! session whose document is the version's deck bytes,
//! assembled by `load_unit_version_deck` exactly as the normal
//! view loads them.
//!
//! Saves (Q2: unified with the normal view's two channels):
//! the guest's own save commands arrive through the shell's
//! host-save queue, and the bottom bar's save cluster calls the
//! same two landings directly —
//! - overwrite: POST /v1/versions/{id}/replace-content, with
//!   the normal view's governance (a draft / working version is
//!   replaced in place; a published version's edits land on a
//!   freshly seeded working draft; recalled / rejected refuse);
//! - save-as: POST /v1/units/{id}/publish under the §8 bump
//!   rule (the bump segment + note live in this state's save-as
//!   strip), landing a new numbered version.
//! After either landing the session re-bases on the bytes that
//! landed, so what the user sees is exactly what was saved and
//! the dirty flag clears. The guest's notes are the document's
//! own notes and ride the exported bytes — there is no separate
//! scripts channel any more.
//!
//! The editor stays open across saves (the normal view's
//! posture, not the old editor's save-and-close). Closing with
//! unsaved edits asks first (main.rs's DiscardPageEdit guard,
//! reading `dirty()` below).

use super::*;

/// One open 106 editor. Carried in `Overlay::PageEdit` — the
/// overlay slot, the shell badge (106) and the deck bar's
/// editing cluster all key on it exactly as they did on the
/// retired editor's state.
pub(super) struct PageEditState {
    /// The block the edited version belongs to (sdBlockPublish's
    /// publish half searches indexes by it).
    pub(super) unit_id: String,
    pub(super) unit_name: String,
    /// The version the editor opened on — and, after a save,
    /// the version the save landed on (save-as re-bases onto
    /// the new version; overwrite on a published version
    /// re-bases onto its working draft).
    pub(super) version_id: String,
    pub(super) semver: String,
    /// normal | draft | working | recalled | rejected, as the
    /// version payload carried it (empty reads as normal).
    pub(super) status: String,
    pub(super) rendition_id: String,
    /// The hosted full editor (session + save queue).
    pub(super) core: hosted_show::EmbeddedFullEditor,
    /// Save-as strip: bump segment (0 major / 1 minor /
    /// 2 patch — the §8 set) and the publish note.
    pub(super) bump: usize,
    pub(super) note: String,
    pub(super) save_as_open: bool,
    /// A guest save reached the host but its governance landing
    /// failed. The guest already marked its document saved, so
    /// this flag is what keeps the close guard and the deck
    /// bar's dirty light honest until a save lands; the failure
    /// itself is in `App::msg`, and the bottom bar's buttons
    /// retry from the session's current bytes.
    pub(super) save_failed: bool,
}

impl PageEditState {
    pub(super) fn dirty(&self) -> bool {
        self.save_failed || self.core.is_dirty()
    }
}

/// An in-flight 106 open (106 freeze fix, 2026-12-02): the
/// worker thread loads the version's deck bytes; the frame
/// loop's poll collects them into `start_page_editor`. The
/// unit / version payloads ride along because the Light
/// overlay that supplied them is already closed by the time
/// the bytes land.
pub(super) struct EditorOpening {
    rx: std::sync::mpsc::Receiver<Result<(Vec<u8>, i64), String>>,
    unit: Value,
    version: Value,
    page: usize,
    /// When the open was registered (106 open timeout,
    /// 2026-12-02): the poll's deadline anchor and the
    /// landed-wait measurement for the perf log.
    started: std::time::Instant,
}

/// How long the frame loop waits for the editor-open worker
/// before calling it: the load's own legs are individually
/// bounded (SQLite busy timeouts, the REST timeout, the
/// bounded locked-read fallback), so a load that outlives
/// this is wedged, not slow — the «正在打开» face retires,
/// the user is told, and a fresh click retries. The worker
/// thread is left to its fate (the capture timeout's
/// posture): its send lands on a dropped receiver and the
/// thread ends with its load. 15s sits above every healthy
/// local load the diagnosis measured and below the REST
/// leg's own 120s, so a local open never times out while
/// still making progress the logs can show.
pub(super) const EDITOR_OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// The worker thread's deck load for the editor open: the
/// semantic twin of present.rs's `load_unit_version_deck`,
/// rebuilt on thread-owned context (the Arc local store, the
/// cloned server / token) so it can run off the UI thread.
/// The local leg is the same assemble; the REST leg goes
/// through work_call_thread — call_work's own thread twin,
/// with the same dispatch-then-REST routing and the same
/// idxguard refusal — and the fragment decode + speaker-
/// script notes injection below mirrors present.rs line for
/// line. One documented deviation: this leg does not feed
/// the org_unreachable reachability latch (a Cell on App,
/// UI-thread-only by construction); every other call still
/// does, and a transport failure here surfaces as the open's
/// error all the same.
fn load_editor_deck(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    version: &Value,
    server: &str,
    token: Option<&str>,
) -> Result<(Vec<u8>, i64), String> {
    let version_id = s(version, "id");
    // Segment timings (106 open diagnosis, 2026-12-02):
    // one perf-log line per leg, so a wedged open names its
    // segment — local read / REST / decode / notes — in
    // client-perf.log instead of hanging in the dark.
    let t_all = std::time::Instant::now();
    let t_local = std::time::Instant::now();
    let local_outcome = local
        .as_ref()
        .and_then(|l| l.assemble_version_deck(&version_id));
    match local_outcome {
        Some(Ok(v)) => {
            crate::perf_log(&format!(
                "editor.load version={} local_ms={} outcome=hit bytes={} total_ms={}",
                version_id,
                t_local.elapsed().as_millis(),
                v.0.len(),
                t_all.elapsed().as_millis()
            ));
            Ok(v)
        }
        Some(Err(e)) => {
            crate::perf_log(&format!(
                "editor.load version={} local_ms={} outcome=err err={} total_ms={}",
                version_id,
                t_local.elapsed().as_millis(),
                e,
                t_all.elapsed().as_millis()
            ));
            Err(e)
        }
        None => {
            crate::perf_log(&format!(
                "editor.load version={} local outcome=miss; REST fallback",
                version_id
            ));
            let t_rest = std::time::Instant::now();
            let resp = work_call_thread(
                local,
                server,
                token,
                "GET",
                &format!("/v1/versions/{version_id}/fragment"),
                None,
            );
            let resp = match resp {
                Ok(r) => {
                    crate::perf_log(&format!(
                        "editor.load version={} rest_ms={} outcome=ok",
                        version_id,
                        t_rest.elapsed().as_millis()
                    ));
                    r
                }
                Err(e) => {
                    crate::perf_log(&format!(
                        "editor.load version={} rest_ms={} outcome=err err={}",
                        version_id,
                        t_rest.elapsed().as_millis(),
                        e
                    ));
                    return Err(e);
                }
            };
            let data = resp
                .get("data_base64")
                .and_then(|x| x.as_str())
                .ok_or_else(|| "片段响应缺少数据".to_string())?;
            let t_decode = std::time::Instant::now();
            let raw = b64d(data).map_err(|_| "片段数据损坏".to_string())?;
            crate::perf_log(&format!(
                "editor.load version={} decode_ms={} raw_bytes={}",
                version_id,
                t_decode.elapsed().as_millis(),
                raw.len()
            ));
            let t_notes = std::time::Instant::now();
            let scripts: Vec<String> = version
                .get("scripts")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|t| t.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default();
            let bytes = if scripts.iter().any(|t| !t.is_empty()) {
                match qimu_core::pptx::Package::load(&raw) {
                    Ok(mut pkg) => {
                        for (slot, script) in scripts.iter().enumerate() {
                            if !script.is_empty() {
                                qimu_core::pptx::set_notes_text(&mut pkg, slot, script);
                            }
                        }
                        pkg.to_bytes().unwrap_or(raw)
                    }
                    Err(_) => raw,
                }
            } else {
                raw
            };
            crate::perf_log(&format!(
                "editor.load version={} notes_ms={} total_ms={}",
                version_id,
                t_notes.elapsed().as_millis(),
                t_all.elapsed().as_millis()
            ));
            Ok((bytes, i(version, "page_count")))
        }
    }
}

/// The rendition row (form / lang / working draft) for a
/// rendition id, from the unit detail payload — the read both
/// save paths resolve through (the retired unit view's
/// rendition row, same shape).
fn full_rendition_row(detail: &Value, rendition_id: &str) -> Option<Value> {
    detail
        .get("renditions")
        .and_then(|r| r.as_array())?
        .iter()
        .find(|row| {
            row.get("rendition").map(|r| s(r, "id")).unwrap_or_default() == rendition_id
        })
        .cloned()
}

impl App {
    /// Open 106 on a unit version (the Light's「编辑这一页」
    /// door, content_detail.rs's open_light_editor): assemble
    /// the version's deck bytes and start the full editor on
    /// the Light's page. A failed load or start reports and
    /// opens nothing.
    pub(super) fn open_page_editor(&mut self, unit: &Value, v: &Value, page: usize) {
        // 106 freeze fix (2026-12-02; diagnosis qimu-106hang2):
        // the byte load used to run inline here — the assemble
        // on the store Mutex plus, in the degraded state, a
        // REST read with a 120s timeout — all on the UI thread,
        // so a contended library froze the frame loop for
        // minutes. The load now runs on a worker thread (the
        // owned-context shape of http.rs's work_call_thread);
        // this click only registers the job, the frame loop's
        // poll_editor_open collects it, and the «正在打开»
        // face in overlay_stack_ui stands meanwhile. The
        // editor's own start stays on the UI thread — see
        // start_page_editor.
        if self.editor_opening.is_some() {
            self.say("编辑器正在打开，请稍候");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        // The worker's owned context, bundled so the spawn
        // closure captures exactly one value (the
        // work_call_thread shape: Arc store, payload clones,
        // server, credential).
        let job_ctx = (
            self.local.clone(),
            v.clone(),
            self.server.clone(),
            self.token.clone(),
        );
        std::thread::spawn(move || {
            let (local, version, server, cred) = job_ctx;
            let out = load_editor_deck(&local, &version, &server, cred.as_deref());
            let _ = tx.send(out);
        });
        crate::perf_log(&format!(
            "editor.open begin version={} page={}",
            s(v, "id"),
            page
        ));
        self.editor_opening = Some(EditorOpening {
            rx,
            unit: unit.clone(),
            version: v.clone(),
            page,
            started: std::time::Instant::now(),
        });
    }

    /// Collect a finished editor-open job (frame loop, beside
    /// the other channel drains): success starts the editor on
    /// this thread; failure reports through say() and opens
    /// nothing — the outcome the synchronous open produced,
    /// minus the freeze.
    pub(super) fn poll_editor_open(&mut self) {
        let Some(job) = &self.editor_opening else {
            return;
        };
        match job.rx.try_recv() {
            Ok(Ok((bytes, _))) => {
                let waited = job.started.elapsed();
                let job = self.editor_opening.take().unwrap();
                crate::perf_log(&format!(
                    "editor.open landed wait_ms={} bytes={}",
                    waited.as_millis(),
                    bytes.len()
                ));
                self.start_page_editor(&job.unit, &job.version, job.page, bytes);
            }
            Ok(Err(e)) => {
                let waited = job.started.elapsed();
                self.editor_opening = None;
                crate::perf_log(&format!(
                    "editor.open load failed after {}ms: {}",
                    waited.as_millis(),
                    e
                ));
                self.say(format!("打开编辑器失败：{e}"));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // The bounded wait (106 open timeout,
                // 2026-12-02): a worker that never lands —
                // wedged on a store wait its own bounds
                // failed to cap — must not pin the «正在打开»
                // face forever. Retire the opening (the
                // worker's send then lands on a dropped
                // receiver and the thread ends with its
                // load; nothing is killed) and say so, so
                // the click can simply be retried.
                if job.started.elapsed() > EDITOR_OPEN_TIMEOUT {
                    let waited = job.started.elapsed();
                    self.editor_opening = None;
                    crate::perf_log(&format!(
                        "editor.open TIMEOUT after {}ms (limit {}s); worker abandoned",
                        waited.as_millis(),
                        EDITOR_OPEN_TIMEOUT.as_secs()
                    ));
                    self.say("打开编辑器超时：后台加载未返回，请重试");
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let waited = job.started.elapsed();
                self.editor_opening = None;
                crate::perf_log(&format!(
                    "editor.open worker disconnected after {}ms",
                    waited.as_millis()
                ));
                self.say("打开编辑器失败：后台打开线程意外结束，请重试");
            }
        }
    }

    /// The UI-thread half of the open: build the hosted editor
    /// on the loaded bytes and push its overlay. This half
    /// cannot move to the worker — EmbeddedFullEditor carries
    /// an Rc save queue, so the started editor is !Send and
    /// must be constructed on the thread that will own it. Its
    /// cost is the fork's own parse of one version's bytes
    /// (plus the once-per-process font scan), which the
    /// diagnosis measured at seconds — not the minutes the
    /// lock wait produced.
    fn start_page_editor(&mut self, unit: &Value, v: &Value, page: usize, bytes: Vec<u8>) {
        let unit_id = s(unit, "id");
        let unit_name = s(unit, "name");
        let t_start = std::time::Instant::now();
        let core = match hosted_show::EmbeddedFullEditor::start(&unit_name, &bytes, page) {
            Ok(core) => core,
            Err(e) => {
                crate::perf_log(&format!(
                    "editor.start FAILED after {}ms: {}",
                    t_start.elapsed().as_millis(),
                    e
                ));
                self.say(format!("打开编辑器失败：{e}"));
                return;
            }
        };
        crate::perf_log(&format!(
            "editor.start ok ms={} bytes={}",
            t_start.elapsed().as_millis(),
            bytes.len()
        ));
        let damage = core.damage;
        let status = s(v, "status");
        self.overlays.push(Overlay::PageEdit(PageEditState {
            unit_id,
            unit_name,
            version_id: s(v, "id"),
            semver: s(v, "semver"),
            status: if status.is_empty() {
                "normal".to_string()
            } else {
                status
            },
            rendition_id: s(v, "rendition_id"),
            core,
            bump: 1,
            note: String::new(),
            save_as_open: false,
            save_failed: false,
        }));
        if damage.lost_slides > 0 || damage.import_warnings > 0 {
            self.msg = format!(
                "已打开编辑器（{} 页读取失败，{} 条导入警告）",
                damage.lost_slides, damage.import_warnings
            );
        }
    }

    /// Render 106: the full editor over the whole screen, then
    /// the frame's bookkeeping — drain the guest's host-save
    /// queue into the two governance landings, and draw the
    /// save-as strip while it is open.
    pub(super) fn page_edit_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut pe: PageEditState,
    ) -> Option<Overlay> {
        let mut save_as_save = false;
        let mut save_as_cancel = false;
        egui::Area::new(egui::Id::new("page_edit"))
            .fixed_pos(screen.min)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(palette_color(PANEL_BG))
                    .show(ui, |ui| {
                        ui.set_min_size(screen.size());
                        pe.core.ui(ui);
                    });
                if pe.save_as_open {
                    // The §8 bump + note strip (the normal
                    // view's save-as panel shape), floated above
                    // the deck bar at the screen's bottom edge.
                    let strip_w = 520.0_f32.min(screen.width() - 24.0);
                    let pos = egui::pos2(
                        screen.center().x - strip_w / 2.0,
                        screen.max.y - 148.0,
                    );
                    egui::Area::new(egui::Id::new("page_edit_save_as"))
                        .fixed_pos(pos)
                        .order(egui::Order::Foreground)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::NONE
                                .fill(palette_color(PANEL_BG))
                                .corner_radius(8)
                                .stroke(egui::Stroke::new(
                                    1.5,
                                    palette_color(CARD_BORDER),
                                ))
                                .inner_margin(egui::Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(strip_w - 24.0);
                                    ui.horizontal(|ui| {
                                        ui.label("升版：");
                                        for (idx, label) in
                                            ["大版本", "小版本", "修订"].iter().enumerate()
                                        {
                                            if ui
                                                .selectable_label(pe.bump == idx, *label)
                                                .clicked()
                                            {
                                                pe.bump = idx;
                                            }
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label("备注：");
                                        ui.add(
                                            egui::TextEdit::singleline(&mut pe.note)
                                                .desired_width(240.0),
                                        );
                                        if ui.button("发布新版本").clicked() {
                                            save_as_save = true;
                                        }
                                        if ui.button("取消").clicked() {
                                            save_as_cancel = true;
                                        }
                                    });
                                });
                        });
                }
            });
        if save_as_cancel {
            pe.save_as_open = false;
        }
        if save_as_save {
            pe.save_as_open = false;
            match pe.core.export_bytes() {
                Ok(bytes) => {
                    if self.land_save_as(&mut pe, bytes).is_some() {
                        pe.save_failed = false;
                    } else {
                        pe.save_failed = true;
                    }
                }
                Err(e) => {
                    self.msg = format!("另存失败：{e}");
                    pe.save_failed = true;
                }
            }
        }
        // Guest saves (Ctrl+S / ribbon Save / Save As) arrive
        // through the host-save queue: plain Save lands through
        // the overwrite channel, Save As through the new-version
        // channel with the state's current bump + note. A failed
        // landing keeps the editor dirty via save_failed (the
        // guest already marked its copy saved).
        for req in pe.core.take_saves() {
            let landed = if req.save_as {
                self.land_save_as(&mut pe, req.bytes)
            } else {
                self.land_overwrite(&mut pe, req.bytes)
            };
            pe.save_failed = landed.is_none();
        }
        Some(Overlay::PageEdit(pe))
    }

    /// Post-save re-base (the retired unit view's after-save,
    /// same moves): the session reloads from exactly the bytes
    /// that landed, the version's cached renders are dropped
    /// (an overwrite keeps the version id, so without this the
    /// detail behind would go on showing pre-edit renders), and
    /// the detail refreshes. Returns false when the session
    /// reload failed — the save itself landed; the caller has
    /// already messaged the save, this only notes the reload.
    fn page_edit_after_save(&mut self, pe: &mut PageEditState, bytes: &[u8]) -> bool {
        let vid = pe.version_id.clone();
        self.thumbs
            .retain(|k, _| !k.starts_with(&format!("{vid}:")));
        self.stage_slides
            .retain(|k, _| !k.starts_with(&format!("stage:{vid}:")));
        let at = pe.core.current_slide();
        let name = pe.unit_name.clone();
        let reloaded = match pe.core.reload(&name, bytes, at) {
            Ok(()) => true,
            Err(e) => {
                self.msg = format!("已保存，但编辑器重载失败：{e}");
                false
            }
        };
        let uid = pe.unit_id.clone();
        self.reload_unit_detail(&uid);
        self.changed(Change::Units);
        reloaded
    }

    /// 覆盖保存 (the normal view's overwrite governance,
    /// verbatim in shape): a draft / working version is
    /// replaced in place through the replace-content channel;
    /// a published version's edits land on its working draft
    /// (seeded on the spot — never a silent rewrite of closed
    /// history, and never over an existing working draft);
    /// recalled / rejected versions refuse and point at
    /// save-as. Returns the version id the save landed on.
    pub(super) fn land_overwrite(
        &mut self,
        pe: &mut PageEditState,
        bytes: Vec<u8>,
    ) -> Option<String> {
        let target = if pe.status == "draft" || pe.status == "working" {
            pe.version_id.clone()
        } else if pe.status == "normal" || pe.status.is_empty() {
            let detail = match self.call_work("GET", &format!("/v1/units/{}", pe.unit_id), None)
            {
                Ok(d) => d,
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    return None;
                }
            };
            let row = full_rendition_row(&detail, &pe.rendition_id);
            let has_working = row
                .as_ref()
                .and_then(|r| r.get("working"))
                .is_some_and(|w| w.is_object());
            if has_working {
                self.msg = "已有未定号草稿，请先在内容页处理草稿后再覆盖".into();
                return None;
            }
            match self.call_work(
                "POST",
                &format!("/v1/renditions/{}/seed-working", pe.rendition_id),
                Some(json!({})),
            ) {
                Ok(resp) => {
                    let v = resp.get("version").cloned().unwrap_or(Value::Null);
                    let id = s(&v, "id");
                    if id.is_empty() {
                        self.msg = "建立未定号草稿失败".into();
                        return None;
                    }
                    id
                }
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    return None;
                }
            }
        } else {
            self.msg = "已回收/未通过的版本不能覆盖，请另存为新版本".into();
            return None;
        };
        let landed_on_draft = target != pe.version_id;
        match self.call_work(
            "POST",
            &format!("/v1/versions/{target}/replace-content"),
            Some(json!({ "data_base64": b64e(&bytes) })),
        ) {
            Ok(resp) => {
                let v = resp.get("version").cloned().unwrap_or(Value::Null);
                pe.version_id = target.clone();
                let landed_status = s(&v, "status");
                if !landed_status.is_empty() {
                    pe.status = landed_status;
                }
                pe.semver = s(&v, "semver");
                if self.page_edit_after_save(pe, &bytes) {
                    self.msg = if landed_on_draft {
                        "已写入未定号草稿（发布后定号）".into()
                    } else {
                        "已覆盖保存到草稿".into()
                    };
                }
                Some(target)
            }
            Err(e) => {
                self.msg = format!("覆盖保存失败：{e}");
                None
            }
        }
    }

    /// 另存为新版本 (the units/publish channel, §8 bump rule):
    /// the edited fragment becomes a new numbered version; the
    /// edited version itself is never mutated. The editor
    /// re-bases onto the version the save landed on. Returns
    /// the new version id (sdBlockPublish's publish half
    /// resolves against it).
    pub(super) fn land_save_as(
        &mut self,
        pe: &mut PageEditState,
        bytes: Vec<u8>,
    ) -> Option<String> {
        let (mut form, mut lang) = ("标准".to_string(), "zh".to_string());
        if let Ok(detail) = self.call_work("GET", &format!("/v1/units/{}", pe.unit_id), None) {
            if let Some(row) = full_rendition_row(&detail, &pe.rendition_id) {
                let rend = row.get("rendition").cloned().unwrap_or(Value::Null);
                if !s(&rend, "form").is_empty() {
                    form = s(&rend, "form");
                }
                if !s(&rend, "lang").is_empty() {
                    lang = s(&rend, "lang");
                }
            }
        }
        let bump = ["major", "minor", "patch"][pe.bump.min(2)];
        match self.call_work(
            "POST",
            &format!("/v1/units/{}/publish", pe.unit_id),
            Some(json!({
                "data_base64": b64e(&bytes),
                "form": form,
                "lang": lang,
                "bump": bump,
                "note": pe.note,
            })),
        ) {
            Ok(resp) => {
                let v = resp.get("version").cloned().unwrap_or(resp);
                let id = s(&v, "id");
                if id.is_empty() {
                    self.msg = "另存失败：服务器未返回新版本".into();
                    return None;
                }
                pe.version_id = id.clone();
                if !s(&v, "semver").is_empty() {
                    pe.semver = s(&v, "semver");
                }
                // The landed version's own status rules the
                // state (publish governance may land it as a
                // draft); fall back to normal only when the
                // response carries none.
                let landed_status = s(&v, "status");
                pe.status = if landed_status.is_empty() {
                    "normal".into()
                } else {
                    landed_status
                };
                let semver = pe.semver.clone();
                if self.page_edit_after_save(pe, &bytes) {
                    self.msg = format!("已保存为新版本 v{semver}");
                }
                Some(id)
            }
            Err(e) => {
                self.msg = format!("另存失败：{e}");
                None
            }
        }
    }
}
