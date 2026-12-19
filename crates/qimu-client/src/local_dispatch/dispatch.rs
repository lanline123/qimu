use super::*;
use super::module_model;
use super::deck::{payload_with_names, query_param};
use super::payload::{b64_field, bool_field, opt_str_field, str_field, NOT_FOUND, UNHANDLED};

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
    matches!((method, p), ("POST", "/v1/attachments")) || (method == "POST" && p.starts_with("/v1/folders/") && p.ends_with("/delete"))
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
    /// never be answered from the wrong store. (The POST
    /// /v1/showroom submit arm retired with the publish chain,
    /// line XM2: submission is the only road into the
    /// organization now, and it is a remote call by design.)
    /// Two showroom arms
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
                // An arm whose target object this library does
                // not hold (organization/server object, line E:
                // module duplicate/transfer/reseat/folder and
                // version copy) falls through to REST exactly
                // like the product arms below; a locally held
                // object is answered here and never reaches
                // the server.
                Err(error) if error == UNHANDLED => DispatchOutcome::NotHeld,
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
                ("POST", ["v1", "folders", id, "delete-snapshot"]) => {
                    // Line YS: the folder delete's undo
                    // pre-image, read-only — the delete worker
                    // captures it through this arm immediately
                    // before the delete arm above runs, and the
                    // completion drain records it into the
                    // application history. Local face only: the
                    // server routes carry no equivalent (its
                    // deletes are not this client's history).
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
                    let store = self.store.lock().unwrap();
                    let snap = store.snapshot_folder_delete(id, mode)?;
                    Ok(serde_json::to_value(&snap).map_err(|e| e.to_string())?)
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
                // shared table (unit_text::lang_code_of),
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
                    let ai = qimu_core::translate::AiSettings::load(&store);
                    Ok(json!({
                        "provider": ai.provider,
                        "endpoint": ai.endpoint,
                        "model": ai.model,
                        "has_key": ai.has_key(),
                    }))
                }
                ("PUT", ["v1", "settings", "ai"]) => {
                    let provider = str_field(&body, "provider")
                        .ok_or_else(|| tr("缺少 provider").to_string())?;
                    let store = self.lock_timed("PUT /v1/settings/ai");
                    qimu_core::translate::AiSettings::save(
                        &store,
                        &provider,
                        opt_str_field(&body, "endpoint"),
                        opt_str_field(&body, "model"),
                        opt_str_field(&body, "api_key"),
                    )?;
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
                    let pairs = qimu_core::translate::load_glossary(&store);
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
                    qimu_core::translate::save_glossary(&store, &pairs)?;
                    Ok(json!({ "ok": true }))
                }
                // ---- trash ----
                ("POST", ["v1", "trash"]) => {
                    // Showroom only (retire batch 5): the
                    // legacy index / unit / version kinds
                    // retired with their faces — canonical
                    // modules and versions bin through the
                    // module routes, canonical indexes delete
                    // outright. A showroom row THIS library
                    // holds trashes locally, with the server
                    // handler's title and origin （演示厅）.
                    // A row this library does not hold is an
                    // organization item — and since the
                    // deletion exception (user ruling
                    // 2026-12-02 15:36) its delete is a local
                    // removal in the funnel, which never sends
                    // this route an organization id. A miss
                    // here has no lawful landing: falling
                    // through would write a trash row on the
                    // server for a deck the copy rule forbids
                    // touching, so the arm answers with the
                    // honest local error instead of the
                    // UNHANDLED sentinel.
                    let kind = str_field(&body, "kind").unwrap_or_default();
                    let object_id = str_field(&body, "object_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    // A local/cached product copy deletes
                    // into the trash too (2026-12-15): the
                    // overlay hides it, restore brings the
                    // copy back exactly as it was.
                    if kind == "product" {
                        let product = match store.get_product(&object_id) {
                            Ok(p) => p,
                            Err(_) => {
                                return Err(
                                    "本地库中没有这个产品，无法移入回收站"
                                        .to_string(),
                                )
                            }
                        };
                        let rec = store.trash_add(
                            &kind,
                            &object_id,
                            &product.name,
                            "产品",
                            &self.owner.display_name,
                        )?;
                        return Ok(
                            serde_json::to_value(&rec).unwrap_or(Value::Null)
                        );
                    }
                    if kind != "showroom" {
                        return Err("unknown trash kind".to_string());
                    }
                    let item = match store.get_showroom(&object_id) {
                        Ok(Some(it)) => it,
                        Ok(None) => {
                            return Err(
                                "本地库中没有这份演示，无法移入回收站".to_string(),
                            )
                        }
                        Err(e) => return Err(e),
                    };
                    let rec = store.trash_add(
                        &kind,
                        &object_id,
                        &item.title,
                        "演示厅",
                        &self.owner.display_name,
                    )?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                // The trash overlay's list / restore /
                // purge (the bin page's 已删演示/产品
                // section): local rows only, the same
                // overlay POST /v1/trash writes.
                ("GET", ["v1", "trash"]) => {
                    let store = self.store.lock().unwrap();
                    let rows = store.trash_list()?;
                    Ok(json!({
                        "items": serde_json::to_value(&rows)
                            .unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "trash", id, "restore"]) => {
                    let store = self.store.lock().unwrap();
                    let rec = store.trash_restore(id)?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "trash", id, "purge"]) => {
                    let store = self.store.lock().unwrap();
                    let rec = store.trash_purge(id)?;
                    Ok(serde_json::to_value(&rec).unwrap_or(Value::Null))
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
                ("GET", ["v1", "presentations", id]) => {
                    // The canonical presentation object of an
                    // item THIS library holds (line VP): the
                    // local seat of the server channel's detail
                    // door, in the same wire shape — the item
                    // plus its resolved entry/page sequence from
                    // core's unified resolution read. An item
                    // this library does not hold is an
                    // organization presentation: fall through to
                    // REST, which serves it under the item
                    // access rule or 404s in its own words.
                    let lang = query_param(q, "lang");
                    let store = self.store.lock().unwrap();
                    let item = match store.get_showroom(id) {
                        Ok(Some(item)) => item,
                        _ => return Err(UNHANDLED.to_string()),
                    };
                    let Some(index_id) = item.canon_index_id.clone() else {
                        return Err(UNHANDLED.to_string());
                    };
                    let presentation = store.read_canon_presentation(
                        &index_id,
                        item.canon_commit_id.as_deref(),
                        lang.as_deref(),
                    )?;
                    let mut item_value =
                        serde_json::to_value(&item).unwrap_or(Value::Null);
                    item_value["submitted_by_id"] = json!(item.submitted_by.clone());
                    if item.submitted_by == self.owner.id {
                        item_value["submitted_by"] =
                            json!(self.owner.display_name.clone());
                    }
                    let mut presentation_value =
                        serde_json::to_value(&presentation).unwrap_or(Value::Null);
                    presentation_value["page_count"] = json!(presentation.page_count());
                    Ok(json!({
                        "item": item_value,
                        "presentation": presentation_value,
                    }))
                }
                ("GET", ["v1", "presentations", id, "fetch"]) => {
                    // The fetch bundle of a locally held
                    // presentation (line VP): the local seat of
                    // the server channel's fetch door — the
                    // format-2 manifest + page bytes a landing
                    // consumes, in the same wire shape. A miss
                    // falls through to REST like the detail arm.
                    let lang = query_param(q, "lang");
                    let held = {
                        let store = self.store.lock().unwrap();
                        matches!(store.get_showroom(id), Ok(Some(_)))
                    };
                    if !held {
                        return Err(UNHANDLED.to_string());
                    }
                    let (manifest, files) =
                        self.canon_fetch_of_item(id, lang.as_deref())?;
                    let files: Vec<Value> = files
                        .into_iter()
                        .map(|(content_hash, bytes)| {
                            json!({
                                "content_hash": content_hash,
                                "data_base64": base64::Engine::encode(
                                    &base64::engine::general_purpose::STANDARD,
                                    &bytes,
                                ),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "item_id": id,
                        "manifest": manifest,
                        "files": files,
                    }))
                }
                // ---- attachments (P4) ----
                ("POST", ["v1", "attachments"]) => {
                    // Attachments hang off canonical parents
                    // (module / module_index / showroom, retire
                    // batch 5 — the server face's value domain)
                    // in this library. A parent this library
                    // does not hold falls through to REST.
                    let parent_id = str_field(&body, "parent_id").unwrap_or_default();
                    let parent_type =
                        str_field(&body, "parent_type").unwrap_or_default();
                    let store = self.lock_timed("POST /v1/attachments");
                    let held = match parent_type.as_str() {
                        "module" => matches!(
                            store.get_module_record(&parent_id),
                            Ok(Some(_))
                        ),
                        "module_index" => matches!(
                            store.get_module_index(&parent_id),
                            Ok(Some(_))
                        ),
                        "showroom" => matches!(
                            store.get_showroom(&parent_id),
                            Ok(Some(_))
                        ),
                        _ => false,
                    };
                    if !held {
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
                    // The list door names only a parent id;
                    // any canonical parent this library holds
                    // answers, anything else falls through.
                    let parent = query_param(q, "parent_id").unwrap_or_default();
                    let store = self.store.lock().unwrap();
                    let held = matches!(store.get_module_record(&parent), Ok(Some(_)))
                        || matches!(store.get_module_index(&parent), Ok(Some(_)))
                        || matches!(store.get_showroom(&parent), Ok(Some(_)));
                    if !held {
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
                // 「准备客户拜访」离线检查 (line C-visit,
                // 我方新增): the read-only readiness audit
                // over the local library — versions,
                // references, material files, language,
                // review marks, expiry/withdrawal. Local
                // only by construction: an offline verdict
                // about server-held bytes would be a lie,
                // so this arm never falls through to REST.
                ("POST", ["v1", "visit-check"]) => {
                    let store = self.store.lock().unwrap();
                    let ids = |key: &str| -> Vec<String> {
                        body.get(key)
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    let report = store.visit_check(
                        &qimu_core::visit_check::VisitCheckRequest {
                            index_ids: ids("index_ids"),
                            product_ids: ids("product_ids"),
                            showroom_ids: ids("showroom_ids"),
                            language: opt_str_field(&body, "language")
                                .map(str::to_string),
                            now_ms: 0,
                        },
                    )?;
                    Ok(json!({
                        "report": serde_json::to_value(&report)
                            .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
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
                    // A cover chosen at create time (the
                    // product image, cover_ref `img:<hash>`,
                    // user ruling 2026-12-13) lands with the
                    // product in the same call.
                    let p = match str_field(&body, "cover_ref") {
                        Some(cover) if !cover.is_empty() => store.update_product(
                            &p.id,
                            None,
                            None,
                            Some(&cover),
                            None,
                        )?,
                        _ => p,
                    };
                    let mut v = serde_json::to_value(&p).unwrap_or(Value::Null);
                    v["materials"] = json!([]);
                    Ok(v)
                }
                // The reorder landing for own products
                // (line S8): the full new order rewrites
                // the core sort column. A product list
                // this library does not hold never reaches
                // here — another member's products reorder
                // on personal seats client-side.
                ("POST", ["v1", "products", "reorder"]) => {
                    let store = self.store.lock().unwrap();
                    let ids: Vec<String> = body
                        .get("ids")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    store.reorder_products(&ids)?;
                    Ok(json!({ "ok": true }))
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
                        "material_folders": serde_json::to_value(
                            store.list_product_material_folders(id)?,
                        )
                        .unwrap_or(Value::Null),
                        // Materials that stand in the list
                        // but do not open in this library
                        // (cross-library snapshot line): the
                        // detail face names them instead of
                        // presenting a complete-looking list
                        // whose PPT rows are dead.
                        "material_issues": serde_json::to_value(
                            store.product_material_issues(id)?,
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
                            "ref_status": pres.ref_status,
                            "ref_title": pres.ref_title,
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
                        "material_folders": serde_json::to_value(
                            store.list_product_material_folders(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                // Deep-copy a product (line S3): material rows
                // and the file tree copy, references never do;
                // the copy is the copier's personal product.
                // folder_id absent files it with its source,
                // null/"" unfiles it. A product this library
                // does not hold falls through to the server
                // duplicate route (tail line C); a held one
                // is duplicated here and never reaches REST.
                ("POST", ["v1", "products", id, "duplicate"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let folder_id = match body.get("folder_id") {
                        None => None,
                        Some(Value::Null) => Some(None),
                        Some(v) => Some(v.as_str()),
                    };
                    let p = store.duplicate_product(id, folder_id, &self.owner.id)?;
                    Ok(json!({
                        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
                        "materials": serde_json::to_value(
                            store.list_product_materials(&p.id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                // Copy / transfer one material row (line S3):
                // copy carries all fields into the target
                // product (default: its own), transfer moves
                // the very row there.
                ("POST", ["v1", "products", id, "materials", mid, "duplicate"]) => {
                    let store = self.store.lock().unwrap();
                    // Holding rule (tail line C, the line-E
                    // caliber): both products held answers
                    // locally and never reaches REST; neither
                    // held is an organization pair and falls
                    // through to the server route; exactly one
                    // held is cross-library, refused here.
                    let target = str_field(&body, "target_product_id")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| id.to_string());
                    match (
                        store.get_product(id).is_ok(),
                        store.get_product(&target).is_ok(),
                    ) {
                        (true, true) => {}
                        (false, false) => {
                            return Err(UNHANDLED.to_string())
                        }
                        _ => {
                            return Err(
                                "材料与目标产品不在同一库中，不能跨本地库与组织库复制"
                                    .into(),
                            )
                        }
                    }
                    let m = store
                        .get_product_material(mid)
                        .map_err(|_| NOT_FOUND.to_string())?;
                    if m.product_id != *id {
                        return Err(NOT_FOUND.to_string());
                    }
                    let m = store.duplicate_product_material(mid, &target)?;
                    Ok(serde_json::to_value(&m).unwrap_or(Value::Null))
                }
                ("POST", ["v1", "products", id, "materials", mid, "transfer"]) => {
                    let store = self.store.lock().unwrap();
                    // Same holding rule as the duplicate arm
                    // above (tail line C).
                    let target = str_field(&body, "target_product_id")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| id.to_string());
                    match (
                        store.get_product(id).is_ok(),
                        store.get_product(&target).is_ok(),
                    ) {
                        (true, true) => {}
                        (false, false) => {
                            return Err(UNHANDLED.to_string())
                        }
                        _ => {
                            return Err(
                                "材料与目标产品不在同一库中，不能跨本地库与组织库过户"
                                    .into(),
                            )
                        }
                    }
                    let m = store
                        .get_product_material(mid)
                        .map_err(|_| NOT_FOUND.to_string())?;
                    if m.product_id != *id {
                        return Err(NOT_FOUND.to_string());
                    }
                    let m = store.transfer_product_material(mid, &target)?;
                    Ok(serde_json::to_value(&m).unwrap_or(Value::Null))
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
                    let mut store = self.store.lock().unwrap();
                    let product: qimu_core::store::ProductRec =
                        serde_json::from_value(body.get("product").cloned().unwrap_or(Value::Null))
                            .map_err(|e| format!("缓存数据损坏：{e}"))?;
                    if product.id != *id || product.origin != "admin" {
                        return Err("只有服务器下发的产品可以缓存到本地".into());
                    }
                    let materials: Vec<qimu_core::store::ProductMaterialRec> =
                        serde_json::from_value(body.get("materials").cloned().unwrap_or(json!([])))
                            .map_err(|e| format!("缓存数据损坏：{e}"))?;
                    // Every material kind lands (product
                    // snapshot line): the material tree
                    // and the file blobs beside the rows,
                    // hash-verified in core.
                    let folders: Vec<qimu_core::store::ProductMaterialFolderRec> =
                        serde_json::from_value(
                            body.get("material_folders")
                                .cloned()
                                .unwrap_or(json!([])),
                        )
                        .unwrap_or_default();
                    let mut blobs: Vec<(String, Vec<u8>)> = Vec::new();
                    if let Some(map) =
                        body.get("blobs").and_then(|b| b.as_object())
                    {
                        for (hash, data) in map {
                            let bytes = data
                                .as_str()
                                .and_then(|d| crate::b64d(d).ok())
                                .ok_or_else(|| {
                                    "缓存数据损坏：材料文件".to_string()
                                })?;
                            blobs.push((hash.clone(), bytes));
                        }
                    }
                    // Each PPT material's own deck beside
                    // its row (cross-library snapshot
                    // line): the row's reference names the
                    // server library's ids, so core rebuilds
                    // it onto a local version from the deck.
                    let mut material_decks: Vec<(String, Vec<u8>)> =
                        Vec::new();
                    if let Some(map) = body
                        .get("material_decks")
                        .and_then(|b| b.as_object())
                    {
                        for (material_id, data) in map {
                            let bytes = data
                                .as_str()
                                .and_then(|d| crate::b64d(d).ok())
                                .ok_or_else(|| {
                                    "缓存数据损坏：演示材料".to_string()
                                })?;
                            material_decks
                                .push((material_id.clone(), bytes));
                        }
                    }
                    let p = store.import_product_snapshot_full(
                        &product,
                        &materials,
                        &folders,
                        &blobs,
                        &material_decks,
                    )?;
                    Ok(json!({
                        "product": serde_json::to_value(&p).unwrap_or(Value::Null),
                        "materials": serde_json::to_value(
                            store.list_product_materials(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "material_folders": serde_json::to_value(
                            store.list_product_material_folders(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "material_issues": serde_json::to_value(
                            store.product_material_issues(id)?,
                        )
                        .unwrap_or(Value::Null),
                        "local": true,
                    }))
                }
                // Verification is a local-only background task. It checks
                // bytes on disk rather than downloading from a blob server.
                ("POST", ["v1", "products", id, "verify-offline-visit"]) => {
                    self.verify_offline_product_visit(id, body["language"].as_str())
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
                // Cover image twin (line T4): a locally
                // held product lands the bytes in this
                // library's blob store and names them by
                // cover_ref `img:<hash>`; a product this
                // library does not hold falls through to
                // the server face, which stores the same
                // form server-side (admin-dispatched and
                // own-on-server products alike). GET is
                // the read twin for a held product.
                ("POST", ["v1", "products", id, "cover"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let data = str_field(&body, "data_base64")
                        .unwrap_or_default();
                    if data.trim().is_empty() {
                        let p = store.update_product(
                            id,
                            None,
                            None,
                            Some(""),
                            None,
                        )?;
                        return Ok(json!({
                            "product": serde_json::to_value(&p)
                                .unwrap_or(Value::Null),
                        }));
                    }
                    let bytes = crate::b64d(&data)?;
                    let hash = store.file_put(&bytes)?;
                    let cover_ref = format!("img:{hash}");
                    let p = store.update_product(
                        id,
                        None,
                        None,
                        Some(&cover_ref),
                        None,
                    )?;
                    Ok(json!({
                        "product": serde_json::to_value(&p)
                            .unwrap_or(Value::Null),
                    }))
                }
                ("GET", ["v1", "products", id, "cover"]) => {
                    let store = self.store.lock().unwrap();
                    let Ok(p) = store.get_product(id) else {
                        return Err(UNHANDLED.to_string());
                    };
                    let Some(hash) =
                        qimu_core::store_misc::product_cover_image_hash(
                            &p.cover_ref,
                        )
                    else {
                        return Err(NOT_FOUND.to_string());
                    };
                    let bytes = store.file_get(hash)?;
                    Ok(json!({
                        "hash": hash,
                        "data_base64": crate::b64e(&bytes),
                    }))
                }
                ("GET", ["v1", "products", id, "material-folders"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    Ok(json!({
                        "folders": serde_json::to_value(
                            store.list_product_material_folders(id)?,
                        )
                        .unwrap_or(Value::Null)
                    }))
                }
                ("POST", ["v1", "products", id, "material-folders"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let f = store.create_product_material_folder(
                        id,
                        &str_field(&body, "parent_id").unwrap_or_default(),
                        &str_field(&body, "name").unwrap_or_default(),
                    )?;
                    Ok(serde_json::to_value(&f).unwrap_or(Value::Null))
                }
                ("PATCH", ["v1", "products", id, "material-folders", fid]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    // Rename and/or reparent (line T4:
                    // the server face's exact reading —
                    // an absent name keeps the standing
                    // one, parent_id moves the folder).
                    if let Some(name) = str_field(&body, "name") {
                        store.rename_product_material_folder(fid, &name)?;
                    }
                    if let Some(parent_id) = str_field(&body, "parent_id") {
                        store.move_product_material_folder(fid, &parent_id)?;
                    }
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "products", id, "material-folders", fid, "delete"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    store.delete_product_material_folder(fid)?;
                    Ok(json!({ "ok": true }))
                }
                ("POST", ["v1", "products", id, "materials"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    // folder_id files the new material
                    // in the same call (line T4, the
                    // server face's reading); validated
                    // before the row lands.
                    let folder_id =
                        str_field(&body, "folder_id").unwrap_or_default();
                    if !folder_id.is_empty() {
                        let f = store
                            .get_product_material_folder(&folder_id)
                            .map_err(|_| NOT_FOUND.to_string())?;
                        if f.product_id != *id {
                            return Err(NOT_FOUND.to_string());
                        }
                    }
                    // Line C-demo: a showroom reference may
                    // only be created against a currently
                    // published demo in THIS library (the
                    // holder the material row lands in).
                    if str_field(&body, "ref_kind").as_deref() == Some("showroom") {
                        store.validate_showroom_material_ref(
                            &str_field(&body, "ref_id").unwrap_or_default(),
                        )?;
                    }
                    let m = store.add_product_material_body(
                        id,
                        &str_field(&body, "kind").unwrap_or_default(),
                        &str_field(&body, "title").unwrap_or_default(),
                        &str_field(&body, "ref_kind").unwrap_or_default(),
                        &str_field(&body, "ref_id").unwrap_or_default(),
                        &str_field(&body, "path").unwrap_or_default(),
                        &str_field(&body, "url").unwrap_or_default(),
                        &str_field(&body, "body").unwrap_or_default(),
                    )?;
                    let m = if folder_id.is_empty() {
                        m
                    } else {
                        store.move_product_material(&m.id, &folder_id)?
                    };
                    Ok(serde_json::to_value(&m).unwrap_or(Value::Null))
                }
                ("PATCH", ["v1", "products", id, "materials", mid]) => {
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
                    let mut m = store.update_product_material(
                        mid,
                        str_field(&body, "title").as_deref(),
                        str_field(&body, "body").as_deref(),
                    )?;
                    if let Some(fid) = str_field(&body, "folder_id") {
                        m = store.move_product_material(mid, &fid)?;
                    }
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
                // The reorder landing for one product's
                // materials (line S8): reorder_products'
                // twin on the material sort column.
                ("POST", ["v1", "products", id, "materials", "reorder"]) => {
                    let store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let ids: Vec<String> = body
                        .get("ids")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    store.reorder_product_materials(id, &ids)?;
                    Ok(json!({ "ok": true }))
                }
                // Repair this library's copy of a product
                // (cross-library snapshot line): PPT rows
                // pointing at another library's ids are
                // rebuilt from their persisted deck blobs;
                // what cannot be repaired stays named in
                // the remaining issues.
                ("POST", ["v1", "products", id, "materials", "repair"]) => {
                    let mut store = self.store.lock().unwrap();
                    if store.get_product(id).is_err() {
                        return Err(UNHANDLED.to_string());
                    }
                    let (repaired, remaining) =
                        store.repair_product_materials(id)?;
                    Ok(json!({
                        "ok": true,
                        "repaired": repaired,
                        "material_issues": serde_json::to_value(
                            &remaining,
                        )
                        .unwrap_or(Value::Null),
                    }))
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

/// Sibling sentinel for "no arm owns this (method, path) shape
/// at all" — raised only by the route match's default arm
/// (DispatchOutcome::NoRoute). Kept apart from UNHANDLED so a
/// missing local arm (a client/dispatcher sync bug, e.g. the
/// batch55 language-route deletion) is never mistaken for a
/// server-owned object and shipped off to REST, where its
/// failure would surface as a network error.
const NOROUTE: &str = "\u{0}qimu-local-noroute";

/// POST /v1/versions/review-mark-toggle — the toolbar
/// 人工复核 seat's one write. The ladder is bottom-to-top
/// (user ruling 2026-12-12): a mark sits on ONE object
/// and displays upward through whoever references it,
/// never downward. So the body names objects, not the
/// versions under them:
///
/// - `direct`: version ids — a module's shown / in-use
///   version, an entry card's resolved version. The mark
///   lands on the version and shows wherever that version
///   is referenced.
/// - `indexes` / `decks` / `products`: container ids.
///   The mark lands on the container ITSELF (core's
///   object_review_marks); the versions inside are
///   untouched. A marked index shows on the index and on
///   decks referencing / published from it; a marked deck
///   or product shows on itself alone.
///
/// The pre-2026-12-12 arm resolved containers DOWN to
/// their versions and flipped those — exactly the
/// direction the ruling retired, so no such resolution
/// remains here. Every named object flips individually;
/// an object this library does not hold counts as refused
/// (materialize-first, as with local translation) and the
/// arm never falls through to REST. The reply carries the
/// flip counts and the affected module ids so the caller
/// can refresh the open faces.
fn review_mark_toggle(
    store: &qimu_core::store::Store,
    body: &Value,
) -> Result<Value, String> {
    let mut marked: usize = 0;
    let mut cleared: usize = 0;
    let mut refused: usize = 0;
    let mut units: Vec<String> = Vec::new();

    // Version rung: canonical module versions only
    // (retire batch 5 — the legacy version/rendition
    // existence leg retired with the old model; marks are
    // keyed by version id in the one table).
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Some(arr) = body.get("direct").and_then(Value::as_array) {
        for v in arr {
            let Some(vid) = v.as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            if !seen.insert(vid.to_string()) {
                continue;
            }
            // The `units` refresh list carries the owning
            // module id: the open #31 frame holds its version
            // chips in a snapshot, so without its module id
            // here the toggle never reloaded it and the chip
            // only appeared after a manual refresh (user
            // report 2026-12-12).
            let Some(module_version) =
                store.get_module_version(vid).ok().flatten()
            else {
                refused += 1;
                continue;
            };
            match store.toggle_review_mark(vid)? {
                Some(_) => marked += 1,
                None => cleared += 1,
            }
            if !units.contains(&module_version.module_id) {
                units.push(module_version.module_id);
            }
        }
    }

    // Container rungs: the flip touches the container row
    // alone (core validates kind + local holding; an
    // unheld container is a refusal, not a hard error, so
    // one stale id never sinks the batch).
    for (key, kind) in [
        ("indexes", "index"),
        ("decks", "deck"),
        ("products", "product"),
    ] {
        let Some(arr) = body.get(key).and_then(Value::as_array) else {
            continue;
        };
        let mut seen_objects: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for v in arr {
            // Container ids ride as plain strings (the
            // legacy {id, branch} index shape retired with
            // the old index model, batch 5).
            let id = v.as_str().unwrap_or("");
            if id.is_empty() || !seen_objects.insert(id.to_string()) {
                continue;
            }
            match store.toggle_object_review_mark(kind, id) {
                Ok(Some(_)) => marked += 1,
                Ok(None) => cleared += 1,
                Err(_) => refused += 1,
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
