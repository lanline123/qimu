//! qimu-client — the Rust desktop client (spec §4): four top-level pages
//! 演示厅 / 页面 / 索引页 / 设置. Working data lives in the client's
//! own in-process local library (qimu-core's Store, local-first
//! P0–P4); organization servers are an added layer, talked to over
//! HTTP only when the user connects one.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod account_menu;
mod cards;
mod chrome_icons;
mod clipboard;
mod community;
mod content;
mod content_bind;
mod content_detail;
mod content_drawer;
mod content_history;
mod content_light;
mod deck_bar;
mod direct_show;
mod drag;
mod drop_import;
mod ext_open;
mod folders;
mod fonts;
mod home;
mod http;
mod i18n;
mod importing;
mod index;
mod index_controls;
mod index_history;
mod index_lineage;
mod index_merge;
mod index_snapshot;
mod local_env;
mod media_ui;
mod menu_bar;
mod messages;
mod migration;
mod full_editor;
mod palette;
mod present;
mod produce;
mod products_ui;
mod prototype_dialogs;
mod refresh;
mod remote;
mod review;
mod select;
mod seq_thumbs;
mod server_menu;
mod session;
mod settings_ui;
mod shell;
mod showroom;
mod showroom_cache;
mod showroom_walls;
mod sidebar;
mod stats_hello;
mod temp_cache;
mod thumbs;
mod toolbar;
mod trash;
mod update_check;
mod view_slots;
mod widgets;
mod workspace_controls;

use clipboard::*;
use content::*;
use folders::*;
use home::*;
use http::*;
use i18n::*;
use importing::*;
use index::*;
use local_env::*;
use messages::*;
use migration::*;
use remote::*;
use full_editor::*;
#[allow(dead_code)] // T2 spike: hosted-show shell, no call sites yet
mod hosted_show;
mod hosted_audio;
mod local_render;
mod lan_share;
mod library_discovery;
mod local_dispatch;
mod local_store;
mod org_copy;
mod org_write;
mod modal_kit;
use present::*;
use prototype_dialogs::{
    sanitize_file_stem, PullDialogState, PushDialogState, ShareCodeState, ShareDialogState,
    ShareSentState,
};

use cards::*;
use chrome_icons::{bar_button_style, ChromeIcon, ChromeIcons};
use community::*;
use content_bind::{
    binding_group_lang, binding_targets, bound_langs_of, exact_binding, is_cross_binding,
    occupied_binding, positional_rep, positional_slots, sort_langs_by_priority,
    page_bind_state, version_owner, BindPanelState, CrossBindingRequest, CrossTarget,
    PageBindState, PageBindingRequest,
};
use content_drawer::{
    bind_pick_page_state, BindDrawerState, BindPickPageState, CrossActs, CrossCardHit,
    DrawerActions, DrawerPageRef,
};
use content_detail::{
    desc_line, display_versions, lang_code_of, lang_display_name, latest_version, load_my_note,
    my_note_key, page_desc, page_note, page_title, rendition_rows, resolve_priority_lang,
    resolve_unit_bar_version, seed_unit_notes, set_version_scripts, settle_unit_mine_edit,
    store_my_note, unit_note_shown, unit_notes_payload, unit_page_is_selected,
    unit_page_note_click, unit_page_targets, unit_versions, ContentWriteCtx, DetailAct,
    RendRow, UnitDeckView, UnitState, UnitVersion, UnitVisualSel,
};
use content_light::{light_pages_of, BindCardHit, LightCtx, LightPage, LightState};
use deck_bar::*;
use drag::*;
use ext_open::*;
use fonts::*;
use index_controls::{IndexMoreAction, IndexOverviewControls, IndexScope, IndexSubmitCtx};
use org_copy::{
    MatCont, MatCtx, MatGate, MatJob, NotesCont, NotesSurface, ResolveJob, ResolveMode,
    ResolveThen,
};
use org_write::{OrgChannel, OrgField, OrgRefresh, OrgShape, OrgWriteCtx};
use produce::{ExtDoor, ProduceCtx, ProduceJob};
use prototype_dialogs::{DialogCtx, NameProbeSite};
use index_lineage::IndexGraphs;
use index_snapshot::{CompareView, SnapshotView};
use menu_bar::*;
use palette::*;
use qimu_core::store::{
    FolderDeleteSnapshot, FolderPosition, IndexGraph, IndexPosition, MergeRebinds, PageBindingRec,
    RenditionRec, SplitOutRecord, TrashRec, UnitPosition, UnitSnapshot, VerTagRec,
    VersionLineSnap, VersionRowSnap,
};
use refresh::*;
use review::*;
use select::*;
use seq_thumbs::*;
use session::*;
use stats_hello::*;
use showroom::*;
use sidebar::*;
use thumbs::*;
use toolbar::*;
use trash::*;
use update_check::*;
use view_slots::*;
use widgets::*;
use workspace_controls::{
    palette_color, query_component, WorkspaceControls, ENGLISH_UI, LIGHT_THEME,
};
use products_ui::{PdCacheCtx, ProductDetailState, ProductsFrame, ProductsState};
use media_ui::MediaState;
use settings_ui::SettingsState;

use base64::Engine;
use eframe::egui;
use serde_json::{json, Value};
use std::collections::BTreeMap;


/// Layout tokens: page content inset inside a dock frame — the
/// prototype's main padding (20px top / 22px sides); the sidebar
/// column is 268px by default on every page (.appbody grid).
pub const PAGE_PAD_L: f32 = 22.0;

fn spawn_open(path: &std::path::Path) -> std::io::Result<std::process::Child> {
    if cfg!(target_os = "windows") {
        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(path).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path).spawn()
    }
}

/// Short human label for one index entry's version policy (merge view).
fn semver_key(v: &str) -> (u64, u64, u64) {
    let mut it = v.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

fn entry_label(e: &Value) -> String {
    if e.is_null() {
        return "（无此条目）".into();
    }
    let pol = e.get("policy").cloned().unwrap_or(Value::Null);
    let base = if pol.get("locked").is_some() {
        format!(
            "锁定 v{}",
            e.get("locked_semver")
                .and_then(|x| x.as_str())
                .unwrap_or("?")
        )
    } else {
        "跟随最新".to_string()
    };
    // 用户裁定 2026-12-01：不再拼「 · 摘录 N 页」后缀
    // （excerpt_slots 仍决定条目实际播放的页，只是不打标签）。
    base
}

/// Visible-scope label for a showroom item's scope value
/// (org-model DESIGN §2.1 vocabulary). Only `org_public` is
/// produced this phase; the reserved tiers are mapped too, so
/// a future scoped item reads truthfully instead of leaking
/// its storage string. An empty value is missing data ("—");
/// an unrecognized non-empty value is shown as-is.
fn scope_label(scope: &str) -> String {
    match scope {
        "" => "—".into(),
        "org_public" => tr("全组织公开").into(),
        "private" => tr("仅自己").into(),
        _ if scope.starts_with("users:") => tr("指定成员").into(),
        _ if scope.starts_with("scoped:") && scope.contains("subtree") => tr("锚点部门及下级").into(),
        _ if scope.starts_with("scoped:") && scope.contains("node") => tr("锚点部门").into(),
        _ if scope.starts_with("scoped:") => tr("部门范围").into(),
        _ => scope.to_string(),
    }
}

fn fmt_time(ms: i64) -> String {
    // unix ms -> "YYYY-MM-DD HH:MM" (UTC+8 display for the LAN product)
    let secs = ms / 1000 + 8 * 3600;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hh, mm) = (rem / 3600, (rem % 3600) / 60);
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}-{mo:02}-{d:02} {hh:02}:{mm:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn b64e(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64d(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| e.to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Showroom,
    Products,
    Content,
    Index,
    Trash,
    Settings,
    Messages,
    /// 媒体压缩（#107）：由设置 92.10 的入口按钮跳入的独立
    /// 工具页，不进工具栏模块列（同 Messages 的挂法）。
    Media,
}

/// === Drill-down navigation stack (PageHost, prototype A9) =======
/// Architecture rule (user, 2026-11-23): a top-level page's
/// sub-pages are an explicit frame stack, never Option fields
/// toggled inside the main frame. Drill-in pushes a typed frame
/// carrying the identity of what it shows (list -> detail(id) ->
/// version(id) -> page(id)); back pops; the breadcrumb renders the
/// whole stack and any crumb can be clicked to jump back. A frame's
/// state is created on push and destroyed on pop (draft-retention
/// policy is noted per frame type where it matters). Modal tasks
/// live on a separate overlay stack above the frames: Esc closes
/// the top overlay first, then pops a frame. Switching top-level
/// pages never clears another page's stack. The legacy pages keep
/// their existing Option-based sub-pages until the retrofit package
/// moves them; everything written from this line on follows the
/// stack rule.
struct NavStack<F> {
    frames: Vec<F>,
}

impl<F> NavStack<F> {
    fn new(root: F) -> Self {
        Self { frames: vec![root] }
    }
    fn depth(&self) -> usize {
        self.frames.len()
    }
    fn top(&self) -> &F {
        self.frames
            .last()
            .expect("a nav stack always keeps its root frame")
    }
    fn top_mut(&mut self) -> &mut F {
        self.frames
            .last_mut()
            .expect("a nav stack always keeps its root frame")
    }
    fn push(&mut self, frame: F) {
        self.frames.push(frame);
    }
    /// Pop one frame; the root frame is never popped. Returns
    /// whether a frame was actually popped.
    fn pop(&mut self) -> bool {
        if self.frames.len() > 1 {
            self.frames.pop();
            true
        } else {
            false
        }
    }
    /// Breadcrumb jump: keep the frames up to and including `depth`.
    fn pop_to(&mut self, depth: usize) {
        if depth + 1 < self.frames.len() {
            self.frames.truncate(depth + 1);
        }
    }

    /// Swap the top frame out (frame-state take-out: a frame's form
    /// state is rendered alongside `&mut App`, which borrowing the
    /// stack would forbid; the caller renders the taken frame and
    /// swaps it back — or drops it and pops the placeholder to
    /// close). The placeholder is never rendered.
    fn replace_top(&mut self, frame: F) -> F {
        std::mem::replace(
            self.frames
                .last_mut()
                .expect("a nav stack always keeps its root frame"),
            frame,
        )
    }

    /// The root frame (page-level view state that other pages'
    /// actions occasionally reset, e.g. the wall selection).
    fn root_mut(&mut self) -> &mut F {
        self.frames
            .first_mut()
            .expect("a nav stack always keeps its root frame")
    }

    /// All frames, bottom to top (the deck-title rename's
    /// sync walks the open chain: every frame of one deck
    /// carries its own item clone).
    fn iter_mut(&mut self) -> std::slice::IterMut<'_, F> {
        self.frames.iter_mut()
    }
}

/// The overlay stack's payloads. Overlays render above the page
/// frames in stack order; Confirm is the top-most kind and is the
/// only one allowed to stack over another overlay (over PageEdit).
enum Overlay {
    /// `index_id` is captured when the window opens (audit M2):
    /// the window renders and acts on that index's detail frame
    /// only, and closes if a different frame is current — it
    /// must never silently rebind to whatever detail is open.
    AllVersions { entry_pos: usize, index_id: String },
    Present(PresentState),
    PageEdit(PageEditState),
    Light(LightState),
    PickTemplate(PickTemplateState),
    Confirm(ConfirmState),
    DeckInfo(DeckInfoState),
    InsertOrder(InsertOrderState),
    DraftPublish(DraftPublishState),
}

struct ConfirmState {
    title: String,
    body: String,
    confirm_label: String,
    danger: bool,
    action: ConfirmAction,
}

enum ConfirmAction {
    PurgeTrash(String), // trash row id
    PurgeTrashMany(Vec<String>),
    EmptyTrash,
    DiscardPageEdit,
    /// Drill-align S6 (user ruling 2026-11-30): the deck
    /// frame's unsaved page reorder is about to be dropped by
    /// leaving the frame — the affirmative answer pops the
    /// deck frame, discarding the working order (the pinned
    /// order and the item itself are never touched).
    DiscardDeckReorder,
    MovePageBinding(PageBindingRequest),
    /// Transplant T1: the in-process PDF export hit TextLoss and
    /// the user accepted the raster-only retry (no text layer).
    /// Carries the deck bytes as assembled when the warning was
    /// raised (audit2 E-L5): the retry exports exactly the deck
    /// the user was warned about, not whatever the library has
    /// since become.
    PdfRasterFallback {
        deck: Vec<u8>,
        form: String,
        page: Option<usize>,
        stem: String,
    },
    /// Library discovery (2026-11-25): the post-relocation prompt's
    /// affirmative answer — delete the source library a verified
    /// relocation into the standard directory left behind.
    DeleteOldLibrary(std::path::PathBuf),
    /// Tier-B library rescue (2026-11-30 librescue line): the
    /// affirmative answer to the "a much fuller old library
    /// exists" prompt — registers the switch in the bootstrap
    /// config; the switch itself executes inside the next
    /// launch's library resolution, before any store opens
    /// (the running session's library is never swapped under
    /// it). Carries the candidate library's directory.
    AcceptRescue(std::path::PathBuf),
    /// Settings → 服务器卡片「关闭服务器」 (user ruling
    /// 2026-11-25): carries the saved-connection index whose
    /// server receives POST /v1/admin/shutdown.
    ShutdownServer(usize),
    /// External-open failure notice (user ruling
    /// 2026-11-30): a pure acknowledgement — the modal is
    /// the message (its body carries the cache file's
    /// path), and confirming it changes nothing.
    Acknowledge,
    /// Page edit lock (phase 1, design §5.5): the
    /// contention dialog's affirmative answer — try the
    /// claim again for the same unit/version/page; still
    /// held → the dialog comes back, free → the editor
    /// opens. Carries the open's own arguments, so the
    /// retry re-runs open_page_editor verbatim.
    RetryEditOpen {
        unit: Value,
        version: Value,
        page: usize,
    },
}

/// One wall cover, resolved for one presentation language
/// (wall language-follow line, user ruling 2026-12-04):
/// the version whose thumbnail the card shows, and
/// whether that presentation fell back — the cover stands
/// in a language other than the one it was resolved for
/// (the preference has no counterpart, the first language
/// stands in), so wall cards mark it 缺译. The
/// `index_covers` key carries the language dimension —
/// (index id, language code) — so a cover answers only
/// the preference it was resolved under: a preference
/// change re-keys every lookup and the fill passes
/// re-resolve, instead of the old fill-once-sticky map
/// that never invalidated short of logout.
#[derive(Clone, Default)]
struct IndexCover {
    vid: String,
    fell_back: bool,
}

/// Events from the AI-translation worker thread: progress ticks
/// while the server job runs, then exactly one terminal result (the
/// same payload the synchronous translate endpoint returns).
enum TranslateEvent {
    Progress(u64, usize, usize),
    Done(u64, Result<Value, String>),
}

struct App {
    server: String,
    current_server_name: String,
    username: String,
    password: String,
    token: Option<String>,
    user: Option<Value>,
    conns: Vec<Conn>,
    active: Option<usize>,
    /// Reachability latch (audit issue 4): set by the REST call
    /// layer when a request to the active server fails at
    /// transport level, cleared by the next call the server
    /// answers (any HTTP response — success or business error)
    /// and whenever the connection context is re-mirrored. The
    /// session status in `conns` is deliberately NOT rewritten:
    /// a transient outage must not discard a still-valid
    /// session, and nothing revalidates one periodically.
    org_unreachable: std::cell::Cell<bool>,
    /// Transport backoff for the org patrol (dead-server freeze
    /// fix, 2026-12-02): armed by the REST call layer beside the
    /// latch above whenever a call to the active server fails at
    /// transport level; the strike count doubles the cooldown
    /// (60s → 120s → 240s → 300s cap). While it runs, the patrol
    /// paths (refresh_org / refresh_guest / apply_dirty's org
    /// group) fire no REST at all; when it expires, liveness is
    /// re-probed on a worker thread (org_probe_rx), never inside
    /// a frame. User-initiated calls are never gated, and any
    /// answered call clears both fields at once. The latch's own
    /// semantics are untouched — this is purely a knock-rate
    /// limiter layered under it.
    org_cooldown_until: std::cell::Cell<Option<std::time::Instant>>,
    org_cooldown_strikes: std::cell::Cell<u32>,
    /// In-flight liveness probe (worker thread → frame drain;
    /// the update-check / LAN-discovery channel shape): carries
    /// the probed URL and whether the server answered at all.
    org_probe_rx: Option<std::sync::mpsc::Receiver<(String, bool)>>,
    /// The async TaskManager's UI-thread hub (async L0, DESIGN
    /// §2): every TM-managed remote call submits through it and
    /// its completions drain from it (remote.rs owns the whole
    /// mechanism; the sync ureq funnel above stays for the
    /// not-yet-migrated surfaces until P4).
    remote: RemoteHub,
    /// Session generation (async L0, DESIGN §2.3): bumped by
    /// every identity-context change — the bump funnels through
    /// `clear_account_state`, which every login / logout /
    /// connection switch / anonymous re-entry passes through —
    /// and stamped onto every TM submission; a result stamped
    /// with an older generation is void on arrival.
    session_gen: u64,
    add_url: String,
    add_name: String,
    add_user: String,
    add_pass: String,
    discovered: Vec<Value>,
    disc_rx: Option<std::sync::mpsc::Receiver<Vec<Value>>>,
    disc_scanning: bool,
    cache_dir_input: String,
    /// Settings 「数据目录」 input (library-discovery line): the
    /// staged text of the data-directory field; saving runs a
    /// verified relocation and rewrites the bootstrap config.
    data_dir_input: String,
    /// Settings 「自定义数据根目录」 input: the staged text of
    /// the custom data-root field; saving writes the bootstrap-
    /// layer pointer beside the legacy home, and the root is
    /// adopted at the next launch.
    data_root_input: String,
    pick: Option<PickState>,
    /// Cross-page deep-jump source (nav ruler 3): set when Home
    /// opens a detail on another page; that page's root then shows
    /// a back row returning here. Manual tab/menu switches clear it.
    deep_source: Option<Page>,
    folder_edit: Option<FolderEdit>,
    folder_edit_focus: bool,
    /// The std_title's open rename editor (cards.rs): one at
    /// a time, keyed to the deck item being renamed.
    deck_title_edit: Option<DeckTitleEdit>,
    deck_title_edit_focus: bool,
    folder_delete_confirm: Option<(String, String)>,
    /// Whole-deck duplicate prompt (fingerprint dedup phase
    /// 1): set when a lazy import is held because an existing
    /// index already carries its exact page sequence.
    import_dup_prompt: Option<ImportDupPrompt>,
    /// Page-merge confirmation (fingerprint dedup phase 2):
    /// set by the wall card's context menu or by a suspected
    /// pair's merge button; the dialog fetches nothing — the
    /// preview payload rides in the state.
    page_merge: Option<PageMergeDialog>,
    /// Suspected near-duplicate pairs (phase 3): set at an
    /// import's completion beat when a pair involves a page
    /// the import brought in.
    suspected_prompt: Option<Vec<(PairPageView, PairPageView)>>,
    /// Folder delete in flight on its worker thread: (folder id,
    /// mode). The delete never runs on the UI thread (see
    /// folder_delete_window); this doubles as the single-flight
    /// guard for the worker channel below.
    folder_deleting: Option<(String, String)>,
    folder_del_tx: std::sync::mpsc::Sender<FolderDeleteEvent>,
    folder_del_rx: std::sync::mpsc::Receiver<FolderDeleteEvent>,
    /// Generation of the current folder-delete context, same
    /// discipline as translate_gen: bumped by every account
    /// reset; a worker result from an older generation is
    /// dropped, never applied.
    folder_del_gen: u64,
    /// Org-trash merge for the trash page (see trash_load): the
    /// local rows render the moment the page opens; the server's
    /// rows are fetched on a worker thread and merged by the
    /// per-frame drain, so a server that has silently died can
    /// never park the trash page on a connect/read timeout.
    /// Generation discipline mirrors folder_del_gen: bumped by
    /// every trash load and every account reset; a stale result
    /// is dropped, never applied.
    trash_org_tx: std::sync::mpsc::Sender<TrashOrgEvent>,
    trash_org_rx: std::sync::mpsc::Receiver<TrashOrgEvent>,
    trash_org_gen: u64,
    /// The generation whose org-trash fetch is on its worker
    /// thread, if any (single-flight guard for the channel).
    trash_org_inflight: Option<u64>,
    /// The folder row currently being pressed (long-press drag
    /// gate); see FolderPress.
    folder_press: Option<FolderPress>,
    /// Sidebar folder-tree collapse state (folder collapse,
    /// our own addition — the prototype tree has no collapse;
    /// user ruling 2026-12-02): the ids of folders whose
    /// subtree is folded away in the sidebar trees. Persisted
    /// in client-settings (see load_folder_collapsed); one
    /// flat set serves every scope tree because folder ids
    /// are globally unique.
    folder_collapsed: std::collections::HashSet<String>,
    /// The left fixed sidebar's width (sidebar resize, user
    /// ruling 2026-12-02): one width shared by every page,
    /// dragged at the panel's right edge (see
    /// sidebar_resize_stripe), persisted in client-settings
    /// (see load_sidebar_width) and clamped to
    /// SIDEBAR_WIDTH_MIN..=SIDEBAR_WIDTH_MAX.
    sidebar_width: f32,
    /// The #105 light's language-rail collapse state (user
    /// ruling 2026-12-03): while true the rail folds away
    /// to a slim expand strip and the stage column takes
    /// the rest of the content width. Persisted in
    /// client-settings (see load_light_rail_collapsed);
    /// display-layer only — no binding data reads it.
    light_rail_collapsed: bool,
    /// The #105 light's notes-pane height and closed
    /// flag (notes split, user ruling 2026-12-03): an
    /// invisible drag band between the stage and the
    /// notes box resizes the box; dragging it shut
    /// closes the pane, and the slim hit edge left in
    /// its place reopens it with an upward drag.
    /// Persisted in client-settings (see
    /// load_light_note_h / load_light_note_closed);
    /// display-layer only.
    light_note_h: f32,
    light_note_closed: bool,
    /// The content-wall card currently being pressed (long-press
    /// card drag gate); see CardPress.
    card_press: Option<CardPress>,
    /// The #105 cross-source page picker's state (language
    /// modules phase 2, plan A + the drag design's docked
    /// drawer): anchored to one stage page, rendered in place
    /// of the light sidebar's bind face. None while closed.
    bind_drawer: Option<BindDrawerState>,
    /// Read-side resolution cache for cross-unit binding rows
    /// (content_drawer::App::resolve_cross_target), keyed by
    /// the viewing page's anchor + binding id + target page
    /// id — a page turn keys a fresh resolution, so a target
    /// rendition's newer version is picked up on the turn.
    cross_cache: std::collections::HashMap<String, CrossTarget>,
    /// Folder sync dialog (user ruling 2026-11-25): open flag,
    /// the server folder list fetched when the dialog opened,
    /// and the ids the user has ticked for pulling down. Sync is
    /// manual picking only — nothing is pulled on connect or
    /// refresh.
    folder_sync_open: bool,
    folder_sync_list: Vec<Value>,
    folder_sync_checked: std::collections::HashSet<String>,
    /// The sync dialog's deck section (user ruling 2026-12-02):
    /// the server decks not currently visible on this machine
    /// (locally deleted / shadowed ones and ones the wall has
    /// not picked up), fetched with the folder list when the
    /// dialog opens, the ids ticked for pulling down, and the
    /// fetch error when the deck list could not be read (the
    /// section then says so honestly instead of listing).
    folder_sync_decks: Vec<Value>,
    folder_sync_decks_checked: std::collections::HashSet<String>,
    folder_sync_decks_err: Option<String>,
    /// Message center (full version, 2026-11-25): `messages` is
    /// the local mirror list page_messages renders (newest
    /// first, already visibility-filtered by the local face);
    /// `msg_filter` is the sidebar directory's selected kind
    /// (None = 全部). The clear dialog carries its own mode
    /// state; `msg_pull_since` is the incremental pull cursor
    /// (max server created_ms merged, pulled with an overlap —
    /// the merge dedupes by id).
    messages: Vec<Value>,
    msg_filter: Option<String>,
    msg_pull_since: i64,
    /// The notification pull's TM slot (async L0): `Pending`
    /// while a pull is in flight — the org sweep re-enters
    /// `pull_notifications` every cycle, and the in-flight pull
    /// serves those beats instead of stacking a second one.
    msg_pull_state: CallState<()>,
    /// The refresh sweep's TM flight bookkeeping (async
    /// P1-A): one outstanding flight per sweep slice, with
    /// re-requests filed for re-submission on landing (see
    /// refresh.rs's SweepFlights). Reset with the account
    /// context in `clear_account_state` — its flights'
    /// events are voided by the session-generation bump, so
    /// their fill-ins never run to close the entries.
    sweep_flights: SweepFlights,
    /// In-flight TM content writes (async P2-A): TM token →
    /// fill-in context for the #31 publish/insert chains'
    /// remote landings. An entry naming a unit IS that unit's
    /// Pending state — its publish/insert controls lock while
    /// any entry names it; the entry retires when its event
    /// lands (or is voided at the drain's door).
    content_write_ctx: std::collections::HashMap<u64, ContentWriteCtx>,
    /// In-flight TM index submissions (async P2-B): TM
    /// token → fill-in context for `push_index_to_showroom`'s
    /// remote landings. An entry naming an index IS that
    /// index's submission Pending state — the push dialog's
    /// confirm locks while any entry names it; the entry
    /// retires when its event lands (or is voided at the
    /// drain's door).
    index_submit_ctx: std::collections::HashMap<u64, IndexSubmitCtx>,
    /// In-flight TM org/showroom writes (async P2-C): TM
    /// token → fill-in context for the organization, settings
    /// and showroom surfaces' remote landings (see
    /// org_write.rs). An entry naming a resource lane is
    /// that resource's write Pending state; the entry retires
    /// when its event lands (or is voided at the drain's
    /// door).
    org_write_ctx: std::collections::HashMap<u64, OrgWriteCtx>,
    /// In-flight TM review writes (async P2-C): TM token →
    /// fill-in context for the approval acts and the
    /// submission withdrawal (see review.rs). Same Pending
    /// discipline as the org writes.
    review_write_ctx: std::collections::HashMap<u64, ReviewWriteCtx>,
    /// In-flight undo/redo replay chains (async P3): TM
    /// token → the replayed arm's continuation (see
    /// trash/undo.rs). The entry retires when its event
    /// lands (or is voided at the drain's door).
    undo_ctx: std::collections::HashMap<u64, UndoChainCtx>,
    /// In-flight materialization pipelines (async P3): TM
    /// token → the waiting entrances' continuations (see
    /// org_copy.rs). Several entrances can ride one flight
    /// (attach-or-submit); the entry retires at landing.
    mat_ctx: std::collections::HashMap<u64, MatCtx>,
    /// Attach-or-submit bookkeeping for materialization
    /// (async P3): showroom item id → the in-flight TM token
    /// whose `mat_ctx` entry collects the continuations.
    mat_in_flight: std::collections::HashMap<String, u64>,
    /// In-flight byte-production pipelines (async P3): TM
    /// token → the export/share landing context (see
    /// produce.rs). Same retire-at-landing discipline.
    produce_ctx: std::collections::HashMap<u64, ProduceCtx>,
    /// In-flight dialog pipelines (async P3): TM token →
    /// the share-resolve / push-open / server-probe landing
    /// context (see prototype_dialogs.rs and session.rs).
    dialog_ctx: std::collections::HashMap<u64, DialogCtx>,
    /// Async P3: view-constructor supplementary-read
    /// continuations, keyed by flight token (showroom.rs).
    ctor_ctx: std::collections::HashMap<u64, CtorCtx>,
    /// Async P3: product-cache two-leg continuations, keyed
    /// by flight token (products_ui.rs).
    pd_cache_ctx: std::collections::HashMap<u64, PdCacheCtx>,
    msg_clear_open: bool,
    msg_clear_mode: usize, // 0 = 全部, 1 = 按类型, 2 = 按天数
    msg_clear_kind: String,
    msg_clear_days: String,
    page: Page,
    /// Five-features surfaces (2026-11-23): the trash and the
    /// approval queue run on drill-down frame stacks; the home
    /// launcher holds a (root-only) stack by the same discipline;
    /// the presenter, the page editor, the template picker and the
    /// confirmations run on the overlay stack above the frames.
    trash: TrashState,
    review: ReviewState,
    nav_home: NavStack<HomeFrame>,
    home_recent_query: String,
    overlays: Vec<Overlay>,
    msg: String,
    folders: Vec<Value>,
    groups: Vec<Value>,
    units: Vec<Value>,
    indexes: Vec<Value>,
    /// Replacement generations of the two tables above:
    /// bumped by every landing that assigns `folders` /
    /// `indexes` (the refresh.rs funnels, the folder sync,
    /// the trash restore, the in-place title write-back).
    /// The index overview's partition cache keys on these:
    /// a generation move is the one signal that the display
    /// order's inputs may have changed (see OverviewState).
    folders_gen: u64,
    indexes_gen: u64,
    /// Replacement generation of the `units` table: bumped by
    /// every landing that assigns `units` (the refresh.rs
    /// funnels, the trash-delete re-read, the logout clear).
    /// Together with `folders_gen` it keys the content wall's
    /// derived-structure cache below — the pair moving is the
    /// one signal that the wall's grouping inputs may have
    /// changed (perf line P1; see content.rs WallDerived).
    units_gen: u64,
    /// The content wall's derived display structure (folder
    /// tree order, depths, per-folder unit groups, the
    /// folder-less tail), precomputed once per
    /// (folders_gen, units_gen) generation instead of being
    /// re-cloned and re-grouped on every frame. Taken out by
    /// the wall render and handed back under the same key.
    wall_cache: Option<(u64, u64, WallDerived)>,
    org: Value,
    grants: Vec<Value>,
    showroom_live: Vec<Value>,
    /// Plaza item → folder assignments (client-side mapping;
    /// see load_plaza_item_folders). An item with no entry is
    /// unassigned and appears only under the plaza 全部 node.
    plaza_item_folders: std::collections::HashMap<String, String>,
    /// Local deck （本地演示） → library-folder assignments
    /// (client-side mapping; see load_library_item_folders).
    /// A deck with no entry is unfiled and appears only under
    /// the library tree's 全部 node.
    library_item_folders: std::collections::HashMap<String, String>,
    showroom_pending: Vec<Value>,
    /// This local library's OWN showroom rows (bundled-server era
    /// rows in the library's showroom table), surfaced in the
    /// showroom 我的 zone as 本地演示. Fed by refresh_local only —
    /// never mixed into showroom_live, which stays the
    /// organization wall's single data face.
    local_showroom: Vec<Value>,
    /// Inbox share → inbox-folder assignments (client-side
    /// mapping; see load_inbox_item_folders). A share with no
    /// entry is unfiled and appears only under the inbox
    /// tree's 全部 node.
    inbox_item_folders: std::collections::HashMap<String, String>,
    /// The merged 全部 showroom wall's (#10) manual seat
    /// order: selection ids in the user's drag-arranged
    /// order, persisted in client-settings.json under
    /// `all_wall_seats` (see load_all_wall_seats). Entries
    /// the list does not name keep the merged wall's
    /// newest-first order behind the seated ones — a fresh
    /// arrival seats last, the content wall's fresh-unit
    /// rule one wall over. A seat is view state of this
    /// client only: no deck record, local or server, is
    /// ever written for it.
    all_wall_seats: Vec<String>,
    /// P3 submission chain (design §6.3): pending real-byte
    /// submissions feeding the super approval queue, and the
    /// signed-in user's own submissions for 「我的提交」.
    submissions_pending: Vec<Value>,
    my_submissions: Vec<Value>,
    /// Inline reject-reason draft on a submission card in the
    /// approval queue: (submission id, reason text).
    sub_reject: Option<(String, String)>,
    showroom: ShowroomState,
    products: ProductsState,
    /// A deck view-page switch the deck bar requested while a
    /// view frame (#212 / #216) was still closing: the bar sets
    /// that frame's closed flag and parks the target page
    /// here; showroom_body opens it once the deck frame is
    /// back on top (the closing frame folds its state back
    /// first). Carries the deck's item id so a stale request
    /// dies with its deck.
    deck_page_pending: Option<(String, DeckView)>,
    /// A deck switch parked by a rename that landed on a
    /// materialized local copy (org-copy line): the copy's
    /// row (list_local_showroom shape); showroom_body swaps
    /// the deck frame on top for the copy's frame once the
    /// frame is back on the stack, so the user keeps working
    /// on the deck that carries their change.
    deck_switch_pending: Option<Value>,
    /// Server showroom items deleted through the local-copy
    /// path (org-copy line; see load_org_shadowed): the wall
    /// lists filter these out, so a refresh never resurrects
    /// a deck whose local copy sits in the trash.
    org_shadowed: std::collections::HashSet<String>,
    /// Materialized local copies of server decks (org-copy
    /// line; see load_org_copies): server item id → the
    /// copy's record (copy id + server→local version map).
    org_copies: std::collections::HashMap<String, Value>,
    my_assemblies: Vec<Value>,
    inbox: Vec<Value>,
    group_spaces: Vec<Value>,
    /// Cache for the 全部 zone merge (see
    /// `all_zone_entries_cached`): the fingerprint of the
    /// four source lists the cached merge was computed
    /// from, and the merge itself. While the sources
    /// stand, the sidebar counts, the wall list and the
    /// selection order share this one result instead of
    /// re-merging every frame; any source refresh or
    /// edit changes the fingerprint and the next read
    /// recomputes.
    all_zone_cache: std::cell::RefCell<Option<(u64, std::rc::Rc<Vec<Value>>)>>,
    my_teams: Vec<Value>,
    library_refs: Vec<Value>,
    my_id: String,
    new_team_name: String,
    team_create_open: bool,
    team_member_pick: String,
    cache_entries: Vec<Value>,
    cache_auto: bool,
    my_contacts: Vec<String>,
    /// PPT clipboard sidecar meta (see `load_clip_meta`); None while
    /// the clipboard is empty. The fragment bytes stay on disk.
    ppt_clip: Option<Value>,
    /// System clipboard generation sampled the moment the
    /// standing fragment was stored (clip_store), read back
    /// by the unified paste arbitration (clipboard.rs,
    /// 2026-12-02) as a DISPATCH tripwire only: it routes a
    /// paste gesture between the internal and external
    /// channels by "whose copy is latest". It is NOT the
    /// retired validity stamp — the fragment's validity
    /// never depends on it (clip_take never reads it), an
    /// external copy cannot void the fragment, and a
    /// mismatch merely sends the gesture to the format
    /// inspection. Session state only: None after a restart
    /// (a persisted fragment then arbitrates by formats
    /// alone) and after clip_clear.
    clip_arb_seq: Option<u32>,
    /// The paste buttons' external co-light cache
    /// (deck_bar.rs): (sample instant, host-slides verdict)
    /// of the last user32 format probe. Throttled to one
    /// probe per second so the render path never leans on
    /// the clipboard lock; only consulted while no in-app
    /// fragment stands (a standing fragment lights the
    /// buttons on its own).
    clip_probe_cache: Option<(std::time::Instant, bool)>,
    /// Deferred cut (phase 2, clipboard.rs): the standing
    /// pending-cut registration, if any. Session state
    /// only — the fragment it describes is the clipboard's
    /// own, and any fresh store retires the record.
    pending_cut: Option<crate::clipboard::PendingCut>,
    /// Monotone generation source for pending-cut tokens.
    pending_cut_seq: u64,
    /// Copy provenance for the standing in-app fragment
    /// (clipboard.rs): the copy language split's authority.
    /// Session state only — every clipboard store retires
    /// it, exactly like the pending cut above.
    clip_copy_source: Option<crate::clipboard::ClipCopySource>,
    // Bridge capture off the UI thread (paste hardening
    // 2026-12-02, clipboard.rs): a capture runs on a worker
    // thread because a host COM call can block indefinitely,
    // and a blocked UI thread cannot even draw the toast that
    // would explain the freeze. `clip_cap_rx` is the running
    // worker's channel (None = no capture in flight),
    // `clip_cap_started` its start instant (the poll enforces
    // the timeout), `clip_cap_resume` the gesture the landed
    // capture replays, `clip_cap_outcome` a landed outcome
    // waiting for the replayed gesture's take to consume, and
    // `clip_cap_armed` the scratch resume the external
    // entry sets immediately before its take chain
    // (clip_take_external takes it at entry, so a stale arm
    // never outlives one gesture). The sequence counter's
    // old in-app baseline field is gone with the
    // dual-channel separation (2026-12-02): the counter
    // now lives only inside the external channel
    // (clip_cap_sequence / clip_cap_end_sequence below).
    clip_cap_rx: Option<
        std::sync::mpsc::Receiver<(
            Result<qimu_bridge::CaptureOutcome, String>,
            Option<u32>,
        )>,
    >,
    clip_cap_started: Option<std::time::Instant>,
    clip_cap_resume: Option<crate::clipboard::ClipResume>,
    clip_cap_outcome: Option<Result<qimu_bridge::CaptureOutcome, String>>,
    clip_cap_armed: Option<crate::clipboard::ClipResume>,
    /// Clipboard generation observed when the current COM capture started.
    clip_cap_sequence: Option<u32>,
    /// Clipboard generation sampled by the capture worker the moment
    /// the bridge returned (seqfix 2026-12-02), stashed next to the
    /// landed outcome it belongs to. clip_take's mid-capture guard
    /// compares against THIS generation, not the start one: the
    /// capture itself makes the host re-publish the clipboard, so
    /// the counter always advances during a healthy capture and the
    /// start comparison discarded every capture on a real machine.
    clip_cap_end_sequence: Option<u32>,
    // PowerPoint open flight (bridge anti-freeze
    // 2026-12-03, ext_open.rs): the bridge's COM open runs
    // on a worker thread for exactly the capture hazard
    // above — a host call that can block indefinitely must
    // never sit on the UI thread. `ext_open_rx` is the
    // running worker's channel (None = no open in flight),
    // `ext_open_started` its start instant (the poll
    // enforces the timeout), `ext_open_ctx` the (title,
    // mode) the landed outcome speaks with.
    ext_open_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    ext_open_started: Option<std::time::Instant>,
    ext_open_ctx: Option<(String, DcMode)>,
    cache_policy: Value,
    // 企业订阅信号缓存：GET /v1/enterprise/status 的生效布尔，默认全关。
    enterprise_status: Value,
    // 本地迁移中继（二期）：worker 经 mig_rx 回报，接收决定与
    // 取消经 mig_cmd_tx 下达；面板状态在 SettingsState。
    mig_rx: Option<std::sync::mpsc::Receiver<MigEvent>>,
    mig_cmd_tx: Option<std::sync::mpsc::Sender<MigCmd>>,
    // 局域网分享（2026-11-30）：后台发现/监听服务 + 保存
    // 结果通道 + 待保存（局域网）列表；开关存量
    // client-settings 的 lan_share（默认开）。
    lan_service: lan_share::LanService,
    lan_tx: std::sync::mpsc::Sender<lan_share::LanEvent>,
    lan_rx: std::sync::mpsc::Receiver<lan_share::LanEvent>,
    lan_share_on: bool,
    lan_pending: Vec<Value>,
    lan_saving: std::collections::HashSet<String>,
    lan_import: Option<(u64, String)>,
    index_covers: std::collections::HashMap<(String, String), IndexCover>,
    index_tags: std::collections::HashMap<String, String>,
    index_search_tags: BTreeMap<String, Vec<String>>,
    content: ContentState,
    rendering_unit: Option<String>,
    pending_unit_reload: Option<String>,
    index: IndexState,
    settings: SettingsState,
    /// 媒体压缩页（#107）的全部状态（media_ui.rs）。
    media: MediaState,
    frames: u64,
    screenshot_path: Option<String>,
    screenshot_done: bool,
    thumbs: ThumbCache,
    stage_slides: StageSlides,
    icon_tex: std::collections::HashMap<&'static str, egui::TextureHandle>,
    thumb_tx: std::sync::mpsc::Sender<(String, Option<(u32, u32, Vec<u8>)>)>,
    thumb_rx: std::sync::mpsc::Receiver<(String, Option<(u32, u32, Vec<u8>)>)>,
    stage_tx: std::sync::mpsc::Sender<(String, Option<(u32, u32, Vec<u8>)>)>,
    stage_rx: std::sync::mpsc::Receiver<(String, Option<(u32, u32, Vec<u8>)>)>,
    att_cache: std::collections::HashMap<String, Vec<Value>>,
    pdf_view: Option<PdfView>,
    pdf_tx: std::sync::mpsc::Sender<(
        String,
        u64,
        usize,
        Option<std::sync::Arc<Vec<u8>>>,
        Result<PdfImg, String>,
    )>,
    pdf_rx: std::sync::mpsc::Receiver<(
        String,
        u64,
        usize,
        Option<std::sync::Arc<Vec<u8>>>,
        Result<PdfImg, String>,
    )>,
    /// Update check (craft-update protocol layer, prompt only):
    /// the note shown when a channel offers a newer release, plus
    /// the worker channel — payload is (was_manual, channel_used,
    /// result); the channel follows the login-state split (user
    /// ruling 2026-11-30, see update_channel).
    upd_note: Option<String>,
    upd_tx: std::sync::mpsc::Sender<(bool, UpdateChannel, Result<Option<String>, String>)>,
    upd_rx: std::sync::mpsc::Receiver<(bool, UpdateChannel, Result<Option<String>, String>)>,
    /// Statistics handshake driver throttle (stats line C): the
    /// last time the frame loop evaluated the direct-hello
    /// schedule; the schedule itself (last ok / try / failure
    /// streak) lives in client-settings.json, never in memory.
    stats_drive_last: Option<std::time::Instant>,
    /// AI translation: worker channel plus, while a job is in flight,
    /// (unit id, runs done, runs total) for the progress readout next
    /// to the translate button.
    translate_tx: std::sync::mpsc::Sender<TranslateEvent>,
    translate_rx: std::sync::mpsc::Receiver<TranslateEvent>,
    translating: Option<(String, usize, usize)>,
    /// Generation of the current translation context (audit H1):
    /// bumped by every account-context reset, captured by the
    /// worker at spawn; events from an older generation belong to
    /// the previous account and are dropped, never applied.
    translate_gen: u64,
    /// PPT import: worker channel plus, while an import runs on
    /// its worker thread, the deck name for the in-progress
    /// readout. The import itself (base64, parse, split, verify,
    /// assemble, store) never runs on the UI thread.
    import_tx: std::sync::mpsc::Sender<ImportEvent>,
    import_rx: std::sync::mpsc::Receiver<ImportEvent>,
    importing: Option<String>,
    /// 106 async open (2026-12-02): the in-flight editor-open
    /// job (full_editor.rs) whose deck bytes load on a worker
    /// thread; the «正在打开» face in overlay_stack_ui stands
    /// while this is Some, and poll_editor_open collects it.
    editor_opening: Option<EditorOpening>,
    /// A running wall batch export (deck_bar): set up by
    /// one directory pick, then drained one file per frame
    /// by the deck bar's pump until the queue empties.
    export_batch: Option<ExportBatch>,
    /// Page edit lock rows cache (phase 2): the #31
    /// version cards' 「编辑中」 badge reads the live rows
    /// through here; content_history refreshes it on a
    /// short cadence, never per frame.
    edit_lock_cache: Option<(std::time::Instant, Vec<Value>)>,
    /// Whole-file paste queue (paste plan §4.1): CF_HDROP
    /// files beyond the one the import pipeline is currently
    /// running, each with the folder context of its paste,
    /// drained one at a time by `paste_import_drain` whenever
    /// the pipeline is idle.
    paste_import_queue: Vec<(std::path::PathBuf, Option<String>, bool)>,
    /// Drag-and-drop import (user ruling 2026-12-02): decks
    /// queued behind the running import, each with both
    /// scopes' landings resolved at drop time; drained one at
    /// a time by `drop_import_drain`. `os_drop_claimed` is the
    /// per-frame mark the sidebar's folder tree sets when it
    /// takes an OS drop on a folder row, so the wall catch
    /// after the workspace draws does not file the same drop
    /// twice; `os_drop_hint` is the tree's hover label for the
    /// pointer hint (the row's folder name), reset every frame
    /// before the workspace draws.
    drop_import_queue: Vec<drop_import::DropImportJob>,
    os_drop_claimed: bool,
    os_drop_hint: Option<String>,
    /// Lazy import (2026-11-25): decks still splitting, by
    /// pending id; wrapper unit id -> (pending id, page index)
    /// for every page not yet split (the map IS the "unusable"
    /// set: cards in it render but cannot open, select or
    /// insert, and clicking one boosts its split); the split
    /// worker's command channel (None until the first pending
    /// deck appears); the turbo flag shared with the worker;
    /// the unsplit unit ids the wall rendered last frame
    /// (viewport priority feed) and the set last sent.
    lazy_pendings: std::collections::HashMap<String, LazyPendingUi>,
    lazy_unit_page: std::collections::HashMap<String, (String, usize)>,
    lazy_cmd_tx: Option<std::sync::mpsc::Sender<LazyCmd>>,
    lazy_turbo: std::sync::Arc<std::sync::atomic::AtomicBool>,
    lazy_visible_boost: std::collections::HashSet<String>,
    lazy_visible_sent: std::collections::HashSet<String>,
    /// Frame-wake context the lazy threads clone: every lazy
    /// background event is paired with a repaint request on it.
    /// (Kept apart from `egui_ctx` below — the freeze line's
    /// per-frame handle — so each pipeline wakes through its
    /// own field.)
    lazy_wake_ctx: Option<egui::Context>,
    /// egui context handle, refreshed every frame in `ui`, so a
    /// worker thread can wake the frame loop when it posts an
    /// event: the reactive loop otherwise sleeps until the next
    /// input event arrives, and events queued meanwhile (an
    /// import's `Opened`, then its `Done`) drain in one late
    /// batch — the window looks frozen and every page appears
    /// at once.
    egui_ctx: Option<egui::Context>,
    /// An import `Opened` beat whose wall refresh is still
    /// waiting for the local store's lock (the grouping stage
    /// holds it): retried on the following frames instead of
    /// blocking the frame that collected the beat.
    open_refresh_pending: bool,
    /// Phase-1 dirty set (design §2.1): slices marked dirty by
    /// mutation points through `changed()`, consumed once per
    /// frame by `apply_dirty` between the channel drains and
    /// drawing. Cleared by `clear_account_state` alongside the
    /// generation bumps, so a previous context's marks can never
    /// be consumed against a new context's data face.
    dirty: DirtySet,
    /// When `apply_dirty` last actually re-read a local slice —
    /// the lazy-split throttle (design §3.1 point 1) spaces
    /// grouped-beat re-reads from here.
    last_local_reread: Option<std::time::Instant>,
    /// Cross-process visibility (multi-open line 3): the
    /// library-file stamp this process has already taken in —
    /// the baseline `poll_external_changes` (refresh.rs)
    /// compares the library files against. None until the
    /// first poll sample; also adopted by the consistent-
    /// snapshot drain (see apply_dirty_inner).
    ext_stamp: Option<LibStamp>,
    /// When the next external-change poll sample is due; the
    /// frame loop samples at most once per EXT_POLL_INTERVAL.
    ext_poll_due: Option<std::time::Instant>,
    /// Generation of the current import context (audit N4): same
    /// discipline as `translate_gen` for the REST-fallback import
    /// worker, which captures the connection at spawn.
    import_gen: u64,
    /// Wrapper unit ids of the in-flight staged import, between
    /// its Opened beat and its Done (audit N1): grouping is about
    /// to absorb those units, so opening / editing / trashing
    /// them is refused until the import settles.
    import_open_units: Vec<String>,
    /// PDF preview request generation (audit M3): bumped by every
    /// open / page flip; render results carrying an older
    /// generation are stale and dropped.
    pdf_seq: u64,
    /// Forced password change (G2 contract): the login surface
    /// reported `must_change_password` for the active account, so
    /// a non-dismissable change dialog gates the main UI until
    /// the change succeeds. The draft fields live and die here.
    must_change_pw: bool,
    pw_change_old: String,
    pw_change_new: String,
    pw_change_new2: String,
    pw_change_error: String,
    /// Toast re-stamp nonce (audit L4): bumped by `say`, so a
    /// repeated action whose outcome wording is identical to the
    /// previous message still re-shows the toast and re-records
    /// in the message center.
    toast_nonce: u64,
    toast_seen_nonce: u64,
    /// Last /v1/ai/status payload (provider / configured / model) —
    /// drives the "stub placeholder" hint by the translate button.
    ai_status: Option<Value>,
    /// (code, label) target-language options from the server's
    /// languages setting; codes are what renditions store.
    lang_options: Vec<(String, String)>,
    /// DeckCraft handoff (present migration): the managed DeckCraft
    /// desktop instance, its watcher channel and generation counter,
    /// and the auto-quit preference (persisted in present.json).
    dc: Option<DcSession>,
    dc_tx: std::sync::mpsc::Sender<DcEvent>,
    dc_rx: std::sync::mpsc::Receiver<DcEvent>,
    dc_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    dc_auto_quit: bool,
    /// Presenter-flag value a finished jump still owes DeckCraft
    /// (B3): set when restoring `presenter_before` could not be
    /// delivered because the control channel was already dead;
    /// the next successful dc_jump connection pays it before it
    /// reads or sets the flag, so a dead channel delays the
    /// restore instead of leaking the flag into the user's own
    /// DeckCraft use.
    dc_presenter_pending_restore: Option<bool>,
    /// 设置 → 演示偏好「放映打开方式」: which engine the unified
    /// view opener routes to (ruling 2026-11-25).
    present_engine: PresentEngine,
    /// Bottom-bar external-open group （用 PowerPoint / WPS /
    /// DeckCraft 打开, ruling 2026-11-30): the startup probe
    /// of the three applications, cached for the session —
    /// the deck bar reads it every frame, never re-probes.
    ext_apps: ExtAppPresence,
    /// Session undo stack (Ctrl+Z): newest entry last. Bounded
    /// by `undo_limit`; pushing past the limit drops the oldest
    /// entries. Session-only — never persisted (see UndoAction).
    undo_stack: Vec<UndoEntry>,
    /// Session redo stack (Ctrl+Y): newest entry last, bounded
    /// by the same `undo_limit`. Filled only by `do_undo`'s
    /// symmetric captures; cleared whenever a new undoable
    /// operation records (and on account reset, with the undo
    /// stack). Session-only — never persisted (see RedoAction).
    redo_stack: Vec<RedoEntry>,
    /// The stack's depth limit (设置 → 演示偏好「撤回步数」,
    /// client-settings.json `undo_limit`, default 30; 0 = off).
    undo_limit: i64,
    /// Recording suspension counter: composite operations
    /// (ungroup, cut) that internally trash through the shared
    /// trash_add funnel raise this while they run, so the funnel
    /// does not record their sub-steps — the composite records
    /// one entry of its own.
    undo_suspend: u32,
    /// Pre-image of an in-flight folder delete, captured when
    /// the user picks a mode in the delete dialog (before the
    /// worker thread runs): (folder id, folder name, snapshot).
    /// The per-frame drain turns it into a stack entry when the
    /// delete reports success and drops it on failure.
    folder_del_undo: Option<(String, String, FolderDeleteSnapshot)>,
    /// The direct show road's resident model store
    /// (direct_show.rs): page models by content fingerprint
    /// (L1) and whole decks by content key (L2), held for
    /// the process's life so a repeat show re-adopts the
    /// same model — the same slide and media-byte Arcs —
    /// instead of re-importing. The hosted guest itself
    /// stays fresh per show (hosted_show rule 1); only the
    /// model is resident.
    show_models: direct_show::ShowModelStore,
    /// The native window handle captured at startup (eframe's
    /// CreationContext), kept for the presenter dual-screen
    /// arrangement: enumerating the connected monitors to
    /// place the guest's presenter window is a winit
    /// operation — egui's viewport info names only the
    /// current monitor.
    winit_window: Option<std::sync::Arc<winit::window::Window>>,
    /// The five views' App-level slots (view-slots
    /// definition, user ruling 2026-12-01: one instance per
    /// view kind site-wide; opening a new one closes the
    /// old; slots survive page switches and render in their
    /// home scope). Phase 1: the thumbnails slot is live —
    /// the native sequence thumbnails (#211 convergence,
    /// user ruling 2026-11-30: an index's / multi-select
    /// sequence's / wall block's flattened pages as a native
    /// wall over its home page, where the hosted DeckCraft
    /// sorter used to open instead), the old seq_thumbs
    /// field collected into the slot. Phase 3: the show
    /// slot is live — the in-process hosted show session
    /// (the old App::hosted field collected into it; while
    /// it runs, the eframe App forwards logic / raw_input /
    /// ui to the guest and qimu's own UI is not drawn). Phase
    /// 4: the normal (#216) and unit slots are live too - the
    /// old SrFrame::Normal frame and the embedded_normal
    /// field are retired into them (see view_slots.rs).
    view_slots: view_slots::ViewSlots,
    index_maintenance_return: Option<IndexMaintenanceReturn>,
    /// Toast state (the framework has no status bar): the message
    /// currently floating and when it appeared, in egui time.
    workspace_controls: WorkspaceControls,
    toast_msg: String,
    toast_since: f64,
    /// Login popup visibility (login is a closable dialog over the
    /// main window, never an entry gate — see login_window).
    login_open: bool,
    /// About dialog visibility.
    about_open: bool,
    /// The in-process local library (local-first P0–P4), opened in
    /// App::new before any connection restore. None only when
    /// opening failed — the reason is kept in `local_open_error`
    /// and shown on the settings page.
    local: Option<std::sync::Arc<local_store::LocalStore>>,
    /// Why the local library failed to open, if it did — shown in
    /// the settings page's local-library block (a lock-held failure
    /// used to surface only as "see the console log"). None when
    /// the library opened fine.
    local_open_error: Option<String>,
    share_dialog: Option<ShareDialogState>,
    create_index_dialog: Option<CreateIndexDialog>,
    /// The version-dive's target block (the Insert /
    /// CreateIndex wall picks): Some while the block's #31
    /// stands open for its version choice — the pick bar
    /// renders the dive's confirm bar there. Set only by
    /// the dive itself, after its own opening of the detail
    /// returns; cleared on every settle and by any fresh
    /// unit opening that is not the dive's.
    pick_version_for: Option<String>,
    /// The wall pick's state snapshot taken just before a
    /// card click feeds the selection (Insert / CreateIndex
    /// picks): if the click turns out to be the first half
    /// of a double-click, the version-dive restores it, so
    /// diving never converges the set the user had built.
    /// (unit id, click time, pick state).
    pick_click_snap: Option<(String, f64, PickState)>,
    pull_dialog: Option<PullDialogState>,
    push_dialog: Option<PushDialogState>,
    share_code_dialog: Option<ShareCodeState>,
    share_sent_dialog: Option<ShareSentState>,
}

fn icon_png(b64: &str) -> &'static [u8] {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .expect("embedded icon base64 must decode");
    Box::leak(bytes.into_boxed_slice())
}

/// The brand logo (blue Q ribbon; user-supplied 2026-11-24,
/// full-res master archived as assets/logo.png), stored as
/// base64 text (assets/logo.png.b64). Drives the shell / login /
/// about image, the runtime window icon (app_icon) and — via
/// build.rs — the executable's embedded icon.
static LOGO_PNG: std::sync::LazyLock<&'static [u8]> =
    std::sync::LazyLock::new(|| icon_png(include_str!("../assets/logo.png.b64")));

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        log_gl_identity(cc);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        install_system_fonts(&cc.egui_ctx);
        init_i18n();
        apply_modern_style(&cc.egui_ctx);
        migrate_cache_dir_once();
        // Local-first: open the in-process local library before
        // any connection is restored — its availability must not
        // depend on the connection state machine. The library is
        // the client's own foundation (P4), opened unconditionally;
        // a failure leaves `local` None with the reason kept for
        // the settings page, and organization connections still
        // work.
        // A staged migration landing (enterprise phase 2, design
        // §6) swaps the database in first, at the one moment no
        // store handle exists; if the migrated database then
        // fails to open, the swap rolls back rather than leaving
        // the user library-less.
        let (mig_applied, mut mig_swap_notice) = mig_apply_staged_swap();
        let (local, local_open_error) = local_store::LocalStore::open_library();
        let (local, local_open_error) = if mig_applied && local.is_none() {
            mig_rollback_swap();
            mig_swap_notice = Some(
                "迁入的本地库打开失败，已回滚到迁移前的本地库，数据未受影响（失败的库保留为 qimu.db.migration-failed 供排查）。"
                    .to_string(),
            );
            local_store::LocalStore::open_library()
        } else {
            (local, local_open_error)
        };
        let local = local.map(std::sync::Arc::new);
        let (thumb_tx, thumb_rx) = std::sync::mpsc::channel();
        let (stage_tx, stage_rx) = std::sync::mpsc::channel();
        let (pdf_tx, pdf_rx) = std::sync::mpsc::channel();
        let (upd_tx, upd_rx) = std::sync::mpsc::channel();
        let (translate_tx, translate_rx) = std::sync::mpsc::channel();
        let (import_tx, import_rx) = std::sync::mpsc::channel();
        let (dc_tx, dc_rx) = std::sync::mpsc::channel();
        let (folder_del_tx, folder_del_rx) = std::sync::mpsc::channel();
        let (trash_org_tx, trash_org_rx) = std::sync::mpsc::channel();
        let (lan_tx, lan_rx) = std::sync::mpsc::channel();
        let lan_share_on = lan_share::load_lan_share_on();
        let lan_service = lan_share::LanService::new(lan_share_on);
        let lan_pending = lan_share::load_lan_pending();
        let mut app = App {
            server: env_login_seed().0,
            current_server_name: String::new(),
            username: env_login_seed().1,
            password: env_login_seed().2,
            token: None,
            user: None,
            conns: vec![],
            active: None,
            org_unreachable: std::cell::Cell::new(false),
            org_cooldown_until: std::cell::Cell::new(None),
            org_cooldown_strikes: std::cell::Cell::new(0),
            org_probe_rx: None,
            remote: RemoteHub::new(cc.egui_ctx.clone()),
            session_gen: 0,
            add_url: String::new(),
            add_name: String::new(),
            add_user: String::new(),
            add_pass: String::new(),
            discovered: vec![],
            disc_rx: None,
            disc_scanning: false,
            cache_dir_input: cache_dir().to_string_lossy().into_owned(),
            data_dir_input: local_store::library_dir().to_string_lossy().into_owned(),
            data_root_input: custom_data_root()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            pick: None,
            deep_source: None,
            folder_edit: None,
            folder_edit_focus: false,
            deck_title_edit: None,
            deck_title_edit_focus: false,
            folder_delete_confirm: None,
            import_dup_prompt: None,
            page_merge: None,
            suspected_prompt: None,
            folder_deleting: None,
            folder_del_tx,
            folder_del_rx,
            folder_del_gen: 0,
            trash_org_tx,
            trash_org_rx,
            trash_org_gen: 0,
            trash_org_inflight: None,
            folder_press: None,
            folder_collapsed: load_folder_collapsed(),
            sidebar_width: load_sidebar_width(),
            light_rail_collapsed: load_light_rail_collapsed(),
            light_note_h: load_light_note_h(),
            light_note_closed: load_light_note_closed(),
            card_press: None,
            bind_drawer: None,
            cross_cache: std::collections::HashMap::new(),
            folder_sync_open: false,
            folder_sync_list: vec![],
            folder_sync_checked: std::collections::HashSet::new(),
            folder_sync_decks: vec![],
            folder_sync_decks_checked: std::collections::HashSet::new(),
            folder_sync_decks_err: None,
            messages: vec![],
            msg_filter: None,
            msg_pull_since: 0,
            msg_pull_state: CallState::Idle,
            sweep_flights: SweepFlights::default(),
            content_write_ctx: std::collections::HashMap::new(),
            index_submit_ctx: std::collections::HashMap::new(),
            org_write_ctx: std::collections::HashMap::new(),
            review_write_ctx: std::collections::HashMap::new(),
            undo_ctx: std::collections::HashMap::new(),
            mat_ctx: std::collections::HashMap::new(),
            mat_in_flight: std::collections::HashMap::new(),
            produce_ctx: std::collections::HashMap::new(),
            dialog_ctx: std::collections::HashMap::new(),
            ctor_ctx: std::collections::HashMap::new(),
            pd_cache_ctx: std::collections::HashMap::new(),
            msg_clear_open: false,
            msg_clear_mode: 0,
            msg_clear_kind: "system".to_string(),
            msg_clear_days: "7".to_string(),
            page: match std::env::var("QIMU_PAGE").as_deref() {
                Ok("showroom") => Page::Showroom,
                Ok("content") => Page::Content,
                Ok("index") => Page::Index,
                Ok("trash") => Page::Trash,
                Ok("settings") => Page::Settings,
                // Default entry is the home page (user ruling
                // 2026-11-24); QIMU_PAGE remains a test hook only.
                _ => Page::Home,
            },
            trash: TrashState::new(),
            review: ReviewState::new(),
            nav_home: NavStack::new(HomeFrame::Root),
            home_recent_query: String::new(),
            overlays: vec![],
            msg: String::new(),
            folders: vec![],
            groups: vec![],
            units: vec![],
            indexes: vec![],
            folders_gen: 0,
            indexes_gen: 0,
            units_gen: 0,
            wall_cache: None,
            org: json!({}),
            grants: vec![],
            showroom_live: vec![],
            local_showroom: vec![],
            showroom_pending: vec![],
            submissions_pending: vec![],
            my_submissions: vec![],
            sub_reject: None,
            showroom: ShowroomState::default(),
            products: ProductsState::default(),
            deck_page_pending: None,
            deck_switch_pending: None,
            org_shadowed: load_org_shadowed(),
            org_copies: load_org_copies(),
            my_assemblies: vec![],
            inbox: vec![],
            group_spaces: vec![],
            all_zone_cache: std::cell::RefCell::new(None),
            my_teams: vec![],
            library_refs: vec![],
            my_id: String::new(),
            new_team_name: String::new(),
            team_create_open: false,
            team_member_pick: String::new(),
            cache_entries: load_cache_index(),
            cache_auto: load_cache_auto(),
            my_contacts: load_my_contacts(),
            ppt_clip: load_clip_meta(),
            clip_arb_seq: None,
            clip_probe_cache: None,
            pending_cut: None,
            pending_cut_seq: 0,
            clip_copy_source: None,
            clip_cap_rx: None,
            clip_cap_started: None,
            clip_cap_resume: None,
            clip_cap_outcome: None,
            clip_cap_armed: None,
            clip_cap_sequence: None,
            clip_cap_end_sequence: None,
            ext_open_rx: None,
            ext_open_started: None,
            ext_open_ctx: None,
            cache_policy: json!({ "allowed": true, "mode": "allow", "max_mb": 500 }),
            enterprise_status: json!({ "subscribed": false, "features": {} }),
            index_covers: std::collections::HashMap::new(),
            index_tags: std::collections::HashMap::new(),
            index_search_tags: BTreeMap::new(),
            content: ContentState::default(),
            rendering_unit: None,
            pending_unit_reload: None,
            index: IndexState::default(),
            settings: SettingsState {
                grant_subject_type: "dept".into(),
                grant_capability: "view".into(),
                sub_ttl_days:
                    qimu_core::store::Store::SUBMISSION_TTL_DEFAULT_DAYS,
                pub_self_maint: true,
                pub_default_mode: "review".into(),
                pub_minor_mode: "follow".into(),
                user_role_pick: "member".into(),
                stats_center_input: stats_center_override(),
                ..Default::default()
            },
            media: MediaState::new(),
            frames: 0,
            screenshot_path: std::env::var("QIMU_SCREENSHOT").ok(),
            screenshot_done: false,
            thumbs: ThumbCache::new(),
            stage_slides: StageSlides::new(),
            icon_tex: std::collections::HashMap::new(),
            thumb_tx,
            thumb_rx,
            stage_tx,
            stage_rx,
            att_cache: std::collections::HashMap::new(),
            pdf_view: None,
            pdf_tx,
            pdf_rx,
            upd_note: None,
            upd_tx,
            upd_rx,
            stats_drive_last: None,
            translate_tx,
            translate_rx,
            translating: None,
            translate_gen: 0,
            import_tx,
            import_rx,
            importing: None,
            editor_opening: None,
            export_batch: None,
            edit_lock_cache: None,
            paste_import_queue: Vec::new(),
            drop_import_queue: Vec::new(),
            os_drop_claimed: false,
            os_drop_hint: None,
            lazy_pendings: std::collections::HashMap::new(),
            lazy_unit_page: std::collections::HashMap::new(),
            lazy_cmd_tx: None,
            lazy_turbo: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            lazy_visible_boost: std::collections::HashSet::new(),
            lazy_visible_sent: std::collections::HashSet::new(),
            lazy_wake_ctx: Some(cc.egui_ctx.clone()),
            egui_ctx: None,
            open_refresh_pending: false,
            dirty: DirtySet::default(),
            last_local_reread: None,
            ext_stamp: None,
            ext_poll_due: None,
            import_gen: 0,
            import_open_units: vec![],
            pdf_seq: 0,
            must_change_pw: false,
            pw_change_old: String::new(),
            pw_change_new: String::new(),
            pw_change_new2: String::new(),
            pw_change_error: String::new(),
            toast_nonce: 0,
            toast_seen_nonce: 0,
            ai_status: None,
            lang_options: Vec::new(),
            workspace_controls: WorkspaceControls::default(),
            toast_msg: String::new(),
            toast_since: 0.0,
            dc: None,
            dc_tx,
            dc_rx,
            mig_rx: None,
            mig_cmd_tx: None,
            lan_service,
            lan_tx,
            lan_rx,
            lan_share_on,
            lan_pending,
            lan_saving: std::collections::HashSet::new(),
            lan_import: None,
            dc_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            dc_auto_quit: load_dc_auto_quit(),
            dc_presenter_pending_restore: None,
            present_engine: load_present_engine(),
            ext_apps: detect_ext_apps(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            undo_limit: load_undo_limit(),
            undo_suspend: 0,
            folder_del_undo: None,
            plaza_item_folders: load_plaza_item_folders(),
            library_item_folders: load_library_item_folders(),
            show_models: direct_show::ShowModelStore::new(),
            inbox_item_folders: load_inbox_item_folders(),
            all_wall_seats: load_all_wall_seats(),
            winit_window: cc.winit_window().cloned(),
            view_slots: view_slots::ViewSlots::new(),
            index_maintenance_return: None,
            login_open: false,
            about_open: false,
            local,
            local_open_error,
            share_dialog: None,
            create_index_dialog: None,
            pick_version_for: None,
            pick_click_snap: None,
            pull_dialog: None,
            push_dialog: None,
            share_code_dialog: None,
            share_sent_dialog: None,
        };
        // Library discovery (2026-11-25): when this launch relocated
        // an old library into the standard directory and the new
        // library opened, apply the stored disposition policy to
        // the source. The new library being open IS the
        // re-confirmation the policy requires before any deletion;
        // when the open failed, nothing is deleted and nothing is
        // asked. On the relocation-failure fallback there is no
        // `migrated_from` at all — the source is the live library.
        if app.local.is_some() {
            let resolution = local_store::library_resolution();
            if let Some(src) = &resolution.migrated_from {
                match local_store::read_bootstrap().policy() {
                    local_store::OldLibraryPolicy::Delete => {
                        match std::fs::remove_dir_all(src) {
                            Ok(()) => eprintln!(
                                "[qimu] 搬迁后的旧库已按设置（删除）移除：{}",
                                src.display()
                            ),
                            Err(e) => {
                                eprintln!(
                                    "[qimu] 搬迁后的旧库删除失败（{e}）：{}",
                                    src.display()
                                );
                                // Not stderr-only (audit P5): the
                                // old libraries usually sit under
                                // Program Files, where this delete
                                // routinely lacks permission — the
                                // user who chose "delete" must hear
                                // that it did not happen.
                                app.msg = format!(
                                    "旧库自动删除失败（{e}）：{} 仍保留在原处，可手动删除，或在设置里调整旧库处置",
                                    src.display()
                                );
                            }
                        }
                    }
                    local_store::OldLibraryPolicy::Ask => {
                        app.overlays.push(Overlay::Confirm(ConfirmState {
                            title: "旧库搬迁完成".to_string(),
                            body: format!(
                                "已把旧版本的数据目录从 {} 搬到新目录 {}，内容已核对完整，新库已启用。旧目录里的那份库还留着，不影响使用，只是多占一份空间。要现在删除旧库吗？",
                                src.display(),
                                resolution.dir.display()
                            ),
                            confirm_label: "删除旧库".to_string(),
                            danger: true,
                            action: ConfirmAction::DeleteOldLibrary(src.clone()),
                        }));
                    }
                    local_store::OldLibraryPolicy::Keep => {}
                }
            }
        }
        // Tier-B rescue offer (2026-11-30 librescue line): the
        // launch's count comparison found an old library holding
        // decisively more than the one just opened. The offer
        // was recorded as shown when the resolution produced
        // it, so dismissing this prompt is final for that
        // candidate fingerprint — it re-offers only if the
        // candidate's content changes materially.
        if app.local.is_some() {
            let resolution = local_store::library_resolution();
            if let Some(offer) = &resolution.rescue_offer {
                app.overlays.push(Overlay::Confirm(ConfirmState {
                    title: "发现内容更多的旧库".to_string(),
                    body: format!(
                        "在旧位置 {} 找到一个旧版本数据库，内容明显多于当前库（旧库：{} 模块 / {} 版本 / {} 索引；当前库：{} / {} / {}）。切换不会删除当前库：下次启动切换时，它会被完整保留到同目录下的备份文件夹。要在下次启动时切换到旧库吗？",
                        offer.candidate.display(),
                        offer.candidate_counts.units,
                        offer.candidate_counts.versions,
                        offer.candidate_counts.indexes,
                        offer.current_counts.units,
                        offer.current_counts.versions,
                        offer.current_counts.indexes,
                    ),
                    confirm_label: "下次启动时切换".to_string(),
                    danger: false,
                    action: ConfirmAction::AcceptRescue(offer.candidate.clone()),
                }));
            }
        }
        // Local library failed to open (hole 3, 2026-11-30
        // librescue line): the walls are about to be fed by
        // the server face, which must never pass silently for
        // a healthy local library — the user's imported
        // content is not in the server data, and its absence
        // has to be explained at startup, not discovered. The
        // settings page carries the same error, rendered as
        // an error (see settings_ui's local-library section).
        if let Some(e) = app.local_open_error.clone() {
            app.overlays.push(Overlay::Confirm(ConfirmState {
                title: "本地库打开失败".to_string(),
                body: format!(
                    "本地库（{}）这次没能打开：{e}。现在界面显示的是服务器数据，你本地导入的单页、PPT 和索引不在其中——它们没有丢，还在本地库里，只是这次打不开。处理办法在设置页「数据目录」一节（错误详情也在那里），或先重启软件再试。",
                    local_store::library_dir().display()
                ),
                confirm_label: "知道了".to_string(),
                danger: false,
                action: ConfirmAction::Acknowledge,
            }));
        }
        // Lazy import resume (2026-11-25): decks that were still
        // splitting when the client last closed pick up where
        // they stopped — their pending records are durable in
        // the local library, so this launch re-adopts them and
        // restarts the split worker.
        app.lazy_resume();
        // Plaza wall backfill (2026-11-25): seed the showroom
        // wall from the local cache index before any refresh
        // runs, so a cold start with no reachable server still
        // shows the decks this machine holds cached; the first
        // successful live fetch replaces the list wholesale.
        app.backfill_showroom_from_cache();
        if env_autologin_requested() && !app.password.is_empty() {
            app.do_login();
            // Screenshot helper: QIMU_OPEN=index|unit opens the first item's detail.
            match std::env::var("QIMU_OPEN").as_deref() {
                Ok("index") => {
                    if let Some(first) = app.indexes.first() {
                        let id = s(first, "id");
                        app.open_index_detail(&id);
                    }
                }
                Ok("unit") => {
                    if let Some(first) = app.units.first() {
                        if let Some(u) = first.get("unit") {
                            let id = s(u, "id");
                            app.open_unit_detail(&id);
                        }
                    }
                }
                _ => {}
            }
        } else {
            // Normal start: restore saved connections (validating
            // each token); with none saved, the client simply runs
            // on its local library — no server is started for it.
            app.restore_connections();
            if std::env::var("QIMU_DISCOVER").is_ok() {
                // Screenshot/test hook: run one LAN scan up front.
                app.discovered = discover_servers();
            }
        }
        if app.active.is_none() {
            // Standalone (no saved connection): never probe the
            // seed address just to name it (local-first gate,
            // 2026-11-30) — the display name is derived locally.
            app.current_server_name = if app.conns.is_empty() {
                conn_display_name(&app.server)
            } else {
                fetch_server_name(&app.server)
                    .unwrap_or_else(|_| conn_display_name(&app.server))
            };
        }
        // A startup relocation (a settings-registered data-dir
        // move, or a cancelled/failed one) leaves a one-shot
        // notice in the bootstrap config; surface it once here —
        // set after the connection restore so nothing overwrites
        // it before the first frame.
        if let Some(notice) = local_store::take_relocate_notice() {
            app.msg = notice;
        }
        if let Some(notice) = mig_swap_notice {
            app.msg = notice;
        }
        // Screenshot/test hooks that need a logged-in app, on either
        // start path: QIMU_OPEN=showroom:<item-id> opens the deck view;
        // QIMU_PICK=pages:<index-id>:<pos> / insert:<index-id>:<at>
        // enters the content-page pick modes.
        if app.user.is_some() {
            if let Ok(sec) = std::env::var("QIMU_SECTION") {
                if let Ok(n) = sec.parse::<usize>() {
                    app.settings.section = n;
                }
            }
            if let Ok(key) = std::env::var("QIMU_OPEN_CACHE") {
                // Test hook: open a cached deck (decrypts it into
                // cache/open/) without a click.
                app.open_cache(&key);
            }
            if std::env::var("QIMU_PASTE_TEST").is_ok() {
                // Test hook: run the add-card paste flow once (the
                // fragment comes from QIMU_PASTE_FRAGMENT).
                app.create_unit_from_paste();
            }
            if let Ok(item_id) = std::env::var("QIMU_CACHE_DECK") {
                // Test hook: run the plaza "cache locally" flow for one
                // showroom item without a click.
                if let Some(item) = app
                    .showroom_live
                    .iter()
                    .find(|x| s(x, "id") == item_id)
                    .cloned()
                {
                    let src = s(&item, "source_index_id");
                    let title = s(&item, "title");
                    // P4 sync-registered: automation test hook
                    // (env-gated), not a user path.
                    if let Ok(v) = app.call(
                        "POST",
                        &format!("/v1/indexes/{src}/export"),
                        Some(json!({ "branch": "main", "kind": "personal" })),
                    ) {
                        if let Some(data) = v.get("data_base64").and_then(|x| x.as_str()) {
                            if let Ok(bytes) = b64d(data) {
                                let pages = i(&v, "page_count");
                                app.cache_deck(&format!("sr_{item_id}"), &title, &bytes, pages);
                            }
                        }
                    }
                }
            }
            if let Ok(open) = std::env::var("QIMU_OPEN") {
                if let Some(uid) = open.strip_prefix("unit:") {
                    app.open_unit_detail(uid);
                } else if let Some(iid) = open.strip_prefix("index:") {
                    app.open_index_detail(iid);
                } else if let Some(item_id) = open.strip_prefix("showroom:") {
                    if let Some(item) = app
                        .showroom_live
                        .iter()
                        .find(|x| s(x, "id") == item_id)
                        .cloned()
                    {
                        app.open_showroom_deck(&item);
                    }
                }
            }
            if let Ok(dialog) = std::env::var("QIMU_DIALOG") {
                match dialog.as_str() {
                    "share" => {
                        if let Some(item) = app.showroom_live.first().cloned() {
                            app.open_share_dialog(&item);
                        }
                    }
                    "pull" => {
                        if let Some(item) = app.showroom_live.first().cloned() {
                            app.open_pull_dialog(&item, None);
                        }
                    }
                    "push" => {
                        if let Some(index) = app.indexes.first() {
                            app.open_push_dialog(&s(index, "id"), &s(index, "name"));
                        }
                    }
                    _ => {}
                }
            }
            if let Ok(att_id) = std::env::var("QIMU_PDF_PREVIEW") {
                // Test hook: open the in-client PDF preview for one
                // attachment without a click (parent detail first, so the
                // preview renders inside its attachments section).
                if let Some(first) = app.units.first() {
                    if let Some(u) = first.get("unit") {
                        let id = s(u, "id");
                        app.open_unit_detail(&id);
                    }
                }
                app.pdf_open(&json!({ "id": att_id, "filename": "preview.pdf" }));
            }
            if let Ok(pick) = std::env::var("QIMU_PICK") {
                let parts: Vec<&str> = pick.split(':').collect();
                if parts.len() == 3 {
                    let (mode, idx_id, n) = (parts[0], parts[1], parts[2]);
                    app.open_index_detail(idx_id);
                    if mode == "pages" {
                        if let Ok(pos) = n.parse::<usize>() {
                            let resolved = match app.index.stack.top() {
                                IndexFrame::Detail(d) => d
                                    .detail
                                    .get("resolved_entries")
                                    .and_then(|r| r.as_array())
                                    .cloned()
                                    .unwrap_or_default(),
                                _ => Vec::new(),
                            };
                            if let Some(re) = resolved.get(pos).cloned() {
                                let total = re
                                    .get("resolved")
                                    .map(|v| i(v, "page_count"))
                                    .unwrap_or(0)
                                    .max(0) as usize;
                                app.start_pick_pages(pos, &re, vec![true; total]);
                            }
                        }
                    } else if mode == "insert" {
                        if let Ok(at) = n.parse::<usize>() {
                            app.pick = Some(PickState::Insert {
                                index_name: app.current_index_name(),
                                at,
                                selected: Vec::new(),
                                replace: None,
                                versions: Vec::new(),
                            });
                            app.content.stack.pop_to(0);
                            app.page = Page::Content;
                        }
                    }
                }
            }
        }
        // Startup statistics contact (contract §4.1/§4.2), once,
        // on the common tail of both start paths: a direct-center
        // hello if due, plus the org startup hello when a named
        // session was restored. Both are silent side channels.
        app.kick_stats_hellos();
        app
    }

}

// ---------------- UI ----------------

fn s(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn i(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

impl App {
    /// Set the status message AND re-stamp the toast, even when
    /// the text is identical to the previous message (audit L4):
    /// repeated actions with the same outcome wording (save,
    /// restore, rename, delete…) still deserve their feedback.
    /// Plain `self.msg = …` assignments keep the old dedupe
    /// behaviour; action handlers route through here.
    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        // Paste log P8, completed (pastefix2b): EVERY said
        // line is mirrored to paste-debug.log from this one
        // seat — pastefix2 mirrored only say_clip_miss's two
        // lines at their call sites, which left the rest of
        // the paste chain's say() calls (capture failures,
        // summaries, store failures) unlogged. From here the
        // log separates "said but unseen" from "never said"
        // for any caller, and say_clip_miss's local mirrors
        // are retired as redundant.
        paste_log("say", &text);
        self.msg = text;
        self.toast_nonce += 1;
    }

    /// Forced password change (G2 contract): while the active
    /// account is flagged `must_change_password`, this modal
    /// covers the app and cannot be dismissed — no close button,
    /// and backdrop clicks / Escape are simply never acted on;
    /// only a successful change releases it. The change goes to
    /// POST /v1/me/password with
    /// {current_password, new_password} (G2's implemented
    /// endpoint; aligned at merge time from the G4-side assumed
    /// name). Success returns {ok: true}: the server clears the
    /// flag, KEEPS the current session and logs out the user's
    /// other sessions — no new token is issued, so the client
    /// simply clears its local flag and proceeds.
    fn force_change_pw_ui(&mut self, ui: &mut egui::Ui) {
        if !self.must_change_pw {
            return;
        }
        let mut submit = false;
        egui::Modal::new(egui::Id::new("force-change-password")).show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            ui.label(
                egui::RichText::new(tr("修改密码"))
                    .strong()
                    .size(19.0)
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(tr(
                    "当前账号仍在使用初始或临时密码，必须先修改密码才能继续使用。",
                ))
                .size(13.5)
                .color(palette_color(TEXT_MAIN)),
            );
            ui.add_space(10.0);
            ui.label(egui::RichText::new(tr("当前密码")).size(12.5));
            ui.add(
                egui::TextEdit::singleline(&mut self.pw_change_old)
                    .password(true)
                    .desired_width(360.0),
            );
            ui.add_space(6.0);
            ui.label(egui::RichText::new(tr("新密码")).size(12.5));
            ui.add(
                egui::TextEdit::singleline(&mut self.pw_change_new)
                    .password(true)
                    .desired_width(360.0),
            );
            ui.add_space(6.0);
            ui.label(egui::RichText::new(tr("再次输入新密码")).size(12.5));
            ui.add(
                egui::TextEdit::singleline(&mut self.pw_change_new2)
                    .password(true)
                    .desired_width(360.0),
            );
            if !self.pw_change_error.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(&self.pw_change_error)
                        .size(12.5)
                        .color(palette_color(DANGER_BG)),
                );
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_primary(ui, tr("确认修改")).clicked() {
                    submit = true;
                }
            });
        });
        if submit {
            self.submit_change_pw();
        }
    }

    // P4 sync-registered: the password-change verdict is
    // consumed inline by this form (success clears the
    // forced-change gate and the fields); a single POST per
    // account event, registered in the P4 report.
    fn submit_change_pw(&mut self) {
        if self.pw_change_new.is_empty() {
            self.pw_change_error = "新密码不能为空".into();
            return;
        }
        if self.pw_change_new != self.pw_change_new2 {
            self.pw_change_error = "两次输入的新密码不一致".into();
            return;
        }
        match self.call(
            "POST",
            "/v1/me/password",
            Some(json!({
                "current_password": self.pw_change_old,
                "new_password": self.pw_change_new,
            })),
        ) {
            Ok(_v) => {
                // G2 contract: no token comes back — the current
                // session stays valid and the server has cleared
                // the must-change flag (other sessions of this
                // user were logged out server-side).
                self.must_change_pw = false;
                self.pw_change_old.clear();
                self.pw_change_new.clear();
                self.pw_change_new2.clear();
                self.pw_change_error.clear();
                self.say("密码已修改");
            }
            Err(e) => self.pw_change_error = format!("修改失败：{e}"),
        }
    }

    /// The status surface: no status bar — a floating toast where
    /// the prototype puts it (component C33 / prototype `.toast`,
    /// final cascaded values): top-right, 14px below the chrome
    /// (68px here, so top = 82), right 16px, --panel3 fill with a
    /// 1px --line2 outline, 8px radius, the shared --shadow,
    /// 13px/600 text, 12px × 16px padding, max width
    /// min(420px, screen − 32px), gone after 3.4 seconds, no
    /// fade, a new message replaces the old one. The prototype's
    /// 600 weight rides egui's strong() — the same approximation
    /// the dialog titles use for their 600/700 text. `msg`
    /// remains the client's only message channel; the toast
    /// stamps it when it changes.
    fn toast(&mut self, ui: &mut egui::Ui, screen: egui::Rect) {
        let now = ui.ctx().input(|i| i.time);
        if self.msg != self.toast_msg || self.toast_nonce != self.toast_seen_nonce {
            self.toast_msg = self.msg.clone();
            self.toast_seen_nonce = self.toast_nonce;
            self.toast_since = now;
            // Paste log (pastefix2b): the stamp is the
            // display-side proof — a stamped line WAS put on
            // screen for its 3.4s. Read against the say
            // mirror it separates "said but never stamped"
            // (the message seat was overwritten before this
            // seat ran, or held a text this seat had already
            // stamped) from "stamped but unnoticed".
            paste_log(
                "toast",
                &format!("stamp nonce={} msg={:?}", self.toast_nonce, self.msg),
            );
            self.workspace_controls
                .record_message(&self.msg, now, self.page != Page::Messages);
            // Message center (full version): the same feedback
            // also lands in the local mirror as a `system`
            // message, so it survives restarts and reinstalls
            // and takes part in the directory / read / clear
            // machinery. The in-memory deque above stays as the
            // toast path's own history.
            let text = self.msg.clone();
            self.persist_system_message(&text);
        }
        if self.toast_msg.is_empty() || now - self.toast_since > 3.4 {
            return;
        }
        // --shadow, theme-aware exactly as apply_modern_style
        // sets it for windows/popups: deep black at 50% on the
        // dark theme, a faint slate at ~10% on the light theme.
        let shadow_color = if LIGHT_THEME.get() {
            egui::Color32::from_rgba_unmultiplied(20, 25, 40, 26)
        } else {
            egui::Color32::from_black_alpha(128)
        };
        // Prototype max-width: min(420px, 100% − 32px); the cap
        // covers the whole toast, so the text column inside the
        // 16px side margins gets what remains.
        let text_max = 420.0f32.min((screen.width() - 32.0).max(80.0)) - 32.0;
        egui::Area::new(egui::Id::new("qimu_toast"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 82.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(palette_color(PRESSED_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                    .corner_radius(egui::CornerRadius::same(8))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 14],
                        blur: 34,
                        spread: 0,
                        color: shadow_color,
                    })
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 12,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(text_max);
                        ui.label(
                            egui::RichText::new(&self.toast_msg)
                                .size(13.0)
                                .strong()
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
            });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
}

impl App {
    /// P4 foreground attribution for the M5 frame line: the
    /// surface this frame is about to render, as a (view, zone)
    /// pair of static tags — view is the page number where the
    /// numbering has one, zone the coarse region (wall / detail /
    /// editor / present / view / light / page). Topmost surface
    /// wins: a hosted show owns the window outright, then the
    /// overlay stack's interactive kinds, then the App-level
    /// view slots, then the current page's drill stack. Called
    /// once per frame from App::ui and only when the perf
    /// switch is on; the result is two &'static str, so the
    /// steady-state cost is a handful of matches.
    fn perf_foreground(&self) -> (&'static str, &'static str) {
        if self.view_slots.show.is_some() {
            return ("show", "present");
        }
        match self.overlays.last() {
            Some(Overlay::PageEdit(_)) => return ("106", "editor"),
            Some(Overlay::Present(_)) => return ("present", "present"),
            Some(Overlay::Light(_)) => return ("105", "light"),
            _ => {}
        }
        if self.view_slots.normal.is_some() {
            return ("104", "view");
        }
        if self.view_slots.thumbnails.is_some() {
            return ("100", "view");
        }
        if self.view_slots.notes.is_some() {
            return ("101", "view");
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Wall(_) => ("30", "wall"),
                ContentFrame::Unit(_) => ("31", "detail"),
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Overview(_) => ("20", "wall"),
                IndexFrame::Detail(_) => ("20.1", "detail"),
            },
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Wall => ("10", "wall"),
                SrFrame::Deck(_) => ("10", "detail"),
            },
            Page::Home => ("90", "page"),
            Page::Products => ("40", "wall"),
            Page::Trash => ("91", "page"),
            Page::Settings => ("92", "page"),
            Page::Messages => ("93", "page"),
            Page::Media => ("107", "page"),
        }
    }
}

impl eframe::App for App {
    /// T2 frame forwarding, part 1: while a hosted show runs, the
    /// guest SlideApp's logic drives the frame (show clocks, media
    /// sync). Inert otherwise — this App was ui-only before T2, and
    /// the default trait logic is a no-op, so non-hosted behavior
    /// is unchanged.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(h) = &mut self.view_slots.show {
            h.logic(ctx);
        }
        // 106 full editor: while it is the topmost overlay its
        // guest logic drives its clocks, like the hosted show's.
        if let Some(Overlay::PageEdit(pe)) = self.overlays.last_mut() {
            if perf_enabled() && pe.bb_frames < 3 {
                // #106 black box: open the fork-marker gate for one
                // of the editor's first three frames; page_edit_ui
                // logs `editor.frame end` and shuts it again.
                perf_log(&format!("editor.frame begin n={}", pe.bb_frames + 1));
                hosted_show::bb_set(true);
            }
            pe.core.logic(ctx);
        } else if perf_enabled() {
            hosted_show::bb_set(false);
        }
    }

    /// T2 frame forwarding, part 2: the guest's input hook, exactly
    /// as DeckCraft's own desktop host forwards it.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(h) = &mut self.view_slots.show {
            h.raw_input_hook(ctx, raw);
        }
        if let Some(Overlay::PageEdit(pe)) = self.overlays.last_mut() {
            pe.core.raw_input_hook(ctx, raw);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // #106 font probe (markers only): bracket the part of the
        // frame that runs BEFORE the editor overlay draws.
        // `editor.probe ui begin` here vs `editor.probe
        // pre-overlay` at the overlay loop separates the three
        // stretches a frame-2 death could hide in: begin_pass
        // (neither marker), the host's own main-UI drawing under
        // the guest's font definitions (ui begin only — the
        // stretch the per-face install markers stream through),
        // and the editor draw itself (both markers).
        if perf_enabled() {
            if let Some(Overlay::PageEdit(pe)) = self.overlays.last() {
                if pe.bb_frames < 3 {
                    perf_log("editor.probe ui begin");
                }
            }
        }
        // M5 frame timer (design §4.1): logs frames over 50ms,
        // tagged with the foreground surface (P4 attribution).
        let (pv, pz) = if perf_enabled() {
            self.perf_foreground()
        } else {
            ("", "")
        };
        let _perf_frame = PerfFrame::new(pv, pz);
        // T2 hosted show: while the guest show is live it owns the
        // whole window (SlideApp::ui short-circuits to the show, so
        // no guest editor chrome is drawn either) and qimu's own
        // UI is not drawn at all. On the first frame the show has
        // ended, drop the guest and restore qimu's fonts/visuals;
        // qimu's drill stack was never touched, so the user is back
        // on the exact frame they left.
        if perf_enabled() {
            // #106 black box belt-and-braces: a hosted show owns
            // this frame, so the editor's fork-marker gate must not
            // still be open from an editor frame that never drew.
            hosted_show::bb_set(false);
        }
        if let Some(mut h) = self.view_slots.show.take() {
            if h.ui(ui) {
                self.view_slots.show = Some(h);
            } else {
                hosted_show::HostedShow::restore_host_ui(ui.ctx());
            }
            return;
        }
        let ctx = ui.ctx().clone();
        self.egui_ctx = Some(ctx.clone());
        self.frames += 1;
        // Collect finished thumbnail fetches and upload them as textures.
        // Perf P2 (2026-12-03): workers deliver decoded RGBA —
        // the PNG decode moved off this thread into the render
        // pool — so this side only uploads textures. Each
        // channel also drains under a per-frame budget: a burst
        // of finished renders used to land in a single frame's
        // upload queue; the remainder now stays queued (never
        // dropped) and the per-item repaint keeps frames coming
        // until the queue is empty. Budgets: thumb 8 (small
        // card textures), stage 4 and pdf 4 (full-page textures,
        // the upload itself is the expensive part there).
        for _ in 0..8 {
            let Ok((key, rgba)) = self.thumb_rx.try_recv() else {
                break;
            };
            let state = rgba
                .map(|(w, h, pixels)| {
                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                        [w as usize, h as usize],
                        &pixels,
                    );
                    ThumbState::Ready(ctx.load_texture(&key, ci, egui::TextureOptions::LINEAR))
                })
                .unwrap_or_else(|| ThumbState::Failed(std::time::Instant::now()));
            self.thumbs.insert(key, state);
            ctx.request_repaint();
        }
        // Collect finished #406 high-resolution stage renders.
        for _ in 0..4 {
            let Ok((key, rgba)) = self.stage_rx.try_recv() else {
                break;
            };
            let state = rgba
                .map(|(w, h, pixels)| {
                    let ci = egui::ColorImage::from_rgba_premultiplied(
                        [w as usize, h as usize],
                        &pixels,
                    );
                    ThumbState::Ready(ctx.load_texture(&key, ci, egui::TextureOptions::LINEAR))
                })
                .unwrap_or_else(|| ThumbState::Failed(std::time::Instant::now()));
            // StageSlides is a bounded LRU now (perf P2): the
            // insert evicts the least recently used entry past
            // the cap instead of wiping the whole map.
            self.stage_slides.insert(key, state);
            ctx.request_repaint();
        }
        // Collect finished PDF page renders for the attachment preview.
        for _ in 0..4 {
            let Ok((att_id, seq, page, bytes, res)) = self.pdf_rx.try_recv() else {
                break;
            };
            if let Some(v) = &mut self.pdf_view {
                if v.att_id == att_id && v.seq == seq {
                    if bytes.is_some() {
                        v.bytes = bytes;
                    }
                    match res {
                        Ok(img) => {
                            v.pages = img.pages;
                            v.page = page.min(img.pages.saturating_sub(1));
                            let ci =
                                egui::ColorImage::from_rgba_unmultiplied([img.w, img.h], &img.rgba);
                            v.tex = Some(ctx.load_texture(
                                format!("pdf:{att_id}:{page}"),
                                ci,
                                egui::TextureOptions::LINEAR,
                            ));
                            v.note = String::new();
                        }
                        Err(e) => v.note = format!("预览失败：{e}"),
                    }
                }
            }
            ctx.request_repaint();
        }
        self.drive_stats_hello();
        // Collect a finished update check (prompt only). An
        // automatic check stays silent unless a release is
        // offered; a manual check always answers — up-to-date
        // names the channel that answered, and a failure says
        // plainly that no update channel was reachable.
        while let Ok((manual, channel, res)) = self.upd_rx.try_recv() {
            match res {
                Ok(Some(note)) => {
                    self.msg = note.clone();
                    self.upd_note = Some(note);
                }
                Ok(None) => {
                    self.upd_note = None;
                    if manual {
                        self.msg = match channel {
                            UpdateChannel::LanMirror => {
                                "已是最新版本（组织服务器镜像未提供更新）".into()
                            }
                            UpdateChannel::Github => {
                                "已是最新版本（GitHub 未提供更新）".into()
                            }
                        };
                    }
                }
                Err(e) => {
                    if manual {
                        self.msg = format!("检查更新失败：无可用更新通道（{e}）");
                    }
                }
            }
            ctx.request_repaint();
        }
        // Land a finished org-trash merge (worker thread; see
        // trash_load / drain_trash_org).
        self.drain_trash_org();
        // Collect LAN share save results (worker threads;
        // see lan_share::drain_lan_events).
        self.drain_lan_events();
        // Collect a finished folder delete (worker thread; the
        // dialog closed the moment the user picked a mode — see
        // folder_delete_window). Applies exactly what the old
        // synchronous path applied on completion.
        while let Ok((gen, id, mode, res)) = self.folder_del_rx.try_recv() {
            if gen == self.folder_del_gen {
                self.folder_deleting = None;
                match res {
                    Ok(_) => {
                        self.msg = if mode == "trash" {
                            "已删除文件夹，内容已移到回收站".into()
                        } else {
                            "已删除文件夹".into()
                        };
                        if self.content.folder_filter.as_deref() == Some(id.as_str()) {
                            self.content.folder_filter = None;
                        }
                        if self.showroom.folder.as_deref() == Some(id.as_str()) {
                            self.showroom.folder = None;
                        }
                        if self.index.overview_folder.as_deref() == Some(id.as_str()) {
                            self.index.overview_folder = None;
                        }
                        // Plaza assignments homed in the deleted
                        // folder follow the same lift/trash
                        // semantics (read before the refresh
                        // below reloads the folder list).
                        self.apply_plaza_folder_delete(&id, &mode);
                        // Contents moved (lift) or vanished into
                        // the trash (trash): the folder tree and
                        // the unit / index lists are stale either
                        // way — re-read exactly those (plus the
                        // trash page's freshness in trash mode).
                        // The old answer here was refresh_all,
                        // whose org sweep and whole-library cost
                        // on this UI-thread drain were the
                        // remaining delete freeze (round 2).
                        self.refresh_after_folder_delete(&mode);
                        // Undo (Ctrl+Z): the delete landed — its
                        // pre-image (captured when the mode was
                        // picked) becomes a stack entry.
                        if let Some((fid, fname, snap)) = self.folder_del_undo.take() {
                            if fid == id {
                                self.push_undo(
                                    format!("删除文件夹「{fname}」"),
                                    UndoAction::FolderDeleted { snap },
                                );
                            }
                        }
                    }
                    Err(e) => {
                        if self
                            .folder_del_undo
                            .as_ref()
                            .map(|(fid, _, _)| fid == &id)
                            .unwrap_or(false)
                        {
                            self.folder_del_undo = None;
                        }
                        self.msg = format!("删除失败：{e}");
                    }
                }
            }
            ctx.request_repaint();
        }
        // Collect AI-translation progress / completion.
        while let Ok(ev) = self.translate_rx.try_recv() {
            match ev {
                TranslateEvent::Progress(g, d, t) => {
                    if g == self.translate_gen {
                        if let Some(tr) = &mut self.translating {
                            tr.1 = d;
                            tr.2 = t;
                        }
                    }
                }
                TranslateEvent::Done(g, res) => {
                    // A worker from before an account switch polls
                    // the old server with the old token; its result
                    // belongs to that context and is dropped here
                    // (audit H1).
                    if g != self.translate_gen {
                        continue;
                    }
                    let finished = self.translating.take();
                    match res {
                        Ok(v) => {
                            let runs = i(&v, "translated_runs");
                            let gloss = v.get("glossary");
                            let gget = |k: &str| {
                                gloss
                                    .and_then(|g| g.get(k))
                                    .and_then(|x| x.as_i64())
                                    .unwrap_or(0)
                            };
                            let mut m = if s(&v, "provider") == "stub" {
                                format!("已生成 stub 占位草稿（{runs} 个文本；未配置真实 AI，仅供流程预览，待校对）")
                            } else {
                                format!("译文草稿已生成（{runs} 个文本，待校对）")
                            };
                            if gget("repaired") > 0 {
                                m += &format!("；术语已强制修正 {} 处", gget("repaired"));
                            }
                            if gget("unresolved") > 0 {
                                m += &format!("；术语未命中 {} 处，请人工校对", gget("unresolved"));
                            }
                            if let Some((uid, _, _)) = finished {
                                // Reload in place ONLY when the
                                // translated block's detail frame is
                                // the one on screen (audit H1): from
                                // anywhere else, navigating there
                                // would pop the frame the user is on
                                // and silently discard its unsaved
                                // drafts. The translation is saved
                                // server-side; opening the block
                                // later reads it fresh.
                                let on_frame = matches!(
                                    self.content.stack.top(),
                                    ContentFrame::Unit(st) if st.unit_id == uid
                                );
                                if on_frame {
                                    self.say(m);
                                    self.reload_unit_detail(&uid);
                                } else {
                                    self.say(format!(
                                        "{m}（译文已写入该模块，打开时即为最新）"
                                    ));
                                }
                            } else {
                                self.say(m);
                            }
                        }
                        Err(e) => self.say(format!("翻译失败：{e}")),
                    }
                }
            }
            ctx.request_repaint();
        }
        // Collect import events (worker thread — the import
        // never runs on the UI thread; see act_import_ppt). An
        // `Opened` beat refreshes the wall onto the freshly
        // landed pages but leaves the import marked as running;
        // only `Done` clears it.
        while let Ok(ev) = self.import_rx.try_recv() {
            match ev {
                ImportEvent::Opened(g, m, units) => {
                    if g == self.import_gen {
                        self.say(m);
                        self.import_open_units = units;
                        // Non-blocking snapshot refresh: the
                        // grouping stage may still hold the store
                        // lock, and this frame must not park on
                        // it (freeze audit F3); a missed snapshot
                        // retries via open_refresh_pending below.
                        self.refresh_opened();
                    }
                    // One beat per frame: a `Done` already
                    // queued behind this `Opened` is handled on
                    // the next frame, so the just-opened cards
                    // get a painted frame of their own instead
                    // of being folded into the completion
                    // refresh (both events draining in one frame
                    // is what made every page appear at once).
                    break;
                }
                ImportEvent::Done(g, Ok(m)) => {
                    if g == self.import_gen {
                        self.importing = None;
                        self.open_refresh_pending = false;
                        let opened_units = std::mem::take(&mut self.import_open_units);
                        self.say(m);
                        // Phase-1 (design §3.1 point 3): the
                        // event payload carries no new-index id
                        // set, so IndexMeta goes in its full form;
                        // the wall-selection prune rides along in
                        // apply_dirty's local group. (Gray-off
                        // mode refreshed synchronously above, so
                        // it still prunes here.)
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                        self.changed(Change::IndexMeta);
                        if !refresh_v2_enabled() {
                            self.prune_wall_selection();
                        }
                        // Phase-3 suspected-duplicate hint
                        // for the pages this import opened
                        // (design §6).
                        self.check_suspected_after_import(&opened_units);
                    }
                    // A LAN share save that imported cleanly
                    // leaves 待保存 (lan_share.rs).
                    self.lan_on_import_done(g);
                }
                ImportEvent::Done(g, Err(m)) => {
                    if g == self.import_gen {
                        self.importing = None;
                        self.open_refresh_pending = false;
                        self.import_open_units.clear();
                        // Grouping lands block by block and does
                        // NOT roll back on a mid-way failure
                        // (audit N1): a bare "import failed" would
                        // misreport the library's actual state.
                        // Refresh so the wall shows what really
                        // landed, and say so.
                        self.say(format!(
                            "{m}（已落库的部分不会回滚，墙面已按实际状态刷新）"
                        ));
                        // Phase-1 (design §3.1 point 4): a failed
                        // import may still have landed stage-1
                        // parts — conservatively mark both lists,
                        // but no IndexMeta.
                        self.changed(Change::Units);
                        self.changed(Change::Indexes);
                        if !refresh_v2_enabled() {
                            self.prune_wall_selection();
                        }
                    }
                    // A failed LAN save import keeps its
                    // 待保存 entry for a retry (lan_share.rs).
                    self.lan_on_import_failed(g);
                }
                ImportEvent::LazyOpened(pending_id, dup) => {
                    // The deck is open: its pages are on the wall
                    // (refresh), the split state is adopted, and
                    // the split worker takes it from here. The
                    // "importing" latch only covered the open.
                    let opened_name = self.importing.take().unwrap_or_default();
                    if let Some(d) = dup {
                        // Whole-deck duplicate (fingerprint
                        // dedup phase 1): the deck is HELD in
                        // the store (state "dup_hold") — adopt
                        // nothing into the split pipeline and do
                        // not kick the worker; the three-way
                        // prompt decides first.
                        self.import_dup_prompt = Some(ImportDupPrompt::from_match(
                            &pending_id,
                            &opened_name,
                            &d,
                        ));
                        self.changed_now(Change::LocalWork);
                    } else {
                        self.lazy_sync_pending(&pending_id);
                        self.lazy_ensure_worker();
                        self.lazy_send(LazyCmd::Kick);
                        // Phase-1 (design §3.1 point 5): the opened
                        // beat formally homes in the event set as
                        // LocalWork consumed at once — the snapshot
                        // path, with the F3 non-blocking semantics.
                        self.changed_now(Change::LocalWork);
                    }
                }
                ImportEvent::LazyProgress(info) => {
                    self.lazy_on_progress(info);
                }
            }
            ctx.request_repaint();
        }
        // Whole-file paste queue (paste plan §4.1): start the
        // next queued CF_HDROP file whenever the import
        // pipeline is idle.
        self.paste_import_drain();
        // Drag-and-drop import queue: same one-at-a-time
        // discipline, drained beside the paste queue.
        self.drop_import_drain();
        // 106 async open (2026-12-02): collect the editor-open
        // worker beside the other channel drains, before
        // drawing, so a landed job starts the editor in this
        // very frame's overlay pass.
        self.poll_editor_open();
        // Phase-1 consumption point (design §2.3/§2.5): every
        // frame, after all channel drains and before drawing,
        // consume the dirty set once. The open_refresh_pending
        // latch is generalized to "local dirt awaiting retry":
        // a snapshot that failed on the store lock keeps its
        // bits, and the 50ms tick below re-runs apply_dirty
        // until it lands — the old refresh_opened retry, widened
        // to the whole local group.
        // Cross-process visibility (multi-open line 3): sample
        // the library files for another process's writes and
        // mark LocalWork BEFORE this frame's drain, so the
        // walls converge on the other instance's edits within
        // one poll interval. The repaint request keeps the
        // poll cadence alive while the window is otherwise
        // idle — without it an idle window would only notice
        // on its next input event.
        self.poll_external_changes();
        if self.local.is_some() {
            ctx.request_repaint_after(EXT_POLL_INTERVAL);
        }
        // Async L0 (DESIGN §2.2): TM completions land at the
        // same fixed point as the other channel drains, BEFORE
        // apply_dirty, so a fill-in's data writes and dirty
        // marks are consumed by this frame's apply pass. The
        // drain is budgeted (16 events / 4 ms); the rest stays
        // queued for the next frame.
        if self.drain_remote_events() {
            ctx.request_repaint();
        }
        // Dead-server backoff (2026-12-02 freeze fix): fire a
        // due liveness re-probe and drain a landed verdict
        // BEFORE this frame's drain, so a reachable verdict's
        // OrgAll re-mark is consumed by the same frame's
        // apply_dirty. The probe itself runs on a worker
        // thread; this call never waits on the network.
        self.poll_org_probe();
        self.apply_dirty();
        if self.org_probe_rx.is_some() {
            // A verdict is on its way back from the probe
            // worker; keep frames coming so it lands (and
            // re-fires the sweep) promptly instead of waiting
            // for the next input event.
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if self.open_refresh_pending {
            // The grouping stage still holds the store lock;
            // retry on a short tick rather than ever blocking a
            // frame on that lock.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.importing.is_some() {
            // Keep the frame loop ticking while an import runs so
            // its completion is collected promptly (and the window
            // visibly stays alive) even with no user input.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if self.editor_opening.is_some() {
            // Same ticking for the editor-open worker: its
            // completion is collected by poll_editor_open at the
            // next frame, so keep frames coming while it loads.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // Lazy import viewport feed: the unsplit pages the wall
        // rendered LAST frame are queued ahead of the background
        // order (they also render first — a visible card asks
        // for its thumbnail as it is drawn). One frame of lag is
        // inherent and harmless.
        if !self.lazy_visible_boost.is_empty()
            && self.lazy_visible_boost != self.lazy_visible_sent
        {
            let pages: Vec<(String, usize)> = self
                .lazy_visible_boost
                .iter()
                .filter_map(|uid| self.lazy_unit_page.get(uid).cloned())
                .collect();
            if !pages.is_empty() {
                self.lazy_ensure_worker();
                self.lazy_send(LazyCmd::Visible(pages));
            }
            self.lazy_visible_sent = self.lazy_visible_boost.clone();
        }
        self.lazy_visible_boost.clear();
        if !self.lazy_pendings.is_empty() {
            // Keep frames coming while a split runs so progress
            // (and cards flipping usable) lands promptly even
            // with no user input; the worker also wakes frames
            // itself after every page.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        // Collect a finished LAN discovery scan, if one is running.
        if self.disc_rx.is_some() {
            let got = self.disc_rx.as_ref().and_then(|rx| rx.try_recv().ok());
            if let Some(found) = got {
                self.discovered = found;
                self.disc_scanning = false;
                self.disc_rx = None;
                self.msg = format!("局域网搜索完成：发现 {} 台服务器", self.discovered.len());
            }
            ctx.request_repaint();
        }
        // DeckCraft handoff: watcher events (show ended /
        // instance gone) and child-exit bookkeeping.
        self.dc_poll();
        if self.dc.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        // Migration relay run: worker events + progress repaint.
        self.mig_poll();
        if self.settings.mig_running {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        // Self-screenshot mode for headless verification (QIMU_SCREENSHOT).
        // egui 0.37 delivers screenshots to a callback instead of an
        // input event; request at frame 240, close a few frames later
        // once the callback has written the file.
        if let Some(path) = self.screenshot_path.clone() {
            if !self.screenshot_done && self.frames == 240 {
                self.screenshot_done = true;
                ctx.request_screenshot(move |image| {
                    if let Some(buf) = image::RgbaImage::from_raw(
                        image.width() as u32,
                        image.height() as u32,
                        image.as_raw().to_vec(),
                    ) {
                        let _ = buf.save(&path);
                    }
                });
            }
            if self.screenshot_done && self.frames >= 245 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }

        // Keyboard Delete → the deckbar sdDel path (gates and
        // execution live in shell.rs::deckbar_delete_key). Runs
        // before the workspace draws so a press is answered in
        // the same frame; the hosted show at the top of this
        // function has already claimed the keyboard while a
        // show is live.
        self.deckbar_delete_key(ui.ctx());

        // Keyboard Ctrl+Z → the session undo stack (gates and
        // execution live in shell.rs::undo_key). Same placement
        // as the Delete key, for the same reason.
        self.undo_key(ui.ctx());

        // Keyboard Ctrl+Y / Ctrl+Shift+Z → the session redo
        // stack (shell.rs::redo_key). The chords are disjoint
        // from Ctrl+Z's (undo_key excludes Shift and never sees
        // Y), so the two handlers can run back to back.
        self.redo_key(ui.ctx());

        // Keyboard Ctrl+V → the PPT paste dispatch (gates and
        // landing live in deck_bar.rs::paste_key /
        // clipboard.rs::paste_dispatch). Same placement as the
        // other app-level keys, for the same reasons.
        self.paste_key(ui.ctx());

        // Keyboard Ctrl+X / Ctrl+C → the deferred-cut
        // registration and the page copy (deck_bar.rs::
        // cut_key / copy_key). Page selections only; the
        // chords did not exist before phase 2.
        self.cut_key(ui.ctx());
        self.copy_key(ui.ctx());

        // Bridge capture poll (paste hardening 2026-12-02):
        // collect a landed capture and replay its gesture, or
        // call the timeout on a worker the host has wedged.
        // Runs every frame; while a capture is in flight it
        // keeps frames coming so the landing (or the timeout
        // line) is prompt even with no user input.
        self.poll_clip_capture(ui.ctx());

        // PowerPoint open poll (bridge anti-freeze
        // 2026-12-03): collect a landed COM open and speak
        // its outcome, or call the timeout on a worker the
        // host has wedged. Same placement and cadence as
        // the capture poll above.
        self.poll_ext_open(ui.ctx());

        // Keyboard Escape → the deckbar sdClose path (gates and
        // execution live in shell.rs::deckbar_back_key). Same
        // placement as the other app-level keys: the hosted show
        // above has already claimed the keyboard while a show is
        // live, and the press is answered before the workspace
        // draws.
        self.deckbar_back_key(ui.ctx());

        // OS drag-and-drop import (drop_import.rs): the claim
        // mark and the hover hint are per-frame — the sidebar's
        // folder tree sets them while the workspace draws, and
        // the wall catch below reads them.
        self.os_drop_claimed = false;
        self.os_drop_hint = None;
        let screen = ui.max_rect();
        self.workspace_ui(ui);
        self.os_drop_wall_catch(ui);
        self.toast(ui, screen);
        self.login_window(ui);
        self.about_window(ui);
        self.folder_sync_window(ui);
        self.msg_clear_window(ui);
        self.import_dup_window(ui);
        self.page_merge_window(ui);
        self.suspected_window(ui);
        self.overlay_stack_ui(ui, screen);
        self.force_change_pw_ui(ui);
    }
}
impl App {
    /// The overlay stack: modal tasks rendered above the frame
    /// stacks, in push order. Esc routing lives here — it closes
    /// the top overlay first (with the page editor's unsaved
    /// guard) and never touches the frame stacks below.
    fn overlay_stack_ui(&mut self, ui: &mut egui::Ui, screen: egui::Rect) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) && !self.overlays.is_empty() {
            match self.overlays.last() {
                Some(Overlay::Confirm(_)) => {
                    self.overlays.pop();
                }
                Some(Overlay::Light(_)) => {
                    // An active #406 note edit takes the Esc
                    // first (user ruling 2026-11-30: Esc cancels
                    // the edit); only an idle light closes.
                    let editing = matches!(
                        self.overlays.last(),
                        Some(Overlay::Light(l)) if l.note_edit.is_some()
                    );
                    // An armed rail drag takes the Esc next
                    // (drag-bind design §3.2): it cancels the
                    // drag and the press is consumed here, so
                    // one Esc never both cancels a drag AND
                    // closes the light under it. The add-language
                    // panel ranks below the drag (the two never
                    // coexist — a press cannot start inside the
                    // panel) and above the close.
                    let dragging = matches!(
                        self.overlays.last(),
                        Some(Overlay::Light(l)) if l
                            .rail_press
                            .as_ref()
                            .is_some_and(|p| p.gate.armed)
                    );
                    let lang_menu = matches!(
                        self.overlays.last(),
                        Some(Overlay::Light(l)) if l.lang_menu_open
                    );
                    if editing {
                        if let Some(Overlay::Light(l)) = self.overlays.last_mut() {
                            l.note_edit = None;
                            l.note_edit_focus = false;
                        }
                    } else if dragging {
                        if let Some(Overlay::Light(l)) = self.overlays.last_mut() {
                            l.rail_press = None;
                        }
                    } else if lang_menu {
                        if let Some(Overlay::Light(l)) = self.overlays.last_mut() {
                            l.lang_menu_open = false;
                        }
                    } else {
                        self.overlays.pop();
                    }
                }
                Some(Overlay::PageEdit(_)) => {
                    let dirty = match self.overlays.last() {
                        Some(Overlay::PageEdit(pe)) => pe.dirty(),
                        _ => false,
                    };
                    if dirty {
                        self.overlays.push(Overlay::Confirm(ConfirmState {
                            title: "放弃未保存的修改？".into(),
                            body: "页面编辑尚未保存，关闭将丢弃这些修改。".into(),
                            confirm_label: "放弃修改".into(),
                            danger: true,
                            action: ConfirmAction::DiscardPageEdit,
                        }));
                    } else {
                        // A clean close hands the page edit
                        // lock back at once (phase 1): the
                        // popped state carries the key.
                        if let Some(Overlay::PageEdit(pe)) = self.overlays.pop() {
                            if let Some(key) = &pe.lock_key {
                                let vid = pe.version_id.clone();
                                let key = key.clone();
                                self.release_edit_lock(&vid, &key);
                            }
                            // #106 Context isolation: give the host
                            // its captured fonts + style + zoom back
                            // before the standing fallback re-applies
                            // the standard host setup.
                            pe.restore_host_ctx(ui.ctx());
                        }
                        hosted_show::HostedShow::restore_host_ui(ui.ctx());
                    }
                }
                Some(Overlay::Present(_)) => {
                    self.overlays.pop();
                    self.end_present(ui);
                }
                Some(Overlay::PickTemplate(_)) => {
                    self.overlays.pop();
                }
                Some(Overlay::AllVersions { .. }) => {
                    self.overlays.pop();
                }
                Some(Overlay::DeckInfo(_)) => {
                    self.overlays.pop();
                }
                Some(Overlay::InsertOrder(_)) => {
                    self.overlays.pop();
                }
                Some(Overlay::DraftPublish(_)) => {
                    self.overlays.pop();
                }
                None => {}
            }
        }
        // #106 font probe (markers only): the host's main-UI
        // drawing for this frame is done; whatever the editor
        // overlay still owes this frame happens after this line.
        if perf_enabled() {
            if let Some(Overlay::PageEdit(pe)) = self.overlays.last() {
                if pe.bb_frames < 3 {
                    perf_log("editor.probe pre-overlay");
                }
            }
        }
        // Render bottom-to-top. Each surface takes ownership of its
        // state and hands it back when it stays open, so surfaces
        // can freely call back into the app while rendering.
        let mut idx = 0;
        while idx < self.overlays.len() {
            let ov = self.overlays.remove(idx);
            match self.overlay_ui(ui, screen, ov) {
                Some(back) => {
                    self.overlays.insert(idx, back);
                    idx += 1;
                }
                None => {}
            }
        }
        // 106 async open (2026-12-02): while the editor's deck
        // bytes load on the worker thread, a small centered
        // status face stands over the page the Light was closed
        // from — the user clicked «编辑这一页», and the editor
        // itself lands the moment poll_editor_open collects
        // the job, replacing this face with the PageEdit
        // overlay. Drawn last so nothing covers it.
        if self.editor_opening.is_some() {
            egui::Window::new("editor_opening")
                .title_bar(false)
                .frame(dlg_frame())
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ui.ctx(), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(tr("正在打开编辑器…"))
                                .size(13.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                });
        }
    }

    /// 全部历史版本 (drill retrofit): the old index.more_for
    /// full-history Window, now an overlay above the detail frame.
    /// Data comes from the open Detail frame; picking a version
    /// commits through switch_entry_version and closes.
    fn all_versions_ui(&mut self, ui: &mut egui::Ui, entry_pos: usize, index_id: &str) -> bool {
        // Opened against one index's detail frame; if that frame
        // is no longer current, close instead of rebinding to
        // whatever detail the user opened meanwhile (audit M2).
        let frame_matches = matches!(
            self.index.stack.top(),
            IndexFrame::Detail(d) if d.index_id == index_id
        );
        if !frame_matches {
            return false;
        }
        let entries_now = self.current_entries();
        let rid = entries_now
            .get(entry_pos)
            .map(|e| s(e, "rendition_id"))
            .unwrap_or_default();
        let entry_lang = entries_now
            .get(entry_pos)
            .map(|e| s(e, "lang"))
            .unwrap_or_default();
        let (versions, cur_id) = match self.index.stack.top() {
            IndexFrame::Detail(d) => {
                let resolved = d
                    .detail
                    .get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .and_then(|a| a.get(entry_pos))
                    .and_then(|re| re.get("resolved"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let cur_id = if resolved.is_object() {
                    s(&resolved, "id")
                } else {
                    String::new()
                };
                // #20.1.1 language narrowing (user ruling
                // 2026-12-03): this window reads the same
                // candidate set as the card quick strip and
                // narrows it to the entry's language line
                // the same way.
                let versions = index::narrow_versions_to_line(
                    d.unit_versions.get(&rid).map(|v| &v[..]).unwrap_or(&[]),
                    &resolved,
                    d.unit_rendition_lang
                        .get(&rid)
                        .map(|x| x.as_str())
                        .unwrap_or(""),
                    &entry_lang,
                );
                (versions, cur_id)
            }
            _ => (Vec::new(), String::new()),
        };
        let latest_id = versions.first().map(|v| s(v, "id")).unwrap_or_default();
        let mut open = true;
        let mut switch: Option<(String, String, bool)> = None;
        egui::Window::new("全部历史版本")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(430.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for v in &versions {
                                let vid = s(v, "id");
                                let is_cur = vid == cur_id;
                                ui.vertical(|ui| {
                                    if self.thumb_button(ui, &vid, 0, 110.0, is_cur) {
                                        switch =
                                            Some((vid.clone(), s(v, "semver"), vid == latest_id));
                                    }
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "v{} · {} 页",
                                            s(v, "semver"),
                                            i(v, "page_count")
                                        ))
                                        .small()
                                        .color(
                                            palette_color(if is_cur {
                                                ACCENT_DEEP
                                            } else {
                                                TEXT_WEAK
                                            }),
                                        ),
                                    );
                                });
                            }
                        });
                    });
            });
        if let Some((vid, sv, is_latest)) = switch {
            self.switch_entry_version(entry_pos, &vid, &sv, is_latest);
            return false;
        }
        open
    }

    fn overlay_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        ov: Overlay,
    ) -> Option<Overlay> {
        match ov {
            Overlay::Confirm(c) => self.confirm_ui(ui, c),
            Overlay::AllVersions { entry_pos, index_id } => {
                if self.all_versions_ui(ui, entry_pos, &index_id) {
                    Some(Overlay::AllVersions { entry_pos, index_id })
                } else {
                    None
                }
            }
            Overlay::DeckInfo(st) => self.deck_info_ui(ui, st),
            Overlay::PickTemplate(t) => self.pick_template_ui(ui, t),
            Overlay::PageEdit(pe) => self.page_edit_ui(ui, screen, pe),
            // A light also survives above the index detail:
            // #7c entry thumbnails push one directly (user
            // ruling 2026-11-30), and ix_main_body renders it
            // there the way ct_main_body renders it above the
            // unit frame. The content/unit condition is the
            // original gate, verbatim; the index/detail arm is
            // an OR addition.
            Overlay::Light(light) => ((self.page == Page::Content
                && matches!(self.content.stack.top(), ContentFrame::Unit(_)))
                || (self.page == Page::Index
                    && matches!(self.index.stack.top(), IndexFrame::Detail(_)))
                // The native sequence thumbnails view (#211)
                // pushes its own lights from any home page
                // (overview / walls included): without this
                // arm the stack would drop them unrendered.
                || self.seq_thumbs_here()
                // The showroom deck's light (#406 convergence,
                // user ruling 2026-12-01): kept only while its
                // own deck frame is on top — the same match
                // the showroom host renders by.
                || (self.page == Page::Showroom && self.deck_light_matches(&light)))
            .then_some(Overlay::Light(light)),
            Overlay::Present(p) => self.present_ui(ui, screen, p),
            Overlay::InsertOrder(state) => self.insert_order_ui(ui, screen, state),
            Overlay::DraftPublish(state) => self.draft_publish_ui(ui, state),
        }
    }

    fn confirm_ui(&mut self, ui: &mut egui::Ui, c: ConfirmState) -> Option<Overlay> {
        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;
        let mut readonly = false;
        egui::Window::new(&c.title)
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                // Same C30 dialog treatment as the folder-delete
                // confirm (dlg_frame, in-body 19px title, 13.5
                // body, 8/14 gaps, weak-form cancel); the content
                // width stays at this family's established 360 —
                // its bodies are single sentences. The ✕ feeds
                // `cancelled`, the old title-bar X's outcome.
                ui.set_width(360.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(320.0);
                        ui.label(
                            egui::RichText::new(&c.title)
                                .strong()
                                .size(19.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if dlg_close_x(ui) {
                            cancelled = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(&c.body)
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let b = if c.danger {
                            btn_danger(ui, &c.confirm_label)
                        } else {
                            btn_primary(ui, &c.confirm_label)
                        };
                        if b.clicked() {
                            confirmed = true;
                        }
                        if btn_weak(ui, tr("取消")).clicked() {
                            cancelled = true;
                        }
                        // Page edit lock (phase 2): the
                        // contention dialog offers a third
                        // answer — look without claiming.
                        // Only the retry dialog carries it;
                        // every other confirm keeps the
                        // established two-button form.
                        if matches!(c.action, ConfirmAction::RetryEditOpen { .. })
                            && btn_weak(ui, tr("只读打开")).clicked()
                        {
                            readonly = true;
                        }
                    });
                });
            });
        if !open || cancelled {
            return None;
        }
        if readonly {
            if let ConfirmAction::RetryEditOpen {
                unit,
                version,
                page,
            } = c.action
            {
                self.open_page_editor_readonly(&unit, &version, page);
            }
            return None;
        }
        if confirmed {
            match c.action {
                ConfirmAction::Acknowledge => {}
                ConfirmAction::RetryEditOpen {
                    unit,
                    version,
                    page,
                } => {
                    self.open_page_editor(&unit, &version, page);
                }
                ConfirmAction::PurgeTrash(id) => self.trash_purge(&id),
                ConfirmAction::PurgeTrashMany(ids) => {
                    let mut ok = 0usize;
                    let mut org_blocked = 0usize;
                    let mut failed: Vec<(String, String)> = Vec::new();
                    for id in &ids {
                        // Same org-row gate as the batch restore.
                        if self.trash_row_is_org(id) && !self.org_online() {
                            org_blocked += 1;
                            continue;
                        }
                        // Failures are collected, not
                        // swallowed: the report below names
                        // the kept rows and their reason
                        // categories (trash-delete diagnosis
                        // 2026-12-03 — a bare success count
                        // made pin-guard and permission
                        // refusals read as "deleted, then
                        // back again").
                        match self.call_work(
                            "POST",
                            &format!("/v1/trash/{id}/purge"),
                            Some(json!({})),
                        ) {
                            Ok(_) => ok += 1,
                            Err(e) => failed.push((self.trash_row_title(id), e)),
                        }
                    }
                    self.msg = format!("{} {} {}", tr("已彻底删除"), ok, tr("项"));
                    if org_blocked > 0 {
                        self.msg +=
                            &format!("；{org_blocked} 项组织内容需要连接服务器后才能彻底删除");
                    }
                    if !failed.is_empty() {
                        let names: Vec<String> = failed
                            .iter()
                            .map(|(t, _)| t.clone())
                            .filter(|t| !t.is_empty())
                            .collect();
                        if names.len() == failed.len() && failed.len() <= 3 {
                            let quoted: Vec<String> =
                                names.iter().map(|t| format!("《{t}》")).collect();
                            self.msg += &format!(
                                "；{} 项未能删除，仍保留在回收站中：{}（{}）",
                                failed.len(),
                                quoted.join("、"),
                                Self::purge_fail_summary(&failed)
                            );
                        } else {
                            self.msg += &format!(
                                "；{} 项未能删除，仍保留在回收站中（{}）",
                                failed.len(),
                                Self::purge_fail_summary(&failed)
                            );
                        }
                    }
                    if let TrashFrame::List(ls) = self.trash.stack.top_mut() {
                        ls.selected.clear();
                    }
                    self.trash.loaded = false;
                    // Phase-1 (design §3.1 point 22): no wall
                    // refresh — purged rows were already absent
                    // from every wall (same reasoning as
                    // trash_purge, delete-freeze round 2); the
                    // Trash mark is the bin's own bookkeeping.
                    self.changed(Change::Trash);
                }
                ConfirmAction::ShutdownServer(i) => {
                    self.do_shutdown_server(i);
                }
                ConfirmAction::EmptyTrash => {
                    // F6: rows merged from the server (marked
                    // "org" at load) are not the local face's to
                    // purge-all — purge them individually through
                    // REST so the merged list really empties. In
                    // REST-fallback mode (no local library) the
                    // purge-all below already hit the server and
                    // no row carries the mark.
                    let org_ids: Vec<String> = if self.local.is_some() {
                        self.trash
                            .items
                            .iter()
                            .filter(|x| {
                                x.get("org").and_then(|v| v.as_bool()) == Some(true)
                            })
                            .map(|x| s(x, "id"))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    match self.call_work("POST", "/v1/trash/purge-all", Some(json!({}))) {
                        Ok(v) => {
                            // Read back what purge-all actually
                            // did: both faces now return the
                            // rows they kept, by name and reason
                            // (pin guard locally, permission
                            // gate on the server). The bin is
                            // announced empty only when nothing
                            // stayed (trash-delete diagnosis
                            // 2026-12-03 — the old code took
                            // Ok for an empty bin and the kept
                            // rows silently reappeared on the
                            // next load).
                            let mut purged = v
                                .get("purged")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(0) as usize;
                            let mut failed: Vec<(String, String)> = v
                                .get("failed")
                                .and_then(|x| x.as_array())
                                .map(|arr| {
                                    arr.iter()
                                        .map(|f| (s(f, "title"), s(f, "error")))
                                        .collect()
                                })
                                .unwrap_or_default();
                            // Offline, an org row cannot be
                            // purged at all: count it as kept
                            // (it needs a connection) instead of
                            // burning one connect timeout per
                            // row on REST calls whose errors
                            // were swallowed while the bin
                            // claimed to be empty (user ruling
                            // 2026-11-30). Online, a failed
                            // REST purge keeps its real error —
                            // a 403 is reported as permission,
                            // never folded into the connection
                            // bucket (trash-delete diagnosis
                            // 2026-12-03).
                            // P4 sync-registered: the org-row
                            // purges stay in this synchronous
                            // composition — the local and REST
                            // verdicts merge into the one
                            // summary below; registered in the
                            // P4 report.
                            for id in &org_ids {
                                if !self.org_online() {
                                    failed.push((
                                        self.trash_row_title(id),
                                        "服务器不可达".to_string(),
                                    ));
                                    continue;
                                }
                                match self.call(
                                    "POST",
                                    &format!("/v1/trash/{id}/purge"),
                                    Some(json!({})),
                                ) {
                                    Ok(_) => purged += 1,
                                    Err(e) => {
                                        failed.push((self.trash_row_title(id), e))
                                    }
                                }
                            }
                            self.msg = if failed.is_empty() {
                                "已清空回收站".into()
                            } else {
                                format!(
                                    "已彻底删除 {purged} 项；{} 项未能删除，仍保留在回收站中（{}）",
                                    failed.len(),
                                    Self::purge_fail_summary(&failed)
                                )
                            };
                            self.trash.stack = NavStack::new(TrashFrame::List(TrashListState {
                                filter: 0,
                                selected: Default::default(),
                            }));
                            self.trash.loaded = false;
                            // Phase-1 (design §3.1 point 23): the
                            // per-row REST purges above are the
                            // operation itself (phase-3 territory);
                            // only the trailing refresh is replaced
                            // (no wall refresh — every purged row
                            // was already absent from the walls,
                            // delete-freeze round 2).
                            self.changed(Change::Trash);
                        }
                        Err(e) => self.msg = format!("清空失败：{e}"),
                    }
                }
                ConfirmAction::AcceptRescue(path) => {
                    // Registration only (see the variant): the
                    // switch executes at the next launch's
                    // library resolution, which re-validates
                    // the candidate against the current library
                    // before touching a byte.
                    let mut b = local_store::read_bootstrap();
                    b.pending_rescue = Some(path.to_string_lossy().into_owned());
                    local_store::write_bootstrap(&b);
                    self.msg = format!(
                        "已登记：下次启动时切换到旧库 {}，当前库会被完整保留，不会删除",
                        path.display()
                    );
                }
                ConfirmAction::DeleteOldLibrary(path) => {
                    // Execution-time revalidation (audit P2): the
                    // prompt is a non-modal window that may have
                    // sat open while the user changed the data
                    // directory — never delete the directory the
                    // client is using NOW, and never delete a
                    // directory that no longer probes as a library.
                    let current = self
                        .local
                        .as_ref()
                        .map(|l| l.root.clone())
                        .unwrap_or_else(local_store::library_dir);
                    let configured = local_store::read_bootstrap()
                        .data_dir
                        .map(std::path::PathBuf::from);
                    if path == current
                        || configured.as_deref() == Some(path.as_path())
                        || current.starts_with(&path)
                    {
                        self.say("已取消删除：该目录是当前正在使用的数据目录");
                    } else if local_store::probe_library(&path).is_none() {
                        self.say(
                            "已取消删除：该目录已不是可识别的启幕库（可能已被移动或改作他用）",
                        );
                    } else {
                        match std::fs::remove_dir_all(&path) {
                            Ok(()) => {
                                self.say(format!("旧库已删除：{}", path.display()));
                            }
                            Err(e) => {
                                self.say(format!(
                                    "旧库删除失败（{e}），旧库仍保留在：{}",
                                    path.display()
                                ));
                            }
                        }
                    }
                }
                ConfirmAction::DiscardPageEdit => {
                    if let Some(pos) = self
                        .overlays
                        .iter()
                        .rposition(|o| matches!(o, Overlay::PageEdit(_)))
                    {
                        // Discarding the editor releases its
                        // page edit lock too (phase 1) — the
                        // removed state carries the key.
                        let removed = self.overlays.remove(pos);
                        if let Overlay::PageEdit(pe) = &removed {
                            if let Some(key) = &pe.lock_key {
                                let vid = pe.version_id.clone();
                                let key = key.clone();
                                self.release_edit_lock(&vid, &key);
                            }
                        }
                        if let Some(ctx) = &self.egui_ctx {
                            if let Overlay::PageEdit(pe) = &removed {
                                // #106 Context isolation: same
                                // close-boundary restore as the
                                // back/Esc path.
                                pe.restore_host_ctx(ctx);
                            }
                            hosted_show::HostedShow::restore_host_ui(ctx);
                        }
                    }
                }
                ConfirmAction::DiscardDeckReorder => {
                    // The deck frame is still on top (the guard
                    // never pops it while the prompt is up);
                    // back_from_showroom_detail re-checks that
                    // before popping.
                    self.back_from_showroom_detail();
                }
                ConfirmAction::MovePageBinding(req) => self.apply_page_binding(req),
                ConfirmAction::PdfRasterFallback { deck, form, page, stem } => {
                    // Audit2 E-L5: raster-export the deck bytes
                    // captured when the TextLoss warning was raised.
                    // The old handler re-ran the whole local export
                    // against the CURRENT library, so a deck edited
                    // (or replaced) between the warning and the
                    // click was exported instead of the one the user
                    // accepted the warning for.
                    match local_render::export_pdf(&deck, &form, page, false) {
                        Ok(bytes) => {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name(format!("{stem}.pdf"))
                                .save_file()
                            {
                                self.msg = match std::fs::write(path, bytes) {
                                    Ok(()) => "已保存（纯图片版：文字不可搜索、复制）".into(),
                                    Err(e) => format!("保存 PDF 失败：{e}"),
                                };
                            }
                        }
                        Err(local_render::PdfFail::TextLoss { count, sample }) => {
                            self.msg = format!(
                                "导出 PDF 失败：{count} 个字没有覆盖字体（首个：{sample}），纯图片导出也保留不了这些文字，已取消导出"
                            );
                        }
                        Err(local_render::PdfFail::Other(e)) => {
                            self.msg = format!("导出 PDF 失败：{e}");
                        }
                    }
                }
            }
            return None;
        }
        Some(Overlay::Confirm(c))
    }

    /// About dialog: brand logo + name + version (the 帮助 menu's
    /// 关于启幕 used to only flash a toast line).
    fn about_window(&mut self, ui: &mut egui::Ui) {
        if !self.about_open {
            return;
        }
        let mut open = true;
        egui::Window::new("关于启幕")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.vertical_centered(|ui| {
                    self.logo_ui(ui, 64.0);
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("启幕")
                            .strong()
                            .size(22.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · v{}",
                            tr("PPT 内容管理与更新系统"),
                            env!("CARGO_PKG_VERSION")
                        ))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                });
            });
        if !open {
            self.about_open = false;
        }
    }

}

/// Append one line to the startup log under ~/.qimu (best effort: a
/// logging failure must never take the app down with it). The GUI
/// subsystem has no console, so without this file a startup failure is
/// a silent vanish ("闪一下就没") with zero evidence left behind.
/// Phase-1 measurement switch (design §4.1): every perf
/// instrumentation point in the client (M1–M5) hangs off this one
/// flag — `QIMU_PERF_LOG=1` writes to `client-perf.log` in the
/// qimu home; unset/anything else is off and costs one cached
/// flag read per call site.
pub(crate) fn perf_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("QIMU_PERF_LOG")
            .map(|v| v == "1")
            .unwrap_or(false)
    })
}

/// Append one line to the perf log (no-op when the switch is
/// off). Same home and line shape as `startup_log`, separate
/// file so metric extraction never wades through launch noise.
pub(crate) fn perf_log(msg: &str) {
    if !perf_enabled() {
        return;
    }
    perf_header_once();
    perf_append(msg);
}

/// P4: one header line per process, written at the perf log's
/// first use — the build stamp (build.rs injects QIMU_BUILD_SHA
/// from the CI GITHUB_SHA or a local git HEAD; "unknown" when
/// neither answered) plus the crate version, so a log file can
/// be aligned with the package that produced it. The file
/// appends across runs, so each run's segment opens with its
/// own header.
fn perf_header_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        perf_append(&format!(
            "perf build={} version={}",
            option_env!("QIMU_BUILD_SHA").unwrap_or("unknown"),
            env!("CARGO_PKG_VERSION")
        ));
    });
}

fn perf_append(msg: &str) {
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{secs}] {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("client-perf.log"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

thread_local! {
    /// M3 REST counters for the calling thread: (call count,
    /// total ms). The UI thread's refresh summaries diff two
    /// snapshots; worker threads accumulate into their own cells
    /// and never pollute a UI-thread summary.
    static REST_STAT: std::cell::Cell<(u64, u128)> = std::cell::Cell::new((0, 0));
}

fn perf_rest_note(ms: u128) {
    REST_STAT.with(|c| {
        let (n, t) = c.get();
        c.set((n + 1, t + ms));
    });
}

fn perf_rest_snapshot() -> (u64, u128) {
    REST_STAT.with(|c| c.get())
}

/// The `refresh <kind> …` summary line (design §4.1 M3/M4):
/// REST calls and REST wait inside one refresh_all / apply_dirty
/// pass, plus the pass's total wall time and — for apply_dirty —
/// the per-slice breakdown.
fn perf_refresh_summary(
    kind: &str,
    start: std::time::Instant,
    before: (u64, u128),
    slices: &[String],
) {
    if !perf_enabled() {
        return;
    }
    let (n, t) = perf_rest_snapshot();
    let mut line = format!(
        "refresh {kind} rest_count={} rest_ms={} total_ms={}",
        n.saturating_sub(before.0),
        t.saturating_sub(before.1),
        start.elapsed().as_millis()
    );
    if !slices.is_empty() {
        line += &format!(" slices={}", slices.join(","));
    }
    perf_log(&line);
}

/// M5 frame timer: logs `frame <ms>` on drop when the frame
/// exceeded 50ms, so slow frames can be aligned by timestamp
/// with the M1–M4 lines that caused them. P4: the line also
/// carries the foreground surface the frame rendered
/// (`view`/`zone`, captured at frame start in App::ui), so a
/// run of slow frames can be attributed to a page instead of
/// standing unexplained. The tags are two static strings —
/// no allocation, no formatting — and when the perf switch
/// is off nothing is captured or measured at all.
struct PerfFrame {
    start: std::time::Instant,
    view: &'static str,
    zone: &'static str,
}

impl PerfFrame {
    fn new(view: &'static str, zone: &'static str) -> Self {
        Self {
            start: std::time::Instant::now(),
            view,
            zone,
        }
    }
}

impl Drop for PerfFrame {
    fn drop(&mut self) {
        if !perf_enabled() {
            return;
        }
        let ms = self.start.elapsed().as_millis();
        if ms > 50 {
            perf_log(&format!(
                "frame {ms}ms view={} zone={}",
                self.view, self.zone
            ));
        }
    }
}

/// Phase-1 gray switch (design §5.2): `QIMU_REFRESH_V2=0`
/// turns the event machinery off — `changed`/`changed_now`
/// then fall back to the legacy `refresh_all()` at their single
/// shared entry, never at the migration call sites. Missing =
/// on.
fn refresh_v2_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("QIMU_REFRESH_V2")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// #106 post-first-frame hang (present-path diagnosis): the
/// client ships the glow backend only, and eframe fixes the swap
/// interval from `glow_options.vsync` when the surface is created
/// — on Windows that is SwapInterval::Wait(1), so every frame
/// ends with the UI thread blocked inside swap_buffers waiting
/// for a vblank. When the GL context is served by a
/// virtual/software stack (a virtual display adapter enumerated
/// first, no hardware GL driver in the process), that vblank may
/// never arrive: the window goes Not Responding (WER AppHang)
/// with all of the client's own work long finished. Two
/// defences, both decided in main() before run_native — the
/// surface does not exist yet at that point, and eframe exposes
/// no runtime swap-interval handle, so a same-run switch is not
/// possible without forking eframe:
///
/// * `QIMU_NO_VSYNC=1` — manual off switch, for on-site A/B.
/// * Auto-degrade: `log_gl_identity` (App::new, context exists)
///   reads GL_RENDERER; a software/virtual stack drops a flag
///   file, and from the NEXT launch on main() builds the surface
///   with vsync off. The flag self-clears when a later launch
///   sees a hardware renderer again (e.g. the virtual adapter
///   was disabled).
///
/// The marker list is deliberately conservative — substrings
/// that only ever appear in software/virtual GL renderer
/// strings, never in hardware ones (ANGLE strings name the real
/// adapter): llvmpipe (Mesa software rasterizer), SwiftShader
/// (software GL/Vulkan), "Software" (generic software
/// rasterizers), "Microsoft Basic Render" (the basic display
/// driver), "GDI Generic" (the legacy generic implementation),
/// "Virtual" / "GameViewer" (virtual display adapters — the
/// GameViewer virtual monitor enumerated first on the incident
/// machine).
const GL_SOFTWARE_MARKERS: &[&str] = &[
    "llvmpipe",
    "swiftshader",
    "software",
    "microsoft basic render",
    "gdi generic",
    "virtual",
    "gameviewer",
];

fn gl_renderer_is_software(renderer: &str) -> bool {
    let lower = renderer.to_lowercase();
    GL_SOFTWARE_MARKERS.iter().any(|m| lower.contains(m))
}

fn gl_vsync_flag_path() -> std::path::PathBuf {
    qimu_home().join("gl-vsync-off.flag")
}

/// The vsync decision for this launch: (enabled, reason). main()
/// logs it on every launch, so a field report shows which of the
/// three roads was taken: `env` (QIMU_NO_VSYNC=1),
/// `software-renderer` (auto-degrade flag from an earlier
/// detection) or `default`.
fn gl_vsync_decision() -> (bool, &'static str) {
    if std::env::var("QIMU_NO_VSYNC")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        (false, "env")
    } else if gl_vsync_flag_path().exists() {
        (false, "software-renderer")
    } else {
        (true, "default")
    }
}

/// One-shot GL identity probe (#106 present-path diagnosis): the
/// log bridge drops the framework's debug-level GL lines, so
/// read the three strings directly into the startup log — one
/// field launch then tells us whose GL stack serves the
/// context. Also maintains the vsync auto-degrade flag (see
/// gl_vsync_decision). Read-only with respect to the context; a
/// missing context just logs `unavailable` and changes nothing.
fn log_gl_identity(cc: &eframe::CreationContext<'_>) {
    let Some(gl) = cc.gl.as_ref() else {
        startup_log("gl renderer=unavailable vendor=unavailable version=unavailable");
        return;
    };
    // Same call shape as egui_glow's own Painter::new debug read
    // (the trait import is function-local: the crate root's items
    // are glob-imported by sibling modules).
    use eframe::glow::HasContext as _;
    let (renderer, vendor, version) = unsafe {
        (
            gl.get_parameter_string(eframe::glow::RENDERER),
            gl.get_parameter_string(eframe::glow::VENDOR),
            gl.get_parameter_string(eframe::glow::VERSION),
        )
    };
    startup_log(&format!(
        "gl renderer={renderer} vendor={vendor} version={version}"
    ));
    let flag = gl_vsync_flag_path();
    if gl_renderer_is_software(&renderer) {
        // Arm the flag only when this launch actually ran with
        // vsync on — under `env` the off state is a deliberate
        // one-off experiment and must not turn persistent, and
        // under an existing flag there is nothing to change.
        let (vsync_on, _) = gl_vsync_decision();
        if vsync_on {
            let _ = std::fs::write(&flag, format!("{renderer}\n"));
            startup_log(
                "gl software/virtual renderer detected; vsync auto-off applies from next start",
            );
        }
    } else if flag.exists() {
        let _ = std::fs::remove_file(&flag);
        startup_log("gl hardware renderer detected; vsync auto-off flag cleared");
    }
}

fn startup_log(msg: &str) {
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    // Audit2 F-N6: the log used to grow without bound (one line per
    // launch plus one per panic, forever). Rotate once past ~1 MB,
    // keeping a single previous generation.
    let log_path = dir.join("client-startup.log");
    if std::fs::metadata(&log_path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&log_path, dir.join("client-startup.log.1"));
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{secs}] {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("client-startup.log"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

/// Bridge for the forks' `log` facade: epaint / deckcraft report
/// recoverable problems through `log` — e.g. epaint skipping an
/// unparseable font face instead of panicking (the #106 hardening)
/// — but the client installs no logger, so those records used to
/// vanish. Error-level records are forwarded to the startup log,
/// which is always written. Installed once from `main`.
fn install_log_bridge() {
    struct StartupLogBridge;
    impl log::Log for StartupLogBridge {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Error
        }
        fn log(&self, record: &log::Record<'_>) {
            if self.enabled(record.metadata()) {
                startup_log(&format!(
                    "LOG {} {}: {}",
                    record.level(),
                    record.target(),
                    record.args()
                ));
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: StartupLogBridge = StartupLogBridge;
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Error);
}

/// Route panics into the startup log before the default hook runs, so
/// a startup panic leaves a diagnosable trace instead of just a flash.
fn install_panic_logger() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        startup_log(&format!("PANIC: {info}"));
        default_hook(info);
    }));
}

/// The brand logo as the OS window / taskbar icon, decoded from
/// the same embedded asset the shell renders (assets/logo.png.b64).
fn app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(*LOGO_PNG).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn main() {
    install_panic_logger();
    install_log_bridge();
    if perf_enabled() {
        // #106 black box: let the deckcraft fork report editor stage
        // markers into the perf log (gate in hosted_show).
        hosted_show::install_bb_trace();
    }
    startup_log("qimu-client starting");
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0])
        .with_title("启幕 · PPT 管理器");
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let (gl_vsync, gl_vsync_reason) = gl_vsync_decision();
    startup_log(&format!(
        "gl vsync={} reason={gl_vsync_reason}",
        if gl_vsync { "on" } else { "off" }
    ));
    let options = eframe::NativeOptions {
        system_font_fallback: false, // The client installs and seeds its own provider.
        // The app's own Ctrl+X/C/V chord handlers (deck_bar.rs)
        // scan Event::Key; with clipboard translation alone the
        // press never reaches the queue as a key event and the
        // chords are dead on Windows. Dual delivery keeps
        // TextEdit's clipboard events working (the handlers stand
        // down while a widget holds focus).
        clipboard_shortcuts_emit_key_events: true,
        // #106 present-path hang: see gl_vsync_decision — on a
        // virtual/software GL stack the default Wait(1) swap can
        // block the UI thread indefinitely waiting for a vblank.
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: gl_vsync,
            ..Default::default()
        },
        viewport,
        ..Default::default()
    };
    let run_result = eframe::run_native("启幕", options, Box::new(|cc| Ok(Box::new(App::new(cc)))));
    // Async L0: the TM runtime outlives no frame — shut it
    // down in an orderly, bounded way now that the UI loop has
    // ended, whichever way it ended.
    remote::shutdown_runtime();
    match run_result {
        Ok(()) => startup_log("qimu-client exited normally"),
        Err(e) => {
            // Previously main returned this Err and the process died
            // silently (no console under the Windows GUI subsystem).
            // Leave a log line and tell the user what happened.
            startup_log(&format!("run_native error: {e:?}"));
            let log_path = qimu_home().join("client-startup.log");
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("启幕启动失败")
                .set_description(format!(
                    "图形界面初始化失败：{e}\n\n详细信息已写入日志：{}",
                    log_path.display()
                ))
                .show();
        }
    }
}

#[cfg(test)]
mod insert_order_tests {
    use super::*;

    fn pick(unit_id: &str) -> InsertPick {
        InsertPick {
            unit_id: unit_id.into(),
            rendition_id: format!("rendition-{unit_id}"),
            version_id: format!("version-{unit_id}"),
            semver: "1.0.0".into(),
        }
    }

    #[test]
    fn selection_keeps_click_order_and_deselects() {
        let mut selected = Vec::new();
        for id in ["a", "b", "a", "c"] {
            toggle_insert_pick(&mut selected, pick(id));
        }
        assert_eq!(
            selected,
            vec![pick("b"), pick("c")],
            "reselection must append, while cancellation removes only the clicked item"
        );
    }

    #[test]
    fn dragging_moves_a_card_before_the_target() {
        let mut state = InsertOrderState::new(vec![pick("a"), pick("b"), pick("c")]);
        // Forwards: a lands immediately before c (the card at `before`).
        state.move_card(0, 2);
        assert_eq!(state.picks(), vec![pick("b"), pick("a"), pick("c")]);
        // Backwards: c lands immediately before a. `move_card` takes the
        // dragged card's stable id and the index it drops *before*, so a
        // backwards drag lands at `before`, not after it — the old
        // expectation here ([c, b, a]) described dropping c at the very
        // front, which is a different target index.
        state.move_card(2, 1);
        assert_eq!(state.picks(), vec![pick("b"), pick("c"), pick("a")]);
        // To the very front.
        state.move_card(2, 0);
        assert_eq!(state.picks(), vec![pick("c"), pick("b"), pick("a")]);
        // Dropping onto the slot the card already sits in is a no-op,
        // not a shift.
        state.move_card(2, 1);
        assert_eq!(state.picks(), vec![pick("c"), pick("b"), pick("a")]);
    }
}

#[cfg(test)]
mod i18n_tests {
    use super::*;

    #[test]
    fn catalogs_parse_and_switch() {
        let (i18n, _problems) = craft_i18n::I18n::new(&I18N_EMBEDDED, &["zh-hans", "en-us"]);
        assert!(
            i18n.check_all().is_empty(),
            "catalog problems: {:?}",
            i18n.check_all()
        );
        let zh = i18n.from_code("zh-hans").expect("zh-hans offered");
        let en = i18n.from_code("en-us").expect("en-us offered");
        // Default locale is the identity: UI text renders verbatim.
        assert_eq!(i18n.t(zh, "演示厅"), "演示厅");
        assert_eq!(i18n.t(zh, "离线缓存策略"), "离线缓存策略");
        // The switch point: the same source string renders in English.
        assert_eq!(i18n.t(en, "演示厅"), "Showroom");
        assert_eq!(i18n.t(en, "设置"), "Settings");
        // Unrouted strings fall back to the source in every locale.
        assert_eq!(i18n.t(en, "组装工作台"), "组装工作台");
        // Placeholder templates substitute through craft_i18n::fmt.
        assert_eq!(
            craft_i18n::fmt(i18n.t(en, "服务器：{name}"), &[("name", "nas-01")]),
            "Server: nas-01"
        );
        assert_eq!(
            craft_i18n::fmt(i18n.t(zh, "服务器：{name}"), &[("name", "nas-01")]),
            "服务器：nas-01"
        );
    }
}

#[cfg(test)]
mod cache_crypto_tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_round_trip() {
        let key = [7u8; 32];
        let plain = b"PK\x03\x04 fake pptx bytes for round trip";
        let enc = encrypt_bytes(&key, plain).expect("encrypt");
        assert_ne!(&enc[12..], &plain[..]);
        let back = decrypt_bytes(&key, &enc).expect("decrypt");
        assert_eq!(back, plain.to_vec());
        let wrong = [8u8; 32];
        assert!(decrypt_bytes(&wrong, &enc).is_none());
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn app_theme_overrides_system_theme_for_text_and_controls() {
        let ctx = egui::Context::default();
        for (light, theme, system_theme, foreground) in [
            (
                false,
                egui::Theme::Dark,
                egui::Theme::Light,
                egui::Color32::WHITE,
            ),
            (
                true,
                egui::Theme::Light,
                egui::Theme::Dark,
                egui::Color32::BLACK,
            ),
            (
                false,
                egui::Theme::Dark,
                egui::Theme::Light,
                egui::Color32::WHITE,
            ),
        ] {
            LIGHT_THEME.set(light);
            apply_modern_style(&ctx);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    system_theme: Some(system_theme),
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(ui.ctx().theme(), theme);
                    assert_eq!(palette_color(ICON_TINT), foreground);
                    assert_eq!(ui.visuals().override_text_color, Some(foreground));
                    assert_eq!(ui.visuals().widgets.hovered.fg_stroke.color, foreground);
                    assert_eq!(ui.visuals().weak_text_color(), palette_color(TEXT_FAINT));
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    #[ignore = "requires installed Latin and Simplified Chinese system fonts"]
    fn system_fonts_render_chinese_and_latin() {
        let ctx = egui::Context::default();
        install_system_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    let primary = &fonts.definitions().families[&family][0];
                    assert!(primary.starts_with("system"), "primary font: {primary}");
                    let id = egui::FontId::new(13.5, family);
                    assert!(fonts.has_glyphs(&id, "启幕 · Showroom"));
                }
            });
        });
        output.textures_delta.clear();
    }
}
