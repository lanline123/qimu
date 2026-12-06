use super::*;
use super::module_model;
use super::deck::{
    payload_with_names, query_param, resolved_entries, resolved_entries_pinned, trash_cover,
    trash_origin, unit_detail_extras,
};
use super::lease::{edit_lock_gate, edit_lock_row_live};
use super::payload::{
    b64_field, bool_field, import_block_specs, index_entry_from_json, merge_queue_field,
    opt_str_field, slide_ops_from_json, str_field, NOT_FOUND,
};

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
            || p.ends_with("/reorder-member-pages")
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
pub(crate) enum DispatchOutcome {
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
    /// never be answered from the wrong store. The POST /v1/showroom
    /// arm (line SR1-b) follows that same rule: it answers only a
    /// canonical submit (a `canon_index_id` body) for an index this
    /// library holds, and falls through for everything else. Two showroom arms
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
        if let Some(result) = module_model::dispatch(self, method, &seg, q, &body) {
            return match result {
                Ok(value) => DispatchOutcome::Answered(Ok(value)),
                Err(error) => DispatchOutcome::Answered(Err(error)),
            };
        }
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
                    Ok(payload_with_names(
                        &store,
                        "unit",
                        &u.id,
                        serde_json::to_value(&u).unwrap_or(Value::Null),
                    ))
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
                    // null = clear, string = set). A unit this
                    // library does not hold falls through to
                    // REST (the GET arm's discipline above): the
                    // admin in-place path (relay model,
                    // 2026-12-04) edits server unit headers
                    // through here.
                    let store = self.store.lock().unwrap();
                    if store.get_unit(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                        str_field(&body, "lang").as_deref(),
                    )?;
                    Ok(payload_with_names(
                        &store,
                        "unit",
                        &u.id,
                        serde_json::to_value(&u).unwrap_or(Value::Null),
                    ))
                }
                ("POST", ["v1", "units", id, "merge-page"]) => {
                    // Card drag onto a card (server
                    // `merge_unit_page` handler): append the
                    // source single-page unit's page to this
                    // unit's draft and dissolve the source. The
                    // store runs every guard before any write.
                    let store = self.store.lock().unwrap();
                    let (ver, rebinds) = store.merge_unit_page_into(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
                        // The draft-route reference
                        // re-anchors (entries that stood on
                        // the source now follow this unit,
                        // marked with the landing draft), for
                        // the undo capture.
                        "rebinds": serde_json::to_value(&rebinds).unwrap_or(Value::Null)
                    }))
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
                    let (vers, rebinds) = store.merge_unit_into_new_draft(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "versions": serde_json::to_value(&vers).unwrap_or(Value::Null),
                        // The draft-route reference
                        // re-anchors (entries that stood on
                        // the source now follow this unit,
                        // marked with the drafts they wait
                        // for), for the undo capture.
                        "rebinds": serde_json::to_value(&rebinds).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "units", id, "merge-into-target"]) => {
                    // Card drag onto a card (merge model,
                    // user ruling 2026-12-05): the source's
                    // version rows MOVE into this unit as
                    // drafts — every shape takes the same
                    // road, and the merge writes no page
                    // bindings (binding is a separate
                    // explicit step) — and the source
                    // dissolves. The response carries the
                    // moved versions, the renditions created
                    // in this unit, and the rebind image,
                    // for the undo capture. Local-dispatch
                    // only, like the merge-new-draft arm.
                    let store = self.store.lock().unwrap();
                    let (vers, rends, rebinds) = store.merge_unit_into_target(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "versions": serde_json::to_value(&vers).unwrap_or(Value::Null),
                        "renditions": serde_json::to_value(&rends).unwrap_or(Value::Null),
                        // The merge's reference rebinds
                        // (index / assembly entries migrated
                        // by identity onto the surviving
                        // module), for the undo capture.
                        "rebinds": serde_json::to_value(&rebinds).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "units", id, "simple-bind-check"]) => {
                    // 「简单绑定」 eligibility probe (user
                    // ruling 2026-12-05 17:55): the #30
                    // merge drop probes the pair on
                    // release and branches on the answer —
                    // an eligible pair runs the combo at
                    // once, every other pair the plain
                    // merge; there is no confirmation.
                    // Read-only; the combo itself
                    // re-checks inside its own
                    // transaction.
                    let store = self.store.lock().unwrap();
                    let info = store.simple_bind_check(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                    );
                    Ok(json!({
                        "eligible": info.is_some(),
                        "info": serde_json::to_value(&info).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "units", id, "merge-simple-bind"]) => {
                    // 「简单绑定」 combo (user ruling
                    // 2026-12-05 16:19): merge + formalize
                    // + set-join in one explicit action —
                    // the source's single version moves in
                    // as a draft, formalizes straight onto
                    // the target set's number and joins the
                    // set, under one transaction in the
                    // store. The response mirrors the
                    // merge arm's (versions / renditions /
                    // rebinds, for the undo capture) plus
                    // the published row and the anchor it
                    // joined through, which the composite
                    // undo entry also carries. Local-
                    // dispatch only, like the merge arms.
                    let store = self.store.lock().unwrap();
                    let (info, vers, rends, rebinds, published) = store.merge_simple_bind(
                        id,
                        &str_field(&body, "source_id").unwrap_or_default(),
                        &self.owner.display_name,
                    )?;
                    Ok(json!({
                        "versions": serde_json::to_value(&vers).unwrap_or(Value::Null),
                        "renditions": serde_json::to_value(&rends).unwrap_or(Value::Null),
                        "rebinds": serde_json::to_value(&rebinds).unwrap_or(Value::Null),
                        "published": serde_json::to_value(&published).unwrap_or(Value::Null),
                        "info": serde_json::to_value(&info).unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "units", id, "split-out-line"]) => {
                    // Split one language line out of this
                    // unit into a NEW unit of its own (user
                    // ruling 2026-12-03, the mirror of
                    // merge-into-target): the whole line —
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
                ("POST", ["v1", "units", id, "versions", vid, "bind"]) => {
                    // Version-set bind (server
                    // bind_version_into_set twin, version-set
                    // model 2026-12-05): the named version
                    // joins the anchor version's set WHOLE,
                    // taking the anchor's number; no page
                    // pairing is written.
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let anchor =
                        str_field(&body, "anchor_version_id").unwrap_or_default();
                    let v = store.bind_version_into_set(id, vid, &anchor)?;
                    Ok(json!({
                        "version": serde_json::to_value(&v).unwrap_or(Value::Null),
                    }))
                }
                ("POST", ["v1", "units", id, "versions", vid, "unbind"]) => {
                    // Version-set unbind (server
                    // unbind_version_from_set twin): the
                    // named version leaves its set by taking
                    // a fresh module-unique number.
                    let store = self.store.lock().unwrap();
                    store.get_unit(id).map_err(|_| NOT_FOUND.to_string())?;
                    let v = store.unbind_version_from_set(id, vid)?;
                    Ok(json!({
                        "version": serde_json::to_value(&v).unwrap_or(Value::Null),
                    }))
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
                    // A version this library does not hold
                    // falls through to REST (the publish-working
                    // arm's discipline below): the admin
                    // in-place path (relay model, 2026-12-04)
                    // publishes server drafts through here.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                    // A unit this library does not hold falls
                    // through to REST (admin in-place path,
                    // relay model 2026-12-04).
                    if store.get_unit(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                    // A unit this library does not hold falls
                    // through to REST (admin in-place path,
                    // relay model 2026-12-04).
                    if store.get_unit(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                    // A unit this library does not hold falls
                    // through to REST (admin in-place path,
                    // relay model 2026-12-04).
                    if store.get_unit(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                ("POST", ["v1", "versions", id, "reorder-member-pages"]) => {
                    // #105 rail drag (server reorder_member_pages
                    // twin): the dragged order persists as the
                    // member version's OWN page order, published
                    // or not — the set's presentation follows at
                    // once. Like the reorder arm, a version this
                    // library does not hold falls through to REST.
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
                    let ver = store.reorder_member_pages(id, &page_ids)?;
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
                ("POST", ["v1", "versions", "review-mark-toggle"]) => {
                    // 人工复核 toggle (user ruling 2026-12-04):
                    // flip the review mark on every target
                    // version the toolbar seat collected.
                    // Unlike the sibling version arms this one
                    // NEVER falls through to REST — a version
                    // this library does not hold counts as
                    // refused, because marks are writable only
                    // on locally held versions (server-held
                    // versions follow the materialize-first
                    // discipline, as with local translation).
                    let store = self.store.lock().unwrap();
                    review_mark_toggle(&store, &body)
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
                    // A version this library does not hold falls
                    // through to REST (the scripts arm's
                    // discipline below): the admin in-place path
                    // (relay model, 2026-12-04) drops server
                    // drafts through here.
                    let store = self.store.lock().unwrap();
                    if store.get_version(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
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
                    let folders: Vec<Value> = folders
                        .into_iter()
                        .map(|v| {
                            let id = v
                                .get("id")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                                .to_string();
                            payload_with_names(&store, "folder", &id, v)
                        })
                        .collect();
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
                    // Products-scope births stamp their
                    // ownership (the server face's rule,
                    // mirrored): a child inherits its
                    // parent's owner and origin, a root is
                    // the local owner's personal folder.
                    // Without the stamp the product face's
                    // visibility filter could not see the
                    // folder this tree just made.
                    if f.scope == "products" {
                        let (owner, origin) = match f
                            .parent_id
                            .as_deref()
                            .and_then(|pid| {
                                store.folder_scope_owner(pid).ok().flatten()
                            }) {
                            Some((_, owner, origin)) => (owner, origin),
                            None => {
                                (self.owner.id.clone(), "personal".to_string())
                            }
                        };
                        store.set_folder_owner(&f.id, &owner, &origin)?;
                    }
                    Ok(payload_with_names(
                        &store,
                        "folder",
                        &f.id,
                        serde_json::to_value(&f).unwrap_or(Value::Null),
                    ))
                }
                ("POST", ["v1", "folders", id, "rename"]) => {
                    let store = self.store.lock().unwrap();
                    store.rename_folder(
                        id,
                        &str_field(&body, "name").unwrap_or_default(),
                        str_field(&body, "lang").as_deref(),
                    )?;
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
                    let value = match folder {
                        Some(f) => payload_with_names(
                            &store,
                            "folder",
                            &f.id,
                            serde_json::to_value(&f).unwrap_or(Value::Null),
                        ),
                        None => Value::Null,
                    };
                    Ok(value)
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
                        // The stored content-language
                        // preference rides along (line L1):
                        // the client's mirror folds it in
                        // with the list, from whichever
                        // store served the read.
                        "content_language": store.content_language_preference(),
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
                    // Base-language table (user ruling
                    // 2026-12-05 01:37): a language that
                    // just entered the content list is
                    // appended to the END of the base
                    // order; the response names the
                    // appended codes for the one merged
                    // light notice.
                    let base_appended = store.sync_base_languages()?;
                    Ok(json!({ "ok": true, "base_appended": base_appended }))
                }
                // ---- settings: content-language preference
                // (language spec 2026-12-06 §二.2, line L1) ----
                // The single-value global preference, its own
                // setting: the toolbar Swap pick and the
                // settings card's 设为偏好 write here, and
                // NOTHING else is written — the content list
                // keeps its order, the base table keeps its
                // ranks. Same payload shape as the server's
                // routes_auth::content_language pair.
                ("GET", ["v1", "settings", "content-language"]) => {
                    let store = self.lock_timed("GET /v1/settings/content-language");
                    Ok(json!({
                        "content_language": store.content_language_preference(),
                        "effective": store.content_language(),
                    }))
                }
                ("PUT", ["v1", "settings", "content-language"]) => {
                    let code = body
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let store = self.lock_timed("PUT /v1/settings/content-language");
                    let stored = store.set_content_language(&code)?;
                    Ok(json!({ "ok": true, "content_language": stored }))
                }
                // ---- settings: base-language order, LOCAL
                // card (user ruling 2026-12-05 01:37) ----
                // The base order lives in its own settings
                // key, separate from the content-language
                // priority: it governs only binding-set
                // base versions and fallback presentation.
                // Same payload shape as the server's
                // routes_auth::base_languages.
                ("GET", ["v1", "settings", "base-languages"]) => {
                    let store = self.lock_timed("GET /v1/settings/base-languages");
                    // Side-effect-free read (G-15, line L1):
                    // this read persists NOTHING. The
                    // completion it presents is computed in
                    // memory by base_lang_order; writing new
                    // arrivals into the stored table is the
                    // write points' job — Store::open's
                    // baseline build and the languages PUT
                    // arm above — never a read's.
                    let names = local_language_names(&store);
                    let codes = store.base_lang_order();
                    let disp: Vec<String> = codes
                        .iter()
                        .map(|c| {
                            names
                                .iter()
                                .find(|n| lang_code_of(n) == *c)
                                .cloned()
                                .unwrap_or_else(|| c.clone())
                        })
                        .collect();
                    // Canonical-only languages (line P): born
                    // in module page groups, never registered
                    // in the content list, so neither the
                    // stored table nor the read's completion
                    // names them. The card lists them as
                    // not-yet-ranked; this read must NOT
                    // persist them into the stored order —
                    // only the user's explicit join writes,
                    // through the PUT arm below.
                    let unsorted: Vec<String> = store
                        .module_content_languages()
                        .into_iter()
                        .filter(|c| !codes.contains(c))
                        .collect();
                    let unsorted_disp: Vec<String> = unsorted
                        .iter()
                        .map(|c| {
                            names
                                .iter()
                                .find(|n| lang_code_of(n) == *c)
                                .cloned()
                                .unwrap_or_else(|| c.clone())
                        })
                        .collect();
                    Ok(json!({
                        "codes": codes,
                        "names": disp,
                        "unsorted_codes": unsorted,
                        "unsorted_names": unsorted_disp,
                    }))
                }
                ("PUT", ["v1", "settings", "base-languages"]) => {
                    let codes: Vec<String> = body
                        .get("codes")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let store = self.lock_timed("PUT /v1/settings/base-languages");
                    store.set_base_lang_order(&codes)?;
                    Ok(json!({ "ok": true, "codes": store.base_lang_order() }))
                }
                // ---- settings: AI translation, LOCAL card
                // (AI-translation localization, user ruling
                // 2026-12-04, 甲案） ----
                // The local library's own AI configuration: the
                // same four settings keys and the same payload
                // shapes as the server's routes_ai handlers, but
                // answered from THIS library — a user with no
                // organization session at all configures a key
                // here and the client translates in-process
                // against it (content_detail's local translate
                // worker). The echo discipline is the server's:
                // GET returns has_key only, the plaintext key
                // never leaves the store; on PUT an absent
                // api_key field keeps the stored key. The
                // organization server's own card keeps riding
                // pure REST and never lands here (its submit
                // door does not consult this dispatcher).
                ("GET", ["v1", "settings", "ai"]) => {
                    let store = self.lock_timed("GET /v1/settings/ai");
                    let get = |k: &str| {
                        store.get_setting(k).ok().flatten().unwrap_or_default()
                    };
                    let p = get("ai_provider");
                    Ok(json!({
                        "provider": if p.is_empty() { "stub".to_string() } else { p },
                        "endpoint": get("ai_endpoint"),
                        "model": get("ai_model"),
                        "has_key": !get("ai_api_key").is_empty(),
                    }))
                }
                ("PUT", ["v1", "settings", "ai"]) => {
                    let provider = str_field(&body, "provider")
                        .ok_or_else(|| tr("缺少 provider").to_string())?;
                    let store = self.lock_timed("PUT /v1/settings/ai");
                    store.set_setting("ai_provider", &provider)?;
                    if let Some(e) = opt_str_field(&body, "endpoint") {
                        store.set_setting("ai_endpoint", e)?;
                    }
                    if let Some(m) = opt_str_field(&body, "model") {
                        store.set_setting("ai_model", m)?;
                    }
                    if let Some(k) = opt_str_field(&body, "api_key") {
                        store.set_setting("ai_api_key", k)?;
                    }
                    Ok(json!({ "ok": true }))
                }
                // ---- settings: glossary, LOCAL card (same
                // localization) ----
                // The local library's own glossary, stored
                // under the same `glossary` settings key the
                // server route uses, in the same JSON shape
                // (an array of {src, dst} pairs).
                ("GET", ["v1", "settings", "glossary"]) => {
                    let store = self.lock_timed("GET /v1/settings/glossary");
                    let pairs: Vec<qimu_core::translate::GlossaryPair> = store
                        .get_setting("glossary")
                        .ok()
                        .flatten()
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or_default();
                    Ok(json!({ "pairs": pairs }))
                }
                ("PUT", ["v1", "settings", "glossary"]) => {
                    let raw = body
                        .get("pairs")
                        .cloned()
                        .unwrap_or_else(|| json!([]));
                    let pairs: Vec<qimu_core::translate::GlossaryPair> =
                        serde_json::from_value(raw).map_err(|e| {
                            craft_i18n::fmt(
                                tr("术语表格式不合法：{error}"),
                                &[("error", &e.to_string())],
                            )
                        })?;
                    let store = self.lock_timed("PUT /v1/settings/glossary");
                    store.set_setting(
                        "glossary",
                        &serde_json::to_string(&pairs).unwrap_or_default(),
                    )?;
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
                        .map(|(u, v)| {
                            json!({
                                "unit": payload_with_names(
                                    &store,
                                    "unit",
                                    &u.id,
                                    json!(u),
                                ),
                                "version": v,
                            })
                        })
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
                    store.rename_index(
                        id,
                        &str_field(&body, "name").unwrap_or_default(),
                        str_field(&body, "lang").as_deref(),
                    )?;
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
                                str_field(&body, "lang").as_deref(),
                            )?;
                            Ok(json!({ "ok": true }))
                        }
                        Ok(None) => {
                            Err("本地库中没有这份演示，无法重命名".to_string())
                        }
                        Err(e) => return Err(e),
                    }
                }
                ("POST", ["v1", "showroom"]) => {
                    // The canonical submit (SR1-a's entry,
                    // client side, line SR1-b): a body carrying
                    // `canon_index_id` for a module index THIS
                    // library holds is answered locally through
                    // the local showroom's canonical submit —
                    // the row anchors on the module index and
                    // the freeze lands on its pin board, never
                    // on legacy pins. Anything else — a legacy
                    // reference submission, or a canonical
                    // index this library does not hold — is an
                    // organization action and falls through to
                    // REST unchanged. This shape is deliberately
                    // NOT added to claimed_write: that store-less
                    // predicate cannot see the body or the
                    // ownership that decide here, and claiming
                    // the shape wholesale would block lawful
                    // legacy pushes that have no local landing.
                    let canon_index_id = opt_str_field(&body, "canon_index_id")
                        .filter(|s| !s.is_empty());
                    match canon_index_id {
                        Some(index_id) => {
                            let held = {
                                let store = self.store.lock().unwrap();
                                matches!(
                                    store.get_module_index(index_id),
                                    Ok(Some(_))
                                )
                            };
                            if !held {
                                return Err(UNHANDLED.to_string());
                            }
                            Ok(self.submit_module_index_to_local_showroom(
                                index_id,
                                opt_str_field(&body, "title"),
                                opt_str_field(&body, "intro"),
                                opt_str_field(&body, "canon_commit_id"),
                                opt_str_field(&body, "folder_id"),
                                opt_str_field(&body, "folder_name"),
                                opt_str_field(&body, "scope"),
                            )?)
                        }
                        None => return Err(UNHANDLED.to_string()),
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
                    // The language presentation rides the
                    // same door (user ruling 2026-12-04
                    // 01:01): with `lang` named, the rows
                    // present each anchor's block
                    // counterpart in it (the deck twin of
                    // the server handler's pick).
                    let rows = match query_param(q, "lang").filter(|l| !l.is_empty()) {
                        Some(lang) => resolved_entries_at_lang(
                            &store,
                            &commit,
                            &lang,
                            &query_param(q, "top").unwrap_or_default(),
                        ),
                        None => resolved_entries_at(&store, &commit),
                    };
                    Ok(json!({
                        "commit": serde_json::to_value(&commit)
                            .unwrap_or(Value::Null),
                        "resolved_entries": rows,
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
                    Ok(payload_with_names(
                        &store,
                        "index",
                        &idx.id,
                        serde_json::to_value(&idx).unwrap_or(Value::Null),
                    ))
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
                    let outcome = if body.get("mode").and_then(|v| v.as_str())
                        == Some("published")
                    {
                        // Published-face resolution (user
                        // model 2026-12-04): a LIVE showroom
                        // deck re-presents its publish set
                        // through the target language's own
                        // line — anchor number, else closest,
                        // else the priority-first language as
                        // a marked substitute. Only deck
                        // submissions of live items ask for
                        // it; every other caller keeps the
                        // standing working resolution below.
                        let priority =
                            str_field(&body, "priority_lang").unwrap_or_default();
                        store.lang_switch_resolve_published(&items, &lang, &priority)
                    } else {
                        store.lang_switch_resolve(&items, &lang)
                    };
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
                // One canonical material's presentation facts
                // at a language (line SR2-b): the cover
                // version its resolved sequence leads with,
                // whether the whole sequence landed in the
                // requested language, the review mark the
                // cover version carries, and the languages
                // the material can present — the product
                // face's standing read and language switch
                // both consume this, so the face never rides
                // the legacy lang-resolve for canonical
                // materials. A product this library does not
                // hold falls through to REST like the detail
                // read above.
                ("GET", ["v1", "products", id, "materials", mid, "presentation"]) => {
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
                    let language = q
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("language="))
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty());
                    match store.product_material_presentation(&m, language.as_deref())? {
                        Some(pres) => Ok(json!({
                            "canonical": true,
                            "cover_vid": pres.cover_version_id,
                            "landed_language": pres.landed_language,
                            "page_count": pres.page_count,
                            "all_in_language": pres.all_in_language,
                            "mark": pres.mark_source,
                            "languages": pres.languages,
                        })),
                        None => Ok(json!({ "canonical": false })),
                    }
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
                    // Shared FolderRec rows under the
                    // product domain's visibility rule (the
                    // filter lives in core now), matching
                    // the server face exactly: the client
                    // feeds these rows to the shared folder
                    // tree.
                    let out: Vec<Value> = store
                        .list_product_folder_recs(&self.owner.id)?
                        .into_iter()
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

/// POST /v1/versions/review-mark-toggle — the toolbar
/// 人工复核 seat's one write (user ruling 2026-12-04). The
/// seat collects targets in the AI-translation seat's
/// selection shape: module in-use versions ride `direct`,
/// deck references ride `version_refs` (already resolved by
/// the caller against the face it stands on), and index /
/// product references resolve HERE against the local store
/// — an index contributes the versions its branch head's
/// commit resolves to (Locked entries their pinned version,
/// FollowLatest entries the version resolved at this
/// moment); a product contributes the versions its deck and
/// index materials resolve to (a deck through its publish
/// pins, the same rows its own face presents).
///
/// Every candidate version flips individually: a marked
/// version's mark clears, an unmarked version gains a
/// manual mark. A version this library does not hold counts
/// as refused — the arm never falls through to REST
/// (server-held versions follow the materialize-first
/// discipline). The reply carries the flip counts and the
/// affected module ids so the caller can refresh the open
/// faces.
fn review_mark_toggle(
    store: &qimu_core::store::Store,
    body: &Value,
) -> Result<Value, String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut refused: usize = 0;
    let push_resolved = |rows: &[Value], candidates: &mut Vec<String>| {
        for row in rows {
            let vid = row["resolved"]["id"].as_str().unwrap_or("");
            if !vid.is_empty() {
                candidates.push(vid.to_string());
            }
        }
    };
    let push_index = |store: &qimu_core::store::Store,
                      index_id: &str,
                      branch: &str,
                      candidates: &mut Vec<String>|
     -> bool {
        let commit = store
            .branch_head(index_id, branch)
            .ok()
            .flatten()
            .and_then(|head| store.get_commit(&head).ok());
        match commit {
            Some(commit) => {
                push_resolved(&resolved_entries(store, &commit), candidates);
                true
            }
            None => false,
        }
    };
    for key in ["direct", "version_refs"] {
        if let Some(arr) = body.get(key).and_then(Value::as_array) {
            for v in arr {
                if let Some(id) = v.as_str() {
                    if !id.is_empty() {
                        candidates.push(id.to_string());
                    }
                }
            }
        }
    }
    if let Some(arr) = body.get("indexes").and_then(Value::as_array) {
        for ix in arr {
            let id = ix["id"].as_str().unwrap_or("");
            let branch = ix["branch"].as_str().unwrap_or("main");
            if id.is_empty() || !push_index(store, id, branch, &mut candidates) {
                refused += 1;
            }
        }
    }
    if let Some(arr) = body.get("products").and_then(Value::as_array) {
        for pv in arr {
            let pid = pv.as_str().unwrap_or("");
            let materials = if pid.is_empty() {
                Err(())
            } else {
                store
                    .get_product(pid)
                    .map_err(|_| ())
                    .and_then(|p| store.list_product_materials(&p.id).map_err(|_| ()))
            };
            let materials = match materials {
                Ok(m) => m,
                Err(()) => {
                    refused += 1;
                    continue;
                }
            };
            for m in materials.iter().filter(|m| m.kind == "ppt") {
                match m.ref_kind.as_str() {
                    "deck" => {
                        let commit = store
                            .get_showroom(&m.ref_id)
                            .ok()
                            .flatten()
                            .and_then(|item| {
                                let commit = match &item.commit_id {
                                    Some(cid) => store.get_commit(cid).ok(),
                                    None => item
                                        .source_index_id
                                        .as_ref()
                                        .and_then(|id| {
                                            store.branch_head(id, "main").ok().flatten()
                                        })
                                        .and_then(|head| store.get_commit(&head).ok()),
                                };
                                commit.map(|c| {
                                    let pins =
                                        store.showroom_pins(&item.id).unwrap_or_default();
                                    (c, pins)
                                })
                            });
                        match commit {
                            Some((commit, pins)) => push_resolved(
                                &resolved_entries_pinned(store, &commit, &pins),
                                &mut candidates,
                            ),
                            None => refused += 1,
                        }
                    }
                    "index" => {
                        if !push_index(store, &m.ref_id, "main", &mut candidates) {
                            refused += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut marked: usize = 0;
    let mut cleared: usize = 0;
    let mut units: Vec<String> = Vec::new();
    for vid in candidates {
        if !seen.insert(vid.clone()) {
            continue;
        }
        let version = match store.get_version(&vid) {
            Ok(v) => v,
            Err(_) => {
                refused += 1;
                continue;
            }
        };
        match store.toggle_review_mark(&vid)? {
            Some(_) => marked += 1,
            None => cleared += 1,
        }
        if let Ok(rend) = store.get_rendition(&version.rendition_id) {
            if !units.contains(&rend.unit_id) {
                units.push(rend.unit_id);
            }
        }
    }
    Ok(json!({
        "marked": marked,
        "cleared": cleared,
        "refused": refused,
        "units": units,
    }))
}
