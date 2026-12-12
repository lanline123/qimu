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
                // Canonical page edit lock claim / heartbeat,
                // over the same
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
mod tests;
