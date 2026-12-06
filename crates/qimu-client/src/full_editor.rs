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
    /// Canonical session state (line VN): Some when this
    /// session edits a canonical module version — the
    /// trio's load/save/lock all branch on it. None for
    /// every legacy session, exactly as before.
    pub(super) canon: Option<CanonEditSession>,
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
    /// Page edit lock (phase 1, design
    /// ~/workspace/qimu-pagelock/DESIGN.md): the occupation
    /// this session holds in the local library, if any. None
    /// for server-resident versions (out of phase-1 scope —
    /// no local row to lock) and for a session whose
    /// post-save migration claim failed and degraded to
    /// stamp-gate-only protection.
    pub(super) lock_key: Option<String>,
    /// The entry page recorded on the lock row (slot + page
    /// entity id); the heartbeat re-claim restates it
    /// verbatim.
    pub(super) lock_entry_slot: i64,
    pub(super) lock_entry_page_id: String,
    /// The base the session opened on, for the overwrite
    /// landing's stamp gate; refreshed from every landed
    /// save's version payload, so a session is never refused
    /// by its own landing.
    pub(super) base_stamp: EditBaseStamp,
    /// Last edit-lock claim / heartbeat.
    pub(super) last_beat: std::time::Instant,
    /// The one heartbeat beat currently out on its thread
    /// (perf line P3): the lock key it restamps and the
    /// receiver its answer lands on. None when no beat is
    /// in flight — the frame loop spawns the next beat only
    /// once the previous one has landed, so beats never
    /// pile threads up.
    pub(super) beat_in_flight: Option<(String, std::sync::mpsc::Receiver<Result<Value, String>>)>,
    /// The occupation is gone (it expired and another window
    /// took it over, or a heartbeat / the overwrite gate
    /// found another holder): overwrite refuses from here
    /// on; save-as stays open.
    pub(super) lock_lost: bool,
    /// Read-only open (phase 2, design §5.5): the session
    /// holds NO edit lock and can never land a save — the
    /// guest's save queue is drained and answered but the
    /// bytes are discarded, the deck bar's save cluster
    /// stays dark (dirty() is always false), and closing
    /// asks nothing. Set by the contention dialog's
    /// 只读打开； a normal open always constructs false.
    pub(super) readonly: bool,
    /// P4 perf attribution: whether this session's first
    /// core.ui draw has been logged (`editor.first_ui`), and
    /// the running aggregate behind the sampled `editor.ui`
    /// lines — total draw ms and draw count since the last
    /// flush, and when that window opened. All four are only
    /// touched while the perf switch is on.
    pub(super) ui_first_done: bool,
    pub(super) ui_agg_ms: u128,
    pub(super) ui_agg_frames: u64,
    pub(super) ui_agg_since: std::time::Instant,
    /// #106 Context isolation: the host Context state (fonts +
    /// style + zoom) captured on this session's first draw and
    /// restored when the overlay closes — the guest installs its
    /// own fonts/theme into the shared Context, and the host must
    /// get its own back (the show path's `restore_host_ui` remains
    /// as the fallback underneath). None until the first draw.
    pub(super) host_ctx: Option<HostCtxSnapshot>,
    /// #106 black box: how many of this session's first frames have
    /// been stage-traced (fork markers through the hosted_show
    /// gate). Tracing stops at 3; only touched while the perf
    /// switch is on.
    pub(super) bb_frames: u8,
}

/// Host egui Context state captured when a 106 session starts
/// drawing and restored when it closes (see
/// `PageEditState::host_ctx`). The guest's fonts ride inside its
/// `FontDefinitions`; its visuals ride inside the global `Style`
/// (`Context::set_visuals` writes the current theme's style), so
/// fonts + style + zoom cover the whole mutation surface the
/// guest touches (`ui_setup` / `theme::apply`).
pub(super) struct HostCtxSnapshot {
    fonts: egui::FontDefinitions,
    style: std::sync::Arc<egui::Style>,
    zoom: f32,
}

impl HostCtxSnapshot {
    fn capture(ctx: &egui::Context) -> Self {
        Self {
            fonts: ctx.fonts(|f| f.definitions().clone()),
            style: ctx.global_style(),
            zoom: ctx.zoom_factor(),
        }
    }
}

impl PageEditState {
    /// Put the captured host Context state back. This is an
    /// open/close-boundary restore, never per frame: the guest
    /// keeps its own fonts/theme for its whole lifetime, and only
    /// the close hands the Context back. No-op when the snapshot
    /// was never taken (the editor never drew). The caller still
    /// runs `HostedShow::restore_host_ui` afterwards as the
    /// standing fallback, exactly as the show path does.
    pub(super) fn restore_host_ctx(&self, ctx: &egui::Context) {
        if let Some(snap) = &self.host_ctx {
            ctx.set_fonts(snap.fonts.clone());
            ctx.set_global_style(snap.style.clone());
            if (ctx.zoom_factor() - snap.zoom).abs() > 1e-3 {
                ctx.set_zoom_factor(snap.zoom);
            }
            crate::perf_log("editor.context restored");
        }
    }
}

/// One canonical #106 open's identity (line VN — the
/// canonical editor trio): the module version the editor
/// opens on, its kind and the language group it edits. The
/// spec travels with the open job, the contention dialog's
/// retry and the landed session alike — it is everything
/// about the open that is NOT a legacy unit/version payload.
#[derive(Clone)]
pub(super) struct CanonEditorSpec {
    pub(super) module_id: String,
    pub(super) module_name: String,
    pub(super) version_id: String,
    /// "draft" | "formal" (VersionKind's wire form).
    pub(super) kind: String,
    /// Formal versions only; drafts carry none.
    pub(super) number: Option<String>,
    /// The REQUESTED language of the edited group; the load
    /// resolves it through the unified fallback chain and
    /// the session records the landing.
    pub(super) language: String,
}

/// A landed canonical session's own state on PageEditState
/// (line VN): Some exactly when the session edits a
/// canonical module version. `unit_id` on the state carries
/// the module id and `version_id` the module version id in
/// that case; the legacy fields the canonical model has no
/// counterpart for (rendition, semver status flow) stay
/// inert — every landing branches on this field first.
#[derive(Clone)]
pub(super) struct CanonEditSession {
    pub(super) module_id: String,
    /// The resolved language group this session edits.
    pub(super) language: String,
    pub(super) is_draft: bool,
    /// The opening stamp the save's core gate checks: the
    /// group's (reference_id, page_id, content_hash)
    /// sequence as loaded, re-based from every landed save's
    /// returned group.
    pub(super) base: Vec<(String, String, String)>,
}

/// The synthesized unit/version payloads a canonical open's
/// job record carries (line VN): the open machinery's shared
/// shapes (the finisher's state construction, the perf
/// lines) read unit id/name and version id/status/semver —
/// the module stands in as the unit, the version kind as the
/// status (draft → "draft", formal → "normal", the legacy
/// published word), the formal number as the semver. The
/// CanonEditorSpec remains the authority for everything
/// canonical; these payloads are never read by a legacy
/// route or store call.
fn canon_open_payloads(spec: &CanonEditorSpec) -> (Value, Value) {
    let unit = json!({ "id": spec.module_id, "name": spec.module_name });
    let version = json!({
        "id": spec.version_id,
        "status": if spec.kind == "draft" { "draft" } else { "normal" },
        "semver": spec.number.clone().unwrap_or_default(),
        "pages": [],
    });
    (unit, version)
}

/// The re-base stamp of a landed canonical save (line VN):
/// the save outcome's page sequence as (reference_id,
/// page_id, content_hash) triples — the shape the next
/// save's core stamp gate checks against.
fn canon_base_from_outcome(resp: &Value) -> Vec<(String, String, String)> {
    resp.get("pages")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|p| (s(p, "reference_id"), s(p, "id"), s(p, "content_hash")))
                .collect()
        })
        .unwrap_or_default()
}

/// The base a 106 session opened on, remembered for the
/// overwrite landing's stamp gate (design §5.6): the
/// version row's fragment hash, speaker scripts and
/// page-id sequence as they stood when the editor opened.
/// The gate compares all three on the draft face (the
/// scripts leg exists because a scripts PUT moves
/// scripts_json without touching the fragment hash).
#[derive(Clone)]
pub(super) struct EditBaseStamp {
    pub(super) fragment_hash: String,
    pub(super) scripts: Vec<String>,
    pub(super) page_ids: Vec<String>,
}

fn stamp_of_version(v: &Value) -> EditBaseStamp {
    let scripts = v
        .get("scripts")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| t.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    let page_ids = v
        .get("pages")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().map(|p| s(p, "id")).collect())
        .unwrap_or_default();
    EditBaseStamp {
        fragment_hash: s(v, "fragment_hash"),
        scripts,
        page_ids,
    }
}

/// The lock key a session on this version contends for
/// (design §5.1): a draft-shaped row is itself the
/// contested surface; a published version's contested
/// surface is its rendition's one working-draft slot, so
/// two windows opening different published versions of one
/// rendition still meet on one key.
fn edit_lock_key(version_id: &str, status: &str, rendition_id: &str) -> String {
    if status == "normal" || status.is_empty() {
        format!("work:{rendition_id}")
    } else {
        format!("ver:{version_id}")
    }
}

/// Find one version's row payload inside a unit detail
/// (rendition rows carry `versions`, `working`, `latest` —
/// the working draft leaves the numbered list).
fn find_version_row(detail: &Value, version_id: &str) -> Option<Value> {
    let rends = detail.get("renditions").and_then(|r| r.as_array())?;
    for row in rends {
        if let Some(versions) = row.get("versions").and_then(|x| x.as_array()) {
            if let Some(v) = versions.iter().find(|v| s(v, "id") == version_id) {
                return Some(v.clone());
            }
        }
        for field in ["working", "latest"] {
            if let Some(v) = row.get(field) {
                if v.is_object() && s(v, "id") == version_id {
                    return Some(v.clone());
                }
            }
        }
    }
    None
}

/// The contention detail for a refused open (design §5.5):
/// only what the lock row proves. The holder is another
/// Qimu window on this machine — no person or machine
/// names (the library's owner is the same person, the
/// host is this host; either would say nothing). This is
/// the dialog BODY under the title "这一页正被另一个启幕
/// 窗口编辑", so it carries the version face, the holder's
/// start time and span, and the same-page tail — but not
/// the title's own clause again. Every fragment goes
/// through tr() (lockfix 2026-12-02).
/// The version face the contention dialog names (legacy
/// wording): an unnumbered draft, a published version whose
/// writes land on a working draft, or a numbered version.
fn edit_lock_face(semver: &str, status: &str) -> String {
    if status == "working" || (status == "draft" && semver.is_empty()) {
        tr("未定号草稿").to_string()
    } else if status == "normal" || status.is_empty() {
        craft_i18n::fmt(
            tr("已发布版本 v{semver}（写入时落工作草稿）"),
            &[("semver", semver)],
        )
    } else {
        craft_i18n::fmt(tr("版本 v{semver}"), &[("semver", semver)])
    }
}

fn edit_lock_contention_detail(
    holder: &Value,
    my_page_id: &str,
    my_slot: i64,
    face: &str,
) -> String {
    let started = holder
        .get("started_ms")
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    if started <= 0 {
        // No provable holder row (it vanished between the
        // claim and the read): say only that it is taken.
        return tr("暂时无法打开编辑器。").to_string();
    }
    let mins = ((qimu_core::auth::now_ms() - started) / 60_000).max(0);
    let span = if mins < 1 {
        tr("不足 1 分钟").to_string()
    } else {
        craft_i18n::fmt(tr("约 {mins} 分钟"), &[("mins", &mins.to_string())])
    };
    let holder_page = holder
        .get("entry_page_id")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let holder_slot = holder
        .get("entry_slot")
        .and_then(|x| x.as_i64())
        .unwrap_or(-1);
    let same_page = (!my_page_id.is_empty() && holder_page == my_page_id)
        || (holder_slot >= 0 && holder_slot == my_slot);
    let tail = if same_page {
        tr("对方编辑的正是这一页。")
    } else {
        tr("对方编辑的是同一版本的其他页；编辑器保存时会整版写入，因此不能同时编辑。")
    };
    craft_i18n::fmt(
        tr("{face}，对方于 {started} 开始编辑，已持续 {span}。{tail}"),
        &[
            ("face", &face),
            ("started", &fmt_time(started)),
            ("span", &span),
            ("tail", tail),
        ],
    )
}

impl PageEditState {
    pub(super) fn dirty(&self) -> bool {
        // A read-only session (phase 2) has nothing the
        // close guard or the deck bar's dirty light may act
        // on: its edits can never be saved, by construction.
        !self.readonly && (self.save_failed || self.core.is_dirty())
    }
}

/// The edit-lock claim an editor-open job runs as its first
/// step (editor async phase 1, design ~/workspace/
/// qimu-editorasync §5): everything the claim call needs,
/// precomputed on the UI thread before the spawn — the key
/// is a pure function of the version payload, the entry
/// page id a pure read of it — so the worker never touches
/// UI state to claim. The body the worker posts is the
/// `claim_edit_lock` body byte for byte; only the calling
/// thread and the result envelope changed.
pub(super) struct EditorClaim {
    version_id: String,
    lock_key: String,
    unit_id: String,
    rendition_id: String,
    entry_slot: i64,
    entry_page_id: String,
    /// Canonical open (line VN): the claim posts to the
    /// module-version arm and the lock key is the version's
    /// `mver:` key. False for every legacy claim, whose arm
    /// and keys are unchanged.
    canon: bool,
}

/// What an editor-open job reports (editor async phase 1):
/// the claim runs inside the job now, so contention is an
/// outcome the poll surfaces — the same Confirm dialog the
/// synchronous claim used to push from the click — and a
/// failure carries the lock key the job still holds so the
/// poll can give it back.
pub(super) enum EditorOpenOutcome {
    /// Deck loaded, parsed AND taken over on the worker
    /// (editor async phase 2; takeover completed by the
    /// async-boundary fix, 2026-12-02): the job built a
    /// fresh engine Session on its own thread, staged its
    /// parse and ran `file.adopt` (memoryOnly) into it, so
    /// the payload is a session whose document is already
    /// open, plus the adopt's result JSON (the damage
    /// note's source, read by the finisher exactly as
    /// before). The Session is plain engine data — no Rc /
    /// RefCell anywhere in its field tree, and the fork's
    /// own stage_loaded contract is written for off-thread
    /// reads — so it crosses where the LoadedFile did, and
    /// the UI thread's finisher only constructs the guest
    /// shell around it. `held` is the lock key the job
    /// actually claimed on the way in — None when the claim
    /// answered `absent` (server-resident version) or never
    /// ran (read-only open, no local library).
    Ready {
        session: deckcraft_engine::Session,
        opened: Value,
        held: Option<String>,
        /// Canonical opens only (line VN): the resolved
        /// language and the opening stamp the landed
        /// session's save gate checks, as the load leg read
        /// them. None for legacy opens.
        canon_base: Option<(String, Vec<(String, String, String)>)>,
    },
    /// Another window holds the version's edit lock: the
    /// job stopped before loading or encoding anything
    /// (fail-fast — the dialog needs only the holder).
    Contention { holder: Value },
    /// The open failed (claim error, load error). `held` is
    /// the lock key the job claimed before failing — the
    /// poll releases it; None when the claim itself failed
    /// or never ran.
    Failed { msg: String, held: Option<String> },
}

/// An in-flight 106 open (106 freeze fix, 2026-12-02): the
/// worker thread claims the edit lock, loads the version's
/// deck bytes, parses them and adopts them into a fresh
/// engine Session; the frame loop's poll collects the
/// outcome into `start_page_editor` (or the contention
/// dialog). The unit / version payloads ride along because
/// the Light overlay that supplied them is already closed
/// by the time the open lands.
pub(super) struct EditorOpening {
    rx: std::sync::mpsc::Receiver<EditorOpenOutcome>,
    unit: Value,
    version: Value,
    page: usize,
    /// When the open was registered (106 open timeout,
    /// 2026-12-02): the poll's deadline anchor and the
    /// landed-wait measurement for the perf log.
    started: std::time::Instant,
    /// The lock key this open contends for, precomputed at
    /// registration (editor async phase 1): the claim itself
    /// runs inside the job, so this field no longer proves
    /// a claim landed — it is the abandonment key. If the
    /// open never lands (timeout, disconnect), the poll
    /// releases it on a background thread; the release
    /// deletes by key + this process's holder identity, so
    /// it can only ever remove this process's own row, and
    /// a claim that lands after the release is left to the
    /// TTL / a retry's restamp (design §6 race analysis).
    /// The key a landed session actually holds arrives in
    /// the job's Ready outcome instead. None for read-only
    /// opens and for opens with no local library (nothing
    /// is ever claimed, so every release is a no-op).
    lock_key: Option<String>,
    /// Read-only open (phase 2): the landed session is
    /// marked readonly and holds no lock (lock_key stays
    /// None), so every failure arm's release is a no-op.
    readonly: bool,
    /// Canonical open (line VN): the spec the job runs on —
    /// the finisher builds the landed session's canonical
    /// state from it plus the outcome's stamp, and the
    /// contention arm retries through it. The unit/version
    /// payloads above are synthesized stand-ins for a
    /// canonical open (module as unit, kind/number as
    /// status/semver); this spec is the authority. None for
    /// legacy opens.
    canon_spec: Option<CanonEditorSpec>,
}

/// How often the open editor restamps its edit lock. The
/// TTL itself (120s) lives with the dispatch arm
/// (EDIT_LOCK_TTL_MS), beside the split lease's; 30s is
/// its quarter, tolerating three lost beats.
pub(super) const EDIT_LOCK_BEAT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the frame loop waits for the editor-open worker
/// before calling it: the job's bounded legs are individually
/// bounded (SQLite busy timeouts, the REST timeout, the
/// bounded locked-read fallback), so a job that outlives
/// this is wedged, not slow — the «正在打开» face retires,
/// the user is told, and a fresh click retries. The worker
/// thread is left to its fate (the capture timeout's
/// posture): its send lands on a dropped receiver and the
/// thread ends with its job — a parse wedged on a
/// pathological deck burns that one thread the same way
/// (design §6's accepted residual; the session is never
/// touched before the poll collects, so nothing is
/// polluted). 15s sits above every healthy local open the
/// diagnosis measured and below the REST leg's own 120s,
/// so a local open never times out while still making
/// progress the logs can show.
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

/// The editor-open worker's whole run (editor async,
/// design ~/workspace/qimu-editorasync §5): claim → load →
/// parse → adopt, one outcome sent back. The claim used to
/// run synchronously on the UI thread inside
/// open_page_editor, where a store contended by another
/// window froze the frame loop before the «正在打开» face
/// could even stand; it is the job's first step now, over
/// work_call_thread — call_work's own thread twin, same
/// dispatch-then-REST routing (the edit-lock arm is a
/// local dispatch arm and never falls through to REST). A
/// refused claim stops the job before any load: contention
/// is fail-fast. The parse (phase 2) is the fork's
/// `loaded_file`: the whole import + repair + clip-probe
/// weight of open_checked, run here so the UI thread never
/// pays it. The adopt (async-boundary fix, 2026-12-02)
/// completes the takeover here too: a fresh Session is
/// built on this thread, the parse staged into it and
/// `file.adopt` executed — the embedded-font install and
/// missing-fonts scan inside add_opened run over the
/// process-global font catalog, whose first build this
/// thread therefore also pays (the phase-2 warm-up that
/// used to stand here is subsumed: the adopt's own scan
/// is that first touch now). What crosses back is the
/// adopted session plus the adopt's result JSON; the
/// poll's finisher only constructs the guest shell around
/// it. Read-only opens pass claim=None and skip the claim
/// step entirely — they never claimed, and still don't;
/// every later step, the adopt included, is the same.
fn run_editor_open_job(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    version: &Value,
    unit_name: &str,
    server: &str,
    token: Option<&str>,
    claim: Option<EditorClaim>,
    canon: Option<CanonEditorSpec>,
    tx: &std::sync::mpsc::Sender<EditorOpenOutcome>,
) {
    let mut held: Option<String> = None;
    if let Some(c) = &claim {
        if local.is_some() {
            let t_claim = std::time::Instant::now();
            // Canonical claims post to the module-version arm
            // (line VN); its answers are the legacy arm's own
            // (claimed / absent / holder), so the outcome
            // handling below is shared verbatim.
            let claim_route = if c.canon {
                format!("/v1/module-versions/{}/edit-lock", c.version_id)
            } else {
                format!("/v1/versions/{}/edit-lock", c.version_id)
            };
            let resp = work_call_thread(
                local,
                server,
                token,
                "POST",
                &claim_route,
                Some(json!({
                    "lock_key": c.lock_key,
                    "unit_id": c.unit_id,
                    "rendition_id": c.rendition_id,
                    "entry_slot": c.entry_slot,
                    "entry_page_id": c.entry_page_id,
                })),
            );
            match resp {
                Ok(resp) if resp.get("claimed").and_then(|x| x.as_bool()) == Some(true) => {
                    crate::perf_log(&format!(
                        "editor.claim version={} outcome=claimed claim_ms={}",
                        c.version_id,
                        t_claim.elapsed().as_millis()
                    ));
                    held = Some(c.lock_key.clone());
                }
                Ok(resp) if resp.get("absent").and_then(|x| x.as_bool()) == Some(true) => {
                    // Server-resident version: outside the
                    // lock's phase-1 scope, proceed unlocked
                    // — the synchronous claim's exact answer.
                    crate::perf_log(&format!(
                        "editor.claim version={} outcome=absent claim_ms={}",
                        c.version_id,
                        t_claim.elapsed().as_millis()
                    ));
                }
                Ok(resp) => {
                    let holder = resp.get("holder").cloned().unwrap_or(Value::Null);
                    crate::perf_log(&format!(
                        "editor.claim version={} outcome=contention claim_ms={}",
                        c.version_id,
                        t_claim.elapsed().as_millis()
                    ));
                    let _ = tx.send(EditorOpenOutcome::Contention { holder });
                    return;
                }
                Err(e) => {
                    crate::perf_log(&format!(
                        "editor.claim version={} outcome=err claim_ms={} err={}",
                        c.version_id,
                        t_claim.elapsed().as_millis(),
                        e
                    ));
                    let _ = tx.send(EditorOpenOutcome::Failed { msg: e, held: None });
                    return;
                }
            }
        }
    }
    // The load: canonical opens assemble from the local
    // library's canonical channel only (line VN — canonical
    // content is local by model; there is no REST leg to fall
    // back to, and a version the library does not hold fails
    // the open honestly). Legacy opens keep load_editor_deck
    // exactly as it was.
    let (bytes, canon_base) = match &canon {
        Some(spec) => {
            match local.as_ref().and_then(|l| {
                l.assemble_module_version_editor_deck(&spec.version_id, &spec.language)
            }) {
                Some(Ok((bytes, _count, resolved, base))) => {
                    crate::perf_log(&format!(
                        "editor.load version={} canonical outcome=hit bytes={} language={}",
                        spec.version_id,
                        bytes.len(),
                        resolved
                    ));
                    (bytes, Some((resolved, base)))
                }
                Some(Err(e)) => {
                    let _ = tx.send(EditorOpenOutcome::Failed { msg: e, held });
                    return;
                }
                None => {
                    let _ = tx.send(EditorOpenOutcome::Failed {
                        msg: "本地库中没有这个模块版本".to_string(),
                        held,
                    });
                    return;
                }
            }
        }
        None => match load_editor_deck(local, version, server, token) {
            Ok((bytes, _)) => (bytes, None),
            Err(e) => {
                let _ = tx.send(EditorOpenOutcome::Failed { msg: e, held });
                return;
            }
        },
    };
    // The parse (editor async phase 2, design §3/§5): the
    // fork's background-open entry. Its failure is the
    // open's failure, worded by the poll's Failed arm
    // exactly as the UI-thread start's failure was — the
    // error source is the same engine either way.
    crate::perf_log("editor.parse begin");
    let t_parse = std::time::Instant::now();
    let loaded = match deckcraft_engine::cmd::file::loaded_file(unit_name, &bytes) {
        Ok(l) => l,
        Err(e) => {
            crate::perf_log(&format!(
                "editor.parse bytes={} FAILED after {}ms: {}",
                bytes.len(),
                t_parse.elapsed().as_millis(),
                e
            ));
            let _ = tx.send(EditorOpenOutcome::Failed {
                msg: e.to_string(),
                held,
            });
            return;
        }
    };
    crate::perf_log(&format!(
        "editor.parse bytes={} parse_ms={} slides={}",
        bytes.len(),
        t_parse.elapsed().as_millis(),
        loaded.doc.slides.len()
    ));
    // The takeover (async-boundary fix, 2026-12-02): the
    // adopt used to run in the finisher, on the UI thread,
    // after the poll had already taken the opening — past
    // the job's 15s abandonment line, with no watchdog over
    // it, so a wedge inside it froze the frame loop on the
    // «正在打开» face for good. It runs here now, inside
    // the job's envelope: a fresh Session (plain engine
    // data, no thread affinity — its constructor is a
    // panic-hook install plus defaults), the parse staged
    // into it, and the same `file.adopt` command the
    // finisher used to issue, with the same parameters
    // (`memoryOnly: true` — design §7: this shell's
    // documents are managed copies that must never be
    // written back). The adopt's add_opened pays the
    // embedded-font install and the missing-fonts scan on
    // this thread; the font catalog behind them is the
    // process-global OnceLock with every interior behind
    // RwLock/Mutex, and its first build lands here too —
    // the phase-2 warm-up this replaces existed only to
    // keep that build out of a UI-thread adopt. The
    // command path touches no Services: engine commands
    // take (&mut Session, params) only, and the damage
    // report rides back as session ui_requests the UI
    // drains on its first frames, exactly as it did when
    // the adopt ran moments earlier on that thread. The
    // begin mark is written before the segment starts —
    // perf_log appends synchronously — so a wedge inside
    // the segment is distinguishable from one before it.
    crate::perf_log("editor.adopt begin");
    let t_adopt = std::time::Instant::now();
    let mut session = deckcraft_engine::Session::new();
    let token = session.stage_loaded(loaded);
    let opened = match session.execute(
        "file.adopt",
        &json!({ "path": unit_name, "token": token, "memoryOnly": true }),
    ) {
        Ok(o) => o,
        Err(e) => {
            crate::perf_log(&format!(
                "editor.adopt FAILED after {}ms: {}",
                t_adopt.elapsed().as_millis(),
                e
            ));
            let _ = tx.send(EditorOpenOutcome::Failed {
                msg: e.to_string(),
                held,
            });
            return;
        }
    };
    crate::perf_log(&format!(
        "editor.adopt ok adopt_ms={} slides={}",
        t_adopt.elapsed().as_millis(),
        session.active().map_or(0, |doc| doc.doc.slides.len())
    ));
    let _ = tx.send(EditorOpenOutcome::Ready {
        session,
        opened,
        held,
        canon_base,
    });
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
        .find(|row| row.get("rendition").map(|r| s(r, "id")).unwrap_or_default() == rendition_id)
        .cloned()
}

impl App {
    /// One edit-lock claim (page edit lock, phase 1): the
    /// open's take, the frame loop's heartbeat and the
    /// overwrite gate's re-check are the same call — the
    /// dispatch arm's conditional UPDATE makes a self-claim
    /// a restamp. Returns the arm's payload: `claimed`,
    /// plus `holder` when another window holds it, plus
    /// `absent` when the version is not in the local
    /// library (server-resident — outside the lock's
    /// phase-1 scope, the caller proceeds unlocked).
    fn claim_edit_lock(
        &mut self,
        canon: bool,
        version_id: &str,
        lock_key: &str,
        unit_id: &str,
        rendition_id: &str,
        entry_slot: i64,
        entry_page_id: &str,
    ) -> Result<Value, String> {
        // Canonical sessions claim through the module-version
        // arm (line VN) — the same core claim behind it; only
        // the route differs.
        let route = if canon {
            format!("/v1/module-versions/{version_id}/edit-lock")
        } else {
            format!("/v1/versions/{version_id}/edit-lock")
        };
        self.call_work(
            "POST",
            &route,
            Some(json!({
                "lock_key": lock_key,
                "unit_id": unit_id,
                "rendition_id": rendition_id,
                "entry_slot": entry_slot,
                "entry_page_id": entry_page_id,
            })),
        )
    }

    /// Best-effort edit-lock release: every path that never
    /// reaches here is still covered by the lock's TTL and
    /// the dead-holder fast path, so a failure is logged,
    /// never surfaced. (The version id only shapes the
    /// route; the arm deletes by key + holder identity.)
    /// pub(super): main.rs's editor close paths release
    /// through here too — one release mouth for every exit.
    pub(super) fn release_edit_lock(&mut self, canon: bool, version_id: &str, lock_key: &str) {
        let route = if canon {
            format!("/v1/module-versions/{version_id}/edit-unlock")
        } else {
            format!("/v1/versions/{version_id}/edit-unlock")
        };
        if let Err(e) = self.call_work("POST", &route, Some(json!({ "lock_key": lock_key }))) {
            crate::perf_log(&format!("editor lock release failed key={lock_key}: {e}"));
        }
    }

    /// Fire-and-forget edit-lock release on a one-shot
    /// thread (editor async phase 1, design §6): the open
    /// poll's never-landed arms used to release through the
    /// synchronous release above, on the UI thread — with
    /// the store wedged (the very state the timeout arm
    /// exists for), the release call itself could freeze
    /// the frame loop it was rescuing. The release is
    /// best-effort everywhere it is used — the TTL and the
    /// dead-holder fast path stand behind it — so nothing
    /// waits on this thread; a failure lands in the perf
    /// log, exactly as the synchronous mouth's does. The
    /// route, body and delete-by-key+holder-identity are
    /// release_edit_lock's own, over work_call_thread (the
    /// same documented deviation as load_editor_deck's REST
    /// leg: this thread does not feed the org_unreachable
    /// latch). Editor close paths and the save migration
    /// keep the synchronous mouth — this one serves only
    /// the open chain's abandonment arms.
    fn release_edit_lock_bg(&self, canon: bool, version_id: &str, lock_key: &str) {
        let ctx = (
            self.local.clone(),
            self.server.clone(),
            self.token.clone(),
            version_id.to_string(),
            lock_key.to_string(),
            canon,
        );
        std::thread::spawn(move || {
            let (local, server, cred, vid, key, canon) = ctx;
            let route = if canon {
                format!("/v1/module-versions/{vid}/edit-unlock")
            } else {
                format!("/v1/versions/{vid}/edit-unlock")
            };
            if let Err(e) = work_call_thread(
                &local,
                &server,
                cred.as_deref(),
                "POST",
                &route,
                Some(json!({ "lock_key": key })),
            ) {
                crate::perf_log(&format!("editor lock release (bg) failed key={key}: {e}"));
            }
        });
    }

    /// One edit-lock heartbeat beat on a one-shot thread
    /// (perf line P3): the frame loop's restamp used to run
    /// through the synchronous claim_edit_lock, so every
    /// 30s beat charged its dispatch — and, with the lock
    /// not held locally, the REST leg behind it — to the UI
    /// thread. The beat now posts claim_edit_lock's body
    /// byte for byte over work_call_thread (the same
    /// documented deviation as release_edit_lock_bg's: this
    /// thread does not feed the org_unreachable latch) and
    /// the answer crosses back on the returned receiver;
    /// the frame loop applies it on a later frame and
    /// nothing ever waits on this thread. If the editor
    /// closed while the beat was out, the receiver is gone
    /// with the session state, the send fails and the
    /// thread ends — a beat outlives its session by at most
    /// its own call, and the lock row it may have restamped
    /// is this process's own, covered by the close paths'
    /// release and the TTL.
    fn beat_edit_lock_bg(
        &self,
        canon: bool,
        version_id: &str,
        lock_key: &str,
        unit_id: &str,
        rendition_id: &str,
        entry_slot: i64,
        entry_page_id: &str,
    ) -> std::sync::mpsc::Receiver<Result<Value, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = (
            self.local.clone(),
            self.server.clone(),
            self.token.clone(),
            version_id.to_string(),
            lock_key.to_string(),
            unit_id.to_string(),
            rendition_id.to_string(),
            entry_slot,
            entry_page_id.to_string(),
            canon,
        );
        std::thread::spawn(move || {
            let (local, server, cred, vid, key, uid, rid, slot, page_id, canon) = ctx;
            let route = if canon {
                format!("/v1/module-versions/{vid}/edit-lock")
            } else {
                format!("/v1/versions/{vid}/edit-lock")
            };
            let resp = work_call_thread(
                &local,
                &server,
                cred.as_deref(),
                "POST",
                &route,
                Some(json!({
                    "lock_key": key,
                    "unit_id": uid,
                    "rendition_id": rid,
                    "entry_slot": slot,
                    "entry_page_id": page_id,
                })),
            );
            let _ = tx.send(resp);
        });
        rx
    }

    /// After a save re-bases the session (page edit lock,
    /// phase 1): move the occupation to the key the landed
    /// surface contends for, under the same rule the open
    /// used — a draft landing keeps a `ver:` key, a
    /// published landing contends for the rendition's
    /// working-draft slot like any fresh open of it would.
    /// Returns false when the migration claim failed: the
    /// save already landed, so the session degrades to
    /// stamp-gate-only protection rather than pretending it
    /// still holds a lock it could not take.
    fn migrate_edit_lock(&mut self, pe: &mut PageEditState) -> bool {
        let Some(old_key) = pe.lock_key.clone() else {
            return true;
        };
        // A canonical session's key names the version it
        // currently stands on (line VN): an overwrite keeps
        // the version, so the key stands; a save-as re-bases
        // onto the new draft and the occupation follows it.
        let canon = pe.canon.is_some();
        let new_key = if canon {
            format!("mver:{}", pe.version_id)
        } else {
            edit_lock_key(&pe.version_id, &pe.status, &pe.rendition_id)
        };
        if new_key == old_key {
            return true;
        }
        self.release_edit_lock(canon, &pe.version_id, &old_key);
        match self.claim_edit_lock(
            canon,
            &pe.version_id,
            &new_key,
            &pe.unit_id,
            &pe.rendition_id,
            pe.lock_entry_slot,
            &pe.lock_entry_page_id,
        ) {
            Ok(resp) if resp.get("claimed").and_then(|x| x.as_bool()) == Some(true) => {
                pe.lock_key = Some(new_key);
                pe.last_beat = std::time::Instant::now();
                true
            }
            _ => {
                pe.lock_key = None;
                crate::perf_log(&format!(
                    "editor lock migration to {new_key} failed; session degraded to stamp gate only"
                ));
                false
            }
        }
    }

    /// Spawn the editor-open job and register it (editor
    /// async phase 1): both opens — the claiming one and
    /// the read-only one — run the same worker
    /// (run_editor_open_job) over the same owned context;
    /// they differ only in the claim spec (None = read-only,
    /// never claims) and in the abandonment key the poll
    /// releases if the open never lands (the precomputed
    /// contention key, and only when a local library exists
    /// to claim against).
    fn begin_editor_open(
        &mut self,
        unit: &Value,
        v: &Value,
        page: usize,
        claim: Option<EditorClaim>,
        readonly: bool,
        canon_spec: Option<CanonEditorSpec>,
    ) {
        let release_key = match (&claim, &self.local) {
            (Some(c), Some(_)) => Some(c.lock_key.clone()),
            _ => None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        // The worker's owned context, bundled so the spawn
        // closure captures exactly one value (the
        // work_call_thread shape: Arc store, payload clones,
        // server, credential). The unit name rides along
        // because the worker's parse names the LoadedFile
        // with it — and the worker's own file.adopt must
        // name the same string, the fork's staged-file
        // filter matching on it.
        let job_ctx = (
            self.local.clone(),
            v.clone(),
            s(unit, "name"),
            self.server.clone(),
            self.token.clone(),
            claim,
            canon_spec.clone(),
        );
        std::thread::spawn(move || {
            let (local, version, unit_name, server, cred, claim, canon) = job_ctx;
            run_editor_open_job(
                &local,
                &version,
                &unit_name,
                &server,
                cred.as_deref(),
                claim,
                canon,
                &tx,
            );
        });
        self.editor_opening = Some(EditorOpening {
            rx,
            unit: unit.clone(),
            version: v.clone(),
            page,
            started: std::time::Instant::now(),
            lock_key: release_key,
            readonly,
            canon_spec,
        });
    }

    /// The contention dialog for a refused open (design
    /// §5.5, lockfix 2026-12-02): not a toast — the
    /// established Overlay::Confirm form, so the user can
    /// retry the claim in place. The say/toast channel
    /// carries no buttons (its toast is a 3.4s text label);
    /// the dialog's dismiss is its weak 取消 button
    /// (= 知道了), the affirmative re-runs the open and
    /// re-claims, and a still-held lock brings the dialog
    /// back; the third answer, 只读打开, rides the same
    /// Confirm (main.rs's confirm renderer). This used to
    /// be pushed from open_page_editor's synchronous claim;
    /// the claim runs inside the job now (editor async
    /// phase 1), so the poll pushes it when the job reports
    /// contention — same dialog, same buttons, same retry
    /// semantics, one «正在打开» beat later.
    fn push_edit_lock_contention(&mut self, unit: &Value, v: &Value, page: usize, holder: &Value) {
        let version_id = s(v, "id");
        let status_raw = s(v, "status");
        let status = if status_raw.is_empty() {
            "normal".to_string()
        } else {
            status_raw
        };
        let entry_page_id = v
            .get("pages")
            .and_then(|x| x.as_array())
            .and_then(|arr| arr.get(page))
            .map(|p| s(p, "id"))
            .unwrap_or_default();
        crate::perf_log(&format!("editor lock contention: version={version_id}"));
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: tr("这一页正被另一个启幕窗口编辑").to_string(),
            body: edit_lock_contention_detail(
                holder,
                &entry_page_id,
                page as i64,
                &edit_lock_face(&s(v, "semver"), &status),
            ),
            confirm_label: tr("再试一次").to_string(),
            danger: false,
            action: ConfirmAction::RetryEditOpen {
                unit: unit.clone(),
                version: v.clone(),
                page,
            },
        }));
    }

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
        // Page edit lock (phase 1, design §5.3): a version
        // this process already edits is brought forward, not
        // stacked into a second session on the same base.
        let version_id = s(v, "id");
        if let Some(pos) = self.overlays.iter().rposition(
            |o| matches!(o, Overlay::PageEdit(pe) if pe.version_id == version_id && !pe.readonly),
        ) {
            let ov = self.overlays.remove(pos);
            self.overlays.push(ov);
            return;
        }
        // The occupation claim is the job's first step now
        // (editor async phase 1, design §5): this click only
        // precomputes the claim's pure inputs — the key is a
        // pure function of the version payload, the entry
        // page id a pure read of it — and registers the job.
        // A refused claim comes back as the job's Contention
        // outcome and the poll pushes the same dialog the
        // synchronous claim used to push from here; a claim
        // error comes back as Failed. Only a local library
        // can be locked: with no local store every version
        // is server-resident, and a version the local store
        // does not hold answers `absent` — both proceed
        // unlocked, the lock's phase-1 scope being
        // local-library versions; the worker keeps that
        // gate (it claims only when a local store exists).
        let status_raw = s(v, "status");
        let status = if status_raw.is_empty() {
            "normal".to_string()
        } else {
            status_raw
        };
        let lock_key = edit_lock_key(&version_id, &status, &s(v, "rendition_id"));
        let entry_page_id = v
            .get("pages")
            .and_then(|x| x.as_array())
            .and_then(|arr| arr.get(page))
            .map(|p| s(p, "id"))
            .unwrap_or_default();
        let claim = EditorClaim {
            version_id: version_id.clone(),
            lock_key,
            unit_id: s(unit, "id"),
            rendition_id: s(v, "rendition_id"),
            entry_slot: page as i64,
            entry_page_id,
            canon: false,
        };
        self.begin_editor_open(unit, v, page, Some(claim), false, None);
        crate::perf_log(&format!(
            "editor.open begin version={} page={}",
            s(v, "id"),
            page
        ));
    }

    /// Read-only open (page edit lock, phase 2, design
    /// §5.5): the contention dialog's third answer — look
    /// at the version another window is editing without
    /// claiming anything. The load is the editor open's own
    /// worker and the landed session is marked readonly,
    /// which disarms every save landing (see PageEditState).
    /// A version this process already edits — read-write or
    /// read-only — is brought forward instead: the live
    /// session is the better view either way. No claim is
    /// made and none is ever released for this open: the
    /// session's lock_key stays None throughout.
    pub(super) fn open_page_editor_readonly(&mut self, unit: &Value, v: &Value, page: usize) {
        if self.editor_opening.is_some() {
            self.say("编辑器正在打开，请稍候");
            return;
        }
        let version_id = s(v, "id");
        if let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(pe) if pe.version_id == version_id))
        {
            let ov = self.overlays.remove(pos);
            self.overlays.push(ov);
            return;
        }
        // The same job as the claiming open, minus the
        // claim (editor async phase 1): claim=None, so the
        // worker only loads and parses, and the registered
        // opening carries no abandonment key.
        self.begin_editor_open(unit, v, page, None, true, None);
        crate::perf_log(&format!(
            "editor.open readonly begin version={} page={}",
            s(v, "id"),
            page
        ));
    }

    /// Open 106 on a canonical module version (line VN — the
    /// #31 face's 全屏编辑 door): the same async open job as
    /// the legacy open, on the canonical trio — the claim
    /// posts to the module-version arm under the version's
    /// `mver:` key, the load assembles the version's language
    /// group from the local canonical channel, and the landed
    /// session carries the CanonEditSession its save landings
    /// branch on. The unit/version payloads the job record
    /// carries are synthesized stand-ins (module as unit,
    /// kind/number as status/semver); the spec is the
    /// authority, and no legacy read ever consumes them —
    /// canonical and legacy version ids live in disjoint
    /// spaces, so the bring-forward check below can never
    /// meet a legacy session.
    pub(super) fn open_canonical_page_editor(&mut self, spec: CanonEditorSpec, page: usize) {
        if self.editor_opening.is_some() {
            self.say("编辑器正在打开，请稍候");
            return;
        }
        if let Some(pos) = self.overlays.iter().rposition(|o| {
            matches!(o, Overlay::PageEdit(pe) if pe.version_id == spec.version_id && !pe.readonly)
        }) {
            let ov = self.overlays.remove(pos);
            self.overlays.push(ov);
            return;
        }
        let claim = EditorClaim {
            version_id: spec.version_id.clone(),
            lock_key: format!("mver:{}", spec.version_id),
            unit_id: spec.module_id.clone(),
            rendition_id: String::new(),
            entry_slot: page as i64,
            entry_page_id: String::new(),
            canon: true,
        };
        let (unit, version) = canon_open_payloads(&spec);
        self.begin_editor_open(
            &unit,
            &version,
            page,
            Some(claim),
            false,
            Some(spec.clone()),
        );
        crate::perf_log(&format!(
            "editor.open canonical begin version={} page={}",
            spec.version_id, page
        ));
    }

    /// Read-only canonical open (line VN): the canonical
    /// contention dialog's third answer — the same job minus
    /// the claim, the landed session marked readonly, exactly
    /// the legacy read-only open's posture.
    pub(super) fn open_canonical_page_editor_readonly(
        &mut self,
        spec: CanonEditorSpec,
        page: usize,
    ) {
        if self.editor_opening.is_some() {
            self.say("编辑器正在打开，请稍候");
            return;
        }
        if let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(pe) if pe.version_id == spec.version_id))
        {
            let ov = self.overlays.remove(pos);
            self.overlays.push(ov);
            return;
        }
        let (unit, version) = canon_open_payloads(&spec);
        self.begin_editor_open(&unit, &version, page, None, true, Some(spec.clone()));
        crate::perf_log(&format!(
            "editor.open canonical readonly begin version={} page={}",
            spec.version_id, page
        ));
    }

    /// The contention dialog for a refused canonical open
    /// (line VN): the legacy dialog's own shape and answers —
    /// retry re-claims through the spec, the alt answer opens
    /// read-only — with the canonical version face (a draft
    /// is unnumbered; a formal version's overwrite refusal is
    /// the model's own, so the face names no working draft).
    fn push_canon_edit_lock_contention(
        &mut self,
        spec: &CanonEditorSpec,
        page: usize,
        holder: &Value,
    ) {
        let face = if spec.kind == "draft" {
            tr("未定号草稿").to_string()
        } else {
            match &spec.number {
                Some(n) => craft_i18n::fmt(tr("正式版本 v{semver}"), &[("semver", n.as_str())]),
                None => tr("正式版本").to_string(),
            }
        };
        crate::perf_log(&format!(
            "editor lock contention (canonical): version={}",
            spec.version_id
        ));
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: tr("这一页正被另一个启幕窗口编辑").to_string(),
            body: edit_lock_contention_detail(holder, "", page as i64, &face),
            confirm_label: tr("再试一次").to_string(),
            danger: false,
            action: ConfirmAction::RetryCanonEditOpen {
                spec: spec.clone(),
                page,
            },
        }));
    }

    /// Collect a finished editor-open job (frame loop, beside
    /// the other channel drains): Ready hands the worker's
    /// adopted session to the finisher on this thread;
    /// Contention pushes the edit-lock dialog the synchronous
    /// claim used to push from the click; failure reports
    /// through say() and opens nothing — the outcomes the
    /// synchronous open produced, minus the freeze. Every
    /// never-landed arm gives the edit lock back on a
    /// background thread (release_edit_lock_bg): with the
    /// store wedged — the state these arms exist for — a
    /// synchronous release on this thread could freeze the
    /// frame loop all over again. The opening is taken
    /// before the finisher runs, as it always was — safe
    /// now in a way it was not while the adopt still ran
    /// there: everything document-heavy is inside the job,
    /// under the deadline below, and the finisher's bounded
    /// tail (guest construction + the opening slide jump)
    /// either lands the overlay or fails through
    /// start_page_editor's own arm, which reports and gives
    /// the lock back — no half-open state survives it.
    pub(super) fn poll_editor_open(&mut self) {
        let Some(job) = &self.editor_opening else {
            return;
        };
        match job.rx.try_recv() {
            Ok(EditorOpenOutcome::Ready {
                session,
                opened,
                held,
                canon_base,
            }) => {
                let waited = job.started.elapsed();
                let job = self.editor_opening.take().unwrap();
                crate::perf_log(&format!(
                    "editor.open landed wait_ms={} slides={}",
                    waited.as_millis(),
                    session.active().map_or(0, |doc| doc.doc.slides.len())
                ));
                // A canonical open lands its session state
                // from the spec plus the load's stamp (line
                // VN); a legacy open lands None, as before.
                let canon_session = match (&job.canon_spec, &canon_base) {
                    (Some(spec), Some((language, base))) => Some(CanonEditSession {
                        module_id: spec.module_id.clone(),
                        language: language.clone(),
                        is_draft: spec.kind == "draft",
                        base: base.clone(),
                    }),
                    _ => None,
                };
                self.start_page_editor(
                    &job.unit,
                    &job.version,
                    job.page,
                    session,
                    opened,
                    held,
                    job.readonly,
                    canon_session,
                );
            }
            Ok(EditorOpenOutcome::Contention { holder }) => {
                let job = self.editor_opening.take().unwrap();
                match &job.canon_spec {
                    Some(spec) => self.push_canon_edit_lock_contention(spec, job.page, &holder),
                    None => {
                        self.push_edit_lock_contention(&job.unit, &job.version, job.page, &holder)
                    }
                }
            }
            Ok(EditorOpenOutcome::Failed { msg, held }) => {
                let waited = job.started.elapsed();
                let vid = s(&job.version, "id");
                let canon = job.canon_spec.is_some();
                self.editor_opening = None;
                // An open that never lands gives its edit
                // lock back at once (page edit lock, phase
                // 1) — on a background thread now, like every
                // never-landed arm below.
                if let Some(key) = &held {
                    self.release_edit_lock_bg(canon, &vid, key);
                }
                crate::perf_log(&format!(
                    "editor.open failed after {}ms: {}",
                    waited.as_millis(),
                    msg
                ));
                self.say(format!("打开编辑器失败：{msg}"));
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
                // the click can simply be retried. The
                // deadline is the whole job's abandonment
                // line (editor async, design §6): claim +
                // load + parse + adopt all count against
                // it, and the
                // frame loop never blocked on any
                // of them, so retiring the face is all it
                // does. The lock release goes on a background
                // thread: the job may not even have claimed
                // yet (the release deletes only this process's
                // own row for the key, and a claim landing
                // after it is left to the TTL / a retry's
                // restamp), and a wedged store must not be
                // able to freeze this thread through the
                // release itself.
                if job.started.elapsed() > EDITOR_OPEN_TIMEOUT {
                    let waited = job.started.elapsed();
                    let lock_key = job.lock_key.clone();
                    let vid = s(&job.version, "id");
                    let canon = job.canon_spec.is_some();
                    self.editor_opening = None;
                    if let Some(key) = &lock_key {
                        self.release_edit_lock_bg(canon, &vid, key);
                    }
                    crate::perf_log(&format!(
                        "editor.open TIMEOUT after {}ms (limit {}s); worker abandoned",
                        waited.as_millis(),
                        EDITOR_OPEN_TIMEOUT.as_secs()
                    ));
                    self.say(tr("打开编辑器超时：后台加载未返回，请重试"));
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let waited = job.started.elapsed();
                let lock_key = job.lock_key.clone();
                let vid = s(&job.version, "id");
                let canon = job.canon_spec.is_some();
                self.editor_opening = None;
                if let Some(key) = &lock_key {
                    self.release_edit_lock_bg(canon, &vid, key);
                }
                crate::perf_log(&format!(
                    "editor.open worker disconnected after {}ms",
                    waited.as_millis()
                ));
                self.say("打开编辑器失败：后台打开线程意外结束，请重试");
            }
        }
    }

    /// The UI-thread finisher of the open (editor async
    /// phase 2, design ~/workspace/qimu-editorasync §3;
    /// takeover completed by the async-boundary fix,
    /// 2026-12-02): wrap the worker's adopted session in a
    /// hosted editor and push its overlay. The finisher
    /// cannot move to the worker — EmbeddedFullEditor
    /// carries an Rc save queue, so the started editor is
    /// !Send and must be constructed on the thread that
    /// will own it — but everything heavy already happened
    /// in the job (claim, load, parse, adopt); what remains
    /// here is the shell's construction (SlideApp::new, a
    /// struct literal that never reads the session) and
    /// the opening slide jump, measured by editor.start
    /// with the editor.app_new segment inside it. A failure
    /// here reports and gives the edit lock back on a
    /// background thread (below) — the opening was already
    /// retired by the poll, so no half-open state remains.
    fn start_page_editor(
        &mut self,
        unit: &Value,
        v: &Value,
        page: usize,
        session: deckcraft_engine::Session,
        opened: Value,
        lock_key: Option<String>,
        readonly: bool,
        canon_session: Option<CanonEditSession>,
    ) {
        let unit_id = s(unit, "id");
        let unit_name = s(unit, "name");
        let t_start = std::time::Instant::now();
        let core = match hosted_show::EmbeddedFullEditor::start_adopted(session, opened, page) {
            Ok(core) => core,
            Err(e) => {
                crate::perf_log(&format!(
                    "editor.start FAILED after {}ms: {}",
                    t_start.elapsed().as_millis(),
                    e
                ));
                // A start that fails hands the edit lock
                // back — no session will ever hold it. The
                // release goes on a background thread, like
                // the poll's never-landed arms: it is
                // best-effort, and this thread has just
                // proved it has better things to do than
                // wait on the store.
                if let Some(key) = &lock_key {
                    self.release_edit_lock_bg(canon_session.is_some(), &s(v, "id"), key);
                }
                self.say(format!("打开编辑器失败：{e}"));
                return;
            }
        };
        crate::perf_log(&format!(
            "editor.start ok ms={} slides={}",
            t_start.elapsed().as_millis(),
            core.slide_count()
        ));
        let damage = core.damage;
        let status = s(v, "status");
        let lock_entry_page_id = v
            .get("pages")
            .and_then(|x| x.as_array())
            .and_then(|arr| arr.get(page))
            .map(|p| s(p, "id"))
            .unwrap_or_default();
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
            canon: canon_session,
            core,
            bump: 1,
            note: String::new(),
            save_as_open: false,
            save_failed: false,
            lock_key,
            lock_entry_slot: page as i64,
            lock_entry_page_id,
            base_stamp: stamp_of_version(v),
            last_beat: std::time::Instant::now(),
            beat_in_flight: None,
            lock_lost: false,
            readonly,
            ui_first_done: false,
            ui_agg_ms: 0,
            ui_agg_frames: 0,
            ui_agg_since: std::time::Instant::now(),
            host_ctx: None,
            bb_frames: 0,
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
                        if pe.host_ctx.is_none() {
                            // #106 Context isolation: capture the
                            // host's fonts + style + zoom before the
                            // guest's first draw replaces them; the
                            // close paths restore from this snapshot.
                            // Runs regardless of the perf switch —
                            // it is the fix, not a marker.
                            pe.host_ctx = Some(HostCtxSnapshot::capture(ui.ctx()));
                            crate::perf_log("editor.context captured");
                        }
                        if crate::perf_enabled() {
                            // P4 editor draw attribution: the
                            // session's first draw gets its own
                            // `editor.first_ui` line; later draws
                            // fold into an aggregate flushed at
                            // most once per 5s (`editor.ui`),
                            // never per frame. Perf off keeps the
                            // bare call below, untouched.
                            let t = std::time::Instant::now();
                            pe.core.ui(ui);
                            let ms = t.elapsed().as_millis();
                            if !pe.ui_first_done {
                                pe.ui_first_done = true;
                                crate::perf_log(&format!("editor.first_ui ms={ms}"));
                            }
                            pe.ui_agg_ms += ms;
                            pe.ui_agg_frames += 1;
                            let win = pe.ui_agg_since.elapsed();
                            if win >= std::time::Duration::from_secs(5) {
                                crate::perf_log(&format!(
                                    "editor.ui total_ms={} frames={} window_ms={}",
                                    pe.ui_agg_ms,
                                    pe.ui_agg_frames,
                                    win.as_millis()
                                ));
                                pe.ui_agg_ms = 0;
                                pe.ui_agg_frames = 0;
                                pe.ui_agg_since = std::time::Instant::now();
                            }
                            if pe.bb_frames < 3 {
                                // #106 black box: close this traced
                                // frame and shut the fork-marker gate
                                // until the next frame's logic pass
                                // reopens it (App::logic). After the
                                // third frame the gate stays shut for
                                // the rest of the session.
                                crate::perf_log(&format!(
                                    "editor.frame end n={}",
                                    pe.bb_frames + 1
                                ));
                                pe.bb_frames += 1;
                                hosted_show::bb_set(false);
                            }
                        } else {
                            pe.core.ui(ui);
                        }
                    });
                if pe.save_as_open && !pe.readonly {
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
                                    if pe.canon.is_some() {
                                        // Canonical save-as
                                        // (line VN): the edited
                                        // deck lands as a NEW
                                        // DRAFT of the same
                                        // module — drafts are
                                        // unnumbered, so the
                                        // §8 bump segment and
                                        // the publish note have
                                        // no canonical meaning
                                        // and are not shown;
                                        // formalizing the
                                        // draft is the #31
                                        // face's own act.
                                        ui.horizontal(|ui| {
                                            ui.label(tr("另存为新草稿（转正在内容页进行）："));
                                            if ui.button(tr("保存为新草稿")).clicked() {
                                                save_as_save = true;
                                            }
                                            if ui.button(tr("取消")).clicked() {
                                                save_as_cancel = true;
                                            }
                                        });
                                        return;
                                    }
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
                if pe.readonly {
                    // The read-only banner (page edit lock,
                    // phase 2): this session can be read and
                    // copied from, never saved — the banner
                    // stands for the whole session, so the
                    // mode is never discovered at save time
                    // (there is no save to discover it at).
                    let banner_w = 560.0_f32.min(screen.width() - 24.0);
                    let pos = egui::pos2(
                        screen.center().x - banner_w / 2.0,
                        screen.min.y + 52.0,
                    );
                    egui::Area::new(egui::Id::new("page_edit_readonly"))
                        .fixed_pos(pos)
                        .order(egui::Order::Foreground)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::NONE
                                .fill(palette_color(PANEL_BG))
                                .corner_radius(6)
                                .stroke(egui::Stroke::new(
                                    1.5,
                                    palette_color(CARD_BORDER),
                                ))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(banner_w - 20.0);
                                    ui.label(tr("只读打开：这一页正被另一个启幕窗口编辑，本次只能查看，修改不会保存。"));
                                });
                        });
                }
                if pe.lock_lost {
                    // The lock-lost banner (page edit lock,
                    // phase 1): overwrite refuses while this
                    // stands; save-as remains the way out.
                    let banner_w = 560.0_f32.min(screen.width() - 24.0);
                    let pos = egui::pos2(
                        screen.center().x - banner_w / 2.0,
                        screen.min.y + 52.0,
                    );
                    egui::Area::new(egui::Id::new("page_edit_lock_lost"))
                        .fixed_pos(pos)
                        .order(egui::Order::Foreground)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::NONE
                                .fill(palette_color(PANEL_BG))
                                // Radius 6 (lockfix 2026-12-02):
                                // the 8 here sat outside the
                                // site-wide 0/2/4/6 scale.
                                .corner_radius(6)
                                .stroke(egui::Stroke::new(
                                    1.5,
                                    palette_color(CARD_BORDER),
                                ))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(banner_w - 20.0);
                                    ui.label(tr("编辑占用已失效（可能被另一窗口接管）：覆盖保存已禁用，可另存为新版本。"));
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
        // Edit-lock heartbeat (page edit lock, phase 1): the
        // claim call restamps this session's occupation. A
        // claim that comes back held by another window means
        // the occupation expired and was taken over — the
        // session keeps editing (save-as stays open) but
        // overwrite refuses from here on, with the banner
        // above saying why; the overwrite landing re-checks
        // at save time regardless (the double gate). A call
        // failure is not a loss — it is logged and retried
        // next interval.
        //
        // The beat itself runs on a one-shot thread (perf
        // line P3, beat_edit_lock_bg): the synchronous claim
        // used to charge every beat to the UI thread. The
        // answer is applied below when it lands, a frame or
        // a few after the beat fired — no gate moves with
        // it: the heartbeat was always advisory, and
        // land_overwrite's own synchronous re-claim at save
        // time (gate 1) stands exactly as it was, so a save
        // pressed while a beat is still out — or after the
        // TTL has passed with no beat back — is checked the
        // same way it always was. One beat in flight at a
        // time: a beat that outlasts its interval delays
        // the next one instead of piling threads up, and
        // the 120s TTL absorbs the slip (it already
        // tolerates three lost beats); once the late beat
        // lands, the next one fires on the next frame.
        let mut beat_done: Option<(String, Option<Result<Value, String>>)> = None;
        if let Some((key, rx)) = &pe.beat_in_flight {
            match rx.try_recv() {
                Ok(r) => beat_done = Some((key.clone(), Some(r))),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    beat_done = Some((key.clone(), None));
                }
            }
        }
        if let Some((beat_key, result)) = beat_done {
            pe.beat_in_flight = None;
            if pe.lock_key.as_deref() != Some(beat_key.as_str()) {
                // The lock migrated (or degraded away) while
                // this beat was out: its answer is about a
                // key the session no longer holds, and the
                // beat may have restamped that key's row
                // after the migration released it. Give the
                // row back in the background — the release
                // deletes by key + this process's holder
                // identity, so it can only ever remove our
                // own row; anything left is the TTL's
                // (design §6's accepted race class).
                self.release_edit_lock_bg(pe.canon.is_some(), &pe.version_id, &beat_key);
            } else if !pe.lock_lost {
                match result {
                    Some(Ok(resp))
                        if resp.get("claimed").and_then(|x| x.as_bool()) == Some(true) => {}
                    Some(Ok(_)) => {
                        pe.lock_lost = true;
                        self.msg = tr(
                            "编辑占用已失效（可能被另一窗口接管）：覆盖保存已禁用，可另存为新版本",
                        )
                        .into();
                    }
                    Some(Err(e)) => {
                        crate::perf_log(&format!("editor lock heartbeat failed: {e}"));
                    }
                    None => {
                        crate::perf_log("editor lock heartbeat thread ended without a result");
                    }
                }
            }
        }
        if pe.lock_key.is_some()
            && !pe.lock_lost
            && pe.beat_in_flight.is_none()
            && pe.last_beat.elapsed() >= EDIT_LOCK_BEAT
        {
            pe.last_beat = std::time::Instant::now();
            let key = pe.lock_key.clone().unwrap_or_default();
            let rx = self.beat_edit_lock_bg(
                pe.canon.is_some(),
                &pe.version_id,
                &key,
                &pe.unit_id,
                &pe.rendition_id,
                pe.lock_entry_slot,
                &pe.lock_entry_page_id,
            );
            pe.beat_in_flight = Some((key, rx));
        }
        // Guest saves (Ctrl+S / ribbon Save / Save As) arrive
        // through the host-save queue: plain Save lands through
        // the overwrite channel, Save As through the new-version
        // channel with the state's current bump + note. A failed
        // landing keeps the editor dirty via save_failed (the
        // guest already marked its copy saved).
        for req in pe.core.take_saves() {
            if pe.readonly {
                // Read-only session (phase 2): the drain IS
                // the answer — the host_save callback already
                // returned Ok when the request queued, so the
                // guest believes its copy saved — but the
                // bytes land nowhere, and the status line
                // says so plainly instead of letting the
                // belief stand.
                self.msg = tr("只读打开：修改不会保存").into();
                continue;
            }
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
        // Page edit lock double gate (phase 1, design
        // §5.6) — overwrite only; save-as never passes
        // through here and stays ungated, because it lands
        // a new row and can bury nobody.
        // Gate 1, the occupation: a session that already
        // knows it lost the lock refuses without a call;
        // otherwise the re-claim IS the check (a self-claim
        // restamps, a takeover surfaces as another holder).
        // P4 sync whitelist C1: this re-claim stays
        // synchronous by design (DESIGN §5.3) — the verdict
        // must precede the write with no window between;
        // never TM-route it.
        if pe.lock_lost {
            self.msg = tr("编辑占用已失效，覆盖保存已拒绝；请另存为新版本").into();
            return None;
        }
        if let Some(key) = pe.lock_key.clone() {
            match self.claim_edit_lock(
                pe.canon.is_some(),
                &pe.version_id,
                &key,
                &pe.unit_id,
                &pe.rendition_id,
                pe.lock_entry_slot,
                &pe.lock_entry_page_id,
            ) {
                Ok(resp) if resp.get("claimed").and_then(|x| x.as_bool()) == Some(true) => {}
                Ok(_) => {
                    pe.lock_lost = true;
                    self.msg =
                        tr("这一版本的编辑占用已被另一窗口接管，覆盖保存已拒绝；请另存为新版本")
                            .into();
                    return None;
                }
                Err(e) => {
                    self.msg = craft_i18n::fmt(
                        tr("覆盖保存失败：无法确认编辑占用（{e}）"),
                        &[("e", &e.to_string())],
                    );
                    return None;
                }
            }
        }
        // Canonical landing (line VN): the whole deck lands
        // on the edited language group through core's save
        // op — its stamp gate re-checks the opening stamp
        // inside the landing transaction, so the refusal
        // wording below is the core's own. A DRAFT version is
        // replaced in place; a FORMAL version refuses here
        // (never a silent rewrite of a numbered version —
        // the canonical model's save-as is a new draft, and
        // formalizing it is the content page's own act).
        if let Some(canon) = pe.canon.clone() {
            if !canon.is_draft {
                self.msg = tr("正式版本不能覆盖保存；请另存为新草稿，再在内容页转正").into();
                return None;
            }
            let base: Vec<Value> = canon
                .base
                .iter()
                .map(|(reference_id, page_id, content_hash)| {
                    json!({
                        "reference_id": reference_id,
                        "page_id": page_id,
                        "content_hash": content_hash,
                    })
                })
                .collect();
            return match self.call_work(
                "POST",
                &format!("/v1/module-versions/{}/replace-deck", pe.version_id),
                Some(json!({
                    "language": canon.language,
                    "data_base64": b64e(&bytes),
                    "base": base,
                })),
            ) {
                Ok(resp) => {
                    // Re-base the session's stamp on the
                    // landed group (the outcome's own page
                    // sequence), so a second save is never
                    // refused by its own landing; the lock
                    // key names the same version and stands.
                    if let Some(c) = &mut pe.canon {
                        c.base = canon_base_from_outcome(&resp);
                    }
                    let still_holding = self.migrate_edit_lock(pe);
                    if self.page_edit_after_save(pe, &bytes) {
                        self.msg = tr("已覆盖保存到草稿").into();
                    }
                    if !still_holding {
                        self.msg = format!(
                            "{}{}",
                            self.msg,
                            tr("（编辑占用迁移失败，本会话已降级为仅戳记保护）")
                        );
                    }
                    Some(pe.version_id.clone())
                }
                Err(e) => {
                    self.msg = craft_i18n::fmt(tr("覆盖保存失败：{e}"), &[("e", &e.to_string())]);
                    None
                }
            };
        }
        let target = if pe.status == "draft" || pe.status == "working" {
            pe.version_id.clone()
        } else if pe.status == "normal" || pe.status.is_empty() {
            let detail = match self.call_work("GET", &format!("/v1/units/{}", pe.unit_id), None) {
                Ok(d) => d,
                Err(e) => {
                    self.msg = craft_i18n::fmt(tr("覆盖保存失败：{e}"), &[("e", &e.to_string())]);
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
                    self.msg = craft_i18n::fmt(tr("覆盖保存失败：{e}"), &[("e", &e.to_string())]);
                    return None;
                }
            }
        } else {
            self.msg = "已回收/未通过的版本不能覆盖，请另存为新版本".into();
            return None;
        };
        let landed_on_draft = target != pe.version_id;
        // Gate 2, the stamp (design §5.6), draft face only:
        // the target row is replaced in place, so its
        // current fragment hash, scripts and page sequence
        // must still equal the base this session opened on.
        // Writers the lock
        // cannot see — an older client, a #31 page op, a
        // scripts PUT — move at least one of the two; a
        // mismatch refuses the overwrite and points at
        // save-as. The published face needs no stamp: its
        // target is the draft seeded a moment ago (a fresh
        // copy whose only prior content is the seed itself),
        // and an already-existing working draft refused
        // above — nothing of anyone's can be buried there.
        if !landed_on_draft {
            let detail = match self.call_work("GET", &format!("/v1/units/{}", pe.unit_id), None) {
                Ok(d) => d,
                Err(e) => {
                    self.msg = craft_i18n::fmt(tr("覆盖保存失败：{e}"), &[("e", &e.to_string())]);
                    return None;
                }
            };
            let stamp_ok = find_version_row(&detail, &target).is_some_and(|row| {
                let st = stamp_of_version(&row);
                st.fragment_hash == pe.base_stamp.fragment_hash
                    && st.scripts == pe.base_stamp.scripts
                    && st.page_ids == pe.base_stamp.page_ids
            });
            if !stamp_ok {
                self.msg =
                    tr("这一版本在你编辑期间已被其他窗口修改，覆盖保存已拒绝；请另存为新版本")
                        .into();
                return None;
            }
        }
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
                // Re-base the session's stamp + lock on the
                // landed row (page edit lock, phase 1): the
                // stamp refresh keeps a second save from
                // refusing itself, and the lock follows the
                // landed surface's key.
                pe.base_stamp = stamp_of_version(&v);
                let still_holding = self.migrate_edit_lock(pe);
                if self.page_edit_after_save(pe, &bytes) {
                    self.msg = if landed_on_draft {
                        "已写入未定号草稿（发布后定号）".into()
                    } else {
                        "已覆盖保存到草稿".into()
                    };
                }
                if !still_holding {
                    self.msg = format!(
                        "{}{}",
                        self.msg,
                        tr("（编辑占用迁移失败，本会话已降级为仅戳记保护）")
                    );
                }
                Some(target)
            }
            Err(e) => {
                self.msg = craft_i18n::fmt(tr("覆盖保存失败：{e}"), &[("e", &e.to_string())]);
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
        // Canonical landing (line VN): save-as is a NEW
        // DRAFT of the same module carrying the edited deck
        // — the canonical model has no editor-side publish:
        // the draft is born through the standing create arm,
        // the deck lands on its (empty) group through the
        // same save op the overwrite uses, and the session
        // re-bases onto the draft. Formalizing it is the
        // content page's own three-tier act, never the
        // editor's.
        if let Some(canon) = pe.canon.clone() {
            let created = match self.call_work(
                "POST",
                &format!("/v1/modules/{}/versions", canon.module_id),
                Some(json!({ "kind": "draft" })),
            ) {
                Ok(resp) => resp,
                Err(e) => {
                    self.msg = format!("另存失败：{e}");
                    return None;
                }
            };
            let new_id = created
                .get("version")
                .map(|v| s(v, "id"))
                .unwrap_or_default();
            if new_id.is_empty() {
                self.msg = "另存失败：服务器未返回新草稿".into();
                return None;
            }
            return match self.call_work(
                "POST",
                &format!("/v1/module-versions/{new_id}/replace-deck"),
                Some(json!({
                    "language": canon.language,
                    "data_base64": b64e(&bytes),
                    "base": [],
                })),
            ) {
                Ok(resp) => {
                    pe.version_id = new_id.clone();
                    pe.status = "draft".into();
                    pe.semver = String::new();
                    pe.canon = Some(CanonEditSession {
                        module_id: canon.module_id.clone(),
                        language: canon.language.clone(),
                        is_draft: true,
                        base: canon_base_from_outcome(&resp),
                    });
                    // The occupation follows the session
                    // onto the new draft's key (migrate reads
                    // the re-based version id).
                    let still_holding = self.migrate_edit_lock(pe);
                    if self.page_edit_after_save(pe, &bytes) {
                        self.msg = tr("已保存为新草稿").into();
                    }
                    if !still_holding {
                        self.msg = format!(
                            "{}{}",
                            self.msg,
                            tr("（编辑占用迁移失败，本会话已降级为仅戳记保护）")
                        );
                    }
                    Some(new_id)
                }
                Err(e) => {
                    // The deck never landed: the just-born
                    // draft is empty and was this save's own
                    // creation — trash it (the recycle-bin
                    // delete) rather than leaving an empty
                    // draft standing in the module. Best
                    // effort; the failure itself is the
                    // message that matters.
                    let _ =
                        self.call_work("DELETE", &format!("/v1/module-versions/{new_id}"), None);
                    self.msg = format!("另存失败：{e}");
                    None
                }
            };
        }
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
                // Re-base the stamp + lock on the landed row
                // (page edit lock, phase 1), exactly as the
                // overwrite landing does: save-as itself is
                // ungated, but the session that continues on
                // the new base is not.
                pe.base_stamp = stamp_of_version(&v);
                let still_holding = self.migrate_edit_lock(pe);
                let semver = pe.semver.clone();
                if self.page_edit_after_save(pe, &bytes) {
                    self.msg = format!("已保存为新版本 v{semver}");
                }
                if !still_holding {
                    self.msg = format!(
                        "{}{}",
                        self.msg,
                        tr("（编辑占用迁移失败，本会话已降级为仅戳记保护）")
                    );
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
