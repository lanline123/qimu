//! Local-first dispatch for the canonical module/version/page/index model.
use super::deck::query_param;
use super::payload::b64_field;
use super::*;
use qimu_core::import::{ImportBlockSpec, ModuleImportOpened};
use qimu_core::module_model::{
    IndexMergeChoice, IndexMergeResolution, ModuleIndexEntry, ModuleMergeRequest, VersionKind,
    VersionMergeRequest,
};
use qimu_core::semver::Increment;

pub(super) fn dispatch(
    local: &LocalStore,
    method: &str,
    seg: &[&str],
    query: &str,
    body: &Value,
) -> Option<Result<Value, String>> {
    let result = (|| -> Result<Value, String> {
        match (method, seg) {
            ("GET", ["v1", "module-search"]) => {
                // The canonical search (line VL, VG item 23):
                // the search window's one call. Hits are
                // computed over the local canonical library
                // only — modules, indexes and page entities
                // as first-class hits (core
                // `search_module_model`). The legacy
                // /v1/search arm in the sibling dispatcher
                // was retired with the old search chain
                // (line WZ) and is NOT consulted
                // here. `language` is the caller's
                // presentation language: it resolves each
                // module hit's cover the way the #30 wall
                // resolves it and never filters hits.
                let query_text = query_param(query, "q").unwrap_or_default();
                let language = query_param(query, "language").unwrap_or_default();
                let store = local.store.lock().unwrap();
                let hits = store.search_module_model(&query_text, &language)?;
                Ok(json!({ "hits": hits }))
            }
            ("GET", ["v1", "modules"]) => {
                let store = local.store.lock().unwrap();
                let modules = store.list_module_records()?;
                // The #30 module wall reads this list with a display
                // language (`?language=`): each module then carries
                // its version counts and its follow-latest card
                // presentation, resolved per language (line A2
                // semantics — the greatest number inside the
                // requested language, the persisted base-language
                // order walked only when no formal version carries
                // it). Without the parameter the payload stays
                // exactly the bare module records.
                let requested = query_value(query, "language").unwrap_or_default();
                if requested.trim().is_empty() {
                    return Ok(json!({ "modules": modules }));
                }
                let mut enriched = Vec::with_capacity(modules.len());
                for module in &modules {
                    let mut value =
                        serde_json::to_value(module).map_err(|e| format!("模块序列化失败：{e}"))?;
                    let versions = store.list_module_versions(&module.id)?;
                    let formal_count = versions
                        .iter()
                        .filter(|v| v.kind == VersionKind::Formal)
                        .count();
                    let draft_count = versions
                        .iter()
                        .filter(|v| v.kind == VersionKind::Draft)
                        .count();
                    let resolution = match store
                        .latest_active_formal_module_version_for_language(&module.id, &requested)?
                    {
                        Some(res) => {
                            let page_count = store
                                .list_module_pages(&res.version.id, &res.language)?
                                .len();
                            // Whether the resolution landed on
                            // the module's pinned in-use version
                            // (line YC): the wall card's summary
                            // names the version 在用 then, and
                            // 最新正式版 only when the landing is
                            // the derived greatest number.
                            let pinned = module.pinned_in_use_version_id.as_deref()
                                == Some(res.version.id.as_str());
                            json!({
                                "version_id": res.version.id,
                                "number": res.version.number,
                                "language": res.language,
                                "fell_back": res.fell_back,
                                "page_count": page_count,
                                "pinned": pinned
                            })
                        }
                        None => Value::Null,
                    };
                    // Display-only draft cover (line UH): when no
                    // active formal version resolves for the
                    // requested language, the #30 wall card would
                    // otherwise render blank even though the
                    // module holds pages in a draft — the state
                    // every freshly imported module was in before
                    // line UJ made imports born formal, and the
                    // state a module with only hand-made drafts
                    // is still in. The newest draft (creation time,
                    // then its creation sequence) then lends
                    // its identity to the card's cover and
                    // summary, resolved through the same
                    // unified language fallback the thumbnail
                    // channel reads, so the summary's language
                    // and page count describe the group the
                    // cover renders. Presentation only:
                    // `latest_resolution` keeps its
                    // formal-only semantics for every other
                    // consumer (publish, resolution, seats),
                    // and the wall card is this field's sole
                    // reader. Null whenever a formal resolution
                    // exists or no draft language resolves.
                    let draft_cover = if resolution.is_null() {
                        let newest_draft = versions
                            .iter()
                            .filter(|v| v.kind == VersionKind::Draft)
                            .max_by(|a, b| {
                                (a.created_ms, a.position, a.id.as_str()).cmp(&(
                                    b.created_ms,
                                    b.position,
                                    b.id.as_str(),
                                ))
                            });
                        match newest_draft {
                            Some(draft) => match store.resolve_module_language_with_fallback(
                                &draft.id, &requested, None,
                            )? {
                                Some(resolved) => {
                                    let page_count = store
                                        .list_module_pages(&draft.id, &resolved.language)?
                                        .len();
                                    let fell_back =
                                        resolved.language != requested.trim().to_ascii_lowercase();
                                    json!({
                                        "version_id": draft.id.clone(),
                                        "language": resolved.language,
                                        "fell_back": fell_back,
                                        "page_count": page_count
                                    })
                                }
                                None => Value::Null,
                            },
                            None => Value::Null,
                        }
                    } else {
                        Value::Null
                    };
                    // The #30 card's 修订语言 gate (user ruling
                    // 2026-12-06 23:35): the menu item arms only
                    // when the module holds exactly one version
                    // and that version holds exactly one language
                    // page group; the payload then names the
                    // version and the language its group wears
                    // now. Display gate only — the revise
                    // route's core call re-validates both counts
                    // inside its transaction.
                    let language_revision = if versions.len() == 1 {
                        let languages = store.list_module_languages(&versions[0].id)?;
                        if languages.len() == 1 {
                            json!({
                                "version_id": versions[0].id.clone(),
                                "language": languages[0].language.clone()
                            })
                        } else {
                            Value::Null
                        }
                    } else {
                        Value::Null
                    };
                    value["language_revision"] = language_revision;
                    value["formal_count"] = json!(formal_count);
                    value["draft_count"] = json!(draft_count);
                    value["latest_resolution"] = resolution;
                    value["draft_cover"] = draft_cover;
                    enriched.push(value);
                }
                Ok(json!({ "modules": enriched }))
            }
            ("GET", ["v1", "modules", "trashed"]) => {
                // The recycle bin's module rows (line XT-1, gap
                // G5): whole modules that went in as one batch,
                // listed apart from the per-module
                // trashed-version listing further down. This arm
                // must stay ahead of the `["v1", "modules", id]`
                // arm so the literal segment wins. Modules are
                // local-only objects, so — like every route in
                // this file — the list never leaves the local
                // store and has no server counterpart.
                let store = local.store.lock().unwrap();
                let modules = store.list_trashed_module_records()?;
                Ok(json!({ "modules": modules }))
            }
            ("POST", ["v1", "modules"]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let description = body
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let group = body
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&local.default_group_id);
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let store = local.store.lock().unwrap();
                let module = store.create_module_in_group(name, description, group, folder)?;
                Ok(json!({ "module": module }))
            }
            ("GET", ["v1", "modules", id]) => {
                let store = local.store.lock().unwrap();
                let module = store
                    .get_module_record(id)?
                    .ok_or_else(|| "模块不存在".to_string())?;
                let versions = store.list_module_versions(id)?;
                Ok(json!({ "module": module, "versions": versions }))
            }
            ("PUT", ["v1", "modules", id]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let description = body
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let store = local.store.lock().unwrap();
                store.update_module_record(id, name, description)?;
                let module = store
                    .get_module_record(id)?
                    .ok_or_else(|| "模块不存在".to_string())?;
                Ok(json!({ "module": module }))
            }
            ("DELETE", ["v1", "modules", id]) => {
                // Deletion moves the whole module into the
                // recycle bin; it is not physical removal
                // (line XT-1, gap G5; rulings 2026-12-05
                // 23:46-23:48 carried to module level).
                let mut store = local.store.lock().unwrap();
                store.delete_module_record(id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "modules", id, "restore"]) => {
                let mut store = local.store.lock().unwrap();
                let outcome = store.restore_module_record(id)?;
                let versions: Vec<Value> = outcome
                    .versions
                    .iter()
                    .map(|o| {
                        json!({
                            "version": o.version,
                            "renumbered": o.renumbered,
                            "original_number": o.original_number
                        })
                    })
                    .collect();
                Ok(json!({ "module": outcome.module, "versions": versions }))
            }
            ("POST", ["v1", "modules", id, "purge"]) => {
                let mut store = local.store.lock().unwrap();
                store.purge_module_record(id)?;
                Ok(json!({ "ok": true }))
            }
            // Re-file a module under another folder (line UF):
            // the #30 wall's card drop onto a folder section and
            // the card menu's move-to-folder land here. Filing
            // only — identity, versions and references stay.
            ("POST", ["v1", "modules", id, "folder"]) => {
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let store = local.store.lock().unwrap();
                store.update_module_folder(id, folder)?;
                let module = store
                    .get_module_record(id)?
                    .ok_or_else(|| "模块不存在".to_string())?;
                Ok(json!({ "module": module }))
            }
            // Pin one formal version as the module's in-use
            // version (line YC, user ruling 2026-12-07
            // 12:37: the #31 version cards' 使用 button).
            // While the pin stands, the unified in-use
            // resolution returns the pinned version on
            // every face; core refuses drafts and anything
            // that is not an active formal version of this
            // module, so the face's gating is a courtesy,
            // never the authority.
            ("POST", ["v1", "modules", id, "in-use-pin"]) => {
                let version_id = body
                    .get("version_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let module = store.set_module_in_use_pin(id, version_id)?;
                Ok(json!({ "module": module }))
            }
            // Return the module to the automatic mode
            // （保持最新）: clear the in-use pin so the
            // resolution derives the greatest active
            // formal number again (line YC). The #31
            // version section's 保持最新 button lands here.
            ("POST", ["v1", "modules", id, "in-use-pin", "clear"]) => {
                let mut store = local.store.lock().unwrap();
                let module = store.clear_module_in_use_pin(id)?;
                Ok(json!({ "module": module }))
            }
            // Combine whole modules into one new module
            // (line XT-2, gap G3): each source contributes the
            // version its wall card presents and survives
            // untouched — the opposite of a merge, and never
            // routed through one.
            ("POST", ["v1", "modules", "combine"]) => {
                let ids = body
                    .get("module_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                let outcome = store.combine_modules_into_new(&ids)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            // Reseat a batch of modules inside their shared
            // home folder group (line WK): the #30 wall's
            // in-wall drag sort. Filing is never touched here —
            // the core refuses a cross-folder batch whole, and
            // the wall re-files a cross-group drop through the
            // folder route above before it reseats.
            ("POST", ["v1", "modules", "reseat"]) => {
                let ids: Vec<String> = body
                    .get("ids")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let before = body
                    .get("before_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let store = local.store.lock().unwrap();
                store.reseat_modules(&ids, before)?;
                Ok(json!({ "reseated": ids.len() }))
            }
            ("POST", ["v1", "modules", module_id, "import-pptx"]) => {
                let filename = body
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty());
                let bytes = b64_field(body, "data_base64")?;
                let mut store = local.store.lock().unwrap();
                // Planned commit (line P5-3, design §3): when the
                // caller opened the deck first (module-imports/open)
                // and hands the opened state back with a -- possibly
                // adjusted -- plan, each block lands as its own
                // formal version in this module, all in one
                // transaction (line UJ: imports are born formal).
                // The language choice rode in with the open, so it is
                // not repeated here. Without `opened`/`plan` the
                // standing one-shot import runs exactly as before.
                if let (Some(opened_v), Some(plan_v)) = (body.get("opened"), body.get("plan")) {
                    let opened: ModuleImportOpened = serde_json::from_value(opened_v.clone())
                        .map_err(|e| format!("导入打开状态无效：{e}"))?;
                    let plan: Vec<ImportBlockSpec> = serde_json::from_value(plan_v.clone())
                        .map_err(|e| format!("导入计划无效：{e}"))?;
                    let landed =
                        store.commit_module_import_planned(module_id, &opened, &plan, &bytes)?;
                    let page_count: usize = landed.iter().map(|(_, n)| *n).sum();
                    let versions: Vec<Value> = landed
                        .into_iter()
                        .map(|(version, count)| json!({ "version": version, "page_count": count }))
                        .collect();
                    return Ok(json!({ "versions": versions, "page_count": page_count }));
                }
                let (version, page_count) =
                    store.import_module_pptx(module_id, filename, &bytes, language)?;
                Ok(json!({
                    "version": version,
                    "page_count": page_count
                }))
            }
            ("POST", ["v1", "module-imports", "open"]) => {
                // Open a deck for canonical import without writing
                // anything (line P5-3): the response carries the
                // opened state plus the default plan (one block per
                // section, else one block), which the caller may
                // adjust and hand back to a commit route. Abandoning
                // the open leaves only the content-addressed deck
                // blob in the file store.
                //
                // The whole-deck duplicate verdict rides along
                // (line P5-2, design V2 §3): the deck's page
                // sequence against every canonical index's
                // resolved sequence, computed on the spot. It is
                // a prompt for the client, never a veto — no
                // commit route consults it. The server carries
                // the same route in the same shape (line P5-8).
                let filename = body
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty());
                let bytes = b64_field(body, "data_base64")?;
                let stem = std::path::Path::new(filename)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "未命名".to_string());
                let mut store = local.store.lock().unwrap();
                let opened = store.open_module_import(&bytes, language, &stem)?;
                let report = store.check_module_import_duplicate(&opened)?;
                let plan = opened.plan.clone();
                Ok(json!({
                    "opened": opened,
                    "plan": plan,
                    "duplicate": report.matched,
                    "incomparable_indexes": report.incomparable_indexes
                }))
            }
            ("POST", ["v1", "module-imports", "commit"]) => {
                // Planned commit creating one NEW module per block
                // (line P5-3, design §3.2): each block becomes a
                // module named after it (an unnamed block after the
                // file stem), holding one fresh formal version. The group /
                // folder placement matches POST /v1/modules.
                let filename = body
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let bytes = b64_field(body, "data_base64")?;
                let opened: ModuleImportOpened =
                    serde_json::from_value(body.get("opened").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("导入打开状态无效：{e}"))?;
                let plan: Vec<ImportBlockSpec> =
                    serde_json::from_value(body.get("plan").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("导入计划无效：{e}"))?;
                let group = body
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&local.default_group_id);
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                // The auto-index's folder (design §5.2): the
                // import context's index folder when the caller
                // names one, else unclassified. The #20-side
                // entries pass theirs since line P5-8 (the
                // scoped pipeline funnel carries the drop's /
                // picker's index folder into the commit).
                let index_folder = body
                    .get("index_folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let stem = std::path::Path::new(filename)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "未命名".to_string());
                let mut store = local.store.lock().unwrap();
                let landed = store.commit_module_import_new_modules(
                    &opened, &plan, &bytes, &stem, group, folder,
                )?;
                let page_count: usize = landed.iter().map(|(_, _, n, _)| *n).sum();
                // Completion step (line P5-5, design §5.2): the
                // auto-index over the landed blocks. Best-effort
                // by design — a failure is reported in the
                // response and kept as a durable index_failed
                // record, never rolled into the import's error:
                // the import itself has already succeeded.
                let auto_index = store.build_import_auto_index(
                    &landed,
                    filename,
                    &stem,
                    &local.owner.display_name,
                    group,
                    index_folder,
                );
                let modules: Vec<Value> = landed
                    .into_iter()
                    .map(|(module, version, count, _language)| {
                        json!({ "module": module, "version": version, "page_count": count })
                    })
                    .collect();
                Ok(json!({
                    "modules": modules,
                    "page_count": page_count,
                    "index_id": auto_index.index_id,
                    "index_name": auto_index.index_name,
                    "index_warning": auto_index.warning,
                    "index_failure_id": auto_index.failure_id
                }))
            }
            ("GET", ["v1", "module-imports", "index-failures"]) => {
                // The durable index_failed records (line P5-5):
                // imports whose content landed but whose
                // auto-index build failed, kept for retry or
                // dismissal (design V2 §4.3, amendment note 5).
                let store = local.store.lock().unwrap();
                let failures = store.list_import_index_failures()?;
                Ok(json!({ "failures": failures }))
            }
            (
                "POST",
                [
                    "v1",
                    "module-imports",
                    "index-failures",
                    failure_id,
                    "retry",
                ],
            ) => {
                // Rebuild one recorded auto-index from its
                // stored payload; success clears the record.
                let mut store = local.store.lock().unwrap();
                let index_id =
                    store.retry_import_index_failure(failure_id, &local.owner.display_name)?;
                let index_name = store.get_module_index(&index_id)?.map(|index| index.name);
                Ok(json!({ "index_id": index_id, "index_name": index_name }))
            }
            (
                "POST",
                [
                    "v1",
                    "module-imports",
                    "index-failures",
                    failure_id,
                    "dismiss",
                ],
            ) => {
                // Give up on one recorded auto-index; the
                // imported content is not touched.
                let store = local.store.lock().unwrap();
                store.dismiss_import_index_failure(failure_id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-imports", "open-lazy"]) => {
                // Open a deck the lazy way (line P5-4, design
                // §4): the placeholder modules/drafts and the
                // durable pending record are created in one
                // transaction — the import is on the wall at
                // once, its pages still to land — and the
                // split steps below drive it to completion.
                // With `target_module_id` the blocks land in
                // that module as placeholder drafts, formalized
                // when the split completes (line UJ; and no
                // auto-index is built); without it each block becomes a new
                // module and completion builds the auto-index.
                // Unless the caller already decided the
                // whole-deck duplicate question
                // (`acknowledge_duplicate`), a matching deck
                // is held in state "dup_hold" for the decision
                // route below. The server carries the same
                // route in the same shape (line P5-8).
                let filename = body
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let bytes = b64_field(body, "data_base64")?;
                let opened: ModuleImportOpened =
                    serde_json::from_value(body.get("opened").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("导入打开状态无效：{e}"))?;
                let plan: Vec<ImportBlockSpec> =
                    serde_json::from_value(body.get("plan").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("导入计划无效：{e}"))?;
                let acknowledge = body
                    .get("acknowledge_duplicate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let stem = std::path::Path::new(filename)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "未命名".to_string());
                let mut store = local.store.lock().unwrap();
                let opened_lazy = match body
                    .get("target_module_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(module_id) => store.open_module_import_lazy_into_module(
                        module_id,
                        &opened,
                        &plan,
                        &bytes,
                        filename,
                        &stem,
                        acknowledge,
                    )?,
                    None => {
                        let group = body
                            .get("group_id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&local.default_group_id);
                        let folder = body
                            .get("folder_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let index_folder = body
                            .get("index_folder_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        store.open_module_import_lazy_new_modules(
                            &opened,
                            &plan,
                            &bytes,
                            filename,
                            &stem,
                            group,
                            folder,
                            index_folder,
                            acknowledge,
                        )?
                    }
                };
                let state = store
                    .get_module_lazy_import(&opened_lazy.pending_id)?
                    .ok_or_else(|| "待拆分记录不存在".to_string())?;
                Ok(serde_json::to_value(state).map_err(|e| format!("懒拆状态序列化失败：{e}"))?)
            }
            ("GET", ["v1", "module-imports", "pending"]) => {
                // Every lazy import still in flight (line
                // P5-4): the resume path's work list — a
                // restarted client re-drives the "splitting"
                // records from here; "dup_hold" records wait
                // for their decision, "failed" ones for
                // dismissal.
                let store = local.store.lock().unwrap();
                let states = store.list_module_lazy_imports()?;
                Ok(json!({ "states": states }))
            }
            ("POST", ["v1", "module-imports", pending_id, "split"]) => {
                // Land one page of a lazy import (or re-drive
                // its completion jump): with `index`, that
                // page; without, the first page still pending.
                // Each landing is its own transaction; the
                // completing step builds the auto-index and
                // deletes the record.
                let index = body
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|i| i as usize);
                let mut store = local.store.lock().unwrap();
                let outcome =
                    store.split_module_import_page(pending_id, index, &local.owner.display_name)?;
                Ok(
                    serde_json::to_value(outcome)
                        .map_err(|e| format!("懒拆结果序列化失败：{e}"))?,
                )
            }
            ("DELETE", ["v1", "module-imports", pending_id]) => {
                // The design §8.1 spelling of the dismissal;
                // the handler semantics live here.
                let mut store = local.store.lock().unwrap();
                store.dismiss_module_lazy_import(pending_id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "modules", module_id, "versions"]) => {
                let kind: VersionKind =
                    serde_json::from_value(body.get("kind").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("版本类型无效：{e}"))?;
                let number = body.get("number").and_then(Value::as_str);
                if kind != VersionKind::Draft || number.is_some() {
                    return Err("新建模块版本只能创建草稿，正式版本必须通过正式化操作生成".into());
                }
                let store = local.store.lock().unwrap();
                let version = store.create_module_version(module_id, VersionKind::Draft, None)?;
                Ok(json!({ "version": version }))
            }
            ("POST", ["v1", "module-versions", version_id, "rename"]) => {
                // The version card's name (schema 20, user
                // ruling 2026-12-11): the #31 card's first
                // line, written through the card's
                // right-click 重命名 seat. Display label
                // only — id and number never move.
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let store = local.store.lock().unwrap();
                let version = store.rename_module_version(version_id, name)?;
                Ok(json!({ "version": version }))
            }
            ("POST", ["v1", "module-versions", version_id, "formalize"]) => {
                let increment: Increment =
                    serde_json::from_value(body.get("increment").cloned().unwrap_or(Value::Null))
                        .map_err(|e| format!("版本增量类型无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let version = store.formalize_module_version(version_id, increment)?;
                Ok(json!({ "version": version }))
            }
            ("DELETE", ["v1", "module-versions", version_id]) => {
                // Deletion moves the version into the recycle bin; it is
                // not physical removal (rulings 2026-12-05 23:46-23:48).
                let mut store = local.store.lock().unwrap();
                store.delete_module_version(version_id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-versions", version_id, "restore"]) => {
                let mut store = local.store.lock().unwrap();
                let outcome = store.restore_module_version(version_id)?;
                Ok(json!({
                    "version": outcome.version,
                    "renumbered": outcome.renumbered,
                    "original_number": outcome.original_number
                }))
            }
            ("POST", ["v1", "module-versions", version_id, "purge"]) => {
                let mut store = local.store.lock().unwrap();
                store.purge_module_version(version_id)?;
                Ok(json!({ "ok": true }))
            }
            ("GET", ["v1", "module-versions", version_id]) => {
                let store = local.store.lock().unwrap();
                let version = store
                    .get_module_version(version_id)?
                    .ok_or_else(|| "版本不存在".to_string())?;
                let module = store
                    .get_module_record(&version.module_id)?
                    .ok_or_else(|| "模块不存在".to_string())?;
                let languages = store.list_module_languages(version_id)?;
                // Presentation facts for the #31 version cards
                // (line UD): per-language page counts and the
                // version's review mark, read from the same
                // store under the same lock — the face's card
                // strip shows both, and neither rides any other
                // route. A mark read failure omits the mark
                // (display only), never the version itself.
                let page_counts: Vec<Value> = languages
                    .iter()
                    .map(|l| {
                        let count = store
                            .list_module_pages(version_id, &l.language)
                            .map(|pages| pages.len())
                            .unwrap_or(0);
                        json!({ "language": l.language, "page_count": count })
                    })
                    .collect();
                let review_mark = store
                    .get_review_mark(version_id)
                    .ok()
                    .flatten()
                    .map(|m| json!({ "source": m.source }));
                Ok(json!({
                    "module": module,
                    "version": version,
                    "languages": languages,
                    "page_counts": page_counts,
                    "review_mark": review_mark,
                }))
            }
            ("GET", ["v1", "module-versions", version_id, "languages"]) => {
                let store = local.store.lock().unwrap();
                let languages = store.list_module_languages(version_id)?;
                Ok(json!({ "version_id": version_id, "languages": languages }))
            }
            ("POST", ["v1", "module-versions", version_id, "languages"]) => {
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let store = local.store.lock().unwrap();
                let (language, page_group) = store.ensure_module_language(version_id, language)?;
                Ok(json!({ "language": language, "page_group": page_group }))
            }
            ("DELETE", ["v1", "module-versions", version_id, "languages", language]) => {
                let mut store = local.store.lock().unwrap();
                store.delete_module_language(version_id, language)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-versions", version_id, "revise-language"]) => {
                // Whole-group language revision (user ruling
                // 2026-12-06 23:35): the #30 module card's
                // 修订语言 lands here — one core call, one
                // transaction; the core re-validates the
                // one-version / one-language-group gate, so a
                // stale wall payload can never widen it.
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let revised = store.revise_module_language(version_id, language)?;
                Ok(json!({ "language": revised }))
            }
            ("GET", ["v1", "module-versions", version_id, "pages"]) => {
                let requested_language = query_value(query, "language").unwrap_or_default();
                if requested_language.is_empty() {
                    return Err("language 参数不能为空".into());
                }
                // An explicit `base_languages` query value overrides the
                // persisted global base-language order; without it the
                // unified entry reads the setting (handover §3.3).
                let base_languages = query_value(query, "base_languages").map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                });
                let store = local.store.lock().unwrap();
                let resolved = store
                    .resolve_module_language_with_fallback(
                        version_id,
                        &requested_language,
                        base_languages.as_deref(),
                    )?
                    .ok_or_else(|| "当前版本没有请求语言或任何可用基准语言".to_string())?;
                let pages = store.list_module_pages(version_id, &resolved.language)?;
                Ok(json!({
                    "version_id": version_id,
                    "requested_language": requested_language,
                    "language": resolved.language,
                    "fallback": resolved.language != requested_language.trim().to_ascii_lowercase(),
                    "pages": pages
                }))
            }
            ("GET", ["v1", "module-versions", version_id, "thumb"]) => {
                // Canonical thumbnail channel (line UA): the
                // walls' canonical covers are module version
                // ids, which the legacy thumb chain cannot
                // resolve at any hop (its local resolver and
                // the server route both key on the legacy
                // version tables). `page` indexes into the
                // resolved language group (0, the cover, by
                // default); `language` defaults to the
                // library's content-language preference —
                // both resolved through the unified fallback
                // chain inside LocalStore::module_version_page,
                // and the render itself is local_render's
                // module_page_thumb, the same channel
                // App::thumb's in-process leg now falls into
                // for canonical ids. A version this library
                // does not hold as a canonical module version,
                // a group with no such page, or a page without
                // canonical content is an honest local
                // not_found — never an answer borrowed from
                // the legacy version tables.
                let page: usize = query_value(query, "page")
                    .and_then(|raw| raw.parse().ok())
                    .unwrap_or(0);
                let language = query_value(query, "language");
                match crate::local_render::module_page_thumb(
                    local,
                    version_id,
                    page,
                    language.as_deref(),
                ) {
                    Some(bytes) => Ok(json!({
                        "version_id": version_id,
                        "page": page,
                        "image_base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
                    })),
                    None => Err(format!("not_found: 模块版本 {version_id} 无可渲染的缩略图")),
                }
            }
            ("POST", ["v1", "module-versions", version_id, "pages"]) => {
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let hash = body
                    .get("content_hash")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let title = body
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let description = body
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                // With content bytes attached, the page is born with
                // canonical-owned content (line C); the hash-only form
                // stays as the metadata-only append it always was.
                let page = if body
                    .get("data_base64")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                {
                    let bytes = b64_field(body, "data_base64")?;
                    let fingerprint = body
                        .get("fingerprint")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let notes_text = body
                        .get("notes_text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    store.append_module_page_content_with_notes(
                        version_id,
                        language,
                        &bytes,
                        fingerprint,
                        title,
                        description,
                        notes_text,
                    )?
                } else {
                    store.append_module_page(version_id, language, hash, title, description)?
                };
                Ok(json!({ "page": page }))
            }
            ("POST", ["v1", "module-versions", version_id, "page-references"]) => {
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let page_id = body
                    .get("page_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let page = store.reference_module_page(version_id, language, page_id)?;
                Ok(json!({ "page": page }))
            }
            ("PUT", ["v1", "module-pages", page_id]) => {
                let hash = body
                    .get("content_hash")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let title = body
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let description = body
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                // With content bytes attached, the shared entity's
                // content is replaced through the canonical content
                // service (line C); the hash-only form keeps the
                // metadata-only edit semantics.
                let response = if body
                    .get("data_base64")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                {
                    let bytes = b64_field(body, "data_base64")?;
                    let fingerprint = body
                        .get("fingerprint")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let new_hash = store.update_module_page_content(
                        page_id,
                        &bytes,
                        fingerprint,
                        title,
                        description,
                    )?;
                    json!({ "ok": true, "content_hash": new_hash })
                } else {
                    store.update_module_page(page_id, hash, title, description)?;
                    json!({ "ok": true })
                };
                // Speaker notes (讲稿) ride the same edit when the
                // caller sends the field (line N1); an absent field
                // leaves the recorded notes untouched.
                if let Some(notes_text) = body.get("notes_text").and_then(Value::as_str) {
                    store.set_module_page_notes_text(page_id, notes_text)?;
                }
                Ok(response)
            }
            ("GET", ["v1", "module-pages", page_id, "content"]) => {
                let store = local.store.lock().unwrap();
                let bytes = store
                    .get_module_page_content(page_id)?
                    .ok_or_else(|| "页面内容不存在".to_string())?;
                Ok(json!({
                    "page_id": page_id,
                    "content_base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
                    "size": bytes.len()
                }))
            }
            ("DELETE", ["v1", "module-page-references", reference_id]) => {
                let mut store = local.store.lock().unwrap();
                store.delete_module_page_reference(reference_id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-versions", version_id, "pages", "reorder"]) => {
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let ids = body
                    .get("ordered_reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                store.reorder_module_pages(version_id, language, &ids)?;
                Ok(json!({ "ok": true }))
            }
            // ---- #106 canonical editor trio (line VN) ----
            ("POST", ["v1", "module-versions", version_id, "edit-lock"]) => {
                // Canonical page edit lock claim / heartbeat:
                // the legacy arm's twin (dispatch.rs's
                // /v1/versions/{id}/edit-lock), over the same
                // core claim — one conditional upsert on the
                // shared edit_locks table, keyed `mver:{id}` by
                // the caller, the version column carrying the
                // module version id (the #31 version cards'
                // 「编辑中」 badge reads the same rows). This
                // arm NEVER falls through to REST: a module
                // version this library does not hold is answered
                // `absent` here and the caller proceeds
                // unlocked — the lock guards local-library
                // versions only.
                let lock_key = super::payload::str_field(body, "lock_key").unwrap_or_default();
                if lock_key.is_empty() {
                    return Err("编辑锁认领缺少锁键".to_string());
                }
                let store = local.store.lock().unwrap();
                if !matches!(store.get_module_version(version_id), Ok(Some(_))) {
                    return Ok(json!({ "claimed": false, "absent": true }));
                }
                let (pid, boot) = super::lease::lazy_lease_id();
                let now = qimu_core::auth::now_ms();
                let entry_slot =
                    body.get("entry_slot").and_then(|x| x.as_i64()).unwrap_or(-1);
                let claim = |stale_before: i64| {
                    store.claim_edit_lock(
                        &lock_key,
                        version_id,
                        &super::payload::str_field(body, "unit_id").unwrap_or_default(),
                        "",
                        entry_slot,
                        &super::payload::str_field(body, "entry_page_id").unwrap_or_default(),
                        pid,
                        &boot,
                        now,
                        stale_before,
                    )
                };
                let mut outcome = claim(now - super::lease::EDIT_LOCK_TTL_MS)?;
                // Dead-holder fast path (the legacy arm's
                // §5.3 rule, verbatim in shape): a holder
                // process demonstrably gone on this machine
                // holds nothing, whatever its last beat says.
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
            ("POST", ["v1", "module-versions", version_id, "edit-unlock"]) => {
                // Canonical edit lock release: the core delete
                // is identity-checked, so a release can only
                // ever drop the caller's own row. Idempotent —
                // the TTL and the dead-holder fast path backstop
                // every close path that never reaches here. The
                // version id only shapes the route.
                let _ = version_id;
                let lock_key = super::payload::str_field(body, "lock_key").unwrap_or_default();
                if !lock_key.is_empty() {
                    let store = local.store.lock().unwrap();
                    let (pid, boot) = super::lease::lazy_lease_id();
                    store.release_edit_lock(&lock_key, pid, &boot)?;
                }
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-versions", version_id, "replace-deck"]) => {
                // Canonical whole-deck editor save (#106, line
                // VN): the edited deck lands on one language
                // group of a draft module version through
                // core's save op (stamp gate + reconciliation +
                // one transaction live there). Two gates stand
                // in front of it here: the version must be in
                // this library (anything else is not a local
                // working-data write at all), and another
                // window's live edit lock on this version
                // refuses the write (the phase-2 write gate's
                // rule, on the canonical `mver:` key — a lock
                // this very process holds never gates its own
                // session's landing).
                let mut store = local.store.lock().unwrap();
                if !matches!(store.get_module_version(version_id), Ok(Some(_))) {
                    return Err(format!("版本不存在：{version_id}"));
                }
                let (pid, boot) = super::lease::lazy_lease_id();
                let now = qimu_core::auth::now_ms();
                if let Ok(Some(holder)) =
                    store.edit_lock_holder(&format!("mver:{version_id}"))
                {
                    let mine = holder.holder_pid == pid && holder.holder_boot == boot;
                    if !mine && super::lease::edit_lock_row_live(&holder, now) {
                        return Err(
                            "该版本正被另一个启幕窗口编辑，暂时不能整稿保存".to_string(),
                        );
                    }
                }
                let language = body
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let bytes = b64_field(body, "data_base64")?;
                let base: Vec<(String, String, String)> = body
                    .get("base")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .map(|row| {
                                (
                                    row.get("reference_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                    row.get("page_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                    row.get("content_hash")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let outcome = store.save_module_version_editor_deck(
                    version_id,
                    language,
                    &bytes,
                    &base,
                )?;
                Ok(serde_json::to_value(&outcome).map_err(|e| e.to_string())?)
            }
            // Unified page-reference operations (page-reference spec
            // 2026-12-06, line S2): every entry point that copies,
            // moves, deletes or reorders page references goes through
            // the one core service, so the rules (logical anchors,
            // selection order, single-transaction atomicity) live
            // exactly once.
            ("POST", ["v1", "page-ref-ops", "copy"]) => {
                let ids = body
                    .get("source_reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                let anchor = page_ref_anchor(&store, body)?;
                let outcome = store.copy_page_refs(&ids, &anchor)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            ("POST", ["v1", "page-ref-ops", "move"]) => {
                let ids = body
                    .get("source_reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                let anchor = page_ref_anchor(&store, body)?;
                let outcome = store.move_page_refs(&ids, &anchor)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            ("POST", ["v1", "page-ref-ops", "delete"]) => {
                let ids = body
                    .get("reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                let outcome = store.delete_page_refs(&ids)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            ("POST", ["v1", "page-ref-ops", "reorder"]) => {
                let ids = body
                    .get("ordered_reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mut store = local.store.lock().unwrap();
                let group_id = match body
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    Some(group_id) => group_id.to_string(),
                    None => {
                        let version_id = body
                            .get("version_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let language = body
                            .get("language")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        store
                            .page_ref_group_id(version_id, language)?
                            .ok_or_else(|| "页面组不存在".to_string())?
                    }
                };
                let outcome = store.reorder_page_refs(&group_id, &ids)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            // Build new modules out of existing page references
            // (line XT-2, gaps G1/G2): the bottom bar's
            // per-page-block (per_page) and whole-group-block
            // (group) seats. The build is reference-only — no
            // page entity is created or copied — and each
            // built version's kind follows its source version.
            ("POST", ["v1", "page-ref-ops", "from-refs"]) => {
                let ids = body
                    .get("reference_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let mode = match body.get("mode").and_then(Value::as_str) {
                    Some("group") => qimu_core::module_model::RefsModuleMode::Group,
                    _ => qimu_core::module_model::RefsModuleMode::PerPage,
                };
                let group = body
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&local.default_group_id);
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let outcome = store.create_modules_from_refs(&ids, mode, group, folder)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            // Manual page merge and its undo (fingerprint port
            // design V2 §2, line P5-7): the same core service
            // and outcome shape as the server route. Local mode
            // is the operator's own library -- there is no
            // module_for_access identity context here, so the
            // publish-permission evaluation the server performs
            // on every affected module has no local counterpart
            // (V2 §2.3, main-chat amendment note 2: one decision
            // logic; permission is evaluated where an identity
            // exists).
            ("POST", ["v1", "module-pages", "merge"]) => {
                let winner_id = body
                    .get("winner_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let loser_id = body
                    .get("loser_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let author = body
                    .get("author")
                    .and_then(Value::as_str)
                    .unwrap_or("local");
                let mut store = local.store.lock().unwrap();
                let outcome = store.merge_module_pages(winner_id, loser_id, author)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            ("POST", ["v1", "module-pages", "unmerge"]) => {
                let merge_id = body
                    .get("merge_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let outcome = store.unmerge_module_pages(merge_id)?;
                Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
            }
            // The merge confirmation's data and the suspected
            // pair list, canonical form (line VI): the same
            // core derivations as the server routes. Read-only;
            // the merge arm above stays the only writer.
            ("POST", ["v1", "module-pages", "merge-preview"]) => {
                let a_id = body.get("a_id").and_then(Value::as_str).unwrap_or_default();
                let b_id = body.get("b_id").and_then(Value::as_str).unwrap_or_default();
                let store = local.store.lock().unwrap();
                let preview = store.module_page_merge_preview(a_id, b_id)?;
                Ok(serde_json::to_value(preview).map_err(|e| e.to_string())?)
            }
            ("GET", ["v1", "module-pages", "suspected-pairs"]) => {
                let store = local.store.lock().unwrap();
                let pairs = store.suspected_module_page_pairs()?;
                Ok(json!({ "pairs": serde_json::to_value(pairs).map_err(|e| e.to_string())? }))
            }
            ("GET", ["v1", "modules", module_id, "trashed-versions"]) => {
                let store = local.store.lock().unwrap();
                let versions = store.list_trashed_module_versions(module_id)?;
                Ok(json!({ "versions": versions }))
            }
            ("POST", ["v1", "modules", module_id, "versions", "reorder"]) => {
                let moved_id = body
                    .get("moved_version_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let ids = body
                    .get("ordered_version_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let increment: Option<Increment> = body
                    .get("increment")
                    .cloned()
                    .filter(|v| !v.is_null())
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|e| format!("版本增量类型无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let version =
                    store.reorder_module_versions(module_id, moved_id, &ids, increment)?;
                Ok(json!({ "version": version }))
            }
            ("POST", ["v1", "modules", module_id, "versions", "copy"]) => {
                let source_id = body
                    .get("source_version_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let version =
                    store.copy_module_version(source_id, module_id, VersionKind::Draft, None)?;
                Ok(json!({ "version": version }))
            }
            ("POST", ["v1", "module-versions", "merge"]) => {
                let req: VersionMergeRequest = serde_json::from_value(body.clone())
                    .map_err(|e| format!("合并请求无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let outcome = store.merge_module_versions(&req)?;
                Ok(json!({ "outcome": outcome }))
            }
            ("POST", ["v1", "modules", "merge"]) => {
                let req: ModuleMergeRequest = serde_json::from_value(body.clone())
                    .map_err(|e| format!("模块合并请求无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let outcome = store.merge_module(&req)?;
                Ok(json!({ "outcome": outcome }))
            }
            ("POST", ["v1", "modules", "simple-bind-check"]) => {
                // The #30 drop's read-only simple-bind probe
                // (line YO): eligibility only — the drop falls
                // through to the plain merge above when the
                // probe refuses, and this arm writes nothing.
                let req: ModuleMergeRequest = serde_json::from_value(body.clone())
                    .map_err(|e| format!("简单绑定探针请求无效：{e}"))?;
                let store = local.store.lock().unwrap();
                let probe =
                    store.simple_bind_check(&req.source_module_id, &req.target_module_id)?;
                Ok(json!({ "probe": probe }))
            }
            ("POST", ["v1", "modules", "merge-simple-bind"]) => {
                let req: ModuleMergeRequest = serde_json::from_value(body.clone())
                    .map_err(|e| format!("简单绑定请求无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let outcome = store.merge_module_simple_bind(&req)?;
                Ok(json!({ "outcome": outcome }))
            }
            ("GET", ["v1", "module-indexes"]) => {
                let store = local.store.lock().unwrap();
                Ok(json!({ "indexes": store.list_module_indexes()? }))
            }
            ("POST", ["v1", "module-indexes"]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let group = body
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&local.default_group_id);
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let index = store.create_module_index_in_group(name, group, folder)?;
                Ok(json!({ "index": index }))
            }
            ("POST", ["v1", "module-indexes", "reorder"]) => {
                // The #20 wall's drag reseat (line WJ): the
                // body carries one folder group's FULL new
                // order and core numbers the seats by
                // position in one transaction. An empty
                // order is refused here rather than silently
                // landing nothing — the wall always submits
                // its whole group or does not call.
                let ids: Vec<String> = body
                    .get("index_ids")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if ids.is_empty() {
                    return Err("重排名单为空".into());
                }
                let mut store = local.store.lock().unwrap();
                store.reseat_module_indexes(&ids)?;
                Ok(json!({ "ok": true }))
            }
            ("GET", ["v1", "module-indexes", index_id]) => {
                let store = local.store.lock().unwrap();
                let index = store
                    .get_module_index(index_id)?
                    .ok_or_else(|| "索引不存在".to_string())?;
                let branches = store.list_module_index_branches(index_id)?;
                Ok(json!({ "index": index, "branches": branches }))
            }
            ("PUT", ["v1", "module-indexes", index_id]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let folder = body
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let note = body.get("note").and_then(Value::as_str).unwrap_or_default();
                let store = local.store.lock().unwrap();
                store.update_module_index(index_id, name, folder, note)?;
                let index = store
                    .get_module_index(index_id)?
                    .ok_or_else(|| "索引不存在".to_string())?;
                Ok(json!({ "index": index }))
            }
            ("DELETE", ["v1", "module-indexes", index_id]) => {
                // Hard delete (line DF4, gap G4): canonical
                // indexes have no recycle bin; the face
                // confirms before it sends this.
                let mut store = local.store.lock().unwrap();
                store.delete_module_index(index_id)?;
                Ok(json!({ "ok": true }))
            }
            ("GET", ["v1", "module-indexes", index_id, "branches"]) => {
                let store = local.store.lock().unwrap();
                Ok(json!({ "branches": store.list_module_index_branches(index_id)? }))
            }
            ("POST", ["v1", "module-indexes", index_id, "branches"]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let from = body.get("from_branch").and_then(Value::as_str);
                let store = local.store.lock().unwrap();
                store.create_module_index_branch(index_id, name, from)?;
                Ok(json!({ "ok": true }))
            }
            ("GET", ["v1", "module-indexes", index_id, "branches", branch]) => {
                let store = local.store.lock().unwrap();
                let branches = store.list_module_index_branches(index_id)?;
                if !branches.iter().any(|(name, _)| name == *branch) {
                    return Err("分支不存在".into());
                }
                match store.get_module_index_branch_head(index_id, branch)? {
                    None => Ok(
                        json!({ "branch": branch, "head": null, "entries": [], "stored_entries": [] }),
                    ),
                    Some(commit_id) => {
                        let commit = store
                            .get_module_index_commit(&commit_id)?
                            .ok_or_else(|| "提交不存在".to_string())?;
                        let requested_language = query_value(query, "language");
                        let entries = store.read_module_index_entries_resolved_for_language(
                            &commit_id,
                            requested_language.as_deref(),
                        )?;
                        // The stored entries ride along: the
                        // working face reads its policy labels and
                        // its commit base from stored truth (the
                        // resolved read never rewrites policy),
                        // and pairs stored with resolved rows by
                        // entry_id (line E; ruling 2026-12-06
                        // 00:18: locking pins the version the
                        // resolved read presents).
                        let stored_entries = store.read_module_index_entries(&commit_id)?;
                        Ok(
                            json!({ "branch": branch, "head": commit, "entries": entries, "stored_entries": stored_entries }),
                        )
                    }
                }
            }
            (
                "GET",
                [
                    "v1",
                    "module-indexes",
                    index_id,
                    "branches",
                    branch,
                    "commits",
                ],
            ) => {
                let store = local.store.lock().unwrap();
                let branches = store.list_module_index_branches(index_id)?;
                if !branches.iter().any(|(name, _)| name == branch) {
                    return Err("分支不存在".into());
                }
                Ok(json!({ "commits": store.list_module_index_commits(index_id, branch)? }))
            }
            (
                "POST",
                [
                    "v1",
                    "module-indexes",
                    index_id,
                    "branches",
                    branch,
                    "commits",
                ],
            ) => {
                let message = body
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let entries: Vec<ModuleIndexEntry> = serde_json::from_value(
                    body.get("entries").cloned().unwrap_or_else(|| json!([])),
                )
                .map_err(|e| format!("索引条目无效：{e}"))?;
                let mut store = local.store.lock().unwrap();
                let commit_id = store.commit_module_index_entries(
                    index_id,
                    branch,
                    &local.owner.display_name,
                    message,
                    &entries,
                )?;
                let commit = store
                    .get_module_index_commit(&commit_id)?
                    .ok_or_else(|| "提交不存在".to_string())?;
                let requested_language = query_value(query, "language").or_else(|| {
                    body.get("language")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                let entries = store.read_module_index_entries_resolved_for_language(
                    &commit_id,
                    requested_language.as_deref(),
                )?;
                Ok(json!({ "commit": commit, "entries": entries }))
            }
            ("GET", ["v1", "module-indexes", index_id, "compare"]) => {
                // The history face's two-commit comparison
                // (line YV): core's read-only diff of the two
                // named commits' stored entry sets. Both
                // commits must belong to this index, like the
                // single-commit read below; the pair rides the
                // query string as from/to.
                let from = query_value(query, "from").unwrap_or_default();
                let to = query_value(query, "to").unwrap_or_default();
                if from.is_empty() || to.is_empty() {
                    return Err("对比需要两个提交".into());
                }
                let store = local.store.lock().unwrap();
                for commit_id in [&from, &to] {
                    let commit = store
                        .get_module_index_commit(commit_id)?
                        .ok_or_else(|| "提交不存在".to_string())?;
                    if commit.index_id != *index_id {
                        return Err("提交不存在".into());
                    }
                }
                let diff = store.diff_module_index_commits(&from, &to)?;
                Ok(json!({ "diff": diff }))
            }
            ("GET", ["v1", "module-indexes", index_id, "commits", commit_id]) => {
                let store = local.store.lock().unwrap();
                let commit = store
                    .get_module_index_commit(commit_id)?
                    .ok_or_else(|| "提交不存在".to_string())?;
                if commit.index_id != *index_id {
                    return Err("提交不存在".into());
                }
                let requested_language = query_value(query, "language");
                let entries = store.read_module_index_entries_resolved_for_language(
                    commit_id,
                    requested_language.as_deref(),
                )?;
                Ok(json!({ "commit": commit, "entries": entries }))
            }
            ("POST", ["v1", "module-indexes", index_id, "pins"]) => {
                // Publish: freeze the named commit's resolved
                // versions as the index's pin board (line E).
                let commit_id = body
                    .get("commit_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let pin_set = store.set_module_index_pins(index_id, commit_id)?;
                Ok(json!({ "pin_set": pin_set }))
            }
            ("GET", ["v1", "module-indexes", index_id, "pins"]) => {
                // The published face: the frozen board plus its
                // entries resolved through the unified chain for
                // the requested presentation language.
                let store = local.store.lock().unwrap();
                let pin_set = store.list_module_index_pins(index_id)?;
                let requested_language = query_value(query, "language");
                let entries = store.read_module_index_pins_resolved_for_language(
                    index_id,
                    requested_language.as_deref(),
                )?;
                Ok(json!({ "pin_set": pin_set, "entries": entries }))
            }
            ("DELETE", ["v1", "module-indexes", index_id, "pins"]) => {
                let mut store = local.store.lock().unwrap();
                store.clear_module_index_pins(index_id)?;
                Ok(json!({ "ok": true }))
            }
            ("GET", ["v1", "module-indexes", index_id, "exports"]) => {
                // The canonical export ledger (line YQ): the
                // index detail's 导出记录 tab.
                let store = local.store.lock().unwrap();
                Ok(json!({ "exports": store.list_module_index_exports(index_id)? }))
            }
            ("POST", ["v1", "module-indexes", index_id, "exports"]) => {
                // The export seat's trace (line YQ): written
                // only after the export file actually landed.
                let kind = body.get("kind").and_then(Value::as_str).unwrap_or_default();
                let file_name = body
                    .get("file_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let byte_count = body
                    .get("byte_count")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let store = local.store.lock().unwrap();
                let row =
                    store.record_module_index_export(index_id, kind, file_name, byte_count)?;
                Ok(json!({ "export": row }))
            }
            ("GET", ["v1", "module-indexes", index_id, "lineage"]) => {
                // The canonical index lineage (line YQ): the
                // index detail's 派生关系 tab.
                let store = local.store.lock().unwrap();
                Ok(json!({ "lineage": store.module_index_lineage(index_id)? }))
            }
            ("POST", ["v1", "module-indexes", index_id, "lineage"]) => {
                // The create-from-template finish's provenance
                // write (line YW): the new index names the
                // index it was copied from, into the same
                // lineage ledger the 派生关系 tab reads. The
                // local arm is the only arm — creating an
                // index is a local act (ruling 2026-12-06
                // 11:00), so no server twin stands here.
                let source_index_id = body
                    .get("source_index_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let source_index_name = body
                    .get("source_index_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let kind = body
                    .get("kind")
                    .and_then(Value::as_str)
                    .filter(|k| !k.is_empty())
                    .unwrap_or("template");
                if source_index_id.is_empty() || source_index_id == *index_id {
                    Err("模板来源索引无效".into())
                } else {
                    let store = local.store.lock().unwrap();
                    store.record_module_index_lineage(
                        index_id,
                        source_index_id,
                        source_index_name,
                        kind,
                    )?;
                    Ok(json!({ "ok": true }))
                }
            }
            ("POST", ["v1", "module-assemblies"]) => {
                // Create a lightweight assembly (line ZC):
                // an ordered list of page-entity references
                // under a name — no version slots, no
                // commits. The local arm is the only arm:
                // an assembly is a purely local working
                // object (the G3 local-only caliber), so no
                // server twin stands here.
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let page_ids: Vec<String> = body
                    .get("page_ids")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let assembly = store.create_module_assembly(name, &page_ids)?;
                Ok(json!({ "assembly": assembly }))
            }
            ("GET", ["v1", "module-assemblies"]) => {
                let store = local.store.lock().unwrap();
                let assemblies = store.list_module_assemblies()?;
                Ok(json!({ "assemblies": assemblies }))
            }
            ("GET", ["v1", "module-assemblies", assembly_id]) => {
                let store = local.store.lock().unwrap();
                let detail = store
                    .get_module_assembly(assembly_id)?
                    .ok_or_else(|| "拼装不存在".to_string())?;
                Ok(json!({ "assembly": detail.assembly, "pages": detail.pages }))
            }
            ("POST", ["v1", "module-assemblies", assembly_id, "rename"]) => {
                let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
                let store = local.store.lock().unwrap();
                let assembly = store.rename_module_assembly(assembly_id, name)?;
                Ok(json!({ "assembly": assembly }))
            }
            ("POST", ["v1", "module-assemblies", assembly_id, "reorder"]) => {
                let page_ids: Vec<String> = body
                    .get("page_ids")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut store = local.store.lock().unwrap();
                let detail = store.reorder_module_assembly(assembly_id, &page_ids)?;
                Ok(json!({ "assembly": detail.assembly, "pages": detail.pages }))
            }
            ("POST", ["v1", "module-assemblies", assembly_id, "delete"]) => {
                // Deleting an assembly removes only the
                // assembly and its reference rows — the page
                // entities stand (§2.6, line ZC).
                let store = local.store.lock().unwrap();
                store.delete_module_assembly(assembly_id)?;
                Ok(json!({ "ok": true }))
            }
            ("POST", ["v1", "module-indexes", index_id, "branches", "merge-plan"]) => {
                // The branch merge preview (line YU): the
                // three-way plan of merging source into
                // target — what settles automatically and
                // what needs the user's ruling. Read-only.
                let target = body.get("target_branch").and_then(Value::as_str).unwrap_or("main");
                let source = body.get("source_branch").and_then(Value::as_str).unwrap_or_default();
                let store = local.store.lock().unwrap();
                let plan = store.plan_module_index_branch_merge(index_id, target, source)?;
                Ok(json!({ "plan": plan }))
            }
            ("POST", ["v1", "module-indexes", index_id, "branches", "merge"]) => {
                // The branch merge landing (line YU): the
                // plan recomputed inside the transaction, the
                // user's rulings applied, ONE commit on the
                // target branch — or nothing at all when a
                // ruling is missing or the commit door refuses.
                let target = body.get("target_branch").and_then(Value::as_str).unwrap_or("main");
                let source = body.get("source_branch").and_then(Value::as_str).unwrap_or_default();
                let message = body.get("message").and_then(Value::as_str).unwrap_or_default();
                let mut resolutions: Vec<IndexMergeResolution> = Vec::new();
                if let Some(list) = body.get("resolutions").and_then(Value::as_array) {
                    for item in list {
                        let entry_id = item.get("entry_id").and_then(Value::as_str).unwrap_or_default();
                        let choice = match item.get("choice").and_then(Value::as_str) {
                            Some("target") => IndexMergeChoice::Target,
                            Some("source") => IndexMergeChoice::Source,
                            Some("drop") => IndexMergeChoice::Drop,
                            _ => return Err("合并裁决无效".into()),
                        };
                        resolutions.push(IndexMergeResolution {
                            entry_id: entry_id.to_string(),
                            choice,
                        });
                    }
                }
                let mut store = local.store.lock().unwrap();
                let outcome = store.merge_module_index_branches(
                    index_id,
                    target,
                    source,
                    &local.owner.display_name,
                    message,
                    &resolutions,
                )?;
                Ok(json!({ "outcome": outcome }))
            }
            _ => Err("__NO_ROUTE__".into()),
        }
    })();
    if matches!(&result, Err(e) if e == "__NO_ROUTE__") {
        None
    } else {
        Some(result)
    }
}

/// Build the core service's logical anchor from a request body
/// (page-reference spec §3.3). The target group is named either
/// directly (`anchor.group_id`) or by the version language that owns
/// it (`anchor.version_id` + `anchor.language`); the seam neighbours
/// are reference IDs, never indexes.
fn page_ref_anchor(
    store: &qimu_core::store::Store,
    body: &Value,
) -> Result<qimu_core::page_ref_ops::PageRefAnchor, String> {
    let anchor = body.get("anchor").cloned().unwrap_or(Value::Null);
    let group_id = match anchor
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(group_id) => group_id.to_string(),
        None => {
            let version_id = anchor
                .get("version_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let language = anchor
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or_default();
            store
                .page_ref_group_id(version_id, language)?
                .ok_or_else(|| "页面组不存在".to_string())?
        }
    };
    let side = |key: &str| {
        anchor
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Ok(qimu_core::page_ref_ops::PageRefAnchor {
        group_id,
        before_ref_id: side("before_reference_id"),
        after_ref_id: side("after_reference_id"),
    })
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| v.replace('+', " "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-module-dispatch-{}-{stamp}",
            std::process::id()
        ))
    }

    fn call(local: &LocalStore, method: &str, path: &[&str], query: &str, body: Value) -> Value {
        dispatch(local, method, path, query, &body)
            .expect("canonical route is claimed")
            .expect("canonical route succeeds")
    }

    /// The exact seat `App::call_work` reads (line G3's
    /// local-only evidence): a call reaches REST only when
    /// this outcome is NotHeld or NoRoute, so an Answered
    /// outcome — success or honest local error alike —
    /// proves the call never left the machine.
    fn call_work_seat(
        local: &LocalStore,
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<Value, String> {
        match local.dispatch_ui_outcome(method, path, Some(&body)) {
            crate::local_dispatch::DispatchOutcome::Answered(r) => r,
            _ => panic!("{method} {path} was not answered by the local library"),
        }
    }

    /// Line WJ: the #20 wall's drag reseat through the
    /// dispatch face — the reorder arm takes a folder
    /// group's full new order and the list read carries the
    /// seats back; an empty order is refused, and an order
    /// naming a missing index fails without writing.
    #[test]
    fn local_index_reorder_route_numbers_the_seats() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let mut ids: Vec<String> = Vec::new();
        for name in ["Seat A", "Seat B", "Seat C"] {
            let index = call(
                &local,
                "POST",
                &["v1", "module-indexes"],
                "",
                json!({
                    "name":name,"group_id":local.default_group_id,"folder_id":"folder-x"
                }),
            )["index"]
                .clone();
            assert_eq!(index["seat"], 0, "a fresh index is unseated");
            ids.push(index["id"].as_str().unwrap().to_string());
        }
        let landed = call(
            &local,
            "POST",
            &["v1", "module-indexes", "reorder"],
            "",
            json!({ "index_ids": [ids[2], ids[0], ids[1]] }),
        );
        assert_eq!(landed["ok"], true);
        let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}))["indexes"]
            .as_array()
            .unwrap()
            .clone();
        let seat_of = |id: &str| {
            listed.iter().find(|ix| ix["id"] == id).unwrap()["seat"]
                .as_i64()
                .unwrap()
        };
        assert_eq!(seat_of(&ids[2]), 1);
        assert_eq!(seat_of(&ids[0]), 2);
        assert_eq!(seat_of(&ids[1]), 3);
        // An empty order is refused by the arm itself.
        assert!(dispatch(
            &local,
            "POST",
            &["v1", "module-indexes", "reorder"],
            "",
            &json!({ "index_ids": [] })
        )
        .expect("route is claimed")
        .is_err());
        // An order naming a missing index fails whole: the
        // valid id's seat does not move.
        assert!(dispatch(
            &local,
            "POST",
            &["v1", "module-indexes", "reorder"],
            "",
            &json!({ "index_ids": [ids[1], "missing"] })
        )
        .expect("route is claimed")
        .is_err());
        assert_eq!(
            local
                .store
                .lock()
                .unwrap()
                .get_module_index(&ids[1])
                .unwrap()
                .unwrap()
                .seat,
            3
        );
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Line YW: the create-from-template provenance write
    /// through the dispatch face — the finish's POST names
    /// the template source, and the lineage read (the
    /// 派生关系 tab's door) shows it from BOTH ends with
    /// kind "template"; a write naming no source, or the
    /// index itself, is refused without touching the
    /// ledger.
    #[test]
    fn local_index_lineage_route_records_template_provenance() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let mut ids: Vec<String> = Vec::new();
        for name in ["模板源", "派生索引"] {
            let index = call(
                &local,
                "POST",
                &["v1", "module-indexes"],
                "",
                json!({ "name": name, "group_id": local.default_group_id.clone() }),
            )["index"]
                .clone();
            ids.push(index["id"].as_str().unwrap().to_string());
        }
        let (source_id, child_id) = (ids[0].clone(), ids[1].clone());
        let posted = call(
            &local,
            "POST",
            &["v1", "module-indexes", &child_id, "lineage"],
            "",
            json!({
                "source_index_id": source_id,
                "source_index_name": "模板源",
                "kind": "template",
            }),
        );
        assert_eq!(posted["ok"], true);
        let from_child = call(
            &local,
            "GET",
            &["v1", "module-indexes", &child_id, "lineage"],
            "",
            json!({}),
        )["lineage"]
            .clone();
        let source = &from_child["source"];
        assert_eq!(source["index_id"], source_id);
        assert_eq!(source["name"], "模板源");
        assert_eq!(source["kind"], "template");
        assert_eq!(source["exists"], true);
        let from_source = call(
            &local,
            "GET",
            &["v1", "module-indexes", &source_id, "lineage"],
            "",
            json!({}),
        )["lineage"]
            .clone();
        let derived = from_source["derived"].as_array().unwrap();
        assert_eq!(derived.len(), 1);
        assert_eq!(derived[0]["index_id"], child_id);
        assert_eq!(derived[0]["kind"], "template");
        // A write naming no source is refused, and so is a
        // write naming the index itself; neither touches
        // the ledger the good write left.
        for bad in [
            json!({ "source_index_id": "", "kind": "template" }),
            json!({ "source_index_id": child_id, "kind": "template" }),
        ] {
            assert!(dispatch(
                &local,
                "POST",
                &["v1", "module-indexes", &child_id, "lineage"],
                "",
                &bad,
            )
            .expect("route is claimed")
            .is_err());
        }
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Line VN: the canonical #106 trio end to end through the
    /// dispatch face — the version edit lock claims and
    /// releases, a whole-deck save lands on a draft (empty base
    /// = every slide a new entity), an in-place slide edit
    /// keeps both page entities, a dropped slide loses only
    /// its reference, a stale base refuses wholesale, and a
    /// formal version refuses the deck save in core.
    /// Line YC: the in-use pin routes — pinning through the
    /// route moves the wall list's follow-latest resolution
    /// (and its `pinned` flag) onto the pinned version, and
    /// the clear route returns the module to the derived
    /// resolution. A draft pin is refused by the route.
    #[test]
    fn local_in_use_pin_routes_move_the_wall_resolution() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1", "modules"], "", json!({
            "name":"Pin module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"]
            .clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        assert!(module["pinned_in_use_version_id"].is_null());
        let mut formal_ids: Vec<String> = Vec::new();
        for _ in 0..2 {
            let version = call(
                &local,
                "POST",
                &["v1", "modules", &module_id, "versions"],
                "",
                json!({"kind":"draft"}),
            )["version"]
                .clone();
            let version_id = version["id"].as_str().unwrap().to_string();
            call(
                &local,
                "POST",
                &["v1", "module-versions", &version_id, "languages"],
                "",
                json!({"language":"en"}),
            );
            let formal = call(
                &local,
                "POST",
                &["v1", "module-versions", &version_id, "formalize"],
                "",
                json!({"increment":"minor"}),
            )["version"]
                .clone();
            formal_ids.push(formal["id"].as_str().unwrap().to_string());
        }
        let listed = |local: &LocalStore| -> Value {
            call(local, "GET", &["v1", "modules"], "language=en", json!({}))["modules"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["id"] == module_id)
                .unwrap()
                .clone()
        };
        // Unpinned: the wall resolution is the derived
        // greatest number (the second formal), unpinned.
        let row = listed(&local);
        assert_eq!(row["latest_resolution"]["version_id"], formal_ids[1]);
        assert_eq!(row["latest_resolution"]["pinned"], false);

        // Pin the FIRST formal through the route: the
        // module record carries the pin and the wall
        // resolution follows it, flagged as pinned.
        let pinned = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "in-use-pin"],
            "",
            json!({ "version_id": formal_ids[0] }),
        )["module"]
            .clone();
        assert_eq!(pinned["pinned_in_use_version_id"], formal_ids[0]);
        let row = listed(&local);
        assert_eq!(row["latest_resolution"]["version_id"], formal_ids[0]);
        assert_eq!(row["latest_resolution"]["pinned"], true);

        // A draft refuses the pin through the route.
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        assert!(dispatch(
            &local,
            "POST",
            &["v1", "modules", &module_id, "in-use-pin"],
            "",
            &json!({ "version_id": draft["id"] })
        )
        .expect("pin route is claimed")
        .is_err());

        // Clear: the derived resolution answers again.
        let cleared = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "in-use-pin", "clear"],
            "",
            json!({}),
        )["module"]
            .clone();
        assert!(cleared["pinned_in_use_version_id"].is_null());
        let row = listed(&local);
        assert_eq!(row["latest_resolution"]["version_id"], formal_ids[1]);
        assert_eq!(row["latest_resolution"]["pinned"], false);
    }

    #[test]
    fn local_editor_trio_claims_locks_and_replaces_a_draft_deck() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Editor module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({"language":"en"}),
        );
        let base_of = |saved: &Value| -> Vec<Value> {
            saved["pages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    json!({
                        "reference_id": p["reference_id"],
                        "page_id": p["id"],
                        "content_hash": p["content_hash"],
                    })
                })
                .collect()
        };
        let replace = |local: &LocalStore, deck: &[u8], base: Vec<Value>| {
            dispatch(
                local,
                "POST",
                &["v1", "module-versions", &version_id, "replace-deck"],
                "",
                &json!({
                    "language": "en",
                    "data_base64": b64_encode(deck),
                    "base": base,
                }),
            )
            .expect("replace-deck route is claimed")
        };

        // Empty base: both slides land as new page entities.
        let deck = deck_bytes_multi(&["Alpha", "Beta"]);
        let saved = replace(&local, &deck, Vec::new()).expect("first deck save lands");
        assert_eq!(saved["page_count"], 2);
        assert_eq!(saved["added"], 2);
        assert_eq!(saved["kept"], 0);

        // The editor lock claims under the version's key. A
        // successful claim echoes no holder row: core's
        // claim_edit_lock returns the holder only on
        // contention (the legacy arm answers the identical
        // shape, and the editor's open job reads `holder`
        // only on its contention branch). The standing row
        // is read back from the store instead.
        let claim = call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "edit-lock"],
            "",
            json!({"lock_key": format!("mver:{version_id}")}),
        );
        assert_eq!(claim["claimed"], true);
        assert!(claim["holder"].is_null());
        let lock_key = format!("mver:{version_id}");
        let holder = local
            .store
            .lock()
            .unwrap()
            .edit_lock_holder(&lock_key)
            .unwrap()
            .expect("the claimed lock row stands");
        assert_eq!(holder.lock_key, lock_key);
        assert_eq!(holder.version_id, version_id);

        // A base that does not match the live group refuses
        // the whole save — nothing is written.
        let stale = replace(
            &local,
            &deck_bytes_multi(&["Alpha"]),
            vec![json!({"reference_id":"x","page_id":"y","content_hash":"z"})],
        )
        .expect_err("a stale base must refuse the save");
        assert!(stale.contains("已被其他窗口修改"), "{stale}");

        // Editing one slide's text modifies that page entity in
        // place; the untouched slide is kept byte for byte.
        let edited = deck_bytes_multi(&["Alpha", "Beta II"]);
        let saved2 = replace(&local, &edited, base_of(&saved)).expect("edit save lands");
        assert_eq!(saved2["kept"], 1);
        assert_eq!(saved2["modified"], 1);
        assert_eq!(saved2["pages"][0]["id"], saved["pages"][0]["id"]);
        assert_eq!(saved2["pages"][1]["id"], saved["pages"][1]["id"]);

        // Dropping a slide removes only its reference.
        let saved3 = replace(
            &local,
            &deck_bytes_multi(&["Alpha"]),
            base_of(&saved2),
        )
        .expect("shrinking save lands");
        assert_eq!(saved3["page_count"], 1);
        assert_eq!(saved3["removed"], 1);
        assert_eq!(saved3["pages"][0]["id"], saved["pages"][0]["id"]);

        // Unlock by key identity, then the key claims fresh.
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "edit-unlock"],
            "",
            json!({"lock_key": format!("mver:{version_id}")}),
        );
        let reclaim = call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "edit-lock"],
            "",
            json!({"lock_key": format!("mver:{version_id}")}),
        );
        assert_eq!(reclaim["claimed"], true);

        // Once formal, the version refuses whole-deck saves.
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "formalize"],
            "",
            json!({"increment":"patch"}),
        );
        let refused = replace(&local, &deck, base_of(&saved3))
            .expect_err("a formal version must refuse the deck save");
        assert!(refused.contains("正式版本不能"), "{refused}");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_version_routes_formalize_move_without_changing_identity_and_merge_by_subject() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Lifecycle module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();

        let draft_a = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_b = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        assert_ne!(
            draft_a["id"], draft_b["id"],
            "each new draft must be an independent version object"
        );
        assert_eq!(draft_a["number"], Value::Null);
        assert_eq!(draft_b["number"], Value::Null);

        let formal_a = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_a["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_b = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_b["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        assert_eq!(
            formal_a["id"], draft_a["id"],
            "formalization must preserve the draft identity"
        );
        assert_eq!(formal_b["id"], draft_b["id"]);
        assert_eq!(formal_a["kind"], "formal");

        // A drop that does not change the order is a no-op, not a new
        // formal release. A real move keeps the ID and obtains a new number.
        let before = call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
            .as_array()
            .unwrap()
            .clone();
        let unchanged_order = before.iter().map(|v| v["id"].clone()).collect::<Vec<_>>();
        let no_op = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions", "reorder"],
            "",
            json!({
                "moved_version_id":formal_a["id"],"ordered_version_ids":unchanged_order
            }),
        )["version"]
            .clone();
        assert_eq!(no_op["number"], formal_a["number"]);
        let moved_order = vec![formal_b["id"].clone(), formal_a["id"].clone()];
        let moved = call(&local, "POST", &["v1","modules",module_id,"versions","reorder"], "", json!({
            "moved_version_id":formal_a["id"],"ordered_version_ids":moved_order,"increment":"minor"
        }))["version"].clone();
        assert_eq!(moved["id"], formal_a["id"]);
        assert_ne!(moved["number"], formal_a["number"]);

        // Draft as merge subject consumes a formal source but remains a
        // draft and keeps the subject ID.
        let draft_subject = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_merge = call(
            &local,
            "POST",
            &["v1", "module-versions", "merge"],
            "",
            json!({
                "subject_version_id":draft_subject["id"],"consumed_version_ids":[moved["id"]]
            }),
        )["outcome"]
            .clone();
        assert_eq!(draft_merge["survivor_version_id"], draft_subject["id"]);
        let active_after_draft_merge =
            call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
                .as_array()
                .unwrap()
                .clone();
        let survivor = active_after_draft_merge
            .iter()
            .find(|v| v["id"] == draft_subject["id"])
            .unwrap();
        assert_eq!(survivor["kind"], "draft");
        assert_eq!(survivor["number"], Value::Null);
        assert!(
            !active_after_draft_merge
                .iter()
                .any(|v| v["id"] == moved["id"])
        );

        // Formal as merge subject consumes a draft source but retains its
        // formal number and identity.
        let formal_subject_draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_subject = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                formal_subject_draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"major"
            }),
        )["version"]
            .clone();
        let draft_source = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_number = formal_subject["number"].clone();
        let formal_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
            "subject_version_id":formal_subject["id"],"consumed_version_ids":[draft_source["id"]]
        }))["outcome"].clone();
        assert_eq!(formal_merge["survivor_version_id"], formal_subject["id"]);
        let active_after_formal_merge =
            call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
                .as_array()
                .unwrap()
                .clone();
        let formal_survivor = active_after_formal_merge
            .iter()
            .find(|v| v["id"] == formal_subject["id"])
            .unwrap();
        assert_eq!(formal_survivor["kind"], "formal");
        assert_eq!(formal_survivor["number"], formal_number);

        // Draft + draft keeps the designated draft subject.
        let draft_subject_2 = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_source_2 = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_draft_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
            "subject_version_id":draft_subject_2["id"],"consumed_version_ids":[draft_source_2["id"]]
        }))["outcome"].clone();
        assert_eq!(
            draft_draft_merge["survivor_version_id"],
            draft_subject_2["id"]
        );

        // Formal + formal keeps the designated formal subject and its number.
        let formal_subject_2_draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_source_2_draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_subject_2 = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                formal_subject_2_draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_source_2 = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                formal_source_2_draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_number_2 = formal_subject_2["number"].clone();
        let formal_formal_merge = call(&local, "POST", &["v1","module-versions","merge"], "", json!({
            "subject_version_id":formal_subject_2["id"],"consumed_version_ids":[formal_source_2["id"]]
        }))["outcome"].clone();
        assert_eq!(
            formal_formal_merge["survivor_version_id"],
            formal_subject_2["id"]
        );
        let final_versions =
            call(&local, "GET", &["v1", "modules", module_id], "", json!({}))["versions"]
                .as_array()
                .unwrap()
                .clone();
        let formal_subject_2_after = final_versions
            .iter()
            .find(|v| v["id"] == formal_subject_2["id"])
            .unwrap();
        assert_eq!(formal_subject_2_after["kind"], "formal");
        assert_eq!(formal_subject_2_after["number"], formal_number_2);
        assert!(
            !final_versions
                .iter()
                .any(|v| v["id"] == formal_source_2["id"])
        );

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_merge_route_transfers_versions_as_drafts_and_dissolves_source() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module_a = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Target module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let a_id = module_a["id"].as_str().unwrap();
        let module_b = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Source module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let b_id = module_b["id"].as_str().unwrap();

        // Both modules own a formal 1.0.0 — legal while they are
        // separate modules, and exactly the collision a naive transfer
        // would produce.
        let a_draft = call(
            &local,
            "POST",
            &["v1", "modules", a_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let a_formal = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                a_draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        assert_eq!(a_formal["number"], "1.0.0");
        let b_draft = call(
            &local,
            "POST",
            &["v1", "modules", b_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let b_formal = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                b_draft["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        assert_eq!(b_formal["number"], "1.0.0");
        let b_extra_draft = call(
            &local,
            "POST",
            &["v1", "modules", b_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();

        let outcome = call(
            &local,
            "POST",
            &["v1", "modules", "merge"],
            "",
            json!({
                "source_module_id": b_id, "target_module_id": a_id
            }),
        )["outcome"]
            .clone();
        assert_eq!(outcome["dissolved_module_id"], b_id);
        assert_eq!(outcome["target_module_id"], a_id);
        assert_eq!(outcome["demoted_formal_count"], 1);
        assert_eq!(
            outcome["transferred_version_ids"].as_array().unwrap().len(),
            2
        );

        // The source module is gone.
        let gone = dispatch(&local, "GET", &["v1", "modules", b_id], "", &json!({}))
            .expect("canonical route is claimed");
        assert!(gone.is_err(), "a dissolved module must not be readable");

        // A's own formal version is untouched; B's versions arrived as
        // drafts of A with their numbers surrendered — no collision.
        let a_after = call(&local, "GET", &["v1", "modules", a_id], "", json!({}));
        let versions = a_after["versions"].as_array().unwrap();
        let a_formal_after = versions.iter().find(|v| v["id"] == a_formal["id"]).unwrap();
        assert_eq!(a_formal_after["kind"], "formal");
        assert_eq!(a_formal_after["number"], "1.0.0");
        for transferred in [&b_formal, &b_extra_draft] {
            let row = versions
                .iter()
                .find(|v| v["id"] == transferred["id"])
                .unwrap();
            assert_eq!(row["kind"], "draft");
            assert_eq!(row["number"], Value::Null);
        }

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Line YO: the #30 drop's probe-and-bind wiring through
    /// the dispatch face — the check arm answers eligibility
    /// without writing, the bind arm moves the source formal's
    /// page groups under the target's in-use version, and a
    /// two-formal source is refused with its block code.
    #[test]
    fn local_simple_bind_routes_probe_then_bind() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let make_module = |name: &str| -> String {
            call(&local, "POST", &["v1", "modules"], "", json!({
                    "name": name, "description": "", "group_id": local.default_group_id.clone(), "folder_id": ""
                }))["module"]["id"].as_str().unwrap().to_string()
        };
        let make_formal = |module_id: &str, language: &str, title: &str| -> String {
            let draft = call(
                &local,
                "POST",
                &["v1", "modules", module_id, "versions"],
                "",
                json!({"kind": "draft"}),
            )["version"]
                .clone();
            let draft_id = draft["id"].as_str().unwrap().to_string();
            call(
                &local,
                "POST",
                &["v1", "module-versions", &draft_id, "pages"],
                "",
                json!({"language": language, "content_hash": format!("hash-{title}"), "title": title, "description": ""}),
            );
            let formal = call(
                &local,
                "POST",
                &["v1", "module-versions", &draft_id, "formalize"],
                "",
                json!({"increment": "patch"}),
            )["version"]
                .clone();
            formal["id"].as_str().unwrap().to_string()
        };

        let a_id = make_module("Bind target");
        let a_formal = make_formal(&a_id, "zh", "A zh page");
        let b_id = make_module("Bind source");
        let b_formal = make_formal(&b_id, "en", "B en page");
        // A spare draft rides along on the source.
        call(
            &local,
            "POST",
            &["v1", "modules", &b_id, "versions"],
            "",
            json!({"kind": "draft"}),
        );

        let probe = call(
            &local,
            "POST",
            &["v1", "modules", "simple-bind-check"],
            "",
            json!({"source_module_id": b_id.as_str(), "target_module_id": a_id.as_str()}),
        )["probe"]
            .clone();
        assert_eq!(probe["eligible"], true, "probe: {probe}");
        assert_eq!(probe["anchor_version_id"], a_formal.as_str());
        assert_eq!(probe["source_formal_version_id"], b_formal.as_str());
        assert_eq!(probe["source_languages"], json!(["en"]));
        // The probe wrote nothing: the source still stands.
        let b_check = call(&local, "GET", &["v1", "modules", &b_id], "", json!({}));
        assert_eq!(b_check["versions"].as_array().unwrap().len(), 2);

        let outcome = call(
            &local,
            "POST",
            &["v1", "modules", "merge-simple-bind"],
            "",
            json!({"source_module_id": b_id.as_str(), "target_module_id": a_id.as_str()}),
        )["outcome"]
            .clone();
        assert_eq!(outcome["anchor_version_id"], a_formal.as_str());
        assert_eq!(outcome["source_formal_version_id"], b_formal.as_str());
        assert_eq!(outcome["moved_language_count"], 1);
        assert_eq!(outcome["moved_page_count"], 1);
        assert_eq!(outcome["dissolved_module_id"], b_id.as_str());

        // The anchor now serves the moved en group.
        let en_pages = call(
            &local,
            "GET",
            &["v1", "module-versions", &a_formal, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(en_pages["pages"].as_array().unwrap().len(), 1);
        assert_eq!(en_pages["pages"][0]["title"], "B en page");
        // The source module is gone.
        let gone = dispatch(&local, "GET", &["v1", "modules", &b_id], "", &json!({}))
            .expect("canonical route is claimed");
        assert!(gone.is_err(), "a bound source module must not be readable");

        // A source with two active formals is refused with its
        // block code, and the bind arm rejects it whole.
        let c_id = make_module("Two-formal source");
        make_formal(&c_id, "zh", "C one");
        make_formal(&c_id, "en", "C two");
        let probe = call(
            &local,
            "POST",
            &["v1", "modules", "simple-bind-check"],
            "",
            json!({"source_module_id": c_id.as_str(), "target_module_id": a_id.as_str()}),
        )["probe"]
            .clone();
        assert_eq!(probe["eligible"], false);
        assert_eq!(probe["blocked_code"], "source_formal_not_unique");
        let refused = dispatch(
            &local,
            "POST",
            &["v1", "modules", "merge-simple-bind"],
            "",
            &json!({"source_module_id": c_id.as_str(), "target_module_id": a_id.as_str()}),
        )
        .expect("canonical route is claimed");
        assert!(refused.is_err(), "an ineligible bind must fail whole");
        let c_check = call(&local, "GET", &["v1", "modules", &c_id], "", json!({}));
        assert_eq!(c_check["versions"].as_array().unwrap().len(), 2);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn local_module_and_index_routes_use_the_canonical_model() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Test module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({
                "kind":"draft"
            }),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap();
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "languages"],
            "",
            json!({"language":"en"}),
        );
        let created_page = call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "pages"],
            "",
            json!({
                "language":"en","content_hash":"page-hash","title":"Page 1","description":""
            }),
        )["page"]
            .clone();
        let pages = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(pages["pages"].as_array().unwrap().len(), 1);
        let fallback = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=fr&base_languages=en,zh",
            json!({}),
        );
        assert_eq!(fallback["language"], "en");
        assert_eq!(fallback["fallback"], true);
        let second_version = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({
                "kind":"draft"
            }),
        )["version"]
            .clone();
        let second_id = second_version["id"].as_str().unwrap();
        let shared = call(
            &local,
            "POST",
            &["v1", "module-versions", second_id, "page-references"],
            "",
            json!({
                "language":"en","page_id":created_page["id"]
            }),
        )["page"]
            .clone();
        assert_eq!(
            shared["id"], created_page["id"],
            "page reference must reuse the global entity"
        );
        assert_ne!(
            shared["reference_id"], created_page["reference_id"],
            "each placement has its own identity"
        );

        // Editing through the globally shared page ID changes the
        // single entity observed from every module-version placement.
        call(
            &local,
            "PUT",
            &["v1", "module-pages", created_page["id"].as_str().unwrap()],
            "",
            json!({
                "content_hash":"edited-hash","title":"Edited globally","description":"shared edit"
            }),
        );
        let first_after_edit = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        let second_after_edit = call(
            &local,
            "GET",
            &["v1", "module-versions", second_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(first_after_edit["pages"][0]["title"], "Edited globally");
        assert_eq!(second_after_edit["pages"][0]["title"], "Edited globally");

        // The same entity can occupy different positions in different
        // page groups; changing one group's order cannot reorder another.
        let other_page = call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "pages"],
            "",
            json!({
                "language":"en","content_hash":"other-hash","title":"Other page","description":""
            }),
        )["page"]
            .clone();
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "pages", "reorder"],
            "",
            json!({
                "language":"en","ordered_reference_ids":[other_page["reference_id"],created_page["reference_id"]]
            }),
        );
        let first_after_reorder = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        let second_after_reorder = call(
            &local,
            "GET",
            &["v1", "module-versions", second_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(first_after_reorder["pages"][0]["id"], other_page["id"]);
        assert_eq!(second_after_reorder["pages"][0]["id"], created_page["id"]);

        call(
            &local,
            "DELETE",
            &[
                "v1",
                "module-page-references",
                shared["reference_id"].as_str().unwrap(),
            ],
            "",
            json!({}),
        );
        // The first version's group holds TWO pages at this point: the
        // shared page (its own reference) and the other page appended
        // above. Deleting the second version's placement removes only
        // that one reference (handover §7.2), so both pages of the first
        // group must survive — the expected count is 2, not 1.
        assert_eq!(
            call(
                &local,
                "GET",
                &["v1", "module-versions", version_id, "pages"],
                "language=en",
                json!({})
            )["pages"]
                .as_array()
                .unwrap()
                .len(),
            2,
            "deleting one placement must not delete another reference to the shared page"
        );
        assert_eq!(
            call(
                &local,
                "GET",
                &["v1", "module-versions", second_id, "pages"],
                "language=en",
                json!({})
            )["pages"]
                .as_array()
                .unwrap()
                .len(),
            0
        );

        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Test index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap();
        let commit = call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[{
                    "version_id":version_id,"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"
                }]
            }),
        );
        assert_eq!(commit["entries"].as_array().unwrap().len(), 1);
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head["entries"].as_array().unwrap().len(), 1);
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn g3_new_index_flow_is_answered_locally_end_to_end() {
        // Line G3 (ruling 2026-12-06 11:00): a new index is
        // born in the LOCAL library only. This drives the
        // exact call sequence the build session's finish
        // runs (the retired one-step create dialog ran the
        // same shared write path) — module reads, the create (name + folder
        // landing, no group, no scope), the first commit
        // with the picked entries — through the call_work
        // seat: every call must be Answered by the local
        // dispatcher, which is the mechanical proof that no
        // organization request is emitted anywhere in the
        // flow (call_work falls through to REST only on
        // NotHeld / NoRoute).
        let root = root();
        let local = LocalStore::open(&root).unwrap();

        // Fixture: one module with two formals (1.0.0 and
        // the newer one), each carrying a zh group.
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"G3 module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let mut formal_ids: Vec<String> = Vec::new();
        for hash in ["g3-p1", "g3-p2"] {
            let draft = call(
                &local,
                "POST",
                &["v1", "modules", module_id, "versions"],
                "",
                json!({"kind":"draft"}),
            )["version"]
                .clone();
            let draft_id = draft["id"].as_str().unwrap();
            call(
                &local,
                "POST",
                &["v1", "module-versions", draft_id, "languages"],
                "",
                json!({"language":"zh"}),
            );
            call(
                &local,
                "POST",
                &["v1", "module-versions", draft_id, "pages"],
                "",
                json!({
                    "language":"zh","content_hash":hash,"title":"Page","description":""
                }),
            );
            let formal = call(
                &local,
                "POST",
                &["v1", "module-versions", draft_id, "formalize"],
                "",
                json!({"increment":"patch"}),
            )["version"]
                .clone();
            formal_ids.push(formal["id"].as_str().unwrap().to_string());
        }
        let (v_old, v_new) = (formal_ids[0].clone(), formal_ids[1].clone());

        // The dialog's reads are local answers too.
        let modules = call_work_seat(&local, "GET", "/v1/modules", json!({}))
            .expect("module list is a local answer");
        assert!(
            modules["modules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == module_id)
        );
        call_work_seat(
            &local,
            "GET",
            &format!("/v1/modules/{module_id}"),
            json!({}),
        )
        .expect("module detail is a local answer");

        // The create: the face's body — name + folder
        // landing, no group_id, no scope (ruling 2026-12-06
        // 11:00).
        let created = call_work_seat(
            &local,
            "POST",
            "/v1/module-indexes",
            json!({
                "name": "G3 验收索引", "folder_id": "g3-folder"
            }),
        )
        .expect("the create is answered locally");
        let index = created["index"].clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        assert_eq!(index["folder_id"], "g3-folder");
        assert!(
            index.get("scope").is_none(),
            "a canonical index carries no scope"
        );

        // The first commit: the dialog's picks — the
        // module's latest slot plus a fixed slot on the
        // older formal, in canonical_pick_entry's row shape.
        let commit_path = format!("/v1/module-indexes/{index_id}/branches/main/commits");
        call_work_seat(&local, "POST", &commit_path, json!({
            "message": "创建索引",
            "entries": [
                { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" },
                { "version_id": v_old, "language": "zh", "policy_json": "{\"mode\":\"locked\"}", "entry_json": "{}" }
            ]
        })).expect("the first commit is answered locally");

        // DB final state: the index stands in the local
        // library with both entries on its head.
        let head = call_work_seat(
            &local,
            "GET",
            &format!("/v1/module-indexes/{index_id}/branches/main"),
            json!({}),
        )
        .expect("the head read is a local answer");
        let stored = head["stored_entries"].as_array().unwrap();
        assert_eq!(stored.len(), 2);
        assert!(
            stored
                .iter()
                .any(|e| e["version_id"] == v_new && e["policy_json"] == "{\"mode\":\"latest\"}")
        );
        assert!(
            stored
                .iter()
                .any(|e| e["version_id"] == v_old && e["policy_json"] == "{\"mode\":\"locked\"}")
        );
        let listed = local.store.lock().unwrap().list_module_indexes().unwrap();
        let mine: Vec<_> = listed
            .iter()
            .filter(|ix| ix.name == "G3 验收索引")
            .collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].folder_id, "g3-folder");

        // A slot collision inside one commit fails the
        // WHOLE order at the same seat (rulings 2026-12-06
        // 02:15/02:19): two fresh rows claiming the module's
        // latest slot are refused, and the head does not
        // move.
        let clash = call_work_seat(
            &local,
            "POST",
            &commit_path,
            json!({
                "message": "撞槽",
                "entries": [
                    { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" },
                    { "version_id": v_new, "language": "zh", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}" }
                ]
            }),
        );
        assert!(
            clash.is_err(),
            "a duplicate slot must refuse the whole commit"
        );
        let head_after = call_work_seat(
            &local,
            "GET",
            &format!("/v1/module-indexes/{index_id}/branches/main"),
            json!({}),
        )
        .expect("the head read is a local answer");
        assert_eq!(head_after["stored_entries"].as_array().unwrap().len(), 2);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pages_read_falls_back_by_the_persisted_base_language_order() {
        // T21 end to end (handover §3.3): with no `base_languages`
        // query override, the pages route resolves through the
        // persisted global base-language setting — the same
        // `base_languages` store the settings card writes.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Fallback module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({
                "kind":"draft"
            }),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap();
        // The version carries Chinese and Japanese content only.
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "languages"],
            "",
            json!({"language":"ja"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "pages"],
            "",
            json!({
                "language":"zh","content_hash":"zh-hash","title":"Chinese page","description":""
            }),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", version_id, "pages"],
            "",
            json!({
                "language":"ja","content_hash":"ja-hash","title":"Japanese page","description":""
            }),
        );

        // Persisted base order [zh, ja]: an English request falls
        // back to Chinese through the setting alone.
        local
            .store
            .lock()
            .unwrap()
            .set_base_lang_order(&["zh".to_string(), "ja".to_string()])
            .unwrap();
        let fell_back = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(fell_back["language"], "zh");
        assert_eq!(fell_back["fallback"], true);
        assert_eq!(fell_back["pages"].as_array().unwrap().len(), 1);
        assert_eq!(fell_back["pages"][0]["title"], "Chinese page");
        // Fallback is a read: it must not create an English group.
        let languages = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "languages"],
            "",
            json!({}),
        );
        assert_eq!(
            languages["languages"].as_array().unwrap().len(),
            2,
            "fallback must not create the requested language"
        );

        // Reordering the persisted setting retargets the fallback.
        local
            .store
            .lock()
            .unwrap()
            .set_base_lang_order(&["ja".to_string(), "zh".to_string()])
            .unwrap();
        let reordered = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(reordered["language"], "ja");
        assert_eq!(reordered["fallback"], true);
        assert_eq!(reordered["pages"][0]["title"], "Japanese page");

        // A language the version actually has is used directly,
        // with no fallback, whatever the setting says.
        let direct = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=ja",
            json!({}),
        );
        assert_eq!(direct["language"], "ja");
        assert_eq!(direct["fallback"], false);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn index_branch_read_reports_entries_in_the_requested_language() {
        // Line L2 / audit G-07 at the seam the #20.1.1 face
        // consumes: the branch read's resolved entries report
        // the language the presentation lands in for the
        // requested language -- for a FIXED entry too (before
        // line L2 a fixed entry reported its stored language
        // verbatim, so an English read of a Chinese-stored pin
        // still claimed Chinese while its pages were English).
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Entry language module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap();
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "languages"],
            "",
            json!({"language":"en"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "pages"],
            "",
            json!({
                "language":"zh","content_hash":"zh-hash","title":"Chinese page","description":""
            }),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "pages"],
            "",
            json!({
                "language":"en","content_hash":"en-hash","title":"English page","description":""
            }),
        );
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", draft_id, "formalize"],
            "",
            json!({"increment":"patch"}),
        )["version"]
            .clone();
        let formal_id = formal["id"].as_str().unwrap();
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Entry language index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap();
        // A fixed entry stored against Chinese.
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"pin","entries":[{
                    "version_id":formal_id,"language":"zh","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"
                }]
            }),
        );
        // An English read reports the pinned version's English
        // landing, not the stored Chinese; the stored half of
        // the response keeps the stored truth verbatim.
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "language=en",
            json!({}),
        );
        assert_eq!(head["entries"][0]["language"], "en");
        assert_eq!(head["stored_entries"][0]["language"], "zh");
        // A Chinese read reports Chinese.
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "language=zh",
            json!({}),
        );
        assert_eq!(head["entries"][0]["language"], "zh");
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_index_reads_resolve_latest_and_consumed_versions() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Resolution module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();

        let draft_a = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_b = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_a = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_a["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_b = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_b["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        assert_eq!(formal_a["number"], "1.0.0");
        assert_eq!(formal_b["number"], "1.0.1");
        for version in [&formal_a, &formal_b] {
            call(
                &local,
                "POST",
                &[
                    "v1",
                    "module-versions",
                    version["id"].as_str().unwrap(),
                    "languages",
                ],
                "",
                json!({"language":"en"}),
            );
        }

        // The follow-latest entry and the locked entry live in
        // two indexes over the same module (a fixture shape from
        // line O's one-entry-per-module era, kept as-is); the
        // resolution behavior under test is unchanged.
        let index_latest = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Resolution index (latest)","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_latest_id = index_latest["id"].as_str().unwrap().to_string();
        let index_locked = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Resolution index (locked)","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_locked_id = index_locked["id"].as_str().unwrap().to_string();
        let commit_latest = call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                &index_latest_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[
                    {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
                ]
            }),
        );
        let commit_latest_id = commit_latest["commit"]["id"].as_str().unwrap().to_string();
        let commit_locked = call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                &index_locked_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[
                    {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
                ]
            }),
        );
        let commit_locked_id = commit_locked["commit"]["id"].as_str().unwrap().to_string();

        // Follow-latest resolves to the greatest active formal number
        // (1.0.1); the locked entry still points at its own version.
        let head_latest = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_latest_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head_latest["entries"][0]["version_id"], formal_b["id"]);
        let head_locked = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_locked_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head_locked["entries"][0]["version_id"], formal_b["id"]);

        // Consume 1.0.1 into the 1.0.0 subject. Both indexes' branch
        // heads and historical commits now resolve every entry to the
        // survivor through the API; no stored reference is left
        // unresolvable.
        call(
            &local,
            "POST",
            &["v1", "module-versions", "merge"],
            "",
            json!({
                "subject_version_id":formal_a["id"],"consumed_version_ids":[formal_b["id"]]
            }),
        );
        for (index_id, commit_id) in [
            (&index_latest_id, &commit_latest_id),
            (&index_locked_id, &commit_locked_id),
        ] {
            let head_after = call(
                &local,
                "GET",
                &["v1", "module-indexes", index_id, "branches", "main"],
                "",
                json!({}),
            );
            assert_eq!(head_after["entries"][0]["version_id"], formal_a["id"]);
            let historical = call(
                &local,
                "GET",
                &["v1", "module-indexes", index_id, "commits", commit_id],
                "",
                json!({}),
            );
            assert_eq!(historical["entries"][0]["version_id"], formal_a["id"]);
        }

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_index_commit_enforces_version_slots_and_stamps_entry_ids() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Uniqueness module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();

        let draft_a = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_b = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_a = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_a["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_b = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_b["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        for version in [&formal_a, &formal_b] {
            call(
                &local,
                "POST",
                &[
                    "v1",
                    "module-versions",
                    version["id"].as_str().unwrap(),
                    "languages",
                ],
                "",
                json!({"language":"en"}),
            );
        }

        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Uniqueness index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();

        // Entry uniqueness is per version slot (rulings
        // 2026-12-06 02:15/02:19, superseding line O's
        // one-entry-per-module rule and this test's former
        // shape): a follow-latest entry and a fixed entry of
        // the same module occupy different slots, so the very
        // commit the old rule rejected now lands — both
        // entries come back with distinct stable entry IDs
        // stamped into their payloads.
        let commit = call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                &index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[
                    {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"},
                    {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
                ]
            }),
        );
        assert_eq!(commit["entries"].as_array().unwrap().len(), 2);
        let mut stamped_ids = Vec::new();
        for entry in commit["entries"].as_array().unwrap() {
            let payload: Value =
                serde_json::from_str(entry["entry_json"].as_str().unwrap()).unwrap();
            let entry_id = payload["entry_id"]
                .as_str()
                .expect("entry_id stamped at commit");
            assert!(!entry_id.is_empty());
            stamped_ids.push(entry_id.to_string());
        }
        assert_ne!(
            stamped_ids[0], stamped_ids[1],
            "each entry is born with its own ID"
        );

        // Same-slot duplicates are still rejected whole, with
        // the module and the slot identified in the error:
        // the same version pinned twice...
        let rejected = dispatch(&local, "POST", &["v1","module-indexes",&index_id,"branches","main","commits"], "", &json!({
            "message":"dup-fixed","entries":[
                {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"},
                {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"}
            ]
        })).expect("canonical route is claimed");
        let err = rejected.expect_err("duplicate fixed slot must be rejected");
        assert!(err.contains(&module_id), "{err}");
        assert!(err.contains(formal_a["id"].as_str().unwrap()), "{err}");
        assert!(err.contains("more than once"), "{err}");
        // ...and a second follow-latest entry for the module.
        let rejected = dispatch(&local, "POST", &["v1","module-indexes",&index_id,"branches","main","commits"], "", &json!({
            "message":"dup-latest","entries":[
                {"version_id":formal_a["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"},
                {"version_id":formal_b["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
            ]
        })).expect("canonical route is claimed");
        let err = rejected.expect_err("duplicate latest slot must be rejected");
        assert!(err.contains(&module_id), "{err}");
        assert!(err.contains("more than one"), "{err}");

        // Both rejections left the head exactly as it was.
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head["entries"].as_array().unwrap().len(), 2);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_index_compare_reports_the_diff_between_two_commits() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Compare module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"].clone();
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", draft["id"].as_str().unwrap(), "formalize"],
            "",
            json!({"increment":"patch"}),
        )["version"].clone();
        call(
            &local,
            "POST",
            &["v1", "module-versions", formal["id"].as_str().unwrap(), "languages"],
            "",
            json!({"language":"en"}),
        );
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({"name":"Compare index","group_id":local.default_group_id,"folder_id":""}),
        )["index"].clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        let first = call(
            &local,
            "POST",
            &["v1", "module-indexes", &index_id, "branches", "main", "commits"],
            "",
            json!({"message":"first","entries":[
                {"version_id":formal["id"],"language":"en","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
            ]}),
        );
        let first_id = first["commit"]["id"].as_str().unwrap().to_string();
        // Second commit: the same entry re-committed as fixed —
        // one slot change, nothing else.
        let stored_entry = first["entries"][0].clone();
        let second = call(
            &local,
            "POST",
            &["v1", "module-indexes", &index_id, "branches", "main", "commits"],
            "",
            json!({"message":"second","entries":[
                {"version_id":formal["id"],"language":"en","policy_json":"{\"mode\":\"locked\"}","entry_json":stored_entry["entry_json"]}
            ]}),
        );
        let second_id = second["commit"]["id"].as_str().unwrap().to_string();
        let compared = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "compare"],
            &format!("from={first_id}&to={second_id}"),
            json!({}),
        );
        let diff = &compared["diff"];
        assert_eq!(diff["from_commit_id"], first_id);
        assert_eq!(diff["to_commit_id"], second_id);
        assert_eq!(diff["added"].as_array().unwrap().len(), 0);
        assert_eq!(diff["removed"].as_array().unwrap().len(), 0);
        assert_eq!(diff["moved"].as_array().unwrap().len(), 0);
        let slot_changes = diff["slot_changes"].as_array().unwrap();
        assert_eq!(slot_changes.len(), 1);
        assert_eq!(slot_changes[0]["from_latest"], true);
        assert_eq!(slot_changes[0]["to_latest"], false);
        // A missing half of the pair is an error, not an
        // empty diff.
        let rejected = dispatch(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "compare"],
            &format!("from={first_id}"),
            &json!({}),
        );
        assert!(matches!(rejected, Some(Err(_))));

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_index_update_carries_note_and_delete_removes_the_index() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Managed index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        assert_eq!(index["note"], "", "a fresh index carries an empty note");

        // Rename + move + note in one PUT (line DF4, gap G4);
        // the response and the list read both carry the whole
        // record afterwards.
        let updated = call(
            &local,
            "PUT",
            &["v1", "module-indexes", index_id.as_str()],
            "",
            json!({
                "name":"Managed index II","folder_id":"folder-9","note":"墙面备注"
            }),
        )["index"]
            .clone();
        assert_eq!(updated["name"], "Managed index II");
        assert_eq!(updated["folder_id"], "folder-9");
        assert_eq!(updated["note"], "墙面备注");
        let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
        assert_eq!(listed["indexes"][0]["note"], "墙面备注");

        // DELETE removes the index outright: reads then fail,
        // the list is empty, and a second delete errors rather
        // than silently succeeding.
        call(
            &local,
            "DELETE",
            &["v1", "module-indexes", index_id.as_str()],
            "",
            json!({}),
        );
        let after = dispatch(
            &local,
            "GET",
            &["v1", "module-indexes", index_id.as_str()],
            "",
            &json!({}),
        )
        .expect("canonical route is claimed");
        assert!(after.is_err(), "a deleted index no longer reads");
        let listed = call(&local, "GET", &["v1", "module-indexes"], "", json!({}));
        assert_eq!(listed["indexes"].as_array().unwrap().len(), 0);
        let again = dispatch(
            &local,
            "DELETE",
            &["v1", "module-indexes", index_id.as_str()],
            "",
            &json!({}),
        )
        .expect("canonical route is claimed");
        assert!(again.is_err(), "deleting a missing index errors");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_index_reads_resolve_latest_per_requested_language() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Per-language module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();

        let draft_a = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_b = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let formal_a = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_a["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        let formal_b = call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                draft_b["id"].as_str().unwrap(),
                "formalize",
            ],
            "",
            json!({
                "increment":"patch"
            }),
        )["version"]
            .clone();
        assert_eq!(formal_a["number"], "1.0.0");
        assert_eq!(formal_b["number"], "1.0.1");
        // 1.0.0 carries Chinese and English; the newer 1.0.1 is
        // Chinese only.
        for language in ["zh", "en"] {
            call(
                &local,
                "POST",
                &[
                    "v1",
                    "module-versions",
                    formal_a["id"].as_str().unwrap(),
                    "languages",
                ],
                "",
                json!({"language":language}),
            );
        }
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-versions",
                formal_b["id"].as_str().unwrap(),
                "languages",
            ],
            "",
            json!({"language":"zh"}),
        );

        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Per-language index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap();
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[
                    {"version_id":formal_a["id"],"language":"zh","policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"}
                ]
            }),
        );

        // No requested language: the entry's stored language (zh)
        // rules, and the Chinese latest is the newer 1.0.1.
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "",
            json!({}),
        );
        assert_eq!(head["entries"][0]["version_id"], formal_b["id"]);
        assert_eq!(head["entries"][0]["language"], "zh");
        // An explicit English read resolves per language instead:
        // the English latest is still 1.0.0, its only carrier.
        let head_en = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id, "branches", "main"],
            "language=en",
            json!({}),
        );
        assert_eq!(head_en["entries"][0]["version_id"], formal_a["id"]);
        assert_eq!(head_en["entries"][0]["language"], "en");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_wall_list_reads_canonical_modules_with_per_language_latest() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        // One module whose formal version carries a Chinese page
        // group with one page, and a second module holding only a
        // draft: the #30 wall list must present the first by its
        // per-language latest formal and the second as draft-only.
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Wall module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "pages"],
            "",
            json!({
                "language":"zh","content_hash":"wall-hash","title":"Wall page","description":""
            }),
        );
        let formal = call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "formalize"],
            "",
            json!({"increment":"patch"}),
        )["version"]
            .clone();
        assert_eq!(formal["number"], "1.0.0");

        let other = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Draft only","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let other_id = other["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "modules", &other_id, "versions"],
            "",
            json!({"kind":"draft"}),
        );

        // A draft-only module carrying pages — the shape a
        // canonical import lands (line UH): two drafts, the
        // older holding one Chinese page, the newer two. The
        // wall list must lend the card the newest draft as its
        // display cover while `latest_resolution` stays null.
        let imported = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Imported draft","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let imported_id = imported["id"].as_str().unwrap().to_string();
        let mut newest_imported_draft = String::new();
        for (hash, pages) in [("import-old", 1usize), ("import-new", 2usize)] {
            let d = call(
                &local,
                "POST",
                &["v1", "modules", &imported_id, "versions"],
                "",
                json!({"kind":"draft"}),
            )["version"]
                .clone();
            let d_id = d["id"].as_str().unwrap().to_string();
            call(
                &local,
                "POST",
                &["v1", "module-versions", &d_id, "languages"],
                "",
                json!({"language":"zh"}),
            );
            for n in 0..pages {
                call(
                    &local,
                    "POST",
                    &["v1", "module-versions", &d_id, "pages"],
                    "",
                    json!({
                        "language":"zh","content_hash":format!("{hash}-{n}"),"title":"Imported page","description":""
                    }),
                );
            }
            if hash == "import-new" {
                newest_imported_draft = d_id;
            }
        }

        // Without a language the payload stays the bare records.
        let bare = call(&local, "GET", &["v1", "modules"], "", json!({}));
        let bare_row = bare["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == module["id"])
            .unwrap();
        assert!(bare_row.get("latest_resolution").is_none());

        let list = call(&local, "GET", &["v1", "modules"], "language=zh", json!({}));
        let modules = list["modules"].as_array().unwrap();
        assert_eq!(modules.len(), 3);
        let row = modules.iter().find(|m| m["id"] == module["id"]).unwrap();
        assert_eq!(row["formal_count"], 1);
        assert_eq!(row["draft_count"], 0);
        let res = &row["latest_resolution"];
        assert_eq!(res["version_id"], formal["id"]);
        assert_eq!(res["number"], "1.0.0");
        assert_eq!(res["language"], "zh");
        assert_eq!(res["fell_back"], false);
        assert_eq!(res["page_count"], 1);
        // A module with a formal resolution never lends a
        // draft cover (line UH).
        assert_eq!(row["draft_cover"], Value::Null);
        // The 修订语言 gate (ruling 2026-12-06 23:35): one
        // version wearing one language group arms the item
        // and names both.
        assert_eq!(row["language_revision"]["version_id"], formal["id"]);
        assert_eq!(row["language_revision"]["language"], "zh");
        let other_row = modules.iter().find(|m| m["id"] == other["id"]).unwrap();
        assert_eq!(other_row["latest_resolution"], Value::Null);
        assert_eq!(other_row["formal_count"], 0);
        assert_eq!(other_row["draft_count"], 1);
        // One version but no language group at all: no set
        // to revise, the gate stays closed.
        assert_eq!(other_row["language_revision"], Value::Null);
        // A draft with no language group at all has nothing
        // to lend: the cover stays null and the card keeps
        // its text-only summary.
        assert_eq!(other_row["draft_cover"], Value::Null);
        let imported_row = modules.iter().find(|m| m["id"] == imported["id"]).unwrap();
        assert_eq!(imported_row["latest_resolution"], Value::Null);
        assert_eq!(imported_row["formal_count"], 0);
        assert_eq!(imported_row["draft_count"], 2);
        // Two versions: the gate stays closed however few
        // languages each one wears.
        assert_eq!(imported_row["language_revision"], Value::Null);
        let cover = &imported_row["draft_cover"];
        assert_eq!(cover["version_id"].as_str().unwrap(), newest_imported_draft);
        assert_eq!(cover["language"], "zh");
        assert_eq!(cover["fell_back"], false);
        assert_eq!(cover["page_count"], 2);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_revise_language_route_renames_the_only_group() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Revise","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({"language":"zh"}),
        );
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "pages"],
            "",
            json!({
                "language":"zh","content_hash":"revise-0","title":"Page","description":""
            }),
        );

        let revised = call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "revise-language"],
            "",
            json!({"language":"en"}),
        );
        assert_eq!(revised["language"]["language"], "en");
        assert_eq!(revised["language"]["version_id"], version_id);
        let languages = call(
            &local,
            "GET",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({}),
        );
        assert_eq!(languages["languages"].as_array().unwrap().len(), 1);
        assert_eq!(languages["languages"][0]["language"], "en");
        // The page followed its group to the new language.
        let pages = call(
            &local,
            "GET",
            &["v1", "module-versions", &version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(pages["pages"].as_array().unwrap().len(), 1);

        // The wall payload's gate follows the rename.
        let list = call(&local, "GET", &["v1", "modules"], "language=en", json!({}));
        let row = list["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == module["id"])
            .unwrap();
        assert_eq!(row["language_revision"]["language"], "en");

        // A second language group closes the gate at the
        // route too — the core re-validates, not the payload.
        call(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({"language":"ja"}),
        );
        let refused = dispatch(
            &local,
            "POST",
            &["v1", "module-versions", &version_id, "revise-language"],
            "",
            &json!({"language":"ko"}),
        )
        .expect("revise-language route is claimed");
        assert!(refused.is_err());

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_wall_drop_in_creates_a_fresh_module_and_formal_every_time() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        // The #30 wall's drop-in path (line Q): one new module per
        // dropped file, then one canonical import per module.
        // Neither step deduplicates — the same module name and the
        // same deck bytes land twice as two independent modules,
        // and a second import into one module is a second
        // independent formal version (handover section 10, T24/T25
        // shape at the route the drop handler drives).
        let deck = deck_bytes_multi(&["第一页", "第二页"]);
        let encoded = b64_encode(&deck);
        let mut module_ids = Vec::new();
        for _ in 0..2 {
            let module = call(&local, "POST", &["v1","modules"], "", json!({
                "name":"季度汇报","description":"","group_id":local.default_group_id.clone(),"folder_id":""
            }))["module"].clone();
            module_ids.push(module["id"].as_str().unwrap().to_string());
        }
        assert_ne!(module_ids[0], module_ids[1]);
        for module_id in &module_ids {
            let imported = call(
                &local,
                "POST",
                &["v1", "modules", module_id, "import-pptx"],
                "",
                json!({
                    "filename":"季度汇报.pptx","data_base64":encoded
                }),
            );
            assert_eq!(imported["page_count"], 2);
            assert_eq!(imported["version"]["kind"], "formal");
        }
        let first = module_ids[0].as_str();
        let again = call(
            &local,
            "POST",
            &["v1", "modules", first, "import-pptx"],
            "",
            json!({
                "filename":"季度汇报.pptx","data_base64":encoded
            }),
        );
        assert_eq!(again["version"]["kind"], "formal");
        let detail = call(&local, "GET", &["v1", "modules", first], "", json!({}));
        let formals = detail["versions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["kind"] == "formal")
            .count();
        assert_eq!(formals, 2);
        let second = module_ids[1].as_str();
        let detail_b = call(&local, "GET", &["v1", "modules", second], "", json!({}));
        assert_eq!(detail_b["versions"].as_array().unwrap().len(), 1);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn canonical_thumb_channel_resolves_renders_and_invalidates_on_edit() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Thumb module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let deck = deck_bytes_multi(&["封面页", "第二页"]);
        let encoded = b64_encode(&deck);
        let imported = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "import-pptx"],
            "",
            json!({
                "filename":"封面.pptx","data_base64":encoded
            }),
        );
        assert_eq!(imported["page_count"], 2);
        let version_id = imported["version"]["id"].as_str().unwrap().to_string();

        // The version's own language, read off the languages
        // route — every resolution below is pinned against it.
        let languages = call(
            &local,
            "GET",
            &["v1", "module-versions", &version_id, "languages"],
            "",
            json!({}),
        );
        let own_lang = languages["languages"][0]["language"]
            .as_str()
            .unwrap()
            .to_string();

        // Resolution: an exact-language request lands on the
        // first page; with the base order pinned to that
        // language, an absent language and the bare preference
        // default fall back onto the same group — the unified
        // chain, never the legacy version tables.
        let (page_id, language, hash) = local
            .module_version_page(&version_id, 0, Some(&own_lang))
            .expect("the imported version resolves its cover page");
        assert_eq!(language, own_lang);
        assert!(!page_id.is_empty());
        assert!(!hash.is_empty());
        {
            let store = local.store.lock().unwrap();
            store
                .set_base_lang_order(std::slice::from_ref(&own_lang))
                .unwrap();
        }
        let fell_back = local
            .module_version_page(&version_id, 0, Some("fr"))
            .expect("an absent language falls back through the base order");
        assert_eq!(fell_back, (page_id.clone(), own_lang.clone(), hash.clone()));
        let defaulted = local
            .module_version_page(&version_id, 0, None)
            .expect("the preference default resolves through the same chain");
        assert_eq!(defaulted.0, page_id);
        // Unknown ids and out-of-range pages resolve nothing.
        assert!(local.module_version_page("mv-missing", 0, None).is_none());
        assert!(local.module_version_page(&version_id, 9, None).is_none());

        // Render: the channel produces a real PNG, a second
        // read returns the same bytes (disk-cache hit), and
        // the dispatch arm serves those very bytes.
        let png = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
            .expect("the canonical thumb renders");
        assert!(
            png.starts_with(&[0x89, b'P', b'N', b'G']),
            "the thumb is a PNG"
        );
        let cached = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
            .expect("the cached thumb reads back");
        assert_eq!(cached, png);
        let served = call(
            &local,
            "GET",
            &["v1", "module-versions", &version_id, "thumb"],
            "",
            json!({}),
        );
        let served_bytes = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            served["image_base64"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(served_bytes, png);
        // local_thumb — the in-process leg App::thumb walks —
        // answers the canonical id through the same channel.
        let via_thumb = crate::local_render::local_thumb(&local, &version_id, 0)
            .expect("local_thumb answers a canonical cover id");
        assert_eq!(via_thumb, png);
        // The arm answers an unknown version with an honest
        // local not_found, never a fallthrough.
        let miss = dispatch(
            &local,
            "GET",
            &["v1", "module-versions", "mv-missing", "thumb"],
            "",
            &json!({}),
        )
        .expect("the thumb route is claimed");
        assert!(miss.unwrap_err().contains("not_found"));

        // A content edit moves the page's content hash: the
        // resolution reports the new hash and the render
        // publishes under the new cache key instead of
        // serving stale pixels.
        let edited = deck_bytes_multi(&["改过的封面"]);
        let edited_b64 = b64_encode(&edited);
        call(
            &local,
            "PUT",
            &["v1", "module-pages", &page_id],
            "",
            json!({
                "data_base64": edited_b64, "fingerprint": "", "title": "", "description": ""
            }),
        );
        let (_, _, new_hash) = local
            .module_version_page(&version_id, 0, Some(&own_lang))
            .expect("the edited page still resolves");
        assert_ne!(new_hash, hash);
        let rendered = crate::local_render::module_page_thumb(&local, &version_id, 0, None)
            .expect("the edited page re-renders");
        assert!(rendered.starts_with(&[0x89, b'P', b'N', b'G']));
        let new_key = format!("mvthumb-{version_id}-{own_lang}-{page_id}-{new_hash}");
        let new_file = qimu_render::epoch_dir(&local.thumb_cache_dir(&new_key)).join("0.png");
        assert!(
            new_file.exists(),
            "the re-render published under the new content key"
        );

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_import_open_and_planned_commit_land_one_formal_version_per_block() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"计划导入","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
        let encoded = b64_encode(&deck);

        // Open: nothing is written, the default plan for a
        // sectionless deck is a single whole-deck block, and
        // no page is known yet.
        let opened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,"language":"zh"
            }),
        );
        assert_eq!(opened["plan"].as_array().unwrap().len(), 1);
        assert_eq!(opened["plan"][0]["pages"].as_array().unwrap().len(), 3);
        assert_eq!(opened["opened"]["known_pages"], 0);
        let detail = call(
            &local,
            "GET",
            &["v1", "modules", module_id.as_str()],
            "",
            json!({}),
        );
        assert_eq!(
            detail["versions"].as_array().unwrap().len(),
            0,
            "open writes nothing"
        );

        // The caller splits the plan by hand (the propose
        // shape) and commits it: one formal version per block
        // (line UJ — imports are born formal, each block
        // taking the module's next formal number).
        let plan = json!([
            {"name":"上半","pages":[0,1],"form":null,"lang":null},
            {"name":"下半","pages":[2],"form":null,"lang":null}
        ]);
        let landed = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "import-pptx"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,
                "opened":opened["opened"].clone(),"plan":plan
            }),
        );
        assert_eq!(landed["page_count"], 3);
        let versions = landed["versions"].as_array().unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0]["page_count"], 2);
        assert_eq!(versions[1]["page_count"], 1);
        assert_eq!(versions[0]["version"]["kind"], "formal");
        assert_eq!(versions[0]["version"]["number"], "1.0.0");
        assert_eq!(versions[1]["version"]["kind"], "formal");
        assert_eq!(versions[1]["version"]["number"], "1.1.0");
        let detail = call(
            &local,
            "GET",
            &["v1", "modules", module_id.as_str()],
            "",
            json!({}),
        );
        assert_eq!(detail["versions"].as_array().unwrap().len(), 2);

        // Reopening the same deck now reports every page known.
        let reopened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,"language":"zh"
            }),
        );
        assert_eq!(reopened["opened"]["known_pages"], 3);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_import_commit_new_creates_a_module_per_block() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
        let encoded = b64_encode(&deck);
        let opened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,"language":"zh"
            }),
        );
        let plan = json!([
            {"name":"上半","pages":[0,1],"form":null,"lang":null},
            {"name":"下半","pages":[2],"form":null,"lang":null}
        ]);
        let landed = call(
            &local,
            "POST",
            &["v1", "module-imports", "commit"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,
                "opened":opened["opened"].clone(),"plan":plan,
                "group_id":local.default_group_id.clone(),"folder_id":""
            }),
        );
        assert_eq!(landed["page_count"], 3);
        let modules = landed["modules"].as_array().unwrap();
        assert_eq!(modules.len(), 2, "one new module per block");
        assert_eq!(modules[0]["module"]["name"], "上半");
        assert_eq!(modules[1]["module"]["name"], "下半");
        assert_eq!(modules[0]["page_count"], 2);
        assert_eq!(modules[1]["page_count"], 1);
        let listed = call(&local, "GET", &["v1", "modules"], "", json!({}));
        assert_eq!(listed["modules"].as_array().unwrap().len(), 2);

        // Line UJ: each new module's imported version is
        // formal from birth with the first formal number,
        // and the list read's latest_resolution resolves it
        // immediately — an imported module never needs the
        // draft-cover fallback.
        assert_eq!(modules[0]["version"]["kind"], "formal");
        assert_eq!(modules[0]["version"]["number"], "1.0.0");
        assert_eq!(modules[1]["version"]["kind"], "formal");
        assert_eq!(modules[1]["version"]["number"], "1.0.0");
        let enriched = call(&local, "GET", &["v1", "modules"], "language=zh", json!({}));
        let enriched = enriched["modules"].as_array().unwrap();
        assert_eq!(enriched.len(), 2);
        for landed_module in modules {
            let entry = enriched
                .iter()
                .find(|e| e["id"] == landed_module["module"]["id"])
                .expect("the imported module is listed");
            assert_eq!(
                entry["latest_resolution"]["version_id"],
                landed_module["version"]["id"]
            );
            assert_eq!(entry["latest_resolution"]["number"], "1.0.0");
            assert_eq!(entry["draft_cover"], Value::Null);
        }

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_import_commit_new_also_builds_the_auto_index() {
        // Line P5-5 (design §5.2): the new-modules commit's
        // completion step builds one index over the landed
        // blocks — named after the file stem, one follow-latest
        // entry per block in plan order — and reports it in the
        // response; the planned commit into an existing module
        // builds none.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let deck = deck_bytes_multi(&["第一页", "第二页", "第三页"]);
        let encoded = b64_encode(&deck);
        let opened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,"language":"zh"
            }),
        );
        let plan = json!([
            {"name":"上半","pages":[0,1],"form":null,"lang":null},
            {"name":"下半","pages":[2],"form":null,"lang":null}
        ]);
        let landed = call(
            &local,
            "POST",
            &["v1", "module-imports", "commit"],
            "",
            json!({
                "filename":"计划.pptx","data_base64":encoded,
                "opened":opened["opened"].clone(),"plan":plan,
                "group_id":local.default_group_id.clone(),"folder_id":""
            }),
        );
        let index_id = landed["index_id"]
            .as_str()
            .expect("auto-index reported")
            .to_string();
        assert_eq!(landed["index_name"], "计划");
        assert_eq!(landed["index_warning"], Value::Null);
        assert_eq!(landed["index_failure_id"], Value::Null);

        let branch = call(
            &local,
            "GET",
            &[
                "v1",
                "module-indexes",
                index_id.as_str(),
                "branches",
                "main",
            ],
            "",
            json!({}),
        );
        assert_eq!(branch["head"]["message"], "导入自 计划.pptx");
        let stored = branch["stored_entries"].as_array().unwrap();
        assert_eq!(stored.len(), 2, "one entry per block, in plan order");
        let modules = landed["modules"].as_array().unwrap();
        assert_eq!(stored[0]["version_id"], modules[0]["version"]["id"]);
        assert_eq!(stored[1]["version_id"], modules[1]["version"]["id"]);
        assert!(
            stored
                .iter()
                .all(|e| e["policy_json"] == "{\"mode\":\"latest\"}")
        );
        // Resolved, the entries present the formal versions
        // just imported (line UJ).
        let resolved = branch["entries"].as_array().unwrap();
        assert_eq!(resolved[0]["version_id"], modules[0]["version"]["id"]);

        // No failure is recorded for a clean build.
        let failures = call(
            &local,
            "GET",
            &["v1", "module-imports", "index-failures"],
            "",
            json!({}),
        );
        assert_eq!(failures["failures"].as_array().unwrap().len(), 0);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_import_commit_files_the_auto_index_into_the_named_index_folder() {
        // Line P5-8 (the P5-5 leftover wiring): a commit
        // carrying `index_folder_id` — the shape the #20-side
        // entries now send — files the auto-index into that
        // index folder, while the modules themselves keep the
        // commit's own (content) folder.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let deck = deck_bytes_multi(&["第一页", "第二页"]);
        let encoded = b64_encode(&deck);
        let opened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"落位.pptx","data_base64":encoded,"language":"zh"
            }),
        );
        let plan = opened["plan"].clone();
        let landed = call(
            &local,
            "POST",
            &["v1", "module-imports", "commit"],
            "",
            json!({
                "filename":"落位.pptx","data_base64":encoded,
                "opened":opened["opened"].clone(),"plan":plan,
                "group_id":local.default_group_id.clone(),"folder_id":"",
                "index_folder_id":"idx-folder-9"
            }),
        );
        let index_id = landed["index_id"]
            .as_str()
            .expect("auto-index reported")
            .to_string();
        let index = call(
            &local,
            "GET",
            &["v1", "module-indexes", index_id.as_str()],
            "",
            json!({}),
        );
        assert_eq!(index["index"]["folder_id"], "idx-folder-9");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_page_ref_ops_routes_copy_move_delete_and_reorder() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Ref ops module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let v1 = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let v2 = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let add = |version: &str, title: &str| -> Value {
            call(&local, "POST", &["v1","module-versions",version,"pages"], "", json!({
                "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
            }))["page"].clone()
        };
        let page_titles = |version: &str| -> Vec<String> {
            let listed = call(
                &local,
                "GET",
                &["v1", "module-versions", version, "pages"],
                "language=en",
                json!({}),
            );
            listed["pages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["title"].as_str().unwrap().to_string())
                .collect()
        };
        let a = add(&v1, "A");
        let b = add(&v1, "B");
        let x = add(&v2, "X");

        // Copy A into v2 behind X through the unified service.
        let copied = call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "copy"],
            "",
            json!({
                "source_reference_ids":[a["reference_id"].clone()],
                "anchor":{"group_id":x["group_id"].clone(),"before_reference_id":x["reference_id"].clone(),"after_reference_id":null}
            }),
        );
        let copied_ref = copied["inserted"][0]["reference_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(copied_ref, a["reference_id"].as_str().unwrap());
        assert_eq!(page_titles(&v2), vec!["X", "A"]);
        assert_eq!(
            page_titles(&v1),
            vec!["A", "B"],
            "copy leaves the source in place"
        );

        // Move B from v1 to the tail of v2 (anchor named by the
        // version language instead of a raw group ID).
        let moved = call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "move"],
            "",
            json!({
                "source_reference_ids":[b["reference_id"].clone()],
                "anchor":{"version_id":v2.clone(),"language":"en","before_reference_id":copied_ref.clone(),"after_reference_id":null}
            }),
        );
        assert_eq!(
            moved["removed"][0]["reference_id"],
            b["reference_id"].clone()
        );
        assert_eq!(page_titles(&v1), vec!["A"]);
        assert_eq!(page_titles(&v2), vec!["X", "A", "B"]);

        // Reorder v2 wholesale through the service.
        let listed = call(
            &local,
            "GET",
            &["v1", "module-versions", v2.as_str(), "pages"],
            "language=en",
            json!({}),
        );
        let mut ids: Vec<Value> = listed["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["reference_id"].clone())
            .collect();
        ids.reverse();
        call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "reorder"],
            "",
            json!({
                "group_id":x["group_id"].clone(),"ordered_reference_ids":ids
            }),
        );
        assert_eq!(page_titles(&v2), vec!["B", "A", "X"]);

        // Delete the copied reference; a missing source fails cleanly.
        call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "delete"],
            "",
            json!({
                "reference_ids":[copied_ref.clone()]
            }),
        );
        assert_eq!(page_titles(&v2), vec!["B", "X"]);
        let failed = dispatch(&local, "POST", &["v1","page-ref-ops","copy"], "", &json!({
            "source_reference_ids":["pref-missing"],
            "anchor":{"group_id":x["group_id"].clone(),"before_reference_id":null,"after_reference_id":null}
        })).expect("page-ref-ops route is claimed");
        assert!(
            failed.is_err(),
            "a missing source reference must fail the whole copy"
        );

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_from_refs_and_combine_routes_build_new_modules() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let make_module = |name: &str| -> (String, String) {
            let module = call(&local, "POST", &["v1","modules"], "", json!({
                "name":name,"description":"","group_id":local.default_group_id.clone(),"folder_id":""
            }))["module"].clone();
            let module_id = module["id"].as_str().unwrap().to_string();
            let version = call(
                &local,
                "POST",
                &["v1", "modules", module_id.as_str(), "versions"],
                "",
                json!({"kind":"draft"}),
            )["version"]["id"]
                .as_str()
                .unwrap()
                .to_string();
            (module_id, version)
        };
        let add = |version: &str, title: &str| -> Value {
            call(&local, "POST", &["v1","module-versions",version,"pages"], "", json!({
                "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
            }))["page"].clone()
        };
        let (m1, v1) = make_module("Alpha");
        let (_m2, v2) = make_module("Beta");
        let a = add(&v1, "A");
        let b = add(&v1, "B");
        add(&v2, "X");

        // Per-page: one new single-page module per reference,
        // draft because the source version is a draft.
        let built = call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "from-refs"],
            "",
            json!({
                "reference_ids":[a["reference_id"].clone(), b["reference_id"].clone()],
                "mode":"per_page"
            }),
        );
        let built_modules = built["modules"].as_array().unwrap();
        assert_eq!(built_modules.len(), 2);
        assert_eq!(built_modules[0]["module"]["name"], "A");
        assert_eq!(built_modules[0]["version"]["kind"], "draft");

        // Group: one new module holding both pages.
        let grouped = call(
            &local,
            "POST",
            &["v1", "page-ref-ops", "from-refs"],
            "",
            json!({
                "reference_ids":[a["reference_id"].clone(), b["reference_id"].clone()],
                "mode":"group"
            }),
        );
        assert_eq!(grouped["modules"].as_array().unwrap().len(), 1);
        let grouped_version = grouped["modules"][0]["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let listed = call(
            &local,
            "GET",
            &["v1", "module-versions", grouped_version.as_str(), "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(listed["pages"].as_array().unwrap().len(), 2);

        // Combine: a new module named with the original's
        // formula; both sources survive.
        let combined = call(
            &local,
            "POST",
            &["v1", "modules", "combine"],
            "",
            json!({"module_ids":[m1.clone(), _m2.clone()]}),
        );
        assert_eq!(combined["module"]["name"], "Alpha 等 2 个模块组合");
        let still_there = call(
            &local,
            "GET",
            &["v1", "modules", m1.as_str()],
            "",
            json!({}),
        );
        assert_eq!(still_there["module"]["id"], m1);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn local_page_merge_routes_merge_and_unmerge() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Merge module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let v1 = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let add = |title: &str| -> Value {
            call(&local, "POST", &["v1","module-versions",v1.as_str(),"pages"], "", json!({
                "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
            }))["page"].clone()
        };
        let page_ids = |local: &LocalStore| -> Vec<String> {
            let listed = call(
                local,
                "GET",
                &["v1", "module-versions", v1.as_str(), "pages"],
                "language=en",
                json!({}),
            );
            listed["pages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["id"].as_str().unwrap().to_string())
                .collect()
        };
        let w = add("W");
        let l = add("L");
        // Merging a page into itself is refused by the route.
        let failed = dispatch(
            &local,
            "POST",
            &["v1", "module-pages", "merge"],
            "",
            &json!({
                "winner_id": w["id"].clone(), "loser_id": w["id"].clone()
            }),
        )
        .expect("merge route is claimed");
        assert!(failed.is_err());
        let merged = call(
            &local,
            "POST",
            &["v1", "module-pages", "merge"],
            "",
            json!({
                "winner_id": w["id"].clone(), "loser_id": l["id"].clone(), "author": "tester"
            }),
        );
        assert_eq!(merged["record"]["winner_id"], w["id"].clone());
        assert_eq!(merged["record"]["loser_id"], l["id"].clone());
        assert_eq!(
            merged["record"]["reference_ids"][0],
            l["reference_id"].clone()
        );
        assert_eq!(merged["affected_module_ids"][0], module_id.clone());
        // Both rows now present the winner entity.
        assert_eq!(
            page_ids(&local),
            vec![w["id"].as_str().unwrap(), w["id"].as_str().unwrap()]
        );
        let merge_id = merged["record"]["id"].as_str().unwrap().to_string();
        let undone = call(
            &local,
            "POST",
            &["v1", "module-pages", "unmerge"],
            "",
            json!({
                "merge_id": merge_id
            }),
        );
        assert_eq!(
            undone["restored_reference_ids"][0],
            l["reference_id"].clone()
        );
        assert_eq!(
            page_ids(&local),
            vec![w["id"].as_str().unwrap(), l["id"].as_str().unwrap()]
        );
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_page_merge_preview_and_suspected_pairs_routes() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Preview module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let v1 = call(
            &local,
            "POST",
            &["v1", "modules", module_id.as_str(), "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let add = |title: &str| -> Value {
            call(&local, "POST", &["v1","module-versions",v1.as_str(),"pages"], "", json!({
                "language":"en","content_hash":format!("hash-{title}"),"title":title,"description":""
            }))["page"].clone()
        };
        let w = add("W");
        let l = add("L");
        // The preview arm serves both sides with their
        // reference counts and a recommended winner; the two
        // pages tie at one reference each, so the earlier
        // registration (W) is recommended.
        let preview = call(
            &local,
            "POST",
            &["v1", "module-pages", "merge-preview"],
            "",
            json!({ "a_id": w["id"].clone(), "b_id": l["id"].clone() }),
        );
        assert_eq!(preview["a"]["id"], w["id"].clone());
        assert_eq!(preview["b"]["id"], l["id"].clone());
        assert_eq!(preview["a"]["ref_count"], 1);
        assert_eq!(preview["a"]["containers"][0], "Preview module");
        assert_eq!(preview["a"]["thumb_version_id"], v1.clone());
        assert_eq!(preview["default_winner"], w["id"].clone());
        assert!(preview["pinned_by"].is_null());
        // The suspected-pairs arm is claimed and answers in
        // the pairs shape (route-created pages carry no loose
        // signals, so the list is empty here; the derivation
        // itself is covered by the core test).
        let suspected = call(
            &local,
            "GET",
            &["v1", "module-pages", "suspected-pairs"],
            "",
            json!({}),
        );
        assert_eq!(suspected["pairs"], json!([]));
        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Standard-alphabet base64 for the import route's
    /// `data_base64` field (the dispatch face only decodes).
    fn b64_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(ALPHABET[(n >> 18) as usize & 63] as char);
            out.push(ALPHABET[(n >> 12) as usize & 63] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[(n >> 6) as usize & 63] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[n as usize & 63] as char
            } else {
                '='
            });
        }
        out
    }

    // Minimal multi-slide deck, generated in-file (the stored-zip
    // scaffold copied from qimu-core's import tests): one slide
    // part per text, hand-written parts throughout.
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

    const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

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

    fn deck_bytes_multi(texts: &[&str]) -> Vec<u8> {
        let n = texts.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>             <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        );
        ct.push_str(
            "<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>"
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>             </Types>"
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
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"              xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>             <p:sldIdLst>{sld_ids}</p:sldIdLst>             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, text) in texts.iter().enumerate() {
            let slide = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"                  xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>                 </p:spTree></p:cSld></p:sld>"
            );
            parts.push((format!("ppt/slides/slide{}.xml", i + 1), slide.into_bytes()));
            parts.push((
                format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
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
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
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
    fn local_pin_board_routes_publish_and_share_the_resolution_chain() {
        // Line E, ruling 2026-12-06 00:16: the published face (pin
        // board) and the working face (branch head / historical
        // commit reads) resolve through ONE chain — exercised
        // here end to end through the routes the client calls.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Pin module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let mut formal_ids: Vec<String> = Vec::new();
        for _ in 0..2 {
            let draft = call(
                &local,
                "POST",
                &["v1", "modules", module_id, "versions"],
                "",
                json!({"kind":"draft"}),
            )["version"]
                .clone();
            call(
                &local,
                "POST",
                &[
                    "v1",
                    "module-versions",
                    draft["id"].as_str().unwrap(),
                    "languages",
                ],
                "",
                json!({"language":"zh"}),
            );
            let formal = call(
                &local,
                "POST",
                &[
                    "v1",
                    "module-versions",
                    draft["id"].as_str().unwrap(),
                    "formalize",
                ],
                "",
                json!({
                    "increment":"patch"
                }),
            )["version"]
                .clone();
            formal_ids.push(formal["id"].as_str().unwrap().to_string());
        }
        let (v1, v2) = (formal_ids[0].clone(), formal_ids[1].clone());

        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"Pin index","group_id":local.default_group_id,"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        let commit = call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                &index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"first","entries":[{
                    "version_id":v1,"language":"zh","policy_json":"{\"mode\":\"locked\"}","entry_json":"{}"
                }]
            }),
        );
        let commit_id = commit["commit"]["id"].as_str().unwrap().to_string();

        // The branch-head read pairs stored truth with the resolved
        // read: stored policy/version are the commit base, resolved
        // rows are the presentation.
        let head = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "branches", "main"],
            "language=zh",
            json!({}),
        );
        assert_eq!(head["stored_entries"][0]["version_id"], v1);
        assert_eq!(
            head["stored_entries"][0]["policy_json"],
            "{\"mode\":\"locked\"}"
        );
        assert_eq!(head["entries"][0]["version_id"], v1);

        // Publish: the board freezes the presented identity (v1).
        let published = call(
            &local,
            "POST",
            &["v1", "module-indexes", &index_id, "pins"],
            "",
            json!({
                "commit_id": commit_id
            }),
        );
        assert_eq!(published["pin_set"]["pins"][0]["version_id"], v1);
        assert_eq!(published["pin_set"]["commit_id"], commit_id);
        let board = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "pins"],
            "language=zh",
            json!({}),
        );
        assert_eq!(board["entries"][0]["version_id"], v1);

        // Trash the pinned version. The historical commit read and
        // the published board land on the same survivor (v2, the
        // latest active formal) — one chain, both faces.
        call(
            &local,
            "DELETE",
            &["v1", "module-versions", &v1],
            "",
            json!({}),
        );
        let history = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "commits", &commit_id],
            "language=zh",
            json!({}),
        );
        assert_eq!(history["entries"][0]["version_id"], v2);
        let board_after = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "pins"],
            "language=zh",
            json!({}),
        );
        assert_eq!(board_after["entries"][0]["version_id"], v2);
        // The frozen board still records what was published.
        assert_eq!(board_after["pin_set"]["pins"][0]["version_id"], v1);

        // Unpublish empties the board; the index itself is intact.
        call(
            &local,
            "DELETE",
            &["v1", "module-indexes", &index_id, "pins"],
            "",
            json!({}),
        );
        let cleared = call(
            &local,
            "GET",
            &["v1", "module-indexes", &index_id, "pins"],
            "language=zh",
            json!({}),
        );
        assert_eq!(cleared["pin_set"], Value::Null);
        assert_eq!(cleared["entries"].as_array().unwrap().len(), 0);

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_page_routes_carry_speaker_notes() {
        // Line N1: notes are created with the page's canonical
        // content, read back on the pages list, updated through
        // the page edit route, and left alone by edits that do
        // not send the field.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Notes module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap();
        let version = call(
            &local,
            "POST",
            &["v1", "modules", module_id, "versions"],
            "",
            json!({
                "kind":"draft"
            }),
        )["version"]
            .clone();
        let version_id = version["id"].as_str().unwrap();
        let encoded = b64_encode(b"single-page-package");
        let created = call(&local, "POST", &["v1","module-versions",version_id,"pages"], "", json!({
            "language":"en","data_base64":encoded,"fingerprint":"fp-notes","title":"Noted page","description":"","notes_text":"route notes"
        }))["page"].clone();
        assert_eq!(created["notes_text"], "route notes");
        let page_id = created["id"].as_str().unwrap().to_string();

        let listed = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(listed["pages"][0]["notes_text"], "route notes");

        call(
            &local,
            "PUT",
            &["v1", "module-pages", &page_id],
            "",
            json!({
                "content_hash":created["content_hash"],"title":"Noted page","description":"","notes_text":"edited notes"
            }),
        );
        let after_edit = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(after_edit["pages"][0]["notes_text"], "edited notes");

        call(
            &local,
            "PUT",
            &["v1", "module-pages", &page_id],
            "",
            json!({
                "content_hash":created["content_hash"],"title":"Renamed page","description":""
            }),
        );
        let after_plain_edit = call(
            &local,
            "GET",
            &["v1", "module-versions", version_id, "pages"],
            "language=en",
            json!({}),
        );
        assert_eq!(
            after_plain_edit["pages"][0]["notes_text"], "edited notes",
            "an edit without the notes field must not clear the recorded notes"
        );

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_import_open_reports_a_whole_deck_duplicate_and_commit_still_lands() {
        // Line P5-2 (design V2 §3): the open route answers the
        // whole-deck duplicate verdict alongside the opened
        // state and plan (line P5-3's shapes), and the verdict
        // never vetoes the planned commit.
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let deck = deck_bytes_multi(&["第一页", "第二页"]);
        let encoded = b64_encode(&deck);
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"源模块","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let imported = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "import-pptx"],
            "",
            json!({
                "filename":"季度汇报.pptx","language":"zh","data_base64":encoded
            }),
        );
        // Line UJ: the one-shot import is born formal — the
        // imported version itself is the formal anchor (no
        // separate formalize step exists for imports).
        let formal = imported["version"].clone();
        assert_eq!(formal["kind"], "formal");
        let formal_id = formal["id"].as_str().unwrap().to_string();

        // An index over the formal version — the shape the
        // auto-index port (line P5-5) will produce from an
        // import: one follow-latest entry on the module.
        let index = call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({
                "name":"季度索引","group_id":local.default_group_id.clone(),"folder_id":""
            }),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &[
                "v1",
                "module-indexes",
                &index_id,
                "branches",
                "main",
                "commits",
            ],
            "",
            json!({
                "message":"entries",
                "entries":[{
                    "version_id":formal_id,"language":"zh",
                    "policy_json":"{\"mode\":\"latest\"}","entry_json":"{}"
                }]
            }),
        );

        // Opening the same deck again reports the duplicate
        // with the existing index's identity — and the open
        // itself commits nothing.
        let opened = call(
            &local,
            "POST",
            &["v1", "module-imports", "open"],
            "",
            json!({
                "filename":"季度汇报.pptx","language":"zh","data_base64":encoded
            }),
        );
        let duplicate = &opened["duplicate"];
        assert_eq!(duplicate["index_id"], index_id);
        assert_eq!(duplicate["index_name"], "季度索引");
        assert_eq!(duplicate["page_count"], 2);
        assert_eq!(duplicate["published"], false);

        // "仍导入新的": the planned commit into another
        // module lands anyway — the prompt is not a veto at
        // any layer (design V2 §3.3).
        let other = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"目标模块","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let other_id = other["id"].as_str().unwrap().to_string();
        let committed = call(
            &local,
            "POST",
            &["v1", "modules", &other_id, "import-pptx"],
            "",
            json!({
                "filename":"季度汇报.pptx","data_base64":encoded,
                "opened":opened["opened"].clone(),"plan":opened["plan"].clone()
            }),
        );
        assert_eq!(committed["page_count"], 2);
        assert_eq!(committed["versions"].as_array().unwrap().len(), 1);
        assert_eq!(committed["versions"][0]["version"]["kind"], "formal");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_module_search_route_returns_canonical_hits() {
        let root = root();
        let local = LocalStore::open(&root).unwrap();
        let module = call(&local, "POST", &["v1","modules"], "", json!({
            "name":"Searchlight module","description":"","group_id":local.default_group_id.clone(),"folder_id":""
        }))["module"].clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let draft = call(
            &local,
            "POST",
            &["v1", "modules", &module_id, "versions"],
            "",
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        call(
            &local,
            "POST",
            &["v1", "module-versions", &draft_id, "pages"],
            "",
            json!({
                "language":"en","content_hash":"h1","title":"Searchlight page","description":""
            }),
        );
        call(
            &local,
            "POST",
            &["v1", "module-indexes"],
            "",
            json!({"name":"Searchlight index"}),
        );
        let hits = call(
            &local,
            "GET",
            &["v1", "module-search"],
            "q=searchlight&language=en",
            json!({}),
        );
        let kinds: Vec<&str> = hits["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"module"), "hits: {kinds:?}");
        assert!(kinds.contains(&"index"), "hits: {kinds:?}");
        assert!(kinds.contains(&"page"), "hits: {kinds:?}");

        drop(local);
        let _ = std::fs::remove_dir_all(root);
    }
}
