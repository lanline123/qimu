//! 导入域：PPT 导入管线、重复导入/页面合并/疑似重复提示。

use super::*;


/// Events from the import worker thread. `Opened` was the staged
/// import's (line ⑤) intermediate beat: stage 1 landed every
/// page as a one-page unit, so the UI refreshed and showed the
/// deck while grouping still ran on the worker. Its only
/// sender (the staged import thread) was retired with the LAN
/// share save's canonical migration (line I-1b); the variant
/// and its drain arm stay until the legacy import UI state
/// around them (import_open_units and its refresh machinery)
/// is excised with the rest of the legacy import surface.
/// `Done` is every live flow's terminal beat — exactly one
/// per import, Ok the success wording the caller's flow
/// computed from the import payload, Err the failure wording.
pub(super) enum ImportEvent {
    Opened(u64, String, Vec<String>),
    Done(u64, Result<String, String>),
    /// A canonical module import opened a deck whose plan
    /// splits it into several blocks (line P5-3): nothing has
    /// been written yet and `importing` stays set while the
    /// plan prompt is up; the prompt's confirm sends the
    /// terminal Done, its cancel clears `importing` directly.
    ModulePlan(u64, Box<ModuleImportPlanPrompt>),
    /// A canonical module import opened a deck whose page
    /// sequence exactly matches an existing canonical index
    /// (line P5-2, design V2 §3): nothing has been written
    /// yet and `importing` stays set while the duplicate
    /// prompt is up; "import anyway" resumes the very flow
    /// the open was feeding (plan prompt or direct commit),
    /// the other two choices clear `importing` directly.
    ModuleDuplicate(u64, Box<ModuleImportDup>),
    /// A canonical lazy import resumed at startup finished
    /// landing (line P5-4): no generation — the resume runs
    /// outside any import generation, like the legacy lazy
    /// pipeline — and the drain only refreshes the walls so
    /// the landed pages show.
    ModuleLazyResumed,
}

/// Where a canonical module import's blocks land (line
/// P5-3): into one existing module as drafts, or each into
/// a new module of its own. The new-modules carrier also
/// names the auto-index's filing folder (line P5-8): the
/// import context's index folder — a drop on the #20 wall
/// or its empty-folder placeholder — or empty for the
/// unclassified landing every other entry keeps.
#[derive(Clone)]
pub(super) enum ModulePlanTarget {
    ExistingModule(String),
    NewModules {
        group_id: String,
        folder_id: String,
        index_folder_id: String,
    },
}

/// One plan block as the confirmation window shows it: the
/// editable name plus the deck facts the user decides on.
/// `pages` are the block's 0-based slide indices, carried
/// through to the commit unchanged except by merges.
#[derive(Clone)]
pub(super) struct PlanBlockUi {
    name: String,
    pages: Vec<usize>,
    lang: Option<String>,
    first_page: usize,
    last_page: usize,
    languages: Vec<String>,
    known: usize,
}

/// The import-plan confirmation (line P5-3, design §3.3):
/// raised when a canonical module import's opened deck has
/// a plan of more than one block. The open phase wrote
/// nothing, so the prompt holds only the opened state, the
/// editable blocks and the file to re-read at confirm time;
/// cancelling drops it and leaves the library untouched.
#[derive(Clone)]
pub(super) struct ModuleImportPlanPrompt {
    path: std::path::PathBuf,
    pub(super) filename: String,
    target: ModulePlanTarget,
    opened: Value,
    blocks: Vec<PlanBlockUi>,
}

impl ModuleImportPlanPrompt {
    /// Build the prompt from a `module-imports/open`
    /// response (its `opened` and `plan` values).
    fn from_open(
        path: std::path::PathBuf,
        filename: String,
        target: ModulePlanTarget,
        open_value: &Value,
    ) -> Option<Self> {
        let pages = open_value.get("opened")?.get("pages")?.as_array()?;
        let plan = open_value.get("plan")?.as_array()?;
        let mut blocks = Vec::new();
        for block in plan {
            let indices: Vec<usize> = block
                .get("pages")?
                .as_array()?
                .iter()
                .filter_map(Value::as_u64)
                .map(|i| i as usize)
                .collect();
            if indices.is_empty() {
                return None;
            }
            let mut languages: Vec<String> = Vec::new();
            let mut known = 0usize;
            for &i in &indices {
                let page = pages.get(i)?;
                let lang = s(page, "language");
                if !lang.is_empty() && !languages.contains(&lang) {
                    languages.push(lang);
                }
                if page
                    .get("known_page_id")
                    .map(|v| !v.is_null())
                    .unwrap_or(false)
                {
                    known += 1;
                }
            }
            blocks.push(PlanBlockUi {
                name: s(block, "name"),
                first_page: *indices.first().unwrap(),
                last_page: *indices.last().unwrap(),
                pages: indices,
                lang: block
                    .get("lang")
                    .and_then(Value::as_str)
                    .map(|v| v.to_string()),
                languages,
                known,
            });
        }
        if blocks.is_empty() {
            return None;
        }
        Some(Self {
            path,
            filename,
            target,
            opened: open_value
                .get("opened")
                .cloned()
                .unwrap_or(Value::Null),
            blocks,
        })
    }

    /// The plan as the commit routes take it.
    fn plan_json(&self) -> Value {
        let blocks: Vec<Value> = self
            .blocks
            .iter()
            .map(|b| {
                json!({
                    "name": b.name,
                    "pages": b.pages,
                    "form": Value::Null,
                    "lang": b.lang,
                })
            })
            .collect();
        Value::Array(blocks)
    }
}

/// The canonical import's whole-deck duplicate prompt
/// payload (line P5-2, design V2 §3.3): the open response
/// (opened state + default plan), the deck bytes and the
/// import target ride along, so "import anyway" resumes
/// the interrupted flow exactly where the open left it —
/// the multi-block plan prompt for a sectioned deck, the
/// direct commit otherwise. The matched index's identity
/// is the prompt's content.
pub(super) struct ModuleImportDup {
    pub(super) filename: String,
    pub(super) path: std::path::PathBuf,
    pub(super) target: ModulePlanTarget,
    pub(super) open_value: Value,
    pub(super) bytes: Vec<u8>,
    /// The scoped pipeline's per-page plan flag (line
    /// P5-8): an import-anyway resume rebuilds the
    /// per-page plan from the open response instead of
    /// resuming into the plan prompt / default plan.
    pub(super) per_page: bool,
    pub(super) index_id: String,
    pub(super) index_name: String,
    pub(super) index_created_ms: i64,
    pub(super) page_count: i64,
    pub(super) published: bool,
}

/// One side of the page-merge confirmation (fingerprint
/// dedup phase 2, design §5.5), parsed from the store's
/// merge-preview payload (the page entity's own fields ride
/// flattened alongside the dialog's extras).
#[derive(Clone)]
pub(super) struct MergeSideView {
    pub(super) page_id: String,
    pub(super) title: String,
    pub(super) desc: String,
    pub(super) created_ms: i64,
    pub(super) ref_count: i64,
    pub(super) containers: Vec<String>,
    pub(super) thumb_version_id: String,
    pub(super) thumb_pos: usize,
    pub(super) unit_name: String,
}

impl MergeSideView {
    pub(super) fn from_json(v: &Value) -> MergeSideView {
        MergeSideView {
            page_id: s(v, "id"),
            title: s(v, "title"),
            desc: s(v, "desc"),
            created_ms: i(v, "created_ms"),
            ref_count: i(v, "ref_count"),
            containers: v
                .get("containers")
                .and_then(|c| c.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            thumb_version_id: s(v, "thumb_version_id"),
            thumb_pos: i(v, "thumb_pos").max(0) as usize,
            unit_name: s(v, "unit_name"),
        }
    }
}

/// The page-merge confirmation dialog's state: the two
/// sides, the currently chosen winner (a page id — the
/// preview's recommendation at open, flippable in the
/// dialog), and the live-pin guard's verdict when the
/// merge is blocked.
#[derive(Clone)]
pub(super) struct PageMergeDialog {
    pub(super) a: MergeSideView,
    pub(super) b: MergeSideView,
    pub(super) winner: String,
    pub(super) pinned_by: Option<String>,
}

/// One page of a suspected near-duplicate pair (phase 3,
/// design §6), parsed from the store's suspected-pairs
/// payload.
#[derive(Clone)]
pub(super) struct PairPageView {
    pub(super) page_id: String,
    pub(super) title: String,
    pub(super) thumb_version_id: String,
    pub(super) thumb_pos: usize,
    pub(super) unit_id: Option<String>,
}

impl PairPageView {
    pub(super) fn from_json(v: Option<&Value>) -> PairPageView {
        let v = v.cloned().unwrap_or(Value::Null);
        PairPageView {
            page_id: s(&v, "page_id"),
            title: s(&v, "title"),
            thumb_version_id: s(&v, "thumb_version_id"),
            thumb_pos: i(&v, "thumb_pos").max(0) as usize,
            unit_id: v
                .get("unit_id")
                .and_then(|u| u.as_str())
                .filter(|u| !u.is_empty())
                .map(str::to_string),
        }
    }
}

/// How many consecutive failures of the SAME page's split step
/// the worker tolerates before calling the failure terminal:
/// the first failures may be transient (a briefly locked file,
/// a store hiccup) and keep the old back-off-and-retry posture;
/// the third in a row is treated as deterministic.
pub(super) const LAZY_PAGE_MAX_ATTEMPTS: u32 = 3;

/// The resolved output of the shared index-PPT backend
/// (`import_deck_pinned_entries`, indexseam A-line): the
/// deck's pages have landed in the page library through the
/// import channel, and each one resolved to the index entry
/// that pins the version the import resolved it to. The two
/// callers are the index-detail seam insertion (B-line) and
/// the #20-wall paste-creates-an-index flow (C-line); both
/// consume this shape verbatim and never re-derive entries.
pub(super) struct ImportDeckEntries {
    /// Entry JSON objects in deck page order — the exact
    /// shape `commit_entries` and POST /v1/indexes consume:
    /// `{unit_id, rendition_id, policy: {locked: {version_id}},
    /// locked_semver, excerpt_slots: null}`.
    pub entries: Vec<Value>,
    /// Pages in the source deck; `entries` holds one entry
    /// per page, in deck order.
    pub page_count: usize,
    /// The deck's file stem (the import channel's own
    /// derivation): the name source when a caller creates an
    /// index for the deck.
    pub stem: String,
    /// Whole-deck duplicate (fingerprint dedup phase 1): the
    /// pre-existing index whose resolved page sequence equals
    /// this deck's, as the staged open reported it —
    /// `{index_id, index_name, created_ms, page_count,
    /// branch, tag_name}`.
    pub duplicate: Option<Value>,
}

/// The per-page plan (the scoped pipeline's plan flag,
/// user rulings 2026-12-02/03; canonical form by line
/// P5-8): one block per page of the opened deck, named
/// after the page's own title — an empty title stays
/// empty and the commit names the block after the file
/// stem, as it does for any unnamed block. This is the
/// canonical shape of the legacy per-page landing (every
/// page its own one-page block, no section folding),
/// built from the open response so it rides the same
/// opened state the commit re-verifies.
fn module_import_per_page_plan(open_value: &Value) -> Option<Value> {
    let pages = open_value.get("opened")?.get("pages")?.as_array()?;
    let blocks: Vec<Value> = pages
        .iter()
        .enumerate()
        .map(|(i, page)| {
            json!({
                "name": s(page, "title"),
                "pages": [i],
                "form": Value::Null,
                "lang": Value::Null,
            })
        })
        .collect();
    Some(Value::Array(blocks))
}

/// Commit an opened canonical import from a worker thread
/// (line P5-3). With a plan it goes to the planned commit
/// routes -- one draft per block into the target module, or
/// one new module per block. Without one, an existing-module
/// import takes the standing one-shot route unchanged, while
/// a new-module import commits the opened default plan.
fn module_import_commit_call(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    target: &ModulePlanTarget,
    name: &str,
    bytes: &[u8],
    opened_value: &Value,
    plan_json: Option<Value>,
) -> Result<String, String> {
    match target {
        ModulePlanTarget::ExistingModule(module_id) => {
            let path = format!("/v1/modules/{module_id}/import-pptx");
            match plan_json {
                Some(plan) => {
                    let body = json!({
                        "filename": name,
                        "data_base64": b64e(bytes),
                        "opened": opened_value
                            .get("opened")
                            .cloned()
                            .unwrap_or(Value::Null),
                        "plan": plan,
                    });
                    let value =
                        work_call_thread(local, server, token, "POST", &path, Some(body))?;
                    let drafts = value
                        .get("versions")
                        .and_then(Value::as_array)
                        .map(|a| a.len())
                        .unwrap_or(0);
                    let pages =
                        value.get("page_count").and_then(Value::as_u64).unwrap_or(0);
                    Ok(format!(
                        "导入完成：已按计划创建 {drafts} 个草稿，共 {pages} 页"
                    ))
                }
                None => {
                    let body = json!({ "filename": name, "data_base64": b64e(bytes) });
                    let value =
                        work_call_thread(local, server, token, "POST", &path, Some(body))?;
                    let pages =
                        value.get("page_count").and_then(Value::as_u64).unwrap_or(0);
                    let version = value.get("version").cloned().unwrap_or(Value::Null);
                    let label = if version.get("kind").and_then(Value::as_str)
                        == Some("draft")
                    {
                        "新草稿"
                    } else {
                        "模块版本"
                    };
                    Ok(format!("导入完成：已创建{label}，包含 {pages} 页"))
                }
            }
        }
        ModulePlanTarget::NewModules {
            group_id,
            folder_id,
            index_folder_id,
        } => {
            let plan = plan_json.unwrap_or_else(|| {
                opened_value
                    .get("plan")
                    .cloned()
                    .unwrap_or(Value::Null)
            });
            let body = json!({
                "filename": name,
                "data_base64": b64e(bytes),
                "opened": opened_value
                    .get("opened")
                    .cloned()
                    .unwrap_or(Value::Null),
                "plan": plan,
                "group_id": group_id,
                "folder_id": folder_id,
                "index_folder_id": index_folder_id,
            });
            let value = work_call_thread(
                local,
                server,
                token,
                "POST",
                "/v1/module-imports/commit",
                Some(body),
            )?;
            let modules = value
                .get("modules")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let pages = value.get("page_count").and_then(Value::as_u64).unwrap_or(0);
            let mut message = if modules.len() == 1 {
                let module_name = modules[0]
                    .get("module")
                    .map(|m| s(m, "name"))
                    .unwrap_or_default();
                format!("导入完成：已新建模块「{module_name}」，包含 {pages} 页")
            } else {
                format!(
                    "导入完成：已按计划新建 {} 个模块，共 {pages} 页",
                    modules.len()
                )
            };
            // Auto-index completion (line P5-5, design §5.2):
            // the import's index is part of what the user
            // perceives of the import — named when it was
            // built, and a failure is said out loud here (the
            // imported content is safe either way; the failure
            // is kept as a retryable record).
            if let Some(warning) = value.get("index_warning").and_then(Value::as_str) {
                if !warning.is_empty() {
                    message.push_str(&format!("；{warning}"));
                }
            } else if let Some(index_name) =
                value.get("index_name").and_then(Value::as_str)
            {
                if !index_name.is_empty() {
                    message.push_str(&format!("，已自动创建索引「{index_name}」"));
                }
            }
            Ok(message)
        }
    }
}

/// Decks at or above this size take the lazy road in the
/// canonical import flow (line P5-4, design §4.3): the
/// one-shot commit splits the whole deck and lands it in a
/// single transaction — the right shape for ordinary decks —
/// while a deck of this size would sit in that one
/// transaction for a long stretch with nothing on the wall.
/// The lazy road puts the placeholder modules/drafts on the
/// wall at once and lands the pages behind them one
/// transaction at a time, resumable across restarts.
const LAZY_MIN_SLIDES: usize = 50;

fn module_import_uses_lazy(page_count: usize) -> bool {
    page_count >= LAZY_MIN_SLIDES
}

/// Drive an opened canonical import down the lazy road from
/// a worker thread (line P5-4): open-lazy creates the
/// placeholders and the durable pending record, then split
/// steps land the pages in deck order until the completing
/// step reports done (its auto-index outcome rides along,
/// worded exactly like the one-shot commit's). The duplicate
/// question was already decided by the caller's flow — the
/// open's prompt runs before this call — so the lazy open
/// acknowledges it and never holds. A terminally failed
/// import surfaces as the step's error; its record and
/// landed pages stay in the library for the user.
fn module_import_lazy_call(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    target: &ModulePlanTarget,
    name: &str,
    bytes: &[u8],
    opened_value: &Value,
    plan_json: Option<Value>,
) -> Result<String, String> {
    let plan = plan_json.unwrap_or_else(|| {
        opened_value
            .get("plan")
            .cloned()
            .unwrap_or(Value::Null)
    });
    let mut body = json!({
        "filename": name,
        "data_base64": b64e(bytes),
        "opened": opened_value
            .get("opened")
            .cloned()
            .unwrap_or(Value::Null),
        "plan": plan,
        "acknowledge_duplicate": true,
    });
    match target {
        ModulePlanTarget::ExistingModule(module_id) => {
            body["target_module_id"] = json!(module_id);
        }
        ModulePlanTarget::NewModules {
            group_id,
            folder_id,
            index_folder_id,
        } => {
            body["group_id"] = json!(group_id);
            body["folder_id"] = json!(folder_id);
            body["index_folder_id"] = json!(index_folder_id);
        }
    }
    let state = work_call_thread(
        local,
        server,
        token,
        "POST",
        "/v1/module-imports/open-lazy",
        Some(body),
    )?;
    if s(&state, "state") == "failed" {
        return Err(s(&state, "error"));
    }
    let pending_id = s(&state, "pending_id");
    if pending_id.is_empty() {
        return Err("懒拆打开未返回待拆分记录".to_string());
    }
    let slide_count = state
        .get("slide_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    // One split step per page, plus slack for re-driven
    // completion jumps; the loop's real exits are the
    // outcome's done/failed flags.
    let split_path = format!("/v1/module-imports/{pending_id}/split");
    let mut last = Value::Null;
    for _ in 0..(slide_count + 16) {
        let outcome = work_call_thread(
            local,
            server,
            token,
            "POST",
            &split_path,
            Some(json!({})),
        )?;
        last = outcome;
        if last.get("failed").and_then(Value::as_bool).unwrap_or(false) {
            let error = s(&last, "error");
            return Err(if error.is_empty() {
                "懒拆导入失败".to_string()
            } else {
                error
            });
        }
        if last.get("done").and_then(Value::as_bool).unwrap_or(false) {
            break;
        }
    }
    if !last.get("done").and_then(Value::as_bool).unwrap_or(false) {
        return Err("懒拆导入未在预期步数内完成".to_string());
    }
    let landed = last
        .get("split_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut message = format!("导入完成：已新建导入并落地 {landed} 页");
    if let ModulePlanTarget::ExistingModule(_) = target {
        message = format!("导入完成：已在模块中新建草稿并落地 {landed} 页");
    }
    let failed_pages = last
        .get("failed_pages")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    if failed_pages > 0 {
        message.push_str(&format!("（{failed_pages} 页拆分失败，已跳过）"));
    }
    if let Some(warning) = last.get("index_warning").and_then(Value::as_str) {
        if !warning.is_empty() {
            message.push_str(&format!("；{warning}"));
        }
    } else if let Some(index_name) = last.get("index_name").and_then(Value::as_str) {
        if !index_name.is_empty() {
            message.push_str(&format!("，已自动创建索引「{index_name}」"));
        }
    }
    Ok(message)
}

/// The canonical import funnel's in-memory entry (line
/// I-1b): the deck arrives as bytes — a LAN share payload,
/// fetched over the wire at save time — so there is no file
/// for the path-based flow (`start_module_import`) to read,
/// and no prompt ever pauses it: a LAN save has always
/// landed fully automatically, and it still does. The open
/// runs exactly like every other entry's; the whole-deck
/// duplicate verdict is advisory on this road (the one-shot
/// commit never re-checks it, and the lazy open acknowledges
/// it), and the deck commits on its opened default plan —
/// the canonical form of the automatic section grouping the
/// staged LAN save used to run. Large decks take the same
/// lazy road as any other entry. Returns the commit's
/// completion message.
pub(super) fn module_import_bytes_thread(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    target: &ModulePlanTarget,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let body = json!({ "filename": name, "data_base64": b64e(bytes) });
    let value = work_call_thread(
        local,
        server,
        token,
        "POST",
        "/v1/module-imports/open",
        Some(body),
    )?;
    let page_count = value
        .get("opened")
        .and_then(|o| o.get("pages"))
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    if module_import_uses_lazy(page_count) {
        module_import_lazy_call(local, server, token, target, name, bytes, &value, None)
    } else {
        module_import_commit_call(local, server, token, target, name, bytes, &value, None)
    }
}

impl App {
    /// The org sweep's tail side effect: a default import group
    /// from the first local group, when none was ever chosen.
    /// Depends on the (local) groups list, not on any org slice.
    pub(super) fn default_import_group(&mut self) {
        if self.content.import_group.is_empty() {
            if let Some(g) = self.groups.first() {
                self.content.import_group = g
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
    }

    // ---- canonical lazy import (line P5-4) ----

    /// Canonical lazy import resume (line P5-4): a deck that
    /// was still splitting when the client last closed picks
    /// up where it stopped — its pending record is durable in
    /// the local library, so this launch re-drives its split
    /// steps on a worker thread until the completing step.
    /// Records held by the duplicate gate or marked failed
    /// are NOT driven: they wait for the user's decision /
    /// dismissal on the pending surface. When at least one
    /// record completes, the drain refreshes the walls.
    pub(super) fn module_lazy_resume(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let (server, token, tx) = (
            self.server.clone(),
            self.token.clone(),
            self.import_tx.clone(),
        );
        let wake = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let local_opt = Some(local);
            let mut completed_any = false;
            if let Ok(v) = work_call_thread(
                &local_opt,
                &server,
                token.as_deref(),
                "GET",
                "/v1/module-imports/pending",
                None,
            ) {
                let states = v
                    .get("states")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for st in &states {
                    if s(st, "state") != "splitting" {
                        continue;
                    }
                    let pending_id = s(st, "pending_id");
                    if pending_id.is_empty() {
                        continue;
                    }
                    let slide_count = st
                        .get("slide_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    let split_path =
                        format!("/v1/module-imports/{pending_id}/split");
                    for _ in 0..(slide_count + 16) {
                        match work_call_thread(
                            &local_opt,
                            &server,
                            token.as_deref(),
                            "POST",
                            &split_path,
                            Some(json!({})),
                        ) {
                            Ok(outcome) => {
                                if outcome
                                    .get("failed")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                                {
                                    break;
                                }
                                if outcome
                                    .get("done")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                                {
                                    completed_any = true;
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            if completed_any {
                let _ = tx.send(ImportEvent::ModuleLazyResumed);
            }
            if let Some(ctx) = &wake {
                ctx.request_repaint();
            }
        });
    }

    /// Import a dropped PPTX directly into the canonical module model.
    /// The local route creates exactly one new draft per file and appends
    /// its pages as shared page entities; this path never creates legacy
    /// units, renditions or versions. A deck whose sections split it
    /// into several blocks pauses on the plan prompt first (line
    /// P5-3): each block becomes its own draft of this module.
    pub(super) fn import_module_ppt_path(
        &mut self,
        path: std::path::PathBuf,
        module_id: String,
    ) {
        if !self.need_identity_local("导入模块版本") {
            return;
        }
        self.start_module_import(
            path,
            ModulePlanTarget::ExistingModule(module_id),
            "正在为模块创建草稿并导入",
            None,
            false,
            false,
        );
    }

    /// Import a dropped PPTX as new canonical modules -- the
    /// module wall's road since line P5-3: the deck is opened
    /// first and its plan decides the modules, one block per
    /// module, so a sectioned deck becomes several modules
    /// after the plan prompt while a sectionless deck becomes
    /// the single module named after the file, exactly as the
    /// eager-create road did before.
    pub(super) fn import_module_ppt_new_path(
        &mut self,
        path: std::path::PathBuf,
        group_id: String,
        folder_id: String,
    ) {
        self.start_module_import(
            path,
            ModulePlanTarget::NewModules {
                group_id,
                folder_id,
                index_folder_id: String::new(),
            },
            "正在新建模块并导入",
            None,
            false,
            false,
        );
    }

    /// Shared start of every canonical module import: read
    /// the deck, open it on a worker thread (the open writes
    /// nothing), then either pause on the plan prompt when
    /// the plan has several blocks or commit the default
    /// plan at once -- a one-block deck keeps the exact
    /// behaviour it had before plans existed.
    ///
    /// `lang` is the caller's explicit language （导入为
    /// {语言}), riding the open; `per_page` is the scoped
    /// pipeline's plan flag — the import commits a per-page
    /// plan built from the open and never pauses on the
    /// plan prompt. `server_ok` lifts the local-library
    /// requirement: the module faces' own entries keep it
    /// (their gestures exist only over a local library),
    /// while the scoped pipeline's entries run in a server
    /// session too — the same calls then ride HTTP to the
    /// server's canonical import routes (line P5-8).
    #[allow(clippy::too_many_arguments)]
    fn start_module_import(
        &mut self,
        path: std::path::PathBuf,
        target: ModulePlanTarget,
        busy_label: &str,
        lang: Option<String>,
        per_page: bool,
        server_ok: bool,
    ) {
        if self.importing.is_some() {
            self.msg = "正在导入，请稍候".to_string();
            return;
        }
        if self.local.is_none() && !server_ok {
            self.msg = "新模块版本导入目前需要本地工作区".to_string();
            return;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "导入.pptx".to_string());
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.msg = format!("读取 PPT 失败：{error}");
                return;
            }
        };
        let (local, server, token, tx) = (
            self.local.clone(),
            self.server.clone(),
            self.token.clone(),
            self.import_tx.clone(),
        );
        let gen = self.import_gen;
        let wake = self.egui_ctx.clone();
        self.importing = Some(name.clone());
        self.msg = format!("{busy_label}「{name}」…");
        std::thread::spawn(move || {
            let mut body = json!({ "filename": name, "data_base64": b64e(&bytes) });
            if let Some(l) = &lang {
                body["language"] = json!(l);
            }
            let result = match work_call_thread(
                &local,
                &server,
                token.as_deref(),
                "POST",
                "/v1/module-imports/open",
                Some(body),
            ) {
                Ok(value) => {
                    // Whole-deck duplicate (line P5-2, design
                    // V2 §3): the open's verdict pre-empts the
                    // plan flow — the duplicate prompt decides
                    // first, and "import anyway" resumes right
                    // here (plan prompt or direct commit).
                    let duplicate = value
                        .get("duplicate")
                        .cloned()
                        .unwrap_or(Value::Null);
                    if duplicate.is_object() {
                        let dup = ModuleImportDup {
                            filename: name,
                            path,
                            target,
                            open_value: value,
                            bytes,
                            per_page,
                            index_id: s(&duplicate, "index_id"),
                            index_name: s(&duplicate, "index_name"),
                            index_created_ms: i(&duplicate, "created_ms"),
                            page_count: i(&duplicate, "page_count"),
                            published: duplicate
                                .get("published")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        };
                        let _ = tx.send(ImportEvent::ModuleDuplicate(
                            gen,
                            Box::new(dup),
                        ));
                        None
                    } else if !per_page
                        && value
                            .get("plan")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0)
                            > 1
                    {
                        match ModuleImportPlanPrompt::from_open(
                            path,
                            name.clone(),
                            target,
                            &value,
                        ) {
                            Some(prompt) => {
                                let _ = tx.send(ImportEvent::ModulePlan(
                                    gen,
                                    Box::new(prompt),
                                ));
                                None
                            }
                            None => Some(Err("导入计划无效".to_string())),
                        }
                    } else {
                        // Large decks take the lazy road
                        // (line P5-4): placeholders on the
                        // wall at once, pages landing behind
                        // them; ordinary decks commit one-shot.
                        // A per-page import commits the plan
                        // built from the open instead of the
                        // deck's default plan.
                        let plan_json = if per_page {
                            module_import_per_page_plan(&value)
                        } else {
                            None
                        };
                        let page_count = value
                            .get("opened")
                            .and_then(|o| o.get("pages"))
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0);
                        if module_import_uses_lazy(page_count) {
                            Some(module_import_lazy_call(
                                &local,
                                &server,
                                token.as_deref(),
                                &target,
                                &name,
                                &bytes,
                                &value,
                                plan_json,
                            ))
                        } else {
                            Some(module_import_commit_call(
                                &local,
                                &server,
                                token.as_deref(),
                                &target,
                                &name,
                                &bytes,
                                &value,
                                plan_json,
                            ))
                        }
                    }
                }
                Err(error) => Some(Err(error)),
            };
            if let Some(done) = result {
                let _ = tx.send(ImportEvent::Done(
                    gen,
                    done.map_err(|e| format!("导入失败：{e}")),
                ));
            }
            if let Some(ctx) = &wake {
                ctx.request_repaint();
            }
        });
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }

    /// The plan prompt's confirm: re-read the file and commit
    /// exactly the plan the window showed. `importing` stays
    /// set until the terminal Done event lands, as for any
    /// other import.
    fn confirm_module_import_plan(&mut self, prompt: ModuleImportPlanPrompt) {
        // The local library rides as an Option (line
        // P5-8): a plan confirmed in a server session —
        // the scoped pipeline's entries can raise this
        // prompt there — runs the same calls over HTTP
        // against the server's canonical import routes.
        let local = self.local.clone();
        let bytes = match std::fs::read(&prompt.path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.importing = None;
                self.msg = format!("读取 PPT 失败：{error}");
                return;
            }
        };
        let (server, token, tx) = (
            self.server.clone(),
            self.token.clone(),
            self.import_tx.clone(),
        );
        let gen = self.import_gen;
        let wake = self.egui_ctx.clone();
        let plan_json = prompt.plan_json();
        let page_count: usize = prompt.blocks.iter().map(|b| b.pages.len()).sum();
        let opened_value = json!({ "opened": prompt.opened });
        self.msg = format!("正在按计划导入「{}」…", prompt.filename);
        std::thread::spawn(move || {
            let done = if module_import_uses_lazy(page_count) {
                module_import_lazy_call(
                    &local,
                    &server,
                    token.as_deref(),
                    &prompt.target,
                    &prompt.filename,
                    &bytes,
                    &opened_value,
                    Some(plan_json),
                )
            } else {
                module_import_commit_call(
                    &local,
                    &server,
                    token.as_deref(),
                    &prompt.target,
                    &prompt.filename,
                    &bytes,
                    &opened_value,
                    Some(plan_json),
                )
            };
            let _ = tx.send(ImportEvent::Done(
                gen,
                done.map_err(|e| format!("导入失败：{e}")),
            ));
            if let Some(ctx) = &wake {
                ctx.request_repaint();
            }
        });
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }

    /// 导入 PPT (content page action, also its toolbar slot): import
    /// a whole deck into the current folder/group. The import call
    /// itself runs on a worker thread; the
    /// completion event lands in the drain in `ui`, which shows
    /// the message and refreshes.
    ///
    /// The target folder is the sidebar selection read with the
    /// 未分类 caliber (user ruling 2026-12-02): a real folder is
    /// the explicit target; 全部 (None) and the sidebar's 未分类
    /// row (the Some("") sentinel) both specify no folder, and
    /// an import with no folder specified lands in 未分类
    /// (folder_id None). The sentinel is normalized at the
    /// funnel (act_import_ppt_into_lang), so it never reaches
    /// the pipeline as a pseudo folder id.
    pub(super) fn act_import_ppt(&mut self) {
        let folder_id = self.content.folder_filter.clone();
        self.act_import_ppt_into(folder_id);
    }

    /// 导入 PPT into an explicit target folder: the folder id is
    /// captured by value here and rides into the import
    /// target, so the deck's modules land in THIS folder even
    /// if the sidebar selection moves while the asynchronous
    /// import runs (the empty-folder placeholder's import
    /// button passes its own folder; the toolbar / home
    /// entries pass the current selection via act_import_ppt).
    /// The pipeline below threads folder_id end to end — it
    /// is the new-modules target's folder, so every module
    /// the import creates files there.
    pub(super) fn act_import_ppt_into(&mut self, folder_id: Option<String>) {
        self.act_import_ppt_into_lang(folder_id, None);
    }

    /// 导入 PPT from the index wall into an explicit INDEX
    /// folder (the #20 empty-folder placeholder's import
    /// button): the same picker and the same pipeline, with
    /// the drop-on-#20 landing threaded by
    /// import_ppt_path_scoped (user ruling 2026-12-02) —
    /// the deck's blocks land folder-less (未分类) and its
    /// auto-built index files into THIS index folder. The
    /// guards are the standing picker's own (identity, the
    /// one-at-a-time latch); no second import road opens —
    /// the scoped call below is the very call a drop on
    /// this folder in #20 runs.
    pub(super) fn act_import_ppt_for_index(&mut self, index_folder_id: String) {
        if !self.need_identity_local("导入 PPT") {
            return;
        }
        if self.importing.is_some() {
            self.msg = "正在导入，请稍候…".into();
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PowerPoint", &["pptx"])
            .pick_file()
        {
            self.import_ppt_path_scoped(path, None, Some(index_folder_id), None, false);
        }
    }

    /// 导入为{语言} (user ruling 2026-12-01): the import
    /// button's right-click form — the identical picker and
    /// pipeline as the single-click import, with the deck's
    /// language chosen up front instead of defaulting to
    /// Chinese. Every block the import creates lands on a
    /// rendition of that language (core threads it through
    /// the open / fold stages as the deck default; a block
    /// plan naming its own language still wins for its pages).
    pub(super) fn act_import_ppt_as(&mut self, lang: &str) {
        let folder_id = self.content.folder_filter.clone();
        self.act_import_ppt_into_lang(folder_id, Some(lang.to_string()));
    }

    pub(super) fn act_import_ppt_into_lang(
        &mut self,
        folder_id: Option<String>,
        lang: Option<String>,
    ) {
        // 未分类 caliber (user ruling 2026-12-02): the sidebar's
        // 未分类 row is a sentinel (Some("")), never a folder
        // id — it and 全部 (None) both mean "no folder
        // specified", and an import with no folder specified
        // lands in 未分类 (folder_id None). Normalize here, at
        // the funnel every picker import rides (toolbar button,
        // its 导入为{语言} form, the home card, the empty-folder
        // placeholder), so the sentinel can never reach the
        // pipeline as a pseudo folder id — the same rule the
        // index side keeps at its capture sites
        // (act_new_index, paste_into_index_overview:
        // `.filter(|f| !f.is_empty())`). Explicit real folder
        // ids pass through unchanged.
        let folder_id = folder_id.filter(|f| !f.is_empty());
        if !self.need_identity_local("导入 PPT") {
            return;
        }
        if self.importing.is_some() {
            self.msg = "正在导入，请稍候…".into();
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PowerPoint", &["pptx"])
            .pick_file()
        {
            self.import_ppt_path(path, folder_id, lang);
        }
    }

    /// Import one PPTX from a known path: the body the
    /// Ctrl+V whole-file channel (paste plan §4): the files a
    /// CF_HDROP copy put on the clipboard, validated one by
    /// one — a moved/deleted or non-.pptx path is named and
    /// skipped, never a batch rollback — and fed into the
    /// standing import pipeline unchanged (no second import
    /// road): the first starts at once when no import is
    /// running, the rest queue on `paste_import_queue` and
    /// drain one at a time (the pipeline's one-at-a-time
    /// latch is `importing` itself).
    ///
    /// `per_page` is the caller's plan, decided by ENTRY
    /// POINT alone (paste plan, user ruling 2026-12-02): the
    /// page wall's file paste passes true — every page lands
    /// as its own one-page block, no section folding, no
    /// same-folder wrapper adoption, matching the byte
    /// channel's per-page form — while the index overview's
    /// file fall-through passes false and keeps the standing
    /// import behavior. The queue carries the flag per file
    /// so a drained deck runs the plan its own gesture chose.
    pub(super) fn paste_import_files(
        &mut self,
        files: Vec<std::path::PathBuf>,
        folder_id: Option<String>,
        per_page: bool,
    ) {
        if !self.need_identity_local("粘贴导入") {
            return;
        }
        let mut bad: Vec<String> = Vec::new();
        let mut good: Vec<std::path::PathBuf> = Vec::new();
        for f in files {
            let ok = f
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
                && f.is_file();
            if ok {
                good.push(f);
            } else {
                bad.push(
                    f.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                );
            }
        }
        if good.is_empty() {
            if !bad.is_empty() {
                self.msg =
                    format!("{} 不是可导入的 PPT 文件，已跳过", bad.join("、"));
            }
            return;
        }
        let mut it = good.into_iter();
        if self.importing.is_none() {
            if let Some(first) = it.next() {
                self.import_ppt_path_scoped(first, folder_id.clone(), None, None, per_page);
            }
        }
        for rest in it {
            self.paste_import_queue.push((rest, folder_id.clone(), per_page));
        }
        if !bad.is_empty() {
            self.say(format!(
                "{} 不是可导入的 PPT 文件，已跳过",
                bad.join("、")
            ));
        }
    }

    /// Drain one queued paste-import when the pipeline is
    /// idle (called every frame from the app update, next to
    /// the import event drain).
    pub(super) fn paste_import_drain(&mut self) {
        if self.importing.is_some() || self.paste_import_queue.is_empty() {
            return;
        }
        let (path, folder_id, per_page) = self.paste_import_queue.remove(0);
        self.import_ppt_path_scoped(path, folder_id, None, None, per_page);
    }

    /// Shared backend of the two index PPT-insertion flows
    /// (indexseam A-line; B = insert a whole PPT into the open
    /// index at a seam, C = paste on the #20 wall creating a
    /// new index): run a whole deck — a .pptx file's bytes, or
    /// a bridge capture's copied pages, which arrive as the
    /// same kind of bytes — through the PPT import channel
    /// and resolve every page to a pinned index entry.
    ///
    /// Line P5-8 registration (design §8.2, entry 8): both
    /// flows live on the LEGACY index face, and this backend
    /// stays theirs — it is NOT switched. The canonical
    /// index face has no whole-PPT insertion gesture to
    /// switch to: its insertion model is the module/version
    /// pick panel and the entry/version clipboard (lines
    /// L4 / PICK1), and a deck reaches a canonical index by
    /// being imported (the import's auto-index, or the
    /// #20-side entries of §8.2) and having its modules
    /// inserted from there. Building a new PPT-at-seam
    /// gesture on the canonical face would be a new
    /// feature, not an entry switch; this backend is
    /// phase-6 deletion surface together with the legacy
    /// face it serves.
    ///
    /// What the import does (the channel's standing rules,
    /// nothing re-invented here): stage 1 (`import_open` via
    /// POST /v1/import/open) splits and verifies the deck,
    /// registers every page as a content-addressed page
    /// entity (a page the library already holds is reused,
    /// never stored twice), and wraps each page in its own
    /// one-page unit in deck order. The wrappers land
    /// folder-less — 未分类 — because neither caller has a
    /// folder context (the caliber paste_into_index_overview
    /// set for its blocks); the group is the standing import
    /// group. A page the library already holds resolves to
    /// its standing home — the published version, in the
    /// block the page already lives in, that contains it
    /// (the historical-version case: the entry pins the
    /// version that holds the page, never that block's
    /// latest, and never the fresh wrapper this import
    /// landed — see `PageHome`). Grouping (stage 2)
    /// deliberately does NOT run:
    /// the callers' entries are per page by the user's
    /// caliber, and a sectionless import's standing result
    /// is exactly these wrappers.
    ///
    /// Entry shape: one per page, in deck order, policy
    /// `{"locked": {"version_id": …}}` with `locked_semver`
    /// set — switch_entry_version's pin write, so a later
    /// edit of the page can never drift what the entry plays.
    ///
    /// Failure caliber: the staged open is atomic — a deck
    /// that fails its split/verify gate imports nothing and
    /// the error returns verbatim; there is no per-page
    /// partial success on this path (the lazy channel is the
    /// per-page one, and it is asynchronous by design, so it
    /// cannot serve a paste landing). A page that somehow
    /// resolves without ids fails the whole call the same
    /// way, before any entry is handed out. The caller
    /// surfaces the error; nothing is committed anywhere.
    ///
    /// Undo caliber: this backend records NO undo entry and
    /// writes NO index commit — the library landing is an
    /// import, and imports are not undoable anywhere in the
    /// app. What the caller does with the entries carries
    /// the undo: B splices them through commit_entries (the
    /// index's own commit graph is the history — the caliber
    /// clip_paste_into_index already runs on), C creates the
    /// index and pushes UndoAction::CreatedIndex (the
    /// paste_into_index_overview caliber).
    ///
    /// No-local refusal (architecture guard, user ruling
    /// 2026-12-02): index content must never touch the
    /// server — only an index formally published to the
    /// showroom may be pushed up to apply for public
    /// release. With no local library open there is nowhere
    /// local for the pages to land, so this backend refuses
    /// outright and issues no request at all. (It used to
    /// fall back to the server's one-shot /v1/import; that
    /// landed the pages, the blocks AND the import channel's
    /// own follow-latest index on the server — exactly the
    /// contact the guard exists to prevent.) The call_work
    /// throat guard would refuse the same write one layer
    /// down; the refusal lives here too so the paste entry
    /// reports the specific reason instead of the generic
    /// one.
    ///
    /// The caller owns the identity gate (paste_dispatch's
    /// need_identity_local, or the open detail's state) and
    /// every index-side mark/flush; this function marks
    /// Change::Units for the pages it landed.
    pub(super) fn import_deck_pinned_entries(
        &mut self,
        filename: &str,
        bytes: &[u8],
    ) -> Result<ImportDeckEntries, String> {
        self.default_import_group();
        let group_id = self.content.import_group.clone();
        if self.local.is_some() {
            let opened = self.call_work(
                "POST",
                "/v1/import/open",
                Some(json!({
                    "filename": filename,
                    "data_base64": b64e(bytes),
                    "folder_id": Value::Null,
                    "group_id": group_id,
                })),
            )?;
            let pages = opened
                .get("pages")
                .and_then(|p| p.as_array())
                .cloned()
                .unwrap_or_default();
            if pages.is_empty() {
                return Err("导入失败：没有可导入的页面".to_string());
            }
            let mut entries = Vec::with_capacity(pages.len());
            for (i, page) in pages.iter().enumerate() {
                // A stock page's entry pins its standing
                // home — the version in the block the page
                // already lives in, resolved by the open
                // (user ruling 2026-12-03) — not the wrapper
                // this import landed for it: the wrapper is
                // a duplicate block on the wall, and the day
                // it is deleted or merged away the entry
                // must still resolve. Pages with no home
                // (fresh, or no published containing version)
                // pin their wrapper as before.
                let home = page.get("home").filter(|h| h.is_object());
                let pick = |key: &str| -> String {
                    home.and_then(|h| {
                        let v = s(h, key);
                        if v.is_empty() {
                            None
                        } else {
                            Some(v)
                        }
                    })
                    .unwrap_or_else(|| s(page, key))
                };
                let unit_id = pick("unit_id");
                let rendition_id = pick("rendition_id");
                let version_id = pick("version_id");
                if unit_id.is_empty() || rendition_id.is_empty() || version_id.is_empty() {
                    return Err(format!("导入失败：第 {} 页未解析到版本", i + 1));
                }
                entries.push(json!({
                    "unit_id": unit_id,
                    "rendition_id": rendition_id,
                    "policy": { "locked": { "version_id": version_id } },
                    "locked_semver": pick("semver"),
                    "excerpt_slots": Value::Null,
                }));
            }
            self.mark(Change::Units);
            return Ok(ImportDeckEntries {
                page_count: entries.len(),
                stem: s(&opened, "stem"),
                duplicate: opened.get("duplicate").cloned().filter(|d| !d.is_null()),
                entries,
            });
        }
        // No local library open: refuse without issuing any
        // request (architecture guard — see the doc above).
        Err(tr("本地库未打开，无法保存到索引（请重启启幕或检查本地库状态）").to_string())
    }

    /// file picker's selection lands in, shared with the
    /// showroom sidebar's merged 粘贴链接 / 分享码 dialog
    /// (user ruling 2026-11-30) — the link channel's
    /// artifact IS this file (generate_share_link writes
    /// the PPTX and hands over its file:// path), so
    /// fetching a pasted link is importing the file it
    /// points at. The identity / already-importing gates
    /// stay with the callers; this body is the pipeline
    /// itself, unchanged.
    ///
    /// The plan this funnel runs is per-page (user ruling
    /// 2026-12-03, reversing batch41's import-button
    /// exception): every page lands as its own one-page
    /// block, no section folding — the same caliber the
    /// page wall's file paste and the page-side drop run.
    /// Since line P5-8 the landing is canonical: one new
    /// module per page, and the auto-built index covers
    /// the deck with one follow-latest entry per module
    /// (design §5.2's shape, replacing the legacy
    /// locked-entry-per-page index this funnel used to
    /// build). An explicit `lang` （导入为{语言}) rides as
    /// before, as every page's import language, ahead of
    /// auto-detection.
    pub(super) fn import_ppt_path(
        &mut self,
        path: std::path::PathBuf,
        folder_id: Option<String>,
        lang: Option<String>,
    ) {
        self.import_ppt_path_scoped(path, folder_id, None, lang, true);
    }

    /// import_ppt_path with an index-side landing (drag-and-
    /// drop import, user ruling 2026-12-02): `index_folder_id`
    /// names the index-tree folder the deck's auto-built index
    /// files into — the drop-on-#20 case, where the content
    /// blocks land folder-less （未分类） and the index follows
    /// the dropped folder structure. None keeps the standing
    /// landing （未分类） every existing caller runs on.
    ///
    /// `per_page` is the same drop line's plan flag, decided
    /// by the drop's ENTRY surface: a drop on the page wall
    /// (#30) passes true (every page its own block, no
    /// section folding — the paste plan, user ruling
    /// 2026-12-02), a drop on the index wall (#20) passes
    /// false.
    ///
    /// Since line P5-8 this funnel runs the canonical import
    /// flow (design §8.2, batches two and three): the deck is
    /// opened through the canonical open — whole-deck
    /// duplicate prompt first, plan prompt for a multi-block
    /// deck — and lands as new modules in the import group,
    /// its auto-index filed into `index_folder_id`. The
    /// local form is the canonical size split (one-shot
    /// commit, lazy road at the standing threshold, line
    /// P5-4); a server session runs the same flow over HTTP
    /// against the server's canonical import routes. The
    /// legacy lazy/staged pipelines lost this funnel's
    /// entries here; their remaining callers are the legacy
    /// faces, and phase 6 removes the chain wholesale.
    pub(super) fn import_ppt_path_scoped(
        &mut self,
        path: std::path::PathBuf,
        folder_id: Option<String>,
        index_folder_id: Option<String>,
        lang: Option<String>,
        per_page: bool,
    ) {
        self.default_import_group();
        let target = ModulePlanTarget::NewModules {
            group_id: self.content.import_group.clone(),
            folder_id: folder_id.unwrap_or_default(),
            index_folder_id: index_folder_id.unwrap_or_default(),
        };
        self.start_module_import(path, target, "正在导入", lang, per_page, true);
    }

    /// Import-plan confirmation (line P5-3, design §3.3):
    /// a canonical module import opened a deck whose sections
    /// split it into several blocks. Nothing has been written
    /// yet; the window lists the plan -- one row per block
    /// with its page range, languages and already-known
    /// pages -- and the user may rename a block, merge it
    /// with the next one, or drop it before confirming.
    /// Confirming commits exactly the plan shown; cancelling
    /// (or the ✕) just drops the prompt, since the open left
    /// nothing behind to roll back. Single-block decks never
    /// reach this window: they commit at once, as before.
    pub(super) fn module_import_plan_window(&mut self, ui: &mut egui::Ui) {
        if self.module_import_plan_prompt.is_none() {
            return;
        }
        let mut prompt = self.module_import_plan_prompt.take().unwrap();
        let mut open = true;
        let mut act: Option<&'static str> = None;
        let mut remove_at: Option<usize> = None;
        let mut merge_at: Option<usize> = None;
        egui::Window::new("确认导入计划")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(660.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(620.0);
                        ui.label(
                            egui::RichText::new("确认导入计划")
                                .strong()
                                .size(19.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Min),
                        |ui| {
                            if dlg_close_x(ui) {
                                act = Some("cancel");
                            }
                        },
                    );
                });
                ui.add_space(8.0);
                let target_note = match &prompt.target {
                    ModulePlanTarget::ExistingModule(_) => {
                        "每一块将成为该模块的一个新草稿"
                    }
                    ModulePlanTarget::NewModules { .. } => {
                        "每一块将新建一个模块"
                    }
                };
                ui.label(
                    egui::RichText::new(format!(
                        "《{}》按章节分为 {} 块，{}。可改块名、把相邻两块合并、或删去不要的块；删去的块不会导入。",
                        prompt.filename,
                        prompt.blocks.len(),
                        target_note,
                    ))
                    .size(13.5)
                    .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(10.0);
                let total = prompt.blocks.len();
                for (i, block) in prompt.blocks.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut block.name)
                                .desired_width(170.0),
                        );
                        let langs = if block.languages.is_empty() {
                            "—".to_string()
                        } else {
                            block.languages.join("、")
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "第 {}–{} 页 · 共 {} 页 · 语言 {} · 已在库中 {} 页",
                                block.first_page + 1,
                                block.last_page + 1,
                                block.pages.len(),
                                langs,
                                block.known,
                            ))
                            .size(13.0)
                            .color(palette_color(TEXT_MAIN)),
                        );
                        if total > 1 && ui.small_button("删除此块").clicked() {
                            remove_at = Some(i);
                        }
                        if i + 1 < total && ui.small_button("与下一块合并").clicked() {
                            merge_at = Some(i);
                        }
                    });
                    ui.add_space(6.0);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if btn_primary(ui, "确认导入").clicked() {
                                act = Some("confirm");
                            }
                            if btn_weak(ui, "取消").clicked() {
                                act = Some("cancel");
                            }
                        },
                    );
                });
            });
        if !open {
            act = Some("cancel");
        }
        if let Some(i) = remove_at {
            if prompt.blocks.len() > 1 {
                prompt.blocks.remove(i);
            }
        }
        if let Some(i) = merge_at {
            if i + 1 < prompt.blocks.len() {
                let next = prompt.blocks.remove(i + 1);
                let target = &mut prompt.blocks[i];
                if target.name.trim().is_empty() {
                    target.name = next.name;
                }
                if target.lang.is_none() {
                    target.lang = next.lang;
                }
                target.last_page = next.last_page;
                target.known += next.known;
                for lang in next.languages {
                    if !target.languages.contains(&lang) {
                        target.languages.push(lang);
                    }
                }
                target.pages.extend(next.pages);
            }
        }
        match act {
            Some("confirm") => self.confirm_module_import_plan(prompt),
            Some(_) => {
                self.importing = None;
                self.msg = "已取消导入（尚未写入任何内容）".into();
            }
            None => {
                self.module_import_plan_prompt = Some(prompt);
            }
        }
    }

    /// The canonical import's whole-deck duplicate prompt
    /// (line P5-2, design V2 §3.3): the same three choices
    /// as the lazy pipeline's prompt — open the existing
    /// index (abandon this import), import anyway, or
    /// cancel (abandon). The open wrote nothing, so
    /// abandoning costs nothing; importing anyway resumes
    /// the flow the open was feeding — the plan prompt for
    /// a multi-block deck, the direct commit otherwise —
    /// and no layer re-checks the verdict on the way.
    pub(super) fn module_import_dup_window(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.module_dup_prompt else { return };
        let (filename, index_id, index_name, created, pages, published) = (
            d.filename.clone(),
            d.index_id.clone(),
            d.index_name.clone(),
            d.index_created_ms,
            d.page_count,
            d.published,
        );
        let mut act: Option<&'static str> = None;
        egui::Window::new("这份 PPT 已经导入过了")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.set_width(430.0);
                ui.label(format!(
                    "「{filename}」的整份页面顺序与已有索引「{index_name}」（{}，共 {pages} 页）完全一致{}。",
                    fmt_time(created),
                    if published { "，命中的是它的发布钉板" } else { "" }
                ));
                ui.label("重复导入不会新增任何页面（页面已全部在库中），只会多出一份内容相同的导入结果。");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("打开已有索引").clicked() { act = Some("open"); }
                    if ui.button("仍要导入一份新的").clicked() { act = Some("proceed"); }
                    if ui.button("取消").clicked() { act = Some("cancel"); }
                });
            });
        match act {
            Some("open") => {
                self.module_dup_prompt = None;
                self.importing = None;
                // Land on the canonical index face with the
                // matched index selected (SelectIndex's reset
                // set, applied inline: this is a jump, not a
                // pick from the wall).
                self.page = Page::Index;
                self.index.canonical_workspace = true;
                self.index.canonical_selected_id = Some(index_id.clone());
                self.index.canonical_history = None;
                self.index.canonical_pins_open = false;
                self.index.canonical_pick_open = false;
                self.index.canonical_replace_for = None;
                self.index.canonical_version_for = None;
                self.page_ref.target.leave_workspace();
                self.msg = format!("已打开已有索引「{index_name}」，本次导入已放弃");
            }
            Some("proceed") => {
                let Some(d) = self.module_dup_prompt.take() else { return };
                let blocks = d
                    .open_value
                    .get("plan")
                    .and_then(Value::as_array)
                    .map(|a| a.len())
                    .unwrap_or(0);
                if !d.per_page && blocks > 1 {
                    // Resume into the plan prompt (line P5-3):
                    // it re-reads the file at confirm time and
                    // `importing` stays set throughout.
                    match ModuleImportPlanPrompt::from_open(
                        d.path.clone(),
                        d.filename.clone(),
                        d.target.clone(),
                        &d.open_value,
                    ) {
                        Some(prompt) => {
                            self.module_import_plan_prompt = Some(prompt);
                            self.msg = format!(
                                "「{}」包含多个章节，请确认导入计划",
                                d.filename
                            );
                        }
                        None => {
                            self.importing = None;
                            self.msg = "导入计划无效，导入已取消".into();
                        }
                    }
                    return;
                }
                // The local library rides as an Option
                // (line P5-8): the scoped pipeline's entries
                // reach this prompt in a server session too,
                // where the resume runs over HTTP.
                let local = self.local.clone();
                let (server, token, tx) = (
                    self.server.clone(),
                    self.token.clone(),
                    self.import_tx.clone(),
                );
                let gen = self.import_gen;
                let wake = self.egui_ctx.clone();
                self.msg = format!("正在导入「{}」…", d.filename);
                std::thread::spawn(move || {
                    // The duplicate decision is made (this is
                    // the import-anyway resume), so the lazy
                    // road — taken for large decks as in the
                    // direct flow — acknowledges it.
                    let plan_json = if d.per_page {
                        module_import_per_page_plan(&d.open_value)
                    } else {
                        None
                    };
                    let page_count = d
                        .open_value
                        .get("opened")
                        .and_then(|o| o.get("pages"))
                        .and_then(Value::as_array)
                        .map(|a| a.len())
                        .unwrap_or(0);
                    let done = if module_import_uses_lazy(page_count) {
                        module_import_lazy_call(
                            &local,
                            &server,
                            token.as_deref(),
                            &d.target,
                            &d.filename,
                            &d.bytes,
                            &d.open_value,
                            plan_json,
                        )
                    } else {
                        module_import_commit_call(
                            &local,
                            &server,
                            token.as_deref(),
                            &d.target,
                            &d.filename,
                            &d.bytes,
                            &d.open_value,
                            plan_json,
                        )
                    };
                    let _ = tx.send(ImportEvent::Done(
                        gen,
                        done.map_err(|e| format!("导入失败：{e}")),
                    ));
                    if let Some(ctx) = &wake {
                        ctx.request_repaint();
                    }
                });
            }
            Some("cancel") => {
                self.module_dup_prompt = None;
                self.importing = None;
                self.msg = "已取消导入（页面已在库中，未做任何改动）".into();
            }
            _ => {}
        }
    }

    /// Open the page-merge confirmation for two page
    /// entities (fingerprint dedup phase 2, design §5.5):
    /// fetch the store's preview — both sides' labels and
    /// reference counts, the recommended winner, the
    /// live-pin verdict — and show the dialog. A refusal
    /// (the two ids already resolve to one page) lands as a
    /// plain message: that is the answer when the pair was
    /// merged moments ago.
    pub(super) fn open_page_merge(&mut self, a_id: &str, b_id: &str) {
        match self.call_work(
            "POST",
            "/v1/pages/merge-preview",
            Some(json!({ "a_id": a_id, "b_id": b_id })),
        ) {
            Ok(v) => {
                let a = MergeSideView::from_json(&v.get("a").cloned().unwrap_or(Value::Null));
                let b = MergeSideView::from_json(&v.get("b").cloned().unwrap_or(Value::Null));
                self.page_merge = Some(PageMergeDialog {
                    a,
                    b,
                    winner: s(&v, "default_winner"),
                    pinned_by: v
                        .get("pinned_by")
                        .and_then(|p| p.as_str())
                        .map(str::to_string),
                });
            }
            Err(e) => self.msg = format!("无法合并：{e}"),
        }
    }

    /// Page-merge confirmation (fingerprint dedup phase 2,
    /// design §5.5): the two pages side by side — thumbnail,
    /// title, source containers, first registration,
    /// reference count — with the surviving page chosen
    /// between them (the preview's recommendation
    /// preselected, flippable). The merged-away page stays
    /// as the winner's historical variant; every reference
    /// resolves to the winner from then on. A live-showroom
    /// pin on either page blocks the confirm here with its
    /// reason, before anything is attempted.
    pub(super) fn page_merge_window(&mut self, ui: &mut egui::Ui) {
        let Some(d) = self.page_merge.clone() else {
            return;
        };
        let mut open = true;
        let mut act: Option<&'static str> = None;
        let mut flip: Option<String> = None;
        egui::Window::new("将两页合并为同一页")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(700.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("将两页合并为同一页")
                            .strong()
                            .size(19.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if dlg_close_x(ui) {
                            act = Some("cancel");
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    for side in [&d.a, &d.b] {
                        ui.vertical(|ui| {
                            ui.set_width(338.0);
                            self.thumb_ui(ui, &side.thumb_version_id, side.thumb_pos, 338.0);
                            ui.add_space(6.0);
                            let title = if side.title.is_empty() {
                                "（无标题）"
                            } else {
                                side.title.as_str()
                            };
                            ui.label(
                                egui::RichText::new(title)
                                    .strong()
                                    .size(15.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            let src = if !side.containers.is_empty() {
                                side.containers.join("、")
                            } else if !side.unit_name.is_empty() {
                                side.unit_name.clone()
                            } else {
                                "—".to_string()
                            };
                            ui.label(
                                egui::RichText::new(format!("来源：{src}"))
                                    .size(13.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            let reg = if side.created_ms > 0 {
                                fmt_time(side.created_ms)
                            } else {
                                "—".to_string()
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "首次登记：{reg} · 被引用 {} 处",
                                    side.ref_count
                                ))
                                .size(13.0)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            ui.add_space(6.0);
                            if d.winner == side.page_id {
                                chip(
                                    ui,
                                    "主页面（合并后保留）",
                                    palette_color(CHIP_GREEN_FG),
                                    CHIP_GREEN_BG,
                                );
                            } else if btn_default(ui, "以此页为主页面").clicked() {
                                flip = Some(side.page_id.clone());
                            }
                        });
                        ui.add_space(8.0);
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "合并后：所有模块与索引中的引用都指向主页面；被合并的页面不删除，作为主页面的历史版本保留，可在页面详情里还原为独立页。",
                    )
                    .size(13.5)
                    .color(palette_color(TEXT_MAIN)),
                );
                if let Some(t) = &d.pinned_by {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "该页正被演示《{t}》钉为正式版引用，请先更新该演示或将其下架，再进行合并。"
                        ))
                        .size(13.5)
                        .color(palette_color(ROSE)),
                    );
                }
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if d.pinned_by.is_none() && btn_primary(ui, "合并为同一页").clicked() {
                        act = Some("merge");
                    }
                    if btn_weak(ui, "取消").clicked() {
                        act = Some("cancel");
                    }
                });
            });
        if !open {
            act = Some("cancel");
        }
        if let Some(w) = flip {
            if let Some(dlg) = &mut self.page_merge {
                dlg.winner = w;
            }
        }
        let Some(act) = act else { return };
        self.page_merge = None;
        if act == "merge" {
            let loser = if d.winner == d.a.page_id {
                d.b.page_id.clone()
            } else {
                d.a.page_id.clone()
            };
            match self.call_work(
                "POST",
                "/v1/pages/merge",
                Some(json!({ "winner_id": d.winner, "loser_id": loser })),
            ) {
                Ok(_) => {
                    self.push_undo(
                        "合并页面".into(),
                        UndoAction::PageMerged {
                            loser_id: loser,
                            winner_id: d.winner.clone(),
                        },
                    );
                    self.thumbs.clear();
                    self.msg = "已合并为同一页".into();
                    self.changed(Change::Units);
                }
                Err(e) => self.msg = format!("合并失败：{e}"),
            }
        }
    }

    /// Phase-3 suspected-duplicate check at an import's
    /// completion beat (design §6): fetch the store's
    /// suspected pairs and keep only those involving a page
    /// this import brought in (matched through the pair
    /// side's wrapper unit). A non-empty result opens the
    /// pair list; the check stays silent otherwise and on
    /// any failure — it is a hint channel, never a blocker.
    pub(super) fn check_suspected_after_import(&mut self, unit_ids: &[String]) {
        if unit_ids.is_empty() || self.suspected_prompt.is_some() {
            return;
        }
        let Ok(v) = self.call_work("GET", "/v1/pages/suspected-pairs", None) else {
            return;
        };
        let mut hits: Vec<(PairPageView, PairPageView)> = Vec::new();
        if let Some(arr) = v.get("pairs").and_then(|p| p.as_array()) {
            for pair in arr {
                let a = PairPageView::from_json(pair.get("a"));
                let b = PairPageView::from_json(pair.get("b"));
                let involved = [&a, &b].iter().any(|side| {
                    side.unit_id
                        .as_ref()
                        .is_some_and(|u| unit_ids.iter().any(|x| x == u))
                });
                if involved {
                    hits.push((a, b));
                }
            }
        }
        if !hits.is_empty() {
            self.suspected_prompt = Some(hits);
        }
    }

    /// Suspected near-duplicate pairs (fingerprint dedup
    /// phase 3, design §6): shown after an import completes
    /// when a pair involves a just-imported page. A hint
    /// only — the two pages stand side by side for a visual
    /// check, and a pair's 合并 button opens the phase-2
    /// merge confirmation; nothing here touches data.
    pub(super) fn suspected_window(&mut self, ui: &mut egui::Ui) {
        let Some(pairs) = self.suspected_prompt.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut merge: Option<(String, String)> = None;
        egui::Window::new("发现疑似重复的页面")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(640.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("发现疑似重复的页面")
                            .strong()
                            .size(19.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if dlg_close_x(ui) {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "发现 {} 组疑似同一页的不同版本：内容高度相似（文字、版式或画面相近），但并不完全一致。仅作提示，不会自动合并；确认是同一页时可点「合并」核对。",
                        pairs.len()
                    ))
                    .size(13.5)
                    .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                for (a, b) in &pairs {
                    ui.horizontal_top(|ui| {
                        for side in [a, b] {
                            ui.vertical(|ui| {
                                ui.set_width(240.0);
                                self.thumb_ui(
                                    ui,
                                    &side.thumb_version_id,
                                    side.thumb_pos,
                                    240.0,
                                );
                                ui.add_space(4.0);
                                let title = if side.title.is_empty() {
                                    "（无标题）"
                                } else {
                                    side.title.as_str()
                                };
                                ui.label(
                                    egui::RichText::new(title)
                                        .size(13.0)
                                        .color(palette_color(TEXT_MAIN)),
                                );
                            });
                            ui.add_space(8.0);
                        }
                        ui.vertical(|ui| {
                            ui.add_space(30.0);
                            if btn_primary(ui, "合并").clicked() {
                                merge = Some((a.page_id.clone(), b.page_id.clone()));
                            }
                        });
                    });
                    ui.add_space(10.0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if btn_weak(ui, "关闭").clicked() {
                        close = true;
                    }
                });
            });
        if !open {
            close = true;
        }
        if close {
            self.suspected_prompt = None;
        }
        if let Some((a, b)) = merge {
            self.suspected_prompt = None;
            self.open_page_merge(&a, &b);
        }
    }

}

#[cfg(test)]
mod import_plan_tests {
    use super::*;

    /// The per-page plan (line P5-8): one block per page of
    /// the opened deck, named after the page's own title,
    /// each holding exactly its own page ordinal — the
    /// canonical shape of the scoped pipeline's plan flag.
    #[test]
    fn per_page_plan_builds_one_named_block_per_page() {
        let open = json!({
            "opened": {
                "pages": [
                    { "title": "封面" },
                    { "title": "" },
                    { "title": "数据" },
                ]
            }
        });
        let plan = module_import_per_page_plan(&open).expect("plan");
        let blocks = plan.as_array().expect("array");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0]["name"], "封面");
        assert_eq!(blocks[0]["pages"], json!([0]));
        assert_eq!(blocks[1]["name"], "");
        assert_eq!(blocks[1]["pages"], json!([1]));
        assert_eq!(blocks[2]["name"], "数据");
        assert_eq!(blocks[2]["pages"], json!([2]));
        assert!(
            blocks
                .iter()
                .all(|b| b["form"].is_null() && b["lang"].is_null()),
            "per-page blocks carry no form or language override"
        );
    }

    /// A malformed open response yields no plan at all —
    /// the commit then falls back to the opened default
    /// plan rather than a partial per-page plan.
    #[test]
    fn per_page_plan_rejects_a_malformed_open() {
        assert!(module_import_per_page_plan(&json!({})).is_none());
        assert!(module_import_per_page_plan(&json!({ "opened": {} })).is_none());
    }
}

#[cfg(test)]
mod lan_save_import_tests {
    use super::*;

    // The LAN share save's full chain (line I-1b): a deck
    // that arrived over the wire — held in 待保存 and saved
    // from there — lands through the canonical import
    // funnel's bytes entry, the exact function
    // drain_lan_events' worker thread calls. The DB final
    // state must be canonical rows only (the staged chain
    // wrote units / versions / renditions / indexes_tbl /
    // pages rows; none may appear), and saving the same
    // deck a second time must reuse the page entities by
    // fingerprint while still creating fresh modules (the
    // import container rule).

    fn root() -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-lan-save-import-{}-{stamp}",
            std::process::id()
        ))
    }

    fn db_count(root: &std::path::Path, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            let name = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    const RELS_NS: &str =
        "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
        );
        for (id, ty, target) in rels {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
            ));
        }
        s.push_str("</Relationships>");
        s
    }

    /// The stored-zip deck scaffold the core import tests
    /// proved against the canonical open (tests/
    /// import_auto_index.rs): one slide per text, with real
    /// sections written as a p14:sectionLst over the same
    /// slide ids the presentation lists.
    fn deck_bytes(slides: &[&str], sections: &[(&str, Vec<usize>)]) -> Vec<u8> {
        let n = slides.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!(
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                255 + i,
                i + 1
            ));
            pres_rels.push((
                format!("rId{}", i + 1),
                "slide".into(),
                format!("slides/slide{i}.xml"),
            ));
        }
        let mut secs = String::new();
        for (k, (name, pages)) in sections.iter().enumerate() {
            let mut ids = String::new();
            for &p in pages {
                ids.push_str(&format!("<p14:sldId id=\"{}\"/>", 256 + p));
            }
            secs.push_str(&format!(
                "<p14:section name=\"{name}\" id=\"{{00000000-0000-0000-0000-{:012}}}\"><p14:sldIdLst>{ids}</p14:sldIdLst></p14:section>",
                k + 1
            ));
        }
        let ext = format!(
            "<p:extLst><p:ext uri=\"{{E76CE94A-603C-4142-B9EB-6D13700156E4}}\"><p14:sectionLst>{secs}</p14:sectionLst></p:ext></p:extLst>"
        );
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">\
             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
             <p:sldIdLst>{sld_ids}</p:sldIdLst>\
             <p:sldSz cx=\"9144000\" cy=\"5143500\"/>{ext}</p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")])
                    .into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, text) in slides.iter().enumerate() {
            let idx = i + 1;
            let slide = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:sld>"
            );
            parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
            parts.push((
                format!("ppt/slides/_rels/slide{idx}.xml.rels"),
                rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")])
                    .into_bytes(),
            ));
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")])
                .into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        build_zip(&parts)
    }

    #[test]
    fn lan_save_lands_canonically_and_reuses_pages_by_fingerprint() {
        let root = root();
        let local = std::sync::Arc::new(
            crate::local_store::LocalStore::open(&root).unwrap(),
        );
        let local_opt = Some(local.clone());
        // The target drain_lan_events builds for a save:
        // the standing import group, no folder context.
        let target = ModulePlanTarget::NewModules {
            group_id: local.default_group_id.clone(),
            folder_id: String::new(),
            index_folder_id: String::new(),
        };
        let legacy_tables = ["units", "versions", "renditions", "indexes_tbl", "pages"];
        let legacy_before: Vec<i64> = legacy_tables
            .iter()
            .map(|t| db_count(&root, &format!("SELECT COUNT(*) FROM {t}")))
            .collect();

        let bytes = deck_bytes(
            &["封面甲", "内容乙", "数据丙"],
            &[("第一章", vec![0, 1]), ("第二章", vec![2])],
        );
        let message = module_import_bytes_thread(
            &local_opt,
            "",
            None,
            &target,
            "局域网分享.pptx",
            &bytes,
        )
        .expect("the LAN save lands through the canonical funnel");
        assert!(
            message.contains("已自动创建索引"),
            "the save reports its auto-index: {message}"
        );

        // Canonical final state: one module per section,
        // one draft apiece, three shared page entities
        // under three references, one auto-index.
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM modules"), 2);
        assert_eq!(
            db_count(
                &root,
                "SELECT COUNT(*) FROM module_versions WHERE kind='draft'"
            ),
            2
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_pages"), 3);
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_page_references"),
            3
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
        // The staged chain's tables gained nothing at all.
        for (t, before) in legacy_tables.iter().zip(&legacy_before) {
            assert_eq!(
                db_count(&root, &format!("SELECT COUNT(*) FROM {t}")),
                *before,
                "the LAN save must not write legacy {t} rows"
            );
        }
        // The auto-index's head carries both modules.
        let index_id: String = {
            let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
            conn.query_row("SELECT id FROM module_indexes LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap()
        };
        let head = local
            .dispatch(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches/main"),
                None,
            )
            .expect("the branch read is claimed locally")
            .expect("the branch read succeeds");
        assert_eq!(head["stored_entries"].as_array().unwrap().len(), 2);

        // Saving the same deck again (a second share of it,
        // or a retry after a lost first save): fresh modules
        // and a fresh auto-index — the container rule — but
        // the page entities are reused by fingerprint, never
        // stored twice. The open's whole-deck duplicate
        // verdict is advisory on this road and does not
        // block the save.
        let message2 = module_import_bytes_thread(
            &local_opt,
            "",
            None,
            &target,
            "局域网分享.pptx",
            &bytes,
        )
        .expect("a repeat LAN save still lands");
        assert!(message2.contains("已自动创建索引"));
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM modules"), 4);
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_pages"),
            3,
            "fingerprint reuse: no new page entities for the same deck"
        );
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_page_references"),
            6
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_indexes"), 2);
        for (t, before) in legacy_tables.iter().zip(&legacy_before) {
            assert_eq!(
                db_count(&root, &format!("SELECT COUNT(*) FROM {t}")),
                *before,
                "the repeat LAN save must not write legacy {t} rows"
            );
        }

        drop(local_opt);
        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
