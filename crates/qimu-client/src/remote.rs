//! 远程任务域（远程调用全面异步化 L0 地基，DESIGN
//! ~/workspace/qimu-async/DESIGN.md §2）：统一任务管理器
//! TaskManager —— 进程级单一 Tokio Runtime + reqwest 引擎
//! （用户 2026-12-03 选型裁定：甲）、RemoteEvent 通道回填、
//! 双层代次防过期（会话代次 + 槽位 token）、GET 合流、按资源
//! 写串行。旧 ureq 同步管线（http.rs）原样保留，P4 才清理；
//! 本模块只新增，不删旧。
//!
//! 分工红线（DESIGN §2.1/§2.5）：发起判定永远在 UI 线程的
//! 发起点（未登录零访问、退避门、架构墙谓词都在这里过）；
//! 工人只执行、只回传 CallFail 种类；可达性闩与退避梯只许
//! UI 线程在回填点喂养（`knocked` 标记哪次任务真的敲了门）。

use super::*;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::time::{Duration, Instant};

// ----------------------------------------------------------------
// Slot state (DESIGN §2.1)
// ----------------------------------------------------------------

/// One asynchronous call's slot state: it lives on the
/// consuming surface (a page, a dialog, a wall), never in a
/// global table — when the surface dies, the slot and any late
/// result die with it. `Ready` is the fill-in's hand-off: the
/// surface takes the value out and resets to `Idle`.
pub(super) enum CallState<T> {
    Idle,
    Pending { token: u64, started: Instant },
    Ready(T),
    Failed { err: CallFail, retry: Option<RetrySpec> },
}

impl<T> Default for CallState<T> {
    fn default() -> Self {
        CallState::Idle
    }
}

/// The re-submission shape a failed slot may offer (DESIGN
/// §2.4): the surface can hang a manual retry entry on it.
/// Writes are never auto-retried (decision 2 of the design's
/// ruling list) — a spec exists for the manual entry only.
pub(super) struct RetrySpec {
    pub(super) method: String,
    pub(super) path: String,
}

// ----------------------------------------------------------------
// Routing snapshot & requests (DESIGN §2.1)
// ----------------------------------------------------------------

/// The routing snapshot captured at submission time on the UI
/// thread: the request executes under the identity of the
/// moment it was submitted, and its result is validated
/// against the session generation before it may land — a
/// result that arrives after a logout / server switch /
/// anonymous re-entry is void (DESIGN §2.3, the cross-account
/// hard line).
#[derive(Clone)]
pub(super) struct RouteSnap {
    pub(super) local: Option<std::sync::Arc<local_store::LocalStore>>,
    pub(super) server: String,
    pub(super) token: Option<String>,
    pub(super) session_gen: u64,
    /// The org-transport cooldown state, read by the UI thread
    /// at submission (`org_cooldown_active()`): the backoff
    /// gate is consulted at the worker seat's knock point
    /// (exec_work_once), never at submission — see the gate
    /// comment there (gate relocation, 2026-12-04, audit
    /// violation V1). Chain submissions clear the flag on
    /// their snapshot (chains are gateless, P3 discipline).
    pub(super) cooldown_active: bool,
}

/// What a TM task executes on the worker.
pub(super) enum CallReq {
    /// Pure REST through the reqwest engine.
    Rest {
        method: String,
        path: String,
        body: Option<Value>,
    },
    /// `call_work` semantics on the worker: local dispatch
    /// first, REST fallback — the `work_call_thread` body with
    /// its engine swapped (and, like it, never touching the
    /// reachability latch, which is UI-thread state).
    Work {
        method: String,
        path: String,
        body: Option<Value>,
    },
    /// A strict-order chain of Work legs (async P3): the legs
    /// run one after another on the worker, in submission
    /// order — never concurrently. Each leg's verdict is
    /// recorded in the report (`{"steps":[{"ok":v}|{"err":s}]}`,
    /// holding ONLY the legs that actually ran, in order); a
    /// leg marked `cont` records its failure and the chain
    /// proceeds (the AttemptAll arms), any other leg's failure
    /// stops the chain at that leg (the `?` arms). The fill-in
    /// replays the surface's post-chain code against the
    /// report, so the surface's own failure bookkeeping —
    /// which error is spoken, which state advances — stays
    /// exactly the synchronous chain's.
    WorkChain {
        steps: Vec<ChainStep>,
    },
    /// The language-switch application pipeline (async P3):
    /// one Work POST of the whole batch to /v1/lang-resolve,
    /// then one Work GET per distinct bound home unit the
    /// resolution names. The report is
    /// `{"resolve": v, "units": {unit_id: payload}}` — a unit
    /// whose GET failed is simply absent from the map (the
    /// index fill-in reads absence as its synchronous
    /// `unwrap_or(Null)`, the deck fill-in as its skip). A
    /// failed resolve leg fails the whole task, exactly as
    /// the synchronous seat's first `?` did.
    LangApply {
        target: String,
        items: Value,
        /// Published-face mode (showroom line, user model
        /// 2026-12-04 01:01/01:04): a LIVE showroom deck's
        /// submission asks the lang-resolve route for the
        /// published selection (anchor number, else closest,
        /// else the priority-first language as a marked
        /// substitute) and names that priority language for
        /// the fallback step. The index submission and
        /// working-face decks leave both at their defaults
        /// and the route answers with the standing working
        /// resolution, byte for byte.
        published: bool,
        priority_lang: String,
    },
    /// The materialization pipeline (async P3): the
    /// org-copy chain's remote legs (fetch + import/open +
    /// import/group), executed by `org_copy`'s own worker
    /// body; see `org_copy::MatJob` for the stage contract.
    MatPipeline(Box<crate::org_copy::MatJob>),
    /// The showroom cache bundle pull (async P3): the export
    /// POST and the bundle's GET legs, executed by
    /// `showroom_cache`'s own worker body. `gated` snapshots
    /// the backoff gate at submission: while it stands, the
    /// synchronous seat's GET legs would each have been
    /// refused by `call_k`'s gate, so the worker skips them
    /// (the bundle is not built; the export POST — never
    /// gated — still runs).
    CachePull {
        item: Value,
        source: String,
        gated: bool,
    },
    /// A byte-production pipeline (async P3): local assembly
    /// and/or remote fetch legs producing a file's bytes (or
    /// a render verdict over them), executed by `produce`'s
    /// own worker body; the save dialog and the file write
    /// stay on the UI thread in the fill-in.
    Produce(Box<crate::produce::ProduceJob>),
    /// A bare GET against an explicit server address (async
    /// P3): the add-server probe — the address is the one the
    /// user just typed, not the active connection's, so it
    /// cannot ride `Rest` (which executes under the route
    /// snapshot's server). No token rides it: the probe
    /// endpoints are the unauthenticated identity faces
    /// `fetch_server_name` reads.
    Probe {
        server: String,
        path: String,
    },
}

/// One leg of a `CallReq::WorkChain` (async P3).
#[derive(Clone)]
pub(super) struct ChainStep {
    pub(super) method: String,
    pub(super) path: String,
    pub(super) body: Option<Value>,
    /// Record a failure and proceed to the next leg (the
    /// AttemptAll arms); `false` stops the chain at this
    /// leg's failure (the `?` arms).
    pub(super) cont: bool,
}

// ----------------------------------------------------------------
// Events (DESIGN §2.2)
// ----------------------------------------------------------------

/// Which business surface a completion belongs to. The drain
/// dispatches on this to the surface's fill-in handler (its
/// ThenAction — the code that used to sit after the synchronous
/// call), which runs on the UI thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RemoteKind {
    /// messages 拉取 first leg: GET /v1/notifications.
    MessagesPull,
    /// messages 拉取 second leg: the local mirror merge write.
    MessagesMerge,
    // ---- P1-B: surface first reads (DESIGN §1.4 A class) ----
    /// Attachment list for a unit / index (content.rs
    /// `load_attachments`): res_key = the parent id.
    Attachments,
    /// #31 open: the unit detail GET (content.rs
    /// `open_unit_detail_with_stack`): res_key = unit id.
    UnitOpenDetail,
    /// #31 open: the page-bindings GET riding the same open.
    UnitOpenBindings,
    /// #31 reload: the unit detail GET (content.rs
    /// `reload_unit_detail`): res_key = unit id.
    UnitReloadDetail,
    /// #31 reload: the page-bindings GET riding the reload.
    UnitReloadBindings,
    /// #20.1.1 open: the index detail GET (index/detail.rs
    /// `open_index_detail_as`): res_key = index id.
    IndexOpenDetail,
    /// #20.1.1 reload: the same GET, keep-standing fill-in
    /// (`load_index_detail`).
    IndexLoadDetail,
    /// #20.1.1 branch switch: the detail GET for the new
    /// branch (`change_index_branch`).
    IndexBranchDetail,
    /// #20.1.1 related load: one entry unit's detail GET
    /// (version prefetch): res_key = "{index_id}:{unit_id}".
    IndexRelatedUnit,
    /// #20.1.1 related load: the branch commits GET:
    /// res_key = index id.
    IndexCommits,
    /// #20.1.1 related load: the exports list GET:
    /// res_key = index id.
    IndexExports,
    /// #20.1.1 language probe: one language's lang-resolve
    /// harvest POST (`refresh_lang_switch`): res_key =
    /// "{probe_seq}:{lang_code}".
    LangProbe,
    /// Showroom deck open: the source index GET that backs a
    /// deck whose item payload carries no pages
    /// (`push_showroom_deck`): res_key = the item id.
    DeckPages,
    /// Showroom deck language probe: the lang-resolve
    /// harvest POST (`probe_deck_lang`): res_key = item id.
    DeckLangProbe,
    /// Products wall: the local product list GET
    /// (`reread_products` first leg).
    ProductsList,
    /// Products wall: the server-dispatched catalog GET
    /// (second leg, only while org-online).
    ProductsDispatched,
    /// Products wall: the product folders GET.
    ProductsFolders,
    /// Product detail open GET (`open_product_detail`):
    /// res_key = product id.
    ProductsDetail,
    /// Product detail language probe: the harvest
    /// lang-resolve over all materials' items
    /// (`probe_product_lang`); res_key = product id.
    ProductLangProbe,
    /// Product detail language apply: one lang-resolve
    /// per ppt material (`pd_lang_switch`); res_key =
    /// "{product id}:{material id}".
    ProductLangApply,
    /// Review records: one leg of `review_records_load`:
    /// res_key = "live" | "rejected" | "sub:rejected" |
    /// "sub:expired".
    ReviewRecords,
    /// Review submission detail: the manifest GET:
    /// res_key = the submission id.
    ReviewManifest,
    /// Settings: the grants list GET (org.rs first read).
    SettingsGrants,
    /// Settings: the grants list GET from the manual
    /// 「刷新授权列表」 button (same fill-in, errors surface).
    SettingsGrantsRefresh,
    /// Settings: the enterprise subscription GET
    /// (enterprise.rs first read).
    SettingsEnterprise,
    /// Settings: the dispatched-product admin catalog GET.
    SettingsPdProducts,
    /// Settings: the product folders GET riding the admin
    /// catalog reload.
    SettingsPdFolders,
    /// Settings: the submissions policy GET (storage.rs
    /// first read).
    SettingsSubmissions,
    /// Settings: the server backup info GET (storage.rs).
    SettingsBackup,
    /// Settings: the AI service settings GET (lang.rs).
    SettingsAi,
    /// Settings: the glossary GET riding the AI section's
    /// first read.
    SettingsGlossary,
    /// Settings: the AI status GET (「刷新状态」 button).
    SettingsAiStatus,
    /// Settings: the LOCAL AI settings GET (lang.rs local
    /// card first read, AI-translation localization
    /// 2026-12-04): rides the WORK route, so the local
    /// dispatcher's own settings/ai arm answers it.
    SettingsAiLocal,
    /// Settings: the LOCAL glossary GET riding the local
    /// card's first read (same localization).
    SettingsGlossaryLocal,
    /// Settings: the company contacts GET (personal.rs
    /// picker first read).
    SettingsOrgContacts,
    /// Settings: the content-language list GET (lang.rs
    /// `lang_mgmt_reload`'s first-read door).
    SettingsLanguages,
    /// Settings: the base-language order GET (lang.rs
    /// base card's first-read door; user ruling
    /// 2026-12-05 01:37).
    SettingsBaseLanguages,
    /// Settings: the server object-storage settings GET
    /// (settings_ui/objstore.rs first read).
    SettingsStorage,
    /// Settings: the object-storage connectivity probe
    /// POST (objstore.rs): a write-lane POST whose report
    /// value lands in the settings fill-in beside the
    /// storage GET's.
    SettingsStorageTest,
    /// Settings: the object-storage full-migration start
    /// POST (objstore.rs): kicks the server-side job; the
    /// status payload it returns lands beside the storage
    /// GET's fill-in.
    SettingsStorageMigrationStart,
    /// Settings: the object-storage full-migration status
    /// GET (objstore.rs): the section's first read and,
    /// while a job runs, its poll — the payload is the
    /// job's own counters from the server, never a
    /// client-side estimate.
    SettingsStorageMigration,
    // ---- Refresh sweep slices (async P1-A, DESIGN §5-P1):
    // one kind per `reread_*` / table slice of refresh.rs;
    // their fill-ins all live in `App::on_sweep_event`. The
    // per-index kinds carry the index id in their res_key
    // (`index-meta:{id}` / `index-cover:{id}`).
    SweepFolders,
    SweepGroups,
    SweepUnits,
    SweepIndexes,
    SweepOrgTree,
    SweepShowroomLive,
    SweepShowroomPending,
    SweepReviewQueue,
    SweepMySubmissions,
    SweepAssemblies,
    SweepCachePolicy,
    SweepEnterpriseStatus,
    SweepInbox,
    SweepGroupSpaces,
    SweepMyTeams,
    SweepLibrary,
    SweepProfileMe,
    SweepCompanyProfile,
    SweepLanguages,
    SweepAiStatus,
    SweepIndexMeta,
    SweepIndexCover,
    /// Content writes (async P2-A): the #31 publish/insert
    /// chains' legs, one kind per landing shape. Only the
    /// genuinely remote landing rides here — a server-owned
    /// block whose detail was read through REST; held blocks
    /// keep the synchronous local path (see content_detail.rs).
    /// The seed legs chain: their fill-in submits the second
    /// leg on the same unit lane.
    ContentSeedPublish,
    ContentPublishWorking,
    ContentPublishDraftHead,
    ContentSeedInsert,
    ContentInsertAt,
    ContentInsertDragged,
    /// Index submission (async P2-B): the index domain's one
    /// genuinely remote write — `push_index_to_showroom`'s
    /// POST /v1/submissions (real-byte package) or POST
    /// /v1/showroom (reference submission). Both shapes share
    /// one landing: the verdict line in `App::msg`. Rides the
    /// `index:{id}` write lane — submissions for one index
    /// serialize in submission order, other indexes proceed
    /// concurrently.
    IndexSubmit,
    /// Organization / showroom writes (async P2-C): the org
    /// structure, settings, review-adjacent and showroom
    /// surfaces' genuinely remote writes, one generic kind per
    /// channel — the landing shape rides in the fill-in
    /// context (`App::org_write_ctx`, see org_write.rs), the
    /// kind only names the road the write travelled: a pure
    /// REST write (the synchronous seat was `App::call`) or a
    /// local-first work write (`App::call_work`).
    OrgRestWrite,
    OrgWorkWrite,
    /// Review writes (async P2-C): one review decision or a
    /// submission withdrawal on the approval surfaces. The
    /// landing shape rides `App::review_write_ctx` (see
    /// review.rs); the showroom item and the submission are
    /// different resources with different verdict lines, so
    /// they keep separate kinds.
    ReviewShowroomAct,
    ReviewSubmissionAct,
    ReviewWithdraw,
    /// The AI settings save's silent status re-read (async
    /// P2-C): the synchronous save chained a quiet
    /// GET /v1/ai/status whose only effect was refreshing
    /// `App::ai_status` — unlike the 「刷新状态」 button's
    /// read (`SettingsAiStatus`), its landing never speaks.
    SettingsAiStatusSilent,
    /// The push dialog's folder-list re-read after a folder
    /// creation landed (async P2-C): the creation is an
    /// `OrgWorkWrite`; this work GET refreshes the open
    /// dialog's folder rows, its failure swallowed exactly as
    /// the synchronous chain's `if let Ok` swallowed it.
    OrgPushFolders,
    // ---- Pipelines and semantically sensitive chains
    // (async P3, DESIGN §5-P3) ----
    /// Language-switch application, index face
    /// (`apply_lang_switch`): res_key = index id; the flight
    /// token and the application sequence ride the detail
    /// frame's own slot fields.
    LangApplyIndex,
    /// Language-switch application, deck face
    /// (`deck_lang_switch`): res_key = the deck item id; the
    /// flight token and sequence ride the deck state.
    LangApplyDeck,
    /// Undo/redo replay chain (trash/undo.rs): one
    /// `CallReq::WorkChain` per replayed arm; the continuation
    /// rides `App::undo_ctx`.
    UndoChain,
    /// Materialization pipeline (org_copy.rs): res_key = the
    /// showroom item id; the continuations ride
    /// `App::mat_ctx`.
    MatPipeline,
    /// Showroom cache bundle pull (showroom_cache.rs):
    /// res_key = the showroom item id.
    CachePull,
    /// Single showroom PPTX export (showroom.rs
    /// `export_showroom_pptx`'s server/local production):
    /// res_key = the item id; the tail rides `App::produce_ctx`.
    ProduceShowroomPptx,
    /// Single showroom PDF export (`export_showroom_pdf` /
    /// `try_pdf_local` production): res_key = the item id.
    ProduceShowroomPdf,
    /// Index detail-page PPTX export (`export_index_file`):
    /// res_key = the index id.
    ProduceIndexFile,
    /// #20 overview-bar index PPTX export: res_key = index id.
    ProduceIndexBarPptx,
    /// Index PDF export (bar + detail faces share the
    /// producer): res_key = the index id.
    ProduceIndexPdf,
    /// Unit page-selection PPTX export: res_key = "" (the
    /// specs ride the produce context).
    ProduceUnitPagesPptx,
    /// Unit page-selection PDF export.
    ProduceUnitPagesPdf,
    /// Entry-set PPTX export (switched views).
    ProduceEntrySetPptx,
    /// Entry-set PDF export.
    ProduceEntrySetPdf,
    /// One wall batch-export step's production
    /// (deck_bar/export.rs `export_batch_step`): the batch
    /// state itself is the slot — the fill-in writes the file
    /// and advances the batch.
    ProduceBatchStep,
    /// Share-link generation (prototype_dialogs.rs
    /// `generate_share_link`): acquisition + artifact write +
    /// the link-share upload in one pipeline; the landing
    /// rides `App::produce_ctx`.
    ShareLinkGen,
    /// External-open subject acquisition (ext_open.rs): the
    /// bytes land in `App::produce_ctx`'s continuation.
    ShareExtOpen,
    /// True-link claim (prototype_dialogs.rs
    /// `claim_link_and_import`'s remote half): POST claim +
    /// artifact write on the worker; the import runs in the
    /// fill-in.
    LinkClaim,
    /// Share-code / true-link resolve probe (the share-fetch
    /// dialog): a read-only POST through the work channel;
    /// the dialog state rides `App::dialog_ctx`.
    ShareResolve,
    /// Share dialog contacts re-read (the dialog's
    /// `reload_contacts` leg): a plain REST GET whose landing
    /// rewrites the open dialog's contact rows.
    ContactsReread,
    /// Push dialog open (prototype_dialogs.rs
    /// `open_push_dialog`'s push-preview GET): the dialog
    /// construction rides `App::dialog_ctx`.
    PushOpen,
    /// Showroom view constructors (showroom.rs): the index
    /// detail GET behind `build_index_normal`; res_key = the
    /// source index id, the deck item rides the frame state.
    IndexNormalBuild,
    /// Showroom view constructors: the index GET behind
    /// `open_deck_light`; res_key = the item id.
    DeckLightOpen,
    /// Showroom view constructors: the index GET behind
    /// `open_normal_light`; res_key = the item id.
    NormalLightOpen,
    /// Product cache pull (products_ui.rs `pd_cache_product`):
    /// res_key = the product id.
    ProductCache,
    /// Guest wall refresh (session.rs `refresh_guest`): the
    /// live showroom GET for the anonymous surface.
    GuestShowroom,
    /// One cover resolution for the guest/named showroom
    /// walls (session.rs `resolve_showroom_covers`): a plain
    /// GET /v1/indexes/{src}; res_key = the source index id.
    ShowroomCover,
    /// The add-server name probe (session.rs): a `Probe`
    /// request against the typed address; the dialog state
    /// rides `App::dialog_ctx`.
    ServerNameProbe,
}

/// Whether a kind is one of the content-write legs (P2-A):
/// their fill-in context rides `App::content_write_ctx`,
/// keyed by token, and is taken out at the drain's door —
/// before the generation check, so a voided landing still
/// cleans its context up.
pub(super) fn is_content_write_kind(kind: RemoteKind) -> bool {
    matches!(
        kind,
        RemoteKind::ContentSeedPublish
            | RemoteKind::ContentPublishWorking
            | RemoteKind::ContentPublishDraftHead
            | RemoteKind::ContentSeedInsert
            | RemoteKind::ContentInsertAt
            | RemoteKind::ContentInsertDragged
    )
}

/// Whether a kind is the index submission write (P2-B): its
/// fill-in context rides `App::index_submit_ctx`, taken out
/// at the drain's door under the same rule as the content
/// writes (see `is_content_write_kind`).
pub(super) fn is_index_submit_kind(kind: RemoteKind) -> bool {
    matches!(kind, RemoteKind::IndexSubmit)
}

/// Whether a kind is one of the org/showroom writes (P2-C):
/// their fill-in context rides `App::org_write_ctx`, taken
/// out at the drain's door under the same rule as the
/// content writes (see `is_content_write_kind`).
pub(super) fn is_org_write_kind(kind: RemoteKind) -> bool {
    matches!(kind, RemoteKind::OrgRestWrite | RemoteKind::OrgWorkWrite)
}

/// Whether a kind is one of the review writes (P2-C): their
/// fill-in context rides `App::review_write_ctx`, taken out
/// at the drain's door under the same rule.
pub(super) fn is_review_write_kind(kind: RemoteKind) -> bool {
    matches!(
        kind,
        RemoteKind::ReviewShowroomAct
            | RemoteKind::ReviewSubmissionAct
            | RemoteKind::ReviewWithdraw
    )
}

/// Whether a kind is the undo/redo replay chain (P3): its
/// continuation rides `App::undo_ctx`, taken out at the
/// drain's door under the same rule as the other contexts.
pub(super) fn is_undo_kind(kind: RemoteKind) -> bool {
    matches!(kind, RemoteKind::UndoChain)
}

/// Whether a kind is the materialization pipeline (P3): its
/// continuations ride `App::mat_ctx`, same take-out rule.
pub(super) fn is_mat_kind(kind: RemoteKind) -> bool {
    matches!(kind, RemoteKind::MatPipeline)
}

/// Whether a kind is one of the byte-production pipelines
/// (P3): its landing context rides `App::produce_ctx`, same
/// take-out rule.
pub(super) fn is_produce_kind(kind: RemoteKind) -> bool {
    matches!(
        kind,
        RemoteKind::ProduceShowroomPptx
            | RemoteKind::ProduceShowroomPdf
            | RemoteKind::ProduceIndexFile
            | RemoteKind::ProduceIndexBarPptx
            | RemoteKind::ProduceIndexPdf
            | RemoteKind::ProduceUnitPagesPptx
            | RemoteKind::ProduceUnitPagesPdf
            | RemoteKind::ProduceEntrySetPptx
            | RemoteKind::ProduceEntrySetPdf
            | RemoteKind::ProduceBatchStep
            | RemoteKind::ShareLinkGen
            | RemoteKind::ShareExtOpen
            | RemoteKind::LinkClaim
    )
}

/// Whether a kind is one of the dialog pipelines (P3): its
/// landing context rides `App::dialog_ctx`, same take-out
/// rule.
pub(super) fn is_dialog_kind(kind: RemoteKind) -> bool {
    matches!(
        kind,
        RemoteKind::ShareResolve | RemoteKind::PushOpen | RemoteKind::ServerNameProbe
    )
}

/// One landed task result, as dispatched to its surface.
pub(super) struct RemoteEvent {
    pub(super) token: u64,
    pub(super) kind: RemoteKind,
    pub(super) res_key: String,
    pub(super) session_gen: u64,
    /// Whether executing this task actually knocked on the
    /// server (a REST leg ran). Only real knocks feed the
    /// reachability latch at the fill-in point — a locally
    /// answered Work task must not, exactly as `call_work`'s
    /// dispatch-answered path never reaches `call`.
    pub(super) knocked: bool,
    pub(super) outcome: Result<Value, CallFail>,
}

/// How a submission resolved at the submission point itself.
pub(super) enum SubmitResult {
    /// In flight (or attached to an identical in-flight GET);
    /// the surface's slot tracks this token.
    Flight(u64),
    /// The read backoff gate answered at once, without a knock
    /// and without feeding anything (DESIGN §2.5.2) — the same
    /// Transport verdict `call_k`'s gate returns.
    Gated(CallFail),
    /// Refused at the submission point (no active connection —
    /// the zero-access guard of DESIGN §2.5.1).
    Refused(CallFail),
}

/// The both-absent refusal (no local library AND no active
/// connection): a purely local state — nothing was ever going
/// to be knocked — so the verdict is an Http-kind business
/// string in local terms, never the Transport wording
/// ("server unreachable, check your network") that blames the
/// network for a library that simply is not open (copy split,
/// 2026-12-04 audit). The connection-only refusals keep their
/// Transport kind: those callers DO hold a local library, and
/// the missing piece there really is the connection.
fn both_absent_refused() -> SubmitResult {
    SubmitResult::Refused(CallFail::Http(tr("当前没有打开的本地库").to_string()))
}

// ----------------------------------------------------------------
// The reqwest engine (DESIGN §4, engine 甲)
// ----------------------------------------------------------------

/// The long-lived reqwest client: one connection pool for the
/// whole process, timeouts mirroring the ureq pipeline's
/// standing values (5 s connect, 120 s read inactivity — the
/// read bound is an inactivity window, not a total cap, on
/// both engines).
#[derive(Clone)]
pub(super) struct RemoteClient {
    inner: reqwest::Client,
}

impl RemoteClient {
    pub(super) fn new() -> Self {
        let inner = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(120))
            .pool_max_idle_per_host(8)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        RemoteClient { inner }
    }

    /// The kind-carrying REST call, the reqwest counterpart of
    /// `raw_call_k`: same perf instrumentation (M3), same
    /// Authorization shape, same CallFail classification (see
    /// the equivalence note on `call_impl`).
    pub(super) async fn call(
        &self,
        server: &str,
        token: Option<&str>,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallFail> {
        if !perf_enabled() {
            return self.call_impl(server, token, method, path, body).await;
        }
        let t = Instant::now();
        let r = self.call_impl(server, token, method, path, body).await;
        let ms = t.elapsed().as_millis();
        perf_rest_note(ms);
        perf_log(&format!("rest {method} {path} {ms}ms"));
        r
    }

    /// Error-semantics equivalence with the ureq pipeline
    /// (async L0's hard gate for engine 甲), branch by branch:
    /// - success status → body parsed as JSON; a parse failure
    ///   is `Http` with the parse error's text (ureq:
    ///   `into_json` mapped the same way);
    /// - non-success status → `Http` with the server's verdict
    ///   text, extracted by the SHARED `http_error_text` (the
    ///   `error` field when the body is JSON carrying one, else
    ///   the raw body) — one extraction function for both
    ///   engines, so the wording cannot drift;
    /// - the send itself failing (connect / DNS / timeout /
    ///   request build) → `Transport` with the same
    ///   `请求失败: {e}` wrap as ureq's catch-all non-Status
    ///   arm. The inner renderings differ (hyper vs ureq) —
    ///   that text is log-only by standing ruling
    ///   (`CallFail::into_string` humanizes Transport before
    ///   anything reaches the screen), so the category is the
    ///   contract, and the category matches.
    async fn call_impl(
        &self,
        server: &str,
        token: Option<&str>,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallFail> {
        let full = format!("{}{}", normalize_url(server), path);
        let mut req = match method {
            "GET" => self.inner.get(&full),
            "PUT" => self.inner.put(&full),
            "PATCH" => self.inner.patch(&full),
            "DELETE" => self.inner.delete(&full),
            _ => self.inner.post(&full),
        };
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        // The protocol header (http.rs) rides the reqwest
        // engine exactly as it rides the ureq one.
        req = req.header(API_HEADER, CLIENT_API_VERSION.to_string());
        let sent = match body {
            Some(b) => req.json(&b).send().await,
            None => req.send().await,
        };
        match sent {
            Ok(r) => {
                if r.status().is_success() {
                    r.json::<Value>()
                        .await
                        .map_err(|e| CallFail::Http(e.to_string()))
                } else {
                    // A body that dies mid-read degrades to the
                    // empty body here — ureq's arm does the same
                    // (`into_string().unwrap_or_default()`), and
                    // the verdict stays Http either way.
                    let text = r.text().await.unwrap_or_default();
                    Err(CallFail::Http(http_error_text(&text)))
                }
            }
            Err(e) => Err(CallFail::Transport(format!("请求失败: {e}"))),
        }
    }
}

// ----------------------------------------------------------------
// The one runtime (DESIGN §2)
// ----------------------------------------------------------------

/// The process-wide Tokio runtime: built lazily on the first
/// TM submission (a purely local session never pays for it),
/// shut down explicitly from `main` once `run_native` returns
/// (`shutdown_runtime`) — no task outlives the process, and the
/// shutdown is bounded so a stuck request cannot hang exit.
static RUNTIME: std::sync::Mutex<Option<tokio::runtime::Runtime>> =
    std::sync::Mutex::new(None);

fn runtime_handle() -> tokio::runtime::Handle {
    let mut slot = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if slot.is_none() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("qimu-remote")
            .enable_all()
            .build()
            .expect("qimu remote runtime");
        *slot = Some(rt);
    }
    slot.as_ref().unwrap().handle().clone()
}

/// Orderly exit for the runtime (called from `main` after the
/// UI loop ends): in-flight tasks get a short grace window to
/// land their events, then the runtime stops regardless.
pub(super) fn shutdown_runtime() {
    let rt = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(rt) = rt {
        rt.shutdown_timeout(Duration::from_millis(500));
        startup_log("remote runtime shut down");
    }
}

// ----------------------------------------------------------------
// Worker execution
// ----------------------------------------------------------------

/// One Work leg on the worker (async P3 factors this out of
/// the `CallReq::Work` arm so chains and pipelines run the
/// identical seat): local dispatch first (blocking pool, the
/// worker seat), the architecture wall for a claimed write
/// with no library, REST fallback last. Returns whether the
/// server was actually knocked, beside the outcome.
pub(super) async fn exec_work_once(
    client: &RemoteClient,
    snap: &RouteSnap,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (bool, Result<Value, CallFail>) {
    if let Some(local) = &snap.local {
        // Local dispatch is blocking SQLite work: it
        // runs on the runtime's blocking pool, never on
        // an async worker thread. `dispatch` is the
        // worker seat (busy-retry), the same seat
        // `work_call_thread` takes.
        let local = local.clone();
        let (m, p, b) = (method.to_string(), path.to_string(), body.cloned());
        let joined = tokio::task::spawn_blocking(move || local.dispatch(&m, &p, b.as_ref())).await;
        match joined {
            // A local verdict is an answered call: the
            // local engine's error string is a business
            // verdict, hence the Http kind.
            Ok(Some(r)) => return (false, r.map_err(CallFail::Http)),
            Ok(None) => {}
            Err(e) => {
                return (
                    false,
                    Err(CallFail::Transport(format!(
                        "local dispatch task failed: {e}"
                    ))),
                )
            }
        }
    } else if crate::local_dispatch::claimed_write(method, path) {
        // The architecture wall, at the worker seat with
        // the same wording `work_call_thread` refuses
        // with (the submission point's own checks mirror
        // it for the shapes it knows are local).
        return (
            false,
            Err(CallFail::Http(
                tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string(),
            )),
        );
    }
    // The backoff gate, at the knock point (gate relocation
    // 2026-12-04, audit violation V1): the order invariant is
    // the synchronous `call_work`'s, verbatim — local
    // dispatch first (above), the claimed-write wall next,
    // and the gate guards ONLY this REST knock, never the
    // call itself. P1-B had copied the gate into
    // `remote_submit_work_get`'s submission point, where it
    // refused locally held indexes and modules wholesale
    // during every cooldown. The cooldown state arrives in
    // the submission snapshot (the worker never reads App
    // state); chain submissions clear the flag (chains are
    // gateless, P3). GET-only, mirroring `call_k`: write
    // knocks are never gated here (the write roads carry
    // their own guards). Returning knocked=false keeps the
    // drain's ladder bookkeeping identical to a
    // submission-point Gated — nothing fed, nothing cleared
    // — and the wording is byte-identical to the submission
    // gates', so surfaces see no difference for the reads
    // that really are the server's.
    if method == "GET" && snap.cooldown_active {
        return (
            false,
            Err(CallFail::Transport(format!(
                "backoff gate: GET {path} not attempted while the org transport cooldown is running"
            ))),
        );
    }
    let r = client
        .call(&snap.server, snap.token.as_deref(), method, path, body.cloned())
        .await;
    (true, r)
}

/// Execute one request off the UI thread; returns whether the
/// server was actually knocked, beside the outcome.
async fn exec_on_worker(
    client: RemoteClient,
    snap: RouteSnap,
    req: CallReq,
) -> (bool, Result<Value, CallFail>) {
    match req {
        CallReq::Rest { method, path, body } => {
            let r = client
                .call(&snap.server, snap.token.as_deref(), &method, &path, body)
                .await;
            (true, r)
        }
        CallReq::Work { method, path, body } => {
            exec_work_once(&client, &snap, &method, &path, body.as_ref()).await
        }
        CallReq::WorkChain { steps } => {
            // Strict order, one leg at a time (see the
            // variant's contract): the report holds only the
            // legs that ran, each rendered at its own seat —
            // a leg's error string is its `call_work` string
            // (`CallFail::into_string` of the worker outcome,
            // the established equivalence).
            let mut knocked = false;
            let mut done: Vec<Value> = Vec::new();
            for step in &steps {
                let (k, r) = exec_work_once(
                    &client,
                    &snap,
                    &step.method,
                    &step.path,
                    step.body.as_ref(),
                )
                .await;
                knocked |= k;
                match r {
                    Ok(v) => done.push(json!({ "ok": v })),
                    Err(e) => {
                        done.push(json!({ "err": e.into_string() }));
                        if !step.cont {
                            break;
                        }
                    }
                }
            }
            (knocked, Ok(json!({ "steps": done })))
        }
        CallReq::LangApply {
            target,
            items,
            published,
            priority_lang,
        } => {
            let mut body = json!({ "lang": target, "items": items });
            if published {
                body["mode"] = json!("published");
                body["priority_lang"] = json!(priority_lang);
            }
            let (mut knocked, r) = exec_work_once(
                &client,
                &snap,
                "POST",
                "/v1/lang-resolve",
                Some(&body),
            )
            .await;
            let resolve = match r {
                Ok(v) => v,
                Err(e) => return (knocked, Err(e)),
            };
            // One GET per distinct bound home unit, in
            // resolution order; a failed GET leaves the unit
            // out of the map (see the variant's contract).
            let mut seen: Vec<String> = Vec::new();
            let mut units = serde_json::Map::new();
            if let Some(results) = resolve.get("entries").and_then(|x| x.as_array()) {
                for entry in results {
                    // Bound entries name a home unit the
                    // fill-ins fetch (both synchronous seats
                    // GET exactly those, no others) — and so
                    // do base-fallback "missing" entries
                    // (user ruling 2026-12-05 01:37): their
                    // home names the binding set's base
                    // version, which the fill-in presents
                    // under its 缺译 mark.
                    let state = entry.get("state").and_then(|x| x.as_str()).unwrap_or("");
                    let fetch = state == "bound"
                        || (state == "missing" && !s(&entry["home"], "unit_id").is_empty());
                    if !fetch {
                        continue;
                    }
                    let uid = s(&entry["home"], "unit_id");
                    if uid.is_empty() || seen.contains(&uid) {
                        continue;
                    }
                    seen.push(uid.clone());
                    let (k, r) = exec_work_once(
                        &client,
                        &snap,
                        "GET",
                        &format!("/v1/units/{uid}"),
                        None,
                    )
                    .await;
                    knocked |= k;
                    if let Ok(payload) = r {
                        units.insert(uid, payload);
                    }
                }
            }
            (
                knocked,
                Ok(json!({ "resolve": resolve, "units": Value::Object(units) })),
            )
        }
        CallReq::MatPipeline(job) => {
            crate::org_copy::exec_mat_pipeline(client, snap, *job).await
        }
        CallReq::CachePull {
            item,
            source,
            gated,
        } => crate::showroom_cache::exec_cache_pull(client, snap, item, source, gated).await,
        CallReq::Produce(job) => crate::produce::exec_produce(client, snap, *job).await,
        CallReq::Probe { server, path } => {
            let r = client.call(&server, None, "GET", &path, None).await;
            (true, r)
        }
    }
}

// ----------------------------------------------------------------
// The hub (UI-thread bookkeeping)
// ----------------------------------------------------------------

struct Flight {
    session_gen: u64,
    res_key: String,
    is_write: bool,
    /// The dedup key when this flight is a GET: (path, gen).
    get_key: Option<(String, u64)>,
    waiters: Vec<(RemoteKind, String)>,
}

struct QueuedWrite {
    token: u64,
    snap: RouteSnap,
    req: CallReq,
    kind: RemoteKind,
    res_key: String,
    /// The coalescing key when this write is one of the
    /// audited full-overwrite saves (write coalescing line):
    /// a newer save carrying the same key supersedes this
    /// write while it is still queued — it never flies, and
    /// its fill-in context settles at once as Superseded
    /// instead of waiting out the staleness bound. `None`
    /// for every other write: a `None` write never merges
    /// and is never merged away.
    merge_key: Option<String>,
}

/// Whether a queued write may be superseded by a newer
/// submission (write coalescing line): same merge key, same
/// session generation (a write from a dead identity is the
/// lane pump's stale drop, never a merge), and the same
/// road — a Rest leg and a Work leg answer to different
/// stores even when their paths spell the same, so they
/// never merge.
fn writes_coalesce(old: &QueuedWrite, new: &QueuedWrite) -> bool {
    match (&old.merge_key, &new.merge_key) {
        (Some(a), Some(b)) => {
            a == b
                && old.snap.session_gen == new.snap.session_gen
                && matches!(
                    (&old.req, &new.req),
                    (CallReq::Rest { .. }, CallReq::Rest { .. })
                        | (CallReq::Work { .. }, CallReq::Work { .. })
                )
        }
        _ => false,
    }
}

#[derive(Default)]
struct WriteLane {
    busy: bool,
    queue: VecDeque<QueuedWrite>,
}

/// The per-lane backlog bound (governance line B): a
/// lane's waiting room, not counting the write in flight.
/// Every face's legitimate depth is at most 2 — a
/// deliberate gesture queued behind an in-flight write
/// (a review withdrawal behind its decision is the
/// designed case) — so 32 leaves that an order of
/// magnitude of headroom while making the backlog, and
/// the fill-in contexts waiting on it, finite even when
/// a route stalls (a REST write can occupy its lane for
/// the engine's full read-inactivity window, and the org
/// face's save buttons submit unguarded meanwhile).
/// Submissions past the bound are refused at the
/// submission point: nothing already accepted is
/// dropped or reordered. (Coalescing is accounted
/// before the bound: a save that supersedes a queued
/// same-key save does not grow the room, so it is
/// measured against the room as it will stand.)
const MAX_QUEUED_WRITES_PER_LANE: usize = 32;

/// The TaskManager's UI-thread half: the pooled client, the
/// completion channel, and the flight/lane bookkeeping. All of
/// it is touched only from `App` methods on the frame thread;
/// workers hold nothing but the client, the route snapshot and
/// a channel sender (DESIGN §2.5: cross-thread producers never
/// touch UI state, they post through the channel and the drain
/// acts on their behalf — the DirtySet rule, applied to TM).
pub(super) struct RemoteHub {
    client: RemoteClient,
    /// Stored so a landed completion can wake the frame loop at
    /// once instead of waiting for the next poll tick.
    egui_ctx: egui::Context,
    tx: mpsc::Sender<(u64, bool, Result<Value, CallFail>)>,
    rx: mpsc::Receiver<(u64, bool, Result<Value, CallFail>)>,
    next_token: u64,
    flights: HashMap<u64, Flight>,
    get_flights: HashMap<(String, u64), u64>,
    write_lanes: HashMap<String, WriteLane>,
    /// Fill-in events collected in an earlier frame whose
    /// handling the per-frame processing budget deferred
    /// (governance line A): they head the next drain's
    /// queue, in original order — deferred, never dropped.
    pending_events: VecDeque<RemoteEvent>,
    /// Tokens of queued writes a newer same-key save
    /// superseded before they ever flew (write coalescing
    /// line): each one's fabricated event rides
    /// `pending_events`, and `handle_remote_event` checks
    /// this set at its door so the landing settles as
    /// Superseded — context retired at once, the kind's
    /// fill-in never run — instead of dispatching an
    /// outcome the write never earned.
    superseded_tokens: std::collections::HashSet<u64>,
}

impl RemoteHub {
    pub(super) fn new(egui_ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        RemoteHub {
            client: RemoteClient::new(),
            egui_ctx,
            tx,
            rx,
            next_token: 0,
            flights: HashMap::new(),
            get_flights: HashMap::new(),
            write_lanes: HashMap::new(),
            pending_events: VecDeque::new(),
            superseded_tokens: std::collections::HashSet::new(),
        }
    }

    fn alloc_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    fn spawn_flight(&self, token: u64, snap: RouteSnap, req: CallReq) {
        let client = self.client.clone();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        runtime_handle().spawn(async move {
            let (knocked, outcome) = exec_on_worker(client, snap, req).await;
            let _ = tx.send((token, knocked, outcome));
            ctx.request_repaint();
        });
    }
}

// ----------------------------------------------------------------
// Submission & drain (App side)
// ----------------------------------------------------------------

impl App {
    /// The identity this moment's submissions execute under.
    fn route_snap(&self) -> RouteSnap {
        RouteSnap {
            local: self.local.clone(),
            server: self.server.clone(),
            token: self.token.clone(),
            session_gen: self.session_gen,
            cooldown_active: self.org_cooldown_active(),
        }
    }

    /// Submit a GET through the TM (DESIGN §2.3): identical
    /// in-flight GETs (same path, same session generation)
    /// merge — the later surface attaches as a co-waiter of the
    /// running flight instead of knocking twice.
    pub(super) fn remote_submit_get(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        path: String,
    ) -> SubmitResult {
        // Zero-access guard (DESIGN §2.5.1): with no active
        // connection there is no lawful knock at all; surfaces
        // keep their own stricter gates on top (the messages
        // pull still only submits inside a named session).
        if self.active.is_none() {
            return SubmitResult::Refused(CallFail::Transport(
                "remote: no active connection".into(),
            ));
        }
        // Backoff gate (DESIGN §2.5.2): the same predicate and
        // the same verdict wording as `call_k`'s gate; nothing
        // is fed and nothing is cleared — recovery stays with
        // the patrol's expiry probe and any answered call.
        if self.org_cooldown_active() {
            return SubmitResult::Gated(CallFail::Transport(format!(
                "backoff gate: GET {path} not attempted while the org transport cooldown is running"
            )));
        }
        let snap = self.route_snap();
        let key = (path.clone(), snap.session_gen);
        if let Some(&token) = self.remote.get_flights.get(&key) {
            if let Some(f) = self.remote.flights.get_mut(&token) {
                f.waiters.push((kind, res_key.to_string()));
                perf_log(&format!(
                    "remote dedup token={token} kind={kind:?} gen={}",
                    snap.session_gen
                ));
                return SubmitResult::Flight(token);
            }
        }
        let token = self.remote.alloc_token();
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: Some(key.clone()),
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        self.remote.get_flights.insert(key, token);
        perf_log(&format!(
            "remote submit token={token} kind={kind:?} gen={} GET {path}",
            snap.session_gen
        ));
        self.remote.spawn_flight(
            token,
            snap,
            CallReq::Rest {
                method: "GET".to_string(),
                path,
                body: None,
            },
        );
        SubmitResult::Flight(token)
    }

    /// Enqueue one write on its lane — the three write
    /// submissions' shared tail (governance line B's bound
    /// and the coalescing line's merge, in that order of
    /// accounting):
    ///
    /// 1. When the new write carries a merge key, every
    ///    still-queued write it coalesces with (same key,
    ///    same generation, same road — `writes_coalesce`)
    ///    is counted: those writes are the new save's own
    ///    earlier drafts of the same resource, and the
    ///    room they occupy is the new save's to reuse.
    /// 2. The backlog bound is measured against the room
    ///    as it will stand (queued minus coalesced): past
    ///    it, the submission is refused here and NOTHING
    ///    already accepted is disturbed — the coalesced
    ///    writes stay queued, exactly as a plain refusal
    ///    leaves them.
    /// 3. Only then are the coalesced writes actually
    ///    retired (returned to the caller for their
    ///    Superseded settle) and the new write pushed at
    ///    the lane's back: the merged group executes at
    ///    the LAST save's position, with the last save's
    ///    payload — and every non-coalescing write keeps
    ///    its place and its order, accepted writes are
    ///    never dropped or reordered.
    fn enqueue_write(
        &mut self,
        qw: QueuedWrite,
    ) -> Result<Vec<QueuedWrite>, SubmitResult> {
        let res_key = qw.res_key.clone();
        let matches: Vec<bool> = {
            let lane = self.remote.write_lanes.entry(res_key.clone()).or_default();
            lane.queue
                .iter()
                .map(|old| writes_coalesce(old, &qw))
                .collect()
        };
        let coalesced = matches.iter().filter(|m| **m).count();
        let waiting = {
            let lane = self.remote.write_lanes.get(&res_key).unwrap();
            lane.queue.len() - coalesced
        };
        if waiting >= MAX_QUEUED_WRITES_PER_LANE {
            perf_log(&format!(
                "remote lane backlog refusal lane={res_key} waiting={waiting} cap={MAX_QUEUED_WRITES_PER_LANE}"
            ));
            return Err(SubmitResult::Refused(CallFail::Transport(format!(
                "remote: write lane {res_key} backlog is full ({waiting} writes waiting); submission refused, nothing was queued"
            ))));
        }
        let mut superseded: Vec<QueuedWrite> = Vec::new();
        {
            let lane = self.remote.write_lanes.get_mut(&res_key).unwrap();
            let mut kept: VecDeque<QueuedWrite> =
                VecDeque::with_capacity(lane.queue.len() - coalesced + 1);
            for (old, m) in lane.queue.drain(..).zip(matches.iter()) {
                if *m {
                    superseded.push(old);
                } else {
                    kept.push_back(old);
                }
            }
            kept.push_back(qw);
            lane.queue = kept;
        }
        Ok(superseded)
    }

    /// Settle the writes a coalescing submission retired
    /// (write coalescing line): each gets a fabricated
    /// landing at the head of the next drain. The drain's
    /// door retires its fill-in context at once — the
    /// immediate settle the 150 s staleness bound used to
    /// postpone — and the Superseded branch lands it
    /// without the kind's fill-in ever running: the write
    /// neither succeeded (nothing of it reached the
    /// server) nor failed (the user's intent rides on in
    /// the surviving save, whose own landing speaks for
    /// the surface). The perf line is the audit trail:
    /// lane, key, how many saves were superseded, and the
    /// token of the save that replaced them.
    fn settle_superseded(&mut self, superseded: Vec<QueuedWrite>, by_token: u64) {
        if superseded.is_empty() {
            return;
        }
        let lane = superseded[0].res_key.clone();
        let key = superseded[0].merge_key.clone().unwrap_or_default();
        perf_log(&format!(
            "remote lane merge lane={lane} key={key} superseded={} by_token={by_token}",
            superseded.len()
        ));
        for old in superseded {
            self.remote.superseded_tokens.insert(old.token);
            self.remote.pending_events.push_back(RemoteEvent {
                token: old.token,
                kind: old.kind,
                res_key: old.res_key.clone(),
                session_gen: old.snap.session_gen,
                knocked: false,
                // Never consumed: the Superseded branch
                // intercepts the event before any fill-in
                // can read an outcome.
                outcome: Ok(Value::Null),
            });
        }
    }

    /// Submit a work call (local-first semantics) through the
    /// TM, serialized per resource (DESIGN §2.3): while a write
    /// for the same `ResKey` is in flight, later writes for
    /// that resource queue in submission order; writes for
    /// other resources proceed concurrently. `merge_key`
    /// marks an audited full-overwrite save (write coalescing
    /// line): a still-queued write with the same key is
    /// superseded by this one; every other caller passes
    /// `None` and never merges.
    pub(super) fn remote_submit_work(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        method: &str,
        path: String,
        body: Option<Value>,
        merge_key: Option<&str>,
    ) -> SubmitResult {
        if self.active.is_none() {
            return SubmitResult::Refused(CallFail::Transport(
                "remote: no active connection".into(),
            ));
        }
        let snap = self.route_snap();
        let gen = snap.session_gen;
        let token = self.remote.alloc_token();
        let qw = QueuedWrite {
            token,
            snap,
            req: CallReq::Work {
                method: method.to_string(),
                path: path.clone(),
                body,
            },
            kind,
            res_key: res_key.to_string(),
            merge_key: merge_key.map(str::to_string),
        };
        match self.enqueue_write(qw) {
            Ok(superseded) => {
                perf_log(&format!(
                    "remote submit token={token} kind={kind:?} gen={gen} {method} {path}"
                ));
                self.settle_superseded(superseded, token);
                self.pump_write_lane(res_key);
                SubmitResult::Flight(token)
            }
            Err(refusal) => refusal,
        }
    }

    /// Submit a pure-REST write through the TM, serialized
    /// per resource on the same write lanes as
    /// `remote_submit_work` — the lane machinery is
    /// request-agnostic, only the execution body differs (a
    /// Rest leg always knocks; there is no local dispatch in
    /// its way). For organization-surface writes whose
    /// synchronous seat was `App::call` (the index submission
    /// of async P2-B is the first rider). Guards mirror the
    /// Work write's: no active connection refuses at the
    /// submission point; writes are never backoff-gated (a
    /// user action knocks at once, DESIGN §2.5.2). The
    /// `merge_key` contract is `remote_submit_work`'s.
    pub(super) fn remote_submit_rest(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        method: &str,
        path: String,
        body: Option<Value>,
        merge_key: Option<&str>,
    ) -> SubmitResult {
        if self.active.is_none() {
            return SubmitResult::Refused(CallFail::Transport(
                "remote: no active connection".into(),
            ));
        }
        let snap = self.route_snap();
        let gen = snap.session_gen;
        let token = self.remote.alloc_token();
        let qw = QueuedWrite {
            token,
            snap,
            req: CallReq::Rest {
                method: method.to_string(),
                path: path.clone(),
                body,
            },
            kind,
            res_key: res_key.to_string(),
            merge_key: merge_key.map(str::to_string),
        };
        match self.enqueue_write(qw) {
            Ok(superseded) => {
                perf_log(&format!(
                    "remote submit token={token} kind={kind:?} gen={gen} {method} {path}"
                ));
                self.settle_superseded(superseded, token);
                self.pump_write_lane(res_key);
                SubmitResult::Flight(token)
            }
            Err(refusal) => refusal,
        }
    }

    /// Submit a work write (local-first semantics) through
    /// the TM under `call_work`'s own submission guard
    /// (async P2-C): `remote_submit_work` refuses whenever no
    /// connection is active, but a work write's lawful
    /// landings include the local library answering on its
    /// own — the standalone language-list save is the rider
    /// that needs exactly that (its synchronous seat chose
    /// `call_work` precisely because no session may be
    /// attached). Refusal therefore requires BOTH stores
    /// absent, mirroring `remote_submit_work_get`; every
    /// other rule is the work write's own (per-resource lane,
    /// no backoff gate, no retry). The `merge_key` contract
    /// is `remote_submit_work`'s.
    pub(super) fn remote_submit_work_any(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        method: &str,
        path: String,
        body: Option<Value>,
        merge_key: Option<&str>,
    ) -> SubmitResult {
        if self.local.is_none() && self.active.is_none() {
            return both_absent_refused();
        }
        let snap = self.route_snap();
        let gen = snap.session_gen;
        let token = self.remote.alloc_token();
        let qw = QueuedWrite {
            token,
            snap,
            req: CallReq::Work {
                method: method.to_string(),
                path: path.clone(),
                body,
            },
            kind,
            res_key: res_key.to_string(),
            merge_key: merge_key.map(str::to_string),
        };
        match self.enqueue_write(qw) {
            Ok(superseded) => {
                perf_log(&format!(
                    "remote submit token={token} kind={kind:?} gen={gen} {method} {path}"
                ));
                self.settle_superseded(superseded, token);
                self.pump_write_lane(res_key);
                SubmitResult::Flight(token)
            }
            Err(refusal) => refusal,
        }
    }

    /// Submit a GET through the TM WITHOUT the in-flight
    /// merging of `remote_submit_get` (async P2-C): a write's
    /// own verification re-read must observe the world after
    /// its write, never share a flight that was opened before
    /// it — the language save's re-read is the rider (its
    /// synchronous seat re-read unconditionally). Guards
    /// mirror `remote_submit_get` (with the work route's
    /// both-absent refusal when `work` is set); the backoff
    /// gate mirrors it only for the pure-Rest variant — the
    /// work variant's gate sits at the worker seat's knock
    /// point (exec_work_once), so a locally held verification
    /// re-read is answered locally even mid-cooldown (gate
    /// relocation 2026-12-04, violations V1/V4). Staleness
    /// stays the surface's business, as with the query
    /// channel.
    pub(super) fn remote_submit_read_fresh(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        path: String,
        work: bool,
    ) -> SubmitResult {
        if work {
            if self.local.is_none() && self.active.is_none() {
                return both_absent_refused();
            }
        } else if self.active.is_none() {
            return SubmitResult::Refused(CallFail::Transport(
                "remote: no active connection".into(),
            ));
        }
        // The submission gate guards only the pure-Rest
        // variant: it has no local dispatch to try first,
        // exactly like `remote_submit_get`. The work variant
        // is NOT gated here — its gate sits at the worker
        // seat's knock point (exec_work_once), after local
        // dispatch, so a locally held re-read lands locally
        // even mid-cooldown (gate relocation 2026-12-04).
        if !work && self.org_cooldown_active() {
            return SubmitResult::Gated(CallFail::Transport(format!(
                "backoff gate: GET {path} not attempted while the org transport cooldown is running"
            )));
        }
        let snap = self.route_snap();
        let token = self.remote.alloc_token();
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: None,
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        perf_log(&format!(
            "remote submit token={token} kind={kind:?} gen={} GET(fresh) {path}",
            snap.session_gen
        ));
        let req = if work {
            CallReq::Work {
                method: "GET".to_string(),
                path,
                body: None,
            }
        } else {
            CallReq::Rest {
                method: "GET".to_string(),
                path,
                body: None,
            }
        };
        self.remote.spawn_flight(token, snap, req);
        SubmitResult::Flight(token)
    }

    /// Submit a local-first GET (call_work semantics) through
    /// the TM, with the same in-flight merging as
    /// `remote_submit_get` — the dedup key carries a `work:`
    /// prefix because a Work GET and a Rest GET of the same
    /// path are different calls (the local library's rows vs
    /// the server's) and must never share a flight.
    ///
    /// The submission guards mirror `call_work`'s lawful
    /// landings rather than the Rest guard: a local library
    /// answers most of these reads without any connection at
    /// all (the standalone local-first face), so refusal
    /// requires BOTH stores absent — no local library AND no
    /// active connection, the one state in which the
    /// synchronous call could only knock at an unconfigured
    /// seed address. The GET backoff gate is NOT applied at
    /// this submission point: it sits at the worker seat's
    /// knock point (exec_work_once), after local dispatch
    /// has had its say — exactly as `call_k`'s gate guards
    /// only the synchronous fallthrough knock, never the
    /// call itself. (P1-B had copied the gate to this
    /// submission point, where it refused locally held reads
    /// wholesale during every cooldown, before dispatch was
    /// ever asked — gate relocation 2026-12-04, audit
    /// violation V1. The snapshot carries the cooldown state
    /// to the worker; see RouteSnap::cooldown_active.)
    pub(super) fn remote_submit_work_get(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        path: String,
    ) -> SubmitResult {
        if self.local.is_none() && self.active.is_none() {
            return both_absent_refused();
        }
        // No submission-point backoff gate on this door: the
        // gate lives at the worker's knock point (see the doc
        // above and exec_work_once).
        let snap = self.route_snap();
        let key = (format!("work:{path}"), snap.session_gen);
        if let Some(&token) = self.remote.get_flights.get(&key) {
            if let Some(f) = self.remote.flights.get_mut(&token) {
                f.waiters.push((kind, res_key.to_string()));
                perf_log(&format!(
                    "remote dedup token={token} kind={kind:?} gen={}",
                    snap.session_gen
                ));
                return SubmitResult::Flight(token);
            }
        }
        let token = self.remote.alloc_token();
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: Some(key.clone()),
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        self.remote.get_flights.insert(key, token);
        perf_log(&format!(
            "remote submit token={token} kind={kind:?} gen={} GET(work) {path}",
            snap.session_gen
        ));
        self.remote.spawn_flight(
            token,
            snap,
            CallReq::Work {
                method: "GET".to_string(),
                path,
                body: None,
            },
        );
        SubmitResult::Flight(token)
    }

    /// Submit a read-only work QUERY (a POST-shaped probe —
    /// the lang-resolve harvests) through the TM. Queries are
    /// not writes: nothing is created or mutated, the answer
    /// is a computed view — so they take neither the write
    /// lane (a probe must not queue behind an unrelated write
    /// on the same resource) nor the GET dedup (two probes to
    /// the same path carry different bodies and are different
    /// questions). Staleness is the surface's own business
    /// (probe sequence + session generation, both checked at
    /// the fill-in). Guards mirror `remote_submit_work_get`:
    /// the local route answers these with no connection at
    /// all, so refusal needs both stores absent; POSTs are
    /// not backoff-gated, exactly as `call_work` never gates
    /// them.
    pub(super) fn remote_submit_work_query(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        path: String,
        body: Value,
    ) -> SubmitResult {
        if self.local.is_none() && self.active.is_none() {
            return both_absent_refused();
        }
        let snap = self.route_snap();
        let token = self.remote.alloc_token();
        perf_log(&format!(
            "remote submit token={token} kind={kind:?} gen={} POST(work-query) {path}",
            snap.session_gen
        ));
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: None,
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        self.remote.spawn_flight(
            token,
            snap,
            CallReq::Work {
                method: "POST".to_string(),
                path,
                body: Some(body),
            },
        );
        SubmitResult::Flight(token)
    }

    /// Submit a P3 chain/pipeline request (async P3): a
    /// multi-leg job the hub treats as one flight — no GET
    /// dedup (its legs are data-dependent), no write lane
    /// (the job's own legs are already strictly ordered, and
    /// its surface owns the re-entry discipline), no backoff
    /// gate (its seats were `call_work` / user-action calls,
    /// whose writes and queries are never gated). The refusal
    /// mirrors `remote_submit_work_query`'s: a chain whose
    /// legs are Work calls is lawfully answered by the local
    /// library alone, so refusal requires both stores absent.
    /// (The cache pull's entrance carries its own stricter
    /// org-online gate, so the both-absent corner never
    /// reaches this door for it.)
    pub(super) fn remote_submit_chain(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        req: CallReq,
    ) -> SubmitResult {
        if self.local.is_none() && self.active.is_none() {
            return both_absent_refused();
        }
        let mut snap = self.route_snap();
        // Chains never carry the backoff gate (P3 discipline):
        // the knock-point gate in exec_work_once reads the
        // snapshot flag, so it is cleared here — the
        // language-switch application road (LangApply), the
        // produce pipelines and the cache pull must not be
        // stopped by a cooldown their legs were never gated
        // by (gate relocation 2026-12-04: the gate's move to
        // the knock point must not turn into a new gate on
        // this door).
        snap.cooldown_active = false;
        let token = self.remote.alloc_token();
        perf_log(&format!(
            "remote submit token={} kind={:?} gen={}",
            token, kind, snap.session_gen
        ));
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: None,
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        self.remote.spawn_flight(token, snap, req);
        SubmitResult::Flight(token)
    }

    /// Submit a byte-production pipeline (async P3): same
    /// flight shape as `remote_submit_chain`; the refusal
    /// requires both stores absent for the same reason — a
    /// local library can lawfully settle a production on its
    /// own (the local assembly roads), and with neither store
    /// there is nothing to produce from. The one production
    /// whose seat was a bare REST call (the link-share
    /// upload inside `ShareLinkGen`) keeps its own
    /// named-session gate at its entrance, upstream of here.
    pub(super) fn remote_submit_produce(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        job: crate::produce::ProduceJob,
    ) -> SubmitResult {
        if self.local.is_none() && self.active.is_none() {
            return both_absent_refused();
        }
        self.remote_submit_chain(kind, res_key, CallReq::Produce(Box::new(job)))
    }

    /// Submit an add-server probe (async P3): a GET against
    /// the address the user just typed. No zero-access
    /// refusal and no backoff gate: typing a server address
    /// and asking who answers there IS the user-initiated
    /// connect action the zero-access rule exempts, and the
    /// address is not the (possibly dead) active connection
    /// the backoff ladder describes.
    pub(super) fn remote_submit_probe(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        server: String,
        path: String,
    ) -> SubmitResult {
        let snap = self.route_snap();
        let token = self.remote.alloc_token();
        perf_log(&format!(
            "remote submit token={} kind={:?} gen={}",
            token, kind, snap.session_gen
        ));
        self.remote.flights.insert(
            token,
            Flight {
                session_gen: snap.session_gen,
                res_key: res_key.to_string(),
                is_write: false,
                get_key: None,
                waiters: vec![(kind, res_key.to_string())],
            },
        );
        self.remote
            .spawn_flight(token, snap, CallReq::Probe { server, path });
        SubmitResult::Flight(token)
    }

    /// Start the next queued write on a free lane. A queued
    /// write whose session generation has gone stale while it
    /// waited is dropped, never executed: it would run under a
    /// dead identity (its surface state was wiped by the
    /// context change that bumped the generation).
    fn pump_write_lane(&mut self, res_key: &str) {
        loop {
            let next = {
                let Some(lane) = self.remote.write_lanes.get_mut(res_key) else {
                    return;
                };
                if lane.busy {
                    return;
                }
                lane.queue.pop_front()
            };
            let Some(qw) = next else { return };
            if qw.snap.session_gen != self.session_gen {
                perf_log(&format!(
                    "remote drop queued token={} kind={:?} gen={} (current {})",
                    qw.token, qw.kind, qw.snap.session_gen, self.session_gen
                ));
                continue;
            }
            if let Some(lane) = self.remote.write_lanes.get_mut(res_key) {
                lane.busy = true;
            }
            self.remote.flights.insert(
                qw.token,
                Flight {
                    session_gen: qw.snap.session_gen,
                    res_key: qw.res_key.clone(),
                    is_write: true,
                    get_key: None,
                    waiters: vec![(qw.kind, qw.res_key.clone())],
                },
            );
            self.remote.spawn_flight(qw.token, qw.snap, qw.req);
            return;
        }
    }

    /// The frame-point consumer (DESIGN §2.2): called once per
    /// frame with the other channel drains, BEFORE
    /// `apply_dirty`, so a fill-in's data writes and dirty
    /// marks are consumed by the same frame's apply pass.
    /// Budgets, per phase: collection takes at most 16
    /// completions or 4 ms per frame; handling the collected
    /// events runs under its own 4 ms budget (governance
    /// line A — the budget used to cover collection only,
    /// so a heavy fill-in batch could hold the frame for as
    /// long as its handlers took). Events the handling
    /// budget defers stay in the hub's `pending_events` and
    /// head the next frame's queue — deferred in order,
    /// never dropped. Returns whether anything landed (or
    /// is still deferred, which also wants the next frame
    /// promptly).
    pub(super) fn drain_remote_events(&mut self) -> bool {
        let t0 = Instant::now();
        let mut consumed = 0usize;
        // Fill-ins deferred by an earlier frame are the
        // oldest events in the system: they head the queue,
        // ahead of anything collected below.
        let mut events: VecDeque<RemoteEvent> = std::mem::take(&mut self.remote.pending_events);
        while consumed < 16 {
            if consumed > 0 && t0.elapsed() >= Duration::from_millis(4) {
                break;
            }
            let Ok((token, knocked, outcome)) = self.remote.rx.try_recv() else {
                break;
            };
            consumed += 1;
            let Some(flight) = self.remote.flights.remove(&token) else {
                continue;
            };
            if let Some(key) = &flight.get_key {
                self.remote.get_flights.remove(key);
            }
            if flight.is_write {
                if let Some(lane) = self.remote.write_lanes.get_mut(&flight.res_key) {
                    lane.busy = false;
                }
            }
            for (kind, res_key) in &flight.waiters {
                events.push_back(RemoteEvent {
                    token,
                    kind: *kind,
                    res_key: res_key.clone(),
                    session_gen: flight.session_gen,
                    knocked,
                    outcome: outcome.clone(),
                });
            }
            if flight.is_write {
                let rk = flight.res_key.clone();
                self.pump_write_lane(&rk);
            }
        }
        // Handling phase, under its own budget: at least
        // one event always runs (a single heavy handler
        // cannot be preempted, but it can no longer drag
        // the whole batch behind it), the rest defer.
        let p0 = Instant::now();
        let mut processed = 0usize;
        while processed == 0 || p0.elapsed() < Duration::from_millis(4) {
            let Some(ev) = events.pop_front() else { break };
            self.handle_remote_event(ev);
            processed += 1;
        }
        let deferred = events.len();
        if p0.elapsed() >= Duration::from_millis(8) {
            perf_log(&format!(
                "remote backfill slow processed={processed} deferred={deferred} ms={}",
                p0.elapsed().as_millis()
            ));
        }
        self.remote.pending_events = events;
        consumed > 0 || processed > 0 || deferred > 0
    }

    /// One landed event: generation validation first (a stale
    /// result is silently void — the cross-account hard line),
    /// then the reachability latch is fed exactly as `call_k`
    /// feeds it (only for real knocks), then the surface's
    /// fill-in handler runs.
    fn handle_remote_event(&mut self, ev: RemoteEvent) {
        // A content write's fill-in context (P2-A) is taken
        // out here, BEFORE the generation check: a landing the
        // check below voids must still retire its context, or
        // the unit's controls would stay locked on a write
        // that will never land.
        let content_ctx = if is_content_write_kind(ev.kind) {
            self.content_write_ctx.remove(&ev.token)
        } else {
            None
        };
        // The index submission's context (P2-B) retires under
        // the same rule.
        let index_ctx = if is_index_submit_kind(ev.kind) {
            self.index_submit_ctx.remove(&ev.token)
        } else {
            None
        };
        // The org/showroom and review writes' contexts (P2-C)
        // retire under the same rule.
        let org_ctx = if is_org_write_kind(ev.kind) {
            self.org_write_ctx.remove(&ev.token)
        } else {
            None
        };
        let review_ctx = if is_review_write_kind(ev.kind) {
            self.review_write_ctx.remove(&ev.token)
        } else {
            None
        };
        // The P3 chains' contexts retire under the same rule:
        // a landing the generation check voids must still
        // retire its context, or the surface that submitted
        // would wait on a landing that never comes.
        let undo_ctx = if is_undo_kind(ev.kind) {
            self.undo_ctx.remove(&ev.token)
        } else {
            None
        };
        let mat_ctx = if is_mat_kind(ev.kind) {
            self.mat_ctx.remove(&ev.token)
        } else {
            None
        };
        let produce_ctx = if is_produce_kind(ev.kind) {
            self.produce_ctx.remove(&ev.token)
        } else {
            None
        };
        let dialog_ctx = if is_dialog_kind(ev.kind) {
            self.dialog_ctx.remove(&ev.token)
        } else {
            None
        };
        let ctor_ctx = if matches!(
            ev.kind,
            RemoteKind::IndexNormalBuild
                | RemoteKind::DeckLightOpen
                | RemoteKind::NormalLightOpen
        ) {
            self.ctor_ctx.remove(&ev.token)
        } else {
            None
        };
        let pd_ctx = if ev.kind == RemoteKind::ProductCache {
            self.pd_cache_ctx.remove(&ev.token)
        } else {
            None
        };
        let pd_lang_ctx = if matches!(
            ev.kind,
            RemoteKind::ProductLangProbe | RemoteKind::ProductLangApply
        ) {
            self.pd_lang_ctx.remove(&ev.token)
        } else {
            None
        };
        // A superseded write's fabricated landing (write
        // coalescing line) announces itself here, beside
        // the context take-outs: the token leaves the set
        // at the door either way — a landing the generation
        // check below voids has nothing further to settle,
        // and a live one settles in the branch after it.
        let superseded = self.remote.superseded_tokens.remove(&ev.token);
        if ev.session_gen != self.session_gen {
            perf_log(&format!(
                "remote drop token={} kind={:?} gen={} (current {})",
                ev.token, ev.kind, ev.session_gen, self.session_gen
            ));
            return;
        }
        if superseded {
            // The Superseded settle (write coalescing
            // line): the write never flew, so there is no
            // knock to feed the latch with and no outcome
            // for a fill-in to replay — its context retired
            // at the door above, and the org settle is its
            // whole landing (only org writes carry merge
            // keys, so only an org context can ride here;
            // every other family's slot is empty by
            // construction).
            perf_log(&format!(
                "remote superseded token={} kind={:?}",
                ev.token, ev.kind
            ));
            self.on_org_write_superseded(org_ctx);
            return;
        }
        if ev.knocked {
            match &ev.outcome {
                Ok(_) | Err(CallFail::Http(_)) => {
                    self.org_unreachable.set(false);
                    self.org_cooldown_until.set(None);
                    self.org_cooldown_strikes.set(0);
                }
                Err(CallFail::Transport(_)) => {
                    self.org_unreachable.set(true);
                    // Coalesced ladder feeding (async backoff
                    // fix, 2026-12-03): the sync sweep carried a
                    // circuit breaker — its first transport
                    // failure stopped the round, so one dead
                    // round fed the ladder exactly one notch.
                    // TM flights of a round are all knocked
                    // before the first of them lands, so feeding
                    // per landing lets a single dead sweep slam
                    // the ladder straight to the 300 s cap and
                    // stretches the revival probe's worst case
                    // from 60 s to 300 s. The rule here: a
                    // transport landing feeds the ladder only
                    // when no cooldown is currently armed — the
                    // landing that arms a backoff period is that
                    // period's one notch, and every later landing
                    // inside the same period is the same episode
                    // answering late, not a fresh attempt's new
                    // failure. A landing after the period has
                    // expired feeds again, so consecutive dead
                    // episodes still climb the ladder notch by
                    // notch (60 → 120 → 240 → 300) exactly as
                    // the sync breaker did; the patrol probe
                    // keeps its own unconditional feed in
                    // `poll_org_probe` (it is the one deliberate
                    // knock per expiry), the latch above is still
                    // set on every landing, and an answered call
                    // still clears the ladder outright.
                    if self.org_cooldown_active() {
                        perf_log(&format!(
                            "backoff feed coalesced kind={:?} (cooldown already armed, strikes={})",
                            ev.kind,
                            self.org_cooldown_strikes.get()
                        ));
                    } else {
                        self.note_org_transport_failure();
                        perf_log(&format!(
                            "backoff feed kind={:?} strikes={}",
                            ev.kind,
                            self.org_cooldown_strikes.get()
                        ));
                    }
                }
            }
        }
        perf_log(&format!(
            "remote landed token={} kind={:?} knocked={} outcome={}",
            ev.token,
            ev.kind,
            ev.knocked,
            match &ev.outcome {
                Ok(_) => "ok",
                Err(CallFail::Http(_)) => "http",
                Err(CallFail::Transport(_)) => "transport",
            }
        ));
        match ev.kind {
            RemoteKind::MessagesPull => self.on_notifications_pulled(ev.outcome),
            RemoteKind::MessagesMerge => self.on_notifications_merged(ev.outcome),
            // P1-B first-read fill-ins: each surface's handler
            // lives with its surface and re-checks its own
            // identity (frame / state) before applying — the
            // generation check above is the cross-session line,
            // the surface check is the cross-page one.
            RemoteKind::Attachments => self.on_attachments_landed(ev),
            RemoteKind::UnitOpenDetail | RemoteKind::UnitOpenBindings => {
                self.on_unit_open_landed(ev)
            }
            RemoteKind::UnitReloadDetail | RemoteKind::UnitReloadBindings => {
                self.on_unit_reload_landed(ev)
            }
            RemoteKind::IndexOpenDetail
            | RemoteKind::IndexLoadDetail
            | RemoteKind::IndexBranchDetail
            | RemoteKind::IndexRelatedUnit
            | RemoteKind::IndexCommits
            | RemoteKind::IndexExports
            | RemoteKind::LangProbe => self.on_index_read_landed(ev),
            RemoteKind::DeckPages | RemoteKind::DeckLangProbe => {
                self.on_deck_read_landed(ev)
            }
            RemoteKind::ProductsList
            | RemoteKind::ProductsDispatched
            | RemoteKind::ProductsFolders
            | RemoteKind::ProductsDetail => self.on_products_read_landed(ev),
            RemoteKind::ProductLangProbe | RemoteKind::ProductLangApply => {
                self.on_products_lang_landed(ev, pd_lang_ctx)
            }
            RemoteKind::ReviewRecords | RemoteKind::ReviewManifest => {
                self.on_review_read_landed(ev)
            }
            RemoteKind::SettingsGrants
            | RemoteKind::SettingsGrantsRefresh
            | RemoteKind::SettingsEnterprise
            | RemoteKind::SettingsPdProducts
            | RemoteKind::SettingsPdFolders
            | RemoteKind::SettingsSubmissions
            | RemoteKind::SettingsBackup
            | RemoteKind::SettingsAi
            | RemoteKind::SettingsGlossary
            | RemoteKind::SettingsAiStatus
            | RemoteKind::SettingsAiLocal
            | RemoteKind::SettingsGlossaryLocal
            | RemoteKind::SettingsOrgContacts
            | RemoteKind::SettingsLanguages
            | RemoteKind::SettingsBaseLanguages
            | RemoteKind::SettingsStorage
            | RemoteKind::SettingsStorageTest
            | RemoteKind::SettingsStorageMigrationStart
            | RemoteKind::SettingsStorageMigration => self.on_settings_read_landed(ev),
            // The refresh sweep's kinds share one fill-in
            // dispatcher in refresh.rs (async P1-A).
            RemoteKind::SweepFolders
            | RemoteKind::SweepGroups
            | RemoteKind::SweepUnits
            | RemoteKind::SweepIndexes
            | RemoteKind::SweepOrgTree
            | RemoteKind::SweepShowroomLive
            | RemoteKind::SweepShowroomPending
            | RemoteKind::SweepReviewQueue
            | RemoteKind::SweepMySubmissions
            | RemoteKind::SweepAssemblies
            | RemoteKind::SweepCachePolicy
            | RemoteKind::SweepEnterpriseStatus
            | RemoteKind::SweepInbox
            | RemoteKind::SweepGroupSpaces
            | RemoteKind::SweepMyTeams
            | RemoteKind::SweepLibrary
            | RemoteKind::SweepProfileMe
            | RemoteKind::SweepCompanyProfile
            | RemoteKind::SweepLanguages
            | RemoteKind::SweepAiStatus
            | RemoteKind::SweepIndexMeta
            | RemoteKind::SweepIndexCover => {
                self.on_sweep_event(ev.kind, ev.res_key, ev.outcome)
            }
            RemoteKind::ContentSeedPublish
            | RemoteKind::ContentPublishWorking
            | RemoteKind::ContentPublishDraftHead
            | RemoteKind::ContentSeedInsert
            | RemoteKind::ContentInsertAt
            | RemoteKind::ContentInsertDragged => {
                self.on_content_write_landed(ev.kind, ev.outcome, content_ctx)

            }
            RemoteKind::IndexSubmit => {
                self.on_index_submit_landed(ev.outcome, index_ctx)
            }
            // Org/showroom writes (async P2-C): one fill-in in
            // org_write.rs carries every landing shape; the
            // two silent read-backs land beside it.
            RemoteKind::OrgRestWrite | RemoteKind::OrgWorkWrite => {
                self.on_org_write_landed(ev.kind, ev.outcome, org_ctx)
            }
            RemoteKind::SettingsAiStatusSilent => {
                self.on_ai_status_silent_landed(ev.outcome)
            }
            RemoteKind::OrgPushFolders => self.on_push_folders_landed(ev.outcome),
            // Review writes (async P2-C): the fill-in lives in
            // review.rs beside the acts it completes.
            RemoteKind::ReviewShowroomAct
            | RemoteKind::ReviewSubmissionAct
            | RemoteKind::ReviewWithdraw => {
                self.on_review_write_landed(ev.kind, ev.outcome, review_ctx)
            }
            // ---- async P3: pipelines and sensitive chains ----
            RemoteKind::LangApplyIndex => self.on_lang_apply_index_landed(ev),
            RemoteKind::LangApplyDeck => self.on_lang_apply_deck_landed(ev),
            RemoteKind::UndoChain => self.on_undo_chain_landed(ev.outcome, undo_ctx),
            RemoteKind::MatPipeline => self.on_mat_landed(ev.outcome, mat_ctx),
            RemoteKind::CachePull => self.on_cache_pull_landed(ev),
            RemoteKind::ProduceShowroomPptx
            | RemoteKind::ProduceShowroomPdf
            | RemoteKind::ProduceIndexFile
            | RemoteKind::ProduceIndexBarPptx
            | RemoteKind::ProduceIndexPdf
            | RemoteKind::ProduceUnitPagesPptx
            | RemoteKind::ProduceUnitPagesPdf
            | RemoteKind::ProduceEntrySetPptx
            | RemoteKind::ProduceEntrySetPdf
            | RemoteKind::ProduceBatchStep
            | RemoteKind::ShareLinkGen
            | RemoteKind::ShareExtOpen
            | RemoteKind::LinkClaim => {
                self.on_produce_landed(ev.kind, ev.outcome, produce_ctx)
            }
            RemoteKind::ShareResolve | RemoteKind::PushOpen | RemoteKind::ServerNameProbe => {
                self.on_dialog_landed(ev.kind, ev.outcome, dialog_ctx)
            }
            RemoteKind::ContactsReread => self.on_contacts_reread_landed(ev),
            RemoteKind::IndexNormalBuild | RemoteKind::DeckLightOpen | RemoteKind::NormalLightOpen => {
                self.on_ctor_read_landed(ev, ctor_ctx)
            }
            RemoteKind::ProductCache => self.on_product_cache_landed(ev, pd_ctx),
            RemoteKind::GuestShowroom => self.on_guest_showroom_landed(ev),
            RemoteKind::ShowroomCover => self.on_showroom_cover_landed(ev),
        }
    }
}

// ----------------------------------------------------------------
// Equivalence tests (compile-only under CI: there is no test
// job; the mapping table in this line's REPORT is the record)
// ----------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The shared status-verdict extraction both engines use:
    /// the server's `error` field wins when present, else the
    /// raw body stands (http.rs's ureq arm and remote.rs's
    /// reqwest arm must word a verdict identically).
    #[test]
    fn status_error_text_extraction() {
        assert_eq!(
            http_error_text(r#"{"error":"服务器忙"}"#),
            "服务器忙"
        );
        assert_eq!(http_error_text(r#"{"x":1}"#), r#"{"x":1}"#);
        assert_eq!(http_error_text("plain verdict"), "plain verdict");
        assert_eq!(http_error_text(""), "");
    }

    /// The category contract of DESIGN §4's equivalence table:
    /// a JSON-shaped success body parses to a value; the two
    /// failure kinds stay distinct through the display
    /// conversion (Http keeps its wording, Transport is
    /// humanized off the raw text).
    #[test]
    fn call_fail_kinds_stay_distinct() {
        let http = CallFail::Http("服务器忙".to_string());
        assert_eq!(http.into_string(), "服务器忙");
        let transport = CallFail::Transport("请求失败: boom".to_string());
        assert_ne!(transport.into_string(), "请求失败: boom");
    }

    fn queued_write(
        gen: u64,
        merge_key: Option<&str>,
        rest: bool,
    ) -> QueuedWrite {
        let snap = RouteSnap {
            local: None,
            server: String::new(),
            token: None,
            session_gen: gen,
            cooldown_active: false,
        };
        let req = if rest {
            CallReq::Rest {
                method: "PUT".to_string(),
                path: "/v1/settings/glossary".to_string(),
                body: None,
            }
        } else {
            CallReq::Work {
                method: "PUT".to_string(),
                path: "/v1/settings/glossary".to_string(),
                body: None,
            }
        };
        QueuedWrite {
            token: 0,
            snap,
            req,
            kind: RemoteKind::OrgRestWrite,
            res_key: "settings:glossary".to_string(),
            merge_key: merge_key.map(str::to_string),
        }
    }

    /// The coalescing match rules (write coalescing line):
    /// a queued save is superseded only by a newer save of
    /// the same resource — same merge key, same session
    /// generation, same road. Anything else (no key, a
    /// different resource, a dead identity's write, the
    /// other road) never merges.
    #[test]
    fn write_coalescing_match_rules() {
        let key = Some("settings:glossary|PUT|/v1/settings/glossary");
        let old = queued_write(7, key, true);
        assert!(writes_coalesce(&old, &queued_write(7, key, true)));
        // A different resource's save never merges.
        assert!(!writes_coalesce(
            &old,
            &queued_write(7, Some("settings:ai|PUT|/v1/settings/ai"), true)
        ));
        // An unmarked write neither merges nor is merged away.
        assert!(!writes_coalesce(&old, &queued_write(7, None, true)));
        assert!(!writes_coalesce(
            &queued_write(7, None, true),
            &queued_write(7, key, true)
        ));
        // A stale-generation write is the pump's drop, not a merge.
        assert!(!writes_coalesce(&old, &queued_write(8, key, true)));
        // The other road (Work vs Rest) never merges.
        assert!(!writes_coalesce(&old, &queued_write(7, key, false)));
    }

    // --------------------------------------------------------
    // The backoff gate at the knock point (gate relocation
    // 2026-12-04, audit violation V1): with the cooldown
    // armed in the submission snapshot, a Work GET the local
    // library holds must be answered by local dispatch; a
    // Work GET it does not hold must stop at the gate with
    // ZERO server knocks — proven against a counting stub
    // server, with a disarmed control case proving the
    // counter really counts.
    // --------------------------------------------------------

    fn gate_temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-gate-{tag}-{}-{stamp}",
            std::process::id()
        ))
    }

    /// Seed a library holding one unit and one index whose
    /// head commit pins it (the local_dispatch test module's
    /// seeding, mirrored). Returns (root, store, unit id,
    /// index id).
    fn gate_seed_library(
        tag: &str,
    ) -> (
        std::path::PathBuf,
        local_store::LocalStore,
        String,
        String,
    ) {
        use qimu_core::model::{EntryPolicy, IndexEntry};
        let root = gate_temp_root(tag);
        let local = local_store::LocalStore::open(&root).unwrap();
        let (unit_id, index_id) = {
            let store = local.store.lock().unwrap();
            let unit = store
                .create_unit(
                    "封面",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "zh-CN",
                    "",
                )
                .unwrap();
            let rend = store
                .get_or_create_rendition(&unit.id, "standard", "zh-CN")
                .unwrap();
            let index = store
                .create_index(
                    "演示",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "company",
                    Vec::new(),
                )
                .unwrap();
            store
                .create_branch(&index.id, "b1", "main", &local.owner.display_name)
                .unwrap();
            store
                .create_commit(
                    &index.id,
                    "b1",
                    &local.owner.display_name,
                    "加封面",
                    vec![IndexEntry {
                        unit_id: qimu_core::model::Id(unit.id.clone()),
                        rendition_id: qimu_core::model::Id(rend.id.clone()),
                        lang: String::new(),
                        policy: EntryPolicy::FollowLatest,
                        locked_semver: None,
                        excerpt_slots: None,
                        provisional: None,
                    }],
                )
                .unwrap();
            (unit.id.clone(), index.id.clone())
        };
        (root, local, unit_id, index_id)
    }

    #[test]
    fn backoff_gate_sits_at_the_knock_point() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        // Counting stub server: every accepted connection is
        // one knock; it answers a bare 200 {} and closes.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (hits2, stop2) = (hits.clone(), stop.clone());
        let server_thread = std::thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        hits2.fetch_add(1, Ordering::SeqCst);
                        let _ = stream.set_nonblocking(false);
                        let _ =
                            stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                        );
                        let _ = stream.flush();
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        let server = format!("http://127.0.0.1:{port}");

        let (root, local, unit_id, index_id) = gate_seed_library("knock");
        let local = std::sync::Arc::new(local);
        let snap = |cooldown_active: bool| RouteSnap {
            local: Some(local.clone()),
            server: server.clone(),
            token: None,
            session_gen: 0,
            cooldown_active,
        };
        let client = RemoteClient::new();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let expect_ok = |outcome: &Result<Value, CallFail>, what: &str| {
            if let Err(f) = outcome {
                panic!("{what} failed: {}", f.clone().into_string());
            }
        };

        // (a) Cooldown armed, locally held index: local
        // dispatch answers — no knock, no gate.
        let (knocked, outcome) = rt.block_on(exec_work_once(
            &client,
            &snap(true),
            "GET",
            &format!("/v1/indexes/{index_id}?branch=main"),
            None,
        ));
        assert!(!knocked, "a locally held index must not knock");
        expect_ok(&outcome, "local index read");
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // (b) Cooldown armed, locally held unit: same.
        let (knocked, outcome) = rt.block_on(exec_work_once(
            &client,
            &snap(true),
            "GET",
            &format!("/v1/units/{unit_id}"),
            None,
        ));
        assert!(!knocked, "a locally held unit must not knock");
        expect_ok(&outcome, "local unit read");
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // (c) Cooldown armed, an id this library does NOT
        // hold (a server-owned unit): local dispatch falls
        // through (UNHANDLED), the gate stops the knock —
        // the Gated verdict, and the stub's counter proves
        // zero knocks happened.
        let (knocked, outcome) = rt.block_on(exec_work_once(
            &client,
            &snap(true),
            "GET",
            "/v1/units/not-held-here",
            None,
        ));
        assert!(!knocked, "the gate must stop the knock");
        match outcome {
            Err(CallFail::Transport(msg)) => assert!(
                msg.contains(
                    "backoff gate: GET /v1/units/not-held-here not attempted"
                ),
                "unexpected gate wording: {msg}"
            ),
            Err(CallFail::Http(e)) => {
                panic!("expected the gate's Transport verdict, got Http: {e}")
            }
            Ok(_) => panic!("expected the gate's Transport verdict, got Ok"),
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "the gate let a knock through"
        );

        // (d) Control, cooldown NOT armed: the same read
        // knocks exactly once and lands the stub's answer —
        // proving the counter counts, and the gate alone
        // stopped case (c).
        let (knocked, outcome) = rt.block_on(exec_work_once(
            &client,
            &snap(false),
            "GET",
            "/v1/units/not-held-here",
            None,
        ));
        assert!(knocked, "disarmed, the fallthrough must knock");
        expect_ok(&outcome, "stub read");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
