//! The working-data dispatch face of `LocalStore`: the
//! router that serves the working-data REST paths from the
//! local library in-process, plus its route helpers (split
//! from `local_store.rs`; the methods below are the same
//! `impl LocalStore` block, continued).

use crate::content_detail::lang_code_of;
use crate::local_store::{values_of, LocalStore};
use crate::tr;
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store::{EditLockRec, FolderDeleteMode, Store, TrashRec, UserRec};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The nine heavy dispatch arms of the phase-1 measurement plan
/// (design §4.1 M2): routes that hold the store lock through
/// second-scale CPU/IO work. Matched on the query-stripped path.
/// The local library's content-language names: the `languages`
/// setting parsed as a name array, with the same default the
/// server's languages route falls back to (中文 / 英语 / 日语).
fn local_language_names(store: &qimu_core::store::Store) -> Vec<String> {
    store
        .get_setting("languages")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()])
}

fn heavy_arm(method: &str, path: &str) -> bool {
    let p = path.split('?').next().unwrap_or(path);
    matches!(
        (method, p),
        ("POST", "/v1/import/open")
            | ("POST", "/v1/import/group")
            | ("POST", "/v1/import/lazy-open")
            | ("POST", "/v1/import")
            | ("POST", "/v1/attachments")
            | ("GET", "/v1/trash")
    ) || (method == "POST"
        && p.starts_with("/v1/versions/")
        && (p.ends_with("/edit-pages")
            || p.ends_with("/reorder-pages")
            || p.ends_with("/remove-pages")
            || p.ends_with("/insert-pages")))
        || (method == "POST"
            && p.starts_with("/v1/renditions/")
            && p.ends_with("/seed-working"))
        || (method == "POST" && p.starts_with("/v1/folders/") && p.ends_with("/delete"))
        || (method == "POST" && p.starts_with("/v1/indexes/") && p.ends_with("/export"))
        || (method == "POST" && p == "/v1/units/export-pages")
        || (method == "POST" && p == "/v1/units/export-entries")
}

/// Whether an error string is a SQLite contention failure
/// (multi-open §4.1): core's `db_err` maps busy/locked failures
/// to the distinct `DB_BUSY_MESSAGE` wording, and the raw
/// SQLite texts are matched too, for the few core paths that
/// surface a rusqlite error without going through `db_err`.
/// Nothing else is ever retried by the dispatch throat.
fn is_busy_error(e: &str) -> bool {
    e == qimu_core::store::DB_BUSY_MESSAGE
        || e.contains("database is locked")
        || e.contains("database table is locked")
}

/// How long a lazy-split lease may go without a claim or a
/// heartbeat before another client instance may take the
/// deck over (multi-open line 2/3). Conservative on purpose:
/// a split step is one page (seconds at worst), and the
/// holder heartbeats through every list read and every
/// split step, so two minutes of silence means the holder
/// is gone or wedged — never merely slow.
pub(super) const LAZY_LEASE_TTL_MS: i64 = 120_000;

/// How long a page edit lock (phase 1, design
/// ~/workspace/qimu-pagelock/DESIGN.md §5.3) may go without
/// a claim or a heartbeat before another client instance
/// may take the surface over. The same 120s as the split
/// lease, deliberately: the editor heartbeats every 30s,
/// so two minutes of silence means the holder is gone or
/// wedged — and a holder provably dead on this machine is
/// taken over at once through the arm's pid_alive fast
/// path, without waiting the TTL out.
pub(super) const EDIT_LOCK_TTL_MS: i64 = 120_000;

/// This client process's split-lease identity: its pid and
/// a per-process boot token (the pid plus the process's
/// start time in ms). The pid alone cannot name an instance
/// across restarts (pids are recycled); the pair can — a
/// restarted process always mints a fresh token, so a dead
/// instance's lease is never mistaken for its successor's.
/// Generated once per process; the worker, the dispatcher
/// and the UI all read the same value.
pub(super) fn lazy_lease_id() -> (i64, String) {
    static ID: std::sync::OnceLock<(i64, String)> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let pid = std::process::id() as i64;
        (pid, format!("{pid}:{}", qimu_core::auth::now_ms()))
    })
    .clone()
}

/// Whether one edit lock row still stands (page edit lock,
/// phase 2 — design ~/workspace/qimu-pagelock/DESIGN.md
/// §5.7): its beat is inside the TTL and its holder process
/// is not provably dead on this machine. `pid_alive` is
/// conservative (an unprovable read counts as alive), so a
/// live holder is never waved through; a crashed holder's
/// row stops standing at once instead of lingering for the
/// TTL — the same rule the claim arm's dead-holder fast
/// path applies, shared by the write gates below and the
/// lock list the version cards read.
fn edit_lock_row_live(h: &EditLockRec, now_ms: i64) -> bool {
    h.beat_ms > now_ms - EDIT_LOCK_TTL_MS
        && u32::try_from(h.holder_pid)
            .is_ok_and(|p| crate::local_store::pid_alive(p))
}

/// The phase-2 write gate (design §5.7): refuse a version
/// write while ANOTHER instance holds the version's edit
/// lock. The keys checked are the ones an editor opening
/// this version would claim (§5.1): the version's own
/// `ver:` key when the row is a draft / working draft, and
/// always its rendition's `work:` key (a published version
/// being edited in another window writes through that one
/// working-draft slot). A lock this very process holds
/// never gates its own writes — the #106 session's own
/// landings pass through several of these arms. A version
/// this library does not hold gates nothing; the caller's
/// own presence check answers for it. The refusal names
/// only what is provable — the version is being edited in
/// another Qimu window, and which action is blocked.
fn edit_lock_gate(store: &Store, version_id: &str, what: &str) -> Result<(), String> {
    let Ok(ver) = store.get_version(version_id) else {
        return Ok(());
    };
    let (pid, boot) = lazy_lease_id();
    let now = qimu_core::auth::now_ms();
    let mut keys = vec![format!("work:{}", ver.rendition_id)];
    if ver.status == "draft" || ver.status == "working" {
        keys.push(format!("ver:{version_id}"));
    }
    for key in &keys {
        if let Ok(Some(h)) = store.edit_lock_holder(key) {
            if h.holder_pid == pid && h.holder_boot == boot {
                continue;
            }
            if edit_lock_row_live(&h, now) {
                return Err(format!(
                    "该版本正被另一个启幕窗口编辑，暂时不能{what}"
                ));
            }
        }
    }
    Ok(())
}

/// Whether (method, path) is a WRITE route this dispatcher
/// claims — the shape-level mirror of dispatch_impl's write
/// arms, in the same order, for the no-local-library throat
/// guard (session.rs's call_work, http.rs's work_call_thread):
/// with no local library open, a write to a claimed route
/// must never reach the server (user ruling 2026-12-02:
/// working data — indexes above all — never touches the
/// server; only an index formally published to the showroom
/// may be pushed up to apply for public release).
///
/// MAINTENANCE BINDING: dispatch_impl's match below is the
/// authority; this predicate is its write-shape shadow. The
/// two cannot share one source without restructuring the
/// dispatcher — its arms decide object ownership against the
/// live store, which a store-less predicate cannot do — so
/// when a write route is added to dispatch_impl, add its
/// shape here too, and vice versa. Family-level shortcuts
/// are NOT safe: several families mix claimed and
/// organization shapes (/v1/showroom/{id}/rename is
/// claimed, /v1/showroom/{id}/review is not;
/// /v1/settings/languages is claimed, the other
/// /v1/settings/* routes are organization surfaces).
pub(super) fn claimed_write(method: &str, path: &str) -> bool {
    if !matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") {
        return false;
    }
    let p = path.split('?').next().unwrap_or(path);
    let seg: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    matches!(
        (method, seg.as_slice()),
        ("POST", ["v1", "import", "propose"])
            | ("POST", ["v1", "import", "open"])
            | ("POST", ["v1", "import", "group"])
            | ("POST", ["v1", "import", "lazy-open"])
            | ("POST", ["v1", "import", "lazy-list"])
            | ("POST", ["v1", "import", "lazy-split"])
            | ("POST", ["v1", "import", "lazy-fail"])
            | ("POST", ["v1", "import", "lazy-forget"])
            | ("POST", ["v1", "import", "lazy-dup-decision"])
            | ("POST", ["v1", "import", "lazy-claim"])
            | ("POST", ["v1", "import"])
            | ("POST", ["v1", "units"])
            | ("POST", ["v1", "units", "move"])
            | ("POST", ["v1", "units", "export-pages"])
            | ("POST", ["v1", "units", "export-entries"])
            | ("PATCH", ["v1", "units", _])
            | ("POST", ["v1", "units", _, "merge-page"])
            | ("POST", ["v1", "units", _, "merge-new-draft"])
            | ("POST", ["v1", "units", _, "merge-dual-route"])
            | ("POST", ["v1", "units", _, "split-out-line"])
            | ("POST", ["v1", "pages", "merge-preview"])
            | ("POST", ["v1", "pages", "merge"])
            | ("POST", ["v1", "pages", "unmerge"])
            | ("POST", ["v1", "pages", "thumb-phash"])
            | ("POST", ["v1", "units", _, "publish"])
            | ("POST", ["v1", "units", _, "page-bindings"])
            | ("POST", ["v1", "units", _, "page-bindings", _, "delete"])
            | ("POST", ["v1", "units", _, "page-bindings", _, "meta"])
            | ("POST", ["v1", "versions", _, "recall"])
            | ("POST", ["v1", "versions", _, "publish-draft"])
            | ("POST", ["v1", "versions", _, "publish-working"])
            | ("POST", ["v1", "versions", _, "insert-at"])
            | ("POST", ["v1", "versions", _, "renumber"])
            | ("POST", ["v1", "versions", _, "reject"])
            | ("POST", ["v1", "versions", _, "restore"])
            | ("POST", ["v1", "versions", "move-pages"])
            | ("POST", ["v1", "versions", "move-pages-split"])
            | ("POST", ["v1", "renditions", _, "seed-working"])
            | ("POST", ["v1", "renditions", _, "insert-version-at"])
            | ("POST", ["v1", "units", _, "use-sel"])
            | ("POST", ["v1", "versions", _, "language"])
            | ("POST", ["v1", "units", _, "move-pages-to-language"])
            | ("POST", ["v1", "units", _, "lang-mount"])
            | ("POST", ["v1", "units", _, "line-order"])
            | ("POST", ["v1", "versions", _, "reorder-pages"])
            | ("POST", ["v1", "versions", _, "insert-pages"])
            | ("POST", ["v1", "versions", _, "remove-pages"])
            | ("POST", ["v1", "versions", _, "delete"])
            | ("PUT", ["v1", "versions", _, "scripts"])
            | ("POST", ["v1", "versions", _, "edit-pages"])
            | ("POST", ["v1", "versions", _, "replace-content"])
            | ("POST", ["v1", "versions", _, "edit-lock"])
            | ("POST", ["v1", "versions", _, "edit-unlock"])
            | ("POST", ["v1", "folders"])
            | ("POST", ["v1", "folders", _, "rename"])
            | ("POST", ["v1", "folders", _, "note"])
            | ("POST", ["v1", "folders", _, "move"])
            | ("DELETE", ["v1", "folders", _])
            | ("POST", ["v1", "folders", _, "delete"])
            | ("POST", ["v1", "folders", _, "color"])
            | ("PUT", ["v1", "settings", "languages"])
            | ("POST", ["v1", "trash"])
            | ("POST", ["v1", "trash", "purge-all"])
            | ("POST", ["v1", "trash", _, "restore"])
            | ("POST", ["v1", "trash", _, "purge"])
            | ("POST", ["v1", "indexes", _, "rename"])
            | ("POST", ["v1", "showroom", _, "rename"])
            | ("POST", ["v1", "indexes", _, "note"])
            | ("POST", ["v1", "indexes"])
            | ("POST", ["v1", "indexes", _, "commits"])
            | ("POST", ["v1", "indexes", _, "tags"])
            | ("POST", ["v1", "indexes", _, "branches"])
            | ("POST", ["v1", "indexes", _, "merge", "preview"])
            | ("POST", ["v1", "indexes", _, "merge"])
            | ("POST", ["v1", "indexes", _, "merge", "batch", "preview"])
            | ("POST", ["v1", "indexes", _, "merge", "batch"])
            | ("POST", ["v1", "indexes", _, "folder"])
            | ("POST", ["v1", "indexes", "reorder"])
            | ("POST", ["v1", "indexes", _, "lifecycle"])
            | ("POST", ["v1", "lang-resolve"])
            | ("POST", ["v1", "attachments"])
            | ("POST", ["v1", "indexes", _, "export"])
            | ("POST", ["v1", "local-messages", "system"])
            | ("POST", ["v1", "local-messages", "merge"])
            | ("POST", ["v1", "local-messages", "read"])
            | ("POST", ["v1", "local-messages", "delete"])
            | ("POST", ["v1", "local-messages", "clear"])
            | ("POST", ["v1", "products"])
            | ("PATCH", ["v1", "products", _])
            | ("POST", ["v1", "products", _, "delete"])
            | ("POST", ["v1", "products", _, "cache"])
            | ("POST", ["v1", "products", _, "uncache"])
            | ("POST", ["v1", "products", _, "materials"])
            | ("POST", ["v1", "products", _, "materials", _, "delete"])
            | ("POST", ["v1", "product-folders"])
            | ("POST", ["v1", "product-folders", _, "delete"])
    )
}

/// How a dispatch attempt ended (the fallthrough split,
/// marking diagnosis 2026-12-03): the old `Option` return
/// conflated two very different non-answers. `NoRoute` —
/// no arm owns this (method, path) shape at all: for a
/// working-data write that is a LOCAL feature gap (the
/// batch55 regression: the language route was deleted
/// locally while the client still called it), and the call
/// seat must say so in local words instead of falling
/// through to REST and surfacing as a network failure.
/// `NotHeld` — an arm owns the shape but this library does
/// not hold the target object: the standing fallthrough to
/// REST for server-owned objects, unchanged. The
/// Option-shaped `dispatch` / `dispatch_ui` keep projecting
/// both to None for their existing callers; `call_work`
/// reads the full outcome through `dispatch_ui_outcome`.
pub(super) enum DispatchOutcome {
    Answered(Result<Value, String>),
    NoRoute,
    NotHeld,
}

impl DispatchOutcome {
    /// The pre-split projection: only an answered call is
    /// Some; both fallthrough kinds become None (REST).
    fn answered(self) -> Option<Result<Value, String>> {
        match self {
            DispatchOutcome::Answered(r) => Some(r),
            DispatchOutcome::NoRoute | DispatchOutcome::NotHeld => None,
        }
    }
}

impl LocalStore {
    /// Working-data dispatcher (local-first P1/P4): serves the REST
    /// paths whose data is working data — import, units, indexes,
    /// folders, trash, search, page editing (page-text / edit-pages
    /// / scripts), attachments, the export registry and index
    /// exports, index graphs — from this local library, with the
    /// exact response shapes and error strings the server handlers
    /// produce (they are thin shells over the same core calls; the
    /// capability checks they add are vacuous for the library's
    /// seeded super owner). Returns None for anything else —
    /// organization surfaces, and the few objects that live on the
    /// server even in local mode (organization showroom items) — so the
    /// caller falls through to REST unchanged. The arms added in
    /// P4 additionally fall through when the target object is not
    /// in this library at all, so a stray organization object can
    /// never be answered from the wrong store. Two showroom arms
    /// are the standing exception to that fall-through (the copy
    /// rule, user rulings 2026-12-02): the trash arm and the
    /// showroom rename arm own the rows this library itself
    /// holds, and a miss is an honest local error, never a
    /// fall-through — deleting or renaming an organization deck
    /// must not land on the server (deletion is a local removal
    /// in the funnel; rename materializes a copy first), so
    /// neither route has a lawful server landing.
    pub fn dispatch(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Option<Result<Value, String>> {
        self.dispatch_throttled(method, path, body, true).answered()
    }

    /// The UI thread's seat at the same throat (session.rs's
    /// call_work — App lives on the frame thread, so every
    /// call_work dispatch runs there): identical routing, but
    /// a busy verdict returns on the FIRST attempt. The
    /// whole-dispatch retry in `dispatch_throttled` exists for
    /// the worker threads (work_call_thread, the import
    /// workers), which can afford to sleep and re-run; on the
    /// UI thread the backoffs plus three more 30s-class
    /// attempts froze the frame loop for minutes behind a
    /// contended writer (106 freeze fix, 2026-12-02; diagnosis
    /// qimu-106hang2 §3). The busy error itself — core's
    /// DB_BUSY_MESSAGE wording — reaches the caller unchanged,
    /// exactly as a retry-exhausted worker call returns it.
    pub fn dispatch_ui(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Option<Result<Value, String>> {
        self.dispatch_throttled(method, path, body, false)
            .answered()
    }

    /// The UI seat's outcome-carrying form (session.rs's
    /// call_work): same routing and same no-retry discipline
    /// as `dispatch_ui`, but the caller sees WHY a call was
    /// not answered locally — no route arm at all, or an arm
    /// whose target object this library does not hold (see
    /// DispatchOutcome).
    pub fn dispatch_ui_outcome(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> DispatchOutcome {
        self.dispatch_throttled(method, path, body, false)
    }

    fn dispatch_throttled(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        retry_busy: bool,
    ) -> DispatchOutcome {
        // Multi-open §4.1 throat retry: this entry is the single
        // throat both working-data callers pass through
        // (call_work on the UI thread, work_call_thread on the
        // import workers), so the retry lives here, once.
        // Contention that outlasts SQLite's own 30s busy timeout
        // surfaces as core's distinct busy wording; the whole
        // dispatch is then re-run a few times with backoff —
        // safe because a busy failure means the failing store
        // call rolled back, and the heavy multi-step arms run
        // their store work inside single core transactions, so
        // a re-run starts from the pre-call state. Any other
        // outcome (success, an unclaimed path's fallthrough, a
        // real error) returns on the first attempt, unchanged.
        // The retry is worker-only since the 106 freeze fix:
        // `retry_busy` is false for the UI thread's seat
        // (dispatch_ui), which takes the first attempt's
        // outcome — busy error included — as final.
        const BACKOFF_MS: [u64; 3] = [200, 500, 1200];
        let mut attempt = 0usize;
        loop {
            let r = self.dispatch_once(method, path, body);
            let busy = matches!(&r, DispatchOutcome::Answered(Err(e)) if is_busy_error(e));
            if !busy || !retry_busy || attempt >= BACKOFF_MS.len() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(BACKOFF_MS[attempt]));
            attempt += 1;
        }
    }

    fn dispatch_once(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> DispatchOutcome {
        // Phase-1 measurement M2 (design §4.1): end-to-end timing
        // of the nine heavy arms — the routes that hold the store
        // lock through CPU/IO work — logged over 20ms when
        // QIMU_PERF_LOG is on. All other routes pass through
        // untimed (a single env-flag read).
        if !crate::perf_enabled() {
            return self.dispatch_impl(method, path, body);
        }
        let t = std::time::Instant::now();
        let r = self.dispatch_impl(method, path, body);
        let ms = t.elapsed().as_millis();
        if ms > 20 && heavy_arm(method, path) {
            crate::perf_log(&format!("arm {method} {path} {ms}ms"));
        }
        r
    }

    fn dispatch_impl(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> DispatchOutcome {
        let (p, q) = match path.split_once('?') {
            Some((p, q)) => (p, q),
            None => (path, ""),
        };
        let seg: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
        let body = body.cloned().unwrap_or(Value::Null);
        // The route match runs in a closure so its arms can use `?`
        // over the core calls; routes this face does not own — and
        // the server-owned objects above — surface as sentinels
        // and become fallthrough outcomes below.
        // The write arms' shapes are mirrored by claimed_write
        // (above) for the no-local throat guard — keep the two
        // in sync when adding a route. The two fallthrough kinds
        // stay apart (DispatchOutcome): an ownership miss inside
        // an arm is UNHANDLED (NotHeld — REST fallthrough), while
        // a shape no arm owns at all hits the match's default arm
        // and is NOROUTE — a missing local arm, which the call
        // seat answers honestly for working-data writes instead
        // of letting it masquerade as a network failure.
        let r = (|| -> Result<Value, String> {
            match (method, seg.as_slice()) {
                // ---- import ----
                ("POST", ["v1", "import", "propose"]) => {
                    let bytes = b64_field(&body, "data_base64")?;
                    let pkg = qimu_core::pptx::Package::load(&bytes)?;
                    let report = qimu_core::propose::propose_blocks(&pkg)?;
                    Ok(serde_json::to_value(&report).unwrap_or_default())
                }
                // Staged import, stage 1 (line ⑤): open the deck —
                // pages land as one-page units and the wall can
                // refresh before grouping runs. Local face only:
                // the server's /v1/import stays the one-shot
                // composition of the same two core stages.
                ("POST", ["v1", "import", "open"]) => {
                    let bytes = b64_field(&body, "data_base64")?;
                    let blocks = import_block_specs(&body);
                    let store = self.lock_timed("POST /v1/import/open");
                    let opened = store.import_open(
                        &str_field(&body, "filename").unwrap_or_default(),
                        &bytes,
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &self.owner.display_name,
                        blocks.as_deref(),
                        opt_str_field(&body, "lang"),
                        bool_field(&body, "per_page"),
                    )?;
                    Ok(serde_json::to_value(&opened).unwrap_or_default())
                }
                // Staged import, stage 2: fold the opened deck's
                // wrappers into section / supplied blocks. The
                // opened state travels in the request body (it is
                // plain data; the store keeps no session state).
                ("POST", ["v1", "import", "group"]) => {
                    let opened: qimu_core::import::ImportOpened =
                        serde_json::from_value(body.get("opened").cloned().unwrap_or_default())
                            .map_err(|e| format!("打开状态无效：{e}"))?;
                    let blocks = import_block_specs(&body);
                    let store = self.lock_timed("POST /v1/import/group");
                    let outcome = store.import_group(
                        &opened,
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &self.owner.display_name,
                        blocks,
                        opt_str_field(&body, "lang"),
                        opt_str_field(&body, "index_folder_id"),
                        bool_field(&body, "per_page"),
                    )?;
                    Ok(json!({
                        "ok": true,
                        "slide_count": outcome.slide_count,
                        "fingerprints_match": outcome.fingerprints_match,
                        "units": outcome.units,
                        "lang_marks": outcome.lang_marks,
                    }))
                }
                // Lazy import (user ruling 2026-11-25): open the
                // deck WITHOUT splitting — wrappers land on the
                // wall immediately, backed by the whole deck — and
                // split it afterwards, one page per call. Local
                // face only; the server's import routes stay
                // one-shot this round.
                ("POST", ["v1", "import", "lazy-open"]) => {
                    let bytes = b64_field(&body, "data_base64")?;
                    let blocks = import_block_specs(&body);
                    let store = self.lock_timed("POST /v1/import/lazy-open");
                    let opened = store.lazy_open(
                        &str_field(&body, "filename").unwrap_or_default(),
                        &bytes,
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &self.owner.display_name,
                        blocks.as_deref(),
                        opt_str_field(&body, "lang"),
                        opt_str_field(&body, "index_folder_id"),
                        bool_field(&body, "per_page"),
                    )?;
                    // The opening instance holds the split
                    // lease from birth (multi-open line 2/3):
                    // claim the fresh record so no second
                    // instance's worker — and no second
                    // duplicate prompt — ever treats this deck
                    // as free. A record lazy_open completed
                    // and deleted inline makes the claim a
                    // harmless no-op (zero rows match).
                    let (lease_pid, lease_boot) = lazy_lease_id();
                    let now = qimu_core::auth::now_ms();
                    let _ = store.claim_pending_import(
                        &opened.pending_id,
                        lease_pid,
                        &lease_boot,
                        now,
                        now - LAZY_LEASE_TTL_MS,
                    );
                    Ok(serde_json::to_value(&opened).unwrap_or_default())
                }
                ("POST", ["v1", "import", "lazy-list"]) => {
                    let store = self.store.lock().unwrap();
                    // Split-lease heartbeat (multi-open line
                    // 2/3): listing is every instance's regular
                    // touch point, so refresh the leases THIS
                    // instance already holds before reading
                    // the states — a live holder's decks never
                    // look expired merely because its worker
                    // went idle. This never takes a deck: rows
                    // leased to another instance, or to
                    // nobody, are untouched by the heartbeat.
                    let (lease_pid, lease_boot) = lazy_lease_id();
                    let _ = store.heartbeat_pending_imports(
                        lease_pid,
                        &lease_boot,
                        qimu_core::auth::now_ms(),
                    );
                    let states = store.lazy_states()?;
                    Ok(serde_json::to_value(&states).unwrap_or_default())
                }
                // Split-lease claim (multi-open line 2/3): the
                // one atomic take-or-refresh, exposed for the
                // duplicate prompt's presentation gate — a
                // client presents the decision only after this
                // call makes it the deck's holder. The worker
                // itself never calls it: its split steps claim
                // through the lazy-split arm directly.
                ("POST", ["v1", "import", "lazy-claim"]) => {
                    let pending_id =
                        str_field(&body, "pending_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let (lease_pid, lease_boot) = lazy_lease_id();
                    let now = qimu_core::auth::now_ms();
                    let claimed = store.claim_pending_import(
                        &pending_id,
                        lease_pid,
                        &lease_boot,
                        now,
                        now - LAZY_LEASE_TTL_MS,
                    )?;
                    let state = store
                        .lazy_states()?
                        .into_iter()
                        .find(|st| st.pending_id == pending_id);
                    Ok(json!({
                        "claimed": claimed,
                        "state": serde_json::to_value(&state).unwrap_or_default(),
                    }))
                }
                // One page per call: the store lock is held for a
                // single page's split, never across a whole deck,
                // so the UI thread never parks behind the worker
                // (the freeze line's F3 discipline).
                ("POST", ["v1", "import", "lazy-split"]) => {
                    let index = body.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let pending_id =
                        str_field(&body, "pending_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    // Split lease (multi-open line 2/3): a
                    // step runs only for the deck's lease
                    // holder. The claim is one atomic UPDATE —
                    // it takes a free or expired deck,
                    // refreshes (heartbeats) the holder's own
                    // lease, and refuses a deck another live
                    // instance holds. A refusal is NOT an
                    // error: the caller gets a `not_owner`
                    // outcome it must drop quietly, because
                    // the other instance is working the deck
                    // and this step's failure accounting must
                    // never mark it failed from over here.
                    let (lease_pid, lease_boot) = lazy_lease_id();
                    let now = qimu_core::auth::now_ms();
                    let claimed = store.claim_pending_import(
                        &pending_id,
                        lease_pid,
                        &lease_boot,
                        now,
                        now - LAZY_LEASE_TTL_MS,
                    )?;
                    if claimed {
                        let outcome = store.lazy_split_page(&pending_id, index)?;
                        Ok(serde_json::to_value(&outcome).unwrap_or_default())
                    } else {
                        Ok(json!({
                            "pending_id": pending_id,
                            "index": index,
                            "split_count": 0,
                            "slide_count": 0,
                            "grouped_units": [],
                            "done": false,
                            "failed": false,
                            "error": "",
                            "not_owner": true,
                        }))
                    }
                }
                // The split worker's retry cap landed: mark the
                // deck failed with the failing step's own error
                // text, so a deterministically failing page ends
                // in the failed presentation instead of spinning
                // the queue forever.
                ("POST", ["v1", "import", "lazy-fail"]) => {
                    let pending_id =
                        str_field(&body, "pending_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    // Split-lease gate (multi-open line 2/3):
                    // only the deck's holder may land its
                    // failure. A non-holder's call returns the
                    // standing state untouched — under the
                    // split arm's discipline its worker never
                    // gets here (its steps are refused first),
                    // so this is the belt behind those braces:
                    // one instance's retry cap must never mark
                    // another instance's deck failed. A record
                    // that does not exist falls through to
                    // lazy_fail, which errors exactly as
                    // before.
                    if store.get_pending_import(&pending_id)?.is_some() {
                        let (lease_pid, lease_boot) = lazy_lease_id();
                        let now = qimu_core::auth::now_ms();
                        if !store.claim_pending_import(
                            &pending_id,
                            lease_pid,
                            &lease_boot,
                            now,
                            now - LAZY_LEASE_TTL_MS,
                        )? {
                            if let Some(state) = store
                                .lazy_states()?
                                .into_iter()
                                .find(|st| st.pending_id == pending_id)
                            {
                                return Ok(
                                    serde_json::to_value(&state).unwrap_or_default()
                                );
                            }
                        }
                    }
                    let state = store.lazy_fail(
                        &pending_id,
                        &str_field(&body, "error").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&state).unwrap_or_default())
                }
                ("POST", ["v1", "import", "lazy-forget"]) => {
                    let store = self.store.lock().unwrap();
                    store.delete_pending_import(
                        &str_field(&body, "pending_id").unwrap_or_default(),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                // Whole-deck duplicate decision (fingerprint
                // dedup phase 1): the user answered the
                // 「已经导入过了」 prompt — proceed releases the
                // held deck to the split worker, anything else
                // discards it at the record level.
                ("POST", ["v1", "import", "lazy-dup-decision"]) => {
                    let proceed = body
                        .get("proceed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let pending_id =
                        str_field(&body, "pending_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    // Split-lease gate (multi-open line 2/3):
                    // the duplicate decision is the lease
                    // holder's alone. A caller that does not
                    // hold the deck — and cannot take it
                    // because another live instance does — is
                    // refused BEFORE anything is recorded, so
                    // a deck can never be answered twice; the
                    // atomic claim is what makes "first answer
                    // wins" a fact rather than a hope. (The
                    // holding instance's prompt is also the
                    // only one ever presented — see
                    // lazy_adopt_state — so this refusal is
                    // the belt behind that braces.) A record
                    // that does not exist falls through to the
                    // core call, which errors exactly as
                    // before.
                    if store.get_pending_import(&pending_id)?.is_some() {
                        let (lease_pid, lease_boot) = lazy_lease_id();
                        let now = qimu_core::auth::now_ms();
                        if !store.claim_pending_import(
                            &pending_id,
                            lease_pid,
                            &lease_boot,
                            now,
                            now - LAZY_LEASE_TTL_MS,
                        )? {
                            return Err(
                                "这份导入正由另一个启幕窗口处理，无法在此作答"
                                    .to_string(),
                            );
                        }
                    }
                    let state = store.lazy_resolve_duplicate(&pending_id, proceed)?;
                    Ok(serde_json::to_value(&state).unwrap_or_default())
                }
                ("POST", ["v1", "import"]) => {
                    let bytes = b64_field(&body, "data_base64")?;
                    let blocks = import_block_specs(&body);
                    let store = self.lock_timed("POST /v1/import");
                    let outcome = store.import_blocks(
                        &str_field(&body, "filename").unwrap_or_default(),
                        &bytes,
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &self.owner.display_name,
                        blocks,
                        opt_str_field(&body, "lang"),
                        opt_str_field(&body, "index_folder_id"),
                        bool_field(&body, "per_page"),
                    )?;
                    Ok(json!({
                        "ok": true,
                        "slide_count": outcome.slide_count,
                        "fingerprints_match": outcome.fingerprints_match,
                        "units": outcome.units,
                        "lang_marks": outcome.lang_marks,
                    }))
                }
                // ---- units ----
                ("POST", ["v1", "units"]) => {
                    let store = self.store.lock().unwrap();
                    let u = store.create_unit(
                        &str_field(&body, "name").unwrap_or_default(),
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &str_field(&body, "maintainer")
                            .unwrap_or_else(|| self.owner.display_name.clone()),
                        &str_field(&body, "lead_lang").unwrap_or_else(|| "zh".to_string()),
                        &str_field(&body, "description").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&u).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "units", "move"]) => {
                    // Content-wall card drag-and-drop (server
                    // `move_units` handler): rehome + reseat a
                    // batch of units; order persists in the
                    // units.sort renumber inside the store.
                    let store = self.store.lock().unwrap();
                    let ids: Vec<String> = body
                        .get("ids")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    store.move_units(
                        &ids,
                        opt_str_field(&body, "folder_id"),
                        opt_str_field(&body, "before_id"),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("GET", ["v1", "units", id]) => {
                    // A unit this library does not hold may be an
                    // organization unit (merged search hits, F7,
                    // open through here): per the P4 discipline
                    // the local face must not answer for objects
                    // it does not own — fall through to REST,
                    // which serves it, or 404s in its own words
                    // when the unit truly does not exist.
                    let store = self.store.lock().unwrap();
                    let unit = match store.get_unit(id) {
                        Ok(u) => u,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    let mut payload = unit_json(&store, &unit);
                    unit_detail_extras(&store, &mut payload, &unit);
                    Ok(payload)
                }
                ("PATCH", ["v1", "units", id]) => {
                    // Header meta edits (rename / intro): mirrors
                    // the server's patch_unit — absent fields keep
                    // their values; folder_id keeps the server's
                    // double-option semantics (absent = keep,
                    // null = clear, string = set).
                    let store = self.store.lock().unwrap();
                    let folder_id = match body.get("folder_id") {
                        None => None,
                        Some(Value::Null) => Some(None),
                        Some(v) => Some(v.as_str()),
                    };
                    let u = store.update_unit(
                        id,
                        str_field(&body, "name").as_deref(),
                        folder_id,
                        str_field(&body, "maintainer").as_deref(),
                        str_field(&body, "description").as_deref(),
                    )?;
                    Ok(serde_json::to_value(&u).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "units", id, "merge-page"]) => {
                    // Card drag onto a card (server
                    // `merge_unit_page` handler): append the
                    // source single-page unit's page to this
                    // unit's draft and dissolve the source. The
                    // store runs every guard before any write.
                    let store = self.store.lock().unwrap();
                    let ver = store.merge_unit_page_into(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({ "version": serde_json::to_value(&ver).unwrap_or(Value::Null) }))
                }
                ("POST", ["v1", "units", id, "merge-new-draft"]) => {
                    // Card drag onto a card (user ruling
                    // 2026-12-02): the source unit's pages are
                    // born as NEW numbered drafts of this
                    // unit — one per source language line
                    // (user ruling 2026-12-03, option A),
                    // each stamped with its own line's
                    // language — nothing it already holds is
                    // touched — and the source dissolves. The
                    // store runs every guard before any write.
                    // Local-dispatch only, like the
                    // move-pages-split arm: the gesture is
                    // gated on a local identity, so no server
                    // route carries it.
                    let store = self.store.lock().unwrap();
                    let vers = store.merge_unit_into_new_draft(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({ "versions": serde_json::to_value(&vers).unwrap_or(Value::Null) }))
                }
                ("POST", ["v1", "units", id, "merge-dual-route"]) => {
                    // Card drag onto a card, dual-route
                    // form (user ruling 2026-12-03): each
                    // source language line is judged
                    // against this unit's languages — a
                    // colliding (or unpublished) line is
                    // born as an unnumbered draft exactly
                    // as in merge-new-draft, a published
                    // line in a language this unit does not
                    // speak is absorbed whole as a formal
                    // version keeping its number, standing
                    // as this block's counterpart version
                    // of that language (block-level
                    // counterpart; no page binding rows are
                    // written). The source dissolves. The
                    // response carries the created versions
                    // plus the renditions the absorb route
                    // created, for the undo capture.
                    // Local-dispatch only, like the
                    // merge-new-draft arm.
                    let store = self.store.lock().unwrap();
                    let (vers, rends, rebinds) = store.merge_unit_dual_route(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "versions": serde_json::to_value(&vers).unwrap_or(Value::Null),
                        "renditions": serde_json::to_value(&rends).unwrap_or(Value::Null),
                        // The absorb route's reference
                        // rebinds (index / assembly entries
                        // and showroom pins re-pointed at
                        // the surviving module), for the
                        // undo capture.
                        "rebinds": serde_json::to_value(&rebinds).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "units", id, "split-out-line"]) => {
                    // Split one language line out of this
                    // unit into a NEW unit of its own (user
                    // ruling 2026-12-03, the mirror of
                    // merge-dual-route): the whole line —
                    // published versions, parked drafts, and
                    // the working draft when its language is
                    // the leaving one — moves with ids,
                    // numbers and language stamps intact;
                    // index / assembly entries, use_sel and
                    // language mounts follow the versions
                    // they name. The store runs the whole
                    // split as one transaction. The response
                    // carries the new unit plus the full
                    // split record, which the client's undo
                    // entry holds verbatim for the composite
                    // Ctrl+Z. Local-dispatch only, like the
                    // merge arms: #105's data is read from
                    // the local store, so a server-original
                    // unit never reaches this arm unmediated
                    // (the standing materialize rule — local
                    // writes land on the local copy, never
                    // back on a server original).
                    let store = self.store.lock().unwrap();
                    let record = store.split_out_language_line(
                        id,
                        &str_field(&body, "lang").unwrap_or_default(),
                        &str_field(&body, "name").unwrap_or_default(),
                    )?;
                    Ok(json!({
                        "unit": serde_json::to_value(&record.new_unit).unwrap_or(Value::Null),
                        "record": serde_json::to_value(&record).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "pages", "merge-preview"]) => {
                    // Page-entity merge confirmation data
                    // (fingerprint phase 2, design §5.5): both
                    // sides' labels, reference counts and
                    // thumbnail sources, the recommended
                    // winner and the live-pin guard's verdict.
                    let store = self.store.lock().unwrap();
                    let preview = store.page_merge_preview(
                        &str_field(&body, "a_id").unwrap_or_default(),
                        &str_field(&body, "b_id").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&preview).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "pages", "merge"]) => {
                    // Page-entity merge (design §5): alias +
                    // variant in the store; the store runs
                    // every guard (same page, live pin) before
                    // any write.
                    let store = self.store.lock().unwrap();
                    let rec = store.merge_pages(
                        &str_field(&body, "winner_id").unwrap_or_default(),
                        &str_field(&body, "loser_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({ "page": serde_json::to_value(&rec).unwrap_or(Value::Null) }))
                }
                ("POST", ["v1", "pages", "unmerge"]) => {
                    // Restore a merged-away page as an
                    // independent entity (design §5.6 — the
                    // merge's formal inverse, also the #406
                    // variant section's restore action).
                    let store = self.store.lock().unwrap();
                    let rec =
                        store.undo_page_merge(&str_field(&body, "loser_id").unwrap_or_default())?;
                    Ok(json!({ "page": serde_json::to_value(&rec).unwrap_or(Value::Null) }))
                }
                ("GET", ["v1", "pages", "suspected-pairs"]) => {
                    // Phase-3 suspected near-duplicates
                    // (design §6): same normalized text,
                    // same aspect ratio, different content
                    // fingerprints. Hint only.
                    let store = self.store.lock().unwrap();
                    let pairs = store.suspected_duplicate_pairs()?;
                    Ok(json!({ "pairs": serde_json::to_value(&pairs).unwrap_or(Value::Null) }))
                }
                ("POST", ["v1", "pages", "thumb-phash"]) => {
                    // Thumbnail perceptual-hash backfill
                    // (fingerprint dedup, suspected
                    // duplicates): the client renders the
                    // page for its thumbnail warm-up, hashes
                    // the render and reports it; the store
                    // keeps the first hash it sees. Signal
                    // data only — never content.
                    let store = self.store.lock().unwrap();
                    let filled = store.fill_page_thumb_phash(
                        &str_field(&body, "page_id").unwrap_or_default(),
                        &str_field(&body, "phash").unwrap_or_default(),
                    )?;
                    Ok(json!({ "filled": filled }))
                }
                ("GET", ["v1", "pages", id, "variants"]) => {
                    // A page's historical variants (design
                    // §5.5): pages merged into it, each
                    // restorable via the unmerge arm. The
                    // resolved (winner) id rides along so the
                    // caller can key its cache on the survivor.
                    let store = self.store.lock().unwrap();
                    let winner = store
                        .page_alias_target(id)?
                        .unwrap_or_else(|| id.to_string());
                    let variants = store.list_page_variants(id)?;
                    Ok(json!({
                        "page_id": winner,
                        "variants": serde_json::to_value(&variants).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "units", id, "publish"]) => {
                    let store = self.store.lock().unwrap();
                    let unit = store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let frag = b64_field(&body, "data_base64")?;
                    // sanity: it must be a valid PPTX fragment
                    qimu_core::pptx::Package::load(&frag)?;
                    let basis = if body
                        .get("new_revision")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        store.bump_unit_revision(id)?
                    } else {
                        unit.current_revision
                    };
                    let rend = store.get_or_create_rendition(
                        id,
                        &str_field(&body, "form").unwrap_or_else(|| "标准".to_string()),
                        &str_field(&body, "lang").unwrap_or_else(|| "zh".to_string()),
                    )?;
                    // The next number bases on the highest
                    // NUMBERED row (next_number_base): the
                    // line's newest row may be an unnumbered
                    // draft (drafts carry no number since
                    // 2026-12-03), whose empty semver the old
                    // latest-based computation failed to
                    // parse.
                    let base = store.next_number_base(&rend.id)?;
                    let inc = match str_field(&body, "bump").as_deref() {
                        Some("major") => qimu_core::Increment::Major,
                        Some("patch") => qimu_core::Increment::Patch,
                        _ => qimu_core::Increment::Minor,
                    };
                    let next = match base {
                        Some(v) => qimu_core::SemVer::parse(&v.semver)?.bumped(inc),
                        None => qimu_core::SemVer::new(1, 0, 0),
                    };
                    let status =
                        str_field(&body, "status").unwrap_or_else(|| "normal".to_string());
                    let ver = if status == "draft" {
                        // A draft birth is UNNUMBERED (user
                        // ruling 2026-12-03): the computed
                        // next number is not reserved for it;
                        // it takes a number only at publish.
                        store.insert_unnumbered_draft(
                            &rend.id,
                            basis,
                            &self.owner.display_name,
                            &str_field(&body, "note").unwrap_or_default(),
                            &frag,
                        )?
                    } else {
                        store.insert_version(
                            &rend.id,
                            next,
                            basis,
                            &self.owner.display_name,
                            &str_field(&body, "note").unwrap_or_default(),
                            &frag,
                            &status,
                        )?
                    };
                    Ok(serde_json::to_value(&ver).unwrap_or(Value::Null))
                }
                ("GET", ["v1", "units", id, "page-bindings"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    // The related read: rows other units filed
                    // against this unit's versions ride along,
                    // so the target side of a cross-unit
                    // binding shows its labels too. Display
                    // only — the core keeps every write scoped
                    // to the owning unit.
                    let bindings = store.list_related_page_bindings(id)?;
                    Ok(json!({ "bindings": bindings }))
                }
                ("POST", ["v1", "units", id, "page-bindings"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    // A body carrying `to_page_id` is a cross-unit
                    // bind (#105 drawer, plan A): it goes through
                    // the core's controlled cross branch, which
                    // verifies the named page entity sits at the
                    // named slot. Same-unit binds (no page id)
                    // keep the original path untouched.
                    let to_page_id = str_field(&body, "to_page_id").unwrap_or_default();
                    let mut b = if to_page_id.is_empty() {
                        store.add_page_binding(
                            id,
                            &str_field(&body, "from_version_id").unwrap_or_default(),
                            body.get("from_slot").and_then(|v| v.as_i64()).unwrap_or(0),
                            &str_field(&body, "to_version_id").unwrap_or_default(),
                            body.get("to_slot").and_then(|v| v.as_i64()).unwrap_or(0),
                            &str_field(&body, "kind").unwrap_or_else(|| "manual".to_string()),
                            &self.owner.display_name,
                        )?
                    } else {
                        store.add_cross_page_binding(
                            id,
                            &str_field(&body, "from_version_id").unwrap_or_default(),
                            body.get("from_slot").and_then(|v| v.as_i64()).unwrap_or(0),
                            &str_field(&body, "to_version_id").unwrap_or_default(),
                            body.get("to_slot").and_then(|v| v.as_i64()).unwrap_or(0),
                            &to_page_id,
                            &self.owner.display_name,
                        )?
                    };
                    // Language attribution (merge-by-language
                    // foundation): creation defaults the row to
                    // the bound page's own language inside the
                    // core; a body that names a `lang` is a
                    // restore / re-file asking for that exact
                    // attribution, applied through the core's
                    // attribution setter.
                    let want_lang = str_field(&body, "lang").unwrap_or_default();
                    let mut b = if !want_lang.is_empty() && lang_code_of(&want_lang) != b.lang {
                        store.set_page_binding_lang(id, &b.id, &want_lang)?
                    } else {
                        b
                    };
                    // A body carrying the #105 maintenance
                    // fields (binding attribution / module
                    // order, user ruling 2026-12-02) applies
                    // them onto the row the add landed — the
                    // undo swap's verbatim restore rides this
                    // door, so a restored row keeps the group
                    // and order it was snapshotted with.
                    let meta_lang = str_field(&body, "lang");
                    let meta_sort = body.get("sort").and_then(|v| v.as_i64());
                    if meta_lang.is_some() || meta_sort.is_some() {
                        let landed_id = b.id.clone();
                        b = store.update_page_binding_meta(
                            id,
                            &landed_id,
                            meta_lang.as_deref(),
                            meta_sort,
                        )?;
                    }
                    Ok(serde_json::to_value(&b).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "units", id, "page-bindings", bid, "delete"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    store.delete_page_binding(id, bid)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "units", id, "page-bindings", bid, "meta"]) => {
                    // #105 binding maintenance (user ruling
                    // 2026-12-02): re-bind （换绑 — rewrite the
                    // row's language group) and module-internal
                    // re-order, in place; absent fields keep
                    // their stored values.
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let b = store.update_page_binding_meta(
                        id,
                        bid,
                        str_field(&body, "lang").as_deref(),
                        body.get("sort").and_then(|v| v.as_i64()),
                    )?;
                    Ok(serde_json::to_value(&b).unwrap_or(Value::Null))
                }
                // ---- versions (working-data reads/writes) ----
                ("GET", ["v1", "versions", id, "fragment"]) => {
                    let store = self.store.lock().unwrap();
                    let ver = store.get_version(id).map_err(|_| NOT_FOUND.to_string())?;
                    let bytes = store.version_fragment_bytes(&ver)?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                        "data_base64": crate::b64e(&bytes),
                    }))
                }
                ("POST", ["v1", "versions", id, "recall"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_version(id).map_err(|_| NOT_FOUND.to_string())?;
                    store.set_version_status(id, "recalled")?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "versions", id, "publish-draft"]) => {
                    // #101 history card 「发布为最新版本」 (server
                    // publish_draft_version): drafts only; the
                    // card's inline publish input may carry a
                    // note that replaces the draft's stored one.
                    // The number is assigned HERE (drafts are
                    // unnumbered since 2026-12-03): the bump
                    // segment, or the binding counterpart's
                    // number when the body carries
                    // match_version_id (binding same-number,
                    // the formalize-on-involvement path).
                    let store = self.store.lock().unwrap();
                    store
                        .get_version(id)
                        .map_err(|_| NOT_FOUND.to_string())?;
                    let note = body
                        .get("note")
                        .and_then(|v| v.as_str())
                        .filter(|n| !n.trim().is_empty());
                    let bump = body.get("bump").and_then(|v| v.as_str());
                    let match_version_id =
                        body.get("match_version_id").and_then(|v| v.as_str());
                    let ver = store.publish_draft(
                        id,
                        note,
                        &self.owner.display_name,
                        bump,
                        match_version_id,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", id, "publish-working"]) => {
                    // Publish governance (server publish_working):
                    // the unnumbered working draft's own row
                    // takes the next minor number in place.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let note = body
                        .get("note")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let bump = body.get("bump").and_then(|v| v.as_str());
                    // Binding same-number (user ruling
                    // 2026-12-03): a binding gesture's
                    // formalization may carry the counterpart
                    // version whose number this draft takes.
                    let match_version_id =
                        body.get("match_version_id").and_then(|v| v.as_str());
                    let ver = store.publish_working_draft(
                        id,
                        note,
                        &self.owner.display_name,
                        bump,
                        match_version_id,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", id, "insert-at"]) => {
                    // 定号插入 (server insert_working_at): number
                    // the working draft into the line after the
                    // base version, cascade-shifting newer
                    // numbers with ledger records.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let base_id = body
                        .get("base_version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let (ver, shifts) = store.insert_working_at(
                        id,
                        base_id,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                        "shifts": shifts
                            .iter()
                            .map(|(from, to)| json!({ "from": from, "to": to }))
                            .collect::<Vec<_>>(),
                    }))
                }
                ("POST", ["v1", "versions", id, "renumber"]) => {
                    // Super-admin manual renumber (server
                    // renumber_version_h). The server face checks
                    // the role; the local face is the owner's own
                    // library and the page only renders the entry
                    // for super — same posture as the other local
                    // governance arms.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let semver = body
                        .get("semver")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let semver = qimu_core::semver::SemVer::parse(semver)?;
                    store.renumber_version_recorded(
                        id,
                        semver,
                        &self.owner.display_name,
                        "超级管理员手动改号",
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "versions", id, "reject"]) => {
                    // 未通过 (server reject_version_h): the
                    // not-passed state with its reason.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let reason = body
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    store.reject_version(id, reason, &self.owner.display_name)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "versions", id, "restore"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    store.restore_version(id)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "renditions", id, "seed-working"]) => {
                    // Birth (or fetch) the rendition's unnumbered
                    // working draft (server seed_working).
                    let store = self.store.lock().unwrap();
                    if store.get_rendition(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let ver = store.seed_working_draft(id, &self.owner.display_name)?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "renditions", id, "insert-version-at"]) => {
                    // 缝位新建版本 (server insert_version_at,
                    // user ruling 2026-12-02): birth a version
                    // holding only the pasted fragment's pages,
                    // numbered into the line at the seam named
                    // by base_version_id (null = the tail seam
                    // behind the oldest version).
                    let store = self.store.lock().unwrap();
                    if store.get_rendition(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let base_id = body
                        .get("base_version_id")
                        .and_then(|v| v.as_str());
                    let bytes = b64_field(&body, "data_base64")?;
                    let (ver, shifts) = store.insert_version_at_seam(
                        id,
                        base_id,
                        &bytes,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                        "shifts": shifts
                            .iter()
                            .map(|(from, to)| json!({ "from": from, "to": to }))
                            .collect::<Vec<_>>(),
                    }))
                }
                ("POST", ["v1", "units", id, "use-sel"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let rendition_id = body
                        .get("rendition_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let version_id = body.get("version_id").and_then(|v| v.as_str());
                    store.set_use_sel(id, rendition_id, version_id)?;
                    Ok(json!({ "ok": true }))
                }
                // Language marking, per-version form (user
                // ruling 2026-12-03, superseding the 2026-12-01
                // whole-line form): relabel ONE version's
                // language. A version this library does not
                // hold falls through to the server face
                // (UNHANDLED), exactly like seed-working.
                ("POST", ["v1", "versions", id, "language"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let lang = body
                        .get("lang")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let ver = store.set_version_language(id, lang)?;
                    Ok(json!({
                        "ok": true,
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                // Language marking, subset form (user ruling
                // 2026-12-01, 16:34): move / copy some pages of
                // one version into the unit's target-language
                // line's working draft (core
                // `move_pages_to_language`). Same fallthrough
                // discipline: a unit this library does not hold
                // is the server face's to answer.
                ("POST", ["v1", "units", id, "move-pages-to-language"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_unit(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let from_version_id = body
                        .get("from_version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let page_ids: Vec<String> = body
                        .get("page_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    let lang = body
                        .get("lang")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let outcome = store.move_pages_to_language(
                        id,
                        from_version_id,
                        &page_ids,
                        lang,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "ok": true,
                        "rendition_id": outcome.rendition_id,
                        "version_id": outcome.version_id,
                        "copied": outcome.copied,
                        "moved": outcome.moved,
                    }))
                }
                ("POST", ["v1", "units", id, "lang-mount"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let version_id = body
                        .get("version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let lang = body
                        .get("lang")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let state = body
                        .get("state")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    store.set_lang_mount(id, version_id, lang, state)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "units", id, "line-order"]) => {
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let rendition_id = body
                        .get("rendition_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let version_ids: Vec<String> = body
                        .get("version_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|x| x.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    let rendition = store
                        .get_rendition(rendition_id)
                        .map_err(|_| NOT_FOUND.to_string())?;
                    if rendition.unit_id != *id {
                        return Err("版本线不属于当前模块".to_string());
                    }
                    let shifts = store.reorder_versions_recorded(
                        rendition_id,
                        &version_ids,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "ok": true,
                        "shifts": shifts
                            .into_iter()
                            .map(|(id, from, to)| json!({ "id": id, "from": from, "to": to }))
                            .collect::<Vec<_>>(),
                    }))
                }
                ("POST", ["v1", "versions", id, "reorder-pages"]) => {
                    // #101 wall drag reorder, governed (server
                    // reorder_version_pages): drafts and the
                    // working draft reorder in place; a published
                    // version's drag seeds the working draft and
                    // lands the order there. Like the scripts arm,
                    // a version this library does not hold falls
                    // through to REST.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let page_ids: Vec<String> = body
                        .get("page_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|x| x.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    edit_lock_gate(&store, id, "调整页面顺序")?;
                    let ver = store.reorder_version_pages(
                        id,
                        &page_ids,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", id, "insert-pages"]) => {
                    // #101 paste landing, governed (server
                    // insert_version_pages): drafts and the
                    // working draft insert in place; a
                    // published version seeds the working draft
                    // and lands the pages there. Like the
                    // reorder arm, a version this library does
                    // not hold falls through to REST.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let at = body
                        .get("at")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let bytes = b64_field(&body, "data_base64")?;
                    edit_lock_gate(&store, id, "插入页面")?;
                    let ver = store.insert_version_pages(
                        id,
                        at,
                        &bytes,
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", id, "remove-pages"]) => {
                    // #31 working-page cut, governed (server
                    // remove_version_pages): draft and working
                    // versions remove in place; published
                    // versions refuse — their pages leave only
                    // through a draft. Like the reorder arm, a
                    // version this library does not hold falls
                    // through to REST.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let page_ids: Vec<String> = body
                        .get("page_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|x| x.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    edit_lock_gate(&store, id, "删除页面")?;
                    let ver = store.remove_draft_pages(id, &page_ids)?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", "move-pages"]) => {
                    // Deferred cut, stage 1 (core
                    // `move_version_pages`): atomically move
                    // pages between two draft / working
                    // versions of this library — bindings follow
                    // page entities, one transaction. Like the
                    // sibling version arms, a source version
                    // this library does not hold falls through
                    // to REST.
                    let store = self.store.lock().unwrap();
                    let src_version_id = body
                        .get("src_version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if store.get_version(src_version_id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let dst_version_id = body
                        .get("dst_version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let page_ids: Vec<String> = body
                        .get("page_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|x| x.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    let dst_pos = body
                        .get("dst_pos")
                        .and_then(|v| v.as_u64())
                        .map(|n| n as usize);
                    edit_lock_gate(&store, src_version_id, "移动页面")?;
                    edit_lock_gate(&store, dst_version_id, "移动页面")?;
                    let report = store.move_version_pages(
                        src_version_id,
                        dst_version_id,
                        &page_ids,
                        dst_pos,
                    )?;
                    Ok(json!({
                        "ok": true,
                        "moved": report.moved,
                        "src_version": report.src_version,
                        "dst_version": report.dst_version,
                    }))
                }
                ("POST", ["v1", "versions", "move-pages-split"]) => {
                    // Deferred cut, wall landing's per-page
                    // form (core `move_version_pages_split`):
                    // one page each out of the source into
                    // several freshly-ensured EMPTY receiving
                    // drafts, the source split and rewritten
                    // once for the whole batch. Like the
                    // sibling arm, a source version this
                    // library does not hold falls through to
                    // REST.
                    let store = self.store.lock().unwrap();
                    let src_version_id = body
                        .get("src_version_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if store.get_version(src_version_id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let legs: Vec<(String, String)> = body
                        .get("legs")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|leg| {
                                    let dst = leg.get("dst_version_id")?.as_str()?;
                                    let page = leg.get("page_id")?.as_str()?;
                                    Some((dst.to_string(), page.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    edit_lock_gate(&store, src_version_id, "移动页面")?;
                    for (dst_id, _) in &legs {
                        edit_lock_gate(&store, dst_id, "移动页面")?;
                    }
                    let report = store.move_version_pages_split(src_version_id, &legs)?;
                    Ok(json!({
                        "ok": true,
                        "moved": report.moved,
                        "src_version": report.src_version,
                        "dst_version": report.dst_version,
                    }))
                }
                ("POST", ["v1", "versions", id, "delete"]) => {
                    // #101 history card 「放弃」 on a draft (server
                    // delete_version): core's delete refuses
                    // versions pinned by live showroom entries.
                    let store = self.store.lock().unwrap();
                    store.get_version(id).map_err(|_| NOT_FOUND.to_string())?;
                    store.delete_version(id)?;
                    Ok(json!({ "ok": true }))
                }
                ("GET", ["v1", "versions", id, "scripts"]) => {
                    // Page edit lock phase 2 (design §5.7):
                    // the CURRENT scripts array of one local
                    // version — the scripts commit sites
                    // re-read it so their save merges the
                    // slots they edited over the live array
                    // instead of overwriting it from a stale
                    // base. A version this library does not
                    // hold falls through to REST.
                    let store = self.store.lock().unwrap();
                    let ver = match store.get_version(id) {
                        Ok(v) => v,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    Ok(json!({ "scripts": ver.scripts }))
                }
                ("GET", ["v1", "versions", id, "page-text"]) => {
                    // P4: the page editor's read side (server
                    // `version_page_text`): the runs + element model
                    // of one page, parsed from the local fragment
                    // with the same core calls. A version this
                    // library does not hold falls through to REST.
                    let page: usize = query_param(q, "page")
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(0);
                    let store = self.store.lock().unwrap();
                    let ver = match store.get_version(id) {
                        Ok(v) => v,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    let bytes = store.version_fragment_bytes(&ver)?;
                    let pkg = Package::load(&bytes)?;
                    let runs = qimu_core::pptx::slide_text_runs(&pkg, page)?;
                    let (slide_cx, slide_cy) = qimu_core::pptx::slide_size(&pkg);
                    let elements =
                        qimu_core::pptx::slide_elements(&pkg, page).unwrap_or_default();
                    Ok(json!({
                        "page": page,
                        "runs": runs,
                        "slide_cx": slide_cx,
                        "slide_cy": slide_cy,
                        "elements": serde_json::to_value(&elements).unwrap_or(json!([])),
                    }))
                }
                ("PUT", ["v1", "versions", id, "scripts"]) => {
                    // P4: speaker-scripts save (server
                    // `put_version_scripts`); never bumps a version.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let scripts: Vec<String> = body
                        .get("scripts")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|x| x.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    edit_lock_gate(&store, id, "修改讲稿")?;
                    store.set_version_scripts(id, &scripts)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "versions", id, "edit-pages"]) => {
                    // P4: the page editor's save (server
                    // `edit_version_pages`, minus its preview_page
                    // branch — previews never travel through the
                    // dispatcher; page_editor's in-process preview
                    // owns them). Applies the request to the local
                    // fragment and inserts the bumped version, with
                    // the server's exact verdicts. A version this
                    // library does not hold falls through to REST.
                    if body.get("preview_page").is_some() {
                        return Err(UNHANDLED.to_string());
                    }
                    let edits_v = body.get("edits").and_then(|v| v.as_array());
                    let ops_v = body.get("ops").and_then(|v| v.as_array());
                    if edits_v.map(|a| a.len()).unwrap_or(0) > 20_000
                        || ops_v.map(|a| a.len()).unwrap_or(0) > 20_000
                    {
                        return Err("编辑操作过多".to_string());
                    }
                    let store = self.lock_timed("POST /v1/versions/:id/edit-pages");
                    let ver = match store.get_version(id) {
                        Ok(v) => v,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    let rend = store.get_rendition(&ver.rendition_id)?;
                    let unit = store.get_unit(&rend.unit_id)?;
                    let bytes = store.version_fragment_bytes(&ver)?;
                    let added_pages = body
                        .get("added_pages")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let mut pkg = Package::load(&bytes)?;
                    qimu_core::pptx::append_blank_slides(&mut pkg, added_pages)?;
                    let mut by_page: std::collections::BTreeMap<
                        usize,
                        Vec<(usize, String)>,
                    > = std::collections::BTreeMap::new();
                    if let Some(edits) = edits_v {
                        for e in edits {
                            let page =
                                e.get("page").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let run =
                                e.get("run").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            let text = str_field(e, "text").unwrap_or_default();
                            by_page.entry(page).or_default().push((run, text));
                        }
                    }
                    let mut applied = added_pages;
                    for (page, edits) in &by_page {
                        applied +=
                            qimu_core::pptx::replace_slide_text_runs(&mut pkg, *page, edits)?;
                    }
                    let empty_ops: Vec<Value> = Vec::new();
                    let ops_by_page = slide_ops_from_json(
                        ops_v.unwrap_or(&empty_ops),
                    )?;
                    for (page, ops) in &ops_by_page {
                        applied += qimu_core::pptx::apply_slide_ops(&mut pkg, *page, ops)?;
                    }
                    if applied == 0 {
                        return Err("没有可应用的修改".to_string());
                    }
                    let pages = qimu_core::pptx::slides(&pkg)?.len();
                    let scripts: Vec<String> = match body.get("scripts") {
                        Some(sv) => {
                            let arr: Vec<String> = sv
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .map(|x| x.as_str().unwrap_or("").to_string())
                                        .collect()
                                })
                                .unwrap_or_default();
                            if arr.len() != pages {
                                return Err("讲稿数量与页面数量不匹配".to_string());
                            }
                            arr
                        }
                        None => {
                            let mut sc = ver.scripts.clone();
                            sc.resize(pages, String::new());
                            sc
                        }
                    };
                    let frag = pkg.to_bytes()?;
                    let basis = if body
                        .get("new_revision")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        store.bump_unit_revision(&unit.id)?
                    } else {
                        unit.current_revision
                    };
                    // Number base: the highest NUMBERED row
                    // (next_number_base) — an unnumbered
                    // draft at the line's head has no number
                    // to parse (drafts are unnumbered since
                    // 2026-12-03).
                    let base = store.next_number_base(&rend.id)?;
                    let inc = match str_field(&body, "bump").as_deref() {
                        Some("major") => qimu_core::Increment::Major,
                        Some("patch") => qimu_core::Increment::Patch,
                        _ => qimu_core::Increment::Minor,
                    };
                    let next = match base {
                        Some(v) => qimu_core::SemVer::parse(&v.semver)?.bumped(inc),
                        None => qimu_core::SemVer::new(1, 0, 0),
                    };
                    let new_ver = store.insert_version_with_scripts(
                        &rend.id,
                        next,
                        basis,
                        &self.owner.display_name,
                        &str_field(&body, "note").unwrap_or_default(),
                        &frag,
                        "normal",
                        Some(&scripts),
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&new_ver).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "versions", id, "replace-content"]) => {
                    // The normal view's overwrite save (publish
                    // governance, server replace_version_content):
                    // whole-fragment content replacement of a
                    // draft / working version in place — the row
                    // keeps its identity, number and status. The
                    // store refuses closed versions; a version
                    // this library does not hold falls through to
                    // REST.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    edit_lock_gate(&store, id, "覆盖保存")?;
                    let frag = b64_field(&body, "data_base64")?;
                    // sanity: it must be a valid PPTX fragment
                    qimu_core::pptx::Package::load(&frag)?;
                    let ver = store.replace_draft_content(id, &frag)?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null)
                    }))
                }
                ("GET", ["v1", "edit-locks"]) => {
                    // Page edit lock visibility (phase 2):
                    // the lock rows that still stand — the
                    // #31 version cards' 「编辑中」 badge reads
                    // them. The gate's liveness rule filters,
                    // so a crashed holder's badge clears with
                    // its lock instead of lingering.
                    let store = self.store.lock().unwrap();
                    let now = qimu_core::auth::now_ms();
                    let locks: Vec<Value> = store
                        .list_edit_locks()
                        .unwrap_or_default()
                        .iter()
                        .filter(|h| edit_lock_row_live(h, now))
                        .map(|h| serde_json::to_value(h).unwrap_or(Value::Null))
                        .collect();
                    Ok(json!({ "locks": locks }))
                }
                ("POST", ["v1", "versions", id, "edit-lock"]) => {
                    // Page edit lock claim / heartbeat (phase
                    // 1, design ~/workspace/qimu-pagelock):
                    // one conditional-UPDATE take-or-refresh
                    // in core, mirroring the split lease's
                    // lazy-claim arm. This arm NEVER falls
                    // through to REST: a version this library
                    // does not hold is answered `absent` here
                    // and the caller proceeds unlocked — the
                    // lock guards local-library versions only,
                    // and a lock request shipped to the server
                    // would guard nothing.
                    let lock_key = str_field(&body, "lock_key").unwrap_or_default();
                    if lock_key.is_empty() {
                        return Err("编辑锁认领缺少锁键".to_string());
                    }
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Ok(json!({ "claimed": false, "absent": true }));
                    }
                    let (pid, boot) = lazy_lease_id();
                    let now = qimu_core::auth::now_ms();
                    let entry_slot =
                        body.get("entry_slot").and_then(|x| x.as_i64()).unwrap_or(-1);
                    let claim = |stale_before: i64| {
                        store.claim_edit_lock(
                            &lock_key,
                            id,
                            &str_field(&body, "unit_id").unwrap_or_default(),
                            &str_field(&body, "rendition_id").unwrap_or_default(),
                            entry_slot,
                            &str_field(&body, "entry_page_id").unwrap_or_default(),
                            pid,
                            &boot,
                            now,
                            stale_before,
                        )
                    };
                    let mut outcome = claim(now - EDIT_LOCK_TTL_MS)?;
                    // Dead-holder fast path (design §5.3): a
                    // holder whose beat is still fresh normally
                    // waits out the TTL — but on this machine a
                    // pid is provable, and a holder process that
                    // is demonstrably gone holds nothing,
                    // whatever its last beat says. Retry the
                    // claim with every beat counting as stale.
                    // pid_alive is conservative (unprovable
                    // reads as alive), so a live holder's lock
                    // is never taken through here.
                    if !outcome.0 {
                        let holder_dead = outcome.1.as_ref().is_some_and(|h| {
                            h.holder_pid > 0
                                && h.holder_pid != pid
                                && u32::try_from(h.holder_pid)
                                    .is_ok_and(|p| !crate::local_store::pid_alive(p))
                        });
                        if holder_dead {
                            outcome = claim(now)?;
                        }
                    }
                    let (claimed, holder) = outcome;
                    Ok(json!({
                        "claimed": claimed,
                        "holder": serde_json::to_value(&holder).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "versions", _, "edit-unlock"]) => {
                    // Page edit lock release (phase 1): the
                    // core delete is identity-checked, so a
                    // release can only ever drop the caller's
                    // own row. A missing lock is fine — release
                    // is idempotent, and the TTL plus the
                    // dead-holder fast path backstop every
                    // close path that never reaches here.
                    let lock_key = str_field(&body, "lock_key").unwrap_or_default();
                    if !lock_key.is_empty() {
                        let store = self.store.lock().unwrap();
                        let (pid, boot) = lazy_lease_id();
                        store.release_edit_lock(&lock_key, pid, &boot)?;
                    }
                    Ok(json!({ "ok": true }))
                }
                // ---- folders ----
                ("GET", ["v1", "folders"]) => {
                    let store = self.store.lock().unwrap();
                    // ?scope= limits the list to one sidebar tree
                    // (sidebar isolation); without it the full
                    // list is served, every row carrying its scope.
                    let folders = match query_param(q, "scope") {
                        Some(scope) => store.list_folders_in(&scope),
                        None => store.list_folders(),
                    }
                    .map(values_of)
                    .unwrap_or_default();
                    Ok(json!({ "folders": folders }))
                }
                ("POST", ["v1", "folders"]) => {
                    let store = self.store.lock().unwrap();
                    let f = store.create_folder(
                        &str_field(&body, "name").unwrap_or_default(),
                        opt_str_field(&body, "parent_id"),
                        opt_str_field(&body, "scope").unwrap_or("showroom"),
                        opt_str_field(&body, "after_id"),
                    )?;
                    Ok(serde_json::to_value(&f).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "folders", id, "rename"]) => {
                    let store = self.store.lock().unwrap();
                    store.rename_folder(id, &str_field(&body, "name").unwrap_or_default())?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "folders", id, "note"]) => {
                    let store = self.store.lock().unwrap();
                    store.set_folder_note(id, &str_field(&body, "note").unwrap_or_default())?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "folders", id, "move"]) => {
                    let store = self.store.lock().unwrap();
                    store.move_folder(
                        id,
                        opt_str_field(&body, "parent_id"),
                        opt_str_field(&body, "before_id"),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("DELETE", ["v1", "folders", id]) => {
                    // Compatibility face of POST .../delete with
                    // mode "lift" (see the server route).
                    let store = self.store.lock().unwrap();
                    store.delete_folder(id, FolderDeleteMode::Lift, &self.owner.display_name)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "folders", id, "delete"]) => {
                    // The delete dialog's two shapes (user ruling
                    // 2026-11-24): "lift" keeps the contents one
                    // level up; "trash" sends the subtree's
                    // contents to the trash. Trash rows record the
                    // owner the same way this face's single-item
                    // trash path does (display name).
                    let mode = match str_field(&body, "mode").as_deref() {
                        Some("lift") => FolderDeleteMode::Lift,
                        Some("trash") => FolderDeleteMode::Trash,
                        other => {
                            return Err(format!(
                                "unknown delete mode: {}",
                                other.unwrap_or_default()
                            ))
                        }
                    };
                    let store = self.lock_timed("POST /v1/folders/:id/delete");
                    store.delete_folder(id, mode, &self.owner.display_name)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "folders", id, "color"]) => {
                    let store = self.store.lock().unwrap();
                    store.set_folder_color(id, opt_str_field(&body, "color"))?;
                    let folder = store
                        .list_folders()
                        .unwrap_or_default()
                        .into_iter()
                        .find(|f| f.id == *id);
                    Ok(serde_json::to_value(&folder).unwrap_or(Value::Null))
                }
                // ---- settings: content languages (language
                // module D1, user ruling 2026-12-01) ----
                // The local library's own copy of the global
                // language list: the settings page's list lives
                // on the organization server, but a purely local
                // user must be able to read and extend the list
                // too (#105's add-language writes here when no
                // server session is attached). Same payload
                // shape as the server's routes_auth::languages;
                // codes are derived from the names with the
                // shared table (content_detail::lang_code_of),
                // never stored.
                ("GET", ["v1", "settings", "languages"]) => {
                    let store = self.lock_timed("GET /v1/settings/languages");
                    let names = local_language_names(&store);
                    let mut codes: Vec<String> = Vec::new();
                    for name in &names {
                        let code = lang_code_of(name);
                        if !code.is_empty() && !codes.contains(&code) {
                            codes.push(code);
                        }
                    }
                    // The languages with content in this
                    // library (language priority, user ruling
                    // 2026-12-02): the settings language
                    // manager refuses to delete these.
                    let mut used_codes: Vec<String> = Vec::new();
                    for raw in store.languages_in_use()? {
                        let code = lang_code_of(&raw);
                        if !code.is_empty() && !used_codes.contains(&code) {
                            used_codes.push(code);
                        }
                    }
                    Ok(json!({
                        "languages": names,
                        "codes": codes,
                        "used_codes": used_codes,
                    }))
                }
                ("PUT", ["v1", "settings", "languages"]) => {
                    let names: Vec<String> = body
                        .get("languages")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let store = self.lock_timed("PUT /v1/settings/languages");
                    store.set_setting("languages", &json!(names).to_string())?;
                    Ok(json!({ "ok": true }))
                }
                // ---- trash ----
                ("GET", ["v1", "trash"]) => {
                    let store = self.lock_timed("GET /v1/trash");
                    let rows = store.trash_list()?;
                    let mut items = Vec::new();
                    for row in rows {
                        let (cover, pages) = trash_cover(&store, &row);
                        let mut v = serde_json::to_value(&row).unwrap_or(Value::Null);
                        v["cover_version_id"] = json!(cover);
                        v["page_count"] = json!(pages);
                        items.push(v);
                    }
                    Ok(json!({ "items": items }))
                }
                ("POST", ["v1", "trash"]) => {
                    let kind = str_field(&body, "kind").unwrap_or_default();
                    let object_id = str_field(&body, "object_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let (title, origin) = match kind.as_str() {
                        "index" => {
                            let idx = store
                                .get_index(&object_id)
                                .map_err(|_| NOT_FOUND.to_string())?;
                            (
                                idx.name.clone(),
                                trash_origin(&store, idx.folder_id.as_deref(), "索引页"),
                            )
                        }
                        "unit" => {
                            let unit = store
                                .get_unit(&object_id)
                                .map_err(|_| NOT_FOUND.to_string())?;
                            (
                                unit.name.clone(),
                                trash_origin(&store, unit.folder_id.as_deref(), "页面"),
                            )
                        }
                        "version" => {
                            // A history version files under its
                            // owning block: the row's title names
                            // the block and the version, its origin
                            // is the block's home — the trash page
                            // groups it with the 页面 category.
                            // The pin guard rides along inside
                            // Store::trash_add.
                            let ver = store
                                .get_version(&object_id)
                                .map_err(|_| NOT_FOUND.to_string())?;
                            let rend = store
                                .get_rendition(&ver.rendition_id)
                                .map_err(|_| NOT_FOUND.to_string())?;
                            let unit = store
                                .get_unit(&rend.unit_id)
                                .map_err(|_| NOT_FOUND.to_string())?;
                            (
                                format!("{} · v{}", unit.name, ver.semver),
                                trash_origin(&store, unit.folder_id.as_deref(), "页面"),
                            )
                        }
                        "showroom" => {
                            // A showroom row THIS library holds
                            // (bundled-server era rows, local
                            // landings) trashes locally, with the
                            // server handler's title and origin
                            // (演示厅). A row this library does not
                            // hold is an organization item — and
                            // since the deletion exception (user
                            // ruling 2026-12-02 15:36) its delete
                            // is a local removal in the funnel,
                            // which never sends this route an
                            // organization id. A miss here has no
                            // lawful landing: falling through
                            // would write a trash row on the
                            // server for a deck the copy rule
                            // forbids touching, so the arm
                            // answers with the honest local error
                            // instead of the UNHANDLED sentinel.
                            let item = match store.get_showroom(&object_id) {
                                Ok(Some(it)) => it,
                                Ok(None) => {
                                    return Err(
                                        "本地库中没有这份演示，无法移入回收站"
                                            .to_string(),
                                    )
                                }
                                Err(e) => return Err(e),
                            };
                            (item.title.clone(), "演示厅".to_string())
                        }
                        _ => return Err("unknown trash kind".to_string()),
                    };
                    let rec = store.trash_add(
                        &kind,
                        &object_id,
                        &title,
                        &origin,
                        &self.owner.display_name,
                    )?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "trash", "purge-all"]) => {
                    let store = self.store.lock().unwrap();
                    let rows = store.trash_list()?;
                    let mut purged = 0usize;
                    let mut failed: Vec<Value> = Vec::new();
                    for row in rows {
                        match store.trash_purge(&row.id) {
                            Ok(_) => purged += 1,
                            Err(e) => failed.push(json!({
                                "id": row.id,
                                "kind": row.kind,
                                "title": row.title,
                                "error": e,
                            })),
                        }
                    }
                    // The failures ride along by name and
                    // reason: the caller (EmptyTrash) reports
                    // which rows stayed and why instead of
                    // announcing an empty bin over rows the
                    // pin guard kept (trash-delete diagnosis
                    // 2026-12-03).
                    Ok(json!({ "purged": purged, "failed": failed }))
                }
                ("POST", ["v1", "trash", id, "restore"]) => {
                    let store = self.store.lock().unwrap();
                    if store.trash_get(id).is_err() {
                        // Not one of this library's rows — an
                        // organization row the server owns.
                        return Err(UNHANDLED.to_string());
                    }
                    let rec = store.trash_restore(id)?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "trash", id, "purge"]) => {
                    let store = self.store.lock().unwrap();
                    if store.trash_get(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let rec = store.trash_purge(id)?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                // ---- search ----
                ("GET", ["v1", "search"]) => {
                    let query = query_param(q, "q").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let hits = store.search(&query, None)?;
                    let out: Vec<Value> = hits
                        .iter()
                        .map(|(u, v)| json!({ "unit": u, "version": v }))
                        .collect();
                    Ok(json!({ "hits": out }))
                }
                // ---- indexes ----
                ("GET", ["v1", "indexes", id]) => {
                    let branch = query_param(q, "branch").unwrap_or_else(|| "main".to_string());
                    match self.index_detail(id, &branch) {
                        Some(d) => Ok(d),
                        None => Err(NOT_FOUND.to_string()),
                    }
                }
                ("POST", ["v1", "indexes", id, "rename"]) => {
                    let store = self.store.lock().unwrap();
                    store.rename_index(id, &str_field(&body, "name").unwrap_or_default())?;
                    Ok(json!({ "ok": true }))
                }
                // ---- showroom ----
                ("POST", ["v1", "showroom", id, "rename"]) => {
                    // The std_title's deck rename: a row THIS
                    // library holds renames locally. A row it
                    // does not hold is an organization item —
                    // and the funnel materializes those into a
                    // local copy BEFORE this route is called
                    // (the copy rule: a rename never writes to
                    // the server original), so a miss here has
                    // no lawful landing either: falling through
                    // would rename the server's deck. The arm
                    // answers with the honest local error, the
                    // trash arm's discipline.
                    let store = self.store.lock().unwrap();
                    match store.get_showroom(id) {
                        Ok(Some(_)) => {
                            store.rename_showroom(
                                id,
                                &str_field(&body, "name").unwrap_or_default(),
                            )?;
                            Ok(json!({ "ok": true }))
                        }
                        Ok(None) => {
                            Err("本地库中没有这份演示，无法重命名".to_string())
                        }
                        Err(e) => return Err(e),
                    }
                }
                ("POST", ["v1", "indexes", id, "note"]) => {
                    let store = self.store.lock().unwrap();
                    store.set_index_note(id, &str_field(&body, "note").unwrap_or_default())?;
                    Ok(json!({ "ok": true }))
                }
                ("GET", ["v1", "indexes", id, "push-preview"]) => {
                    let branch = query_param(q, "branch").unwrap_or_else(|| "main".to_string());
                    match self.push_preview(id, &branch) {
                        Some(preview) => preview,
                        None => Err(NOT_FOUND.to_string()),
                    }
                }
                ("GET", ["v1", "indexes", id, "commits"]) => {
                    let branch = query_param(q, "branch").unwrap_or_else(|| "main".to_string());
                    let store = self.store.lock().unwrap();
                    let commits = store.list_commits(id, &branch)?;
                    Ok(json!({ "commits": commits }))
                }
                ("GET", ["v1", "indexes", id, "snapshot"]) => {
                    // The historical snapshot of one commit
                    // (snapshot design §3): the commit record
                    // plus its entries resolved as of the
                    // commit's own creation time, computed
                    // from this library's store in-process.
                    // An index this library does not hold
                    // falls through to the data's own side.
                    let store = self.store.lock().unwrap();
                    if store.get_index(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let commit_id = query_param(q, "commit").unwrap_or_default();
                    let commit = store.get_commit(&commit_id)?;
                    if commit.index_id != *id {
                        return Err(NOT_FOUND.to_string());
                    }
                    Ok(json!({
                        "commit": serde_json::to_value(&commit)
                            .unwrap_or(Value::Null),
                        "resolved_entries": resolved_entries_at(&store, &commit),
                    }))
                }
                ("POST", ["v1", "indexes"]) => {
                    let entries: Vec<qimu_core::model::IndexEntry> = body
                        .get("entries")
                        .and_then(|e| e.as_array())
                        .map(|arr| arr.iter().map(index_entry_from_json).collect())
                        .unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let idx = store.create_index(
                        &str_field(&body, "name").unwrap_or_default(),
                        opt_str_field(&body, "folder_id"),
                        &str_field(&body, "group_id").unwrap_or_default(),
                        &self.owner.display_name,
                        &str_field(&body, "scope").unwrap_or_else(|| "company".to_string()),
                        entries,
                    )?;
                    Ok(serde_json::to_value(&idx).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "commits"]) => {
                    let entries: Vec<qimu_core::model::IndexEntry> = serde_json::from_value(
                        body.get("entries").cloned().unwrap_or(json!([])),
                    )
                    .map_err(|e| e.to_string())?;
                    let store = self.store.lock().unwrap();
                    let c = store.create_commit(
                        id,
                        &str_field(&body, "branch").unwrap_or_else(|| "main".to_string()),
                        &self.owner.display_name,
                        &str_field(&body, "message").unwrap_or_default(),
                        entries,
                    )?;
                    Ok(serde_json::to_value(&c).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "tags"]) => {
                    let store = self.store.lock().unwrap();
                    let t = store.create_tag(
                        id,
                        &str_field(&body, "branch").unwrap_or_else(|| "main".to_string()),
                        &str_field(&body, "name").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&t).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "branches"]) => {
                    let store = self.store.lock().unwrap();
                    store.create_branch_at(
                        id,
                        &str_field(&body, "name").unwrap_or_default(),
                        &str_field(&body, "from").unwrap_or_else(|| "main".to_string()),
                        opt_str_field(&body, "from_commit"),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "indexes", id, "merge", "preview"]) => {
                    let store = self.store.lock().unwrap();
                    let p = store.preview_merge(
                        id,
                        &str_field(&body, "from").unwrap_or_default(),
                        &str_field(&body, "into").unwrap_or_else(|| "main".to_string()),
                    )?;
                    Ok(serde_json::to_value(&p).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "merge"]) => {
                    let resolutions: std::collections::HashMap<
                        String,
                        qimu_core::store::MergeResolution,
                    > = match body.get("resolutions") {
                        Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                            .map_err(|e| format!("冲突裁决参数格式无效：{e}"))?,
                        _ => Default::default(),
                    };
                    let store = self.store.lock().unwrap();
                    let c = store.execute_merge_resolved(
                        id,
                        &str_field(&body, "from").unwrap_or_default(),
                        &str_field(&body, "into").unwrap_or_else(|| "main".to_string()),
                        &self.owner.display_name,
                        &resolutions,
                    )?;
                    Ok(json!({ "commit": c }))
                }
                ("POST", ["v1", "indexes", id, "merge", "batch", "preview"]) => {
                    // The GUI only calls the queue endpoints, so without
                    // these two a local-only library (no server) failed
                    // every merge at the preview step. Order matters in
                    // a queue and `from` is an array, not a set.
                    let from = merge_queue_field(&body);
                    let store = self.store.lock().unwrap();
                    let p = store.preview_merge_batch(
                        id,
                        &from,
                        &str_field(&body, "into").unwrap_or_else(|| "main".to_string()),
                    )?;
                    Ok(serde_json::to_value(&p).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "merge", "batch"]) => {
                    let from = merge_queue_field(&body);
                    let resolutions: std::collections::HashMap<
                        String,
                        std::collections::HashMap<String, qimu_core::store::MergeResolution>,
                    > = match body.get("resolutions") {
                        Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                            .map_err(|e| format!("冲突裁决参数格式无效：{e}"))?,
                        _ => Default::default(),
                    };
                    let store = self.store.lock().unwrap();
                    let out = store.execute_merge_batch(
                        id,
                        &from,
                        &str_field(&body, "into").unwrap_or_else(|| "main".to_string()),
                        &self.owner.display_name,
                        &resolutions,
                    )?;
                    Ok(serde_json::to_value(&out).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "indexes", id, "folder"]) => {
                    let store = self.store.lock().unwrap();
                    store.move_index_to_folder(id, opt_str_field(&body, "folder_id"))?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "indexes", "reorder"]) => {
                    // Index overview card drag-and-drop (local
                    // only — indexes never touch the server):
                    // reseat a batch inside its shared home
                    // folder group; seats persist in the
                    // indexes_tbl.seat renumber inside the
                    // store. The batch's group is the batch's
                    // own business (a cross-folder batch is a
                    // rehome and the store refuses it), so no
                    // folder_id rides along.
                    let store = self.store.lock().unwrap();
                    let ids: Vec<String> = body
                        .get("ids")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    store.reseat_indexes(&ids, opt_str_field(&body, "before_id"))?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "indexes", id, "lifecycle"]) => {
                    let store = self.store.lock().unwrap();
                    store.set_index_lifecycle(
                        id,
                        &str_field(&body, "lifecycle").unwrap_or_default(),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "lang-resolve"]) => {
                    // Whole-index / whole-showroom language
                    // switching (langswitch line A, user
                    // ruling 2026-12-03): the batch
                    // counterpart resolution is a pure local
                    // library read. Indexes never touch the
                    // server and the server implements no
                    // such route, so the arm lives here only
                    // — the switch's landing versions are
                    // resolved from this library or not at
                    // all. When NO item's source version
                    // stands in this library (an organization
                    // showroom's pages, whose content is not
                    // local), the call is not ours to answer
                    // and falls through, honestly unresolvable
                    // in this phase.
                    let store = self.store.lock().unwrap();
                    let lang = str_field(&body, "lang").unwrap_or_default();
                    let items: Vec<qimu_core::store::LangSwitchItem> =
                        serde_json::from_value(
                            body.get("items").cloned().unwrap_or(Value::Null),
                        )
                        .unwrap_or_default();
                    if !items.is_empty()
                        && !items
                            .iter()
                            .any(|it| store.get_version(&it.version_id).is_ok())
                    {
                        return Err(UNHANDLED.to_string());
                    }
                    let outcome = store.lang_switch_resolve(&items, &lang);
                    Ok(serde_json::to_value(&outcome).unwrap_or(Value::Null))
                }
                // ---- attachments (P4) ----
                ("POST", ["v1", "attachments"]) => {
                    // Attachments hang off units and indexes — this
                    // library's working data. A parent this library
                    // does not hold falls through to REST.
                    let parent_id = str_field(&body, "parent_id").unwrap_or_default();
                    let store = self.lock_timed("POST /v1/attachments");
                    if store.get_unit(&parent_id).is_err()
                        && store.get_index(&parent_id).is_err()
                    {
                        return Err(UNHANDLED.to_string());
                    }
                    let bytes = b64_field(&body, "data_base64")?;
                    let rec = store.insert_attachment(
                        &str_field(&body, "parent_type").unwrap_or_default(),
                        &parent_id,
                        &str_field(&body, "filename").unwrap_or_default(),
                        &bytes,
                        &self.owner.display_name,
                    )?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                ("GET", ["v1", "attachments"]) => {
                    let parent = query_param(q, "parent_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    if store.get_unit(&parent).is_err()
                        && store.get_index(&parent).is_err()
                    {
                        return Err(UNHANDLED.to_string());
                    }
                    let rows = store.list_attachments(&parent)?;
                    Ok(json!({ "attachments": values_of(rows) }))
                }
                ("GET", ["v1", "attachments", id, "download"]) => {
                    let store = self.store.lock().unwrap();
                    let rec = match store.get_attachment(id) {
                        Ok(r) => r,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    let bytes = store.file_get(&rec.hash)?;
                    Ok(json!({
                        "filename": rec.filename,
                        "data_base64": crate::b64e(&bytes),
                    }))
                }
                // ---- export registry + index export (P4) ----
                ("GET", ["v1", "exports"]) => {
                    let store = self.store.lock().unwrap();
                    let rows =
                        store.list_exports(query_param(q, "index_id").as_deref())?;
                    Ok(json!({ "exports": values_of(rows) }))
                }
                ("POST", ["v1", "indexes", id, "export"]) => {
                    // The index export the detail page's 导出 runs
                    // (server `export_index`): resolve the commit
                    // (a tag on the branch, else the branch head),
                    // assemble in-process, register the export and
                    // return the deck inline — same response shape,
                    // same personalization verdicts.
                    let store = self.lock_timed("POST /v1/indexes/:id/export");
                    if store.get_index(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let branch =
                        str_field(&body, "branch").unwrap_or_else(|| "main".to_string());
                    let commit = if let Some(commit_id) = str_field(&body, "commit_id") {
                        // Snapshot export (snapshot design
                        // §3): this exact commit, wherever it
                        // sits; a foreign commit id is a
                        // not-found, never another index's deck.
                        let commit = store.get_commit(&commit_id)?;
                        if commit.index_id != *id {
                            return Err(NOT_FOUND.to_string());
                        }
                        commit
                    } else if let Some(tag_name) = str_field(&body, "tag") {
                        let tags = store.list_tags(id)?;
                        let tag = tags
                            .iter()
                            .find(|t| t.name == tag_name && t.branch == branch)
                            .ok_or_else(|| "标签不存在".to_string())?;
                        store.get_commit(&tag.commit_id)?
                    } else {
                        let head = store
                            .branch_head(id, &branch)?
                            .ok_or_else(|| "分支尚无提交".to_string())?;
                        store.get_commit(&head)?
                    };
                    // A commit-addressed export records the
                    // commit's own branch, not the request's
                    // defaulted one.
                    let branch = if str_field(&body, "commit_id").is_some() {
                        commit.branch.clone()
                    } else {
                        branch
                    };
                    let kind =
                        str_field(&body, "kind").unwrap_or_else(|| "personal".to_string());
                    let include_notes = body
                        .get("include_notes")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let as_of = if body.get("as_of").and_then(|v| v.as_bool()) == Some(true) {
                        Some(commit.created_ms)
                    } else {
                        None
                    };
                    let source = SourceRef {
                        index_id: id.to_string(),
                        branch: branch.clone(),
                        commit_id: commit.id.clone(),
                        tag: str_field(&body, "tag"),
                    };
                    let (deck, manifest, page_count) = build_deck_local_asof(
                        &store,
                        &self.owner,
                        &commit.entries,
                        Some(source),
                        &kind,
                        include_notes,
                        as_of,
                    )?;
                    // Export gate: a structurally broken package is
                    // refused here — never registered as an export,
                    // never handed to the caller — with the problem
                    // list as the error.
                    qimu_core::pptx::check_exportable(&deck)?;
                    let export_id = qimu_core::auth::new_id("exp");
                    let deck_hash = store.file_put(&deck)?;
                    store.insert_export(&qimu_core::store::ExportRec {
                        id: export_id.clone(),
                        index_id: id.to_string(),
                        branch: branch.clone(),
                        commit_id: commit.id.clone(),
                        tag: str_field(&body, "tag"),
                        user_id: self.owner.id.clone(),
                        created_ms: qimu_core::auth::now_ms(),
                        deck_hash,
                        page_count,
                        kind: kind.clone(),
                        deck_id: manifest.deck_id.clone(),
                        manifest_json: serde_json::to_string(&manifest)
                            .unwrap_or_default(),
                    })?;
                    Ok(json!({
                        "export_id": export_id,
                        "page_count": page_count,
                        "manifest": serde_json::to_value(&manifest)
                            .unwrap_or(Value::Null),
                        "data_base64": crate::b64e(&deck),
                    }))
                }
                ("POST", ["v1", "units", "export-pages"]) => {
                    // Selection export (#30 / #31 / #105, user
                    // ruling 2026-12-02): the faces' resolved
                    // page selections (unit_pages_entries'
                    // locked + excerpt entries) assembled by
                    // the very build_deck_local_asof the index
                    // export above runs — same derivative /
                    // pruning / personalization gates, same
                    // exportable verdict. No export record: the
                    // registry is per-index (its rows key on an
                    // index and a commit) and a page selection
                    // has neither. A first target outside this
                    // library falls through like the other P4
                    // arms.
                    let store = self.lock_timed("POST /v1/units/export-pages");
                    let specs = unit_pages_specs_of(&body);
                    if specs.is_empty() {
                        return Err(tr("没有可导出的页面").into());
                    }
                    if store.get_unit(&specs[0].unit_id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let kind = str_field(&body, "kind").unwrap_or_else(|| "personal".to_string());
                    let include_notes = body
                        .get("include_notes")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let entries = unit_pages_entries(&store, &specs)?;
                    let (deck, _manifest, page_count) = build_deck_local_asof(
                        &store,
                        &self.owner,
                        &entries,
                        None,
                        &kind,
                        include_notes,
                        None,
                    )?;
                    qimu_core::pptx::check_exportable(&deck)?;
                    Ok(json!({
                        "page_count": page_count,
                        "data_base64": crate::b64e(&deck),
                    }))
                }
                ("POST", ["v1", "units", "export-entries"]) => {
                    // Switched-view export (langswitch follow-up,
                    // user ruling 2026-12-03): an index or deck
                    // detail standing in a switched language view
                    // exports the pages it DISPLAYS — the
                    // resolved entry set (kept entries on their
                    // own pages, bound / backtracked entries on
                    // the counterpart's home pages, missing
                    // entries on the original pages they still
                    // show) — not the by-id assembly, which
                    // would silently hand back the original
                    // language. The faces send the display set
                    // as explicit (unit, version, page) triples
                    // in display order; entry_set_entries turns
                    // them into locked entries and the standing
                    // build_deck_local_asof assembles them —
                    // same derivatives / pruning /
                    // personalization gates, same exportable
                    // verdict as the index export. No export
                    // record: the registry keys on an index and
                    // a commit, and a switched view is neither
                    // (the export-pages arm's reasoning). Local
                    // only, like every export arm here: a first
                    // page whose version is not in this library
                    // falls through.
                    let store = self.lock_timed("POST /v1/units/export-entries");
                    let pages = entry_set_pages_of(&body);
                    if pages.is_empty() {
                        return Err(tr("没有可导出的页面").into());
                    }
                    if store.get_version(&pages[0].version_id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let kind =
                        str_field(&body, "kind").unwrap_or_else(|| "personal".to_string());
                    let include_notes = body
                        .get("include_notes")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let entries = entry_set_entries(&store, &pages)?;
                    let (deck, _manifest, page_count) = build_deck_local_asof(
                        &store,
                        &self.owner,
                        &entries,
                        None,
                        &kind,
                        include_notes,
                        None,
                    )?;
                    qimu_core::pptx::check_exportable(&deck)?;
                    Ok(json!({
                        "page_count": page_count,
                        "data_base64": crate::b64e(&deck),
                    }))
                }
                // ---- index graphs (P4) ----
                ("GET", ["v1", "index-graphs"]) => {
                    let store = self.store.lock().unwrap();
                    let mut graphs = std::collections::BTreeMap::new();
                    if let Some(id) = query_param(q, "index_id") {
                        if store.get_index(&id).is_err() {
                            return Err(UNHANDLED.to_string());
                        }
                        graphs.insert(id.clone(), store.index_graph(&id)?);
                    } else {
                        for index in store.list_indexes(None)? {
                            let graph = store.index_graph(&index.id)?;
                            graphs.insert(index.id.clone(), graph);
                        }
                    }
                    Ok(json!({
                        "graphs": serde_json::to_value(&graphs).unwrap_or_default()
                    }))
                }
                // ---- message center (full version, 2026-11-25):
                // the local mirror's faces. Local-only paths —
                // the server has no /v1/local-messages; when no
                // local library is open these calls fall through
                // and fail there, which the App treats as "no
                // local messages" (declared degradation).
                ("GET", ["v1", "local-messages"]) => {
                    let user = query_param(q, "user").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let items = store.list_local_messages(&user)?;
                    Ok(json!({ "items": serde_json::to_value(&items).unwrap_or_default() }))
                }
                ("GET", ["v1", "local-messages", "unread"]) => {
                    let user = query_param(q, "user").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let count = store.count_local_unread(&user)?;
                    Ok(json!({ "count": count }))
                }
                // One of this machine's own operation-feedback
                // messages, recorded by the toast path. The
                // optional `kind` / `ref_kind` / `ref_id` fields
                // carry the paste-dedup duplicate notices (kind
                // `duplicate`, ref to the page entity); absent
                // fields land exactly the historical row — kind
                // `system`, no reference.
                ("POST", ["v1", "local-messages", "system"]) => {
                    let store = self.store.lock().unwrap();
                    let rec = store.insert_local_message(
                        &str_field(&body, "kind").unwrap_or_else(|| "system".to_string()),
                        &str_field(&body, "title").unwrap_or_default(),
                        &str_field(&body, "body").unwrap_or_default(),
                        &str_field(&body, "ref_kind").unwrap_or_default(),
                        &str_field(&body, "ref_id").unwrap_or_default(),
                        &str_field(&body, "user_id").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&rec).unwrap_or_default())
                }
                // Merge a pulled page of server notifications
                // into the mirror (tombstones + existing ids are
                // skipped inside core).
                ("POST", ["v1", "local-messages", "merge"]) => {
                    let items: Vec<qimu_core::store::NotificationRec> =
                        serde_json::from_value(
                            body.get("items").cloned().unwrap_or_default(),
                        )
                        .map_err(|e| format!("通知数据无效：{e}"))?;
                    let store = self.store.lock().unwrap();
                    let inserted = store.merge_server_notifications(&items)?;
                    Ok(json!({ "inserted": inserted }))
                }
                ("POST", ["v1", "local-messages", "read"]) => {
                    let store = self.store.lock().unwrap();
                    store.mark_local_message_read(
                        &str_field(&body, "id").unwrap_or_default(),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "local-messages", "delete"]) => {
                    let store = self.store.lock().unwrap();
                    store.delete_local_message(
                        &str_field(&body, "id").unwrap_or_default(),
                    )?;
                    Ok(json!({ "ok": true }))
                }
                // The clear dialog's three modes; core computes
                // the day cutoff itself. Returns the removed
                // count for the result toast.
                ("POST", ["v1", "local-messages", "clear"]) => {
                    let days = body
                        .get("days")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(7);
                    let store = self.store.lock().unwrap();
                    let removed = store.clear_local_messages(
                        &str_field(&body, "user_id").unwrap_or_default(),
                        &str_field(&body, "mode").unwrap_or_else(|| "all".into()),
                        &str_field(&body, "kind").unwrap_or_default(),
                        days,
                    )?;
                    Ok(json!({ "removed": removed }))
                }
                // ---- products (product module phase 1) ----
                // Products are working data: the local face
                // owns the products this library holds (owner =
                // the machine owner, plus any admin-origin rows
                // a dispatch pull landed here through the cache
                // route below). A product this library does NOT
                // hold may live on the organization server
                // (shared to the signed-in user, or dispatched)
                // — those calls fall through to REST per the P4
                // discipline, exactly like single-unit reads.
                ("GET", ["v1", "products"]) => {
                    let store = self.store.lock().unwrap();
                    let mut out = Vec::new();
                    for p in store.list_products()? {
                        if p.owner_id == self.owner.id || p.origin == "admin" {
                            let mut v = serde_json::to_value(&p).unwrap_or(Value::Null);
                            let mats = store.list_product_materials(&p.id)?;
                            v["material_count"] = json!(mats.len());
                            let mut kinds = serde_json::Map::new();
                            for m in &mats {
                                let n = kinds.get(&m.kind).and_then(|x| x.as_i64()).unwrap_or(0);
                                kinds.insert(m.kind.clone(), json!(n + 1));
                            }
                            v["material_kinds"] = Value::Object(kinds);
                            out.push(v);
                        }
                    }
                    Ok(json!({ "products": out }))
                }
                ("POST", ["v1", "products"]) => {
                    let store = self.store.lock().unwrap();
                    let p = store.create_product(
                        &str_field(&body, "name").unwrap_or_default(),
                        &str_field(&body, "intro").unwrap_or_default(),
                        "personal",
                        &self.owner.id,
                        opt_str_field(&body, "folder_id"),
                    )?;
                    let mut v = serde_json::to_value(&p).unwrap_or(Value::Null);
                    v["materials"] = json!([]);
                    Ok(v)
                }
                ("GET", ["v1", "products", id]) => {
                    let store = self.store.lock().unwrap();
                    let p = match store.get_product(id) {
                        Ok(p) => p,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    Ok(json!({
                        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
                        "materials": serde_json::to_value(
                            store.list_product_materials(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                ("PATCH", ["v1", "products", id]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let folder_id = match body.get("folder_id") {
                        None => None,
                        Some(Value::Null) => Some(None),
                        Some(v) => Some(v.as_str()),
                    };
                    let p = store.update_product(
                        id,
                        str_field(&body, "name").as_deref(),
                        str_field(&body, "intro").as_deref(),
                        str_field(&body, "cover_ref").as_deref(),
                        folder_id,
                    )?;
                    Ok(json!({
                        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
                        "materials": serde_json::to_value(
                            store.list_product_materials(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                ("POST", ["v1", "products", id, "delete"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    store.delete_product(id)?;
                    Ok(json!({ "ok": true }))
                }
                // Cache a server-dispatched product: the App
                // fetched the full server payload (product +
                // materials) over REST and hands it here to land
                // as this library's local copy, ids and the
                // admin origin preserved, so the wall and detail
                // serve it offline. Only admin-origin snapshots
                // may land through this route.
                ("POST", ["v1", "products", id, "cache"]) => {
                    let store = self.store.lock().unwrap();
                    let product: qimu_core::store::ProductRec =
                        serde_json::from_value(body.get("product").cloned().unwrap_or(Value::Null))
                            .map_err(|e| format!("缓存数据损坏：{e}"))?;
                    if product.id != *id || product.origin != "admin" {
                        return Err("只有服务器下发的产品可以缓存到本地".into());
                    }
                    let materials: Vec<qimu_core::store::ProductMaterialRec> =
                        serde_json::from_value(body.get("materials").cloned().unwrap_or(json!([])))
                            .map_err(|e| format!("缓存数据损坏：{e}"))?;
                    let p = store.import_product_snapshot(&product, &materials)?;
                    Ok(json!({
                        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
                        "materials": serde_json::to_value(
                            store.list_product_materials(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                // Uncache: drop this library's local copy of a
                // dispatched product; the product returns to
                // reference-only (its server row is untouched).
                // Personal products never leave through here —
                // deleting those is the detail page's delete.
                ("POST", ["v1", "products", id, "uncache"]) => {
                    let store = self.store.lock().unwrap();
                    let p = match store.get_product(id) {
                        Ok(p) => p,
                        Err(_) => return Err("本地没有这份缓存".into()),
                    };
                    if p.origin != "admin" {
                        return Err("个人产品没有缓存副本".into());
                    }
                    store.delete_product(id)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "products", id, "materials"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let m = store.add_product_material(
                        id,
                        &str_field(&body, "kind").unwrap_or_default(),
                        &str_field(&body, "title").unwrap_or_default(),
                        &str_field(&body, "ref_kind").unwrap_or_default(),
                        &str_field(&body, "ref_id").unwrap_or_default(),
                        &str_field(&body, "path").unwrap_or_default(),
                        &str_field(&body, "url").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&m).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "products", id, "materials", mid, "delete"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let m = store
                        .get_product_material(mid)
                        .map_err(|_| NOT_FOUND.to_string())?;
                    if m.product_id != *id {
                        return Err(NOT_FOUND.to_string());
                    }
                    store.delete_product_material(mid)?;
                    Ok(json!({ "ok": true }))
                }
                ("GET", ["v1", "product-folders"]) => {
                    let store = self.store.lock().unwrap();
                    let out: Vec<Value> = store
                        .list_product_folders()?
                        .into_iter()
                        .filter(|f| f.owner_id == self.owner.id || f.origin == "admin")
                        .map(|f| serde_json::to_value(&f).unwrap_or(Value::Null))
                        .collect();
                    Ok(json!({ "folders": out }))
                }
                ("POST", ["v1", "product-folders"]) => {
                    let store = self.store.lock().unwrap();
                    let f = store.create_product_folder(
                        &str_field(&body, "name").unwrap_or_default(),
                        &self.owner.id,
                        "personal",
                    )?;
                    Ok(serde_json::to_value(&f).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "product-folders", id, "delete"]) => {
                    let store = self.store.lock().unwrap();
                    let f = match store.get_product_folder(id) {
                        Ok(f) => f,
                        Err(_) => return Err(UNHANDLED.to_string()),
                    };
                    if f.owner_id != self.owner.id {
                        return Err(NOT_FOUND.to_string());
                    }
                    store.delete_product_folder(id)?;
                    Ok(json!({ "ok": true }))
                }
                _ => Err(NOROUTE.to_string()),
            }
        })();
        match r {
            Err(e) if e == NOROUTE => DispatchOutcome::NoRoute,
            Err(e) if e == UNHANDLED => DispatchOutcome::NotHeld,
            other => DispatchOutcome::Answered(other),
        }
    }
}

/// Sentinel for "the local face does not own this call" inside
/// the dispatcher closure — a control-character prefix makes a
/// collision with a real core error message impossible. Raised
/// only from inside a matched arm whose target object this
/// library does not hold (DispatchOutcome::NotHeld).
const UNHANDLED: &str = "\u{0}qimu-local-unhandled";

/// Sibling sentinel for "no arm owns this (method, path) shape
/// at all" — raised only by the route match's default arm
/// (DispatchOutcome::NoRoute). Kept apart from UNHANDLED so a
/// missing local arm (a client/dispatcher sync bug, e.g. the
/// batch55 language-route deletion) is never mistaken for a
/// server-owned object and shipped off to REST, where its
/// failure would surface as a network error.
const NOROUTE: &str = "\u{0}qimu-local-noroute";

/// Sniff an image format from magic bytes (None = unrecognized).
/// Mirrors the server's helper of the same name (edit-pages).
fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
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

/// Convert the wire ops of one edit-pages request (the JSON shape
/// `PageEditState::page_ops` emits) into core `SlideOp`s grouped by
/// page — a line-for-line mirror of the conversion the server
/// performs in its edit-pages handler, so the in-process preview
/// applies exactly the operations the server would.
fn slide_ops_from_json(
    ops: &[Value],
) -> Result<std::collections::BTreeMap<usize, Vec<qimu_core::pptx::SlideOp>>, String> {
    use qimu_core::pptx::SlideOp;
    if ops.len() > 20_000 {
        return Err("编辑操作过多".into());
    }
    let str_of = |op: &Value, key: &str| -> Option<String> {
        op.get(key).and_then(|v| v.as_str()).map(str::to_string)
    };
    let usize_of = |op: &Value, key: &str| -> Option<usize> {
        op.get(key).and_then(|v| v.as_u64()).map(|n| n as usize)
    };
    let i64_of = |op: &Value, key: &str| -> Option<i64> { op.get(key).and_then(|v| v.as_i64()) };
    // Picture payloads are decoded and sniffed up front, exactly
    // like the server: op index -> (bytes, ext).
    let mut pic_bytes: std::collections::HashMap<usize, (Vec<u8>, String)> =
        std::collections::HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let needs_picture = kind == "replace_pic"
            || (kind == "add_element" && str_of(op, "element_kind").as_deref() == Some("picture"));
        if !needs_picture {
            continue;
        }
        let b64 = str_of(op, "data_base64").ok_or("替换图片缺少图片数据")?;
        let bytes = crate::b64d(&b64)?;
        let sniffed = sniff_image_ext(&bytes).ok_or("只支持 PNG / JPEG / GIF / BMP 图片")?;
        let ext = match str_of(op, "ext").map(|e| e.to_ascii_lowercase()) {
            Some(e) if e == sniffed || (e == "jpeg" && sniffed == "jpg") => {
                sniffed.to_string()
            }
            Some(_) => return Err("图片扩展名与实际格式不一致".into()),
            None => sniffed.to_string(),
        };
        pic_bytes.insert(i, (bytes, ext));
    }
    let mut ops_by_page: std::collections::BTreeMap<usize, Vec<SlideOp>> =
        std::collections::BTreeMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let el = usize_of(op, "el").unwrap_or(0);
        let para = usize_of(op, "para");
        let sop = match kind.as_str() {
            "set_text" => SlideOp::SetText {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "set_style" => SlideOp::SetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                sz: op.get("sz").and_then(|v| v.as_f64()).map(|f| f as f32),
                b: op.get("b").and_then(|v| v.as_bool()),
                color: str_of(op, "color"),
            },
            "add_para" => SlideOp::AddPara {
                el,
                after: para,
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_para" => SlideOp::DeletePara {
                el,
                para: para.unwrap_or(0),
            },
            "add_run" => SlideOp::AddRun {
                el,
                para: para.unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_run" => SlideOp::DeleteRun {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "move" => SlideOp::Move {
                el,
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
            },
            "resize" => SlideOp::Resize {
                el,
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
            },
            "reset_style" => SlideOp::ResetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "line_color" => SlideOp::LineColor {
                el,
                color: str_of(op, "color").ok_or("缺少线条颜色")?,
            },
            "preset" => {
                let preset = str_of(op, "preset")
                    .filter(|p| qimu_core::pptx::editor_preset_allowed(p))
                    .ok_or("未知的形状预设")?;
                SlideOp::Preset { el, preset }
            }
            "add_element" => SlideOp::AddElement(qimu_core::pptx::NewSlideElement {
                kind: str_of(op, "element_kind").ok_or("缺少元素类型")?,
                preset: str_of(op, "preset"),
                text: str_of(op, "text").unwrap_or_default(),
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
                picture: pic_bytes.remove(&i),
            }),
            "replace_pic" => {
                let (bytes, ext) = pic_bytes
                    .get(&i)
                    .ok_or("替换图片数据丢失")?
                    .clone();
                SlideOp::ReplacePic { el, bytes, ext }
            }
            other => return Err(format!("未知编辑操作 {other}")),
        };
        let parents: Vec<usize> = op
            .get("parents")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as usize))
                    .collect()
            })
            .unwrap_or_default();
        if parents.len() > 32 {
            return Err("组合层级过深".into());
        }
        let sop = if parents.is_empty() {
            sop
        } else {
            SlideOp::InGroup {
                parents,
                op: Box::new(sop),
            }
        };
        ops_by_page
            .entry(usize_of(op, "page").unwrap_or(0))
            .or_default()
            .push(sop);
    }
    Ok(ops_by_page)
}


/// The server's 404 message, verbatim — the local face surfaces
/// the same string the REST path puts in the `error` field.
const NOT_FOUND: &str = "不存在";

/// A string field of a request body (`None` when absent or not a
/// string).
fn str_field(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// A nullable string field: JSON null and absence both read as
/// `None`, a string as `Some`.
fn opt_str_field<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key).and_then(|v| v.as_str())
}

/// A boolean field of a request body (`false` when absent or
/// not a boolean) — the import arms' `per_page` plan flag
/// reads through this, so a body that never names it keeps
/// the standing import behavior.
fn bool_field(body: &Value, key: &str) -> bool {
    body.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// One entry of an index-creation body, read with the same
/// fidelity the commits arm's serde read gives: a `policy`
/// the caller pinned (`{"locked": {"version_id": …}}`) or
/// set to follow-latest is honored verbatim, together with
/// `locked_semver`, `excerpt_slots` and a carried `lang`
/// stamp. An entry that names
/// no policy (the combine path's bare shape for a block with
/// no published version yet) keeps the historical default —
/// follow-latest — and a policy value that does not parse
/// falls back the same way rather than failing the create:
/// this arm has always been lenient per entry; only its
/// blanket follow-latest override was wrong (import-pin
/// fix, user ruling 2026-12-02: an index the import channel
/// builds pins the version each page resolved to at import
/// time — the #20 overview paste builds exactly those
/// pinned entries, and this arm was silently rewriting
/// every one of them to follow-latest).
fn index_entry_from_json(e: &Value) -> qimu_core::model::IndexEntry {
    let policy = e
        .get("policy")
        .and_then(|p| serde_json::from_value::<qimu_core::model::EntryPolicy>(p.clone()).ok())
        .unwrap_or(qimu_core::model::EntryPolicy::FollowLatest);
    qimu_core::model::IndexEntry {
        unit_id: qimu_core::model::Id(str_field(e, "unit_id").unwrap_or_default()),
        rendition_id: qimu_core::model::Id(str_field(e, "rendition_id").unwrap_or_default()),
        lang: str_field(e, "lang").unwrap_or_default(),
        policy,
        locked_semver: str_field(e, "locked_semver"),
        excerpt_slots: e.get("excerpt_slots").and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        }),
    }
}

/// The merge queue's `from` array, in order. Queue order is the
/// semantics of a serial merge (step N merges into step N−1's result),
/// so this must never be sorted, deduplicated or read as a set; absent
/// or malformed entries are skipped rather than shifting positions.
fn merge_queue_field(body: &Value) -> Vec<String> {
    body.get("from")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Decode a base64 body field, with the server handler's error
/// wording.
/// The `blocks` array of an import request body, in core's
/// `ImportBlockSpec` shape (shared by the one-shot import arm
/// and the staged open arm's plan hint).
fn import_block_specs(body: &Value) -> Option<Vec<qimu_core::import::ImportBlockSpec>> {
    body.get("blocks").and_then(|b| b.as_array()).map(|arr| {
        arr.iter()
            .map(|b| qimu_core::import::ImportBlockSpec {
                name: str_field(b, "name").unwrap_or_default(),
                pages: b
                    .get("pages")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_u64().map(|n| n as usize))
                            .collect()
                    })
                    .unwrap_or_default(),
                form: str_field(b, "form"),
                lang: str_field(b, "lang"),
            })
            .collect()
    })
}

fn b64_field(body: &Value, key: &str) -> Result<Vec<u8>, String> {
    let s = str_field(body, key).unwrap_or_default();
    crate::b64d(&s).map_err(|e| format!("base64 解码失败: {e}"))
}

/// Assemble a deck from commit entries entirely in-process —
/// the server's `build_export` with the library owner as the
/// exporter (P4; the showroom face keeps its own copy in
/// `assemble_showroom_deck`, T1). Personalization resolves exactly
/// like the server's: company tokens always, the exporter's
/// profile for a personal export, personal fields scrubbed for a
/// company export, and a valueless placeholder blocks the export.
/// Resolve chosen page positions of `version` to direct
/// spec pages, each with the single-page package it was
/// resolved from (the caller needs the packages for the
/// personalize token scan). `None` — never an error — when
/// ANY chosen page cannot be resolved to its page entity:
/// an empty entity id, no page row for the id, the
/// per-page package read failing, or its bytes not
/// serializing. Those are exactly the cases where the
/// byte road's `version_page_packages` serves the stored
/// fragment instead (whole-version or per-page legacy),
/// and the direct road's discipline is to step aside for
/// the whole deck rather than mix roads per page.
pub(crate) fn spec_pages_for(
    store: &Store,
    version: &qimu_core::store::VersionRec,
    chosen: &[usize],
) -> Option<Vec<(crate::direct_show::SpecPage, Package)>> {
    let mut out = Vec::with_capacity(chosen.len());
    for &pos in chosen {
        let info = version.pages.get(pos)?;
        if info.id.is_empty() {
            return None;
        }
        match store.get_page(&info.id) {
            Ok(Some(_)) => {}
            _ => return None,
        }
        let pkg = store.version_page_package(version, pos).ok()?;
        let bytes = pkg.to_bytes().ok()?;
        out.push((
            crate::direct_show::SpecPage {
                page_id: info.id.clone(),
                fp: info.fp.clone(),
                package: bytes,
            },
            pkg,
        ));
    }
    Some(out)
}

/// The "personal" binding's substitution values for
/// `owner`, built exactly as the deck builders build
/// them: company profile fields mapped to their
/// `company_*` tokens (non-empty values only), then
/// `name`, then the owner's own profile entries
/// (non-empty only).
fn personal_values(
    store: &Store,
    owner: &UserRec,
) -> Result<BTreeMap<String, String>, String> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in store.company_profile()? {
        let token = match k.as_str() {
            "phone" => "company_phone",
            "website" => "company_website",
            "address" => "company_address",
            "gongzhonghao" => "company_gongzhonghao",
            _ => continue,
        };
        if !v.is_empty() {
            values.insert(token.to_string(), v);
        }
    }
    values.insert("name".to_string(), owner.display_name.clone());
    for (k, v) in store.profile(&owner.id)? {
        if !v.is_empty() {
            values.insert(k, v);
        }
    }
    Ok(values)
}

/// The personalize refusal verdict over a set of page
/// packages, identical to running `substitute` on their
/// assembly: assembly keeps every fragment's slide parts
/// verbatim, so the assembled deck's token set is the
/// union over the packages, and the missing set (tokens
/// with no value, sorted and deduped as `substitute`
/// returns it) is this.
fn missing_placeholders(
    pkgs: &[Package],
    values: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for pkg in pkgs {
        for tok in qimu_core::personalize::find_tokens(pkg) {
            if !values.contains_key(&tok) && !missing.contains(&tok) {
                missing.push(tok);
            }
        }
    }
    missing.sort();
    missing.dedup();
    missing
}

/// Resolve commit entries to a direct spec, mirroring the
/// entry loop the deck builders run: per entry the
/// resolved version's chosen pages (excerpt positions or
/// all), each carrying its DB script, then the personal
/// binding's refusal verdict over the whole sequence.
/// `Ok(None)` = some page has no entity to resolve to —
/// the byte road may still serve the deck from stored
/// fragments, so the direct road steps aside whole-deck.
pub(crate) fn entries_deck_spec(
    store: &Store,
    owner: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
) -> Result<Option<crate::direct_show::ShowDeckSpec>, String> {
    let mut pages: Vec<crate::direct_show::SpecPage> = Vec::new();
    let mut scripts: Vec<String> = Vec::new();
    let mut pkgs: Vec<Package> = Vec::new();
    for e in entries {
        let version = store
            .resolve_entry_version(e)?
            .ok_or_else(|| "有条目无法解析到版本（模块尚无已发布版本）".to_string())?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..version.pages.len()).collect(),
        };
        let Some(resolved) = spec_pages_for(store, &version, &chosen) else {
            return Ok(None);
        };
        for (pos, (page, pkg)) in chosen.iter().zip(resolved) {
            scripts.push(version.scripts.get(*pos).cloned().unwrap_or_default());
            pages.push(page);
            pkgs.push(pkg);
        }
    }
    if pages.is_empty() {
        return Err(tr("没有可导出的页面").into());
    }
    let values = personal_values(store, owner)?;
    let missing = missing_placeholders(&pkgs, &values);
    if !missing.is_empty() {
        return Err(format!(
            "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
            missing.join("、")
        ));
    }
    Ok(Some(crate::direct_show::ShowDeckSpec {
        pages,
        scripts,
        personalize: Some(values),
    }))
}

/// One version's page selection for a selection export
/// (#30 / #31 / #105, user ruling 2026-12-02): the version
/// pinned whole (`slots: None`) or the given page slots of
/// it, in ascending order. The deck bar resolves these from
/// the three faces' selections; the producers
/// (LocalStore::assemble_unit_pages_deck and the
/// /v1/units/export-pages dispatch arm) turn them into deck
/// bytes through the standing export funnel — never a
/// second assembler.
#[derive(Clone)]
pub(crate) struct UnitPagesSpec {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub slots: Option<Vec<usize>>,
}

/// The export entries behind a page selection: one locked
/// entry per spec, pinned to its exact version (the version
/// the face displays — a working draft or a non-latest
/// numbered version included, which only the locked arm
/// resolves verbatim), carrying the selected slots as
/// excerpt tokens in ascending order (the excerpt
/// resolution preserves token order, so the deck's page
/// order is the version's own order, never the click
/// order). A slot whose page carries no entity id (a
/// pre-migration row) falls back to its numeric token, the
/// excerpt resolution's compat read.
pub(crate) fn unit_pages_entries(
    store: &Store,
    specs: &[UnitPagesSpec],
) -> Result<Vec<qimu_core::model::IndexEntry>, String> {
    let mut entries = Vec::with_capacity(specs.len());
    for spec in specs {
        let version = store.get_version(&spec.version_id)?;
        let excerpt_slots = spec.slots.as_ref().map(|slots| {
            slots
                .iter()
                .map(|&slot| match version.pages.get(slot) {
                    Some(p) if !p.id.is_empty() => p.id.clone(),
                    _ => slot.to_string(),
                })
                .collect::<Vec<String>>()
        });
        // The entry's language stamp: the spec version's
        // own stamp, else its rendition's birth language
        // (the core `binding_lang_of` precedence). These
        // export entries are transient and locked, so the
        // stamp is never read back — it is filled for shape
        // fidelity, without the name normalization the
        // core's creation-time stamping applies.
        let lang = if !version.lang.is_empty() {
            version.lang.clone()
        } else {
            store
                .get_rendition(&spec.rendition_id)
                .map(|r| r.lang)
                .unwrap_or_default()
        };
        entries.push(qimu_core::model::IndexEntry {
            unit_id: qimu_core::model::Id(spec.unit_id.clone()),
            rendition_id: qimu_core::model::Id(spec.rendition_id.clone()),
            lang,
            policy: qimu_core::model::EntryPolicy::Locked {
                version_id: qimu_core::model::Id(spec.version_id.clone()),
            },
            locked_semver: None,
            excerpt_slots,
        });
    }
    Ok(entries)
}

/// The export-pages route body's targets as page-selection
/// specs (the deck bar's serialization of UnitPagesSpec).
pub(crate) fn unit_pages_specs_of(body: &Value) -> Vec<UnitPagesSpec> {
    body.get("targets")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| UnitPagesSpec {
                    unit_id: str_field(t, "unit_id").unwrap_or_default(),
                    rendition_id: str_field(t, "rendition_id").unwrap_or_default(),
                    version_id: str_field(t, "version_id").unwrap_or_default(),
                    slots: t.get("slots").and_then(|v| v.as_array()).map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_u64().map(|n| n as usize))
                            .collect()
                    }),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One displayed page of an explicit entry-set export
/// (langswitch follow-up, user ruling 2026-12-03): a page
/// of a switched index / deck detail's display sequence,
/// addressed by the version it is displayed FROM and its
/// position in that version. `unit_id` is the sending
/// face's best knowledge of the owning unit (an index
/// row's entry unit; a deck segment's source-entry unit);
/// the store derives the true owner from the version
/// record in entry_set_entries — a bound page's home unit
/// is whatever unit its version lives in, regardless of
/// what the face could name.
#[derive(Clone)]
pub(crate) struct EntrySetPage {
    pub unit_id: String,
    pub version_id: String,
    pub page_idx: usize,
}

/// The export-entries route body's display set as
/// entry-set pages (the faces' serialization of
/// EntrySetPage, in display order).
pub(crate) fn entry_set_pages_of(body: &Value) -> Vec<EntrySetPage> {
    body.get("entries")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| EntrySetPage {
                    unit_id: str_field(t, "unit_id").unwrap_or_default(),
                    version_id: str_field(t, "version_id").unwrap_or_default(),
                    page_idx: t
                        .get("page_idx")
                        .and_then(|v| v.as_u64())
                        .map(|n| n as usize)
                        .unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The export entries behind an explicit entry set: the
/// display pages grouped into locked entries on their
/// exact versions — one entry per run of consecutive
/// same-version pages, carrying the run's pages as
/// excerpt tokens in display order (the excerpt
/// resolution preserves token order, so the deck's page
/// order is the display order). A page the display shows
/// TWICE from one version (a deck segment whose source
/// pages paired onto the same counterpart page) closes
/// the current entry and opens a fresh one at the repeat:
/// excerpt_positions dedupes within a single entry only,
/// so the split keeps the duplicate exactly as displayed
/// while ordinary runs stay one entry. The owning unit
/// and rendition are read off the version record itself
/// (the page's standing home — for a bound page, the
/// counterpart's unit), and the language stamp follows
/// unit_pages_entries' precedence (the version's own
/// stamp, else its rendition's birth language); these
/// entries are transient and locked, so the stamp is
/// filled for shape fidelity only. A position outside
/// the version's pages is skipped, the excerpt
/// resolution's own compat read.
pub(crate) fn entry_set_entries(
    store: &Store,
    pages: &[EntrySetPage],
) -> Result<Vec<qimu_core::model::IndexEntry>, String> {
    // Per-version facts, read once: (unit_id, lang) — the
    // rendition's unit is the version's owning unit.
    let mut facts: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    let mut entries: Vec<qimu_core::model::IndexEntry> = Vec::new();
    // The open entry: its version, its excerpt tokens and
    // the positions they already cover.
    let mut open: Option<(String, Vec<String>, std::collections::HashSet<usize>)> = None;
    let close = |open: &mut Option<(String, Vec<String>, std::collections::HashSet<usize>)>,
                 entries: &mut Vec<qimu_core::model::IndexEntry>,
                 facts: &std::collections::HashMap<String, (String, String)>|
     -> Result<(), String> {
        if let Some((version_id, tokens, _)) = open.take() {
            let version = store.get_version(&version_id)?;
            let (unit_id, lang) = facts
                .get(&version_id)
                .cloned()
                .unwrap_or_default();
            entries.push(qimu_core::model::IndexEntry {
                unit_id: qimu_core::model::Id(unit_id),
                rendition_id: qimu_core::model::Id(version.rendition_id.clone()),
                lang,
                policy: qimu_core::model::EntryPolicy::Locked {
                    version_id: qimu_core::model::Id(version_id),
                },
                locked_semver: None,
                excerpt_slots: Some(tokens),
            });
        }
        Ok(())
    };
    for page in pages {
        let version = store.get_version(&page.version_id)?;
        if page.page_idx >= version.pages.len() {
            continue;
        }
        if !facts.contains_key(&page.version_id) {
            let rendition = store.get_rendition(&version.rendition_id);
            let unit_id = match &rendition {
                Ok(r) if !r.unit_id.is_empty() => r.unit_id.clone(),
                _ => page.unit_id.clone(),
            };
            let lang = if !version.lang.is_empty() {
                version.lang.clone()
            } else {
                rendition.map(|r| r.lang).unwrap_or_default()
            };
            facts.insert(page.version_id.clone(), (unit_id, lang));
        }
        let repeat = match &open {
            Some((vid, _, seen)) => {
                vid == &page.version_id && seen.contains(&page.page_idx)
            }
            None => false,
        };
        let same_version =
            matches!(&open, Some((vid, _, _)) if vid == &page.version_id);
        if repeat || !same_version {
            close(&mut open, &mut entries, &facts)?;
            open = Some((page.version_id.clone(), Vec::new(), Default::default()));
        }
        let token = match version.pages.get(page.page_idx) {
            Some(p) if !p.id.is_empty() => p.id.clone(),
            _ => page.page_idx.to_string(),
        };
        let (_, tokens, seen) = open.as_mut().unwrap();
        tokens.push(token);
        seen.insert(page.page_idx);
    }
    close(&mut open, &mut entries, &facts)?;
    Ok(entries)
}

pub(crate) fn build_deck_local(
    store: &Store,
    exporter: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    build_deck_local_asof(store, exporter, entries, source, kind, include_notes, None)
}

/// The snapshot wall's export funnel: identical to
/// `build_deck_local`, but every entry resolves as of
/// `as_of` (the source commit's creation time) when given,
/// so the assembled deck is the deck of that moment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_deck_local_asof(
    store: &Store,
    exporter: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    as_of: Option<i64>,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    let mut pkgs: Vec<Package> = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut binding_scripts: Vec<Vec<String>> = Vec::new();
    for e in entries {
        let version = (match as_of {
            Some(t) => store.resolve_entry_version_at(e, t),
            None => store.resolve_entry_version(e),
        })?
        .ok_or_else(|| "有条目无法解析到版本（模块尚无已发布版本）".to_string())?;
        let singles = store.version_page_packages(&version)?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..singles.len()).collect(),
        };
        let mut fps = Vec::new();
        let mut scripts = Vec::new();
        for i in &chosen {
            if let Some(p) = version.pages.get(*i) {
                fps.push(p.fp.clone());
            }
            scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
            pkgs.push(singles[*i].clone());
        }
        binding_scripts.push(scripts);
        bindings.push(Binding {
            unit_id: e.unit_id.0.clone(),
            rendition_id: e.rendition_id.0.clone(),
            version_id: version.id.clone(),
            version_semver: version.semver.clone(),
            page_fps: fps,
        });
    }
    if pkgs.is_empty() {
        return Err(tr("没有可导出的页面").into());
    }
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
    // Media compression (derivative line): registered
    // derivatives replace their originals in the assembled
    // copy — the library itself is never touched, and the
    // export gate below still runs on the result.
    store.apply_media_derivatives(&mut assembled)?;
    // Layout pruning (user ruling 2026-12-02): the assembled copy
    // keeps only the slide layouts its slides actually use — the
    // master family's unused layouts and their media stay in the
    // library but leave the exported file.
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    {
        use qimu_core::personalize;
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in store.company_profile()? {
            let token = match k.as_str() {
                "phone" => "company_phone",
                "website" => "company_website",
                "address" => "company_address",
                "gongzhonghao" => "company_gongzhonghao",
                _ => continue,
            };
            if !v.is_empty() {
                values.insert(token.to_string(), v);
            }
        }
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else {
            values.insert("name".to_string(), exporter.display_name.clone());
            for (k, v) in store.profile(&exporter.id)? {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            &[]
        };
        let missing = personalize::substitute(&mut assembled, &values, scrub);
        if !missing.is_empty() {
            return Err(format!(
                "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                missing.join("、")
            ));
        }
    }
    let deck = assembled.to_bytes()?;
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        bindings,
    };
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest)?;
    Ok((deck, manifest, page_count))
}

/// The `unit_json` wrapper of the server, over an already-locked
/// store: `{unit, renditions: [{rendition, latest, versions}]}`.
/// The REST list endpoint sends `versions: []` and only the detail
/// endpoint fills it; the local face fills it in both (P1 — the
/// wall and detail version strips read it from the list data).
pub(crate) fn unit_json(store: &Store, unit: &qimu_core::store::UnitRec) -> Value {
    let mut rends = Vec::new();
    if let Ok(list) = store.list_renditions(&unit.id) {
        for r in &list {
            let all = store.list_versions(&r.id).unwrap_or_default();
            // The unnumbered working draft leaves the version
            // list and rides its own field (server unit_json
            // parity): the history line is numbered versions.
            let working = all.iter().find(|v| v.status == "working").cloned();
            let numbered: Vec<_> =
                all.into_iter().filter(|v| v.status != "working").collect();
            // `versions` itself keeps the payload (semver)
            // order every other consumer reads; the arranged
            // display order rides `line_order` alone.
            let line_order: Vec<String> = if numbered.iter().any(|v| v.line_pos.is_some()) {
                let mut arranged = numbered.clone();
                arranged.sort_by_key(|v| v.line_pos.unwrap_or(i64::MAX));
                arranged.iter().map(|v| v.id.clone()).collect()
            } else {
                numbered.iter().map(|v| v.id.clone()).collect()
            };
            let latest = store.latest_version(&r.id).ok().flatten();
            let use_sel = store.get_use_sel(&unit.id, &r.id).ok().flatten();
            rends.push(json!({
                "rendition": serde_json::to_value(r).unwrap_or(Value::Null),
                "latest": serde_json::to_value(latest).unwrap_or(Value::Null),
                "versions": serde_json::to_value(numbered).unwrap_or(Value::Null),
                "working": serde_json::to_value(working).unwrap_or(Value::Null),
                "line_order": line_order,
                "use_sel": use_sel,
            }));
        }
    }
    let mut obj = serde_json::Map::new();
    obj.insert(
        "unit".into(),
        serde_json::to_value(unit).unwrap_or(Value::Null),
    );
    obj.insert("renditions".into(), Value::Array(rends));
    // Bound-language digest (user ruling 2026-12-02): the
    // #30 wall card's language labels read their bound set
    // from here — the wall never fetches per-unit bindings,
    // and this is the same set the #31 faces compute from
    // the unit's binding rows (see Store::bound_langs_by_version).
    let bound_langs: serde_json::Map<String, Value> = store
        .bound_langs_by_version(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(vid, langs)| {
            (
                vid,
                Value::Array(langs.into_iter().map(Value::String).collect()),
            )
        })
        .collect();
    obj.insert("bound_langs".into(), Value::Object(bound_langs));
    Value::Object(obj)
}

/// The detail-face payload extras (server unit_json parity):
/// the derived header status badges and the explicit history
/// language mounts. Only the single-unit detail assembly pays
/// for them — list rows and kids rows carry empty arrays.
fn unit_detail_extras(store: &Store, payload: &mut Value, unit: &qimu_core::store::UnitRec) {
    let badges: Vec<Value> = store
        .unit_status_badges(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(kind, text)| json!({ "kind": kind, "text": text }))
        .collect();
    let mounts = store.list_lang_mounts(&unit.id).unwrap_or_default();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("status_badges".into(), Value::Array(badges));
        obj.insert(
            "lang_mounts".into(),
            serde_json::to_value(mounts).unwrap_or(Value::Null),
        );
    }
}

/// One commit's entries with their resolved versions — the
/// server's `resolved_entries` helper, over an already-locked
/// store.
pub(crate) fn resolved_entries(store: &Store, commit: &qimu_core::store::CommitRec) -> Vec<Value> {
    commit
        .entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store.resolve_entry_version(e).ok().flatten();
            let locked_id = match &e.policy {
                qimu_core::model::EntryPolicy::Locked { version_id } => {
                    Some(version_id.0.clone())
                }
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            json!({
                "entry": e,
                "unit_name": unit.map(|u| u.name),
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

/// One commit's entries resolved as of the commit's own
/// creation time — the historical snapshot wall's data
/// (snapshot design §1.3/§3), the local mirror of the
/// server's `resolved_entries_at`. Same JSON shape as
/// `resolved_entries`; only the resolution clock differs.
pub(crate) fn resolved_entries_at(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
) -> Vec<Value> {
    commit
        .entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store
                .resolve_entry_version_at(e, commit.created_ms)
                .ok()
                .flatten();
            let locked_id = match &e.policy {
                qimu_core::model::EntryPolicy::Locked { version_id } => {
                    Some(version_id.0.clone())
                }
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            json!({
                "entry": e,
                "unit_name": unit.map(|u| u.name),
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

/// One commit's entries resolved through a showroom item's
/// publish pins — the server's `resolved_entries_showroom`,
/// over an already-locked store. The unpinned sibling above is
/// the index face's follow-latest resolution; a showroom item
/// publishes its pinned formal version.
pub(crate) fn resolved_entries_pinned(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    pins: &[String],
) -> Vec<Value> {
    commit
        .entries
        .iter()
        .enumerate()
        .map(|(pos, e)| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store
                .resolve_showroom_entry(e, pins.get(pos).map(|s| s.as_str()))
                .ok()
                .flatten();
            let locked_id = match &e.policy {
                qimu_core::model::EntryPolicy::Locked { version_id } => {
                    Some(version_id.0.clone())
                }
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            json!({
                "entry": e,
                "unit_name": unit.map(|u| u.name),
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

/// Origin label for a move-to-trash (the server's `trash_origin`):
/// the home folder's name, or the surface fallback.
fn trash_origin(store: &Store, folder_id: Option<&str>, fallback: &str) -> String {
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

/// Cover for a trash row (the server's `trash_cover`): the version
/// whose first page represents the object (unit → latest version
/// of its first rendition; index → first resolved entry of the
/// main branch head), plus its page count.
fn trash_cover(
    store: &Store,
    row: &qimu_core::store::TrashRec,
) -> (Option<String>, i64) {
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
        "showroom" => store
            .get_showroom_any(&row.object_id)
            .ok()
            .flatten()
            .and_then(|item| {
                let commit = match &item.commit_id {
                    Some(cid) => store.get_commit(cid).ok(),
                    None => item
                        .source_index_id
                        .as_ref()
                        .and_then(|id| store.branch_head(id, "main").ok().flatten())
                        .and_then(|head| store.get_commit(&head).ok()),
                }?;
                let pins = store.showroom_pins(&item.id).ok()?;
                let first = commit.entries.into_iter().next()?;
                store
                    .resolve_showroom_entry(&first, pins.first().map(|s| s.as_str()))
                    .ok()
                    .flatten()
            }),
        _ => None,
    };
    match ver {
        Some(v) => (Some(v.id), v.page_count),
        None => (None, 0),
    }
}

/// One query parameter of a request path, percent-decoded (the
/// client's `query_component` encodes everything outside
/// `[A-Za-z0-9-._~]` as %XX, so a literal '+' is data, never a
/// space).
fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use qimu_core::model::{EntryPolicy, IndexEntry};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-local-{tag}-{}-{stamp}",
            std::process::id()
        ))
    }

    /// The merge dialog only ever calls the queue endpoints, so a local
    /// library must answer them itself. These arms used to be missing,
    /// which made every merge in local mode (no server) fail at the
    /// preview step: the dispatcher returned None and the caller fell
    /// through to REST.
    #[test]
    fn local_dispatch_answers_batch_merge_routes() {
        let root = temp_root("batchmerge");
        let local = LocalStore::open(&root).unwrap();
        let index_id = {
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
                    }],
                )
                .unwrap();
            index.id
        };

        let preview = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch/preview"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("the batch preview must be served locally, not fall through to REST")
            .expect("batch preview must succeed");
        assert_eq!(preview["steps"].as_array().map(Vec::len), Some(1));
        assert!(preview["clean"].as_bool().unwrap_or(false));
        assert_eq!(preview["blocked_at"], Value::Null);

        let done = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main", "resolutions": {} })),
            )
            .expect("the batch execute must be served locally")
            .expect("batch execute must succeed");
        assert_eq!(done["commits"].as_array().map(Vec::len), Some(1));

        // Queue order survives the round trip: re-running the same queue
        // is a no-op with a reason, not an error.
        let again = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("route stays served")
            .expect("a fully merged queue is a no-op, not a failure");
        assert!(again["commits"].as_array().is_some_and(Vec::is_empty));
        assert_eq!(again["skipped"].as_array().map(Vec::len), Some(1));

        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
