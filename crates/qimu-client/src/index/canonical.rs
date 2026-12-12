//! #20.1.1 索引面的 canonical 数据面（线 E，四阶段客户端迁移）。
//!
//! 读走 canonical resolved 读口（带 language 参数，线 A2），写走
//! canonical commit 口（条目 ID 携带规则见线 O：调用方原样回传
//! 读到的 entry_id）。策略标读存储条目的原 policy（解析读从不
//! 改写 policy）；呈现语言＝全局内容语言偏好（线 L2：本面无私有
//! 呈现语言，工具栏是唯一切换口），切换只换呈现、永不写提交。
//!
//! 交互状态按《页面索引、页面引用操作与剪贴板机制设计规范》
//! （2026-12-06）§三/§五：激活目标与锚点用共享状态层
//! `crate::page_ref_state`（线 S4）的 Target Manager /
//! SeamAnchor / 粘贴计划类型——互斥枚举、逻辑锚点（列表身份
//! ＋前后条目 ID）、§3.5 生命周期方法都在该模块，本面不自建
//! 第二套目标状态。目标与剪贴板的唯一持有者是 App 级
//! `App::page_ref`（线 L4 挂载）：本面从那里取同一份状态。
//! 复制/剪切/粘贴的执行实现在本文件末尾一节（线 L4 接通，
//! 含 §4.5 的（模块，版本）粘贴——用户裁定 2026-12-06
//! 01:21），UI 调用点全部汇入那三个函数（规范 §8.3）。

use super::*;

// ---------------------------------------------------------------------------
// Pure helpers on canonical entry values
// ---------------------------------------------------------------------------

/// The stored policy's mode, read leniently like the core: a
/// `{"mode":"latest"}` object or a bare `"latest"` string is
/// follow-latest; anything else is a fixed pin.
pub(super) fn canonical_policy_is_latest(policy_json: &str) -> bool {
    if policy_json.trim() == "latest" {
        return true;
    }
    serde_json::from_str::<Value>(policy_json)
        .ok()
        .and_then(|v| {
            v.get("mode")
                .and_then(Value::as_str)
                .map(|m| m.trim().eq_ignore_ascii_case("latest"))
        })
        .unwrap_or(false)
}

/// An entry's JSON payload object (entry identity lives here).
pub(super) fn canonical_entry_payload(entry: &Value) -> Value {
    entry
        .get("entry_json")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| json!({}))
}

/// The stable entry ID (line O). Every commit hands back exactly
/// the ID it read; the core keeps it or mints a fresh one.
pub(super) fn canonical_entry_id(entry: &Value) -> String {
    canonical_entry_payload(entry)
        .get("entry_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The module an entry belongs to, from its payload.
pub(super) fn canonical_entry_module_id(entry: &Value) -> String {
    canonical_entry_payload(entry)
        .get("module_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The version slot an entry occupies in its index (rulings
/// 2026-12-06 02:15/02:19, superseding line O's
/// one-entry-per-module rule): entry granularity is the module
/// VERSION. A follow-latest entry takes its module's single
/// latest slot; a fixed entry takes the slot of the version it
/// pins, keyed by the stable version ID — never the display
/// number. The two kinds never collide, not even when the
/// latest entry currently resolves to the very version a fixed
/// entry pins: they are different reference strategies.
pub(super) fn canonical_entry_slot(
    module_id: &str,
    version_id: &str,
    policy_json: &str,
) -> (String, String) {
    if canonical_policy_is_latest(policy_json) {
        (module_id.to_string(), "latest".to_string())
    } else {
        (module_id.to_string(), format!("fixed:{version_id}"))
    }
}

/// The slot of a stored entry (or a commit row of one).
pub(super) fn canonical_stored_entry_slot(entry: &Value) -> (String, String) {
    canonical_entry_slot(
        &canonical_entry_module_id(entry),
        &s(entry, "version_id"),
        &s(entry, "policy_json"),
    )
}

/// The picks a 重选页面 session opens with (user rulings
/// 2026-12-04 23:28 / 2026-12-11): one pick per stored
/// entry, in entry order, wearing the entry's own slot —
/// a follow-latest entry seeds the latest pick, a fixed
/// entry seeds its pinned version — so every module
/// already in the index stands active on the #30 wall
/// exactly as the index holds it. A module holding both
/// slots seeds both picks; the wall card reads active
/// while any of its picks stands.
pub(super) fn canonical_reselect_seed_picks(entries: &[Value]) -> Vec<CanonicalPick> {
    entries
        .iter()
        .map(|entry| CanonicalPick {
            module_id: canonical_entry_module_id(entry),
            version_id: if canonical_policy_is_latest(&s(entry, "policy_json")) {
                None
            } else {
                Some(s(entry, "version_id"))
            },
        })
        .filter(|pick| !pick.module_id.is_empty())
        .collect()
}

/// The first candidate slot that is already taken — by a
/// stored entry or by an earlier candidate (a clipboard
/// payload must not collide with itself either). Callers fail
/// the whole operation on a hit: a duplicate slot is a
/// duplicate entry, never a silent overwrite (SS7.2).
pub(super) fn canonical_first_slot_collision(
    taken: &[(String, String)],
    candidates: &[(String, String)],
) -> Option<(String, String)> {
    let mut occupied: Vec<(String, String)> = taken.to_vec();
    for slot in candidates {
        if occupied.contains(slot) {
            return Some(slot.clone());
        }
        occupied.push(slot.clone());
    }
    None
}

/// The version slot one insert-panel pick would occupy
/// (ruling 2026-12-06 03:26): `None` is the module's latest
/// slot, `Some(version_id)` the fixed slot of that version —
/// the same slot space `canonical_entry_slot` keys stored
/// entries by, so panel pre-checks and the core commit check
/// speak one language.
pub(super) fn canonical_pick_slot(
    module_id: &str,
    version_id: Option<&str>,
) -> (String, String) {
    match version_id {
        None => (module_id.to_string(), "latest".to_string()),
        Some(version_id) => (module_id.to_string(), format!("fixed:{version_id}")),
    }
}

/// Why one insert-panel option cannot be offered, when it
/// cannot (ruling 2026-12-06 03:26): the option's slot is
/// already held by a stored entry of the target index, so
/// the panel greys it out and names the reason instead of
/// letting the confirm fail at commit. Slots are per
/// strategy: a held latest slot never blocks a fixed option
/// — not even the fixed option naming the very version the
/// latest entry currently resolves to — and a held fixed
/// slot never blocks the latest option. Presentation only:
/// the core slot check in `commit_index_entries` stays the
/// authoritative backstop (the panel builds no second
/// duplicate logic of its own; it reads the same slot keys).
pub(super) fn canonical_pick_block_reason(
    taken: &[(String, String)],
    module_id: &str,
    version_id: Option<&str>,
) -> Option<&'static str> {
    if !taken.contains(&canonical_pick_slot(module_id, version_id)) {
        return None;
    }
    if version_id.is_none() {
        Some("该模块已有一条保持最新条目")
    } else {
        Some("该版本已在本索引中")
    }
}

/// What the import drain does with a seam import-insert
/// ticket (line ZA), decided purely: the landed modules
/// become follow-latest picks in landed order — the
/// insert panel's own default strategy (ruling
/// 2026-12-06 03:26) — when the ticket's index is still
/// the open one and the insert panel is free; nothing at
/// all when no ticket's import landed modules; and the
/// honest not-inserted outcome when the user has moved
/// on (another index open, or the insert panel in use),
/// in which case the modules simply stand in the library.
pub(super) enum CanonicalImportInsertPlan {
    Nothing,
    InsertHere(Vec<CanonicalPick>),
    NotInserted,
}

pub(super) fn canonical_import_insert_plan(
    ticket: &CanonicalImportInsert,
    open_index: Option<&str>,
    landed_modules: &[String],
    pick_open: bool,
) -> CanonicalImportInsertPlan {
    if landed_modules.is_empty() {
        return CanonicalImportInsertPlan::Nothing;
    }
    if pick_open || open_index != Some(ticket.index_id.as_str()) {
        return CanonicalImportInsertPlan::NotInserted;
    }
    CanonicalImportInsertPlan::InsertHere(
        landed_modules
            .iter()
            .map(|module_id| CanonicalPick {
                module_id: module_id.clone(),
                version_id: None,
            })
            .collect(),
    )
}

/// How the seam insertion half of the import-insert
/// composition ended (line ZA), for the receipt: the
/// entries landed (carrying ConfirmPick's own note when
/// it set one — the skipped-picks wording; the bare
/// commit's 已提交 is not a note), or they did not land,
/// carrying the reason the receipt names (the insertion's
/// own failure wording, or why it never ran).
pub(super) enum CanonicalImportInsertOutcome {
    Inserted(Option<String>),
    NotInserted(String),
}

/// The seam import-insert receipt (line ZA), composed
/// over the import's own completion wording so the two
/// halves of the composition read as one report. The
/// not-inserted form always names where the new modules
/// stand — the import half is never rolled back by the
/// insertion half's outcome.
pub(super) fn canonical_import_insert_receipt(
    import_msg: &str,
    outcome: &CanonicalImportInsertOutcome,
) -> String {
    match outcome {
        CanonicalImportInsertOutcome::Inserted(Some(note)) => {
            format!("{import_msg}；{note}")
        }
        CanonicalImportInsertOutcome::Inserted(None) => {
            format!("{import_msg}；已插入到当前索引")
        }
        CanonicalImportInsertOutcome::NotInserted(reason) => {
            format!("{import_msg}；未插入（{reason}），新模块已在 #30 中，可从页面库插入")
        }
    }
}

/// Parse-and-patch an entry payload's embedded version ID (line
/// O's invariant: patch the payload, never rebuild it, so the
/// entry ID and every other field survive verbatim).
pub(super) fn canonical_patch_payload_version(entry_json: &str, version_id: &str) -> String {
    let mut payload: Value = serde_json::from_str(entry_json).unwrap_or_else(|_| json!({}));
    payload["version_id"] = json!(version_id);
    payload.to_string()
}

/// The PUT body for an index-level management write (line
/// DF4, gap G4): always the full (name, folder_id, note)
/// triple. Both route faces treat an absent field as empty,
/// so a confirm that sent only the field it edited would
/// blank the other two.
pub(super) fn canonical_index_update_body(name: &str, folder_id: &str, note: &str) -> Value {
    json!({ "name": name, "folder_id": folder_id, "note": note })
}

/// The POST body for a branch create (line YT): the new
/// branch's name and the branch it forks from. The core
/// copies the source branch's current head, so the new
/// branch starts life showing exactly what the user was
/// looking at when they created it.
pub(super) fn canonical_branch_create_body(name: &str, from_branch: &str) -> Value {
    json!({ "name": name, "from_branch": from_branch })
}

/// The POST /v1/submissions body a submission-dialog
/// confirm sends (line XM1): the dialog's frozen choices —
/// the title, the showroom folder the landed item files
/// under and the publication scope — ride beside the
/// package core built from the local library (the manifest
/// plus the page bytes in wire shape, see
/// `canonical_submission_files`). The server's
/// SubmissionReq consumes folder and scope natively: the
/// scope is chosen at SUBMISSION time — the publish-time
/// choice's successor, publish itself having been retired
/// (user ruling 2026-12-07 03:29). Absent optionals stay
/// absent: an empty folder leaves the landing unfiled, an
/// empty intro or note sends nothing. There is no private
/// tier to freeze: an index that is not submitted is not
/// public at all.
pub(super) fn canonical_submission_body(
    submission: &CanonicalSubmission,
    manifest: &Value,
    files: &Value,
) -> Value {
    let mut body = json!({
        "title": submission.title,
        "scope": submission.scope,
        "manifest": manifest,
        "files": files,
    });
    // Provenance (line YH): only the index/presentation
    // targets name a source index — the server's
    // resubmission-lineage key. A module or version target
    // has no source index; the field stays absent, which
    // the server's SubmissionReq reads as no lineage.
    if let CanonicalSubmissionTarget::Index { index_id, .. } = &submission.target {
        body["source_index_id"] = json!(index_id);
    }
    if !submission.folder_id.is_empty() {
        body["folder_id"] = json!(submission.folder_id);
    }
    let intro = submission.intro.trim();
    if !intro.is_empty() {
        body["intro"] = json!(intro);
    }
    let note = submission.note.trim();
    if !note.is_empty() {
        body["note"] = json!(note);
    }
    body
}

/// The wire shape of a submission package's file set:
/// content hash → base64 of the page package bytes — the
/// map `create_submission`'s exact-coverage check reads
/// (every manifest-named hash present, nothing undeclared
/// riding along).
pub(super) fn canonical_submission_files(files: &[(String, Vec<u8>)]) -> Value {
    let mut map = serde_json::Map::new();
    for (hash, bytes) in files {
        map.insert(hash.clone(), Value::String(crate::b64e(bytes)));
    }
    Value::Object(map)
}

/// The POST body for creating a canonical index (line G3):
/// the name, plus the folder landing when the index is filed
/// into a folder — nothing else. There is deliberately no
/// group and no scope on this body (ruling 2026-12-06
/// 11:00): a new index is a LOCAL object, born in the local
/// library only, and the local route files it under the
/// library's own default group; no visibility is derived
/// from anything the create carries. Sharing is a later,
/// explicit act — submit the index to the organization;
/// the scope is chosen at submission time (publish
/// retired, user ruling 2026-12-07 03:29).
pub(super) fn canonical_create_index_body(name: &str, folder_id: &str) -> Value {
    let mut body = json!({ "name": name });
    if !folder_id.is_empty() {
        body["folder_id"] = json!(folder_id);
    }
    body
}

/// Build the first-commit rows for a NEW index from prepared
/// picks (line G3): each item is one pick with its module's
/// version list and the landing language the pick's anchor
/// resolved to (the insert confirm's two per-pick reads,
/// prepared by the caller). The build is whole-order: a
/// version-slot collision INSIDE the selection, or a pick
/// that builds no row (no formal version, a draft named as a
/// fixed pin, no usable language), fails the entire creation
/// before anything is written — the slot keys are the
/// panel's own (`canonical_pick_slot`), the same keys the
/// core's commit check enforces (rulings 2026-12-06
/// 02:15/02:19), so face and core speak one language. An
/// empty selection builds an empty row set: the name-only
/// create.
pub(super) fn canonical_create_entries(
    prepared: &[(CanonicalPick, Vec<Value>, String)],
) -> Result<Vec<Value>, String> {
    let slots: Vec<(String, String)> = prepared
        .iter()
        .map(|(pick, _, _)| canonical_pick_slot(&pick.module_id, pick.version_id.as_deref()))
        .collect();
    if canonical_first_slot_collision(&[], &slots).is_some() {
        return Err("所选条目中有重复的版本槽：同一模块的保持最新、或同一版本，只能选一次".to_string());
    }
    let mut rows = Vec::with_capacity(prepared.len());
    for (pick, versions, language) in prepared {
        if language.is_empty() {
            return Err("所选版本没有可用语言".to_string());
        }
        let Some(row) = canonical_pick_entry(versions, pick.version_id.as_deref(), language) else {
            return Err("所选模块暂无正式版，或所选版本不可用".to_string());
        };
        rows.push(row);
    }
    Ok(rows)
}

/// One commit row built from a stored entry, verbatim: the
/// caller hands back exactly what it read, entry_id included.
pub(super) fn canonical_commit_row(entry: &Value) -> Value {
    json!({
        "version_id": s(entry, "version_id"),
        "language": s(entry, "language"),
        "policy_json": s(entry, "policy_json"),
        "entry_json": s(entry, "entry_json"),
    })
}

/// One stored entry in the history layer's shape (line G9):
/// the same four fields the commit row carries, as the core
/// struct the entry-set records hold.
pub(super) fn canonical_history_entry(
    entry: &Value,
) -> qimu_core::module_model::ModuleIndexEntry {
    qimu_core::module_model::ModuleIndexEntry {
        version_id: s(entry, "version_id"),
        language: s(entry, "language"),
        policy_json: s(entry, "policy_json"),
        entry_json: s(entry, "entry_json"),
    }
}

/// The clipboard form of one stored entry (line L4): the
/// whole commit row's fields, so a later paste can rebuild
/// the row verbatim (a move) or stripped of its identity (a
/// copy).
pub(super) fn canonical_clip_entry(entry: &Value) -> crate::page_ref_state::ClipEntry {
    crate::page_ref_state::ClipEntry {
        entry_id: canonical_entry_id(entry),
        module_id: canonical_entry_module_id(entry),
        version_id: s(entry, "version_id"),
        language: s(entry, "language"),
        policy_json: s(entry, "policy_json"),
        entry_json: s(entry, "entry_json"),
    }
}

/// A commit row for a COPIED entry: everything verbatim
/// except the payload's entry_id, which is removed — an
/// incoming ID is honoured only when the parent head holds
/// it, and a copy must be born with a fresh one (line O).
/// Parse-and-patch, never rebuild (line O's invariant).
pub(super) fn canonical_copied_entry_row(clip: &crate::page_ref_state::ClipEntry) -> Value {
    let mut payload: Value =
        serde_json::from_str(&clip.entry_json).unwrap_or_else(|_| json!({}));
    if let Some(object) = payload.as_object_mut() {
        object.remove("entry_id");
    }
    json!({
        "version_id": clip.version_id,
        "language": clip.language,
        "policy_json": clip.policy_json,
        "entry_json": payload.to_string(),
    })
}

/// A commit row for a MOVED entry: the stored row verbatim,
/// entry_id included. Inside the same index the core's
/// parent-head rule keeps the ID (the entry survives the
/// move); across indexes the same rule mints a fresh ID
/// there while the source entry is removed by the follow-up
/// commit.
pub(super) fn canonical_moved_entry_row(clip: &crate::page_ref_state::ClipEntry) -> Value {
    json!({
        "version_id": clip.version_id,
        "language": clip.language,
        "policy_json": clip.policy_json,
        "entry_json": clip.entry_json,
    })
}

/// The commit row a pasted version becomes (ruling
/// 2026-12-06 01:21): an entry that references the module
/// and pins the very version that was cut — policy locked,
/// unconditionally (the pick flow's landing rule does not
/// apply here; the user named this version). The payload
/// starts empty; the core stamps module/version/language
/// and a fresh entry_id into it at commit.
pub(super) fn canonical_version_paste_row(version_id: &str, language: &str) -> Value {
    json!({
        "version_id": version_id,
        "language": language,
        "policy_json": "{\"mode\":\"locked\"}",
        "entry_json": "{}",
    })
}

/// The landing language a pages read resolved to: the
/// response's `language` is the ACTUAL display language (the
/// requested preference walked through the base-language
/// chain), as opposed to any group the version merely carries
/// first in storage order (line L2 / audit G-11).
pub(super) fn canonical_landing_language(pages: Option<&Value>) -> String {
    pages.map(|p| s(p, "language")).unwrap_or_default()
}

/// Splice `new_rows` into `rows` at `at` (clamped to the
/// list), preserving the incoming order (SS5.1/SS7.1).
pub(super) fn canonical_spliced_rows(rows: &[Value], at: usize, new_rows: &[Value]) -> Vec<Value> {
    let at = at.min(rows.len());
    let mut out = Vec::with_capacity(rows.len() + new_rows.len());
    out.extend_from_slice(&rows[..at]);
    out.extend_from_slice(new_rows);
    out.extend_from_slice(&rows[at..]);
    out
}

/// The policy toggle (rulings 2026-12-05 16:10, 2026-12-06
/// 00:18): a follow-latest entry locks onto the version the
/// resolved read presents *in the current presentation
/// language* — what you see is what gets pinned. A locked entry
/// releases back to follow-latest with its stored anchor
/// untouched. The stored entry supplies identity and payload;
/// only the lock target comes from the resolved row.
pub(super) fn canonical_toggled_entry(stored: &Value, resolved: &Value) -> Value {
    let mut row = canonical_commit_row(stored);
    if canonical_policy_is_latest(&s(stored, "policy_json")) {
        let pinned = s(resolved, "version_id");
        row["version_id"] = json!(pinned);
        row["policy_json"] = json!("{\"mode\":\"locked\"}");
        row["entry_json"] = json!(canonical_patch_payload_version(&s(stored, "entry_json"), &pinned));
    } else {
        row["policy_json"] = json!("{\"mode\":\"latest\"}");
    }
    row
}

/// Why a card's policy toggle cannot be offered, when it
/// cannot (version-slot rulings 2026-12-06 02:15/02:19; the
/// pre-check line O2's report asked for): toggling rewrites the
/// entry into the module's OTHER slot kind — a follow-latest
/// entry locks onto the version its resolved read presents
/// (fixed:<presented>), a locked entry releases into the
/// module's latest slot. When a sibling entry already holds
/// that target slot, the core commit would refuse the whole
/// write, so the card greys the toggle out up front and names
/// the reason instead of letting the click fail after the
/// fact. This is presentation only — the core slot check in
/// `commit_index_entries` stays the final backstop. The entry
/// itself never blocks its own toggle: its current slot is the
/// other kind by construction, and it is excluded by ID
/// regardless.
pub(super) fn canonical_toggle_block_reason(
    stored_entries: &[Value],
    stored: &Value,
    resolved: &Value,
) -> Option<&'static str> {
    let target = canonical_stored_entry_slot(&canonical_toggled_entry(stored, resolved));
    let own_id = canonical_entry_id(stored);
    let held = stored_entries
        .iter()
        .filter(|e| canonical_entry_id(e) != own_id)
        .any(|e| canonical_stored_entry_slot(e) == target);
    if !held {
        return None;
    }
    if target.1 == "latest" {
        Some("该模块已有一条保持最新条目")
    } else {
        Some("该版本已在本索引中")
    }
}

/// The module's latest active formal version ID: the greatest
/// version number among the formal rows of a module detail read
/// (trashed and consumed rows never reach the listing).
pub(super) fn canonical_latest_formal(versions: &[Value]) -> Option<String> {
    versions
        .iter()
        .filter(|v| s(v, "kind") == "formal")
        .max_by_key(|v| semver_key(&s(v, "number")))
        .map(|v| s(v, "id"))
}

/// The landing rule for an entry that newly joins an index or
/// changes module/version (rulings 2026-12-04 23:28/23:30):
/// landing on the module's latest formal version builds a
/// follow-latest entry; landing anywhere older pins that
/// version. Drafts are never a landing (fixed-purity, ruling
/// 2026-12-06 00:12), so a draft choice yields None.
pub(super) fn canonical_landing_entry(
    versions: &[Value],
    chosen_version_id: &str,
    language: &str,
) -> Option<Value> {
    let chosen = versions.iter().find(|v| s(v, "id") == chosen_version_id)?;
    if s(chosen, "kind") != "formal" {
        return None;
    }
    let latest = canonical_latest_formal(versions)?;
    let policy = if latest == chosen_version_id {
        "{\"mode\":\"latest\"}"
    } else {
        "{\"mode\":\"locked\"}"
    };
    Some(json!({
        "version_id": chosen_version_id,
        "language": language,
        "policy_json": policy,
        "entry_json": "{}",
    }))
}

/// The commit row for one insert-panel pick, built from the
/// strategy the user EXPLICITLY chose in the panel's second
/// stage (ruling 2026-12-06 03:26) — deliberately not the
/// landing rule of `canonical_landing_entry`: a fixed pick
/// naming the module's current latest formal still pins that
/// version (a locked row), because the user asked for the
/// fixed slot, and the latest slot is a different slot that
/// may coexist with it. A latest pick anchors on the latest
/// formal with a follow-latest policy. Drafts are never a
/// fixed pick (fixed-purity): they yield None, as does an
/// unknown version ID.
pub(super) fn canonical_pick_entry(
    versions: &[Value],
    version_id: Option<&str>,
    language: &str,
) -> Option<Value> {
    match version_id {
        None => {
            let latest = canonical_latest_formal(versions)?;
            Some(json!({
                "version_id": latest,
                "language": language,
                "policy_json": "{\"mode\":\"latest\"}",
                "entry_json": "{}",
            }))
        }
        Some(version_id) => {
            let chosen = versions.iter().find(|v| s(v, "id") == version_id)?;
            if s(chosen, "kind") != "formal" {
                return None;
            }
            Some(json!({
                "version_id": version_id,
                "language": language,
                "policy_json": "{\"mode\":\"locked\"}",
                "entry_json": "{}",
            }))
        }
    }
}

/// The strategy a module starts with when its name is picked
/// (ruling 2026-12-06 03:26: latest by default, keeping the
/// panel's established habit): the follow-latest strategy
/// while the module's latest slot is free; when that slot is
/// taken, the newest formal whose fixed slot is still free;
/// None when the module has no free slot (or no formal at
/// all) — the name click then changes nothing, and every
/// option under the module renders greyed with its reason.
pub(super) fn canonical_pick_default(
    taken: &[(String, String)],
    module_id: &str,
    versions: &[Value],
) -> Option<Option<String>> {
    if canonical_pick_block_reason(taken, module_id, None).is_none()
        && canonical_latest_formal(versions).is_some()
    {
        return Some(None);
    }
    versions
        .iter()
        .filter(|v| s(v, "kind") == "formal")
        .filter(|v| canonical_pick_block_reason(taken, module_id, Some(&s(v, "id"))).is_none())
        .max_by_key(|v| semver_key(&s(v, "number")))
        .map(|v| Some(s(v, "id")))
}

/// One shared missing-translation predicate (ruling 2026-12-06
/// 00:19): the resolved read landed in a language other than
/// the presentation language — whether the pinned version lacks
/// the language or no version carries it at all, the card wears
/// the same single mark.
pub(super) fn canonical_missing_translation(resolved: &Value, presentation_language: &str) -> bool {
    let want = presentation_language.trim().to_ascii_lowercase();
    if want.is_empty() {
        return false;
    }
    let landed = s(resolved, "language").trim().to_ascii_lowercase();
    !landed.is_empty() && landed != want
}

/// Pair stored entries with their resolved counterparts by
/// entry_id (position is only a fallback for rows that carry no
/// ID). The working face renders the resolved row and commits
/// from the stored row; the pair is the unit of the card.
pub(super) fn canonical_pair_entries(stored: &[Value], resolved: &[Value]) -> Vec<(Value, Value)> {
    let mut used = vec![false; resolved.len()];
    let mut pairs = Vec::with_capacity(stored.len());
    for (i, stored_entry) in stored.iter().enumerate() {
        let id = canonical_entry_id(stored_entry);
        let mut pick = None;
        if !id.is_empty() {
            for (j, resolved_entry) in resolved.iter().enumerate() {
                if !used[j] && canonical_entry_id(resolved_entry) == id {
                    pick = Some(j);
                    break;
                }
            }
        }
        let pick = pick.or_else(|| {
            if i < resolved.len() && !used[i] {
                Some(i)
            } else {
                (0..resolved.len()).find(|&j| !used[j])
            }
        });
        match pick {
            Some(j) => {
                used[j] = true;
                pairs.push((stored_entry.clone(), resolved[j].clone()));
            }
            None => pairs.push((stored_entry.clone(), stored_entry.clone())),
        }
    }
    pairs
}

// ---------------------------------------------------------------------------
// Activation target semantics (spec SS3.2/SS3.3/SS3.5, SS5)
// ---------------------------------------------------------------------------

/// This face's list identity in the shared state layer: the
/// index workspace's entry list for one branch.
pub(super) fn canonical_list_id_for(index_id: &str, branch: &str) -> crate::page_ref_state::ListId {
    crate::page_ref_state::ListId::new(
        crate::page_ref_state::WorkspaceKind::Index,
        format!("{index_id}#{branch}"),
    )
}

/// Where a paste into this list would land, composed from the
/// shared layer's paste plan (spec SS5) and anchor resolution
/// (SS3.4, copy side): the seam's resolved position, or right
/// after the active card. No target — or a target belonging to
/// another list — yields None, and the paste fails: never a
/// default append to the end. Position only; executing the
/// paste is the operation service's job (service seam below).
pub(super) fn canonical_paste_position(
    entries: &[Value],
    target: &crate::page_ref_state::ActivationTarget,
    list: &crate::page_ref_state::ListId,
) -> Option<usize> {
    use crate::page_ref_state::{AnchorResolution, PasteTargetPlan};
    match crate::page_ref_state::resolve_paste_target(target, crate::page_ref_state::WorkspaceKind::Index) {
        PasteTargetPlan::NoTarget => None,
        PasteTargetPlan::AtSeam { anchor, .. } => {
            if anchor.list != *list {
                return None;
            }
            let ids: Vec<String> = entries.iter().map(canonical_entry_id).collect();
            match anchor.resolve_for_copy(&ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => Some(at),
                AnchorResolution::Invalid => None,
            }
        }
        PasteTargetPlan::AfterCard { card, .. } => {
            if card.list != *list {
                return None;
            }
            entries
                .iter()
                .position(|e| canonical_entry_id(e) == card.reference_id)
                .map(|p| p + 1)
        }
    }
}

// ---------------------------------------------------------------------------
// Folder sections of the index list (line DF3, gap G1)
// ---------------------------------------------------------------------------

/// One folder section of the canonical index list: the
/// shared group header's data (the folder's ancestor-chain
/// label, its note slot, its tree depth) over the section's
/// index rows. The pseudo sections mirror the legacy
/// wall's: the folder-less bucket (key "__root__", label
/// 「根目录」) and a bucket whose folder is gone (label
/// 「未分类」) carry no note slot — `note: None` is also
/// what marks a section as having no real folder behind
/// it, so the empty-folder placeholder never paints for
/// them.
pub(super) struct CanonicalIndexSection {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) note: Option<String>,
    pub(super) depth: usize,
    pub(super) rows: Vec<Value>,
}

/// The folder set a filter anchor displays (the dual-state
/// caliber, user ruling 2026-12-04): the anchor's whole
/// subtree in the index scope — the folder itself plus
/// every descendant — with each folder still sectioned
/// separately downstream. The Some("") 未分类 anchor yields
/// just the empty id, so folder-less indexes alone pass.
/// An anchor whose folder has left the table degrades to
/// the singleton set. The legacy wall computes the same
/// set off the App (index_selection_folder_set); this is
/// its pure form over the folder table, for this face.
pub(super) fn canonical_folder_subtree(
    folders: &[Value],
    anchor: &str,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    set.insert(anchor.to_string());
    if anchor.is_empty() {
        // 未分类: the sentinel names the folder-less bucket
        // only — top-level folders carry parent_id "" too
        // and are NOT its children.
        return set;
    }
    let mut frontier = vec![anchor.to_string()];
    while let Some(parent) = frontier.pop() {
        for f in folders
            .iter()
            .filter(|f| s(f, "scope") == "index" && s(f, "parent_id") == parent)
        {
            let id = s(f, "id");
            if set.insert(id.clone()) {
                frontier.push(id);
            }
        }
    }
    set
}

/// Section order ranks over the folder table (the legacy
/// partition's derivation, mirrored): index-scope folders
/// in a stable `sort` order, walked depth-first down the
/// parent chain; a folder the walk never reaches (a cyclic
/// or orphaned parent chain) keeps its sorted place at the
/// end.
fn canonical_folder_rank(folders: &[Value]) -> std::collections::HashMap<String, usize> {
    let mut scoped: Vec<&Value> = folders
        .iter()
        .filter(|f| s(f, "scope") == "index")
        .collect();
    scoped.sort_by_key(|f| i(f, "sort"));
    fn walk(folders: &[&Value], parent: &str, out: &mut Vec<String>) {
        for f in folders {
            if s(f, "parent_id") == parent {
                out.push(s(f, "id"));
                let id = s(f, "id");
                walk(folders, &id, out);
            }
        }
    }
    let mut order: Vec<String> = Vec::new();
    walk(&scoped, "", &mut order);
    for f in &scoped {
        let id = s(f, "id");
        if !order.contains(&id) {
            order.push(id);
        }
    }
    order
        .iter()
        .enumerate()
        .map(|(at, id)| (id.clone(), at))
        .collect()
}

/// Group canonical indexes into folder sections for the
/// list (line DF3, gap G1): the legacy wall's partition
/// caliber (index_controls::partition_overview_indexes)
/// carried to this face's rows — the header label / note /
/// depth come from that module's shared helpers, so the
/// two walls cannot drift apart on the header's field
/// caliber. The differences are this model's own: no
/// lifecycle split (a canonical index has no history
/// state) and no overview-controls filtering (this face
/// has no scope / status / search controls); the only
/// admission is `visible`, the filter anchor's subtree set
/// (None admits every folder). An admitted real folder
/// with no index under it still heads a section — empty
/// folders show their group header (user ruling
/// 2026-12-05, the #30 caliber) — and the render hangs
/// the empty-folder placeholder under it. Within a
/// section: the folder's main index first, then seat order
/// (canonical rows carry no seat, so the incoming list
/// order stands) — exactly the legacy sort key. Sections
/// open with the folder-less bucket (the sidebar tree's
/// 未分类 seat — user ruling 2026-12-12), then follow the
/// folder tree; a dangling-folder bucket sits after every
/// known folder.
pub(super) fn canonical_index_sections(
    indexes: &[Value],
    folders: &[Value],
    priority: &[String],
    visible: Option<&std::collections::HashSet<String>>,
) -> Vec<CanonicalIndexSection> {
    let main_pairs = index_controls::main_index_pairs(folders);
    let mut buckets: Vec<(String, String, Vec<Value>)> = Vec::new();
    // Bucket lookup by key, and the section label — the
    // folder's ancestor chain — computed only when a
    // bucket is created, once per distinct folder.
    let mut bucket_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for item in indexes.iter() {
        let folder_id = s(item, "folder_id");
        if let Some(set) = visible {
            if !set.contains(&folder_id) {
                continue;
            }
        }
        let key = if folder_id.is_empty() {
            "__root__".to_string()
        } else {
            folder_id.clone()
        };
        if let Some(&at) = bucket_at.get(&key) {
            buckets[at].2.push(item.clone());
        } else {
            // A bucket whose folder is gone from the table
            // keeps the standing 「未分类」 name.
            let label = if folder_id.is_empty() {
                "根目录".to_string()
            } else {
                match folders.iter().find(|f| s(f, "id") == folder_id) {
                    Some(f) => index_controls::folder_chain_label(folders, f, priority),
                    None => "未分类".to_string(),
                }
            };
            bucket_at.insert(key.clone(), buckets.len());
            buckets.push((key, label, vec![item.clone()]));
        }
    }
    let mut sections: Vec<CanonicalIndexSection> = Vec::new();
    for (key, label, mut rows) in buckets {
        rows.sort_by_key(|item| {
            let id = s(item, "id");
            let fid = s(item, "folder_id");
            let seat = i(item, "seat");
            (!main_pairs.contains(&(fid, id)), seat == 0, seat)
        });
        let (note, depth) = index_controls::section_header_extras(folders, &key);
        sections.push(CanonicalIndexSection {
            key,
            label,
            note,
            depth,
            rows,
        });
    }
    // Empty folders still head a section (see the doc
    // above): every admitted index folder no index
    // bucketed under joins as a header-only section; the
    // rank sort below files it into tree order like any
    // other section.
    for f in folders.iter().filter(|f| s(f, "scope") == "index") {
        let id = s(f, "id");
        if id.is_empty() || bucket_at.contains_key(&id) {
            continue;
        }
        if let Some(set) = visible {
            if !set.contains(&id) {
                continue;
            }
        }
        let (note, depth) = index_controls::section_header_extras(folders, &id);
        sections.push(CanonicalIndexSection {
            label: index_controls::folder_chain_label(folders, f, priority),
            note,
            depth,
            rows: Vec::new(),
            key: id,
        });
    }
    let rank = canonical_folder_rank(folders);
    // The folder-less bucket heads the wall, mirroring the
    // sidebar tree （全部 / 未分类 above the user's own
    // folders — user ruling 2026-12-12); real folders
    // follow in tree order, a dangling-folder bucket last.
    sections.sort_by_key(|sec| match rank.get(&sec.key) {
        Some(&at) => (1usize, at),
        None if sec.key == "__root__" => (0, 0),
        None => (2, 0),
    });
    sections
}

/// The wall drag's reseat arithmetic (line WJ), pure: the
/// dragged batch seats in front of `before` inside its
/// home folder group (None appends to the group) — the
/// legacy overview's no-op simulation, carried to this
/// face. Returns the group's FULL new order, or None when
/// the drop changes nothing (a drop that changes nothing
/// makes no call) or when the seam names a dragged card
/// itself. `group` is the home group's index ids in
/// display order.
pub(super) fn canonical_wall_reseat_order(
    group: &[String],
    dragged: &[String],
    before: Option<&str>,
) -> Option<Vec<String>> {
    if let Some(b) = before {
        if dragged.iter().any(|id| id == b) {
            return None;
        }
    }
    let mut next: Vec<String> = group
        .iter()
        .filter(|id| !dragged.contains(id))
        .cloned()
        .collect();
    let at = match before {
        Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
        None => next.len(),
    };
    for (k, id) in dragged.iter().enumerate() {
        next.insert(at + k, id.clone());
    }
    if next == group {
        None
    } else {
        Some(next)
    }
}

/// Splice a presented subset's new order back into its
/// folder group's full display order (line XW): the wall
/// drag's reseat arithmetic runs over the cards the wall
/// presents, and while the toolbar search narrows the
/// wall that set is a subset of the group — but the
/// reseat route takes the group's FULL order (a partial
/// write would leave the unpresented indexes holding
/// seats the presented ones were just renumbered onto).
/// The presented ids, in their new order, take the slots
/// the presented ids held in the full order; every other
/// id keeps its slot. `presented` must be a permutation
/// of the presented ids within `full` (the resolve's
/// group is drawn from the same partition).
pub(super) fn canonical_wall_splice_order(full: &[String], presented: &[String]) -> Vec<String> {
    let presented_set: std::collections::HashSet<&String> = presented.iter().collect();
    let mut next = presented.iter();
    full.iter()
        .map(|id| {
            if presented_set.contains(id) {
                next.next().unwrap_or(id).clone()
            } else {
                id.clone()
            }
        })
        .collect()
}

/// The entry drag's target seam (line WJ), pure: the
/// first card whose vertical center the pointer has not
/// passed; past the last card, the trailing seam. Seam
/// indices are pre-move coordinates — seam k sits in
/// front of card k — the same convention the painted
/// seams and MoveEntryTo speak.
pub(super) fn canonical_entry_drag_target(
    card_rects: &[(usize, egui::Rect)],
    pos: egui::Pos2,
) -> usize {
    for (idx, r) in card_rects {
        if pos.y < r.center().y {
            return *idx;
        }
    }
    card_rects.len()
}

/// The original detail page's backbar button form (line YD):
/// 12.5px text, corner radius 5, 26px tall — the pill the
/// face tabs and the backbar's far-right seats are built
/// from. Active paints ACCENT with white text; inactive is
/// transparent with weak text. Returns true on click.
pub(super) fn canonical_pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(if active {
        egui::Color32::WHITE
    } else {
        palette_color(TEXT_WEAK)
    }))
    .fill(if active {
        ACCENT
    } else {
        egui::Color32::TRANSPARENT
    })
    .corner_radius(5)
    .min_size(egui::vec2(0.0, 26.0));
    ui.add(btn).clicked()
}

/// One C28 mainline dot (prototype `.rg-dot`, line YZ2): a
/// 14px node — the node's color as a 4px-radius core, a 3px
/// panel ring (stroke radius 5.5), and a 2px halo in the
/// node's own color (stroke radius 8). `panel` is the
/// surrounding fill the ring must cut against.
fn paint_repo_dot(
    ui: &mut egui::Ui,
    center: egui::Pos2,
    color: egui::Color32,
    panel: egui::Color32,
) {
    let painter = ui.painter();
    painter.circle_filled(center, 4.0, color);
    painter.circle_stroke(center, 5.5, egui::Stroke::new(3.0, panel));
    painter.circle_stroke(center, 8.0, egui::Stroke::new(2.0, color));
}

/// One C28 mainline node (prototype `.rg-node` + `.rg-tag`,
/// line YZ2): a 14px dot on top, the tag pill below (11px
/// 800 ink-on-TEXT_MAIN pill, 15px tall), the column at
/// least 56 wide. Returns the column rect so the caller can
/// paint the link and wire the click.
fn paint_repo_node(
    ui: &mut egui::Ui,
    name: &str,
    dot_color: egui::Color32,
    panel: egui::Color32,
) -> egui::Rect {
    let tag_font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let tag_w = ui
        .painter()
        .layout_no_wrap(name.to_string(), tag_font, panel)
        .size()
        .x
        + 14.0;
    let col_w = tag_w.max(56.0);
    let col_rect = ui
        .allocate_exact_size(egui::vec2(col_w, 33.0), egui::Sense::hover())
        .0;
    let dot_center = egui::pos2(col_rect.center().x, col_rect.top() + 7.0);
    paint_repo_dot(ui, dot_center, dot_color, panel);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
            egui::pos2(col_rect.left(), col_rect.top() + 18.0),
            egui::vec2(col_w, 15.0),
        )),
        |ui| {
            ui.horizontal_centered(|ui| {
                chip_h(ui, name, panel, TEXT_MAIN, 15.0);
            });
        },
    );
    col_rect
}

// ---------------------------------------------------------------------------
// The surface
// ---------------------------------------------------------------------------

/// One entry card's precomputed render data: the working face
/// renders from locals and collects actions, so no call happens
/// inside an egui closure.
struct CanonicalCardData {
    stored: Value,
    resolved: Value,
    module_id: String,
    module_name: String,
    version_number: String,
    /// The resolved module version's id — the rich card's
    /// cover and page tiles key on it through the canonical
    /// thumbnail channel (line UA / line UE).
    resolved_version_id: String,
    page_count: usize,
    missing_translation: bool,
    is_latest: bool,
    /// The entry module's formal versions as (id, number),
    /// newest first — the version quick strip's feed (line
    /// YD: the original entry card's strip, seated on the
    /// canonical switchable set: formals only, because a
    /// strip pick lands through ChangeVersion and a draft
    /// can never be a landing, fixed-purity ruling
    /// 2026-12-06 00:12).
    strip_versions: Vec<(String, String)>,
}

/// Which sub-face the #20.1.1 workspace shows (user report
/// 2026-12-11: the header tabs looked like one page). The
/// six tabs ARE separate faces — 条目图墙 the editable
/// working wall, 提交图 this index's submission ledger,
/// 历史版本 the branch commit list and its read-only
/// snapshot, 钉板 the frozen pin set, 导出记录 the export
/// ledger, 派生关系 the lineage ledger — but three of
/// them render entry-card walls, so without a face title
/// they read as the same page. The dispatch is this one
/// pure function of the face state (the header's active
/// pill and the body below read the same verdict). The
/// face heads added then to tell the tabs apart were all
/// removed again (user ruling 2026-12-12: 全部都移除） —
/// the active pill alone names the face.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CanonicalDetailFace {
    Work,
    Submissions,
    History,
    Compare,
    Pins,
    Exports,
    Lineage,
    Merge,
}

pub(super) fn canonical_detail_face(
    pins_open: bool,
    compare_open: bool,
    history_open: bool,
    submissions_open: bool,
    exports_open: bool,
    lineage_open: bool,
    merge_open: bool,
) -> CanonicalDetailFace {
    if pins_open {
        CanonicalDetailFace::Pins
    } else if compare_open && history_open {
        CanonicalDetailFace::Compare
    } else if history_open {
        CanonicalDetailFace::History
    } else if submissions_open {
        CanonicalDetailFace::Submissions
    } else if exports_open {
        CanonicalDetailFace::Exports
    } else if lineage_open {
        CanonicalDetailFace::Lineage
    } else if merge_open {
        CanonicalDetailFace::Merge
    } else {
        CanonicalDetailFace::Work
    }
}

pub(super) enum CanonicalAction {
    SelectIndex(String),
    /// A wall card's single click (user ruling
    /// 2026-12-06 21:42): select the index on the wall
    /// without opening it — the drill opens on the
    /// card's double click (SelectIndex) alone.
    WallSelectIndex(String),
    OpenWorkFace,
    OpenHistoryList,
    OpenPinsFace,
    /// Open the submissions face (line YQ): this index's
    /// records in the new submission system — the restored
    /// 提交图 tab on canonical data.
    OpenSubmissionsFace,
    /// Open the export ledger face (line YQ): the restored
    /// 导出记录 tab, reading the canonical export ledger.
    OpenExportsFace,
    /// Open the lineage face (line YQ): the restored
    /// 派生关系 tab, reading the canonical lineage ledger.
    OpenLineageFace,
    /// Open the branch-merge face (line YU): pick a source
    /// branch, read its three-way merge plan against the
    /// working branch, rule on the conflicts, land the
    /// merge as one commit.
    OpenMergeFace,
    /// Choose the merge face's source branch and load its
    /// plan (line YU).
    MergePickSource(String),
    /// Record one conflict ruling on the merge face
    /// (line YU): "target" / "source" / "drop".
    MergeResolve {
        entry_id: String,
        choice: String,
    },
    /// Land the merge with the recorded rulings (line YU).
    MergeExecute,
    /// The header's 重选页面: open the global re-pick
    /// session on the #30 wall (user rulings 2026-12-04
    /// 23:28 / 2026-12-11) — every entry module seeded
    /// active, plain clicks toggle, a double click
    /// drills into #31 to choose the module's version,
    /// and the bar's confirm makes the entry set exactly
    /// the final picks. Not the seam insert （页面库选择并
    /// 插入， where held modules grey out) and not the
    /// entry card's 模块更换 replacement.
    RePickEntry,
    /// Pick or unpick one commit for the history face's
    /// two-commit comparison (line YV).
    ToggleComparePick(String),
    /// Open the comparison of the two picked commits
    /// (line YV), ordered by commit time.
    OpenCompare,
    /// Close the comparison, back to the commit list
    /// (line YV).
    CloseCompare,
    ActivateSeam {
        before: Option<String>,
        after: Option<String>,
    },
    ActivateCard(String),
    ClearTarget,
    TogglePolicy(usize),
    MoveEntry(usize, bool),
    /// The entry drag's landing (line WJ): move the entry
    /// at `from` to the insertion seam `to` (pre-move
    /// coordinates, the deck_move_page convention), through
    /// the same full-order commit + history record the
    /// ↑/↓ buttons land through.
    MoveEntryTo(usize, usize),
    /// The wall drag's reseat (line WJ): the dragged
    /// folder group's FULL new order, computed by the
    /// resolve from the display order and the drop seam;
    /// the apply calls the reseat route, which numbers the
    /// group's seats by position in one transaction.
    ReseatIndexes(Vec<String>),
    DeleteEntry(usize),
    OpenReplace(String),
    OpenVersion(String),
    CopyEntry(String),
    CutEntry(String),
    Paste,
    OpenPick,
    /// The seam strip's 插入 PPT 文件 (line ZA): pick a
    /// PPT file, run it through the standing import funnel
    /// (which lands new modules), and insert the landed
    /// modules at this seam when the import's terminal
    /// beat lands — a composition of the two standing
    /// capabilities (the import funnel + ConfirmPick),
    /// with no road of its own.
    ImportPptAtSeam,
    ConfirmPick,
    ChangeVersion {
        entry_id: String,
        version_id: String,
    },
    OpenHistory(String),
    PublishPins(String),
    ClearPins,
    /// Confirm the open submission dialog: build the
    /// format-2 package from the local library and POST it
    /// to the server's submission door.
    ConfirmSubmission,
    /// Close the submission dialog without submitting.
    CancelSubmission,
    /// Open one index-level management dialog (rename /
    /// note / move folder / delete, line DF4 gap G4) for the
    /// named index, snapshotting its stored fields.
    OpenIndexManage {
        index_id: String,
        kind: CanonicalIndexManageKind,
    },
    /// Confirm the open rename / note dialog: one PUT with
    /// the dialog's full (name, folder_id, note) triple.
    ConfirmIndexManage,
    /// Move the dialog's index into the named folder (the
    /// move dialog's pick IS the write).
    MoveIndexToFolder(String),
    /// Confirm the open delete dialog: the hard DELETE.
    ConfirmDeleteIndex,
    CancelIndexManage,
    /// Switch the workspace's working branch (line YT):
    /// the header branch menu's pick of another branch.
    /// The workspace falls back to the working face on the
    /// branch it enters.
    SwitchBranch(String),
    /// Open the new-branch dialog (line YT), snapshotting
    /// the branch names the header just read (the confirm's
    /// duplicate check reads the snapshot; the open index
    /// and the fork source are read from the standing
    /// state when this applies).
    OpenBranchCreate {
        existing: Vec<String>,
    },
    /// Confirm the new-branch dialog: create the branch
    /// from the snapshot's fork source and switch the
    /// workspace onto it.
    ConfirmBranchCreate,
    /// Dismiss the new-branch dialog without creating.
    CancelBranchCreate,
}

impl App {
    pub(super) fn canonical_list_id(&self) -> crate::page_ref_state::ListId {
        canonical_list_id_for(
            &self.index.canonical_selected_id.clone().unwrap_or_default(),
            &self.index.canonical_branch,
        )
    }

    /// The language a newly created entry for `version_id`
    /// lands in (spec SS6; line L2 / audit G-11): the version's
    /// ACTUAL display language — the global content-language
    /// preference resolved through the base-language chain by
    /// the pages read. Empty when the preference chain resolves
    /// to no group of this version at all; callers then fall
    /// back to the version's first group as the creation record.
    pub(super) fn canonical_resolved_landing_language(&mut self, version_id: &str) -> String {
        let pref = self.pref_lang();
        if pref.is_empty() || version_id.is_empty() {
            return String::new();
        }
        let resp = self
            .call_work(
                "GET",
                &format!("/v1/module-versions/{version_id}/pages?language={pref}"),
                None,
            )
            .ok();
        canonical_landing_language(resp.as_ref())
    }

    /// Commit a full stored-entry set through the canonical
    /// commit door. Rows are built from stored entries verbatim
    /// (entry IDs ride along; the core keeps or mints them).
    pub(super) fn canonical_commit_entries(&mut self, index_id: &str, rows: Vec<Value>, message: &str) -> bool {
        let branch = self.index.canonical_branch.clone();
        let body = json!({ "message": message, "entries": rows });
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
            Some(body),
        ) {
            Ok(_) => {
                self.msg = "已提交".to_string();
                true
            }
            Err(e) => {
                self.msg = format!("提交失败：{e}");
                false
            }
        }
    }

    /// The 重选页面 finish (user rulings 2026-12-04
    /// 23:28 / 2026-12-11): commit the seed index's entry
    /// set to EXACTLY the session's final picks, in pick
    /// order (the bar's reorder is the order). A pick
    /// whose slot a current stored entry still holds is
    /// that entry surviving — its row goes back verbatim,
    /// entry_id and policy untouched （未下钻的存活条目
    /// 原样保留）. Every other pick is newly joining (a
    /// wall toggle, or a #31 drill's chosen version) and
    /// lands by the landing rule: the module's latest
    /// formal builds a follow-latest entry, an older
    /// formal pins — so a drill that confirms the latest
    /// version returns to #30 as a latest pick, never a
    /// fixed pin of the newest number. Dropped picks
    /// simply leave the set. The build is whole-order: a
    /// slot collision inside the final set, or a pick
    /// with no formal version / no usable language,
    /// refuses the whole confirm with nothing written
    /// and the session standing for correction.
    pub(super) fn canonical_reselect_finish(&mut self) -> bool {
        let Some(session) = self.build_index.clone() else {
            return false;
        };
        let Some(seed) = session.reselect.clone() else {
            return false;
        };
        let before = self.canonical_stored_entries_on(&seed.index_id, &seed.branch);
        let mut used = vec![false; before.len()];
        let mut rows: Vec<Value> = Vec::with_capacity(session.picks.len());
        let mut slots: Vec<(String, String)> = Vec::with_capacity(session.picks.len());
        for pick in &session.picks {
            let slot = canonical_pick_slot(&pick.module_id, pick.version_id.as_deref());
            let surviving = before.iter().enumerate().find(|(i, entry)| {
                !used[*i] && canonical_stored_entry_slot(entry) == slot
            });
            if let Some((i, entry)) = surviving {
                used[i] = true;
                slots.push(slot);
                rows.push(canonical_commit_row(entry));
                continue;
            }
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let chosen = match &pick.version_id {
                Some(version_id) => Some(version_id.clone()),
                None => canonical_latest_formal(&versions),
            };
            let Some(chosen) = chosen else {
                self.msg = "重选失败：所选模块暂无正式版".to_string();
                return false;
            };
            let mut language = self.canonical_resolved_landing_language(&chosen);
            if language.is_empty() {
                language = self
                    .call_work("GET", &format!("/v1/module-versions/{chosen}"), None)
                    .ok()
                    .and_then(|v| {
                        v.get("languages")
                            .and_then(Value::as_array)
                            .and_then(|ls| ls.first())
                            .map(|l| s(l, "language"))
                    })
                    .unwrap_or_default();
            }
            let Some(row) = canonical_landing_entry(&versions, &chosen, &language) else {
                self.msg = "重选失败：所选版本不可用或没有可用语言".to_string();
                return false;
            };
            slots.push(canonical_entry_slot(&pick.module_id, &chosen, &s(&row, "policy_json")));
            rows.push(row);
        }
        if canonical_first_slot_collision(&[], &slots).is_some() {
            self.msg =
                "重选失败：所选条目中有重复的版本槽（同一模块的保持最新、或同一版本，只能选一次）"
                    .to_string();
            return false;
        }
        let count = rows.len();
        if !self.canonical_commit_entries_on(&seed.index_id, &seed.branch, rows, "重选页面") {
            return false;
        }
        let after = self.canonical_stored_entries_on(&seed.index_id, &seed.branch);
        self.canonical_record_entry_history(vec![(
            seed.index_id.clone(),
            seed.branch.clone(),
            before,
            after,
        )]);
        self.msg = format!("已重选页面：索引现有 {count} 条");
        true
    }

    /// THE create-an-index write path (operation-layer
    /// rule: same end effect, one implementation): its
    /// caller is the build session's finish (line XN-1);
    /// the one-step create dialog's confirm ran this same
    /// road until line XN-4 retired that face. The name is the
    /// caller's already-validated draft; `picks` are
    /// prepared one by one BEFORE any write — the module's
    /// versions, then the landing language the pick's
    /// anchor version resolves to (the global preference
    /// through the base-language chain; the version's
    /// first group only when the chain resolves to no
    /// group at all) — and the pure build then validates
    /// the WHOLE selection at once: a slot collision
    /// inside it, or a pick that builds no row, fails the
    /// creation with nothing written anywhere.
    ///
    /// The create itself carries name + folder landing
    /// only — no group, no scope (ruling 2026-12-06
    /// 11:00). The local dispatch answers it in the local
    /// library; with the library closed the seat refuses
    /// it in local words. It never lands on a server.
    ///
    /// Returns true when the index stands created (the
    /// caller then retires its own draft state); a first
    /// commit that fails after the create still returns
    /// true — the empty index stands locally and can be
    /// filled from its own face, and the message says
    /// exactly that.
    pub(super) fn canonical_perform_create_index(
        &mut self,
        name: &str,
        folder: &str,
        picks: &[CanonicalPick],
    ) -> bool {
        let mut prepared: Vec<(CanonicalPick, Vec<Value>, String)> =
            Vec::with_capacity(picks.len());
        for pick in picks {
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let anchor = match &pick.version_id {
                Some(version_id) => Some(version_id.clone()),
                None => canonical_latest_formal(&versions),
            };
            let mut language = anchor
                .as_deref()
                .map(|a| self.canonical_resolved_landing_language(a))
                .unwrap_or_default();
            if language.is_empty() {
                if let Some(anchor) = &anchor {
                    language = self
                        .call_work("GET", &format!("/v1/module-versions/{anchor}"), None)
                        .ok()
                        .and_then(|v| {
                            v.get("languages")
                                .and_then(Value::as_array)
                                .and_then(|ls| ls.first())
                                .map(|l| s(l, "language"))
                        })
                        .unwrap_or_default();
                }
            }
            prepared.push((pick.clone(), versions, language));
        }
        let rows = match canonical_create_entries(&prepared) {
            Ok(rows) => rows,
            Err(e) => {
                self.msg = format!("创建失败：{e}");
                return false;
            }
        };
        let body = canonical_create_index_body(name, folder);
        match self.call_work("POST", "/v1/module-indexes", Some(body)) {
            Ok(v) => {
                let id = v.get("index").map(|ix| s(ix, "id")).unwrap_or_default();
                if id.is_empty() {
                    self.msg = "索引已创建".to_string();
                    return true;
                }
                self.index.canonical_wall_selected_id = Some(id.clone());
                self.index.canonical_selected_id = Some(id.clone());
                // A fresh index has main alone (line YT): it
                // opens on main whatever branch a previous
                // workspace left standing.
                self.index.canonical_branch = "main".to_string();
                self.page_ref.target.leave_workspace();
                if rows.is_empty() {
                    self.msg = "索引已创建".to_string();
                } else if self.canonical_commit_entries(&id, rows, "创建索引") {
                    self.msg = "索引已创建".to_string();
                } else {
                    // The create landed; only the first
                    // commit failed. The empty index stands
                    // locally and can be filled from its own
                    // face — say exactly that (the commit
                    // helper already named the failure; this
                    // is the state it left behind).
                    self.msg = "索引已创建（暂无条目）：条目提交失败，可在索引中继续添加".to_string();
                }
                true
            }
            Err(e) => {
                self.msg = format!("创建索引失败：{e}");
                false
            }
        }
    }

    /// The stored entries of one branch head, read without
    /// this face's presentation-language shaping (the plain
    /// branch GET the cross-index move's source verification
    /// already uses). After a commit this is the head as it
    /// actually landed — the entry IDs the core minted are in
    /// it — which is what a history record must carry. The
    /// template copy reads a template's main head through
    /// this same door (line YW, index/template.rs).
    pub(super) fn canonical_stored_entries_on(
        &mut self,
        index_id: &str,
        branch: &str,
    ) -> Vec<Value> {
        let head = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches/{branch}"),
                None,
            )
            .ok();
        head.as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    }

    /// Record one landed entry operation in the app-level
    /// history (line G9): `changes` are (index, branch, before
    /// rows, after rows) in stored-entry shape, the after rows
    /// re-read from the head as committed. One call per user
    /// operation — a cross-index move passes both sets and
    /// becomes ONE history entry on the shared stack, next to
    /// the page-reference records; there is no second history.
    /// A change whose before equals its after is not recorded.
    pub(super) fn canonical_record_entry_history(
        &self,
        changes: Vec<(String, String, Vec<Value>, Vec<Value>)>,
    ) {
        let sets: Vec<crate::page_history::IndexEntrySetChange> = changes
            .into_iter()
            .map(|(index_id, branch, before, after)| {
                crate::page_history::IndexEntrySetChange {
                    index_id,
                    branch,
                    before: before.iter().map(canonical_history_entry).collect(),
                    after: after.iter().map(canonical_history_entry).collect(),
                }
            })
            .collect();
        if sets.iter().all(|set| set.before == set.after) {
            return;
        }
        crate::page_history::PAGE_REF_HISTORY
            .lock()
            .unwrap()
            .record(crate::page_history::RefOpRecord::Entries { sets });
    }

    /// The wall card facts for one index (line UC): the
    /// cover version — the index's first entry as resolved
    /// for the presentation language — and the entry count.
    /// The derivation reads the same branch head the
    /// working face renders from; the memo in IndexState
    /// keeps it off the per-frame path: the light branches
    /// read names the standing head, and only a head that
    /// has moved past the memoized fact pays the full
    /// resolved read again. The caller owns the memo's
    /// (branch, language) key — this method trusts it.
    fn canonical_wall_fact(&mut self, index_id: &str) -> CanonicalWallFact {
        let branch = self.index.canonical_branch.clone();
        let branches = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches"),
                None,
            )
            .ok();
        let head_now = branches
            .as_ref()
            .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .find(|b| b.get(0).and_then(Value::as_str) == Some(branch.as_str()))
            .and_then(|b| b.get(1).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if let Some(fact) = self.index.canonical_wall_facts.get(index_id) {
            if fact.head_commit_id == head_now {
                return fact.clone();
            }
        }
        let lang = self.pref_lang();
        let mut head_path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            head_path.push_str(&format!("?language={lang}"));
        }
        let head = self.call_work("GET", &head_path, None).ok();
        let entries = head
            .as_ref()
            .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let first = entries.first();
        let fact = CanonicalWallFact {
            head_commit_id: head_now,
            cover_version_id: first.map(|e| s(e, "version_id")).unwrap_or_default(),
            entry_version_ids: entries
                .iter()
                .map(|e| s(e, "version_id"))
                .filter(|v| !v.is_empty())
                .collect(),
            entry_count: entries.len(),
            cover_fell_back: match first {
                Some(e) if !lang.is_empty() => canonical_missing_translation(e, &lang),
                _ => false,
            },
        };
        self.index
            .canonical_wall_facts
            .insert(index_id.to_string(), fact.clone());
        fact
    }

    pub(super) fn canonical_index_workspace_ui(&mut self, ui: &mut egui::Ui) {
        // The wall's list reads, cached on the library's
        // change stamp (perf batch 2026-12-12): this face
        // used to re-run both full-list dispatches — SQL,
        // Value serialization, deep clones — on every
        // frame, drill page included. While the stamp
        // stands nothing committed anywhere, so the cached
        // lists are the lists; a moved stamp re-reads once
        // and re-caches. A contended stamp (background
        // writer holding the store) serves the standing
        // cache for that frame rather than queueing the
        // frame thread; with no library open there is no
        // cache to serve and the reads answer empty exactly
        // as before.
        let stamp = self.local_change_stamp();
        let cached = match (&self.index.canonical_wall_cache, stamp) {
            (Some((cached_stamp, indexes, modules, names)), Some(now))
                if *cached_stamp == now =>
            {
                Some((indexes.clone(), modules.clone(), names.clone()))
            }
            (Some((_, indexes, modules, names)), None) if self.local.is_some() => {
                Some((indexes.clone(), modules.clone(), names.clone()))
            }
            _ => None,
        };
        let mut reads_ok = true;
        let (indexes, modules, module_names) = match cached {
            Some(hit) => hit,
            None => {
                // A failed read never enters the cache: the
                // empty fallback paints this frame exactly as
                // before, and the next frame retries instead
                // of serving a cached empty wall until some
                // unrelated write moves the stamp.
                let indexes_read = self.call_work("GET", "/v1/module-indexes", None);
                let modules_read = self.call_work("GET", "/v1/modules", None);
                reads_ok = indexes_read.is_ok() && modules_read.is_ok();
                let indexes = indexes_read
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let modules = modules_read
                    .ok()
                    .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let module_names: std::collections::HashMap<String, String> = modules
                    .iter()
                    .map(|m| (s(m, "id"), s(m, "name")))
                    .collect();
                // The nav tree's selection derivation reads the open
                // canonical index's home folder from this map (line
                // DF3): refreshed with every list read, the way the
                // legacy derivation read the Detail frame's index.
                self.index.canonical_index_folders = indexes
                    .iter()
                    .map(|ix| (s(ix, "id"), s(ix, "folder_id")))
                    .collect();
                // The drill page's identity name rides the same
                // read (line YB): the shell's page chip names the
                // open index from this memo.
                self.index.canonical_index_names = indexes
                    .iter()
                    .map(|ix| (s(ix, "id"), s(ix, "name")))
                    .collect();
                let indexes = std::rc::Rc::new(indexes);
                let modules = std::rc::Rc::new(modules);
                let module_names = std::rc::Rc::new(module_names);
                if let (Some(stamp), true) = (stamp, reads_ok) {
                    self.index.canonical_wall_cache = Some((
                        stamp,
                        indexes.clone(),
                        modules.clone(),
                        module_names.clone(),
                    ));
                }
                (indexes, modules, module_names)
            }
        };

        let mut actions: Vec<CanonicalAction> = Vec::new();

        // Esc cancels the pending clipboard (spec SS4.2/SS4.5:
        // a cut state — including one that would downgrade at
        // #20 — is cancelled by Esc and by nothing else).
        // Overlays own Esc while any is open, so this face only
        // answers when the overlay stack is empty. The delete
        // confirmation owns it too since line US made it a
        // modal: while it stands, Esc dismisses the dialog
        // (in the panel draw below) and nothing else answers.
        if self.overlays.is_empty()
            && !self.page_ref.clipboard.is_empty()
            && !matches!(
                self.index.canonical_index_manage.as_ref().map(|m| m.kind),
                Some(CanonicalIndexManageKind::Delete)
            )
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.page_ref.clipboard.escape();
            self.msg = "已取消剪贴板中的待粘贴内容".to_string();
        }

        // Line DF1: no "back to the legacy wall" exit — this
        // face IS the index page's wall now; leaving the page
        // runs through the sidebar like every other page.
        // No title bar or create form stands at the wall's
        // head (line UM, the #30 slimming's counterpart —
        // user ruling 2026-12-06 18:29): the wall starts
        // straight at its folder sections, and creating an
        // index runs through the one-step dialog alone (line
        // G3), whose own head carries the name field every
        // entry point shares.

        // The list's folder sections (line DF3, gap G1):
        // the sidebar seats land here — the one-shot scroll
        // intent is taken now and spent inside the scroll
        // area, the filter anchor admits its subtree, and
        // the partition is this frame's pure function of
        // the list read and the folder table.
        let canonical_scroll = self.index.canonical_scroll.take();
        let canonical_filter = self.index.canonical_filter.clone();
        let folder_set = canonical_filter
            .as_ref()
            .map(|anchor| canonical_folder_subtree(&self.folders, anchor));
        // The toolbar search's landing on this wall (line
        // XW, user ruling 2026-12-07 09:21): the term the
        // toolbar run left in `canonical_search` narrows
        // the partition by index name / note — in wall
        // mode only; an open index's workspace reads the
        // full list exactly as before. An empty term is
        // the full wall (clearing the term is the exit).
        // The sections partition, memoized on its full
        // input key (perf batch 2026-12-12): list stamp,
        // folders generation, search, filter, language
        // priority and wall-vs-drill mode. Without a stamp
        // (no library / contended) the partition computes
        // directly, as before.
        let priority = self.lang_priority_codes();
        let sections_key = stamp.filter(|_| reads_ok).map(|stamp| {
            (
                stamp,
                self.folders_gen,
                self.index.canonical_search.clone(),
                canonical_filter.clone(),
                priority.clone(),
                self.index.canonical_selected_id.is_none(),
            )
        });
        let sections = match (&self.index.canonical_sections_cache, &sections_key) {
            (Some((cached_key, sections)), Some(key)) if cached_key == key => {
                sections.clone()
            }
            _ => {
                let shown_owned: Vec<Value>;
                let shown_indexes: &[Value] = if self.index.canonical_selected_id.is_none()
                    && !self.index.canonical_search.trim().is_empty()
                {
                    shown_owned = indexes
                        .iter()
                        .filter(|ix| {
                            crate::workspace_controls::wall_search_hit(
                                &self.index.canonical_search,
                                &[&s(ix, "name"), &s(ix, "note")],
                            )
                        })
                        .cloned()
                        .collect();
                    &shown_owned
                } else {
                    &indexes
                };
                let sections = std::rc::Rc::new(canonical_index_sections(
                    shown_indexes,
                    &self.folders,
                    &priority,
                    folder_set.as_ref(),
                ));
                if let Some(key) = sections_key {
                    self.index.canonical_sections_cache =
                        Some((key, sections.clone()));
                }
                sections
            }
        };
        // The wall cards' derived facts (line UC): cover
        // version + entry count per listed index, from the
        // branch-head read, memoized on IndexState. The
        // memo's key is (branch, presentation language) —
        // resolution is a function of both, so a change of
        // either drops the whole map before any fact is
        // derived under the new context. Facts are computed
        // here, ahead of the render, like every other read
        // this face makes — never inside an egui closure.
        let wall_key = (self.index.canonical_branch.clone(), self.pref_lang());
        if self.index.canonical_wall_facts_key != wall_key {
            self.index.canonical_wall_facts.clear();
            self.index.canonical_wall_facts_key = wall_key;
            self.index.canonical_wall_facts_stamp = None;
        }
        // While the change stamp stands no branch head can
        // have moved (perf batch 2026-12-12), so the memo
        // serves without the per-index branches probe read
        // canonical_wall_fact otherwise pays every frame.
        // A listed index missing from the memo (first frame
        // under a new search/filter) still derives through
        // the probe, exactly as before.
        let facts_fresh = stamp.is_some()
            && self.index.canonical_wall_facts_stamp == stamp;
        let mut wall_facts: std::collections::HashMap<String, CanonicalWallFact> =
            std::collections::HashMap::new();
        for sec in sections.iter() {
            for index in &sec.rows {
                let id = s(index, "id");
                let fact = if facts_fresh {
                    match self.index.canonical_wall_facts.get(&id) {
                        Some(fact) => fact.clone(),
                        None => self.canonical_wall_fact(&id),
                    }
                } else {
                    self.canonical_wall_fact(&id)
                };
                wall_facts.insert(id, fact);
            }
        }
        if stamp.is_some() && reads_ok {
            self.index.canonical_wall_facts_stamp = stamp;
        }
        // The empty-folder placeholder's button intents,
        // collected during the section render and spent
        // after it (the legacy wall's discipline: the
        // actions navigate or open the file picker, neither
        // belongs inside the scroll render).
        let mut empty_new: Option<(String, String)> = None;
        let mut empty_import: Option<String> = None;
        // The index-level management dialog (line DF4, gap
        // G4) stands above the layout fork: it is face-level
        // state, reachable from both the wall and the detail
        // header whichever sub-face is showing.
        if self.index.canonical_index_manage.is_some() {
            self.canonical_index_manage_panel(ui, &mut actions);
        }
        // The submission dialog (line XM1) stands beside it
        // on the same ground: face-level state, reachable
        // from the pin face and the history face alike,
        // holding the folder + audience choices the package
        // will carry.
        if self.index.canonical_submission.is_some() {
            self.canonical_submission_panel(ui, &mut actions);
        }
        // The new-branch dialog (line YT) stands with them:
        // face-level state opened from the drill header's
        // branch menu, holding a name draft alone.
        if self.index.canonical_branch_create.is_some() {
            self.canonical_branch_create_panel(ui, &mut actions);
        }
        // The create-from-template picker (line YW) stands
        // on the same face-level ground: the library's
        // indexes offered as templates for a new build
        // session (index/template.rs).
        if self.index.canonical_template_pick_open {
            self.canonical_template_pick_panel(ui, &indexes);
        }

        let selected_id = self.index.canonical_selected_id.clone();
        let wall_selected_id = self.index.canonical_wall_selected_id.clone();
        // The drill form (user ruling 2026-12-06, line UG):
        // the original's whole-page drill in place of the
        // split columns this face opened with — no OPEN
        // index shows the wall at full width, an open index
        // shows only the workspace. The layout fork keys on
        // the open field alone: since the card-gesture
        // ruling (user ruling 2026-12-06 21:42) the wall
        // carries its own selection (canonical_wall_
        // selected_id) that a single click sets and the
        // bottom bar's back leaves standing; only a double
        // click (SelectIndex), a create, or a deep jump
        // sets the open field, and a delete clears both.
        // The way back is the bottom bar's back button
        // alone (back convergence, user ruling
        // 2026-12-06 17:50).
        if selected_id.is_none() {
            // The wall drag's housekeeping (line WJ, the
            // legacy overview's shape on the shared
            // LongPressGate): the wall's ONE press serves
            // both drags this wall owns — the in-wall
            // reseat and the move-to-folder filing the
            // sidebar's index tree consumes (user ruling
            // 2026-12-02: one press, the drop resolved by
            // target). The gate runs here; once armed it
            // sets / keeps warm the ONE payload,
            // IndexFolderDrag: the tree consumes it for the
            // filing, and the cards read it for their click
            // suppression — the reseat resolve itself works
            // off the press state, never the payload. The
            // press is created after the scroll render,
            // from this frame's card geometry; each consumer
            // retires the press it consumes (the folder
            // tree during its render, the resolve after the
            // wall's), and the post-render watch retires
            // whatever is left when the gesture ends, so a
            // release nobody consumed is a cancel.
            enum WallPressStep {
                Keep,
                Cancel,
                Arm,
            }
            let wall_step = match &mut self.index.canonical_wall_press {
                None => WallPressStep::Keep,
                Some(press) => match press.gate.update(ui.ctx()) {
                    LongPressStep::Keep => WallPressStep::Keep,
                    LongPressStep::Cancel => WallPressStep::Cancel,
                    LongPressStep::Arm => WallPressStep::Arm,
                },
            };
            match wall_step {
                WallPressStep::Cancel => self.index.canonical_wall_press = None,
                WallPressStep::Arm => {
                    if let Some(press) = &self.index.canonical_wall_press {
                        egui::DragAndDrop::set_payload(
                            ui.ctx(),
                            IndexFolderDrag {
                                ids: press.ids.clone(),
                            },
                        );
                    }
                }
                WallPressStep::Keep => {}
            }
            if let Some(press) = &self.index.canonical_wall_press {
                if press.gate.armed {
                    // Keep the payload warm every frame, the
                    // way dnd_drag_source does for its own
                    // drags.
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        IndexFolderDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            // Escape aborts a drag at the plugin level (the
            // payload is cleared at pass start): mirror that
            // in the press state so the ghost disappears too.
            if matches!(&self.index.canonical_wall_press, Some(p) if p.gate.armed)
                && egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx()).is_none()
                && ui.input(|i| i.pointer.primary_down())
            {
                self.index.canonical_wall_press = None;
            }
            // The wall's content rects, collected for the
            // blank-click clear below (the shared wall
            // model in select.rs): section headers,
            // placeholder frames and cards are content;
            // a click landing on none of them clears the
            // wall selection.
            let mut wall_content_rects: Vec<egui::Rect> = Vec::new();
            // The drag machine's geometry, collected with
            // the render below: every card's id, its home
            // folder group (folder_id verbatim, None for
            // the folder-less root group) and its rect, in
            // display order; and each section's block
            // region (header top to the section's content
            // bottom) in the same folder keying.
            let mut wall_drag_rects: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
            let mut wall_block_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
            // The wall's content margin (line UM, the UK
            // #30 posture): the folder sections scroll
            // inside a uniform 20px frame, so the group
            // headers, the card grid and the empty-folder
            // placeholders never touch the page edges.
            egui::Frame::new()
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    // Wall width measured outside the scroll area
                    // (the #30 wrap discipline, 2026-12-11): inside,
                    // available_width can ratchet wider than the
                    // screen and the grid stops wrapping; the count
                    // reads this width and the content is pinned to it.
                    let wall_w = ui.available_width().max(1.0);
                    egui::ScrollArea::vertical()
                        .id_salt("canonical-index-list")
                        .show(ui, |ui| {
                            ui.set_max_width(wall_w);
                            // The scroll landing (see the take at
                            // the top): Some(None) rides to the top;
                            // a named folder's section header
                            // scrolls up below.
                            if matches!(canonical_scroll, Some(None)) {
                                ui.scroll_to_cursor(Some(egui::Align::TOP));
                            }
                            if sections.is_empty() && canonical_filter.is_some() {
                                ui.label(
                                    egui::RichText::new(tr("当前筛选下没有索引"))
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            for (at, sec) in sections.iter().enumerate() {
                                if at > 0 {
                                    // 8 here plus the 4 after each
                                    // section totals the walls' 12px
                                    // block gap.
                                    ui.add_space(8.0);
                                }
                                // The shared group header (user
                                // ruling 2026-12-05: every wall's
                                // group headers take the #30 form —
                                // the folder's ancestor-chain label,
                                // its note beside it, the full-width
                                // rule; no count rides along).
                                let sec_hdr = group_header(
                                    ui,
                                    &sec.label,
                                    sec.note.as_deref(),
                                    sec.depth,
                                    |_| {},
                                );
                                wall_content_rects.push(sec_hdr);
                                // The section's drag block
                                // region starts at its header;
                                // its bottom tracks the
                                // section's content as it
                                // renders below.
                                let mut sec_bottom = sec_hdr.bottom();
                                // The click's scroll landing: the
                                // section whose folder the sidebar
                                // click named — the folder-less
                                // bucket's section answers to the
                                // 未分类 sentinel. Section headers
                                // always build (this list never
                                // virtualizes), so the rect is real.
                                if let Some(Some(want)) = &canonical_scroll {
                                    let hit = if want.is_empty() {
                                        sec.key == "__root__"
                                    } else {
                                        sec.key == *want
                                    };
                                    if hit {
                                        ui.scroll_to_rect(sec_hdr, Some(egui::Align::TOP));
                                    }
                                }
                                // An empty real folder's placeholder
                                // (user ruling 2026-12-05, the #30
                                // form, painted as the legacy wall
                                // paints it): a bordered frame under
                                // the group header carrying the two
                                // create entries for THIS folder —
                                // 新建索引 seats the face here and
                                // focuses the name field, 导入 PPT
                                // runs the picker import whose built
                                // index files here. Only the standing
                                // grouped list shows it: never under
                                // a filter anchor, never for the
                                // pseudo sections (note None marks
                                // them — no folder behind them to
                                // file into), and only when the
                                // folder holds no index at all.
                                if canonical_filter.is_none()
                                    && sec.note.is_some()
                                    && sec.rows.is_empty()
                                {
                                    // The shared empty-placeholder card
                                    // (widgets::empty_placeholder_card,
                                    // line WR): the standard-card
                                    // geometry and the measured
                                    // create-entry pair are the
                                    // helper's; this face keeps only
                                    // its rect bookkeeping and its
                                    // outcomes.
                                    let (rect, want_new, want_import) = empty_placeholder_card(
                                        ui,
                                        wall_w,
                                        tr("新建索引"),
                                        Some(tr("导入 PPT")),
                                    );
                                    wall_content_rects.push(rect);
                                    sec_bottom = sec_bottom.max(rect.bottom());
                                    if want_new {
                                        empty_new = Some((sec.key.clone(), sec.label.clone()));
                                    }
                                    if want_import {
                                        empty_import = Some(sec.key.clone());
                                    }
                                }
                                // The section's cards (line UC): the
                                // card grid every other wall draws —
                                // showroom_columns' streaming count at
                                // the 280 minimum, std_card bodies —
                                // in place of the text rows this list
                                // opened with. The 12px grid spacing
                                // is scoped to the grid: the group
                                // header above and the section gap
                                // below keep the list's standing
                                // spacing. The cards' facts (cover,
                                // count) were derived ahead of the
                                // render, with the sections.
                                let prev_spacing = ui.spacing().item_spacing;
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                                let (columns, card_w) = showroom_columns_for_width(wall_w, 280.0);
                                for row in sec.rows.chunks(columns) {
                                    ui.horizontal_top(|ui| {
                                        for index in row {
                                            let id = s(index, "id");
                                            let selected =
                                                wall_selected_id.as_deref() == Some(id.as_str());
                                            let name = s(index, "name");
                                            let note = s(index, "note");
                                            let fact = wall_facts.get(&id);
                                            let cover = fact
                                                .map(|f| f.cover_version_id.as_str())
                                                .unwrap_or_default();
                                            let entry_vids: Vec<String> = fact
                                                .map(|f| f.entry_version_ids.clone())
                                                .unwrap_or_default();
                                            let card_index_id = id.clone();
                                            let entry_count =
                                                fact.map(|f| f.entry_count).unwrap_or(0);
                                            let fell_back =
                                                fact.map(|f| f.cover_fell_back).unwrap_or(false);
                                            let created = fmt_time(i(index, "created_ms"));
                                            // The merged tags (user ruling
                                            // 2026-12-06 23:08): the index
                                            // card's only one of the four is
                                            // 缺译, on a fell-back cover.
                                            let tags = CardTags {
                                                missing: fell_back && !cover.is_empty(),
                                                ..Default::default()
                                            };
                                            let resp = self.std_card(
                                                ui,
                                                StdCard {
                                                    width: card_w,
                                                    min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                                    title: &name,
                                                    cover,
                                                    cover_page: 0,
                                                    cover_lang: None,
                                                    cover_presentation: None,
                                                    selected,
                                                    scope: None,
                                                    variant: CardVariant::Normal,
                                                },
                                                |app, ui| {
                                                    // The note rides the
                                                    // body as the info
                                                    // line (the text row
                                                    // set it beside the
                                                    // name; the card puts
                                                    // it under the title,
                                                    // the product card's
                                                    // posture).
                                                    if !note.is_empty() {
                                                        ui.label(
                                                            egui::RichText::new(note)
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    }
                                                    card_tag_row(ui, &tags, |ui| {
                                                        // Bottom-to-top
                                                        // (ruling
                                                        // 2026-12-12): any
                                                        // referenced
                                                        // entry version's
                                                        // mark shows on
                                                        // this index card,
                                                        // and so does the
                                                        // index's own
                                                        // mark. The
                                                        // fell-back cover's
                                                        // 缺译 mark rides
                                                        // the merged tags
                                                        // (the tags'
                                                        // `missing` field).
                                                        app.paint_propagated_review_chip(
                                                            ui,
                                                            &entry_vids,
                                                            &card_index_id,
                                                            "",
                                                            "",
                                                        );
                                                    });
                                                    std_list_card_meta(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{} · {}",
                                                                craft_i18n::fmt(
                                                                    tr("{n} 个条目"),
                                                                    &[(
                                                                        "n",
                                                                        &entry_count.to_string()
                                                                    )],
                                                                ),
                                                                created,
                                                            ))
                                                            .size(11.0)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    });
                                                },
                                            );
                                            wall_content_rects.push(resp.response.rect);
                                            // The drag machine's
                                            // geometry: the card's
                                            // id and its home
                                            // folder group (the
                                            // section partition's
                                            // own grouping —
                                            // folder_id verbatim,
                                            // None for the
                                            // folder-less root
                                            // group). The wall's
                                            // ONE press is built
                                            // after the render
                                            // from this geometry
                                            // (see the workspace
                                            // tail): it serves
                                            // both drags the wall
                                            // owns — the in-wall
                                            // reseat and the
                                            // move-to-folder
                                            // filing the sidebar
                                            // consumes (user
                                            // ruling 2026-12-02:
                                            // one press, drop
                                            // resolved by target).
                                            wall_drag_rects.push((
                                                id.clone(),
                                                {
                                                    let f = s(index, "folder_id");
                                                    if f.is_empty() {
                                                        None
                                                    } else {
                                                        Some(f)
                                                    }
                                                },
                                                resp.response.rect,
                                            ));
                                            sec_bottom =
                                                sec_bottom.max(resp.response.rect.bottom());
                                            // While a wall drag is
                                            // armed, the cards it
                                            // carries wear the
                                            // armed wash (the
                                            // legacy overview's
                                            // ink).
                                            let press_armed = self
                                                .index
                                                .canonical_wall_press
                                                .as_ref()
                                                .is_some_and(|p| {
                                                    p.gate.armed && p.ids.iter().any(|d| d == &id)
                                                });
                                            if press_armed {
                                                ui.painter().rect_filled(
                                                    resp.response.rect,
                                                    6.0,
                                                    palette_color(APP_BG).gamma_multiply(0.55),
                                                );
                                            }
                                            // The card's gestures are
                                            // the standard card's
                                            // (user ruling
                                            // 2026-12-06 21:42, read
                                            // in the component —
                                            // cards.rs std_card_
                                            // signals): a single
                                            // click selects the
                                            // index on the wall and
                                            // nothing more; a double
                                            // click raises
                                            // SelectIndex, which
                                            // opens the index as the
                                            // whole-page drill (line
                                            // UG). The right-click
                                            // menu carries the same
                                            // four management entries
                                            // the row's menu offered
                                            // (line DF4, gap G4).
                                            let card_signals = std_card_signals(
                                                ui,
                                                resp.response.rect,
                                                ui.scope_id()
                                                    .with(("canonical-index-card", id.as_str())),
                                                egui::Sense::click(),
                                            );
                                            // An armed drag owns
                                            // this card's gesture:
                                            // no select, no open,
                                            // no menu — the drop
                                            // resolves by target
                                            // after the render
                                            // (the reseat) or in
                                            // the sidebar (the
                                            // filing). Read off
                                            // the press, or off a
                                            // live payload: on the
                                            // release frame the
                                            // sidebar may already
                                            // have retired the
                                            // press, and the
                                            // payload (read as
                                            // this pass's
                                            // snapshot) is what
                                            // keeps the gesture's
                                            // last frame from also
                                            // landing as a click
                                            // (the legacy
                                            // overview's
                                            // discipline).
                                            let card_drag_armed = press_armed
                                                || egui::DragAndDrop::payload::<IndexFolderDrag>(
                                                    ui.ctx(),
                                                )
                                                .is_some_and(|p| p.ids.iter().any(|t| t == &id));
                                            if card_drag_armed {
                                            } else if card_signals.open {
                                                actions
                                                    .push(CanonicalAction::SelectIndex(id.clone()));
                                            } else if card_signals.select {
                                                actions.push(CanonicalAction::WallSelectIndex(
                                                    id.clone(),
                                                ));
                                            }
                                            if !card_drag_armed {
                                                let pick = card_context_menu(
                                                    &card_signals.response,
                                                    140.0,
                                                    &[
                                                        CardMenuNode::item(0, "重命名"),
                                                        CardMenuNode::item(1, "编辑备注"),
                                                        CardMenuNode::item(2, "移动到文件夹"),
                                                        CardMenuNode::item(3, "删除索引"),
                                                    ],
                                                );
                                                let kind = match pick {
                                                    Some(0) => {
                                                        Some(CanonicalIndexManageKind::Rename)
                                                    }
                                                    Some(1) => {
                                                        Some(CanonicalIndexManageKind::Note)
                                                    }
                                                    Some(2) => Some(
                                                        CanonicalIndexManageKind::MoveFolder,
                                                    ),
                                                    Some(3) => {
                                                        Some(CanonicalIndexManageKind::Delete)
                                                    }
                                                    _ => None,
                                                };
                                                if let Some(kind) = kind {
                                                    actions.push(
                                                        CanonicalAction::OpenIndexManage {
                                                            index_id: id.clone(),
                                                            kind,
                                                        },
                                                    );
                                                }
                                            }
                                        }
                                    });
                                }
                                ui.spacing_mut().item_spacing = prev_spacing;
                                ui.add_space(4.0);
                                // The section's drag block
                                // region: header top to the
                                // section's content bottom,
                                // keyed by the section's own
                                // folder (the "__root__"
                                // bucket is the folder-less
                                // group, None).
                                wall_block_rects.push((
                                    if sec.key == "__root__" {
                                        None
                                    } else {
                                        Some(sec.key.clone())
                                    },
                                    egui::Rect::from_min_max(
                                        egui::pos2(sec_hdr.left(), sec_hdr.top()),
                                        egui::pos2(sec_hdr.right(), sec_bottom),
                                    ),
                                ));
                            }
                        });
                });
            // The shared wall model (select.rs): a blank
            // click clears the wall selection. It stands
            // down while any face dialog is up — those
            // clicks belong to the dialog, not the wall.
            if self.index.canonical_index_manage.is_none()
                && self.index.canonical_submission.is_none()
                && !self.index.canonical_pick_open
                && blank_click_clear(ui, &wall_content_rects)
            {
                self.index.canonical_wall_selected_id = None;
            }
            // A fresh primary press on a card starts the
            // wall drag's long-press watch (the gate
            // housekeeping at this branch's top arms it).
            // Created here, after the render, because this
            // wall collects its card geometry centrally
            // into wall_drag_rects — the press must name a
            // real-built card (the legacy overview's
            // discipline). A press while another is live,
            // or while a face dialog stands, never starts.
            // The dragged set is the pressed card alone:
            // this wall's selection is a single card (line
            // UR), so there is no multi-card batch to carry.
            if self.index.canonical_wall_press.is_none()
                && self.index.canonical_index_manage.is_none()
                && self.index.canonical_submission.is_none()
                && !self.index.canonical_pick_open
                && ui.input(|i| i.pointer.primary_pressed())
            {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    if let Some((pid, pfolder, prect)) = wall_drag_rects
                        .iter()
                        .find(|(_, _, r)| r.contains(pos))
                        .map(|(id, f, r)| (id.clone(), f.clone(), *r))
                    {
                        let title = indexes
                            .iter()
                            .find(|x| s(x, "id") == pid)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        let now = ui.input(|i| i.time);
                        self.index.canonical_wall_press = Some(IndexPress {
                            ids: vec![pid],
                            title,
                            folder: pfolder,
                            gate: LongPressGate::start(now, pos),
                            grab: pos - prect.min,
                            size: prect.size(),
                        });
                    }
                }
            }
            self.canonical_wall_drag_resolve(ui, &wall_drag_rects, &wall_block_rects, &mut actions);
            // While the toolbar search narrows the wall
            // (line XW), the resolve's group is the
            // presented subset of its folder group, but
            // the reseat route takes the group's FULL
            // order: splice the subset's new order back
            // into the group's full display order (off
            // the unfiltered partition) before the action
            // is spent. Off-search the resolve already
            // speaks for the whole group and nothing is
            // spliced.
            if !self.index.canonical_search.trim().is_empty() {
                if let Some(press) = self.index.canonical_wall_press.clone() {
                    let key = press
                        .folder
                        .clone()
                        .unwrap_or_else(|| "__root__".to_string());
                    let full_sections = canonical_index_sections(
                        &indexes,
                        &self.folders,
                        &self.lang_priority_codes(),
                        folder_set.as_ref(),
                    );
                    if let Some(sec) = full_sections.iter().find(|sec| sec.key == key) {
                        let full: Vec<String> = sec.rows.iter().map(|r| s(r, "id")).collect();
                        for action in actions.iter_mut() {
                            if let CanonicalAction::ReseatIndexes(order) = action {
                                *order = canonical_wall_splice_order(&full, order);
                            }
                        }
                    }
                }
            }
            // The press watch ends with the gesture (the
            // consumers above have already read the press
            // for this release frame).
            if !ui.input(|i| i.pointer.primary_down()) {
                self.index.canonical_wall_press = None;
            }
        }
        if let Some(index_id) = selected_id.clone() {
            // ── The drill page's shell (line YD, user ruling
            // 2026-12-07 12:38: the page is rebuilt wholesale
            // on the retired original detail page's form —
            // route 甲, the original UI as shell with the
            // canonical capabilities seated in it). The UV
            // modernization's 20px margin frame around the
            // workspace is gone: the page mount gives the
            // title row its 12px top, the backbar adds 8 of
            // its own so the title sits at the standard 20,
            // and the faces below lay out against the same
            // right line the original's reserve discipline
            // held (12 mount + 10 reserve = 22).
            // No way back at the workspace's head: the drill's
            // return is the bottom bar's back button, whose
            // Index arm clears this selection with the same
            // session clearing (back convergence, user ruling
            // 2026-12-06 17:50).
            // The mount (line YQ): the drill face rides the
            // shared body_frame at the original detail page's
            // own margins — left on the 22 line (PAGE_PAD_L),
            // right 12 with the faces' scroll areas carrying
            // the other 10 as their right reserve so every
            // painted right edge lands on the same 22 line
            // (user ruling 2026-12-07 13:49: content frame
            // margins 22 on both sides), top 12 with the
            // backbar's own 8 below it making the standard
            // title baseline of 20.
            // The header branch menu's feed (line YT): the
            // open index's branch names, read with the frame
            // like every read on this face. The working face
            // below already keys its reads on the standing
            // branch; this list is what the header's switch
            // menu renders and what the new-branch dialog
            // snapshots for its duplicate check.
            let branch_names: Vec<String> = self
                .call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/branches"),
                    None,
                )
                .ok()
                .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|b| b.get(0).and_then(Value::as_str).map(str::to_string))
                .filter(|n| !n.is_empty())
                .collect();
            body_frame()
                .inner_margin(egui::Margin {
                    left: 22,
                    right: 12,
                    top: 12,
                    bottom: 0,
                })
                .show(ui, |ui| {
            ui.add_space(8.0);
            // ── Backbar: 索引名称 | flex | 面签 + 管理 + 重选页面 ──
            // One row, the original's (line YQ): the index
            // name rides the standard title component
            // (std_title_chan) on its canonical rename
            // channel — the double-click editor is the
            // component's in-place editor, committing through
            // PUT /v1/module-indexes/{id} (the DF4 dialog
            // stays reachable under 管理 → 重命名; the note
            // does not ride the title bar, the original's own
            // 2026-12-01 ruling). The component's right
            // closure carries the header's right cluster in
            // the original's composition: 重选页面 at the far
            // right in its plain button form, then the 管理
            // menu pill (the four DF4 dialogs one click from
            // the header), then the face tabs in pill form —
            // reading order 条目图墙 / 提交图 / 历史版本 /
            // 钉板 / 导出记录 / 派生关系. The row rides the
            // reserve hand-back frame (right margin 10), so
            // the cluster's right edge lands on the mount's
            // 22 line like every face below it.
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    if let Some(current) = indexes.iter().find(|ix| s(ix, "id") == index_id) {
                        let mut title_item = json!({
                            "id": index_id,
                            "title": s(current, "name"),
                        });
                        // The index's OWN review mark
                        // (bottom-to-top ruling
                        // 2026-12-12) rides the title
                        // row beside the name (ruling
                        // 2026-12-12: in the original
                        // tag position, never a row of
                        // its own), read live so the
                        // toolbar toggle lands in the
                        // same frame.
                        let title_chip =
                            self.object_review_mark_source("index", &index_id);
                        self.std_title_chan_chip(
                            ui,
                            &mut title_item,
                            StdTitleRename::CanonicalIndex,
                            None,
                            title_chip,
                            |app, ui| {
                            // Right-to-left: 重选页面 renders
                            // first, so it lands far right;
                            // the 管理 menu follows it, then
                            // the tabs in reverse so their
                            // reading order stands as named
                            // in the backbar note above.
                            // 重选页面 (the original backbar's
                            // far-right button, restored by
                            // line YQ): a plain button — NOT
                            // the pill form — and always
                            // enabled (the original's
                            // 2026-12-04 ruling voided its
                            // selection gating); its anchor
                            // rule lives in the RePickEntry
                            // apply.
                            let repick = egui::Button::new(
                                egui::RichText::new(tr("重选页面")).size(12.5),
                            )
                            .corner_radius(5)
                            .min_size(egui::vec2(0.0, 26.0));
                            if ui.add(repick).clicked() {
                                actions.push(CanonicalAction::RePickEntry);
                            }
                            // The 管理 pill (line YF): menu_button
                            // takes text, not a Button widget —
                            // the E0277 YE fixed by passing the
                            // RichText bare — so the pill form the
                            // three neighbour tabs get from
                            // canonical_pill_button (transparent
                            // fill, radius 5, 26px tall) is
                            // restored here by scoping the style
                            // around the call: inactive fill
                            // transparent, widget radius 5, the
                            // 26px interact floor. Hover/active
                            // fills stay the global ones, exactly
                            // as the pill helper's Button reads
                            // them. The four items below take the
                            // C07 form (btn_default): under the
                            // global style the bare ui.button
                            // already renders the same fill,
                            // radius, text and 28px floor, so the
                            // switch is a pin to the shared
                            // helper, not a visual change — and
                            // the items stay immune to this
                            // scope's overrides by their own
                            // explicit fill/radius/min-size.
                            ui.scope(|ui| {
                                let style = ui.style_mut();
                                style.visuals.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                                style.visuals.widgets.inactive.weak_bg_fill =
                                    egui::Color32::TRANSPARENT;
                                for w in [
                                    &mut style.visuals.widgets.inactive,
                                    &mut style.visuals.widgets.hovered,
                                    &mut style.visuals.widgets.active,
                                    &mut style.visuals.widgets.open,
                                ] {
                                    w.corner_radius = egui::CornerRadius::same(5);
                                }
                                style.spacing.interact_size.y = 26.0;
                                ui.menu_button(
                                    egui::RichText::new("管理")
                                        .size(12.5)
                                        .color(palette_color(TEXT_WEAK)),
                                    |ui| {
                                        if btn_default(ui, "重命名").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Rename,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "编辑备注").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Note,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "移动到文件夹").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::MoveFolder,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "删除索引").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Delete,
                                            });
                                            ui.close();
                                        }

                                    },
                                );
                            });
                            // The branch menu (line YT): the
                            // working branch's name stands on
                            // the header, one glance away —
                            // weak text on main like the 管理
                            // pill beside it, accent off main,
                            // so a non-default branch can never
                            // pass unnoticed. The menu lists
                            // the index's branches (the standing
                            // one ticked) and the new-branch
                            // door under them. The pill form is
                            // the 管理 menu's scoped recipe
                            // repeated: menu_button takes text,
                            // not a Button widget, so the form
                            // is scoped style here too, and the
                            // items take the same C07 form.
                            ui.scope(|ui| {
                                let style = ui.style_mut();
                                style.visuals.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                                style.visuals.widgets.inactive.weak_bg_fill =
                                    egui::Color32::TRANSPARENT;
                                for w in [
                                    &mut style.visuals.widgets.inactive,
                                    &mut style.visuals.widgets.hovered,
                                    &mut style.visuals.widgets.active,
                                    &mut style.visuals.widgets.open,
                                ] {
                                    w.corner_radius = egui::CornerRadius::same(5);
                                }
                                style.spacing.interact_size.y = 26.0;
                                let current_branch = app.index.canonical_branch.clone();
                                let branch_color = if current_branch == "main" {
                                    palette_color(TEXT_WEAK)
                                } else {
                                    ACCENT
                                };
                                ui.menu_button(
                                    egui::RichText::new(format!("分支：{current_branch}"))
                                        .size(12.5)
                                        .color(branch_color),
                                    |ui| {
                                        for name in &branch_names {
                                            let label = if *name == current_branch {
                                                format!("✓ {name}")
                                            } else {
                                                name.clone()
                                            };
                                            if btn_default(ui, &label).clicked() {
                                                if *name != current_branch {
                                                    actions.push(CanonicalAction::SwitchBranch(
                                                        name.clone(),
                                                    ));
                                                }
                                                ui.close();
                                            }
                                        }
                                        ui.separator();
                                        if btn_default(ui, "新建分支").clicked() {
                                            actions.push(CanonicalAction::OpenBranchCreate {
                                                existing: branch_names.clone(),
                                            });
                                            ui.close();
                                        }
                                        // The branch merge seat
                                        // (line YU): merging
                                        // another branch into the
                                        // standing one is branch
                                        // management, so its entry
                                        // stands in this menu
                                        // beside 新建分支 — the
                                        // branch menu line YT
                                        // landed is the merge
                                        // face's home.
                                        if btn_default(ui, "合并分支").clicked() {
                                            actions.push(CanonicalAction::OpenMergeFace);
                                            ui.close();
                                        }
                                    },
                                );
                            });
                            if canonical_pill_button(ui, "派生关系", app.index.canonical_lineage_open) {
                                actions.push(CanonicalAction::OpenLineageFace);
                            }
                            if canonical_pill_button(ui, "导出记录", app.index.canonical_exports_open) {
                                actions.push(CanonicalAction::OpenExportsFace);
                            }
                            if canonical_pill_button(ui, "钉板", app.index.canonical_pins_open) {
                                actions.push(CanonicalAction::OpenPinsFace);
                            }
                            if canonical_pill_button(
                                ui,
                                "历史版本",
                                app.index.canonical_history.is_some(),
                            ) {
                                actions.push(CanonicalAction::OpenHistoryList);
                            }
                            if canonical_pill_button(ui, "提交图", app.index.canonical_submissions_open) {
                                actions.push(CanonicalAction::OpenSubmissionsFace);
                            }
                            let on_work = canonical_detail_face(
                                app.index.canonical_pins_open,
                                app.index.canonical_compare.is_some(),
                                app.index.canonical_history.is_some(),
                                app.index.canonical_submissions_open,
                                app.index.canonical_exports_open,
                                app.index.canonical_lineage_open,
                                app.index.canonical_merge.is_some(),
                            ) == CanonicalDetailFace::Work;
                            if canonical_pill_button(ui, "条目图墙", on_work) {
                                actions.push(CanonicalAction::OpenWorkFace);
                            }
                            // The local-fix seat does NOT
                            // stand in this cluster any more
                            // (line YN, user ruling 2026-12-07
                            // 13:40): 固定到演示 is a toolbar
                            // icon beside 投稿 now — see the
                            // seat in index_controls.rs and
                            // `fix_index_local_presentation`
                            // below.
                            },
                        );
                    }
                });
            ui.add_space(15.0);
            match canonical_detail_face(
                self.index.canonical_pins_open,
                self.index.canonical_compare.is_some(),
                self.index.canonical_history.is_some(),
                self.index.canonical_submissions_open,
                self.index.canonical_exports_open,
                self.index.canonical_lineage_open,
                self.index.canonical_merge.is_some(),
            ) {
                CanonicalDetailFace::Pins => {
                    self.canonical_pins_face(ui, &index_id, &module_names, &mut actions)
                }
                CanonicalDetailFace::Compare => {
                    self.canonical_compare_face(ui, &index_id, &module_names, &mut actions)
                }
                CanonicalDetailFace::History => {
                    self.canonical_history_face(ui, &index_id, &module_names, &mut actions)
                }
                CanonicalDetailFace::Submissions => {
                    self.canonical_submissions_face(ui, &index_id, &mut actions)
                }
                CanonicalDetailFace::Exports => {
                    self.canonical_exports_face(ui, &index_id, &mut actions)
                }
                CanonicalDetailFace::Lineage => {
                    self.canonical_lineage_face(ui, &index_id, &mut actions)
                }
                CanonicalDetailFace::Merge => {
                    self.canonical_merge_face(ui, &index_id, &module_names, &mut actions)
                }
                CanonicalDetailFace::Work => {
                    self.canonical_work_face(ui, &index_id, &modules, &module_names, &mut actions)
                }
            }
            });
        }

        // The empty-folder placeholder's buttons, spent now
        // that the render is done. 新建索引 joins every
        // other create entry on the build-session road
        // (line XN-1, ruling 2026-12-07 03:32): the face
        // stands in the clicked folder first — the seat IS
        // the session's landing, the folder the new index
        // is born in — and the session opens over on #30;
        // 导入 PPT runs the index-landing picker import
        // for it, the very canonical funnel a drop on this
        // folder in #20 runs (line P5-8).
        if let Some((fid, _label)) = empty_new {
            self.index.canonical_folder = Some(fid.clone());
            self.build_index_open(Some(fid), Vec::new(), true);
            self.navigate_to(Page::Content);
        }
        if let Some(fid) = empty_import {
            self.act_import_ppt_for_index(fid);
        }

        self.canonical_apply_actions(actions, &indexes, &modules);
    }

    /// The wall drag's drop resolution (line WJ), run
    /// after the wall render with this frame's card
    /// geometry — the legacy overview's resolve on the
    /// shared drag machine: the seam target and its
    /// painting are drag::drag_seam_target /
    /// drag::paint_drag_seam, the ghost is
    /// drag::paint_drag_ghost over drag::drag_ghost_rect
    /// (the very functions the old wall and #30's resolve
    /// call). The one local discipline is the landing:
    /// the seat is restricted to the pressed card's home
    /// folder group (a reseat never rehomes — cross-folder
    /// travel is the folder tree's drag, off the same
    /// press), and the drop submits the group's FULL new
    /// order through the reseat route.
    fn canonical_wall_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        drag_rects: &[(String, Option<String>, egui::Rect)],
        block_rects: &[(Option<String>, egui::Rect)],
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(press) = self.index.canonical_wall_press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let Some(pos) = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let target = drag_seam_target(drag_rects, block_rects, pos, Some(&press.folder));
        // Seam feedback, in the folder drag's language: a
        // 2pt accent line in the gap at the seat.
        if let Some((folder, before)) = &target {
            paint_drag_seam(ui.painter(), drag_rects, &[], clip, folder, before);
        }
        // The ghost, painted last so it floats over the
        // wall.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if ui.input(|i| i.pointer.any_released()) {
            if let Some((_, before)) = target {
                // The home group's display order, off this
                // frame's own geometry (the rects stand in
                // render order).
                let group: Vec<String> = drag_rects
                    .iter()
                    .filter(|(_, f, _)| *f == press.folder)
                    .map(|(id, _, _)| id.clone())
                    .collect();
                if let Some(order) =
                    canonical_wall_reseat_order(&group, &press.ids, before.as_deref())
                {
                    actions.push(CanonicalAction::ReseatIndexes(order));
                }
            }
        }
    }

    /// Landing of a wall index drag on a folder row of
    /// the index tree (move-to-folder, user ruling
    /// 2026-12-02; restored to the canonical wall by line
    /// WJ), consumed by the index scope's folder tree:
    /// file every dragged index into the target folder
    /// through the very PUT the move dialog applies — the
    /// full (name, folder_id, note) triple, because the
    /// route treats an absent field as empty. Indexes
    /// already filed there stay silent partners; when
    /// nothing actually moves the drop says nothing,
    /// exactly like a same-folder deck drop. A target
    /// that is no longer a folder of the index scope
    /// fails honestly and files nothing; a backend
    /// failure mid-batch stops the batch and reports its
    /// error, so the wall shows the true post-state of
    /// the indexes that did move.
    pub(crate) fn canonical_index_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let valid = self
            .folders
            .iter()
            .any(|f| s(f, "id") == folder_id && s(f, "scope") == "index");
        if !valid {
            self.msg = "目标文件夹不存在".to_string();
            return;
        }
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut moved = 0usize;
        for id in &ids {
            let Some(record) = indexes.iter().find(|ix| s(ix, "id") == *id) else {
                continue;
            };
            if s(record, "folder_id") == folder_id {
                continue;
            }
            let body =
                canonical_index_update_body(&s(record, "name"), &folder_id, &s(record, "note"));
            match self.call_work("PUT", &format!("/v1/module-indexes/{id}"), Some(body)) {
                Ok(_) => moved += 1,
                Err(e) => {
                    self.msg = format!("移动失败：{e}");
                    return;
                }
            }
        }
        if moved > 0 {
            self.msg = if moved == 1 {
                "索引已移动".to_string()
            } else {
                format!("已移动 {moved} 个索引")
            };
        }
    }

    /// The index-level management dialog (line DF4, gap G4),
    /// drawn as one of this face's inline group panels, in the
    /// pick panels' idiom — except Delete, which since line
    /// US is the standard modal confirmation (modal_kit::
    /// confirm) and never reaches the group frame. The dialog
    /// state is taken out for the draw (its text drafts are
    /// edited in place) and put back unless the draw dismissed
    /// it; the confirm actions run afterwards in
    /// `canonical_apply_actions` and read the restored state.
    fn canonical_index_manage_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut manage) = self.index.canonical_index_manage.take() else {
            return;
        };
        let mut keep = true;
        if manage.kind == CanonicalIndexManageKind::Delete {
            // The delete confirmation is the standard
            // confirmation dialog (line US, user ruling
            // 2026-12-06 21:43): a modern modal through
            // modal_kit::confirm, not a panel standing in
            // the wall. Title and body are DF4's verbatim
            // copy and the hard-delete semantics are the
            // same — the confirm runs the standing
            // ConfirmDeleteIndex action, and every
            // dismissal (cancel, ×, backdrop, Esc) lands
            // on the CancelIndexManage outcome the inline
            // form's 取消 produced.
            let title = format!("删除索引「{}」？", manage.name);
            match crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canonical-index-delete"),
                crate::modal_kit::ConfirmSpec::danger(
                    &title,
                    "该索引的全部条目、提交历史与钉板将一并删除，不可恢复。被引用的模块与版本不受影响。",
                    "删除",
                ),
            ) {
                crate::modal_kit::ConfirmOutcome::Confirmed => {
                    actions.push(CanonicalAction::ConfirmDeleteIndex);
                }
                crate::modal_kit::ConfirmOutcome::Cancelled => {
                    actions.push(CanonicalAction::CancelIndexManage);
                    keep = false;
                }
                _ => {}
            }
            if keep {
                self.index.canonical_index_manage = Some(manage);
            }
            return;
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            match manage.kind {
                CanonicalIndexManageKind::Rename => {
                    ui.label(panel_title_text("重命名索引"));
                    ui.add(
                        egui::TextEdit::singleline(&mut manage.name)
                            .hint_text("输入索引名称")
                            .desired_width(260.0),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("保存").clicked() {
                            actions.push(CanonicalAction::ConfirmIndexManage);
                        }
                        if ui.button("取消").clicked() {
                            actions.push(CanonicalAction::CancelIndexManage);
                            keep = false;
                        }
                    });
                }
                CanonicalIndexManageKind::Note => {
                    ui.label(panel_title_text(format!("编辑备注 · {}", manage.name)));
                    ui.add(
                        egui::TextEdit::multiline(&mut manage.note)
                            .hint_text("备注显示在索引名之后")
                            .desired_width(320.0)
                            .desired_rows(2),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("保存").clicked() {
                            actions.push(CanonicalAction::ConfirmIndexManage);
                        }
                        if ui.button("取消").clicked() {
                            actions.push(CanonicalAction::CancelIndexManage);
                            keep = false;
                        }
                    });
                }
                CanonicalIndexManageKind::MoveFolder => {
                    ui.label(panel_title_text(format!("移动到文件夹 · {}", manage.name)));
                    let priority = self.lang_priority_codes();
                    if ui
                        .selectable_label(manage.folder_id.is_empty(), "未分类（根目录）")
                        .clicked()
                    {
                        actions.push(CanonicalAction::MoveIndexToFolder(String::new()));
                    }
                    for folder in &self.folders {
                        let fid = s(folder, "id");
                        if fid.is_empty() {
                            continue;
                        }
                        let path = index_controls::resolve_folder_path(&self.folders, &fid, &priority);
                        let label = if path.is_empty() { fid.clone() } else { path };
                        if ui.selectable_label(manage.folder_id == fid, label).clicked() {
                            actions.push(CanonicalAction::MoveIndexToFolder(fid));
                        }
                    }
                    if ui.button("取消").clicked() {
                        actions.push(CanonicalAction::CancelIndexManage);
                        keep = false;
                    }
                }
                CanonicalIndexManageKind::Delete => {
                    // Handled above as the standard modal
                    // confirmation (line US); this arm only
                    // keeps the match exhaustive.
                }
            }
        });
        if keep {
            self.index.canonical_index_manage = Some(manage);
        }
        ui.add_space(6.0);
    }

    /// The new-branch dialog (line YT), in the management
    /// dialog's inline panel idiom: a name draft over a
    /// snapshot (the open index, the branch it forks from,
    /// the branch names at open time). The state is taken
    /// out for the draw (the draft is edited in place) and
    /// put back unless the draw dismissed it; the confirm
    /// runs afterwards in `canonical_apply_actions` and
    /// reads the restored state, like the management
    /// dialog's confirms.
    fn canonical_branch_create_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut dialog) = self.index.canonical_branch_create.take() else {
            return;
        };
        let mut keep = true;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(panel_title_text("新建分支"));
            ui.label(format!(
                "从分支「{}」的当前提交创建，新分支从同一起点开始。",
                dialog.from_branch
            ));
            ui.add(
                egui::TextEdit::singleline(&mut dialog.name)
                    .hint_text("输入分支名称")
                    .desired_width(260.0),
            );
            ui.horizontal(|ui| {
                if ui.button("创建").clicked() {
                    actions.push(CanonicalAction::ConfirmBranchCreate);
                }
                if ui.button("取消").clicked() {
                    actions.push(CanonicalAction::CancelBranchCreate);
                    keep = false;
                }
            });
        });
        if keep {
            self.index.canonical_branch_create = Some(dialog);
        }
        ui.add_space(6.0);
    }

    /// The submission dialog (line XM1; the publish panel's
    /// in-place successor — publish retired wholesale, user
    /// ruling 2026-12-07 03:29): the two decisions the legacy
    /// push dialog froze into a submission — which showroom
    /// folder the landed item files under, and how wide its
    /// audience is — made HERE, at submission time (the
    /// scope is chosen when the package is submitted,
    /// approved by the corresponding admin, and only after
    /// landing visible inside the chosen range). The tier
    /// wording mirrors the retired panel's verbatim, so the
    /// tier reads the same way it always did; there is no
    /// 「同时公开」 switch and no private tier — an index
    /// that is not submitted is not public at all. The
    /// confirm builds the format-2 package from the local
    /// library and POSTs it to the server's submission
    /// door, and the package enters the standing two-gate
    /// review chain at the gate its scope names. The dialog
    /// is a draft like the management dialog: a failed
    /// submission restores it with the choices intact, and
    /// a language rebuild retires it with the face's other
    /// interaction state.
    fn canonical_submission_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut submission) = self.index.canonical_submission.take() else {
            return;
        };
        let mut keep = true;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(panel_title_text(format!(
                "投稿 · {}",
                submission.title
            )));
            ui.add_space(4.0);
            // ── Where it lands ──
            ui.label("落地到文件夹");
            let priority = self.lang_priority_codes();
            if ui
                .selectable_label(submission.folder_id.is_empty(), "未分类（演示厅根）")
                .clicked()
            {
                submission.folder_id = String::new();
            }
            for folder in &self.folders {
                if s(folder, "scope") != "showroom" {
                    continue;
                }
                let fid = s(folder, "id");
                if fid.is_empty() {
                    continue;
                }
                let path = index_controls::resolve_folder_path(&self.folders, &fid, &priority);
                let label = if path.is_empty() { fid.clone() } else { path };
                if ui.selectable_label(submission.folder_id == fid, label).clicked() {
                    submission.folder_id = fid;
                }
            }
            ui.add_space(6.0);
            // ── How wide ──
            ui.label("公开范围");
            ui.label("审批通过并落地后，条目按此范围公开。");
            for (value, title, hint) in [
                ("org_public", "全公司", "公司全体成员可见，游客亦可浏览"),
                ("parent_org", "上级组织", "本人所在部门的上级节点及其子部门"),
                ("dept_sub", "本部门及子部门", "本人所在部门与下级部门"),
                ("dept", "仅本部门", "只给本人所在部门的直属成员"),
            ] {
                if ui
                    .selectable_label(
                        submission.scope == value,
                        format!("{title} · {hint}"),
                    )
                    .clicked()
                {
                    submission.scope = value.to_string();
                }
            }
            let groups: Vec<(String, String)> = self
                .my_teams
                .iter()
                .map(|g| (s(g, "id"), s(g, "name")))
                .filter(|(id, _)| !id.is_empty())
                .collect();
            if !groups.is_empty() {
                ui.add_space(4.0);
                ui.label("或指定群组");
                for (gid, name) in &groups {
                    let value = format!(
                        "{}{}",
                        qimu_core::store::SCOPE_GROUP_PREFIX,
                        gid
                    );
                    if ui
                        .selectable_label(submission.scope == value, name.as_str())
                        .clicked()
                    {
                        submission.scope = value;
                    }
                }
            }
            ui.add_space(6.0);
            // ── The words ──
            ui.label("投稿说明");
            ui.add(
                egui::TextEdit::multiline(&mut submission.intro)
                    .hint_text("落地条目的简介")
                    .desired_width(320.0)
                    .desired_rows(2),
            );
            ui.add_space(4.0);
            ui.label("审核备注");
            ui.add(
                egui::TextEdit::multiline(&mut submission.note)
                    .hint_text("给审核人的话（可选）")
                    .desired_width(320.0)
                    .desired_rows(2),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("确认投稿").clicked() {
                    actions.push(CanonicalAction::ConfirmSubmission);
                }
                if ui.button("取消").clicked() {
                    actions.push(CanonicalAction::CancelSubmission);
                    keep = false;
                }
            });
        });
        if keep {
            self.index.canonical_submission = Some(submission);
        }
        ui.add_space(6.0);
    }

    /// The working face (#20.1.1): entry cards read through the
    /// canonical resolved read for the presentation language;
    /// every write goes back through the commit door built from
    /// the stored entries.
    fn canonical_work_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        modules: &[Value],
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        // Presentation language is the global content-language
        // preference (line L2 / spec SS2.2): this face holds no
        // language of its own, so a toolbar switch lands here on
        // the very next frame (before line L2 the face's private
        // canonical_lang made the toolbar a no-op on this face).
        let lang = self.pref_lang();
        let mut head_path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            head_path.push_str(&format!("?language={lang}"));
        }
        let head = self.call_work("GET", &head_path, None).ok();
        let stored_entries = head
            .as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let resolved_entries = head
            .as_ref()
            .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();

        // The entry drag's housekeeping (line WJ): the
        // shared EntryPress over the LongPressGate — the
        // press must rest for LONG_PRESS_SECS within the
        // move tolerance before the drag arms, so plain
        // clicks (the title's activation click included)
        // and scroll starts never become drags. Escape
        // aborts an armed drag (this drag carries no
        // payload, so the key is read here directly). While
        // the drag is armed it owns the cards' gestures:
        // the render below reads `entry_drag_armed` and
        // lets no card action fire.
        enum EntryPressStep {
            Keep,
            Cancel,
        }
        let entry_step = match &mut self.index.canonical_entry_press {
            None => EntryPressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Cancel => EntryPressStep::Cancel,
                LongPressStep::Keep | LongPressStep::Arm => EntryPressStep::Keep,
            },
        };
        if matches!(entry_step, EntryPressStep::Cancel) {
            self.index.canonical_entry_press = None;
        }
        if matches!(&self.index.canonical_entry_press, Some(p) if p.gate.armed)
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.index.canonical_entry_press = None;
        }
        let entry_drag_armed = self
            .index
            .canonical_entry_press
            .as_ref()
            .is_some_and(|p| p.gate.armed);

        // Precompute card data (reads happen here, not in closures).
        let pairs = canonical_pair_entries(&stored_entries, &resolved_entries);
        let mut cards: Vec<CanonicalCardData> = Vec::with_capacity(pairs.len());
        for (stored, resolved) in pairs {
            let resolved_id = s(&resolved, "version_id");
            let version_number = self
                .call_work("GET", &format!("/v1/module-versions/{resolved_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let presentation = if lang.is_empty() {
                s(&resolved, "language")
            } else {
                lang.clone()
            };
            let pages = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{resolved_id}/pages?language={presentation}"),
                    None,
                )
                .ok();
            let (page_count, landed_language) = match &pages {
                Some(p) => (
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map_or(0, |list| list.len()),
                    s(p, "language"),
                ),
                None => (0, String::new()),
            };
            // One shared mark (ruling 2026-12-06 00:19): the
            // pages actually presented landed in another language
            // than requested, whichever fallback produced them.
            let missing_translation = if lang.is_empty() {
                false
            } else if !landed_language.is_empty() {
                landed_language.to_ascii_lowercase() != lang.to_ascii_lowercase()
            } else {
                canonical_missing_translation(&resolved, &lang)
            };
            let module_id = canonical_entry_module_id(&stored);
            // The quick strip's feed: the module's formal
            // versions, newest first (the quick strip's
            // own read, taken here with the card's other
            // reads — never inside a closure).
            let strip_versions: Vec<(String, String)> = self
                .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                .ok()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .map(|versions| {
                    let mut formals: Vec<(String, String)> = versions
                        .iter()
                        .filter(|v| s(v, "kind") == "formal")
                        .map(|v| (s(v, "id"), s(v, "number")))
                        .collect();
                    formals.sort_by(|a, b| semver_key(&b.1).cmp(&semver_key(&a.1)));
                    formals
                })
                .unwrap_or_default();
            cards.push(CanonicalCardData {
                module_name: module_names
                    .get(&module_id)
                    .cloned()
                    .unwrap_or_else(|| module_id.clone()),
                module_id,
                version_number,
                resolved_version_id: resolved_id,
                page_count,
                missing_translation,
                is_latest: canonical_policy_is_latest(&s(&stored, "policy_json")),
                stored,
                resolved,
                strip_versions,
            });
        }

        // (The activation-target seat rides the face strip
        // above since line YD — see its note there.)

        // No replace panel renders here: the entry card's
        // 「模块更换」 lands straight on the #30 wall in a
        // multi-select replacement session (user ruling
        // 2026-12-11 — index/insert_session.rs), and no
        // version panel either: 「更换版本」 lands
        // straight on the module's #31 in a change-version
        // session (user rulings 2026-12-04 23:20 /
        // 2026-12-11 — index/change_version_session.rs).

        // No face head above the working wall (user
        // ruling 2026-12-12): the 「条目图墙 · 分支 …」
        // title and its editable note, added 2026-12-11
        // to tell the tabs apart, are not wanted here.
        // The history / pin / submission faces keep
        // their heads.
        let list_id = self.canonical_list_id();
        // The entry drag's geometry, collected with the
        // render: every card's position and frame rect, and
        // every seam's line rect (seam k sits in front of
        // card k; the trailing seam ends the list). The
        // press is built from this geometry after the
        // render, and the resolve reads it for the target
        // seam and its painting.
        let mut entry_card_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut entry_seam_rects: Vec<egui::Rect> = Vec::new();
        // The wall's width arithmetic is the original
        // detail page's (line YD): the cards are laid out
        // against the width outside the scroll area minus
        // the 10pt right reserve the scroll area below
        // carries, and the card's inner width subtracts
        // the frame's whole horizontal footprint (24 of
        // inner margins + the 2×1.5 stroke ring), so the
        // PAINTED card lands exactly on the content box's
        // right edge — the title row's own line.
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt("canonical-entry-list")
            // Right reserve (the original detail faces'
            // form): parks the floating scroll bar in the
            // gap the mount's right line leaves.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                // Seam 0 stands before the first card; each
                // card is followed by its trailing seam (the
                // original wall's rhythm: card, 4px, seam,
                // 4px). A seam's anchor is the neighbouring
                // entry IDs, never the index i.
                let seam_rect = self.canonical_seam_ui(
                    ui,
                    &list_id,
                    None,
                    cards.first().map(|c| canonical_entry_id(&c.stored)),
                    actions,
                );
                entry_seam_rects.push(seam_rect);
                for i in 0..cards.len() {
                    let card = &cards[i];
                    let entry_id = canonical_entry_id(&card.stored);
                    let is_active_card = matches!(
                        self.page_ref.target.current(),
                        crate::page_ref_state::ActivationTarget::Card(card) if card.reference_id == entry_id
                    );
                    let (card_rect, blocked_rects) = self.canonical_entry_card_ui(
                        ui,
                        i,
                        card,
                        &stored_entries,
                        card_inner_width,
                        entry_drag_armed,
                        actions,
                    );
                    entry_card_rects.push((i, card_rect));
                    // While the drag is armed its card is
                    // dimmed out of the wall (the original
                    // wall's painting).
                    if self
                        .index
                        .canonical_entry_press
                        .as_ref()
                        .is_some_and(|p| p.gate.armed && p.pos == i)
                    {
                        ui.painter().rect_filled(
                            card_rect,
                            6.0,
                            palette_color(APP_BG).gamma_multiply(0.55),
                        );
                    }
                    // The missing-translation frame (the
                    // original's missing-counterpart orange,
                    // canonical's one shared mark): colour
                    // only, 1.5px inside — and the active
                    // card's accent frame paints over it
                    // exactly, so an active card reads active.
                    if card.missing_translation {
                        ui.painter().rect_stroke(
                            card_rect,
                            6.0,
                            egui::Stroke::new(1.5, palette_color(CHIP_ORANGE_FG)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if is_active_card {
                        ui.painter().rect_stroke(
                            card_rect,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // Card click activation (spec SS3.2):
                    // the whole card is the click surface,
                    // as on the original wall — a click that
                    // lands on a child seat (a button, a
                    // tile, a strip thumb) belongs to that
                    // seat and never also activates.
                    let interact_pos = ui.input(|i| i.pointer.interact_pos());
                    let over_child = interact_pos.is_some_and(|p| {
                        blocked_rects.iter().any(|rect| rect.contains(p))
                    });
                    if !over_child && !entry_drag_armed {
                        let resp = ui.interact(
                            card_rect,
                            ui.id().with(("canon_entry_card", i)),
                            egui::Sense::click(),
                        );
                        if resp.clicked() {
                            actions.push(CanonicalAction::ActivateCard(entry_id.clone()));
                        }
                    }
                    ui.add_space(4.0);
                    let seam_rect = self.canonical_seam_ui(
                        ui,
                        &list_id,
                        Some(entry_id),
                        cards
                            .get(i + 1)
                            .map(|c| canonical_entry_id(&c.stored)),
                        actions,
                    );
                    entry_seam_rects.push(seam_rect);
                    ui.add_space(4.0);
                }
                if cards.is_empty() {
                    empty_note(ui, "暂无条目：点击任意插入缝上的 ＋ 选择模块加入。");
                }
            });
        // A fresh primary press on a card starts the entry
        // drag's long-press watch (created after the
        // render, from real-built card geometry — the
        // walls' shared discipline). A press while another
        // is live, or while a picker stands over the list,
        // never starts.
        if self.index.canonical_entry_press.is_none()
            && !self.index.canonical_pick_open
            && ui.input(|i| i.pointer.primary_pressed())
        {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if let Some((at, rect)) = entry_card_rects
                    .iter()
                    .find(|(_, r)| r.contains(pos))
                    .map(|(i, r)| (*i, *r))
                {
                    let card = &cards[at];
                    let title = format!("{} · {}", card.module_name, {
                        if card.version_number.is_empty() {
                            "草稿".to_string()
                        } else {
                            format!("v{}", card.version_number)
                        }
                    });
                    let now = ui.input(|i| i.time);
                    self.index.canonical_entry_press = Some(EntryPress {
                        pos: at,
                        title,
                        gate: LongPressGate::start(now, pos),
                        grab: pos - rect.min,
                        size: rect.size(),
                    });
                }
            }
        }
        // The resolve: the target seam lights in the seam
        // language, the ghost rides the pointer (the shared
        // paint_drag_ghost over drag_ghost_rect), and the
        // drop on release lands as a MoveEntryTo — the
        // full-order commit the ↑/↓ buttons use. The drag
        // never activates a seam or a card on the way: the
        // activation target belongs to clicks alone (spec
        // SS3), and the render above has already refused
        // every card action while the drag is armed.
        if let Some(press) = self.index.canonical_entry_press.clone() {
            if press.gate.armed {
                if let Some(pos) =
                    ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                {
                    let target = canonical_entry_drag_target(&entry_card_rects, pos);
                    if let Some(seam) = entry_seam_rects.get(target) {
                        // The active seam is the insert
                        // affordance itself, lit — dragging
                        // and clicking share one exact
                        // insertion line (the original wall's
                        // painting).
                        paint_insert_affordance(ui, *seam, true);
                    }
                    let clip = ui.clip_rect();
                    let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
                    paint_drag_ghost(ui, ghost, &press.title, 1);
                    if ui.input(|i| i.pointer.any_released())
                        && target != press.pos
                        && target != press.pos + 1
                    {
                        actions.push(CanonicalAction::MoveEntryTo(press.pos, target));
                    }
                }
            }
        }
        // The press watch ends with the gesture.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.index.canonical_entry_press = None;
        }
    }

    /// One insertion seam (spec SS3.1): the circular + and the
    /// seam body are two different interaction zones — the +
    /// opens the module picker for this position, the body only
    /// activates the position as the paste/insert target.
    /// Returns the seam line's rect — the entry drag's target
    /// painting (line WJ) keys on it.
    fn canonical_seam_ui(
        &self,
        ui: &mut egui::Ui,
        list_id: &crate::page_ref_state::ListId,
        before: Option<String>,
        after: Option<String>,
        actions: &mut Vec<CanonicalAction>,
    ) -> egui::Rect {
        let anchor = crate::page_ref_state::SeamAnchor {
            list: list_id.clone(),
            before: before.clone(),
            after: after.clone(),
        };
        let active = matches!(
            self.page_ref.target.current(),
            crate::page_ref_state::ActivationTarget::Seam(current) if *current == anchor
        );
        let width = ui.available_width();
        // Clicking a seam only locates it (user ruling
        // 2026-12-11): the seam becomes the activation
        // target and stays lit in the accent form — the
        // one seam behaviour site-wide — and whatever
        // comes next (paste by Ctrl+V / the bottom bar,
        // the picker by the circular +) lands at this
        // position. The strip never expands into a choice
        // row; the seats that row carried （从页面库选 /
        // 插入 PPT 文件 / 粘贴到此位 / 取消定位） live on
        // the seam's right-click menu below, each first
        // locating this seam so its landing is this
        // position.
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
        paint_insert_affordance(ui, rect, resp.hovered() || active);
        // The circular + is a distinct hit target. It alone
        // claims the seam and opens the module picker; the
        // surrounding strip only activates this seam as the
        // paste / insert target (spec SS3.1 — the original
        // kept the same two zones apart for the same reason).
        let plus_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(24.0, 24.0));
        let plus = ui.interact(
            plus_rect,
            ui.id()
                .with(("canonical-insert-plus", before.clone(), after.clone())),
            egui::Sense::click(),
        );
        if plus.clicked() {
            // The + claims its own seam as the insertion
            // position and opens the picker; the position is
            // kept through the whole pick flow (spec SS3.5).
            actions.push(CanonicalAction::ActivateSeam {
                before: before.clone(),
                after: after.clone(),
            });
            actions.push(CanonicalAction::OpenPick);
        } else if resp.clicked() {
            // The seam body only locates this seam as the
            // activation target (spec SS3.1) — no picker,
            // no expansion; a later paste lands here.
            actions.push(CanonicalAction::ActivateSeam {
                before: before.clone(),
                after: after.clone(),
            });
        }
        // The seam's right-click menu: the seats the old
        // activated choice row carried, each locating
        // this seam first so the action lands at this
        // position (the action drain runs in push order).
        resp.context_menu(|ui| {
            if ui.button("定位到此插入缝").clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                ui.close();
            }
            if ui.button("从页面库选").clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::OpenPick);
                ui.close();
            }
            if ui.button("插入 PPT 文件").clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::ImportPptAtSeam);
                ui.close();
            }
            if ui.button("粘贴到此位").clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::Paste);
                ui.close();
            }
            if active && ui.button("取消定位").clicked() {
                actions.push(CanonicalAction::ClearTarget);
                ui.close();
            }
        });
        plus.on_hover_text("从页面库选择并插入");
        resp.on_hover_text("点击定位到此插入缝；之后粘贴将落到此处");
        rect
    }

    /// One entry card on the working face, in the original
    /// detail page's entry-card form (line YD): the square
    /// card frame at (12, 12, 9, 9) inner margins, a 220px
    /// minimum height, the presented group's page tiles
    /// wrapping inside the left cover column, and the right
    /// column carrying the chip row (position, the
    /// missing-translation mark, the module title, the
    /// policy chip, the page count), the right-aligned
    /// small action buttons, the marks row and the version
    /// quick strip. Every canonical seat the UV-era card
    /// carried lands here: the policy toggle (with its
    /// slot-block greying), the ↑/↓ reorder pair, module
    /// replacement, version change and entry delete ride
    /// the button cluster; copy / cut stay on the bottom
    /// bar's seats for this face (line XT-3), which read
    /// the same active entry. Returns the card's frame
    /// rect and the child seats' rects — a click landing
    /// on any of them belongs to that seat, never to the
    /// card's own activation click (the original wall's
    /// blocked-rects discipline).
    #[allow(clippy::too_many_arguments)]
    fn canonical_entry_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        card: &CanonicalCardData,
        stored_entries: &[Value],
        card_inner_width: f32,
        entry_drag_armed: bool,
        actions: &mut Vec<CanonicalAction>,
    ) -> (egui::Rect, Vec<egui::Rect>) {
        let entry_id = canonical_entry_id(&card.stored);
        let mut blocked_rects: Vec<egui::Rect> = Vec::new();
        let column_gap = 16.0;
        let thumb_gap = ui.spacing().item_spacing.x;
        // The presented group's whole page list is the tile
        // span (the original's rule): an empty version
        // still paints its one placeholder tile.
        let tile_pages: Vec<usize> = if card.resolved_version_id.is_empty() {
            Vec::new()
        } else if card.page_count == 0 {
            vec![0]
        } else {
            (0..card.page_count).collect()
        };
        // The cover column's width adapts to the list's
        // length, the original's arithmetic verbatim: a
        // version with exactly ONE page keeps the
        // pre-adaptive cover width (half the inner width,
        // clamped); longer lists spread to at most three
        // tile columns while the right column keeps its
        // 240 floor.
        let cover_width = if tile_pages.len() == 1 && card.page_count == 1 {
            ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0)
        } else {
            let n = tile_pages.len().max(1);
            let cols = n.min(3) as f32;
            let want = cols * 188.0 + (cols - 1.0) * thumb_gap;
            let max_w = (card_inner_width - column_gap - 240.0).max(240.0);
            want.clamp(240.0, max_w)
        };
        let frame_resp = card_frame_square()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
                ui.set_min_width(card_inner_width);
                ui.set_min_height(220.0);
                ui.vertical(|ui| {
                    ui.set_width(card_inner_width);
                    ui.horizontal(|ui| {
                        // LEFT — the presented group's page
                        // tiles wrap inside the cover column.
                        ui.vertical(|ui| {
                            ui.set_width(cover_width);
                            if card.resolved_version_id.is_empty() {
                                ui.label(tr("无可用版本"));
                            } else {
                                let vid = card.resolved_version_id.clone();
                                let n = tile_pages.len();
                                let columns = if n <= 1 {
                                    1
                                } else {
                                    ((cover_width + thumb_gap) / 190.0).floor().max(1.0) as usize
                                };
                                let tile_w = if columns == 1 {
                                    cover_width
                                } else {
                                    (cover_width - thumb_gap * (columns - 1) as f32)
                                        / columns as f32
                                };
                                for (row_start, chunk) in
                                    tile_pages.chunks(columns.max(1)).enumerate()
                                {
                                    if row_start > 0 {
                                        ui.add_space(thumb_gap);
                                    }
                                    ui.horizontal(|ui| {
                                        for &page in chunk {
                                            // A tile's double
                                            // click opens the
                                            // page in the
                                            // lightbox — the
                                            // canonical
                                            // counterpart of
                                            // the original's
                                            // open_entry_light
                                            // (open_canonical_
                                            // light over the
                                            // resolved version).
                                            let tile_resp =
                                                self.thumb_response(ui, &vid, page, tile_w, false);
                                            blocked_rects.push(tile_resp.rect);
                                            if tile_resp.double_clicked() && !entry_drag_armed {
                                                self.open_canonical_light(&vid, page);
                                            }
                                        }
                                    });
                                }
                            }
                        });
                        ui.add_space(column_gap);
                        // RIGHT — chips, buttons, marks, strip.
                        ui.vertical(|ui| {
                            ui.set_width((card_inner_width - cover_width - column_gap).max(0.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                chip(
                                    ui,
                                    &format!("{}", pos + 1),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                );
                                // The missing-translation mark
                                // rides directly behind the
                                // page number (ruling
                                // 2026-12-03): solid bright
                                // red, white text.
                                if card.missing_translation {
                                    chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                                }
                                let title_w = (ui.available_width() - 150.0).clamp(72.0, 220.0);
                                // The title in a fixed-width
                                // left-aligned box (the
                                // original's construction —
                                // a sized container would
                                // centre the text against
                                // the label's own alignment).
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_w, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(card.module_name.as_str())
                                                    .strong()
                                                    .size(13.5)
                                                    .color(palette_color(TEXT_MAIN)),
                                            )
                                            .truncate()
                                            .halign(egui::Align::LEFT),
                                        );
                                    },
                                );
                                if card.is_latest {
                                    chip(
                                        ui,
                                        tr("保持最新"),
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                } else {
                                    let lock_label = if card.version_number.is_empty() {
                                        tr("版本锁定").to_string()
                                    } else {
                                        format!("{} v{}", tr("版本锁定"), card.version_number)
                                    };
                                    chip(
                                        ui,
                                        &lock_label,
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                if card.page_count > 0 {
                                    chip(
                                        ui,
                                        &format!("{} 页", card.page_count),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                                // The marks ride this same
                                // chip row (user ruling
                                // 2026-12-12: the review
                                // tag in the original tag
                                // position, never a row of
                                // its own): the draft mark
                                // (a resolved draft — read
                                // off the presented
                                // version's number, never
                                // stored on the entry) and
                                // the presented version's
                                // review mark borrowed onto
                                // the card (ruling
                                // 2026-12-04 22:38), read
                                // live so the toolbar
                                // toggle lands in the same
                                // frame.
                                if card.version_number.is_empty()
                                    && !card.resolved_version_id.is_empty()
                                {
                                    chip(
                                        ui,
                                        tr("草稿"),
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                self.paint_review_chip_for(ui, &card.resolved_version_id);
                                // The card's action cluster,
                                // right-aligned on the same
                                // row (the original's seats):
                                // delete, module replacement,
                                // the policy toggle, version
                                // change — plus the canonical
                                // ↑/↓ reorder pair, which has
                                // no original counterpart on
                                // the card and rides at the
                                // cluster's inner end.
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let delete_resp = ui
                                            .add_enabled(
                                                !entry_drag_armed,
                                                egui::Button::new(
                                                    egui::RichText::new("删除")
                                                        .size(11.5)
                                                        .color(palette_color(ROSE)),
                                                ),
                                            )
                                            .on_hover_text("从这个索引移除这个条目（模块保留）");
                                        blocked_rects.push(delete_resp.rect);
                                        if delete_resp.clicked() {
                                            actions.push(CanonicalAction::DeleteEntry(pos));
                                        }
                                        let maint_resp = ui
                                            .add_enabled(
                                                !entry_drag_armed && !card.module_id.is_empty(),
                                                egui::Button::new(
                                                    egui::RichText::new(tr("模块更换")).size(11.5),
                                                ),
                                            )
                                            .on_hover_text("到选页页为这个条目更换引用的模块");
                                        blocked_rects.push(maint_resp.rect);
                                        if maint_resp.clicked() {
                                            actions.push(CanonicalAction::OpenReplace(
                                                entry_id.clone(),
                                            ));
                                        }
                                        // The policy toggle: the
                                        // button speaks the
                                        // ACTION in both states
                                        // (the original's form —
                                        // the chip above carries
                                        // the state). Following:
                                        // the accent pill, a
                                        // click locks the
                                        // presented version.
                                        // Locked: the plain
                                        // button, a click
                                        // releases to follow-
                                        // latest. A sibling
                                        // holding the target
                                        // slot greys it with
                                        // the reason on hover
                                        // (the standing pre-
                                        // check; the core slot
                                        // check stays final).
                                        let toggle_block = canonical_toggle_block_reason(
                                            stored_entries,
                                            &card.stored,
                                            &card.resolved,
                                        );
                                        let toggle_resp = if card.is_latest {
                                            ui.add_enabled(
                                                !entry_drag_armed && toggle_block.is_none(),
                                                egui::Button::new(
                                                    egui::RichText::new(tr("保持最新"))
                                                        .size(11.5)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(ACCENT)
                                                .corner_radius(5),
                                            )
                                            .on_hover_text("锁定当前版本")
                                        } else {
                                            ui.add_enabled(
                                                !entry_drag_armed && toggle_block.is_none(),
                                                egui::Button::new(
                                                    egui::RichText::new(tr("保持最新")).size(11.5),
                                                ),
                                            )
                                        };
                                        let toggle_resp = match toggle_block {
                                            Some(reason) => {
                                                toggle_resp.on_disabled_hover_text(reason)
                                            }
                                            None => toggle_resp,
                                        };
                                        blocked_rects.push(toggle_resp.rect);
                                        if toggle_resp.clicked() {
                                            actions.push(CanonicalAction::TogglePolicy(pos));
                                        }
                                        let version_resp = ui
                                            .add_enabled(
                                                !entry_drag_armed,
                                                egui::Button::new(
                                                    egui::RichText::new(tr("更换版本"))
                                                        .size(11.5)
                                                        .color(palette_color(ACCENT_DEEP)),
                                                ),
                                            )
                                            .on_hover_text(tr(
                                                "到该模块的版本管理选择版本，确认后切换这个条目引用的版本",
                                            ));
                                        blocked_rects.push(version_resp.rect);
                                        if version_resp.clicked() {
                                            actions.push(CanonicalAction::OpenVersion(
                                                entry_id.clone(),
                                            ));
                                        }
                                        let down_resp = ui.add_enabled(
                                            !entry_drag_armed,
                                            egui::Button::new(egui::RichText::new("↓").size(11.5)),
                                        );
                                        blocked_rects.push(down_resp.rect);
                                        if down_resp.clicked() {
                                            actions.push(CanonicalAction::MoveEntry(pos, false));
                                        }
                                        let up_resp = ui.add_enabled(
                                            !entry_drag_armed,
                                            egui::Button::new(egui::RichText::new("↑").size(11.5)),
                                        );
                                        blocked_rects.push(up_resp.rect);
                                        if up_resp.clicked() {
                                            actions.push(CanonicalAction::MoveEntry(pos, true));
                                        }
                                    },
                                );
                            });
                            // Version quick strip (the
                            // original's .entry-quick): one
                            // small card per formal version
                            // of the entry's module, new to
                            // old — thumbnail + version
                            // number; the presented one
                            // carries the accent frame. A
                            // single click switches the
                            // entry through ChangeVersion
                            // (its landing rule decides
                            // latest vs locked); a double
                            // click previews the version in
                            // the lightbox and does NOT
                            // switch (the original's
                            // arbitration — the branch order
                            // is the arbitration). Overflow
                            // goes to the module's #31
                            // change-version session, the
                            // same seat the 更换版本 button
                            // opens.
                            if !card.strip_versions.is_empty() {
                                let cur_id = card.resolved_version_id.clone();
                                let max_quick = ((ui.available_width() + 8.0) / 168.0)
                                    .floor()
                                    .clamp(1.0, 6.0)
                                    as usize;
                                let shown = max_quick.min(card.strip_versions.len());
                                ui.horizontal_wrapped(|ui| {
                                    for (vid, number) in card.strip_versions.iter().take(shown) {
                                        let is_cur = *vid == cur_id;
                                        ui.vertical(|ui| {
                                            let thumb_resp =
                                                self.thumb_response(ui, vid, 0, 160.0, is_cur);
                                            blocked_rects.push(thumb_resp.rect);
                                            if thumb_resp.double_clicked() && !entry_drag_armed {
                                                self.open_canonical_light(vid, 0);
                                            } else if thumb_resp.clicked()
                                                && !entry_drag_armed
                                                && !is_cur
                                            {
                                                actions.push(CanonicalAction::ChangeVersion {
                                                    entry_id: entry_id.clone(),
                                                    version_id: vid.clone(),
                                                });
                                            }
                                            ui.label(
                                                egui::RichText::new(format!("v{number}"))
                                                    .size(10.5)
                                                    .color(palette_color(if is_cur {
                                                        ACCENT_DEEP
                                                    } else {
                                                        TEXT_WEAK
                                                    })),
                                            );
                                        });
                                    }
                                    if shown < card.strip_versions.len() {
                                        let more_resp = ui.button(craft_i18n::fmt(
                                            tr("更多 · +{n}"),
                                            &[(
                                                "n",
                                                (card.strip_versions.len() - shown)
                                                    .to_string()
                                                    .as_str(),
                                            )],
                                        ));
                                        blocked_rects.push(more_resp.rect);
                                        if more_resp.clicked() && !entry_drag_armed {
                                            actions.push(CanonicalAction::OpenVersion(
                                                entry_id.clone(),
                                            ));
                                        }
                                    }
                                });
                            }
                        });
                    });
                });
            });
        (frame_resp.response.rect, blocked_rects)
    }

    /// One read-only entry card (line YD): the same card
    /// form as the working face's, inert — the original
    /// snapshot wall rendered its entries through the very
    /// same entry card with its live seats removed, and
    /// the canonical history and pin faces are that wall's
    /// counterparts. Cover column and chip row as on the
    /// working card; no button cluster and no quick strip
    /// (a read-only face has nothing to switch — the
    /// policy and page chips carry the entry's facts, and
    /// the caller's note line rides under them, the
    /// snapshot card's own seat).
    #[allow(clippy::too_many_arguments)]
    fn canonical_entry_card_readonly(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        name: &str,
        version_id: &str,
        version_number: &str,
        is_latest: bool,
        page_count: usize,
        note: Option<&str>,
        card_inner_width: f32,
    ) {
        let column_gap = 16.0;
        let thumb_gap = ui.spacing().item_spacing.x;
        let tile_pages: Vec<usize> = if version_id.is_empty() {
            Vec::new()
        } else if page_count == 0 {
            vec![0]
        } else {
            (0..page_count).collect()
        };
        let cover_width = if tile_pages.len() == 1 && page_count == 1 {
            ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0)
        } else {
            let n = tile_pages.len().max(1);
            let cols = n.min(3) as f32;
            let want = cols * 188.0 + (cols - 1.0) * thumb_gap;
            let max_w = (card_inner_width - column_gap - 240.0).max(240.0);
            want.clamp(240.0, max_w)
        };
        card_frame_square()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
                ui.set_min_width(card_inner_width);
                ui.set_min_height(220.0);
                ui.vertical(|ui| {
                    ui.set_width(card_inner_width);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(cover_width);
                            if version_id.is_empty() {
                                ui.label(tr("无可用版本"));
                            } else {
                                let n = tile_pages.len();
                                let columns = if n <= 1 {
                                    1
                                } else {
                                    ((cover_width + thumb_gap) / 190.0).floor().max(1.0) as usize
                                };
                                let tile_w = if columns == 1 {
                                    cover_width
                                } else {
                                    (cover_width - thumb_gap * (columns - 1) as f32)
                                        / columns as f32
                                };
                                for (row_start, chunk) in
                                    tile_pages.chunks(columns.max(1)).enumerate()
                                {
                                    if row_start > 0 {
                                        ui.add_space(thumb_gap);
                                    }
                                    ui.horizontal(|ui| {
                                        for &page in chunk {
                                            // Inert tiles: the
                                            // response is
                                            // deliberately
                                            // unused — a
                                            // read-only face
                                            // opens nothing.
                                            let _ = self.thumb_response(
                                                ui, version_id, page, tile_w, false,
                                            );
                                        }
                                    });
                                }
                            }
                        });
                        ui.add_space(column_gap);
                        ui.vertical(|ui| {
                            ui.set_width((card_inner_width - cover_width - column_gap).max(0.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                chip(
                                    ui,
                                    &format!("{}", pos + 1),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                );
                                let title_w = (ui.available_width() - 150.0).clamp(72.0, 220.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_w, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(name)
                                                    .strong()
                                                    .size(13.5)
                                                    .color(palette_color(TEXT_MAIN)),
                                            )
                                            .truncate()
                                            .halign(egui::Align::LEFT),
                                        );
                                    },
                                );
                                if is_latest {
                                    chip(
                                        ui,
                                        tr("保持最新"),
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                } else {
                                    let lock_label = if version_number.is_empty() {
                                        tr("版本锁定").to_string()
                                    } else {
                                        format!("{} v{}", tr("版本锁定"), version_number)
                                    };
                                    chip(
                                        ui,
                                        &lock_label,
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                if page_count > 0 {
                                    chip(
                                        ui,
                                        &format!("{} 页", page_count),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                                // The review chip rides
                                // this chip row (ruling
                                // 2026-12-12), read live.
                                self.paint_review_chip_for(ui, version_id);
                            });
                            if let Some(note) = note {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(note)
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        });
                    });
                });
            });
    }

    /// The history face (#20.1.1 历史版本）, rebuilt on the
    /// original HTML prototype's version band （版本带 ·
    /// 发布版本（tag)): a grid of version cards — big version
    /// chip, state badge, one big thumbnail (the snapshot's
    /// first entry's cover page, user ruling 2026-12-12),
    /// and a caption block — each card opening that
    /// commit's read-only snapshot wall under the prototype's
    /// amber old-page banner. Canonical commits carry no
    /// release tag, so the card's big chip is the commit's
    /// short id and the newest commit wears 当前提交 where
    /// the prototype's newest tag wears 当前发布版. The
    /// two-commit comparison pick (line YV) and 发布此提交到
    /// 钉板 are canonical capabilities the prototype face
    /// does not carry; their seats stay — the pick toggle on
    /// each card's head row, the publish button in the
    /// snapshot banner where the prototype puts 导出当时整稿
    /// (no canonical export-this-commit seat exists). The
    /// snapshot read resolves through the same chain as the
    /// working face (ruling 2026-12-06 00:16 — a trashed
    /// fixed target lands on the latest formal here too, so
    /// published content can drift with deletions). No back
    /// link in the banner: the fold back to the list is the
    /// bottom bar's back button (back convergence, user
    /// ruling 2026-12-06 17:50), where the prototype's
    /// banner carries 返回当前版.
    fn canonical_history_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        let lang = self.pref_lang();
        let open = self.index.canonical_history.clone().unwrap_or_default();
        if open.is_empty() {
            let commits = self
                .call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                    None,
                )
                .ok()
                .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            // The two-commit comparison's pick bar (line
            // YV): each card below carries a pick toggle;
            // with two commits picked, this bar opens the
            // diff.
            let picks = self.index.canonical_compare_picks.clone();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("勾选两个提交，对比它们的条目差异")
                        .color(palette_color(TEXT_WEAK)),
                );
                if picks.len() == 2 && btn_default(ui, "开始对比").clicked() {
                    actions.push(CanonicalAction::OpenCompare);
                }
            });
            ui.add_space(6.0);
            if commits.is_empty() {
                empty_note(ui, "这个分支还没有提交。");
                return;
            }
            // Each card's snapshot facts (entry count and
            // the cover version — the snapshot's first
            // entry as resolved for the presentation
            // language, the wall card's cover derivation)
            // are read ahead of the render, like the
            // snapshot wall's rows.
            let mut cards: Vec<(String, String, String, usize, String)> = Vec::new();
            for commit in &commits {
                let commit_id = s(commit, "id");
                let mut path =
                    format!("/v1/module-indexes/{index_id}/commits/{commit_id}");
                if !lang.is_empty() {
                    path.push_str(&format!("?language={lang}"));
                }
                let entries = self
                    .call_work("GET", &path, None)
                    .ok()
                    .and_then(|v| v.get("entries").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let cover = entries
                    .first()
                    .map(|entry| s(entry, "version_id"))
                    .unwrap_or_default();
                cards.push((
                    commit_id,
                    s(commit, "message"),
                    fmt_time(i(commit, "created_ms")),
                    entries.len(),
                    cover,
                ));
            }
            let body_w = ui.available_width() - 10.0;
            egui::ScrollArea::vertical()
                .id_salt("canonical-commit-list")
                // The detail faces' right reserve (line YD,
                // the original history view's own form).
                .content_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    // Pin the content to the width measured
                    // outside (the #30 wrap discipline);
                    // the band cards grid at the prototype
                    // vh-card's 248-300px measure (280
                    // minimum, the walls' shared count).
                    ui.set_max_width(body_w);
                    let prev_spacing = ui.spacing().item_spacing;
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    let (columns, card_w) = showroom_columns_for_width(body_w, 280.0);
                    for (row_no, row) in cards.chunks(columns).enumerate() {
                        ui.horizontal_top(|ui| {
                            for (col_no, (commit_id, message, time, entry_count, cover)) in
                                row.iter().enumerate()
                            {
                                let is_current = row_no == 0 && col_no == 0;
                                let pick_no =
                                    picks.iter().position(|pick| pick == commit_id);
                                let mut blocked_rects: Vec<egui::Rect> = Vec::new();
                                let frame_resp = card_frame_square()
                                    .inner_margin(egui::Margin {
                                        left: 10,
                                        right: 10,
                                        top: 10,
                                        bottom: 10,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 20.0);
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                // The prototype's
                                                // vh-bigver chip.
                                                if is_current {
                                                    chip(
                                                        ui,
                                                        &commit_id
                                                            [..commit_id.len().min(8)],
                                                        palette_color(ACCENT_DEEP),
                                                        CHIP_BLUE_BG,
                                                    );
                                                    chip(
                                                        ui,
                                                        tr("当前提交"),
                                                        palette_color(CHIP_GREEN_FG),
                                                        CHIP_GREEN_BG,
                                                    );
                                                } else {
                                                    chip(
                                                        ui,
                                                        &commit_id
                                                            [..commit_id.len().min(8)],
                                                        palette_color(CHIP_GRAY_FG),
                                                        CHIP_GRAY_BG,
                                                    );
                                                    chip(
                                                        ui,
                                                        tr("历史版本 · 只读"),
                                                        palette_color(CHIP_GRAY_FG),
                                                        CHIP_GRAY_BG,
                                                    );
                                                }
                                                let pick_label = match pick_no {
                                                    Some(no) => format!("已选 {}", no + 1),
                                                    None => "＋对比".to_string(),
                                                };
                                                let pick_resp = ui.small_button(pick_label);
                                                blocked_rects.push(pick_resp.rect);
                                                if pick_resp.clicked() {
                                                    actions.push(
                                                        CanonicalAction::ToggleComparePick(
                                                            commit_id.clone(),
                                                        ),
                                                    );
                                                }
                                            });
                                            // One big thumbnail:
                                            // the snapshot's first
                                            // entry's cover page
                                            // at the card's full
                                            // inner width (user
                                            // ruling 2026-12-12,
                                            // replacing the
                                            // prototype's three
                                            // entry minis). An
                                            // empty snapshot
                                            // keeps the same
                                            // 16:9 seat as a
                                            // placeholder ground
                                            // naming itself; a
                                            // cover not yet
                                            // rendered paints
                                            // thumb_response's
                                            // ground until the
                                            // texture lands.
                                            ui.add_space(9.0);
                                            if cover.is_empty() {
                                                let w = card_w - 20.0;
                                                let (rect, _) = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(w, w * 9.0 / 16.0),
                                                        egui::Sense::hover(),
                                                    );
                                                let painter = ui.painter();
                                                painter.rect_filled(
                                                    rect,
                                                    6.0,
                                                    palette_color(HOVER_BG),
                                                );
                                                let font = egui::TextStyle::Body
                                                    .resolve(ui.style());
                                                let g = painter.layout_no_wrap(
                                                    "（无条目）".to_string(),
                                                    font,
                                                    palette_color(TEXT_WEAK),
                                                );
                                                painter.galley(
                                                    egui::pos2(
                                                        rect.center().x
                                                            - g.size().x / 2.0,
                                                        rect.center().y
                                                            - g.size().y / 2.0,
                                                    ),
                                                    g,
                                                    palette_color(TEXT_WEAK),
                                                );
                                            } else {
                                                let _ = self.thumb_response(
                                                    ui,
                                                    cover,
                                                    0,
                                                    card_w - 20.0,
                                                    false,
                                                );
                                            }
                                            // The prototype's
                                            // vh-caption block.
                                            ui.add_space(8.0);
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "提交说明：{message}\n提交时间：{time} · 快照：{entry_count} 条目\n点开看当时整页图墙 →"
                                                ))
                                                .size(11.5)
                                                .color(palette_color(TEXT_WEAK)),
                                            );
                                        });
                                    });
                                // The whole card opens the
                                // snapshot, as on the
                                // prototype's band; a click
                                // on the pick toggle belongs
                                // to that seat (the walls'
                                // blocked-rect discipline).
                                let interact_pos = ui.input(|i| i.pointer.interact_pos());
                                let over_child = interact_pos.is_some_and(|p| {
                                    blocked_rects.iter().any(|rect| rect.contains(p))
                                });
                                if !over_child {
                                    let resp = ui.interact(
                                        frame_resp.response.rect,
                                        ui.id().with(("canon_history_card", commit_id)),
                                        egui::Sense::click(),
                                    );
                                    if resp.clicked() {
                                        actions.push(CanonicalAction::OpenHistory(
                                            commit_id.clone(),
                                        ));
                                    }
                                    if resp.hovered() {
                                        ui.painter().rect_stroke(
                                            frame_resp.response.rect,
                                            6.0,
                                            egui::Stroke::new(
                                                1.0,
                                                palette_color(ACCENT),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                }
                            }
                        });
                    }
                    ui.spacing_mut().item_spacing = prev_spacing;
                });
            return;
        }
        let mut path = format!("/v1/module-indexes/{index_id}/commits/{open}");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let entries = self
            .call_work("GET", &path, None)
            .ok()
            .and_then(|v| v.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        // The open commit's entries render as read-only
        // entry cards (line YD — the original snapshot
        // wall's form), their facts read ahead of the
        // render like the working face's.
        let mut rows: Vec<(String, String, String, bool, usize)> = Vec::new();
        for entry in &entries {
            let module_id = canonical_entry_module_id(entry);
            let name = module_names.get(&module_id).cloned().unwrap_or(module_id);
            let version_id = s(entry, "version_id");
            let number = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let entry_lang = {
                let l = s(entry, "language");
                if l.is_empty() {
                    lang.clone()
                } else {
                    l
                }
            };
            let page_count = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}/pages?language={entry_lang}"),
                    None,
                )
                .ok()
                .and_then(|p| {
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map(|list| list.len())
                })
                .unwrap_or(0);
            rows.push((
                name,
                version_id,
                number,
                canonical_policy_is_latest(&s(entry, "policy_json")),
                page_count,
            ));
        }
        let total_pages: usize = rows.iter().map(|row| row.4).sum();
        // The prototype's old-page banner: amber strip
        // naming the version and its snapshot size, the
        // action button at its right end.
        egui::Frame::new()
            .fill(CHIP_ORANGE_BG)
            .stroke(egui::Stroke::new(1.0, palette_color(CHIP_ORANGE_FG)))
            .corner_radius(6.0)
            .inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 11,
                bottom: 11,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.label(
                        egui::RichText::new(format!(
                            "历史版本 {} · 只读",
                            &open[..open.len().min(8)]
                        ))
                        .strong()
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "按该提交的条目快照呈现 · 共 {} 条目 / {} 页",
                            rows.len(),
                            total_pages
                        ))
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if btn_default(ui, "发布此提交到钉板").clicked() {
                                actions.push(CanonicalAction::PublishPins(open.clone()));
                            }
                        },
                    );
                });
            });
        ui.add_space(14.0);
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt("canonical-history-entries")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                for (pos, (name, version_id, number, is_latest, page_count)) in
                    rows.iter().enumerate()
                {
                    self.canonical_entry_card_readonly(
                        ui,
                        pos,
                        name,
                        version_id,
                        number,
                        *is_latest,
                        *page_count,
                        None,
                        card_inner_width,
                    );
                    ui.add_space(8.0);
                }
            });
    }

    /// The history face's two-commit comparison (line YV):
    /// the picked pair's stored entry sets, diffed in the
    /// core and presented read-only in four groups — added,
    /// removed, slot-changed, order-changed. Nothing here
    /// writes; closing returns to the commit list.
    fn canonical_compare_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some((from_id, to_id)) = self.index.canonical_compare.clone() else {
            return;
        };
        let branch = self.index.canonical_branch.clone();
        let commits = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                None,
            )
            .ok()
            .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let caption = |commit_id: &str| -> String {
            commits
                .iter()
                .find(|commit| s(commit, "id") == commit_id)
                .map(|commit| {
                    format!(
                        "{} · {} · {}",
                        s(commit, "message"),
                        &commit_id[..commit_id.len().min(8)],
                        fmt_time(
                            commit
                                .get("created_ms")
                                .and_then(Value::as_i64)
                                .unwrap_or_default(),
                        )
                    )
                })
                .unwrap_or_else(|| commit_id[..commit_id.len().min(8)].to_string())
        };
        ui.horizontal(|ui| {
            ui.label(panel_title_text("提交对比".to_string()));
            if btn_default(ui, "关闭对比").clicked() {
                actions.push(CanonicalAction::CloseCompare);
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!("较早：{}", caption(&from_id)))
                .color(palette_color(TEXT_WEAK)),
        );
        ui.label(
            egui::RichText::new(format!("较新：{}", caption(&to_id)))
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(10.0);
        let response = self.call_work(
            "GET",
            &format!("/v1/module-indexes/{index_id}/compare?from={from_id}&to={to_id}"),
            None,
        );
        let diff = response
            .as_ref()
            .ok()
            .and_then(|v| v.get("diff").cloned())
            .unwrap_or(Value::Null);
        // Every display line is computed ahead of the scroll
        // area, like the history snapshot wall's rows: module
        // names from the face's map, version numbers from the
        // version records, slot texts from the stored policy
        // modes the diff reports.
        let failed = diff.is_null();
        let mut sections: Vec<(String, Vec<String>)> = Vec::new();
        if !failed {
            let rows_of = |key: &str| -> Vec<Value> {
                diff.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
            };
            let added = rows_of("added");
            let removed = rows_of("removed");
            let slot_changes = rows_of("slot_changes");
            let moved = rows_of("moved");
            if added.is_empty() && removed.is_empty() && slot_changes.is_empty() && moved.is_empty() {
                sections.push(("".to_string(), vec!["两个提交的条目完全一致。".to_string()]));
            } else {
                let number_of = |version_id: &str| -> String {
                    self.call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                        .ok()
                        .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                        .unwrap_or_default()
                };
                let slot_text = |latest: bool, version_id: &str| -> String {
                    if latest {
                        "保持最新".to_string()
                    } else {
                        let number = number_of(version_id);
                        if number.is_empty() {
                            "固定版本".to_string()
                        } else {
                            format!("固定 v{number}")
                        }
                    }
                };
                let name_of = |module_id: &str| -> String {
                    module_names
                        .get(module_id)
                        .cloned()
                        .unwrap_or_else(|| module_id.to_string())
                };
                let flag = |row: &Value, key: &str| -> bool {
                    row.get(key).and_then(Value::as_bool).unwrap_or(false)
                };
                let pos = |row: &Value, key: &str| -> i64 {
                    row.get(key).and_then(Value::as_i64).unwrap_or_default() + 1
                };
                if !added.is_empty() {
                    let lines = added
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · {} · 第 {} 位",
                                name_of(&s(row, "module_id")),
                                slot_text(flag(row, "latest"), &s(row, "version_id")),
                                pos(row, "position_to")
                            )
                        })
                        .collect();
                    sections.push((format!("新增条目（{}）", added.len()), lines));
                }
                if !removed.is_empty() {
                    let lines = removed
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · {} · 原第 {} 位",
                                name_of(&s(row, "module_id")),
                                slot_text(flag(row, "latest"), &s(row, "version_id")),
                                pos(row, "position_from")
                            )
                        })
                        .collect();
                    sections.push((format!("删除条目（{}）", removed.len()), lines));
                }
                if !slot_changes.is_empty() {
                    let lines = slot_changes
                        .iter()
                        .map(|row| {
                            let from_module = s(row, "from_module_id");
                            let to_module = s(row, "to_module_id");
                            let name = if from_module == to_module {
                                name_of(&to_module)
                            } else {
                                format!("{} → {}", name_of(&from_module), name_of(&to_module))
                            };
                            format!(
                                "{} · {} → {}",
                                name,
                                slot_text(flag(row, "from_latest"), &s(row, "from_version_id")),
                                slot_text(flag(row, "to_latest"), &s(row, "to_version_id"))
                            )
                        })
                        .collect();
                    sections.push((format!("版本槽变化（{}）", slot_changes.len()), lines));
                }
                if !moved.is_empty() {
                    let lines = moved
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · 第 {} 位 → 第 {} 位",
                                name_of(&s(row, "module_id")),
                                pos(row, "position_from"),
                                pos(row, "position_to")
                            )
                        })
                        .collect();
                    sections.push((format!("顺序变化（{}）", moved.len()), lines));
                }
            }
        }
        egui::ScrollArea::vertical()
            .id_salt("canonical-compare")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if failed {
                    empty_note(ui, "对比读取失败，请稍后重试。");
                    return;
                }
                for (header, lines) in &sections {
                    if !header.is_empty() {
                        ui.label(egui::RichText::new(header).strong());
                        ui.add_space(4.0);
                    }
                    for line in lines {
                        ui.label(line);
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                }
            });
    }

    /// The pin board (the published face): the frozen set beside
    /// its entries resolved through the unified chain, so drift
    /// after deletions/consumptions is visible, never hidden.
    fn canonical_pins_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let lang = self.pref_lang();
        let mut path = format!("/v1/module-indexes/{index_id}/pins");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let pins = self.call_work("GET", &path, None).ok();
        let pin_set = pins
            .as_ref()
            .and_then(|p| p.get("pin_set").cloned())
            .unwrap_or(Value::Null);
        let entries = pins
            .as_ref()
            .and_then(|p| p.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        if pin_set.is_null() {
            ui.label(egui::RichText::new("尚未发布到钉板。").color(palette_color(TEXT_WEAK)));
            let branch = self.index.canonical_branch.clone();
            let head_commit_id = self
                .call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/branches/{branch}"),
                    None,
                )
                .ok()
                .and_then(|h| h.get("head").map(|c| s(c, "id")))
                .unwrap_or_default();
            if !head_commit_id.is_empty() && btn_default(ui, "发布当前头部").clicked() {
                actions.push(CanonicalAction::PublishPins(head_commit_id.clone()));
            }
            return;
        }
        ui.horizontal(|ui| {
            let commit_id = s(&pin_set, "commit_id");
            ui.label(format!("钉板提交 {}", &commit_id[..commit_id.len().min(8)]));
            if btn_default(ui, "清除钉板").clicked() {
                actions.push(CanonicalAction::ClearPins);
            }
        });
        ui.add_space(10.0);
        let frozen = pin_set
            .get("pins")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // The frozen set's entries render as read-only
        // entry cards (line YD — the original snapshot
        // wall's form), resolved through the unified
        // chain; the drift against the frozen row rides
        // the card's note line, the snapshot card's own
        // disclosure seat, so drift is visible on the
        // card and never hidden in a text row.
        let mut rows: Vec<(String, String, String, bool, usize, Option<String>)> = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let module_id = canonical_entry_module_id(entry);
            let name = module_names.get(&module_id).cloned().unwrap_or(module_id);
            let version_id = s(entry, "version_id");
            let number = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let entry_lang = {
                let l = s(entry, "language");
                if l.is_empty() {
                    lang.clone()
                } else {
                    l
                }
            };
            let page_count = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}/pages?language={entry_lang}"),
                    None,
                )
                .ok()
                .and_then(|p| {
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map(|list| list.len())
                })
                .unwrap_or(0);
            let frozen_id = frozen
                .get(i)
                .map(|p| s(p, "version_id"))
                .unwrap_or_default();
            let note = if frozen_id == version_id {
                None
            } else {
                Some("已随解析链漂移：当前呈现的版本与钉板冻结的版本不一致".to_string())
            };
            rows.push((
                name,
                version_id,
                number,
                canonical_policy_is_latest(&s(entry, "policy_json")),
                page_count,
                note,
            ));
        }
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt("canonical-pin-entries")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                for (pos, (name, version_id, number, is_latest, page_count, note)) in
                    rows.iter().enumerate()
                {
                    self.canonical_entry_card_readonly(
                        ui,
                        pos,
                        name,
                        version_id,
                        number,
                        *is_latest,
                        *page_count,
                        note.as_deref(),
                        card_inner_width,
                    );
                    ui.add_space(8.0);
                }
            });
    }

    /// The selected index's stored + resolved head entries,
    /// refetched for action application.
    /// The submissions face (line YQ): this index's records
    /// in the NEW submission system — the restored 提交图
    /// tab, rebuilt on canonical data per the user's
    /// 2026-12-07 14:05 correction (old-engine retirement
    /// means reworking capabilities onto the new engine,
    /// never deleting them). The records live on the org
    /// server (the submission ledger is server-side), so
    /// the face reads MY submissions and keeps the ones
    /// whose source_index_id is this index; unconnected, it
    /// says so instead of inventing rows.
    fn canonical_submissions_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let _ = actions;
        let mine = self.call("GET", "/v1/submissions?mine=1", None);
        let items = match &mine {
            Ok(v) => v
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        let rows: Vec<&Value> = items
            .iter()
            .filter(|item| {
                item.get("source_index_id").and_then(Value::as_str) == Some(index_id)
            })
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("canonical-submissions")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if mine.is_err() {
                    empty_note(
                        ui,
                        "投稿记录保存在组织服务器上，登录并连接服务器后在这里查看。",
                    );
                    return;
                }
                if rows.is_empty() {
                    empty_note(ui, "这个索引还没有投稿记录。从顶部工具栏的投稿图标提交后，记录会留在这里。");
                    return;
                }
                for item in &rows {
                    let state = s(item, "state");
                    let state_label = match state.as_str() {
                        "pending_dept" => "待部门审核",
                        "pending_admin" => "待管理员审核",
                        "pending" => "待审核",
                        "landed" => "已落地",
                        "rejected" => "已驳回",
                        "expired" => "已过期",
                        _ => "未知状态",
                    };
                    let created = item
                        .get("created_ms")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let mut meta = fmt_time(created);
                    let scope = s(item, "scope");
                    if !scope.is_empty() {
                        meta.push_str(&format!(" · 范围 {scope}"));
                    }
                    let pages = item
                        .get("page_count")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    if pages > 0 {
                        meta.push_str(&format!(" · {pages} 页"));
                    }
                    let reviewed_by = s(item, "reviewed_by");
                    if !reviewed_by.is_empty() {
                        meta.push_str(&format!(" · 审核 {reviewed_by}"));
                    }
                    let review_note = s(item, "review_note");
                    // C27 提交图行（原型 .cg-row，线 YZ2）：左轨
                    // 52（竖线＋12px 圆点）、正文题 14px、meta
                    // 12.5px muted、radius 10。已落地走主线
                    // （accent）；未落地的走支线（amber 线＋amber
                    // 点）。选中态（accent 边＋soft 底）是行形态
                    // 的一部分，但本面无选中交互（口径不改），行
                    // 常为未选中态。
                    let branch = state != "landed";
                    let title = s(item, "title");
                    let row_resp = egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 10,
                            top: 9,
                            bottom: 9,
                        })
                        .corner_radius(10)
                        .fill(egui::Color32::TRANSPARENT)
                        .stroke(egui::Stroke::new(1.0, egui::Color32::TRANSPARENT))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_top(|ui| {
                                // Rail reserve (52 wide); the rail
                                // itself is painted into the row rect
                                // after layout, below.
                                ui.allocate_space(egui::vec2(52.0, 0.0));
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(title).strong().size(14.0));
                                        ui.label(
                                            egui::RichText::new(state_label)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                    ui.label(
                                        egui::RichText::new(meta)
                                            .size(12.5)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                    if !review_note.is_empty() {
                                        ui.label(
                                            egui::RichText::new(format!("审核意见：{review_note}"))
                                                .size(12.5)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                });
                            });
                        })
                        .response;
                    // The rail: the main line always runs (accent,
                    // .5); a branch row adds the amber line and
                    // wears the amber dot. Lines span the cell (the
                    // row's content box); the dot sits 12px below
                    // the cell top, ringed in panel color.
                    let rect = row_resp.rect;
                    let painter = ui.painter();
                    let cell_left = rect.left() + 10.0;
                    let rail_top = rect.top() + 9.0;
                    let rail_bottom = rect.bottom() - 9.0;
                    let accent = palette_color(ACCENT);
                    painter.line_segment(
                        [
                            egui::pos2(cell_left + 14.0, rail_top),
                            egui::pos2(cell_left + 14.0, rail_bottom),
                        ],
                        egui::Stroke::new(2.0, accent.gamma_multiply(0.5)),
                    );
                    let (dot_x, dot_color) = if branch {
                        let amber = palette_color(CHIP_ORANGE_FG);
                        painter.line_segment(
                            [
                                egui::pos2(cell_left + 38.0, rail_top),
                                egui::pos2(cell_left + 38.0, rail_bottom),
                            ],
                            egui::Stroke::new(2.0, amber.gamma_multiply(0.45)),
                        );
                        (cell_left + 38.0, amber)
                    } else {
                        (cell_left + 14.0, accent)
                    };
                    let dot_center = egui::pos2(dot_x, rail_top + 12.0 + 6.0);
                    painter.circle_filled(dot_center, 6.0, dot_color);
                    painter.circle_stroke(
                        dot_center,
                        5.0,
                        egui::Stroke::new(2.0, palette_color(PANEL_BG)),
                    );
                }
            });
    }

    /// The export ledger face (line YQ): the restored
    /// 导出记录 tab, reading the canonical export ledger
    /// (schema 18) — every canonical export of this index
    /// that produced a file, recorded by the export seat.
    fn canonical_exports_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let _ = actions;
        let rows = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/exports"),
                None,
            )
            .ok()
            .and_then(|v| v.get("exports").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("canonical-exports")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if rows.is_empty() {
                    empty_note(ui, "这个索引还没有导出记录。用底栏对它导出 PPTX 或 PDF 后，记录会留在这里。");
                    return;
                }
                for row in &rows {
                    let created = row
                        .get("created_ms")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let kind = s(row, "kind").to_uppercase();
                    let bytes = row
                        .get("byte_count")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let size = if bytes >= 1_048_576 {
                        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
                    } else if bytes >= 1024 {
                        format!("{:.1} KB", bytes as f64 / 1024.0)
                    } else {
                        format!("{bytes} B")
                    };
                    // C17 记录行（原型 .rec，线 YZ2）：panel 底、
                    // line 边、radius 6、padding 10/12；时间贴右
                    // （.sp 占位），行间距 8。
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 12,
                            right: 12,
                            top: 10,
                            bottom: 10,
                        })
                        .corner_radius(6)
                        .fill(palette_color(PANEL_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(kind).strong());
                                ui.label(s(row, "file_name"));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} · {}",
                                                fmt_time(created),
                                                size
                                            ))
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    },
                                );
                            });
                        });
                    ui.add_space(8.0);
                }
            });
    }

    /// The lineage face (line YQ): the restored 派生关系
    /// tab, reading the canonical lineage ledger
    /// (schema 18) — where this index came from and what
    /// was derived from it, between canonical indexes.
    fn canonical_lineage_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let lineage = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/lineage"),
                None,
            )
            .ok()
            .and_then(|v| v.get("lineage").cloned())
            .unwrap_or(Value::Null);
        let source = lineage.get("source").cloned().unwrap_or(Value::Null);
        let derived = lineage
            .get("derived")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("canonical-lineage")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if source.is_null() && derived.is_empty() {
                    empty_note(ui, "这个索引没有来源记录，也还没有派生出其他索引。用「固定到演示」把它固定成本机演示时，会在这里留下来源与派生记录。");
                    return;
                }
                // C28 仓库关系图（原型 .repo-graph，线 YZ2）：
                // panel 底、line 边、radius 6、padding 14；主线
                // 点 14px＋76px accent 连线（当前节点 amber）；
                // 分支行 panel2 底 radius 8。数据仍走 lineage
                // 台账，只改呈现形态；来源节点的点击与派生行
                // 的「打开」与旧面同一动作。
                let current_name = self
                    .index
                    .canonical_index_names
                    .get(index_id)
                    .cloned()
                    .unwrap_or_default();
                let graph_title = if current_name.is_empty() {
                    "仓库".to_string()
                } else {
                    format!("仓库 · {current_name}")
                };
                let accent = palette_color(ACCENT);
                let amber = palette_color(CHIP_ORANGE_FG);
                let panel = palette_color(PANEL_BG);
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(14))
                    .corner_radius(6)
                    .fill(panel)
                    .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(egui::RichText::new(graph_title).strong().size(15.0));
                        ui.add_space(10.0);
                        // Mainline: [source] — link — [current].
                        // The current node wears the amber dot.
                        let mut link_rects: Vec<egui::Rect> = Vec::new();
                        let mut source_node_rect: Option<egui::Rect> = None;
                        ui.horizontal_top(|ui| {
                            if !source.is_null() {
                                source_node_rect = Some(paint_repo_node(
                                    ui,
                                    &s(&source, "name"),
                                    accent,
                                    panel,
                                ));
                                link_rects.push(ui.allocate_space(egui::vec2(76.0, 14.0)).1);
                            }
                            let cur_tag = if current_name.is_empty() {
                                "当前索引".to_string()
                            } else {
                                current_name.clone()
                            };
                            paint_repo_node(ui, &cur_tag, amber, panel);
                        });
                        for link in &link_rects {
                            ui.painter().line_segment(
                                [link.left_center(), link.right_center()],
                                egui::Stroke::new(2.0, accent.gamma_multiply(0.55)),
                            );
                        }
                        // The source node opens the source index
                        // (the old face's 「打开来源索引」 button,
                        // now on the node — the prototype's own
                        // graph interaction). The node is an
                        // explicit affordance too (line ZI): hand
                        // cursor + hover tip on the node, and the
                        // button itself is restored on the meta
                        // row below. The node shares the button's
                        // gate (line ZI2): a source no longer in
                        // the library is not clickable — no hand
                        // cursor, no hover tip, no landing.
                        let src_exists = source
                            .get("exists")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if let Some(node_rect) = source_node_rect {
                            let src_id = s(&source, "index_id");
                            if src_exists {
                                let resp = ui.interact(
                                    node_rect,
                                    ui.id().with(("lineage-source-node", src_id.clone())),
                                    egui::Sense::click(),
                                );
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if resp.on_hover_text("打开来源索引").clicked() {
                                    actions.push(CanonicalAction::SelectIndex(src_id));
                                }
                            }
                        }
                        if !source.is_null() {
                            let kind_label = match s(&source, "kind").as_str() {
                                "frozen" => "固定到演示（本地固定）",
                                _ => "派生",
                            };
                            let created = source
                                .get("created_ms")
                                .and_then(Value::as_i64)
                                .unwrap_or_default();
                            // `src_exists` is hoisted above the node
                            // block (line ZI2) so the node click and
                            // the explicit button share one gate.
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "来源：{} · {}",
                                        kind_label,
                                        fmt_time(created)
                                    ))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        // The old face's explicit
                                        // seat, restored (line ZI):
                                        // same `btn_default` caliber
                                        // as the derived rows' 「打开」,
                                        // gated on the source still
                                        // existing — the same gate the
                                        // YQ original used.
                                        if src_exists
                                            && btn_default(ui, "打开来源索引").clicked()
                                        {
                                            actions.push(CanonicalAction::SelectIndex(s(
                                                &source, "index_id",
                                            )));
                                        }
                                    },
                                );
                            });
                        }
                        if !derived.is_empty() {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("派生出").strong().size(13.5));
                            ui.add_space(4.0);
                            // Tree column: 20px margin, 2px rail,
                            // rows offset 14px from the rail.
                            let tree_rect = ui
                                .horizontal_top(|ui| {
                                    ui.allocate_space(egui::vec2(20.0, 0.0));
                                    ui.vertical(|ui| {
                                        for (i, child) in derived.iter().enumerate() {
                                            if i > 0 {
                                                ui.add_space(10.0);
                                            }
                                            let kind_label = match s(child, "kind").as_str() {
                                                "frozen" => "固定到演示（本地固定）",
                                                _ => "派生",
                                            };
                                            let created = child
                                                .get("created_ms")
                                                .and_then(Value::as_i64)
                                                .unwrap_or_default();
                                            ui.horizontal_top(|ui| {
                                                ui.allocate_space(egui::vec2(14.0, 0.0));
                                                egui::Frame::new()
                                                    .inner_margin(egui::Margin {
                                                        left: 12,
                                                        right: 12,
                                                        top: 8,
                                                        bottom: 8,
                                                    })
                                                    .corner_radius(8)
                                                    .fill(palette_color(HOVER_BG))
                                                    .stroke(egui::Stroke::new(
                                                        1.0,
                                                        palette_color(LINE_34),
                                                    ))
                                                    .show(ui, |ui| {
                                                        ui.set_min_width(ui.available_width());
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                egui::RichText::new(s(
                                                                    child, "name",
                                                                ))
                                                                .strong()
                                                                .size(13.0),
                                                            );
                                                            ui.label(
                                                                egui::RichText::new(format!(
                                                                    "{} · {}",
                                                                    kind_label,
                                                                    fmt_time(created)
                                                                ))
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                            );
                                                            ui.with_layout(
                                                                egui::Layout::right_to_left(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    let exists = child
                                                                        .get("exists")
                                                                        .and_then(Value::as_bool)
                                                                        .unwrap_or(false);
                                                                    if exists
                                                                        && btn_default(ui, "打开")
                                                                            .clicked()
                                                                    {
                                                                        actions.push(
                                                                            CanonicalAction::SelectIndex(
                                                                                s(child, "index_id"),
                                                                            ),
                                                                        );
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    });
                                            });
                                        }
                                    })
                                    .response
                                    .rect
                                })
                                .inner;
                            // The tree rail (2px line) at the
                            // column's left edge.
                            ui.painter().line_segment(
                                [
                                    egui::pos2(tree_rect.left() + 1.0, tree_rect.top()),
                                    egui::pos2(tree_rect.left() + 1.0, tree_rect.bottom()),
                                ],
                                egui::Stroke::new(2.0, palette_color(LINE_34)),
                            );
                        }
                    });
            });
    }

    /// One merge view's display line (line YU): module
    /// name, the entry's strategy and pinned number, and
    /// its language — the facts a ruling is made from. A
    /// null view (the side does not hold the entry) reads
    /// as deleted.
    fn canonical_merge_view_line(
        &mut self,
        view: &Value,
        module_names: &std::collections::HashMap<String, String>,
    ) -> String {
        if view.is_null() {
            return "（已删除）".to_string();
        }
        let module_id = s(view, "module_id");
        let name = module_names
            .get(&module_id)
            .cloned()
            .unwrap_or(module_id);
        let version_id = s(view, "version_id");
        let number = self
            .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
            .ok()
            .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
            .unwrap_or_default();
        let strategy = if canonical_policy_is_latest(&s(view, "policy_json")) {
            "保持最新".to_string()
        } else if number.is_empty() {
            "固定版本".to_string()
        } else {
            format!("固定 {number}")
        };
        format!("{name} · {strategy} · {}", s(view, "language"))
    }

    /// The branch-merge face (line YU): merge another
    /// branch of this index into the working branch at
    /// entry granularity. The face is a thin shell over
    /// core's three-way plan — pick the source branch, see
    /// what settles automatically, rule on every conflict
    /// （听当前分支 / 听来源分支 / 都不要）, then land the
    /// merge as ONE commit through the merge door, which
    /// re-plans inside its own transaction: what executes
    /// is never this stale preview, and a head that moved
    /// since surfaces as a refusal, not a wrong landing.
    fn canonical_merge_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let target_branch = self.index.canonical_branch.clone();
        ui.label(panel_title_text(format!("合并分支到「{target_branch}」")));
        let branches = self
            .call_work("GET", &format!("/v1/module-indexes/{index_id}/branches"), None)
            .ok()
            .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let others: Vec<String> = branches
            .iter()
            .filter_map(|b| b.get(0).and_then(Value::as_str).map(str::to_string))
            .filter(|name| name != &target_branch)
            .collect();
        // Load the standing pick's plan once; a failed load
        // is remembered as a failed plan, not retried per
        // frame.
        let needs_plan = self.index.canonical_merge.as_ref().is_some_and(|m| {
            m.plan.is_none() && !m.source_branch.is_empty()
        });
        if needs_plan {
            let source = self
                .index
                .canonical_merge
                .as_ref()
                .map(|m| m.source_branch.clone())
                .unwrap_or_default();
            let plan = self
                .call_work(
                    "POST",
                    &format!("/v1/module-indexes/{index_id}/branches/merge-plan"),
                    Some(json!({
                        "target_branch": target_branch,
                        "source_branch": source,
                    })),
                )
                .ok()
                .and_then(|v| v.get("plan").cloned())
                .unwrap_or_else(|| json!({ "load_failed": true }));
            if let Some(merge) = &mut self.index.canonical_merge {
                merge.plan = Some(plan);
            }
        }
        let state = self.index.canonical_merge.clone().unwrap_or(CanonicalIndexMerge {
            source_branch: String::new(),
            plan: None,
            resolutions: std::collections::HashMap::new(),
        });
        egui::ScrollArea::vertical()
            .id_salt("canonical-merge")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if others.is_empty() {
                    empty_note(ui, "这个索引还没有其他分支。新建分支并在上面改动后，可以回到这里把改动合并进当前分支。");
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(title_note_text("来源分支：".to_string()));
                    for name in &others {
                        if canonical_pill_button(ui, name, state.source_branch == *name) {
                            actions.push(CanonicalAction::MergePickSource(name.clone()));
                        }
                    }
                });
                ui.add_space(8.0);
                if state.source_branch.is_empty() {
                    empty_note(ui, "先选一个来源分支，下方会列出能自动合并的条目和需要你裁决的冲突。");
                    return;
                }
                let Some(plan) = &state.plan else {
                    ui.label(title_note_text("正在读取合并预览…".to_string()));
                    return;
                };
                if plan.get("load_failed").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "合并预览读取失败，稍后再试。");
                    return;
                }
                if plan.get("up_to_date").and_then(Value::as_bool) == Some(true) {
                    empty_note(ui, "来源分支的改动已经都在当前分支里了，没有需要合并的内容。");
                    return;
                }
                let auto_count = plan
                    .get("auto_entries")
                    .and_then(Value::as_array)
                    .map_or(0, |list| list.len());
                let conflicts = plan
                    .get("conflicts")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                ui.label(title_note_text(format!(
                    "可自动合并 {auto_count} 条 · 冲突 {} 条",
                    conflicts.len()
                )));
                ui.add_space(8.0);
                for conflict in &conflicts {
                    let kind = s(conflict, "kind");
                    let kind_label = match kind.as_str() {
                        "ModifiedBoth" => "两边都改了这一条",
                        "DeletedVsModified" => "一边删了这一条、一边改了它",
                        "OrderBoth" => "两边把这一条挪到了不同位置",
                        "SlotCollision" => "两条新条目占了同一个版本位",
                        _ => "冲突",
                    };
                    ui.label(egui::RichText::new(kind_label).strong());
                    let entry_id = s(conflict, "entry_id");
                    let target_view = conflict.get("target").cloned().unwrap_or(Value::Null);
                    let source_view = conflict.get("source").cloned().unwrap_or(Value::Null);
                    ui.label(title_note_text(format!(
                        "当前分支：{}",
                        self.canonical_merge_view_line(&target_view, module_names)
                    )));
                    ui.label(title_note_text(format!(
                        "来源分支：{}",
                        self.canonical_merge_view_line(&source_view, module_names)
                    )));
                    let ruled = state.resolutions.get(&entry_id).cloned();
                    ui.horizontal(|ui| {
                        for (choice, label) in [
                            ("target", "听当前分支"),
                            ("source", "听来源分支"),
                            ("drop", "都不要"),
                        ] {
                            if canonical_pill_button(
                                ui,
                                label,
                                ruled.as_deref() == Some(choice),
                            ) {
                                actions.push(CanonicalAction::MergeResolve {
                                    entry_id: entry_id.clone(),
                                    choice: choice.to_string(),
                                });
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
                let unruled = conflicts
                    .iter()
                    .filter(|c| !state.resolutions.contains_key(&s(c, "entry_id")))
                    .count();
                ui.horizontal(|ui| {
                    if btn_default_enabled(ui, unruled == 0, "执行合并").clicked() {
                        actions.push(CanonicalAction::MergeExecute);
                    }
                    if unruled > 0 {
                        ui.label(title_note_text(format!("还有 {unruled} 条冲突未裁决")));
                    }
                    // Line YZ: no in-face back button here
                    // (ruling 2026-12-06 17:50 — the page-level
                    // back lives only on the bottom fixed bar;
                    // the merge face leaves through the header's
                    // 条目图墙 pill, like every other face).
                });
            });
    }

    pub(super) fn canonical_head_entries(&self, index_id: &str) -> (Vec<Value>, Vec<Value>) {
        let branch = self.index.canonical_branch.clone();
        // The resolved half answers in the presentation language
        // (the global preference, line L2), so acts that read it
        // — the policy toggle above all — act on what
        // the user actually sees (ruling 2026-12-06 00:18).
        let lang = self.pref_lang();
        let mut path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let head = self.call_work("GET", &path, None).ok();
        (
            head.as_ref()
                .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
                .unwrap_or_default(),
            head.as_ref()
                .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
                .unwrap_or_default(),
        )
    }

    /// The bottom bar's view target over one index (line
    /// WC): the index's whole presented page sequence —
    /// every head entry's resolved version contributing
    /// its presented-language group in entry order, the
    /// views-unification construction (rulings 2026-11-30:
    /// an index views as the deck its entries resolve to).
    /// Mirrors the work face's own per-entry read: the
    /// presentation language is the global preference, the
    /// landed group is whatever the chain resolves. Also
    /// returns the notes construction's parts (page titles
    /// and the note references keyed by (version, slot),
    /// collision-free across entries). `None` when the
    /// index presents no page at all.
    pub(crate) fn canonical_index_view_parts(
        &self,
        index_id: &str,
    ) -> Option<(
        String,
        Vec<crate::ShowroomPage>,
        Vec<String>,
        std::collections::HashMap<(String, usize), crate::CanonNoteRef>,
    )> {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let name = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|ix| s(ix, "name"))
            .unwrap_or_default();
        if name.is_empty() {
            return None;
        }
        let pref = self.pref_lang();
        let (stored, resolved) = self.canonical_head_entries(index_id);
        let mut pages: Vec<crate::ShowroomPage> = Vec::new();
        let mut titles: Vec<String> = Vec::new();
        let mut canon_notes: std::collections::HashMap<
            (String, usize),
            crate::CanonNoteRef,
        > = std::collections::HashMap::new();
        for (_, resolved_entry) in canonical_pair_entries(&stored, &resolved) {
            let version_id = s(&resolved_entry, "version_id");
            if version_id.is_empty() {
                continue;
            }
            let presentation = if pref.is_empty() {
                s(&resolved_entry, "language")
            } else {
                pref.clone()
            };
            let Ok(resp) = self.call_work(
                "GET",
                &format!(
                    "/v1/module-versions/{version_id}/pages?language={presentation}"
                ),
                None,
            ) else {
                continue;
            };
            let (_, _, entry_pages) =
                crate::content_detail::canonical_pages_from(&resp);
            for (slot, p) in entry_pages.into_iter().enumerate() {
                pages.push(crate::ShowroomPage {
                    version_id: version_id.clone(),
                    slot,
                    note: p.notes_text.clone(),
                });
                titles.push(p.title.clone());
                canon_notes.insert(
                    (version_id.clone(), slot),
                    crate::CanonNoteRef {
                        page_id: p.id.clone(),
                        reference_id: p.reference_id.clone(),
                        content_hash: p.content_hash.clone(),
                        title: p.title.clone(),
                        description: p.description.clone(),
                    },
                );
            }
        }
        if pages.is_empty() {
            return None;
        }
        Some((name, pages, titles, canon_notes))
    }

    /// Whether the index presents at least one page (line
    /// WC): the bottom bar's view and export seats light
    /// on this — the head read's resolved half naming a
    /// version is the cheap form; the click constructions
    /// re-verify against the real page reads.
    pub(crate) fn canonical_index_has_pages(&self, index_id: &str) -> bool {
        let (_, resolved) = self.canonical_head_entries(index_id);
        resolved.iter().any(|e| !s(e, "version_id").is_empty())
    }

    /// The bottom bar's 播放 / 演示者 over one index
    /// (line WC): the index's pages assembled into deck
    /// bytes through the local material channel (the
    /// module_index assembly the share seat's byte source
    /// also spends) and fed to the hosted show — the
    /// views-unification construction, an index plays as
    /// the deck its entries resolve to.
    pub(crate) fn open_canonical_index_show(&mut self, index_id: &str, mode: DcMode) {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let name = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|ix| s(ix, "name"))
            .unwrap_or_default();
        match self.local.as_ref().and_then(|l| {
            l.assemble_product_material_deck("module_index", index_id)
        }) {
            Some(Ok((bytes, count))) => {
                self.open_deck_views(&name, &bytes, count, mode, 0);
            }
            Some(Err(e)) => {
                self.say(format!("{}：{e}", tr("演示失败")));
            }
            None => {
                self.say(tr("本地库未打开，无法演示"));
            }
        }
    }

    /// Open the submission dialog for one index (line XM1):
    /// the toolbar 投稿 seat's landing — the dialog is
    /// face-level state on this face, so arming it here
    /// opens it over the wall or the workspace alike. The
    /// record read is the same list read the face's own
    /// arming spends; the commit choice is the caller's
    /// (the toolbar rides core's standing freeze choice:
    /// pin board first, else the head).
    pub(crate) fn canonical_open_submission(
        &mut self,
        index_id: &str,
        commit_id: Option<String>,
    ) {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let title = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|x| s(x, "name"))
            .unwrap_or_default();
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Index {
                index_id: index_id.to_string(),
                commit_id,
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            intro: String::new(),
            note: String::new(),
        });
    }

    /// Arm the submission dialog on a MODULE target (line
    /// YH — the #30 wall's 投稿 seat): the package will
    /// carry the module's standing resolution, frozen. The
    /// dialog title is the module's own name, read through
    /// the same modules list read the faces spend.
    pub(crate) fn canonical_open_submission_module(&mut self, module_id: &str) {
        let modules = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let title = modules
            .iter()
            .find(|m| s(m, "id") == module_id)
            .map(|m| s(m, "name"))
            .unwrap_or_default();
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Module {
                module_id: module_id.to_string(),
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            intro: String::new(),
            note: String::new(),
        });
    }

    /// Arm the submission dialog on a VERSION target (line
    /// YH — the #31 face's 投稿 seat): the package will
    /// carry exactly the named version, frozen. The caller
    /// (the toolbar seat) builds the dialog title from the
    /// face's own snapshot — module name and version number
    /// are both already on that face, so no extra read
    /// stands behind this seat.
    pub(crate) fn canonical_open_submission_version(
        &mut self,
        module_id: &str,
        version_id: &str,
        title: String,
    ) {
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Version {
                module_id: module_id.to_string(),
                version_id: version_id.to_string(),
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            intro: String::new(),
            note: String::new(),
        });
    }

    /// Render the armed submission dialog on a face OTHER
    /// than the index face (line YH): the dialog state lives
    /// on the index face's state, but the toolbar's 投稿
    /// seat now arms it from the showroom, #30 and #31 as
    /// well — the shell calls this after the page body on
    /// every non-index page, and the same panel (its own
    /// title rides inside) renders in a window so the dialog
    /// stands over whatever face armed it. The actions drain
    /// through the same apply path the index face spends;
    /// the confirm/cancel arms never read the index/module
    /// lists, so empty lists are honest here. On the index
    /// page the face itself renders the panel — this seat
    /// stands down there.
    pub(crate) fn canonical_submission_overlay_ui(&mut self, ctx: &egui::Context) {
        if self.page == Page::Index || self.index.canonical_submission.is_none() {
            return;
        }
        let mut actions: Vec<CanonicalAction> = Vec::new();
        egui::Window::new("canonical-submission-overlay")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::popup(&*ctx.global_style()))
            .show(ctx, |ui| {
                self.canonical_submission_panel(ui, &mut actions);
            });
        if !actions.is_empty() {
            self.canonical_apply_actions(actions, &[], &[]);
        }
    }

    /// Arm the face's own index-management dialog on its
    /// Delete kind for one index (line WC): the bottom
    /// bar's delete seat on this face spends the in-face
    /// 删除索引 landing — the standard confirm the manage
    /// panel renders, whose confirm runs the delete route
    /// with its full cleanup. The record read is the same
    /// list read the face's own arming spends.
    pub(crate) fn canonical_arm_delete_index(&mut self, index_id: &str) -> bool {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let Some(record) = indexes.iter().find(|ix| s(ix, "id") == index_id) else {
            return false;
        };
        self.index.canonical_index_manage = Some(CanonicalIndexManage {
            index_id: index_id.to_string(),
            kind: CanonicalIndexManageKind::Delete,
            name: s(record, "name"),
            folder_id: s(record, "folder_id"),
            note: s(record, "note"),
        });
        true
    }

    /// The entry card currently active on the open index's
    /// wall, if any — the activation read both toolbar
    /// seats and the review ladder key on.
    pub(crate) fn canonical_active_entry_id(&self) -> Option<String> {
        let list = self.canonical_list_id();
        match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card) if card.list == list => {
                Some(card.reference_id.clone())
            }
            _ => None,
        }
    }

    /// The 人工复核 seat's object on this face, on the
    /// bottom-to-top ladder (user ruling 2026-12-12): with
    /// an entry card active the object is that entry's
    /// resolved VERSION (the bottom rung — its mark then
    /// shows wherever the version is referenced); with no
    /// card active the object is the INDEX itself, open
    /// detail or wall selection alike, and the mark lands
    /// on the index row alone, never on the versions
    /// inside. The history / pins faces are other objects:
    /// no target while either stands. Returns
    /// (is_version, id).
    pub(crate) fn canonical_review_target(&self) -> Option<(bool, String)> {
        if self.index.canonical_history.is_some() || self.index.canonical_pins_open {
            return None;
        }
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            // The #20 wall: a selected index card is the
            // index object itself.
            return self
                .index
                .canonical_wall_selected_id
                .clone()
                .map(|id| (false, id));
        };
        if self.canonical_active_entry_id().is_some() {
            let targets = self.canonical_seat_targets();
            if let Some((_, vid, _)) = targets.first() {
                return Some((true, vid.clone()));
            }
            return None;
        }
        Some((false, index_id))
    }

    /// The toolbar seats' targets on this face (line UB,
    /// gap G-U1): the (module id, resolved version id,
    /// module name) triples the 翻译 / 人工复核 seats act
    /// on, resolved through this face's own head read — the
    /// resolved half answers in the presentation language,
    /// so the seats act on the very versions the user sees
    /// (rulings 2026-12-04; 2026-12-06 00:18). With an
    /// active entry card the seat's object is that ONE
    /// entry; with no card active it is the whole open index
    /// (an open detail is its own object — the seats'
    /// standing rule). The history face and the pins face
    /// are other objects: no targets while either stands.
    pub(crate) fn canonical_seat_targets(&self) -> Vec<(String, String, String)> {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return Vec::new();
        };
        if self.index.canonical_history.is_some() || self.index.canonical_pins_open {
            return Vec::new();
        }
        let (stored, resolved) = self.canonical_head_entries(&index_id);
        if stored.is_empty() {
            return Vec::new();
        }
        let active = self.canonical_active_entry_id();
        let modules = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut out = Vec::new();
        for (stored_entry, resolved_entry) in canonical_pair_entries(&stored, &resolved) {
            if let Some(active_id) = &active {
                if canonical_entry_id(&stored_entry) != *active_id {
                    continue;
                }
            }
            let module_id = canonical_entry_module_id(&stored_entry);
            let version_id = s(&resolved_entry, "version_id");
            if module_id.is_empty() || version_id.is_empty() {
                continue;
            }
            let name = modules
                .iter()
                .find(|m| s(m, "id") == module_id)
                .map(|m| s(m, "name"))
                .unwrap_or_default();
            out.push((module_id, version_id, name));
            if active.is_some() {
                break;
            }
        }
        out
    }

    /// Fix the named index down as a local presentation
    /// (line YH — the local-fix road, a separate button from
    /// 投稿 by the user's ruling): freeze every entry at
    /// its current resolution into a fresh local index and
    /// file it in the local showroom (「我的」). Purely
    /// local — no gates, no server call. The seat is the
    /// toolbar icon beside 投稿 (line YN, user ruling
    /// 2026-12-07 13:40); it calls this helper directly,
    /// so no CanonicalAction carries the road any more.
    pub(crate) fn fix_index_local_presentation(&mut self, index_id: &str) {
        // Purely local, no org gates — the freeze and the
        // showroom filing both run against the local
        // library in-process, and the receipt names where
        // the product stands (the VZ copy seat's wording
        // discipline).
        match self
            .local
            .as_ref()
            .map(|l| l.fix_index_as_local_presentation(index_id))
        {
            Some(Ok(row)) => {
                self.refresh_local();
                self.msg = format!(
                    "已固定为本机演示「{}」，在演示厅「我的」· 本地演示",
                    s(&row, "title")
                );
            }
            Some(Err(e)) => {
                self.msg = format!("固定失败：{e}");
            }
            None => {
                self.msg = "固定失败：本地库未打开".to_string();
            }
        }
    }

    /// The import drain's seam import-insert hand-off
    /// (line ZA): an import started from an insertion seam
    /// (the ImportPptAtSeam arm) has landed — run the
    /// composition's second half. The standing insertion
    /// (ConfirmPick, through the same apply path the face
    /// itself spends) runs with the landed modules as
    /// follow-latest picks at the ticket's captured seam;
    /// every other outcome composes the honest receipt
    /// over the import's own wording. Called only from
    /// the import drain's success beat; the failure beat
    /// and every prompt exit call the abandon below.
    pub(crate) fn canonical_import_insert_finish(
        &mut self,
        import_msg: &str,
        landed_modules: &[String],
    ) {
        let Some(ticket) = self.index.canonical_import_insert.take() else {
            return;
        };
        let plan = canonical_import_insert_plan(
            &ticket,
            self.index.canonical_selected_id.as_deref(),
            landed_modules,
            self.index.canonical_pick_open,
        );
        let outcome = match plan {
            CanonicalImportInsertPlan::Nothing => return,
            CanonicalImportInsertPlan::NotInserted => {
                let reason = if self.index.canonical_pick_open {
                    "插入面板正在使用中"
                } else {
                    "你已离开原索引"
                };
                CanonicalImportInsertOutcome::NotInserted(reason.to_string())
            }
            CanonicalImportInsertPlan::InsertHere(picks) => {
                // The captured seam is the insertion
                // position (spec SS3.5's lifecycle, spent
                // by the standing insertion itself): claim
                // it back, seed the picks, and let
                // ConfirmPick judge slots, landing language
                // and the commit exactly as a panel confirm
                // does. It clears the pick selection only on
                // success — that clearing is the success
                // signal here.
                self.page_ref.target.activate_seam(ticket.anchor.clone());
                self.index.canonical_pick_selection = picks;
                self.canonical_apply_actions(vec![CanonicalAction::ConfirmPick], &[], &[]);
                if self.index.canonical_pick_selection.is_empty() {
                    let note = (self.msg != "已提交").then(|| self.msg.clone());
                    CanonicalImportInsertOutcome::Inserted(note)
                } else {
                    let reason = self.msg.clone();
                    self.index.canonical_pick_selection.clear();
                    CanonicalImportInsertOutcome::NotInserted(reason)
                }
            }
        };
        self.msg = canonical_import_insert_receipt(import_msg, &outcome);
    }

    /// Drop a seam import-insert ticket without inserting
    /// (line ZA): the import ended without a success beat
    /// (its failure beat, a plan / duplicate prompt exit,
    /// a connection switch), so its landed modules — if
    /// any — simply stand in the library and the import's
    /// own receipt is the whole report.
    pub(crate) fn canonical_import_insert_abandon(&mut self) {
        self.index.canonical_import_insert = None;
    }

    /// Open the branch-merge face on the open index
    /// (line YU), clearing the sibling sub-faces so the
    /// merge face is the one standing. Shared by the
    /// branch menu's 合并分支 and the toolbar's 发起合并
    /// seat (toolbar fix 2026-12-12) — one clearing list,
    /// no drift.
    pub(crate) fn open_canonical_merge_face(&mut self) {
        self.index.canonical_merge = Some(CanonicalIndexMerge {
            source_branch: String::new(),
            plan: None,
            resolutions: std::collections::HashMap::new(),
        });
        self.index.canonical_history = None;
        self.index.canonical_pins_open = false;
        self.index.canonical_submissions_open = false;
        self.index.canonical_exports_open = false;
        self.index.canonical_lineage_open = false;
        self.index.canonical_compare = None;
        self.index.canonical_compare_picks.clear();
    }

    pub(super) fn canonical_apply_actions(&mut self, actions: Vec<CanonicalAction>, indexes: &[Value], _modules: &[Value]) {
        for action in actions {
            match action {
                CanonicalAction::SelectIndex(id) => {
                    if self.index.canonical_selected_id.as_deref() != Some(id.as_str()) {
                        self.index.canonical_wall_selected_id = Some(id.clone());
                        self.index.canonical_selected_id = Some(id);
                        // An opened index starts its
                        // workspace on main (line YT): the
                        // branch is a per-workspace session
                        // entered deliberately from the
                        // drill header, and the standing
                        // branch may not even exist on the
                        // index just opened.
                        self.index.canonical_branch = "main".to_string();
                        self.index.canonical_branch_create = None;
                        self.page_ref.target.leave_workspace();
                        self.index.canonical_history = None;
                        self.index.canonical_pins_open = false;
                        self.index.canonical_submissions_open = false;
                        self.index.canonical_exports_open = false;
                        self.index.canonical_lineage_open = false;
                        self.index.canonical_merge = None;
                        self.index.canonical_compare = None;
                        self.index.canonical_compare_picks.clear();
                        self.index.canonical_pick_open = false;
                        self.change_version = None;
                    }
                }
                CanonicalAction::WallSelectIndex(id) => {
                    // The wall selection alone (user ruling
                    // 2026-12-06 21:42): no open, no session
                    // clearing — the drill opens on the
                    // card's double click (SelectIndex) only.
                    self.index.canonical_wall_selected_id = Some(id);
                }
                CanonicalAction::OpenWorkFace => {
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenHistoryList => {
                    self.index.canonical_history = Some(String::new());
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenPinsFace => {
                    self.index.canonical_pins_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenSubmissionsFace => {
                    self.index.canonical_submissions_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenExportsFace => {
                    self.index.canonical_exports_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenLineageFace => {
                    self.index.canonical_lineage_open = true;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_merge = None;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                }
                CanonicalAction::OpenMergeFace => {
                    self.open_canonical_merge_face();
                }
                CanonicalAction::MergePickSource(source) => {
                    if let Some(merge) = &mut self.index.canonical_merge {
                        merge.source_branch = source;
                        merge.plan = None;
                        merge.resolutions.clear();
                    }
                }
                CanonicalAction::MergeResolve { entry_id, choice } => {
                    if let Some(merge) = &mut self.index.canonical_merge {
                        merge.resolutions.insert(entry_id, choice);
                    }
                }
                CanonicalAction::MergeExecute => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let Some(merge) = self.index.canonical_merge.clone() else { continue };
                    if merge.source_branch.is_empty() {
                        continue;
                    }
                    let resolutions: Vec<Value> = merge
                        .resolutions
                        .iter()
                        .map(|(entry_id, choice)| {
                            json!({ "entry_id": entry_id, "choice": choice })
                        })
                        .collect();
                    let target = self.index.canonical_branch.clone();
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/branches/merge"),
                        Some(json!({
                            "target_branch": target,
                            "source_branch": merge.source_branch,
                            "resolutions": resolutions,
                        })),
                    ) {
                        Ok(v) => {
                            let outcome = v.get("outcome").cloned().unwrap_or(Value::Null);
                            if outcome.get("up_to_date").and_then(Value::as_bool) == Some(true) {
                                self.msg = format!(
                                    "合并完成：来源分支「{}」的内容已与「{}」一致，没有产生新提交",
                                    merge.source_branch, target
                                );
                            } else {
                                self.msg = format!(
                                    "已合并：来源分支「{}」并入「{}」，生成新提交",
                                    merge.source_branch, target
                                );
                            }
                            self.index.canonical_merge = None;
                        }
                        Err(e) => {
                            self.msg = format!("合并失败：{e}");
                        }
                    }
                }
                CanonicalAction::RePickEntry => {
                    // The header's 重选页面 (user rulings
                    // 2026-12-04 23:28 / 2026-12-11): the
                    // GLOBAL re-pick — straight to the #30
                    // wall in the pick-session posture,
                    // every entry module seeded active in
                    // entry order. Plain clicks toggle,
                    // a double click drills into #31 to
                    // choose that module's version (the
                    // session drill bar), the top bar
                    // carries the order （调整顺序） and the
                    // confirm makes the entry set exactly
                    // the final picks. An empty index opens
                    // the session too (the button is always
                    // enabled); a standing build session is
                    // never silently overwritten.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    if self.build_index.is_some() {
                        self.msg = "已有选页会话进行中，请先完成或取消它".to_string();
                        continue;
                    }
                    let (stored, _resolved) = self.canonical_head_entries(&index_id);
                    let index_name = indexes
                        .iter()
                        .find(|ix| s(ix, "id") == index_id)
                        .map(|ix| s(ix, "name"))
                        .unwrap_or_default();
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_submissions_open = false;
                    self.index.canonical_exports_open = false;
                    self.index.canonical_lineage_open = false;
                    self.index.canonical_compare = None;
                    self.index.canonical_compare_picks.clear();
                    self.change_version = None;
                    self.insert_pick = None;
                    self.index.canonical_pick_open = false;
                    self.index.canonical_pick_selection.clear();
                    self.build_index = Some(BuildIndexSession {
                        picks: canonical_reselect_seed_picks(&stored),
                        name: String::new(),
                        folder: String::new(),
                        drill_module: None,
                        template: None,
                        reselect: Some(CanonicalReselectSeed {
                            index_id,
                            index_name,
                            branch: self.index.canonical_branch.clone(),
                            entries: stored,
                        }),
                        cancel_returns_to_index: true,
                        sort_draft: None,
                        sort_drag: None,
                    });
                    self.navigate_to(Page::Content);
                }
                CanonicalAction::OpenIndexManage { index_id, kind } => {
                    // Snapshot the index's stored fields from
                    // the list this frame already read; the
                    // dialog edits the snapshot and a confirm
                    // writes the whole record back (line DF4).
                    let Some(record) = indexes.iter().find(|ix| s(ix, "id") == index_id) else { continue };
                    self.index.canonical_index_manage = Some(CanonicalIndexManage {
                        index_id,
                        kind,
                        name: s(record, "name"),
                        folder_id: s(record, "folder_id"),
                        note: s(record, "note"),
                    });
                }
                CanonicalAction::ConfirmIndexManage => {
                    let Some(manage) = self.index.canonical_index_manage.take() else { continue };
                    let body = canonical_index_update_body(&manage.name, &manage.folder_id, &manage.note);
                    match self.call_work("PUT", &format!("/v1/module-indexes/{}", manage.index_id), Some(body)) {
                        Ok(_) => {
                            self.msg = if manage.kind == CanonicalIndexManageKind::Note {
                                "备注已保存".to_string()
                            } else {
                                "索引已更新".to_string()
                            };
                        }
                        Err(e) => {
                            self.msg = format!("保存失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::ReseatIndexes(order) => {
                    // The wall drag's landing (line WJ): the
                    // group order the resolve computed goes
                    // whole through the reseat route; the
                    // wall re-reads the list (and its seats)
                    // on the next frame like every write on
                    // this face.
                    let body = json!({ "index_ids": order });
                    match self.call_work("POST", "/v1/module-indexes/reorder", Some(body)) {
                        Ok(_) => self.msg = "已重排索引".to_string(),
                        Err(e) => self.msg = format!("重排失败：{e}"),
                    }
                }
                CanonicalAction::MoveIndexToFolder(folder_id) => {
                    let Some(mut manage) = self.index.canonical_index_manage.take() else { continue };
                    manage.folder_id = folder_id;
                    let body = canonical_index_update_body(&manage.name, &manage.folder_id, &manage.note);
                    match self.call_work("PUT", &format!("/v1/module-indexes/{}", manage.index_id), Some(body)) {
                        Ok(_) => self.msg = "索引已移动".to_string(),
                        Err(e) => {
                            self.msg = format!("移动失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::ConfirmDeleteIndex => {
                    let Some(manage) = self.index.canonical_index_manage.take() else { continue };
                    match self.call_work("DELETE", &format!("/v1/module-indexes/{}", manage.index_id), None) {
                        Ok(_) => {
                            if self.index.canonical_wall_selected_id.as_deref() == Some(manage.index_id.as_str()) {
                                self.index.canonical_wall_selected_id = None;
                            }
                            if self.index.canonical_selected_id.as_deref() == Some(manage.index_id.as_str()) {
                                self.index.canonical_selected_id = None;
                                self.index.canonical_branch = "main".to_string();
                                self.index.canonical_branch_create = None;
                                self.index.canonical_history = None;
                                self.index.canonical_pins_open = false;
                                self.index.canonical_submissions_open = false;
                                self.index.canonical_exports_open = false;
                                self.index.canonical_lineage_open = false;
                                self.index.canonical_pick_open = false;
                                self.index.canonical_pick_selection.clear();
                                        self.change_version = None;
                                self.page_ref.target.leave_workspace();
                            }
                            self.msg = "索引已删除".to_string();
                        }
                        Err(e) => {
                            self.msg = format!("删除失败：{e}");
                            self.index.canonical_index_manage = Some(manage);
                        }
                    }
                }
                CanonicalAction::CancelIndexManage => {
                    self.index.canonical_index_manage = None;
                }
                CanonicalAction::SwitchBranch(name) => {
                    // The header branch menu's pick (line
                    // YT): entering the branch ends the old
                    // branch's sessions (the IndexState
                    // helper carries that clearing) and the
                    // activation target leaves with them —
                    // its rows name the old branch's entries.
                    if self.index.canonical_branch != name {
                        self.index.canonical_enter_branch(name);
                        self.page_ref.target.leave_workspace();
                    }
                }
                CanonicalAction::OpenBranchCreate { existing } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    self.index.canonical_branch_create = Some(CanonicalBranchCreate {
                        index_id,
                        from_branch: self.index.canonical_branch.clone(),
                        name: String::new(),
                        existing,
                    });
                }
                CanonicalAction::ConfirmBranchCreate => {
                    let Some(dialog) = self.index.canonical_branch_create.take() else { continue };
                    let name = dialog.name.trim().to_string();
                    if name.is_empty() {
                        self.msg = "分支名称不能为空".to_string();
                        self.index.canonical_branch_create = Some(dialog);
                        continue;
                    }
                    if dialog.existing.iter().any(|n| n == &name) {
                        self.msg = format!("分支「{name}」已存在");
                        self.index.canonical_branch_create = Some(dialog);
                        continue;
                    }
                    let body = canonical_branch_create_body(&name, &dialog.from_branch);
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{}/branches", dialog.index_id),
                        Some(body),
                    ) {
                        Ok(_) => {
                            // A created branch is entered at
                            // once: it forks the branch the
                            // user was looking at, so the
                            // face shows the same rows — now
                            // standing on the new branch, and
                            // the next commit lands there.
                            self.index.canonical_enter_branch(name.clone());
                            self.page_ref.target.leave_workspace();
                            self.msg = format!("已创建分支「{name}」");
                        }
                        Err(e) => {
                            self.msg = format!("创建分支失败：{e}");
                            self.index.canonical_branch_create = Some(dialog);
                        }
                    }
                }
                CanonicalAction::CancelBranchCreate => {
                    self.index.canonical_branch_create = None;
                }
                CanonicalAction::ActivateSeam { before, after } => {
                    let anchor = crate::page_ref_state::SeamAnchor {
                        list: self.canonical_list_id(),
                        before,
                        after,
                    };
                    self.page_ref.target.activate_seam(anchor);
                }
                CanonicalAction::ActivateCard(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                }
                CanonicalAction::ClearTarget => {
                    self.page_ref.target.clear();
                }
                CanonicalAction::TogglePolicy(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, resolved) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let pairs = canonical_pair_entries(&stored, &resolved);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[i] = canonical_toggled_entry(&pairs[i].0, &pairs[i].1);
                    if self.canonical_commit_entries(&index_id, rows, "切换条目策略") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::MoveEntry(i, up) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() || (up && i == 0) || (!up && i + 1 >= stored.len()) {
                        continue;
                    }
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    if up {
                        rows.swap(i, i - 1);
                    } else {
                        rows.swap(i, i + 1);
                    }
                    if self.canonical_commit_entries(&index_id, rows, "调整条目顺序") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::MoveEntryTo(from, to) => {
                    // The entry drag's landing (line WJ):
                    // the same full-order commit + history
                    // record as MoveEntry, at drag distance —
                    // `to` is the insertion seam in pre-move
                    // coordinates, so past the origin it
                    // steps back one once the row is out.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if from >= stored.len() || to > stored.len() || to == from || to == from + 1 {
                        continue;
                    }
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    let row = rows.remove(from);
                    let at = if to > from { to - 1 } else { to };
                    rows.insert(at, row);
                    if self.canonical_commit_entries(&index_id, rows, "调整条目顺序") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                    }
                }
                CanonicalAction::DeleteEntry(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let removed_id = canonical_entry_id(&stored[i]);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows.remove(i);
                    if self.canonical_commit_entries(&index_id, rows, "删除条目") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        let list = self.canonical_list_id();
                        self.page_ref.target.reference_deleted(&list, &removed_id);
                    }
                }
                CanonicalAction::OpenReplace(entry_id) => {
                    // The entry card's 「模块更换」 button
                    // (user ruling 2026-12-11): straight to
                    // the #30 wall in the multi-select
                    // replacement session — Ctrl/Shift+click
                    // picks the modules that replace this
                    // entry, 确定 / 取消 in the top bar —
                    // instead of the in-face single-select
                    // panel this arm used to raise. The
                    // session's lifecycle is
                    // index/insert_session.rs.
                    self.replace_pick_open(entry_id);
                }
                CanonicalAction::OpenVersion(entry_id) => {
                    // 「更换版本」直达该模块 #31 带确认页头
                    // (user rulings 2026-12-04 23:20 /
                    // 2026-12-11): the seat opens the
                    // change-version session and lands on
                    // the module's version wall — the same
                    // selection-session page as the drills
                    // just discussed, 确认更换 / 取消 in the
                    // top bar — instead of the in-face
                    // version panel this arm used to raise.
                    // The session's lifecycle is
                    // index/change_version_session.rs.
                    self.change_version_open(entry_id);
                }
                CanonicalAction::OpenPick => {
                    // 「从页面库选择并插入」直达 #30 选页
                    // (user ruling 2026-12-11): the seat
                    // opens the insert-pick session and
                    // lands on the module wall — modules
                    // already in the index greyed and
                    // unselectable there — instead of the
                    // in-face insert panel this arm used
                    // to raise. The session's lifecycle is
                    // index/insert_session.rs.
                    self.insert_pick_open();
                }
                CanonicalAction::ConfirmPick => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let list_id = self.canonical_list_id();
                    let anchor = match self.page_ref.target.current() {
                        crate::page_ref_state::ActivationTarget::Seam(anchor) if anchor.list == list_id => anchor.clone(),
                        _ => {
                            self.msg = "插入失败：没有激活的插入缝".to_string();
                            continue;
                        }
                    };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let entry_ids: Vec<String> = stored.iter().map(canonical_entry_id).collect();
                    let at = match anchor.resolve_for_copy(&entry_ids) {
                        crate::page_ref_state::AnchorResolution::Exact(at)
                        | crate::page_ref_state::AnchorResolution::Degraded(at) => at,
                        crate::page_ref_state::AnchorResolution::Invalid => {
                            // Both anchors gone: fail, keep the
                            // target and the picker (SS3.4/SS3.5).
                            self.msg = "插入失败：锚点已失效，请重新选择位置".to_string();
                            continue;
                        }
                    };
                    // Every pick names its own version slot
                    // (rulings 2026-12-06 02:15/02:19 +
                    // 03:26): a pick is skipped when a stored
                    // entry — or an earlier pick of this same
                    // confirmation — already holds that slot.
                    // The panel greys held slots out up front;
                    // this pass re-derives the same keys, and
                    // the core commit re-checks authoritatively
                    // (no second duplicate logic anywhere).
                    let taken: Vec<(String, String)> = stored
                        .iter()
                        .map(canonical_stored_entry_slot)
                        .collect();
                    let mut claimed: Vec<(String, String)> = Vec::new();
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    let mut inserted = 0usize;
                    let mut skipped: Vec<String> = Vec::new();
                    for pick in self.index.canonical_pick_selection.clone() {
                        let slot = canonical_pick_slot(&pick.module_id, pick.version_id.as_deref());
                        if taken.contains(&slot) || claimed.contains(&slot) {
                            skipped.push(pick.module_id.clone());
                            continue;
                        }
                        let detail = self
                            .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                            .ok();
                        let versions = detail
                            .as_ref()
                            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                            .unwrap_or_default();
                        // The version the pick lands on: its
                        // pinned formal, or the module's latest
                        // formal for a follow-latest pick.
                        let anchor = match &pick.version_id {
                            Some(version_id) => Some(version_id.clone()),
                            None => canonical_latest_formal(&versions),
                        };
                        let Some(anchor) = anchor else {
                            skipped.push(pick.module_id.clone());
                            continue;
                        };
                        // The landing language is the target
                        // version's ACTUAL display language: the
                        // global preference resolved through the
                        // base-language chain by the pages read
                        // (spec SS6; line L2 / audit G-11) —
                        // never the version's storage-order first
                        // group. Only when the preference chain
                        // resolves to no group at all does the
                        // first group remain, as the creation
                        // record of an otherwise unpresentable
                        // version.
                        let mut language = self.canonical_resolved_landing_language(&anchor);
                        if language.is_empty() {
                            language = self
                                .call_work("GET", &format!("/v1/module-versions/{anchor}"), None)
                                .ok()
                                .and_then(|v| {
                                    v.get("languages")
                                        .and_then(Value::as_array)
                                        .and_then(|ls| ls.first())
                                        .map(|l| s(l, "language"))
                                })
                                .unwrap_or_default();
                        }
                        if language.is_empty() {
                            skipped.push(pick.module_id.clone());
                            continue;
                        }
                        let Some(entry) =
                            canonical_pick_entry(&versions, pick.version_id.as_deref(), &language)
                        else {
                            skipped.push(pick.module_id.clone());
                            continue;
                        };
                        rows.insert(at + inserted, entry);
                        claimed.push(slot);
                        inserted += 1;
                    }
                    if inserted == 0 {
                        self.msg = "没有可插入的内容（所选版本槽已存在或暂无正式版）".to_string();
                        continue;
                    }
                    if self.canonical_commit_entries(&index_id, rows, "插入条目") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        // A successful insert consumes the
                        // insertion position (spec SS3.5).
                        self.index.canonical_pick_open = false;
                        self.index.canonical_pick_selection.clear();
                        self.page_ref.target.insert_succeeded();
                        if !skipped.is_empty() {
                            self.msg = format!("已插入 {inserted} 条，跳过 {} 条", skipped.len());
                        }
                    }
                }
                CanonicalAction::ImportPptAtSeam => {
                    // Line ZA, the composition's first half:
                    // capture the seam this strip stands on
                    // and the open index as a ticket, then
                    // start the standing import funnel in
                    // exactly the form the index side's own
                    // picker entry runs it (folder-less
                    // modules, the deck's own plan, per-page
                    // off — the #20 caliber of
                    // act_import_ppt_for_index / the #20
                    // wall drop). The import's terminal beat
                    // reads the ticket and runs the standing
                    // insertion; nothing here imports or
                    // inserts by itself.
                    let Some(index_id) = self.index.canonical_selected_id.clone() else {
                        continue;
                    };
                    let anchor = match self.page_ref.target.current() {
                        crate::page_ref_state::ActivationTarget::Seam(anchor)
                            if anchor.list == self.canonical_list_id() =>
                        {
                            anchor.clone()
                        }
                        _ => {
                            self.msg = "插入失败：没有激活的插入缝".to_string();
                            continue;
                        }
                    };
                    if !self.need_identity_local("导入 PPT") {
                        continue;
                    }
                    if self.importing.is_some() {
                        self.msg = "正在导入，请稍候…".to_string();
                        continue;
                    }
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("PowerPoint", &["pptx"])
                        .pick_file()
                    else {
                        continue;
                    };
                    self.index.canonical_import_insert =
                        Some(CanonicalImportInsert { index_id, anchor });
                    self.import_ppt_path_scoped(path, None, None, None, false);
                    // A synchronous start failure (an
                    // unreadable file, no local library)
                    // never reaches a terminal beat: the
                    // funnel already said so, and the ticket
                    // must not outlive the import it names.
                    if self.importing.is_none()
                        && self.module_import_plan_prompt.is_none()
                        && self.module_dup_prompt.is_none()
                    {
                        self.index.canonical_import_insert = None;
                    }
                }
                CanonicalAction::ChangeVersion { entry_id, version_id } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else { continue };
                    let module_id = canonical_entry_module_id(&stored[pos]);
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                        .ok();
                    let versions = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let Some(latest) = canonical_latest_formal(&versions) else { continue };
                    // The landing rule: the latest formal follows
                    // latest; anything older pins (fixed-purity:
                    // the picker only offers formals).
                    let policy = if version_id == latest {
                        "{\"mode\":\"latest\"}"
                    } else {
                        "{\"mode\":\"locked\"}"
                    };
                    let mut row = canonical_commit_row(&stored[pos]);
                    row["version_id"] = json!(version_id);
                    row["policy_json"] = json!(policy);
                    row["entry_json"] = json!(canonical_patch_payload_version(&s(&stored[pos], "entry_json"), &version_id));
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[pos] = row;
                    if self.canonical_commit_entries(&index_id, rows, "更换条目版本") {
                        let branch = self.index.canonical_branch.clone();
                        let after = self.canonical_stored_entries_on(&index_id, &branch);
                        self.canonical_record_entry_history(vec![(
                            index_id.clone(),
                            branch,
                            stored,
                            after,
                        )]);
                        // A landed change spends the
                        // change-version session standing
                        // on #31 (its confirm reads the
                        // absence as the success signal);
                        // the quick strip's own clicks carry
                        // no session and clear nothing.
                        self.change_version = None;
                    }
                }
                CanonicalAction::OpenHistory(commit_id) => {
                    self.index.canonical_history = Some(commit_id);
                    self.index.canonical_compare = None;
                }
                CanonicalAction::ToggleComparePick(commit_id) => {
                    let picks = &mut self.index.canonical_compare_picks;
                    if let Some(pos) = picks.iter().position(|pick| pick == &commit_id) {
                        picks.remove(pos);
                    } else {
                        // Two picks at most: a third pick
                        // retires the earliest one.
                        if picks.len() >= 2 {
                            picks.remove(0);
                        }
                        picks.push(commit_id);
                    }
                }
                CanonicalAction::OpenCompare => {
                    if self.index.canonical_compare_picks.len() == 2 {
                        let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                        let branch = self.index.canonical_branch.clone();
                        // The pair ordered by commit time:
                        // the older commit is the comparison's
                        // base, whichever was picked first. A
                        // failed list read falls back to pick
                        // order rather than blocking the face.
                        let commits = self
                            .call_work(
                                "GET",
                                &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                                None,
                            )
                            .ok()
                            .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
                            .unwrap_or_default();
                        let stamp = |id: &str| {
                            commits
                                .iter()
                                .find(|commit| s(commit, "id") == id)
                                .and_then(|commit| commit.get("created_ms").and_then(Value::as_i64))
                                .unwrap_or(i64::MAX)
                        };
                        let first = self.index.canonical_compare_picks[0].clone();
                        let second = self.index.canonical_compare_picks[1].clone();
                        self.index.canonical_compare = Some(if stamp(&first) <= stamp(&second) {
                            (first, second)
                        } else {
                            (second, first)
                        });
                    }
                }
                CanonicalAction::CloseCompare => {
                    self.index.canonical_compare = None;
                }
                CanonicalAction::PublishPins(commit_id) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/pins"),
                        Some(json!({ "commit_id": commit_id })),
                    ) {
                        Ok(_) => self.msg = "已发布到钉板".to_string(),
                        Err(e) => self.msg = format!("发布失败：{e}"),
                    }
                }
                CanonicalAction::ClearPins => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work("DELETE", &format!("/v1/module-indexes/{index_id}/pins"), None) {
                        Ok(_) => self.msg = "钉板已清除".to_string(),
                        Err(e) => self.msg = format!("清除钉板失败：{e}"),
                    }
                }
                CanonicalAction::ConfirmSubmission => {
                    let Some(submission) = self.index.canonical_submission.take() else { continue };
                    // The review gates stand at the send, in
                    // review.rs's posture: they speak through
                    // msg and the dialog reopens with the
                    // choices intact — nothing is half-sent.
                    if !self.require_org_online("投稿") || !self.need_identity("投稿") {
                        self.index.canonical_submission = Some(submission);
                        continue;
                    }
                    // Build the package from the local library
                    // through the LocalStore seat, by target
                    // (line YH): an index/presentation target
                    // rides XM0's index packager (every
                    // language group of every resolved
                    // version, frozen at the dialog's commit
                    // choice); a module/version target rides
                    // the module packager — one version,
                    // whole, the single entry frozen on it.
                    let package = self.local.as_ref().map(|l| match &submission.target {
                        CanonicalSubmissionTarget::Index {
                            index_id,
                            commit_id,
                        } => l.build_module_index_submission_package(
                            index_id,
                            commit_id.as_deref(),
                        ),
                        CanonicalSubmissionTarget::Module { module_id } => {
                            l.build_module_submission_package(module_id, None)
                        }
                        CanonicalSubmissionTarget::Version {
                            module_id,
                            version_id,
                        } => l.build_module_submission_package(
                            module_id,
                            Some(version_id.as_str()),
                        ),
                    });
                    let (manifest, files) = match package {
                        Some(Ok(p)) => p,
                        Some(Err(e)) => {
                            self.msg = format!("投稿组包失败：{e}");
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                        None => {
                            self.msg = "投稿失败：本地库未打开".to_string();
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                    };
                    let manifest = match serde_json::to_value(&manifest) {
                        Ok(v) => v,
                        Err(e) => {
                            self.msg = format!("投稿组包失败：{e}");
                            self.index.canonical_submission = Some(submission);
                            continue;
                        }
                    };
                    let files = canonical_submission_files(&files);
                    let body = canonical_submission_body(&submission, &manifest, &files);
                    // The send is a remote call, deliberately
                    // NOT call_work: local_dispatch holds no
                    // submissions arm (verified at build time
                    // — the path names no local route and is
                    // no claimed write), so the package goes
                    // straight to the server's submission door.
                    match self.call("POST", "/v1/submissions", Some(body)) {
                        Ok(v) => {
                            // The answer's state names the gate
                            // the package entered: it waits at
                            // its scope's gate, and the message
                            // says which — the submitter must
                            // never read a queued package as
                            // landed.
                            self.msg = match s(&v, "state").as_str() {
                                "pending_dept" => "已投稿，等待部门审核".to_string(),
                                "pending_admin" => {
                                    "已投稿，等待管理员审核".to_string()
                                }
                                _ => "已投稿".to_string(),
                            };
                        }
                        Err(e) => {
                            // The dialog reopens with the choices
                            // intact (the management dialog's
                            // failure discipline): the failure
                            // speaks, nothing is half-submitted.
                            // A standing pending package for the
                            // same index is the server's own
                            // refusal and surfaces verbatim.
                            self.msg = format!("投稿失败：{e}");
                            self.index.canonical_submission = Some(submission);
                        }
                    }
                }
                CanonicalAction::CancelSubmission => {
                    self.index.canonical_submission = None;
                }
                CanonicalAction::Paste => {
                    self.canonical_service_paste();
                }
                CanonicalAction::CopyEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                    self.canonical_service_copy();
                }
                CanonicalAction::CutEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.page_ref.target.activate_card(list, entry_id);
                    self.canonical_service_cut();
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Pasteboard execution (spec SS4/SS5/SS7; SS8.3: every entry
// point funnels into these functions and nowhere else),
// against the ONE app-level clipboard (App::page_ref, line
// L4). Three payload kinds arrive (page_ref_state::ClipPayload):
//   - Versions — the SS4.5 unit as ruled 2026-12-06 01:21 is
//     (module, version): pasting mints one fixed entry per
//     version, in selection order, pinned at the cut version.
//     Versions never leave their module, so a cut pasted here
//     is executed as a copy and reported as
//     PasteOutcome::CutDowngradedToIndex: the source stays,
//     the cut state is NOT consumed, repeat pastes stay
//     possible, only Esc cancels it.
//   - Entries — this face's own currency: a copy mints fresh
//     entries (payload entry_id stripped; the core issues new
//     IDs, line O); a cut is a true move — within this index
//     by re-seating the same rows in one commit, across
//     indexes by committing the target first and the source
//     removal second (SS7.3: never delete the source before
//     the target exists).
//   - PageRefs — page-level content does NOT enter #20 (the
//     01:21 ruling: pages circulate between page groups
//     only), so that paste fails with the state untouched.
// Every failure leaves the target and the clipboard exactly
// as they were (SS5.2/SS7.3); outcomes are reported through
// PageRefState::on_paste_outcome so each side consumes by
// its own table.
// ---------------------------------------------------------------------------

impl App {
    /// Copy the active card's entry into the app clipboard
    /// (SS4.3): the source entry stays; every paste mints a
    /// fresh entry carrying a fresh ID.
    pub(crate) fn canonical_service_copy(&mut self) {
        let Some(clip) = self.canonical_active_clip_entry() else {
            self.msg = "复制失败：先点击一张条目卡片".to_string();
            return;
        };
        let list = self.canonical_list_id();
        self.page_ref.clipboard.set_copy_entries(vec![clip], list);
        self.msg = "已复制条目：到目标索引激活插入位置后粘贴".to_string();
    }

    /// Cut the active card's entry (SS4.4): registration only —
    /// the entry leaves its source index in the paste that
    /// truly moves it, never before.
    pub(crate) fn canonical_service_cut(&mut self) {
        let Some(clip) = self.canonical_active_clip_entry() else {
            self.msg = "剪切失败：先点击一张条目卡片".to_string();
            return;
        };
        let list = self.canonical_list_id();
        self.page_ref.clipboard.set_cut_entries(vec![clip], list);
        self.msg = "已剪切条目：到目标位置粘贴即完成移动".to_string();
    }

    /// Whether the face's active target is a card whose
    /// stored entry the service copy / cut would spend
    /// (line XT-3, gaps G13/G14): the read-only twin of
    /// canonical_active_clip_entry's gate — an index is
    /// open, the activation is a card of this face's list,
    /// and the entry is still in the stored head entries.
    /// The bottom bar's entry clipboard seat and the
    /// footer count chip gate on it; the spend itself
    /// stays with the service copy / cut above.
    pub(crate) fn canonical_entry_clip_ready(&self) -> bool {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return false;
        };
        let list = self.canonical_list_id();
        let entry_id = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card)
                if card.list == list =>
            {
                card.reference_id.clone()
            }
            _ => return false,
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        stored.iter().any(|e| canonical_entry_id(e) == entry_id)
    }

    /// The stored entry behind the active card, when the
    /// active target is a card of THIS face's list.
    fn canonical_active_clip_entry(&mut self) -> Option<crate::page_ref_state::ClipEntry> {
        let index_id = self.index.canonical_selected_id.clone()?;
        let list = self.canonical_list_id();
        let entry_id = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card) if card.list == list => {
                card.reference_id.clone()
            }
            _ => return None,
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        stored
            .iter()
            .find(|e| canonical_entry_id(e) == entry_id)
            .map(canonical_clip_entry)
    }

    /// The face's paste entry point — also the deck bar's
    /// (line DF1: Ctrl+V and the paste buttons route here
    /// while this face stands, never to the fragment landings
    /// keyed on the legacy index stack).
    pub(crate) fn canonical_service_paste(&mut self) {
        use crate::page_ref_state::ClipPayload;
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return;
        };
        // Spec SS5, last row: no target, paste fails — never
        // a default append to the end of the list. A failed
        // paste consumes nothing on either side (SS5.2).
        if matches!(
            self.page_ref.paste_plan(crate::page_ref_state::WorkspaceKind::Index),
            crate::page_ref_state::PasteTargetPlan::NoTarget
        ) {
            self.msg = "粘贴失败：没有激活的插入位置或卡片（规范 §五：不默认追加到末尾）".to_string();
            return;
        }
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let list_id = self.canonical_list_id();
        let Some(at) =
            canonical_paste_position(&stored, self.page_ref.target.current(), &list_id)
        else {
            self.msg = "粘贴失败：激活目标已失效（规范 §3.4）".to_string();
            return;
        };
        match &clip.payload {
            ClipPayload::PageRefs(_) => {
                self.msg = "粘贴失败：页面引用不能粘贴到索引——跨到 #20 的单位是（模块，版本）（裁定 2026-12-06 01:21）".to_string();
            }
            ClipPayload::Versions(versions) => {
                self.canonical_paste_versions(&index_id, &stored, at, &clip, versions);
            }
            ClipPayload::Entries(entries) => {
                self.canonical_paste_entries(&index_id, &stored, at, &clip, entries);
            }
        }
    }

    /// SS4.5 paste execution (rulings 2026-12-06 01:21 and
    /// 02:15/02:19): one fixed entry per cut version, in
    /// selection order — entry granularity is the module
    /// VERSION, so several versions of one module land as
    /// several entries. All validation happens before the
    /// single commit (SS7.2): the payload is one module's
    /// versions, every version an active formal with a
    /// language group, and no version's fixed slot already
    /// occupied in this index — occupied meaning a fixed
    /// entry pinning that very version (a follow-latest entry
    /// of the module is a different slot and never blocks).
    /// Any failure fails the whole paste: no partial entries
    /// land, the target and the clipboard stay untouched.
    fn canonical_paste_versions(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        versions: &[crate::page_ref_state::ClipVersion],
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        let Some(first) = versions.first() else {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        };
        let module_id = first.module_id.clone();
        if versions.iter().any(|v| v.module_id != module_id) {
            self.msg = "粘贴失败：版本载荷跨越多个模块".to_string();
            return;
        }
        // Every version is validated before anything commits.
        // Each must still be an active formal (fixed-purity,
        // ruling 2026-12-06 00:12): never a draft, never one
        // sitting in the recycle bin. The core re-validates all
        // of this at commit (consumed versions included); this
        // read also yields the entry's language and the display
        // number for messages.
        let mut prepared: Vec<(String, String, String)> = Vec::new();
        for cut in versions {
            let version_id = cut.version_id.clone();
            let Some(detail) = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
            else {
                self.msg = "粘贴失败：所剪版本已不存在".to_string();
                return;
            };
            let version = detail.get("version").cloned().unwrap_or(Value::Null);
            if s(&version, "id") != version_id || s(&version, "module_id") != module_id {
                self.msg = "粘贴失败：所剪版本已不存在".to_string();
                return;
            }
            let trashed = version
                .get("trashed_ms")
                .is_some_and(|t| !t.is_null());
            if s(&version, "kind") != "formal" || trashed {
                self.msg = "粘贴失败：固定条目只能指向活动正式版（草稿与回收站版本不可钉）".to_string();
                return;
            }
            let languages: Vec<String> = detail
                .get("languages")
                .and_then(Value::as_array)
                .map(|ls| {
                    ls.iter()
                        .map(|l| s(l, "language"))
                        .filter(|l| !l.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            // The pasted entry's language is the pinned
            // version's ACTUAL display language under the
            // global preference, resolved through the base
            // chain (line L2 / audit G-11) — not a
            // face-private language and not the storage-order
            // first group; the first group remains only when
            // the preference chain resolves to no group at
            // all. Resolved per version: each pasted entry
            // lands in its own version's actual language.
            let resolved_language = self.canonical_resolved_landing_language(&version_id);
            let language = if !resolved_language.is_empty() {
                resolved_language
            } else {
                languages.first().cloned().unwrap_or_default()
            };
            if language.is_empty() {
                self.msg = "粘贴失败：所剪版本没有任何语言页面组".to_string();
                return;
            }
            prepared.push((version_id, s(&version, "number"), language));
        }
        // Slot check: each pasted version takes its
        // fixed:<version_id> slot (keyed by the stable ID,
        // never the display number). A slot already held — by
        // a stored entry, or by an earlier version of this
        // very payload — makes the paste a duplicate entry:
        // fail whole, before any commit.
        let taken: Vec<(String, String)> =
            stored.iter().map(canonical_stored_entry_slot).collect();
        let candidates: Vec<(String, String)> = prepared
            .iter()
            .map(|(version_id, _, _)| (module_id.clone(), format!("fixed:{version_id}")))
            .collect();
        if let Some((_, slot)) = canonical_first_slot_collision(&taken, &candidates) {
            let version_id = slot.strip_prefix("fixed:").unwrap_or(&slot);
            let number = prepared
                .iter()
                .find(|(id, _, _)| id == version_id)
                .map(|(_, number, _)| number.as_str())
                .unwrap_or(version_id);
            self.msg = format!(
                "粘贴失败：版本 {number} 已在本索引中（同一模块的同一版本只能有一条固定条目）"
            );
            return;
        }
        let new_rows: Vec<Value> = prepared
            .iter()
            .map(|(version_id, _, language)| canonical_version_paste_row(version_id, language))
            .collect();
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &new_rows);
        if self.canonical_commit_entries(index_id, rows, "粘贴版本为条目") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(index_id, &branch);
            self.canonical_record_entry_history(vec![(
                index_id.to_string(),
                branch,
                stored.to_vec(),
                after,
            )]);
            // Downgrade bookkeeping (SS4.5/SS5.2): a cut
            // pasted here executed as a copy — reporting
            // CutDowngradedToIndex is exactly what keeps the
            // clipboard side from consuming the cut state.
            let outcome = if clip.op == ClipOp::Cut {
                PasteOutcome::CutDowngradedToIndex
            } else {
                PasteOutcome::CopySucceeded
            };
            self.page_ref.on_paste_outcome(outcome);
            self.msg = if clip.op == ClipOp::Cut {
                format!(
                    "已粘贴 {} 条固定条目（各钉所剪版本）；来源版本保留，剪切状态未消费，可重复粘贴",
                    prepared.len()
                )
            } else {
                format!("已粘贴 {} 条固定条目（各钉所复制版本）", prepared.len())
            };
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
        }
    }

    /// Entry-payload paste execution (line L4). A copy mints
    /// new entries; a cut is a true move — within this index
    /// by re-seating the same rows in one commit, across
    /// indexes by committing the target first and the source
    /// removal second (SS7.3). Version-slot collisions fail
    /// the whole paste before any commit (SS7.2, and the
    /// core's per-slot commit validation, rulings 2026-12-06
    /// 02:15/02:19): same module + same pinned version, or a
    /// second follow-latest entry of a module. A module's
    /// OTHER versions never block, and fixed entries never
    /// block a follow-latest entry, nor the reverse.
    fn canonical_paste_entries(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::{ClipOp, PasteOutcome};
        if entries.is_empty() {
            self.msg = "粘贴失败：剪贴板为空".to_string();
            return;
        }
        match clip.op {
            ClipOp::Copy => {
                let taken: Vec<(String, String)> =
                    stored.iter().map(canonical_stored_entry_slot).collect();
                let candidates: Vec<(String, String)> = entries
                    .iter()
                    .map(|e| canonical_entry_slot(&e.module_id, &e.version_id, &e.policy_json))
                    .collect();
                if canonical_first_slot_collision(&taken, &candidates).is_some() {
                    self.msg = "粘贴失败：所复制条目与本索引已有条目占用同一版本槽（同一模块的同一版本、或保持最新，各只能有一条）".to_string();
                    return;
                }
                let new_rows: Vec<Value> =
                    entries.iter().map(canonical_copied_entry_row).collect();
                let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                let rows = canonical_spliced_rows(&rows, at, &new_rows);
                if self.canonical_commit_entries(index_id, rows, "粘贴条目（复制）") {
                    let branch = self.index.canonical_branch.clone();
                    let after = self.canonical_stored_entries_on(index_id, &branch);
                    self.canonical_record_entry_history(vec![(
                        index_id.to_string(),
                        branch,
                        stored.to_vec(),
                        after,
                    )]);
                    self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                    self.msg = format!("已粘贴 {} 条新条目", entries.len());
                } else {
                    self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                }
            }
            ClipOp::Cut => {
                if clip.source == self.canonical_list_id() {
                    self.canonical_move_entries_within(index_id, stored, entries);
                } else {
                    self.canonical_move_entries_across(index_id, stored, at, clip, entries);
                }
            }
        }
    }

    /// A cut pasted back into its own index: the entries are
    /// re-seated, not recreated — one commit carries the
    /// whole list with their payloads verbatim, so their IDs
    /// survive (the core's parent-head rule). The landing
    /// position resolves against the list WITHOUT the moving
    /// entries: the seam anchor degrades by the copy rules
    /// (SS3.4); a card target that is itself moving fails.
    fn canonical_move_entries_within(
        &mut self,
        index_id: &str,
        stored: &[Value],
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::{ActivationTarget, AnchorResolution, PasteOutcome};
        let cut_ids: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        // Source verification by ID (SS6.2): every cut entry
        // must still be in this head; unrelated reordering of
        // the other entries is irrelevant.
        let stored_ids: Vec<String> = stored.iter().map(canonical_entry_id).collect();
        if cut_ids.iter().any(|id| !stored_ids.contains(id)) {
            self.msg = "粘贴失败：所剪条目已不在本索引中".to_string();
            return;
        }
        let remaining: Vec<Value> = stored
            .iter()
            .filter(|e| !cut_ids.contains(&canonical_entry_id(e)))
            .cloned()
            .collect();
        let remaining_ids: Vec<String> =
            remaining.iter().map(canonical_entry_id).collect();
        let at = match self.page_ref.target.current() {
            ActivationTarget::Seam(anchor) => match anchor.resolve_for_copy(&remaining_ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => at,
                AnchorResolution::Invalid => {
                    self.msg = "粘贴失败：激活目标已失效（规范 §3.4）".to_string();
                    return;
                }
            },
            ActivationTarget::Card(card) => {
                match remaining_ids.iter().position(|id| id == &card.reference_id) {
                    Some(pos) => pos + 1,
                    None => {
                        self.msg = "粘贴失败：激活卡片正是所剪条目本身".to_string();
                        return;
                    }
                }
            }
            ActivationTarget::None => {
                self.msg = "粘贴失败：没有激活的插入位置或卡片（规范 §五）".to_string();
                return;
            }
        };
        let moved: Vec<Value> = entries.iter().map(canonical_moved_entry_row).collect();
        let rows: Vec<Value> = remaining.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &moved);
        if self.canonical_commit_entries(index_id, rows, "移动条目") {
            let branch = self.index.canonical_branch.clone();
            let after = self.canonical_stored_entries_on(index_id, &branch);
            self.canonical_record_entry_history(vec![(
                index_id.to_string(),
                branch,
                stored.to_vec(),
                after,
            )]);
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            self.msg = format!("已移动 {} 条条目", entries.len());
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
        }
    }

    /// A cut pasted from another index (or branch): a true
    /// move across lists. The order follows SS7.3 — the
    /// target commit lands first; only then is the source
    /// head rewritten without the moved entries. If the
    /// source rewrite fails after the target landed, the
    /// split is reported honestly and the cut state is NOT
    /// consumed.
    fn canonical_move_entries_across(
        &mut self,
        index_id: &str,
        stored: &[Value],
        at: usize,
        clip: &crate::page_ref_state::ClipboardState,
        entries: &[crate::page_ref_state::ClipEntry],
    ) {
        use crate::page_ref_state::PasteOutcome;
        // The source list key is "{index_id}#{branch}" (this
        // face's own ListId shape); anything else is not an
        // entry source this face can rewrite.
        let Some((source_index, source_branch)) = clip.source.key.rsplit_once('#') else {
            self.msg = "粘贴失败：剪切来源不是索引条目列表".to_string();
            return;
        };
        if clip.source.kind != crate::page_ref_state::WorkspaceKind::Index
            || source_index.is_empty()
        {
            self.msg = "粘贴失败：剪切来源不是索引条目列表".to_string();
            return;
        }
        let taken: Vec<(String, String)> =
            stored.iter().map(canonical_stored_entry_slot).collect();
        let candidates: Vec<(String, String)> = entries
            .iter()
            .map(|e| canonical_entry_slot(&e.module_id, &e.version_id, &e.policy_json))
            .collect();
        if canonical_first_slot_collision(&taken, &candidates).is_some() {
            self.msg = "粘贴失败：所剪条目与目标索引已有条目占用同一版本槽（同一模块的同一版本、或保持最新，各只能有一条）".to_string();
            return;
        }
        // Source verification by ID (SS6.2) against the
        // source head as it stands NOW.
        let source_head = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{source_index}/branches/{source_branch}"),
                None,
            )
            .ok();
        let source_stored = source_head
            .as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let source_ids: Vec<String> =
            source_stored.iter().map(canonical_entry_id).collect();
        if entries.iter().any(|e| !source_ids.contains(&e.entry_id)) {
            self.msg = "粘贴失败：所剪条目已不在来源索引中".to_string();
            return;
        }
        let moved: Vec<Value> = entries.iter().map(canonical_moved_entry_row).collect();
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let rows = canonical_spliced_rows(&rows, at, &moved);
        if !self.canonical_commit_entries(index_id, rows, "粘贴条目（移动自其他索引）") {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            return;
        }
        // The target half has landed, so its history change is
        // already certain, whatever the source half does next
        // (line G9).
        let target_branch = self.index.canonical_branch.clone();
        let target_after = self.canonical_stored_entries_on(index_id, &target_branch);
        let mut changes = vec![(
            index_id.to_string(),
            target_branch,
            stored.to_vec(),
            target_after,
        )];
        // The target exists; now the source removal (SS7.3's
        // second half), through a branch-explicit commit that
        // does not depend on this face's current selection.
        let cut_ids: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        let source_rows: Vec<Value> = source_stored
            .iter()
            .filter(|e| !cut_ids.contains(&canonical_entry_id(e)))
            .map(canonical_commit_row)
            .collect();
        if self.canonical_commit_entries_on(
            source_index,
            source_branch,
            source_rows,
            "移出条目（移动到其他索引）",
        ) {
            // Both halves landed: ONE history entry carrying
            // both sets, so one undo restores both heads.
            let source_after = self.canonical_stored_entries_on(source_index, source_branch);
            changes.push((
                source_index.to_string(),
                source_branch.to_string(),
                source_stored,
                source_after,
            ));
            self.canonical_record_entry_history(changes);
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            self.msg = format!("已移动 {} 条条目到本索引", entries.len());
        } else {
            // The honest split (SS7.3): record only the half
            // that landed -- the target insert -- so undo can
            // still take it back out.
            self.canonical_record_entry_history(changes);
            self.msg = "条目已粘贴到本索引，但来源索引的移除失败——剪切状态已保留，请核对来源索引".to_string();
        }
    }

    /// A commit on an explicit branch, without this face's
    /// presentation-language response shaping: the commit
    /// content is identical (the language field only shapes
    /// the response's resolved read), so cross-index move
    /// bookkeeping can write a foreign head without touching
    /// the face's own branch/language state.
    fn canonical_commit_entries_on(
        &mut self,
        index_id: &str,
        branch: &str,
        rows: Vec<Value>,
        message: &str,
    ) -> bool {
        let body = json!({ "message": message, "entries": rows });
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
            Some(body),
        ) {
            Ok(_) => true,
            Err(e) => {
                self.msg = format!("提交失败：{e}");
                false
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_create_body_names_the_fork_source() {
        // Line YT: the create body carries the new branch's
        // name and the branch it forks from — the dispatch
        // arm reads exactly these two fields, and the core
        // copies the named branch's current head.
        let body = canonical_branch_create_body("dev", "main");
        assert_eq!(body["name"], json!("dev"));
        assert_eq!(body["from_branch"], json!("main"));
    }

    fn entry(id: &str, version: &str, policy: &str) -> Value {
        json!({
            "version_id": version,
            "language": "zh",
            "policy_json": policy,
            "entry_json": format!("{{\"entry_id\":\"{id}\",\"module_id\":\"m1\",\"version_id\":\"{version}\"}}"),
        })
    }

    #[test]
    fn reselect_seed_picks_wear_each_entry_slot() {
        // 重选页面 opens with every entry module active
        // in its own slot: latest stays latest, a fixed
        // entry seeds its pinned version, order kept.
        let entries = vec![
            entry("e1", "v2", "{\"mode\":\"latest\"}"),
            entry("e2", "v1", "{\"mode\":\"locked\"}"),
        ];
        let picks = canonical_reselect_seed_picks(&entries);
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].module_id, "m1");
        assert_eq!(picks[0].version_id, None);
        assert_eq!(picks[1].version_id.as_deref(), Some("v1"));
    }

    fn versions_fixture() -> Vec<Value> {
        vec![
            json!({ "id": "v1", "kind": "formal", "number": "1.0.0" }),
            json!({ "id": "v2", "kind": "formal", "number": "1.1.0" }),
            json!({ "id": "v3", "kind": "draft", "number": null }),
        ]
    }

    #[test]
    fn wall_reseat_order_seats_the_batch_at_the_seam() {
        // Line WJ: the wall drag submits the home group's
        // FULL new order — the dragged card seats in front
        // of the seam's card, or appends at None.
        let group: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let drag = |id: &str| vec![id.to_string()];
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("a"), Some("c")),
            Some(vec!["b".to_string(), "a".to_string(), "c".to_string(), "d".to_string()])
        );
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), None),
            Some(vec!["a".to_string(), "c".to_string(), "d".to_string(), "b".to_string()])
        );
        // Drops that change nothing make no call: seating a
        // card in front of its successor, appending the
        // last card, and a seam naming the dragged card
        // itself are all no-ops.
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), Some("c")),
            None
        );
        assert_eq!(canonical_wall_reseat_order(&group, &drag("d"), None), None);
        assert_eq!(
            canonical_wall_reseat_order(&group, &drag("b"), Some("b")),
            None
        );
    }

    #[test]
    fn wall_splice_order_restores_the_full_group() {
        // Line XW: under the toolbar search the drag's
        // reseat speaks for the presented subset only;
        // splicing lays the subset's new order over the
        // slots it held in the full group order, and the
        // unpresented ids keep their slots.
        let full: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let presented: Vec<String> = ["d", "b"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            canonical_wall_splice_order(&full, &presented),
            vec![
                "a".to_string(),
                "d".to_string(),
                "c".to_string(),
                "b".to_string(),
                "e".to_string()
            ]
        );
        // The whole group presented: the splice is the
        // identity on the submitted order.
        assert_eq!(canonical_wall_splice_order(&full, &full), full);
    }

    #[test]
    fn entry_drag_target_reads_vertical_centers() {
        // Line WJ: the target seam is the first card whose
        // center the pointer has not passed; past the last
        // card it is the trailing seam (the list's length).
        let rects: Vec<(usize, egui::Rect)> = (0..3)
            .map(|i| {
                (
                    i,
                    egui::Rect::from_min_size(
                        egui::pos2(0.0, i as f32 * 100.0),
                        egui::vec2(200.0, 90.0),
                    ),
                )
            })
            .collect();
        let at = |y: f32| canonical_entry_drag_target(&rects, egui::pos2(10.0, y));
        assert_eq!(at(10.0), 0);
        assert_eq!(at(44.0), 0);
        assert_eq!(at(46.0), 1);
        assert_eq!(at(240.0), 2);
        assert_eq!(at(999.0), 3);
        assert_eq!(canonical_entry_drag_target(&[], egui::pos2(0.0, 0.0)), 0);
    }

    #[test]
    fn index_update_body_always_carries_the_full_triple() {
        // Line DF4 (gap G4): a rename confirm sends the
        // untouched folder and note along, a note confirm the
        // untouched name and folder — both route faces treat
        // an absent field as empty, so a partial body would
        // blank the fields the user did not mean to touch.
        let rename = canonical_index_update_body("新名", "folder-1", "原备注");
        assert_eq!(rename["name"], "新名");
        assert_eq!(rename["folder_id"], "folder-1");
        assert_eq!(rename["note"], "原备注");
        let note = canonical_index_update_body("原名", "", "改后的备注");
        assert_eq!(note["name"], "原名");
        assert_eq!(note["folder_id"], "");
        assert_eq!(note["note"], "改后的备注");
    }

    fn submission_fixture() -> CanonicalSubmission {
        CanonicalSubmission {
            target: CanonicalSubmissionTarget::Index {
                index_id: "midx-1".to_string(),
                commit_id: None,
            },
            title: "演示索引".to_string(),
            folder_id: String::new(),
            scope: "org_public".to_string(),
            intro: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn submission_body_carries_the_dialogs_choices() {
        // Line XM1 (publish retired, ruling 2026-12-07
        // 03:29): the scope is chosen at submission time and
        // rides the package — the dialog's tier passes
        // through verbatim, the folder, intro and note ride
        // when set, the manifest and files ride untouched,
        // and absent optionals stay absent (the landing's
        // own defaults: unfiled, no intro, no note).
        let manifest = json!({ "format": 2 });
        let files = json!({ "h-1": "AQID" });
        let mut submission = submission_fixture();
        submission.scope = "dept".to_string();
        submission.folder_id = "sf-1".to_string();
        submission.intro = "  落地条目简介  ".to_string();
        submission.note = "  请审核  ".to_string();
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert_eq!(body["title"], "演示索引");
        assert_eq!(body["source_index_id"], "midx-1");
        assert_eq!(body["folder_id"], "sf-1");
        assert_eq!(body["scope"], "dept");
        assert_eq!(body["intro"], "落地条目简介");
        assert_eq!(body["note"], "请审核");
        assert_eq!(body["manifest"], manifest);
        assert_eq!(body["files"], files);

        let bare = canonical_submission_body(&submission_fixture(), &manifest, &files);
        assert_eq!(bare["scope"], "org_public");
        assert!(bare.get("folder_id").is_none());
        assert!(bare.get("intro").is_none());
        assert!(bare.get("note").is_none());
    }

    #[test]
    fn submission_body_never_rewrites_the_scope() {
        // The retired publish mapping froze the tier to
        // `private` while its switch stood off; the
        // submission dialog has no switch and no private
        // tier — every tier the dialog can name, group tiers
        // included, reaches the server exactly as picked.
        let manifest = json!({ "format": 2 });
        let files = json!({});
        let mut submission = submission_fixture();
        submission.scope = "dept_sub".to_string();
        assert_eq!(
            canonical_submission_body(&submission, &manifest, &files)["scope"],
            "dept_sub"
        );
        submission.scope = "group:g-7".to_string();
        assert_eq!(
            canonical_submission_body(&submission, &manifest, &files)["scope"],
            "group:g-7"
        );
    }

    #[test]
    fn submission_body_module_and_version_targets_carry_no_source_index() {
        // Line YH: provenance is the index kinds' alone. A
        // module or version submission has no source index,
        // so the field stays absent (the server reads it as
        // no resubmission lineage) while the rest of the
        // body — title, scope, manifest, files — rides
        // exactly as the index form carries it.
        let manifest = json!({ "format": 2 });
        let files = json!({});
        let mut submission = submission_fixture();
        submission.target = CanonicalSubmissionTarget::Module {
            module_id: "mod-1".to_string(),
        };
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert!(body.get("source_index_id").is_none());
        assert_eq!(body["title"], "演示索引");
        assert_eq!(body["manifest"], manifest);
        submission.target = CanonicalSubmissionTarget::Version {
            module_id: "mod-1".to_string(),
            version_id: "ver-1".to_string(),
        };
        let body = canonical_submission_body(&submission, &manifest, &files);
        assert!(body.get("source_index_id").is_none());
    }

    #[test]
    fn submission_files_are_hash_to_base64() {
        // create_submission's exact-coverage check reads the
        // file set as a hash → base64 map: the keys are the
        // package's content hashes and the values the page
        // bytes, base64-encoded ([1,2,3] → "AQID").
        let files = canonical_submission_files(&[
            ("h-1".to_string(), vec![1, 2, 3]),
            ("h-2".to_string(), Vec::new()),
        ]);
        assert_eq!(files["h-1"], "AQID");
        assert_eq!(files["h-2"], "");
        assert_eq!(files.as_object().map(|m| m.len()), Some(2));
    }

    #[test]
    fn toggle_lock_pins_the_presented_version() {
        // Ruling 2026-12-06 00:18: locking pins the version the
        // resolved read presents in the presentation language —
        // here the stored entry points at v1 (its stored
        // language's latest) while the English presentation
        // resolved to v9; the lock must land on v9.
        let stored = entry("e1", "v1", "{\"mode\":\"latest\"}");
        let resolved = entry("e1", "v9", "{\"mode\":\"latest\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "version_id"), "v9");
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"locked\"}");
        // Identity survives: the payload still carries e1.
        assert_eq!(canonical_entry_id(&row), "e1");
        assert!(s(&row, "entry_json").contains("\"version_id\":\"v9\""));
    }

    #[test]
    fn toggle_unlock_releases_to_latest_keeping_the_anchor() {
        let stored = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let resolved = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"latest\"}");
        assert_eq!(s(&row, "version_id"), "v1", "unlock never moves the stored anchor");
        assert_eq!(canonical_entry_id(&row), "e1");
    }

    #[test]
    fn toggle_blocked_when_a_sibling_holds_the_target_slot() {
        // The toggle pre-check (line FIX1, on line O2's
        // report): the click must not be offered when the
        // core would refuse it for a slot collision — the
        // button greys out with a reason instead.
        // A locked entry releasing would take the module's
        // latest slot, which a sibling already holds.
        let latest = entry("e1", "v2", "{\"mode\":\"latest\"}");
        let locked = entry("e2", "v1", "{\"mode\":\"locked\"}");
        let entries = vec![latest.clone(), locked.clone()];
        assert_eq!(
            canonical_toggle_block_reason(&entries, &locked, &locked),
            Some("该模块已有一条保持最新条目")
        );
        // A latest entry locking onto the version it presents
        // (v2) is free while no sibling pins v2...
        assert_eq!(canonical_toggle_block_reason(&entries, &latest, &latest), None);
        // ...and blocked once a sibling pins that very version.
        let pinned_v2 = entry("e3", "v2", "{\"mode\":\"locked\"}");
        let entries = vec![latest.clone(), pinned_v2];
        assert_eq!(
            canonical_toggle_block_reason(&entries, &latest, &latest),
            Some("该版本已在本索引中")
        );
    }

    #[test]
    fn toggle_free_when_the_target_slot_is_unheld() {
        // No sibling on the target slot: the toggle stays
        // available in both directions, an entry never blocks
        // itself, and another module's entries never block —
        // slots are per (module, slot kind).
        let latest = entry("e1", "v2", "{\"mode\":\"latest\"}");
        let entries = vec![latest.clone()];
        assert_eq!(canonical_toggle_block_reason(&entries, &latest, &latest), None);
        let locked = entry("e2", "v1", "{\"mode\":\"locked\"}");
        let entries = vec![locked.clone()];
        assert_eq!(canonical_toggle_block_reason(&entries, &locked, &locked), None);
        let foreign_latest = json!({
            "version_id": "v1",
            "language": "zh",
            "policy_json": "{\"mode\":\"latest\"}",
            "entry_json": "{\"entry_id\":\"e9\",\"module_id\":\"m2\",\"version_id\":\"v1\"}",
        });
        let entries = vec![locked.clone(), foreign_latest];
        assert_eq!(canonical_toggle_block_reason(&entries, &locked, &locked), None);
    }

    #[test]
    fn missing_translation_mark_is_shared_by_both_fallback_kinds() {
        // Ruling 2026-12-06 00:19: a fixed version lacking the
        // language and a latest entry with no version in the
        // language both surface through the same predicate.
        let fixed_landed_elsewhere = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let mut fixed_landed_elsewhere = fixed_landed_elsewhere;
        fixed_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&fixed_landed_elsewhere, "en"));
        let latest_landed_elsewhere = entry("e2", "v2", "{\"mode\":\"latest\"}");
        let mut latest_landed_elsewhere = latest_landed_elsewhere;
        latest_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&latest_landed_elsewhere, "en"));
        let landed = entry("e3", "v3", "{\"mode\":\"latest\"}");
        let mut landed = landed;
        landed["language"] = json!("en");
        assert!(!canonical_missing_translation(&landed, "en"));
        assert!(!canonical_missing_translation(&landed, ""));
    }

    #[test]
    fn commit_row_carries_the_entry_id_verbatim() {
        let stored = entry("e-stable", "v1", "{\"mode\":\"latest\"}");
        let row = canonical_commit_row(&stored);
        assert_eq!(canonical_entry_id(&row), "e-stable");
        assert_eq!(s(&row, "entry_json"), s(&stored, "entry_json"));
    }

    #[test]
    fn seam_anchor_resolution_follows_spec_3_4() {
        // Spec SS3.4 (copy side) + SS14 F, through the shared
        // state layer's SeamAnchor exactly as ConfirmPick uses it.
        use crate::page_ref_state::{AnchorResolution, SeamAnchor};
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let anchor = |before: Option<&str>, after: Option<&str>| SeamAnchor {
            list: canonical_list_id_for("ix", "main"),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        assert_eq!(anchor(Some("a"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Exact(1));
        assert!(matches!(anchor(Some("gone"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "before gone: land before the after-anchor");
        assert!(matches!(anchor(Some("a"), Some("gone")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "after gone: land after the before-anchor");
        assert_eq!(anchor(Some("gone"), Some("also-gone")).resolve_for_copy(&ids), AnchorResolution::Invalid);
        assert_eq!(anchor(None, Some("a")).resolve_for_copy(&ids), AnchorResolution::Exact(0), "head seam");
        assert_eq!(anchor(Some("c"), None).resolve_for_copy(&ids), AnchorResolution::Exact(3), "tail seam");
        assert_eq!(anchor(None, None).resolve_for_copy(&[]), AnchorResolution::Exact(0), "empty list seam");
        // Cut side is strict (SS3.4): any anchor loss is invalid.
        assert_eq!(anchor(Some("gone"), Some("b")).resolve_for_cut(&ids), AnchorResolution::Invalid);
    }

    #[test]
    fn paste_position_composes_plan_and_anchor() {
        // Spec SS5 + SS14 B: seam -> its position, card -> right
        // after it, no target -> failure (never append).
        use crate::page_ref_state::{ActivationTarget, CardTarget, SeamAnchor};
        let entries = vec![entry("a", "v1", "{}"), entry("b", "v1", "{}")];
        let list = canonical_list_id_for("ix", "main");
        assert_eq!(canonical_paste_position(&entries, &ActivationTarget::None, &list), None);
        let card = ActivationTarget::Card(CardTarget { list: list.clone(), reference_id: "a".to_string() });
        assert_eq!(canonical_paste_position(&entries, &card, &list), Some(1));
        let seam = ActivationTarget::Seam(SeamAnchor {
            list: list.clone(),
            before: Some("a".to_string()),
            after: Some("b".to_string()),
        });
        assert_eq!(canonical_paste_position(&entries, &seam, &list), Some(1));
        let foreign = ActivationTarget::Card(CardTarget {
            list: canonical_list_id_for("other", "main"),
            reference_id: "a".to_string(),
        });
        assert_eq!(canonical_paste_position(&entries, &foreign, &list), None, "another list's target is no target here");
    }

    #[test]
    fn target_manager_lifecycle_as_used_by_this_face() {
        // Spec SS3.2/SS3.5 + SS14 A, through the manager this
        // face holds: one mutex target; card replaces seam;
        // deleting the targeted entry clears it; leaving the
        // workspace clears it; picker hooks keep it.
        use crate::page_ref_state::{ActivationTarget, SeamAnchor, TargetManager};
        let list = canonical_list_id_for("ix", "main");
        let mut target = TargetManager::new();
        target.activate_seam(SeamAnchor { list: list.clone(), before: None, after: Some("a".to_string()) });
        assert!(matches!(target.current(), ActivationTarget::Seam(_)));
        target.picker_opened();
        target.picker_cancelled();
        assert!(matches!(target.current(), ActivationTarget::Seam(_)), "the pick flow never clears the position");
        target.activate_card(list.clone(), "a");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "card click replaces the seam");
        target.reference_deleted(&list, "other");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "unrelated removal keeps the target");
        target.reference_deleted(&list, "a");
        assert_eq!(target.current(), &ActivationTarget::None, "deleting the targeted entry clears it");
        target.activate_card(list.clone(), "a");
        target.leave_workspace();
        assert_eq!(target.current(), &ActivationTarget::None);
    }

    #[test]
    fn landing_rule_latest_follows_and_older_pins() {
        let versions = versions_fixture();
        let at_latest = canonical_landing_entry(&versions, "v2", "zh").unwrap();
        assert_eq!(s(&at_latest, "policy_json"), "{\"mode\":\"latest\"}");
        let at_older = canonical_landing_entry(&versions, "v1", "zh").unwrap();
        assert_eq!(s(&at_older, "policy_json"), "{\"mode\":\"locked\"}");
        assert!(canonical_landing_entry(&versions, "v3", "zh").is_none(), "drafts are never a landing (fixed-purity)");
    }

    #[test]
    fn landing_language_is_the_resolved_actual_language() {
        // Line L2 / audit G-11 + spec SS6: a new entry lands in
        // the language the pages read RESOLVED to (the global
        // preference walked through the base chain — here
        // English was requested and the read fell back to
        // Chinese), never a storage-order first group the caller
        // might have at hand.
        let fell_back = json!({ "requested_language": "en", "language": "zh", "fallback": true, "pages": [] });
        assert_eq!(canonical_landing_language(Some(&fell_back)), "zh");
        let direct = json!({ "requested_language": "en", "language": "en", "fallback": false, "pages": [] });
        assert_eq!(canonical_landing_language(Some(&direct)), "en");
        assert_eq!(canonical_landing_language(None), "");
    }

    #[test]
    fn version_paste_row_pins_the_cut_version() {
        // Ruling 2026-12-06 01:21: the entry a version paste
        // mints references the module and pins the very
        // version that was cut — locked policy even when the
        // version happens to be the module's latest (the pick
        // flow's landing rule does not apply here).
        let row = canonical_version_paste_row("v-old", "zh");
        assert_eq!(s(&row, "version_id"), "v-old");
        assert_eq!(s(&row, "language"), "zh");
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"locked\"}");
        // No identity claimed: the core stamps a fresh
        // entry_id into the empty payload at commit.
        assert_eq!(canonical_entry_id(&row), "");
    }

    #[test]
    fn entry_slots_follow_the_version_slot_ruling() {
        // Rulings 2026-12-06 02:15/02:19: the slot is keyed
        // by strategy — one latest slot per module, one fixed
        // slot per pinned version ID. A latest entry never
        // shares a slot with a fixed entry, not even one
        // pinning the version the latest entry resolves to.
        let fixed_v1 = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let fixed_v2 = entry("e2", "v2", "{\"mode\":\"locked\"}");
        let latest = entry("e3", "v1", "{\"mode\":\"latest\"}");
        assert_eq!(
            canonical_stored_entry_slot(&fixed_v1),
            ("m1".to_string(), "fixed:v1".to_string())
        );
        assert_eq!(
            canonical_stored_entry_slot(&latest),
            ("m1".to_string(), "latest".to_string())
        );
        assert_ne!(
            canonical_stored_entry_slot(&fixed_v1),
            canonical_stored_entry_slot(&latest),
            "latest and fixed:v1 are different slots even when both name v1"
        );
        assert_ne!(
            canonical_stored_entry_slot(&fixed_v1),
            canonical_stored_entry_slot(&fixed_v2),
            "different pinned versions are different slots"
        );
    }

    #[test]
    fn slot_collision_blocks_only_the_same_slot() {
        // The paste-layer duplicate check (acceptance 4/6 at
        // this layer): a candidate fails only when its exact
        // slot is taken — by a stored entry or by an earlier
        // candidate of the same payload.
        let fixed = |v: &str| ("m1".to_string(), format!("fixed:{v}"));
        let latest = ("m1".to_string(), "latest".to_string());
        // Stored fixed:v1 blocks fixed:v1 only.
        let taken = vec![fixed("v1")];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[fixed("v1")]),
            Some(fixed("v1"))
        );
        assert_eq!(canonical_first_slot_collision(&taken, &[fixed("v2")]), None);
        assert_eq!(canonical_first_slot_collision(&taken, &[latest.clone()]), None);
        // Stored latest blocks a second latest only.
        let taken = vec![latest.clone()];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[latest]),
            Some(("m1".to_string(), "latest".to_string()))
        );
        assert_eq!(canonical_first_slot_collision(&taken, &[fixed("v1")]), None);
        // Multi-version paste (acceptance 6): one of three
        // pasted versions already occupies its slot — the
        // collision is found, and the caller fails the whole
        // paste before committing anything.
        let taken = vec![fixed("v2")];
        assert_eq!(
            canonical_first_slot_collision(&taken, &[fixed("v1"), fixed("v2"), fixed("v3")]),
            Some(fixed("v2"))
        );
        // A payload colliding with itself is also caught.
        assert_eq!(
            canonical_first_slot_collision(&[], &[fixed("v1"), fixed("v1")]),
            Some(fixed("v1"))
        );
    }

    #[test]
    fn version_paste_rows_keep_each_versions_identity() {
        // Acceptance 7 at the row level: a multi-version
        // paste builds one row per version, in selection
        // order, each pinning its own version.
        let stored = vec![entry("e0", "v9", "{\"mode\":\"locked\"}")];
        let rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        let new_rows = vec![
            canonical_version_paste_row("v1", "zh"),
            canonical_version_paste_row("v2", "zh"),
        ];
        let rows = canonical_spliced_rows(&rows, 1, &new_rows);
        assert_eq!(rows.len(), 3);
        assert_eq!(s(&rows[1], "version_id"), "v1");
        assert_eq!(s(&rows[1], "policy_json"), "{\"mode\":\"locked\"}");
        assert_eq!(s(&rows[2], "version_id"), "v2");
        assert_eq!(s(&rows[2], "policy_json"), "{\"mode\":\"locked\"}");
    }

    #[test]
    fn pick_entry_follows_the_explicit_strategy() {
        // Ruling 2026-12-06 03:26: the panel's second stage
        // names the strategy and the built row obeys it
        // exactly — above all, a fixed pick naming the
        // module's current latest formal (v2 here) stays a
        // pin. The landing rule would have made it
        // follow-latest; the pick flow must not, because the
        // latest slot and the fixed:v2 slot are different
        // slots that coexist.
        let versions = versions_fixture();
        let latest = canonical_pick_entry(&versions, None, "zh").unwrap();
        assert_eq!(s(&latest, "version_id"), "v2");
        assert_eq!(s(&latest, "policy_json"), "{\"mode\":\"latest\"}");
        let fixed_newest = canonical_pick_entry(&versions, Some("v2"), "zh").unwrap();
        assert_eq!(s(&fixed_newest, "version_id"), "v2");
        assert_eq!(s(&fixed_newest, "policy_json"), "{\"mode\":\"locked\"}");
        let fixed_older = canonical_pick_entry(&versions, Some("v1"), "zh").unwrap();
        assert_eq!(s(&fixed_older, "version_id"), "v1");
        assert_eq!(s(&fixed_older, "policy_json"), "{\"mode\":\"locked\"}");
        // Drafts are never a fixed option (fixed-purity), and
        // an unknown version builds nothing.
        assert!(canonical_pick_entry(&versions, Some("v3"), "zh").is_none());
        assert!(canonical_pick_entry(&versions, Some("gone"), "zh").is_none());
    }

    #[test]
    fn pick_block_reason_greys_only_the_held_slot() {
        // Ruling 2026-12-06 03:26 acceptance: an occupied
        // slot greys out with its reason while the module's
        // other slots stay offerable. In particular a held
        // latest slot does NOT grey the fixed option naming
        // the very version the latest entry resolves to.
        let slot = |kind: &str| ("m1".to_string(), kind.to_string());
        let taken = vec![slot("latest")];
        assert_eq!(
            canonical_pick_block_reason(&taken, "m1", None),
            Some("该模块已有一条保持最新条目")
        );
        assert_eq!(canonical_pick_block_reason(&taken, "m1", Some("v1")), None);
        let taken = vec![slot("fixed:v1")];
        assert_eq!(
            canonical_pick_block_reason(&taken, "m1", Some("v1")),
            Some("该版本已在本索引中")
        );
        assert_eq!(canonical_pick_block_reason(&taken, "m1", None), None);
        assert_eq!(canonical_pick_block_reason(&taken, "m1", Some("v2")), None);
        // Another module's held slots never grey this module.
        assert_eq!(canonical_pick_block_reason(&taken, "m2", Some("v1")), None);
        // A full house — the state after inserting latest +
        // fixed:v1 + fixed:v2 of one module — greys every
        // option of that module: a second identical round has
        // nothing left to offer, before the core ever has to
        // refuse it (its own refusal is covered in core).
        let taken = vec![slot("latest"), slot("fixed:v1"), slot("fixed:v2")];
        assert!(canonical_pick_block_reason(&taken, "m1", None).is_some());
        assert!(canonical_pick_block_reason(&taken, "m1", Some("v1")).is_some());
        assert!(canonical_pick_block_reason(&taken, "m1", Some("v2")).is_some());
    }

    #[test]
    fn pick_default_is_latest_then_the_newest_free_fixed() {
        // Ruling 2026-12-06 03:26: picking a module starts
        // it at follow-latest by default; only when that slot
        // is taken does the default fall to the newest formal
        // whose fixed slot is still free. Drafts never start
        // a module.
        let versions = versions_fixture();
        assert_eq!(canonical_pick_default(&[], "m1", &versions), Some(None));
        let taken = vec![("m1".to_string(), "latest".to_string())];
        assert_eq!(
            canonical_pick_default(&taken, "m1", &versions),
            Some(Some("v2".to_string())),
            "v2 (1.1.0) is the newest formal and its fixed slot is free"
        );
        let taken = vec![
            ("m1".to_string(), "latest".to_string()),
            ("m1".to_string(), "fixed:v2".to_string()),
        ];
        assert_eq!(
            canonical_pick_default(&taken, "m1", &versions),
            Some(Some("v1".to_string()))
        );
        let taken = vec![
            ("m1".to_string(), "latest".to_string()),
            ("m1".to_string(), "fixed:v2".to_string()),
            ("m1".to_string(), "fixed:v1".to_string()),
        ];
        assert_eq!(canonical_pick_default(&taken, "m1", &versions), None);
        let drafts = vec![json!({ "id": "v3", "kind": "draft", "number": null })];
        assert_eq!(canonical_pick_default(&[], "m1", &drafts), None);
    }

    #[test]
    fn pick_slots_are_the_commit_slots() {
        // The panel's greying and the core's authoritative
        // check share one slot space: the slot of the row a
        // pick builds is exactly the slot the panel tested,
        // so an offered pick can only be refused by the core
        // when the index changed underneath the panel.
        let versions = versions_fixture();
        for version_id in [None, Some("v1"), Some("v2")] {
            let row = canonical_pick_entry(&versions, version_id, "zh").unwrap();
            assert_eq!(
                canonical_entry_slot("m1", &s(&row, "version_id"), &s(&row, "policy_json")),
                canonical_pick_slot("m1", version_id),
            );
        }
    }

    #[test]
    fn copied_entry_row_drops_the_entry_id_but_keeps_the_rest() {
        // Line L4 + line O: a copy must be born with a fresh
        // ID, so the payload's entry_id is stripped — by
        // parse-and-patch, so every other payload field
        // survives verbatim.
        let stored = entry("e-stable", "v1", "{\"mode\":\"locked\"}");
        let clip = canonical_clip_entry(&stored);
        assert_eq!(clip.entry_id, "e-stable");
        let row = canonical_copied_entry_row(&clip);
        assert_eq!(canonical_entry_id(&row), "", "the copy claims no ID");
        let payload = canonical_entry_payload(&row);
        assert_eq!(
            payload.get("module_id").and_then(Value::as_str),
            Some("m1"),
            "the patch keeps the payload's other fields"
        );
        assert_eq!(
            payload.get("version_id").and_then(Value::as_str),
            Some("v1")
        );
        assert_eq!(s(&row, "policy_json"), s(&stored, "policy_json"));
    }

    #[test]
    fn moved_entry_row_keeps_the_payload_verbatim() {
        // A move carries the stored row untouched: same-index
        // moves keep the entry_id by the core's parent-head
        // rule, and the patch discipline (line O) is what
        // makes that possible — the payload is never rebuilt.
        let stored = entry("e-stable", "v1", "{\"mode\":\"latest\"}");
        let clip = canonical_clip_entry(&stored);
        let row = canonical_moved_entry_row(&clip);
        assert_eq!(s(&row, "entry_json"), s(&stored, "entry_json"));
        assert_eq!(canonical_entry_id(&row), "e-stable");
    }

    #[test]
    fn spliced_rows_insert_in_order_at_the_position() {
        // SS5.1/SS7.1: multi-row pastes land contiguously, in
        // the incoming (selection) order, at the resolved
        // position — never re-sorted, never appended by
        // default.
        let rows = vec![entry("a", "v1", "{}"), entry("b", "v1", "{}")];
        let new = vec![entry("x", "v2", "{}"), entry("y", "v2", "{}")];
        let out = canonical_spliced_rows(&rows, 1, &new);
        let ids: Vec<String> = out.iter().map(canonical_entry_id).collect();
        assert_eq!(ids, ["a", "x", "y", "b"]);
        let out = canonical_spliced_rows(&rows, 99, &new);
        let ids: Vec<String> = out.iter().map(canonical_entry_id).collect();
        assert_eq!(ids, ["a", "b", "x", "y"], "the position clamps to the tail");
    }

    #[test]
    fn pairing_follows_entry_id_not_position() {
        let stored = vec![entry("a", "v1", "{}"), entry("b", "v2", "{}")];
        let resolved = vec![entry("b", "v2", "{}"), entry("a", "v1", "{}")];
        let pairs = canonical_pair_entries(&stored, &resolved);
        assert_eq!(canonical_entry_id(&pairs[0].1), "a");
        assert_eq!(canonical_entry_id(&pairs[1].1), "b");
    }

    // ------------------------------------------------------------------
    // Folder sections of the index list (line DF3, gap G1/G8)
    // ------------------------------------------------------------------

    fn section_folders() -> Vec<Value> {
        vec![
            json!({ "id": "fa", "scope": "index", "parent_id": "", "name": "甲", "note": "甲备注", "sort": 2 }),
            json!({ "id": "fb", "scope": "index", "parent_id": "fa", "name": "乙", "note": "", "sort": 1 }),
            json!({ "id": "fc", "scope": "index", "parent_id": "", "name": "丙", "note": "", "sort": 1 }),
            json!({ "id": "fz", "scope": "content", "parent_id": "", "name": "他域", "note": "", "sort": 0 }),
        ]
    }

    fn section_indexes() -> Vec<Value> {
        vec![
            json!({ "id": "i-b", "name": "乙夹索引", "folder_id": "fb" }),
            json!({ "id": "i-root", "name": "无夹索引", "folder_id": "" }),
            json!({ "id": "i-a", "name": "甲夹索引", "folder_id": "fa" }),
            json!({ "id": "i-gone", "name": "悬空索引", "folder_id": "f-gone" }),
        ]
    }

    fn section_keys(sections: &[CanonicalIndexSection]) -> Vec<String> {
        sections.iter().map(|sec| sec.key.clone()).collect()
    }

    #[test]
    fn sections_group_by_folder_with_chain_labels_notes_and_tree_order() {
        // Field caliber of the shared group header (user
        // ruling 2026-12-05): the label is the ancestor
        // chain joined with "/", the note rides beside it
        // (a real folder's empty note still opens the
        // slot), the pseudo sections carry no note slot,
        // and the sections follow the folder tree — 丙
        // (sort 1) before 甲 (sort 2), 甲's child directly
        // after it — the folder-less bucket first (the
        // sidebar's 未分类 seat, user ruling 2026-12-12),
        // the dangling bucket after every known folder.
        let sections = canonical_index_sections(
            &section_indexes(),
            &section_folders(),
            &[],
            None,
        );
        assert_eq!(
            section_keys(&sections),
            ["__root__", "fc", "fa", "fb", "f-gone"]
        );
        let by_key = |key: &str| sections.iter().find(|sec| sec.key == key).unwrap();
        assert_eq!(by_key("fa").label, "甲");
        assert_eq!(by_key("fa").note.as_deref(), Some("甲备注"));
        assert_eq!(by_key("fa").depth, 0);
        assert_eq!(by_key("fb").label, "甲/乙");
        assert_eq!(by_key("fb").note.as_deref(), Some(""));
        assert_eq!(by_key("fb").depth, 1);
        assert_eq!(by_key("f-gone").label, "未分类");
        assert_eq!(by_key("f-gone").note, None);
        assert_eq!(by_key("__root__").label, "根目录");
        assert_eq!(by_key("__root__").note, None);
        // 丙 holds no index: it still heads a header-only
        // section (empty folders show their group header).
        assert!(by_key("fc").rows.is_empty());
        assert_eq!(by_key("fc").note.as_deref(), Some(""));
        // The other scope's folder never sections here.
        assert!(!section_keys(&sections).contains(&"fz".to_string()));
        // Rows land in their folders' sections.
        assert_eq!(s(&by_key("fb").rows[0], "id"), "i-b");
        assert_eq!(s(&by_key("fa").rows[0], "id"), "i-a");
        assert_eq!(s(&by_key("__root__").rows[0], "id"), "i-root");
        assert_eq!(s(&by_key("f-gone").rows[0], "id"), "i-gone");
    }

    #[test]
    fn sections_main_index_first_then_list_order_within_a_folder() {
        // The legacy partition's within-section key carried
        // over: the folder's main index first, the rest in
        // list order (canonical rows carry no seat).
        let mut folders = section_folders();
        folders[0]["main_index_id"] = json!("i-a2");
        let indexes = vec![
            json!({ "id": "i-a1", "name": "一", "folder_id": "fa" }),
            json!({ "id": "i-a2", "name": "二", "folder_id": "fa" }),
            json!({ "id": "i-a3", "name": "三", "folder_id": "fa" }),
        ];
        let sections = canonical_index_sections(&indexes, &folders, &[], None);
        let fa = sections.iter().find(|sec| sec.key == "fa").unwrap();
        let ids: Vec<String> = fa.rows.iter().map(|row| s(row, "id")).collect();
        assert_eq!(ids, ["i-a2", "i-a1", "i-a3"]);
    }

    #[test]
    fn subtree_set_covers_descendants_the_sentinel_and_a_missing_anchor() {
        let folders = section_folders();
        let set = canonical_folder_subtree(&folders, "fa");
        assert!(set.contains("fa") && set.contains("fb"));
        assert!(!set.contains("fc"), "a sibling subtree stays out");
        assert!(!set.contains(""), "the root bucket is not a descendant");
        // The 未分类 sentinel names the folder-less bucket
        // only — top-level folders are not its children.
        let set = canonical_folder_subtree(&folders, "");
        assert_eq!(set.len(), 1);
        assert!(set.contains(""));
        // An anchor whose folder left the table degrades to
        // the singleton set (its own strict behavior).
        let set = canonical_folder_subtree(&folders, "f-gone");
        assert_eq!(set.len(), 1);
        assert!(set.contains("f-gone"));
    }

    #[test]
    fn sections_under_a_filter_show_only_the_anchors_subtree() {
        // The double-click filter state on this face: the
        // anchor's subtree sections, each folder sectioned
        // separately; folders outside the subtree — and
        // their header-only sections — stay out entirely.
        let folders = section_folders();
        let set = canonical_folder_subtree(&folders, "fa");
        let sections =
            canonical_index_sections(&section_indexes(), &folders, &[], Some(&set));
        assert_eq!(section_keys(&sections), ["fa", "fb"]);
        // The sentinel filter passes folder-less indexes
        // alone.
        let set = canonical_folder_subtree(&folders, "");
        let sections =
            canonical_index_sections(&section_indexes(), &folders, &[], Some(&set));
        assert_eq!(section_keys(&sections), ["__root__"]);
        assert_eq!(sections[0].rows.len(), 1);
    }

    #[test]
    fn create_index_body_carries_name_and_folder_only() {
        // Line G3 (ruling 2026-12-06 11:00): the create
        // body is name + the folder landing — never a group
        // (the local library files its own creates) and
        // never a scope (an index is born local; the scope
        // is chosen when a showroom deck is published).
        let filed = canonical_create_index_body("季度索引", "folder-1");
        assert_eq!(filed["name"], "季度索引");
        assert_eq!(filed["folder_id"], "folder-1");
        assert!(filed.get("group_id").is_none());
        assert!(filed.get("scope").is_none());
        let root = canonical_create_index_body("季度索引", "");
        assert_eq!(root["name"], "季度索引");
        assert!(root.get("folder_id").is_none());
        assert!(root.get("group_id").is_none());
        assert!(root.get("scope").is_none());
    }

    #[test]
    fn create_entries_latest_and_fixed_picks_coexist() {
        // The version-slot ruling (2026-12-06 02:19) at the
        // create door: one module may contribute its latest
        // slot AND fixed slots to the same new index — even
        // the fixed slot naming the very version the latest
        // entry currently anchors on.
        let versions = versions_fixture();
        let prepared = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v2".to_string()) }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions, "zh".to_string()),
        ];
        let rows = canonical_create_entries(&prepared).expect("the three slots are distinct");
        assert_eq!(rows.len(), 3);
        // The latest pick anchors on the newest formal with
        // a follow-latest policy (canonical_pick_entry's
        // explicit-strategy rule).
        assert_eq!(s(&rows[0], "version_id"), "v2");
        assert_eq!(s(&rows[0], "policy_json"), "{\"mode\":\"latest\"}");
        // A fixed pick on that same version still pins it.
        assert_eq!(s(&rows[1], "version_id"), "v2");
        assert_eq!(s(&rows[1], "policy_json"), "{\"mode\":\"locked\"}");
        assert_eq!(s(&rows[2], "version_id"), "v1");
        assert_eq!(s(&rows[2], "policy_json"), "{\"mode\":\"locked\"}");
    }

    #[test]
    fn create_entries_slot_collision_fails_the_whole_order() {
        // Line G3's whole-order rule (rulings 2026-12-06
        // 02:15/02:19): a duplicate slot inside the
        // selection fails the creation outright — no
        // partial row set is ever produced.
        let versions = versions_fixture();
        let dup_latest = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
        ];
        assert!(canonical_create_entries(&dup_latest).is_err());
        let dup_fixed = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v1".to_string()) }, versions, "zh".to_string()),
        ];
        assert!(canonical_create_entries(&dup_fixed).is_err());
    }

    #[test]
    fn create_entries_unbuildable_pick_fails_the_whole_order() {
        // A fixed pick naming a draft (fixed-purity, ruling
        // 2026-12-06 00:12), or a pick whose anchor resolved
        // to no language at all, fails the whole creation —
        // the index is not created half-filled.
        let versions = versions_fixture();
        let draft_pin = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions.clone(), "zh".to_string()),
            (CanonicalPick { module_id: "m1".to_string(), version_id: Some("v3".to_string()) }, versions.clone(), "zh".to_string()),
        ];
        assert!(canonical_create_entries(&draft_pin).is_err());
        let no_language = vec![
            (CanonicalPick { module_id: "m1".to_string(), version_id: None }, versions, "".to_string()),
        ];
        assert!(canonical_create_entries(&no_language).is_err());
        // And the empty selection is the name-only create:
        // it builds no rows and is not an error.
        assert_eq!(canonical_create_entries(&[]).map(|r| r.len()), Ok(0));
    }

    #[test]
    fn canonical_folder_seats_start_unset() {
        // Line DF3 state: the face's folder seat, filter
        // anchor and scroll intent all start unset, and no
        // index folder is known before the first list read.
        let st = IndexState::default();
        assert!(st.canonical_folder.is_none());
        assert!(st.canonical_filter.is_none());
        assert!(st.canonical_scroll.is_none());
        assert!(st.canonical_index_folders.is_empty());
    }

    fn import_insert_ticket() -> CanonicalImportInsert {
        CanonicalImportInsert {
            index_id: "idx-1".to_string(),
            anchor: crate::page_ref_state::SeamAnchor {
                list: canonical_list_id_for("idx-1", "main"),
                before: Some("e1".to_string()),
                after: Some("e2".to_string()),
            },
        }
    }

    #[test]
    fn import_insert_plan_inserts_landed_modules_in_order_as_latest_picks() {
        // Line ZA: the composition's order is import first,
        // insertion second — the drain's plan turns the
        // landed modules into follow-latest picks in the
        // import's own landed order (the panel's default
        // strategy), to be spent by the standing insertion
        // at the ticket's seam.
        let ticket = import_insert_ticket();
        let landed = vec!["m2".to_string(), "m1".to_string()];
        match canonical_import_insert_plan(&ticket, Some("idx-1"), &landed, false) {
            CanonicalImportInsertPlan::InsertHere(picks) => {
                assert_eq!(
                    picks,
                    vec![
                        CanonicalPick {
                            module_id: "m2".to_string(),
                            version_id: None
                        },
                        CanonicalPick {
                            module_id: "m1".to_string(),
                            version_id: None
                        },
                    ]
                );
            }
            _ => panic!("expected InsertHere"),
        }
    }

    #[test]
    fn import_insert_plan_refuses_when_the_user_moved_on() {
        // Line ZA: the ticket's index is no longer the open
        // one (or the insert panel is in use) — the modules
        // stand in the library and nothing is inserted.
        let ticket = import_insert_ticket();
        let landed = vec!["m1".to_string()];
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-2"), &landed, false),
            CanonicalImportInsertPlan::NotInserted
        ));
        assert!(matches!(
            canonical_import_insert_plan(&ticket, None, &landed, false),
            CanonicalImportInsertPlan::NotInserted
        ));
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-1"), &landed, true),
            CanonicalImportInsertPlan::NotInserted
        ));
        // And an import that landed nothing inserts
        // nothing, whatever the face shows.
        assert!(matches!(
            canonical_import_insert_plan(&ticket, Some("idx-1"), &[], false),
            CanonicalImportInsertPlan::Nothing
        ));
    }

    #[test]
    fn import_insert_receipts_report_both_halves() {
        // Line ZA: the two failure receipts — the import
        // half never rolls back, so the receipt keeps the
        // import's own wording, names why the insertion did
        // not land, and says where the new modules stand.
        let import_msg = "导入完成：已新建模块「新模块」，包含 3 页";
        let left = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::NotInserted("你已离开原索引".to_string()),
        );
        assert!(left.starts_with(import_msg));
        assert!(left.contains("未插入（你已离开原索引）"));
        assert!(left.contains("新模块已在 #30 中"));
        let failed = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::NotInserted(
                "没有可插入的内容（所选版本槽已存在或暂无正式版）".to_string(),
            ),
        );
        assert!(failed.contains("所选版本槽已存在"));
        assert!(failed.contains("可从页面库插入"));
        // The success receipts: silent landing appends the
        // insertion's own line; a skipped-picks note rides
        // verbatim behind the import's wording.
        let plain = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::Inserted(None),
        );
        assert_eq!(plain, format!("{import_msg}；已插入到当前索引"));
        let noted = canonical_import_insert_receipt(
            import_msg,
            &CanonicalImportInsertOutcome::Inserted(Some("已插入 1 条，跳过 1 条".to_string())),
        );
        assert_eq!(noted, format!("{import_msg}；已插入 1 条，跳过 1 条"));
    }

    #[test]
    fn import_insert_ticket_starts_unset_and_retires_with_pick_sessions() {
        // Line ZA: no ticket stands before a seam import
        // starts one, and a language rebuild — which
        // clears insertion seams wholesale — retires a
        // standing ticket with the pick sessions, so its
        // import's terminal beat finds nothing to insert.
        let mut st = IndexState::default();
        assert!(st.canonical_import_insert.is_none());
        st.canonical_import_insert = Some(import_insert_ticket());
        st.clear_canonical_pick_session();
        assert!(st.canonical_import_insert.is_none());
        // A branch switch retires it on the same ground.
        st.canonical_import_insert = Some(import_insert_ticket());
        st.canonical_enter_branch("dev".to_string());
        assert!(st.canonical_import_insert.is_none());
    }

    #[test]
    fn detail_tabs_dispatch_to_distinct_faces() {
        // User report 2026-12-11: the header tabs looked
        // like one page. Each tab's state must dispatch
        // to its own face, and only the all-closed state
        // is the working wall.
        use CanonicalDetailFace::*;
        let f = |pins, cmp, hist, subs, exp, lin, merge| {
            canonical_detail_face(pins, cmp, hist, subs, exp, lin, merge)
        };
        assert_eq!(f(false, false, false, false, false, false, false), Work);
        assert_eq!(f(false, false, false, true, false, false, false), Submissions);
        assert_eq!(f(false, false, true, false, false, false, false), History);
        assert_eq!(f(false, true, true, false, false, false, false), Compare);
        assert_eq!(f(true, false, false, false, false, false, false), Pins);
        assert_eq!(f(false, false, false, false, true, false, false), Exports);
        assert_eq!(f(false, false, false, false, false, true, false), Lineage);
        assert_eq!(f(false, false, false, false, false, false, true), Merge);
    }
}
