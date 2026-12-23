//! 导入域：PPT 导入管线、重复导入/页面合并/疑似重复提示。

use super::*;
use crate::release_ui::{READING, CANCEL, SPLITTING, COMMITTING};
use std::sync::atomic::Ordering as StageOrder;

fn claim_import(stage: &std::sync::atomic::AtomicU8, tx: &std::sync::mpsc::Sender<ImportEvent>, gen: u64) -> bool {
    if stage.compare_exchange(READING, COMMITTING, StageOrder::AcqRel, StageOrder::Acquire).is_ok() {
        return true;
    }
    let _ = tx.send(ImportEvent::Failed(gen, "导入已取消，未写入内容".into()));
    false
}


/// Events from the import worker.
/// `Done` is every live flow's terminal beat — exactly one
/// per import, Ok the success wording the caller's flow
/// computed from the import payload, Err the failure wording.
pub(super) enum ImportEvent {
    /// Terminal beat: the completion message plus the
    /// modules the import landed into (line VI) — the drain
    /// filters the after-import suspected-duplicate hint by
    /// that module set.
    Done(u64, Result<(String, Vec<String>, Option<String>), String>),
    /// A lazy import batch landed (perf line P4): pages
    /// resolved so far / total pages. The drain turns it
    /// into the standing progress wording; `importing`
    /// stays set — only `Done` clears it.
    Progress(u64, usize, usize),
    /// The import failed before anything was opened or
    /// written (the deck file could not be read on the
    /// worker thread): plain wording, no landed-part
    /// suffix — nothing landed.
    Failed(u64, String),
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
    /// An into-existing import reused a standing version
    /// in a different page order (ruling 2026-12-21): the
    /// import itself is done (the terminal Done follows),
    /// and this prompt asks whether the imported order
    /// gets its own custom-order index — created only on
    /// confirmation.
    ReorderReuse(u64, Box<ReorderReusePrompt>),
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

/// One landed block of an into-existing import, as the
/// import-pptx response's placement facts name it
/// (ruling 2026-12-21): the version it landed on,
/// whether that version was reused, its landing
/// language, and the permutation the imported order
/// takes inside it (empty = same order).
#[derive(Clone)]
pub(super) struct ReorderBlock {
    pub(super) version_id: String,
    pub(super) number: String,
    pub(super) language: String,
    pub(super) page_order: Vec<usize>,
    pub(super) reused: bool,
}

/// The reordered-reuse prompt (ruling 2026-12-21): the
/// import reused a standing version but in a different
/// page order, so the order itself is not represented
/// anywhere yet. Confirming builds a custom-order index
/// (fixed entries carrying page_order, through the
/// standing index routes); cancelling leaves only the
/// reuse. `auto_index_id` is set on the lazy road,
/// where core's completion step already built the index
/// before the client could ask — confirming keeps it,
/// cancelling withdraws it.
pub(super) struct ReorderReusePrompt {
    pub(super) filename: String,
    pub(super) module_id: String,
    pub(super) blocks: Vec<ReorderBlock>,
    pub(super) auto_index_id: Option<String>,
    pub(super) auto_index_name: String,
}

/// Placement blocks off an into-existing import
/// response: the planned form's `versions` rows, or the
/// one-shot form's top-level version.
fn reorder_blocks_from(value: &Value) -> Vec<ReorderBlock> {
    let parse = |row: &Value| -> Option<ReorderBlock> {
        let version = row.get("version")?;
        Some(ReorderBlock {
            version_id: s(version, "id"),
            number: s(version, "number"),
            language: s(row, "language"),
            page_order: row
                .get("page_order")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_u64)
                        .map(|n| n as usize)
                        .collect()
                })
                .unwrap_or_default(),
            reused: row.get("reused").and_then(Value::as_bool).unwrap_or(false),
        })
    };
    if let Some(rows) = value.get("versions").and_then(Value::as_array) {
        rows.iter().filter_map(parse).collect()
    } else {
        parse(value).into_iter().collect()
    }
}

/// The into-existing completion wording (ruling
/// 2026-12-21): a reuse names the reused version
/// number(s) out loud — same-order reuse builds no
/// index and takes no new number, and the message says
/// exactly that; a reordered reuse names the version
/// and the order difference the prompt then asks about.
fn existing_import_message(blocks: &[ReorderBlock], pages: u64) -> String {
    let reused: Vec<String> = blocks
        .iter()
        .filter(|b| b.reused)
        .map(|b| format!("v{}", b.number))
        .collect();
    let created: Vec<String> = blocks
        .iter()
        .filter(|b| !b.reused)
        .map(|b| format!("v{}", b.number))
        .collect();
    let reordered = blocks.iter().any(|b| !b.page_order.is_empty());
    let mut message = if !reused.is_empty() && created.is_empty() {
        format!(
            "导入完成：已复用正式版 {}，共 {pages} 页，未新建版本",
            reused.join("、")
        )
    } else if !reused.is_empty() {
        format!(
            "导入完成：已复用正式版 {}，新建正式版 {}，共 {pages} 页",
            reused.join("、"),
            created.join("、")
        )
    } else if created.len() == 1 {
        format!("导入完成：已新建正式版 {}，共 {pages} 页", created[0])
    } else {
        format!(
            "导入完成：已新建 {} 个正式版（{}），共 {pages} 页",
            created.len(),
            created.join("、")
        )
    };
    if reordered {
        message.push_str("；导入页序与复用版本的原页序不同");
    }
    message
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

/// One page of a suspected near-duplicate pair, parsed from
/// the canonical suspected-pairs payload (line VI): the
/// entity plus the module anchor the after-import filter
/// matches on.
#[derive(Clone)]
pub(super) struct PairPageView {
    pub(super) page_id: String,
    pub(super) title: String,
    pub(super) thumb_version_id: String,
    pub(super) thumb_pos: usize,
    pub(super) module_id: Option<String>,
    /// The anchor module's name and the anchor reference
    /// (smart-organize report, line C): where the page
    /// currently lives, shown under its thumbnail.
    pub(super) module_name: String,
    pub(super) reference_id: String,
}

impl PairPageView {
    pub(super) fn from_json(v: Option<&Value>) -> PairPageView {
        let v = v.cloned().unwrap_or(Value::Null);
        PairPageView {
            page_id: s(&v, "page_id"),
            title: s(&v, "title"),
            thumb_version_id: s(&v, "thumb_version_id"),
            thumb_pos: i(&v, "thumb_pos").max(0) as usize,
            module_id: v
                .get("module_id")
                .and_then(|u| u.as_str())
                .filter(|u| !u.is_empty())
                .map(str::to_string),
            module_name: s(&v, "module_name"),
            reference_id: s(&v, "reference_id"),
        }
    }
}

/// One group of the smart-organize report (line C), parsed
/// from the canonical organize-report payload: the category
/// wire name, the grouping reason, an optional suggested
/// module name (same-module candidates), and the pages.
#[derive(Clone)]
pub(super) struct OrganizeGroupView {
    pub(super) category: String,
    pub(super) reason: String,
    pub(super) suggested_name: String,
    pub(super) pages: Vec<PairPageView>,
}

impl OrganizeGroupView {
    pub(super) fn from_json(v: &Value) -> OrganizeGroupView {
        OrganizeGroupView {
            category: s(v, "category"),
            reason: s(v, "reason"),
            suggested_name: s(v, "suggested_name"),
            pages: v
                .get("pages")
                .and_then(|p| p.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|page| PairPageView::from_json(Some(page)))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// The report window's heading for one category wire name.
pub(super) fn organize_category_label(category: &str) -> &'static str {
    match category {
        "exact" => "完全相同页",
        "numbers_only" => "仅数字不同页",
        "similar" => "高度相似页",
        "same_module_candidate" => "疑似同模块页面集合",
        _ => "其他",
    }
}

/// How many consecutive failures of the SAME page's split step
/// the worker tolerates before calling the failure terminal:
/// the first failures may be transient (a briefly locked file,
/// a store hiccup) and keep the old back-off-and-retry posture;
/// the third in a row is treated as deterministic.
pub(super) const LAZY_PAGE_MAX_ATTEMPTS: u32 = 3;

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
/// Returns the completion message and the modules the
/// import landed into (line VI: the after-import
/// suspected-duplicate hint's filter set).
fn module_import_commit_call(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    target: &ModulePlanTarget,
    name: &str,
    bytes: &[u8],
    opened_value: &Value,
    plan_json: Option<Value>,
    reorder_prompt: Option<&(std::sync::mpsc::Sender<ImportEvent>, u64)>,
) -> Result<(String, Vec<String>, Option<String>), String> {
    match target {
        ModulePlanTarget::ExistingModule(module_id) => {
            let path = format!("/v1/modules/{module_id}/import-pptx");
            let body = match plan_json {
                Some(plan) => json!({
                    "filename": name,
                    "data_base64": b64e(bytes),
                    "opened": opened_value
                        .get("opened")
                        .cloned()
                        .unwrap_or(Value::Null),
                    "plan": plan,
                }),
                None => json!({ "filename": name, "data_base64": b64e(bytes) }),
            };
            let value =
                work_call_thread(local, server, token, "POST", &path, Some(body))?;
            let pages =
                value.get("page_count").and_then(Value::as_u64).unwrap_or(0);
            // Placement facts (ruling 2026-12-21): the
            // completion wording names a reused version
            // out loud, and a reordered reuse raises the
            // custom-order index prompt — the index is
            // built only if the user confirms there.
            let blocks = reorder_blocks_from(&value);
            let mut message = if blocks.is_empty() {
                format!("导入完成：共 {pages} 页")
            } else {
                existing_import_message(&blocks, pages)
            };
            if let Some(warning) =
                value.get("index_warning").and_then(Value::as_str)
            {
                if !warning.is_empty() {
                    message.push_str(&format!("；{warning}"));
                }
            }
            if blocks.iter().any(|b| !b.page_order.is_empty()) {
                if let Some((tx, gen)) = reorder_prompt {
                    let _ = tx.send(ImportEvent::ReorderReuse(
                        *gen,
                        Box::new(ReorderReusePrompt {
                            filename: name.to_string(),
                            module_id: module_id.clone(),
                            blocks,
                            auto_index_id: None,
                            auto_index_name: String::new(),
                        }),
                    ));
                }
            }
            Ok((message, vec![module_id.clone()], None))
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
            let landed_module_ids: Vec<String> = modules
                .iter()
                .filter_map(|m| m.get("module").map(|module| s(module, "id")))
                .filter(|id| !id.is_empty())
                .collect();
            let pages = value.get("page_count").and_then(Value::as_u64).unwrap_or(0);
            let reused = modules.iter().filter(|v| v["reused"].as_bool() == Some(true)).count();
            let mut message = if reused > 0 {
                format!("导入完成：共 {pages} 页，复用 {reused} 个版本，新建 {} 个模块", modules.len() - reused)
            } else if modules.len() == 1 {
                let module_name = modules[0]
                    .get("module")
                    .map(|m| s(m, "name"))
                    .unwrap_or_default();
                format!("导入完成：模块「{module_name}」，包含 {pages} 页")
            } else {
                format!(
                    "导入完成：已按顺序引用 {} 个模块条目，共 {pages} 页",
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
            Ok((message, landed_module_ids, value["index_id"].as_str().map(str::to_owned)))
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
    progress: Option<&(std::sync::mpsc::Sender<ImportEvent>, u64)>,
    stage: Option<&std::sync::atomic::AtomicU8>,
) -> Result<(String, Vec<String>, Option<String>), String> {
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
    // Batched split steps (perf line P4): each call lands
    // pages in deck order for up to the budget, the deck
    // loaded once per batch instead of once per page, and
    // this loop regains control between batches — the
    // progress beat below, and the checkpoint a future
    // cancel would take. The bound stays one iteration
    // per page plus slack (a batch always lands at least
    // one page); the loop's real exits are the outcome's
    // done/failed flags.
    let split_path = format!("/v1/module-imports/{pending_id}/split");
    if let Some(stage) = stage { stage.store(SPLITTING, StageOrder::Release); }
    let mut last = Value::Null;
    for _ in 0..(slide_count + 16) {
        if stage.is_some_and(|flag| flag.load(StageOrder::Acquire) == CANCEL) {
            // Only a local library re-drives pending splits at
            // launch (module_lazy_resume); a server session's
            // pending record is not resumed by this client.
            return Err(if local.is_some() {
                "已暂停拆分，已写入的页面保留，下次启动将继续。".into()
            } else {
                "已暂停拆分，已写入的页面保留；组织服务器上的导入不会自动继续，请重新导入以续完剩余页面。".into()
            });
        }
        let outcome = work_call_thread(
            local,
            server,
            token,
            "POST",
            &split_path,
            Some(json!({ "batch_ms": 250 })),
        )?;
        last = outcome;
        if let Some((tx, gen)) = progress {
            let split_count = last
                .get("split_count")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let total = last
                .get("slide_count")
                .and_then(Value::as_u64)
                .unwrap_or(slide_count as u64) as usize;
            let _ = tx.send(ImportEvent::Progress(*gen, split_count, total));
        }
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
    let mut message = format!("导入完成：共 {landed} 页，匹配的模块版本已直接引用");
    if let ModulePlanTarget::ExistingModule(module_id) = target {
        message = format!("导入完成：已匹配或创建正式版，共 {landed} 页");
        // Lazy into-existing (ruling 2026-12-21): core's
        // completion step builds the permutation index
        // itself, so its presence here IS the reordered
        // reuse — raise the same prompt; confirming keeps
        // the index, cancelling withdraws it.
        if let Some(index_id) = last.get("index_id").and_then(Value::as_str) {
            if !index_id.is_empty() {
                message.push_str("；导入页序与复用版本的原页序不同");
                if let Some((tx, gen)) = progress {
                    let _ = tx.send(ImportEvent::ReorderReuse(
                        *gen,
                        Box::new(ReorderReusePrompt {
                            filename: name.to_string(),
                            module_id: module_id.clone(),
                            blocks: Vec::new(),
                            auto_index_id: Some(index_id.to_string()),
                            auto_index_name: last
                                .get("index_name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                        }),
                    ));
                }
            }
        }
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
    } else if !matches!(target, ModulePlanTarget::ExistingModule(_)) {
        if let Some(index_name) = last.get("index_name").and_then(Value::as_str) {
            if !index_name.is_empty() {
                message.push_str(&format!("，已自动创建索引「{index_name}」"));
            }
        }
    }
    // The completing split outcome names the modules the
    // import landed into (the pending record's carriers,
    // mirrored onto the outcome by the core).
    let landed_module_ids: Vec<String> = last
        .get("module_ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok((message, landed_module_ids, last["index_id"].as_str().map(str::to_owned)))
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
/// completion message and landed module set.
pub(super) fn module_import_bytes_thread(
    local: &Option<std::sync::Arc<local_store::LocalStore>>,
    server: &str,
    token: Option<&str>,
    target: &ModulePlanTarget,
    name: &str,
    bytes: &[u8],
) -> Result<(String, Vec<String>, Option<String>), String> {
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
        module_import_lazy_call(local, server, token, target, name, bytes, &value, None, None, None)
    } else {
        module_import_commit_call(local, server, token, target, name, bytes, &value, None, None)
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
                            // Batched steps (P4), as the
                            // foreground lazy road drives.
                            Some(json!({ "batch_ms": 250 })),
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
            "正在为模块创建正式版并导入",
            None,
            false,
            false,
        );
    }

    /// Import a dropped PPTX as new canonical modules -- when
    /// `per_page` is true every slide lands as its own
    /// one-page module; otherwise the opened plan decides the
    /// modules (one block per section, or the single deck).
    pub(super) fn import_module_ppt_new_path(
        &mut self,
        path: std::path::PathBuf,
        group_id: String,
        folder_id: String,
        per_page: bool,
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
            per_page,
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
        let stage = self.begin_import_status();
        std::thread::spawn(move || {
            // The deck is read on the worker (perf line P4):
            // a large file's read no longer freezes the UI
            // thread before the import even starts. A read
            // failure is the plain Failed beat — nothing was
            // opened or written.
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = tx.send(ImportEvent::Failed(
                        gen,
                        format!("读取 PPT 失败：{error}"),
                    ));
                    if let Some(ctx) = &wake {
                        ctx.request_repaint();
                    }
                    return;
                }
            };
            if let Some(library) = &local {
                // Fail-open: the picture-quality review must
                // never fail the import itself. It already
                // degrades with a notice; any error that still
                // escapes is logged and the deck imports
                // independently.
                if let Err(error) = crate::media_ui::review_picture_quality(library, &bytes, false) {
                    eprintln!("[qimu] picture quality review failed, importing independently: {error}");
                }
            }
            let mut body = json!({ "filename": name, "data_base64": b64e(&bytes) });
            // Smart split (user report 2026-12-23): every
            // interactive import that is not an explicit
            // per-page gesture opens with the chapter
            // proposal, confirmed in the plan prompt.
            if !per_page {
                body["smart_split"] = json!(true);
            }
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
                    if !claim_import(&stage, &tx, gen) { return; }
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
                                Some(&(tx.clone(), gen)),
                                Some(stage.as_ref()),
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
                                Some(&(tx.clone(), gen)),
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
        let stage = self.begin_import_status();
        std::thread::spawn(move || {
            // Re-read on the worker (P4), as the direct
            // flow reads: the Failed beat clears `importing`
            // and abandons the insert ticket in the drain,
            // exactly the old read-failure arm's effects.
            let bytes = match std::fs::read(&prompt.path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = tx.send(ImportEvent::Failed(
                        gen,
                        format!("读取 PPT 失败：{error}"),
                    ));
                    if let Some(ctx) = &wake {
                        ctx.request_repaint();
                    }
                    return;
                }
            };
            if !claim_import(&stage, &tx, gen) { return; }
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
                    Some(&(tx.clone(), gen)),
                    Some(stage.as_ref()),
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
                    Some(&(tx.clone(), gen)),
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
    /// The plan this funnel runs is the smart split (user
    /// report 2026-12-23, superseding the 2026-12-03
    /// per-page caliber for this funnel): real sections
    /// chunk the deck, a sectionless deck is chunked by
    /// the chapter proposal, and the plan prompt confirms
    /// the blocks before they land as new modules under
    /// the auto-built index. Explicit per-page gestures
    /// (page-wall drop/paste) keep their own flag. An
    /// explicit `lang` （导入为{语言}) rides as
    /// before, as every page's import language, ahead of
    /// auto-detection.
    pub(super) fn import_ppt_path(
        &mut self,
        path: std::path::PathBuf,
        folder_id: Option<String>,
        lang: Option<String>,
    ) {
        self.import_ppt_path_scoped(path, folder_id, None, lang, false);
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
        let mut act: Option<&'static str> = None;
        let mut remove_at: Option<usize> = None;
        let mut merge_at: Option<usize> = None;
        // Converge batch 3: standard modal in place of
        // the dlg_frame three-piece seat; backdrop and
        // Esc land on the same cancel as the close
        // mark and the cancel button (nothing written
        // yet, so cancelling still just drops it).
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("module-import-plan"),
                "确认导入计划",
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(660.0),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let target_note = match &prompt.target {
                    ModulePlanTarget::ExistingModule(_) => {
                        "每一块将成为该模块的一个新正式版"
                    }
                    ModulePlanTarget::NewModules { .. } => {
                        "整组页面及顺序一致时复用已有版本，其余按块新建模块"
                    }
                };
                ui.label(
                    egui::RichText::new(format!(
                        "《{}》智能拆分为 {} 块，{}。可改块名、把相邻两块合并、或删去不要的块；删去的块不会导入。",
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
                            if q_primary_button(ui, "确认导入").clicked() {
                                act = Some("confirm");
                            }
                            if btn_weak(ui, "取消").clicked() {
                                act = Some("cancel");
                            }
                        },
                    );
                });
            },
        );
        if dialog.should_close() && act.is_none() {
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
                self.canonical_import_insert_abandon();
                self.msg = "已取消导入（尚未写入任何内容）".into();
            }
            None => {
                self.module_import_plan_prompt = Some(prompt);
            }
        }
    }

    /// The reordered-reuse prompt (ruling 2026-12-21):
    /// the import reused a standing version in a
    /// different page order. Confirming builds the
    /// custom-order index through the standing index
    /// routes (fixed entries carrying page_order, the
    /// auto-index entry shape); cancelling leaves only
    /// the reuse. On the lazy road core already built
    /// the index, so confirming keeps it and cancelling
    /// withdraws it (bin + purge).
    pub(super) fn module_reorder_reuse_window(&mut self, ui: &mut egui::Ui) {
        let Some(prompt) = &self.module_reorder_prompt else { return };
        let reused_numbers: Vec<String> = prompt
            .blocks
            .iter()
            .filter(|b| b.reused)
            .map(|b| format!("v{}", b.number))
            .collect();
        let body = if reused_numbers.is_empty() {
            craft_i18n::fmt(
                tr("「{filename}」导入的页面与已有正式版相同，但页序不同。是否按这次导入的页序创建一个自定义页序索引？"),
                &[("filename", &prompt.filename)],
            )
        } else {
            craft_i18n::fmt(
                tr("「{filename}」已复用正式版 {versions}，但导入页序与该版本的原页序不同。是否按这次导入的页序创建一个自定义页序索引？"),
                &[
                    ("filename", &prompt.filename),
                    ("versions", &reused_numbers.join("、")),
                ],
            )
        };
        let mut act: Option<&'static str> = None;
        match crate::modal_kit::confirm(
            ui.ctx(),
            egui::Id::new("module-reorder-reuse"),
            crate::modal_kit::ConfirmSpec::new(
                tr("页序与复用版本不同"),
                &body,
                tr("创建自定义页序索引"),
            )
            .width(440.0),
        ) {
            crate::modal_kit::ConfirmOutcome::Confirmed => act = Some("create"),
            crate::modal_kit::ConfirmOutcome::Alt
            | crate::modal_kit::ConfirmOutcome::Cancelled => act = Some("skip"),
            crate::modal_kit::ConfirmOutcome::Pending => {}
        }
        match act {
            Some("create") => {
                let Some(prompt) = self.module_reorder_prompt.take() else { return };
                if prompt.auto_index_id.is_some() {
                    self.say(format!(
                        "{}「{}」",
                        tr("已创建自定义页序索引"),
                        prompt.auto_index_name
                    ));
                    self.changed(Change::LocalWork);
                    return;
                }
                let stem = std::path::Path::new(&prompt.filename)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| prompt.filename.clone());
                let group_id = self
                    .call_work(
                        "GET",
                        &format!("/v1/modules/{}", prompt.module_id),
                        None,
                    )
                    .ok()
                    .and_then(|v| {
                        v.get("module").map(|m| s(m, "group_id"))
                    })
                    .unwrap_or_default();
                let created = self.call_work(
                    "POST",
                    "/v1/module-indexes",
                    Some(json!({
                        "name": stem,
                        "group_id": group_id,
                        "folder_id": "",
                    })),
                );
                let index_id = match created {
                    Ok(v) => s(
                        v.get("index").unwrap_or(&Value::Null),
                        "id",
                    ),
                    Err(e) => {
                        self.say(format!("{}：{e}", tr("创建索引失败")));
                        return;
                    }
                };
                let entries: Vec<Value> = prompt
                    .blocks
                    .iter()
                    .map(|block| {
                        json!({
                            "version_id": block.version_id,
                            "language": block.language,
                            "policy_json": if block.reused {
                                "{\"mode\":\"fixed\"}"
                            } else {
                                "{\"mode\":\"latest\"}"
                            },
                            "entry_json": json!({
                                "origin": "import",
                                "filename": prompt.filename,
                                "page_order": block.page_order,
                            }).to_string(),
                        })
                    })
                    .collect();
                match self.call_work(
                    "POST",
                    &format!(
                        "/v1/module-indexes/{index_id}/branches/main/commits"
                    ),
                    Some(json!({
                        "message": format!("导入自 {}", prompt.filename),
                        "entries": entries,
                    })),
                ) {
                    Ok(_) => {
                        self.say(format!(
                            "{}「{}」",
                            tr("已创建自定义页序索引"),
                            stem
                        ));
                        self.changed(Change::LocalWork);
                    }
                    Err(e) => {
                        self.say(format!("{}：{e}", tr("创建索引失败")));
                    }
                }
            }
            Some("skip") => {
                let Some(prompt) = self.module_reorder_prompt.take() else { return };
                if let Some(index_id) = &prompt.auto_index_id {
                    // Withdraw core's lazy-road index: bin
                    // then purge, best effort — a failure
                    // leaves it binned, never silently live.
                    let _ = self.call_work(
                        "DELETE",
                        &format!("/v1/module-indexes/{index_id}"),
                        None,
                    );
                    let _ = self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/purge"),
                        None,
                    );
                    self.changed(Change::LocalWork);
                }
                if reused_numbers.is_empty() {
                    self.say(tr("未创建索引，仅复用已有正式版").to_string());
                } else {
                    self.say(format!(
                        "{} {}",
                        tr("未创建索引，仅复用正式版"),
                        reused_numbers.join("、")
                    ));
                }
            }
            _ => {}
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
        // Converge batch 3: the bare three-button
        // Window is the standard confirmation with its
        // alt slot -- open-existing confirms, import-
        // anyway is the third answer, and cancel /
        // close mark / backdrop / Esc all land on the
        // same abandon the old cancel button produced.
        let body = format!(
            "「{filename}」的整份页面顺序与已有索引「{index_name}」（{}，共 {pages} 页）完全一致{}。\n继续导入将按页序复用匹配的正式版本，保留原有模块和索引。",
            fmt_time(created),
            if published { "，命中的是它的发布钉板" } else { "" }
        );
        let mut act: Option<&'static str> = None;
        match crate::modal_kit::confirm(
            ui.ctx(),
            egui::Id::new("module-import-dup"),
            crate::modal_kit::ConfirmSpec::new(
                "这份 PPT 已经导入过了",
                &body,
                "打开已有索引",
            )
            .alt("仍要导入一份新的")
            .width(430.0),
        ) {
            crate::modal_kit::ConfirmOutcome::Confirmed => act = Some("open"),
            crate::modal_kit::ConfirmOutcome::Alt => act = Some("proceed"),
            crate::modal_kit::ConfirmOutcome::Cancelled => act = Some("cancel"),
            crate::modal_kit::ConfirmOutcome::Pending => {}
        }
        match act {
            Some("open") => {
                self.module_dup_prompt = None;
                self.importing = None;
                self.canonical_import_insert_abandon();
                // Land on the canonical index face with the
                // matched index selected (SelectIndex's reset
                // set, applied inline: this is a jump, not a
                // pick from the wall).
                self.page = Page::Index;
                self.index.canonical_selected_id = Some(index_id.clone());
                self.index.route_to(crate::index::IndexPage::Details);
                self.index.canonical_pick_open = false;
                self.change_version = None;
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
                            self.canonical_import_insert_abandon();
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
                let stage = self.begin_import_status();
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
                    if !claim_import(&stage, &tx, gen) { return; }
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
                            Some(&(tx.clone(), gen)),
                            Some(stage.as_ref()),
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
                            Some(&(tx.clone(), gen)),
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
                self.canonical_import_insert_abandon();
                self.msg = "已取消导入（页面已在库中，未做任何改动）".into();
            }
            _ => {}
        }
    }

    /// Open the page-merge confirmation for two canonical
    /// page entities (fingerprint dedup phase 2, design
    /// §5.5; canonical rewiring line VI): fetch the
    /// canonical preview — both sides' labels and reference
    /// counts, the recommended winner, the published-pin
    /// verdict — and show the dialog. A refusal (the two
    /// ids already resolve to one page) lands as a plain
    /// message: that is the answer when the pair was merged
    /// moments ago.
    pub(super) fn open_page_merge(&mut self, a_id: &str, b_id: &str) {
        match self.call_work(
            "POST",
            "/v1/module-pages/merge-preview",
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
    /// preselected, flippable). The canonical merge repoints
    /// every reference to the winner and keeps the
    /// merged-away entity as the traceable variant behind
    /// its merge record. A published pin on either page
    /// blocks the confirm here with its reason, before
    /// anything is attempted.
    pub(super) fn page_merge_window(&mut self, ui: &mut egui::Ui) {
        let Some(d) = self.page_merge.clone() else {
            return;
        };
        let mut act: Option<&'static str> = None;
        let mut flip: Option<String> = None;
        // Converge batch 3: standard modal in place of
        // the dlg_frame three-piece seat; backdrop and
        // Esc land on the same cancel as the close
        // mark and the cancel button.
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("page-merge"),
                "将两页合并为同一页",
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(700.0),
            |ui| {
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
                        "合并后：所有模块与索引中的引用都指向主页面；被合并的页面不删除，实体保留，合并留有记录，本次会话内可通过全局撤销拆分；合并页的引用被后续改动后不可拆分。",
                    )
                    .size(13.5)
                    .color(palette_color(TEXT_MAIN)),
                );
                if let Some(t) = &d.pinned_by {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "该页正被索引《{t}》的发布钉版引用，请先更新该演示或将其下架，再进行合并。"
                        ))
                        .size(13.5)
                        .color(palette_color(ROSE)),
                    );
                }
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if d.pinned_by.is_none() && q_primary_button(ui, "合并为同一页").clicked() {
                        act = Some("merge");
                    }
                    if btn_weak(ui, "取消").clicked() {
                        act = Some("cancel");
                    }
                });
            },
        );
        if dialog.should_close() && act.is_none() {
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
                "/v1/module-pages/merge",
                Some(json!({ "winner_id": d.winner, "loser_id": loser })),
            ) {
                Ok(resp) => {
                    // Line YS: the merge joins the application
                    // history — the outcome's merge record id
                    // is the undo's handle.
                    let merge_id =
                        s(resp.get("record").unwrap_or(&Value::Null), "id");
                    if !merge_id.is_empty() {
                        let moved_refs = resp
                            .get("record")
                            .and_then(|r| r.get("reference_ids"))
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0);
                        self.hist_record_local(
                            crate::page_history::RefOpRecord::PageMerged {
                                merge_id,
                                winner_id: d.winner.clone(),
                                loser_id: loser.clone(),
                                author: "local".to_string(),
                                moved_refs,
                            },
                        );
                    }
                    self.thumbs.clear();
                    self.msg = "已合并为同一页".into();
                }
                Err(e) => self.msg = format!("合并失败：{e}"),
            }
        }
    }

    /// Smart-organize check at an import's completion beat
    /// (line C): fetch the four-category grouping report
    /// scoped to the modules this import landed into. A
    /// non-empty report opens the report window; the check
    /// stays silent otherwise and on any failure — it is a
    /// hint channel, never a blocker, and the report itself
    /// writes nothing (confirming a group is a separate
    /// human flow).
    pub(super) fn check_organize_after_import(&mut self, module_ids: &[String]) {
        if module_ids.is_empty() || self.organize_prompt.is_some() {
            return;
        }
        let path = format!(
            "/v1/module-pages/organize-report?modules={}",
            module_ids.join(",")
        );
        let Ok(v) = self.call_work("GET", &path, None) else {
            return;
        };
        let report = v.get("report").cloned().unwrap_or(Value::Null);
        let scanned = i(&report, "scanned_pages").max(0) as usize;
        let mut groups: Vec<OrganizeGroupView> = Vec::new();
        if let Some(arr) = report.get("groups").and_then(|g| g.as_array()) {
            for group in arr {
                // Similarity remains available in the manual report. Only
                // exact matches justify an automatic post-import interrupt.
                if s(group, "category") == "exact" {
                    groups.push(OrganizeGroupView::from_json(group));
                }
            }
        }
        if !groups.is_empty() {
            self.organize_prompt = Some((groups, scanned));
        }
    }

    /// The smart-organize report window (line C): the four
    /// groupings — exact twins, numbers-only variants,
    /// loose-signal similars, same-module candidates — as a
    /// read-only work list with thumbnails. This slice only
    /// reports: no button here merges or builds anything,
    /// and closing the window changes no data.
    pub(super) fn organize_window(&mut self, ui: &mut egui::Ui) {
        let Some((groups, scanned)) = self.organize_prompt.clone() else {
            return;
        };
        let mut close = false;
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("organize-report"),
                "智能整理报告",
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(760.0),
            |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "本次导入后共扫描 {scanned} 页，发现 {} 组可整理项。仅作清单提示，不会自动合并或改动任何数据。",
                        groups.len()
                    ))
                    .size(13.5)
                    .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| {
                        let mut last_category = "";
                        for group in &groups {
                            if group.category != last_category {
                                last_category = group.category.as_str();
                                let count = groups
                                    .iter()
                                    .filter(|g| g.category == group.category)
                                    .count();
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}（{count} 组）",
                                        organize_category_label(&group.category)
                                    ))
                                    .strong()
                                    .size(15.0)
                                    .color(palette_color(TEXT_MAIN)),
                                );
                                ui.add_space(4.0);
                            }
                            ui.label(
                                egui::RichText::new(if group.suggested_name.is_empty() {
                                    group.reason.clone()
                                } else {
                                    format!(
                                        "{}；建议模块名「{}」",
                                        group.reason, group.suggested_name
                                    )
                                })
                                .size(13.0)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for side in &group.pages {
                                    ui.vertical(|ui| {
                                        ui.set_width(168.0);
                                        self.thumb_ui(
                                            ui,
                                            &side.thumb_version_id,
                                            side.thumb_pos,
                                            168.0,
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
                                        if !side.module_name.is_empty() {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "所在模块：{}",
                                                    side.module_name
                                                ))
                                                .size(12.0)
                                                .color(palette_color(TEXT_WEAK)),
                                            );
                                        }
                                    });
                                    ui.add_space(8.0);
                                }
                            });
                            ui.add_space(10.0);
                        }
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if btn_weak(ui, "关闭").clicked() {
                        close = true;
                    }
                });
            },
        );
        if dialog.should_close() {
            close = true;
        }
        if close {
            self.organize_prompt = None;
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
    fn existing_import_message_names_the_reused_version() {
        // Same-order reuse: the version number is named,
        // no new version, no index wording.
        let blocks = reorder_blocks_from(&json!({
            "version": {"id": "v1", "number": "1.0.0"},
            "reused": true, "language": "zh", "page_order": [],
        }));
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].reused);
        assert_eq!(
            existing_import_message(&blocks, 3),
            "导入完成：已复用正式版 v1.0.0，共 3 页，未新建版本"
        );
        // Reordered reuse (planned form): the order
        // difference is said out loud for the prompt.
        let blocks = reorder_blocks_from(&json!({
            "versions": [{
                "version": {"id": "v1", "number": "1.0.0"},
                "reused": true, "language": "zh",
                "page_order": [2, 1, 0],
            }],
        }));
        assert_eq!(blocks[0].page_order, vec![2, 1, 0]);
        assert_eq!(
            existing_import_message(&blocks, 3),
            "导入完成：已复用正式版 v1.0.0，共 3 页，未新建版本；导入页序与复用版本的原页序不同"
        );
        // Fresh landing names the new number.
        let blocks = reorder_blocks_from(&json!({
            "version": {"id": "v2", "number": "1.1.0"},
            "reused": false, "language": "zh", "page_order": [],
        }));
        assert_eq!(
            existing_import_message(&blocks, 2),
            "导入完成：已新建正式版 v1.1.0，共 2 页"
        );
    }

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
        let bytes = deck_bytes(
            &["封面甲", "内容乙", "数据丙"],
            &[("第一章", vec![0, 1]), ("第二章", vec![2])],
        );
        let (message, _, _) = module_import_bytes_thread(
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
        // one formal apiece, three shared page entities
        // under three references, one auto-index.
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM modules"), 2);
        assert_eq!(
            db_count(
                &root,
                "SELECT COUNT(*) FROM module_versions WHERE kind='formal'"
            ),
            2
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_pages"), 3);
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_page_references"),
            3
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_indexes"), 1);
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
        // or a retry after a lost first save): whole-group
        // module reuse (9133ee54 dedup) — the standing
        // modules/versions/references are reused as-is and
        // only a fresh auto-index is built over them. The
        // open's whole-deck duplicate verdict is advisory on
        // this road and does not block the save.
        let (message2, _, _) = module_import_bytes_thread(
            &local_opt,
            "",
            None,
            &target,
            "局域网分享.pptx",
            &bytes,
        )
        .expect("a repeat LAN save still lands");
        assert!(message2.contains("已自动创建索引"));
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM modules"), 2);
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_pages"),
            3,
            "fingerprint reuse: no new page entities for the same deck"
        );
        assert_eq!(
            db_count(&root, "SELECT COUNT(*) FROM module_page_references"),
            3
        );
        assert_eq!(db_count(&root, "SELECT COUNT(*) FROM module_indexes"), 2);

        drop(local_opt);
        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
