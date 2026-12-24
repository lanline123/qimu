//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ---------------------------------------------------------------------------
// Pure helpers on canonical entry values
// ---------------------------------------------------------------------------

/// An entry's JSON payload object (entry identity lives here).
pub(in crate::index) fn canonical_entry_payload(entry: &Value) -> Value {
    entry
        .get("entry_json")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| json!({}))
}

/// The stable entry ID (line O). Every commit hands back exactly
/// the ID it read; the core keeps it or mints a fresh one.
pub(in crate::index) fn canonical_entry_id(entry: &Value) -> String {
    canonical_entry_payload(entry)
        .get("entry_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The module an entry belongs to, from its payload.
pub(in crate::index) fn canonical_entry_module_id(entry: &Value) -> String {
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
pub(in crate::index) fn canonical_entry_slot(
    module_id: &str,
    version_id: &str,
    policy_json: &str,
) -> (String, String) {
    if entry_policy_is_latest(policy_json) {
        (module_id.to_string(), "latest".to_string())
    } else {
        (module_id.to_string(), format!("fixed:{version_id}"))
    }
}

/// The slot of a stored entry (or a commit row of one).
pub(in crate::index) fn canonical_stored_entry_slot(entry: &Value) -> (String, String) {
    if let Some(page) = qimu_core::module_model::entry_single_page(&s(entry, "entry_json")) {
        return (canonical_entry_module_id(entry), format!("page:{}", page.reference_id));
    }
    canonical_entry_slot(
        &canonical_entry_module_id(entry),
        &s(entry, "version_id"),
        &s(entry, "policy_json"),
    )
}

/// The slot a clipboard entry would occupy if pasted: the
/// clip is rebuilt as the stored row it came from and keyed
/// by `canonical_stored_entry_slot`, the same construction
/// the stored side uses — a single-page clip therefore keys
/// its `page:<reference_id>` slot, not the fixed slot of its
/// source version. Keying candidates by
/// `canonical_entry_slot` instead made two different single
/// pages of one version collide with each other, and let a
/// single page pasted back onto itself slip the pre-check
/// (its stored twin keys `page:…`, the candidate keyed
/// `fixed:…`). The payload's module ID is backfilled from
/// the clip for the slot read only, in case an older payload
/// never carried one; the committed row is untouched.
pub(in crate::index) fn canonical_clip_entry_slot(
    clip: &crate::page_ref_state::ClipEntry,
) -> (String, String) {
    let mut row = canonical_moved_entry_row(clip);
    let mut payload = canonical_entry_payload(&row);
    if payload
        .get("module_id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.is_empty())
    {
        if let Some(object) = payload.as_object_mut() {
            object.insert("module_id".to_string(), json!(clip.module_id));
            row["entry_json"] = json!(payload.to_string());
        }
    }
    canonical_stored_entry_slot(&row)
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
pub(in crate::index) fn canonical_reselect_seed_picks(entries: &[Value]) -> Vec<CanonicalPick> {
    entries
        .iter()
        .map(|entry| CanonicalPick {
            module_id: canonical_entry_module_id(entry),
            version_id: if entry_policy_is_latest(&s(entry, "policy_json")) {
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
pub(in crate::index) fn canonical_first_slot_collision(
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
pub(in crate::index) fn canonical_pick_slot(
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
pub(in crate::index) fn canonical_pick_block_reason(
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
pub(in crate::index) enum CanonicalImportInsertPlan {
    Nothing,
    InsertHere(Vec<CanonicalPick>),
    NotInserted,
}

pub(in crate::index) fn canonical_import_insert_plan(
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
pub(in crate::index) enum CanonicalImportInsertOutcome {
    Inserted(Option<String>),
    NotInserted(String),
}

/// The seam import-insert receipt (line ZA), composed
/// over the import's own completion wording so the two
/// halves of the composition read as one report. The
/// not-inserted form always names where the new modules
/// stand — the import half is never rolled back by the
/// insertion half's outcome.
pub(in crate::index) fn canonical_import_insert_receipt(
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
pub(in crate::index) fn canonical_patch_payload_version(entry_json: &str, version_id: &str) -> String {
    let mut payload: Value = serde_json::from_str(entry_json).unwrap_or_else(|_| json!({}));
    payload["version_id"] = json!(version_id);
    payload.to_string()
}

/// The PUT body for an index-level management write (line
/// DF4, gap G4): always the full (name, folder_id, note)
/// triple. Both route faces treat an absent field as empty,
/// so a confirm that sent only the field it edited would
/// blank the other two.
pub(in crate::index) fn canonical_index_update_body(name: &str, folder_id: &str, note: &str) -> Value {
    json!({ "name": name, "folder_id": folder_id, "note": note })
}

/// The POST body for a branch create (line YT): the new
/// branch's name and the branch it forks from. The core
/// copies the source branch's current head, so the new
/// branch starts life showing exactly what the user was
/// looking at when they created it.
pub(in crate::index) fn canonical_branch_create_body(name: &str, from_branch: &str) -> Value {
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
pub(in crate::index) fn canonical_submission_body(
    submission: &CanonicalSubmission,
    manifest: &Value,
    files: &Value,
) -> Value {
    let mut body = json!({
        "title": submission.title.trim(),
        "scope": submission.scope,
        // The publish strategy tier (line B2) rides
        // explicitly, default included: the landing records
        // exactly the tier the dialog showed.
        "publish_strategy": submission.publish_strategy,
        "manifest": manifest,
        "files": files,
    });
    // Provenance (line YH): only the index/presentation
    // targets name a source index — the server's
    // resubmission-lineage key. A module or version target
    // has no source index; the field stays absent, which
    // the server's SubmissionReq reads as no lineage.
    if let CanonicalSubmissionTarget::Index { index_id, .. } = &submission.target {
        // A detached release anchor is not an index id and
        // must not ride as the lineage key.
        if !index_id.starts_with("release_") {
            body["source_index_id"] = json!(index_id);
        }
    }
    // No landing choice rides the body (user model
    // 2026-12-20): a module/version submission is always
    // a new version of that module for review.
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
    // Resubmission link (line T7): only a picked
    // rejected/expired row rides; a fresh submission
    // sends nothing, exactly as the CLI's absent flag.
    let supersedes = submission.supersedes.trim();
    if !supersedes.is_empty() {
        body["supersedes"] = json!(supersedes);
    }
    body
}

/// Whether a submission dialog may confirm (line T7):
/// the title is the one required word — the server's
/// SubmissionReq takes it as a plain String and the
/// review queues name the package by it, so a blank
/// title refuses here, before packaging, with the dialog
/// left standing.
pub(in crate::index) fn canonical_submission_title_ok(title: &str) -> bool {
    !title.trim().is_empty()
}

/// The rows the supersedes selector may offer (line T7):
/// my own rejected or expired submissions — the only
/// rows the server's create door accepts as a
/// resubmission target — narrowed to the same source
/// index when the target names one, so the picker never
/// offers a link the server would refuse. Labels carry
/// the state so a rejected and an expired row of the
/// same title stay tellable apart.
pub(in crate::index) fn canonical_supersedes_options(
    items: &[Value],
    source_index_id: Option<&str>,
) -> Vec<(String, String)> {
    items
        .iter()
        .filter_map(|item| {
            let state = s(item, "state");
            if state != "rejected" && state != "expired" {
                return None;
            }
            if let Some(src) = source_index_id {
                if s(item, "source_index_id") != src {
                    return None;
                }
            }
            let id = s(item, "id");
            if id.is_empty() {
                return None;
            }
            let state_label = if state == "rejected" { "已驳回" } else { "已过期" };
            Some((id, format!("{}（{state_label}）", s(item, "title"))))
        })
        .collect()
}

/// The create picker's rows (line T7): every local index,
/// then every local presentation whose anchored index
/// this library holds — the same hold rule the toolbar
/// seat applies on the showroom wall, because the
/// package builds from the local library and an
/// organization deck this machine does not hold has
/// nothing to package. A presentation row freezes at
/// its anchored commit; an index row leaves the freeze
/// to core's standing choice. Rows without an id name
/// nothing submittable and never stand.
pub(in crate::index) fn canonical_submission_pick_rows(
    indexes: &[Value],
    local_showroom: &[Value],
    holds: &dyn Fn(&str) -> bool,
) -> Vec<CanonicalSubmissionPickRow> {
    let mut rows: Vec<CanonicalSubmissionPickRow> = indexes
        .iter()
        .filter_map(|ix| {
            let index_id = s(ix, "id");
            if index_id.is_empty() {
                return None;
            }
            Some(CanonicalSubmissionPickRow {
                label: s(ix, "name"),
                presentation: false,
                index_id,
                commit_id: None,
            })
        })
        .collect();
    for item in local_showroom {
        let index_id = s(item, "canon_index_id");
        if index_id.is_empty() || !holds(&index_id) {
            continue;
        }
        let title = s(item, "title");
        let label = if title.is_empty() { s(item, "name") } else { title };
        let commit_id = s(item, "canon_commit_id");
        rows.push(CanonicalSubmissionPickRow {
            label,
            presentation: true,
            index_id,
            commit_id: if commit_id.is_empty() { None } else { Some(commit_id) },
        });
    }
    rows
}

/// The wire shape of a submission package's file set:
/// content hash → base64 of the page package bytes — the
/// map `create_submission`'s exact-coverage check reads
/// (every manifest-named hash present, nothing undeclared
/// riding along).
pub(in crate::index) fn canonical_submission_files(files: &[(String, Vec<u8>)]) -> Value {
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
pub(in crate::index) fn canonical_create_index_body(name: &str, folder_id: &str) -> Value {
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
pub(in crate::index) fn canonical_create_entries(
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
pub(in crate::index) fn canonical_commit_row(entry: &Value) -> Value {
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
pub(in crate::index) fn canonical_history_entry(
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
pub(in crate::index) fn canonical_clip_entry(entry: &Value) -> crate::page_ref_state::ClipEntry {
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
pub(in crate::index) fn canonical_copied_entry_row(clip: &crate::page_ref_state::ClipEntry) -> Value {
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
pub(in crate::index) fn canonical_moved_entry_row(clip: &crate::page_ref_state::ClipEntry) -> Value {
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
pub(in crate::index) fn canonical_version_paste_row(version_id: &str, language: &str) -> Value {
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
pub(in crate::index) fn canonical_landing_language(pages: Option<&Value>) -> String {
    pages.map(|p| s(p, "language")).unwrap_or_default()
}

/// Splice `new_rows` into `rows` at `at` (clamped to the
/// list), preserving the incoming order (SS5.1/SS7.1).
pub(in crate::index) fn canonical_spliced_rows(rows: &[Value], at: usize, new_rows: &[Value]) -> Vec<Value> {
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
pub(in crate::index) fn canonical_toggled_entry(stored: &Value, resolved: &Value) -> Value {
    let mut row = canonical_commit_row(stored);
    if entry_policy_is_latest(&s(stored, "policy_json")) {
        let pinned = s(resolved, "version_id");
        row["version_id"] = json!(pinned);
        row["policy_json"] = json!("{\"mode\":\"locked\"}");
        row["entry_json"] = json!(canonical_patch_payload_version(&s(stored, "entry_json"), &pinned));
    } else {
        row["policy_json"] = json!("{\"mode\":\"latest\"}");
        // The custom page order names the OLD version's
        // language group. Releasing to follow-latest can
        // land on a version with a different page count:
        // carrying the order over either fails core
        // validation (length mismatch, whole commit
        // refused — user report 2026-12-24: clicking
        // 保持最新 changed nothing) or silently reorders
        // the new version's tiles. Drop it, mirroring
        // ChangeVersion.
        let mut payload: Value =
            serde_json::from_str(&s(stored, "entry_json")).unwrap_or_else(|_| json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("page_order");
        }
        row["entry_json"] = json!(payload.to_string());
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
pub(in crate::index) fn canonical_toggle_block_reason(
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
pub(in crate::index) fn canonical_latest_formal(versions: &[Value]) -> Option<String> {
    versions
        .iter()
        .filter(|v| s(v, "kind") == "formal")
        .max_by_key(|v| qimu_core::semver::SemVer::parse_lenient(&s(v, "number")))
        .map(|v| s(v, "id"))
}

/// The landing rule for an entry that newly joins an index or
/// changes module/version (rulings 2026-12-04 23:28/23:30):
/// landing on the module's latest formal version builds a
/// follow-latest entry; landing anywhere older pins that
/// version. Drafts are never a landing (fixed-purity, ruling
/// 2026-12-06 00:12), so a draft choice yields None.
pub(in crate::index) fn canonical_landing_entry(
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
pub(in crate::index) fn canonical_pick_entry(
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
pub(in crate::index) fn canonical_pick_default(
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
        .max_by_key(|v| qimu_core::semver::SemVer::parse_lenient(&s(v, "number")))
        .map(|v| Some(s(v, "id")))
}

/// One shared missing-translation predicate (ruling 2026-12-06
/// 00:19): the resolved read landed in a language other than
/// the presentation language — whether the pinned version lacks
/// the language or no version carries it at all, the card wears
/// the same single mark.
pub(in crate::index) fn canonical_missing_translation(resolved: &Value, presentation_language: &str) -> bool {
    crate::cards::language_falls_back(&s(resolved, "language"), presentation_language)
}

/// Pair stored entries with their resolved counterparts by
/// entry_id (position is only a fallback for rows that carry no
/// ID). The working face renders the resolved row and commits
/// from the stored row; the pair is the unit of the card.
pub(in crate::index) fn canonical_pair_entries(stored: &[Value], resolved: &[Value]) -> Vec<(Value, Value)> {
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

/// Pin-board publish strategy label (audit B3, ruling
/// 2026-12-20: frozen tier open, default 始终最新). Only a
/// known spelling earns its label; a missing/unknown field
/// (old server, legacy row) must say so instead of
/// masquerading as the default tier.
pub(in crate::index) fn canonical_strategy_label(strategy: &str) -> &'static str {
    match strategy {
        "latest" => "始终最新",
        "reviewed" => "跟随审核版",
        "frozen" => "完全冻结",
        _ => "策略未知（旧数据）",
    }
}

/// Branch-name validity (audit B8): names ride as one raw
/// URL path segment everywhere, so anything that would
/// change meaning in a path/query (`%`, space, `&`, `+`,
/// `=`, `?`, `#`, `/`, `\`, control) or read as a dot
/// segment is refused at creation instead of creating a
/// branch that cannot be read back.
pub(in crate::index) fn canonical_branch_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name != "."
        && name != ".."
        && !name.contains("..")
        && name.chars().all(|c| {
            !c.is_control()
                && !c.is_whitespace()
                && !matches!(c, '/' | '\\' | '?' | '#' | '%' | '&' | '+' | '=')
        })
}

/// Cache freshness (audits B5/B12): successes may stand
/// for the full TTL; failures only briefly, so a transient
/// disconnect does not pin an error face for the whole
/// window while still not re-knocking every frame.
pub(in crate::index) fn canonical_cache_fresh(ok: bool, elapsed_secs: u64, ttl_secs: u64) -> bool {
    if ok { elapsed_secs < ttl_secs } else { elapsed_secs < 3 }
}

/// Response-shape checks (audit B9): an `Ok` transport
/// result is not success until the body carries the field
/// the seat is about to claim.
pub(in crate::index) fn canonical_response_ok_flag(v: &Value) -> bool {
    v.get("ok").and_then(Value::as_bool) == Some(true)
}

pub(in crate::index) fn canonical_publish_response_ok(
    v: &Value,
    commit_id: &str,
    strategy: Option<&str>,
) -> bool {
    let pin_set = &v["pin_set"];
    pin_set.is_object()
        && s(pin_set, "commit_id") == commit_id
        && strategy.map_or(true, |want| s(v, "publish_strategy") == want)
}
