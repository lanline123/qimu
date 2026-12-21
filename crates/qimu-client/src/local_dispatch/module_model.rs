//! Local-first dispatch for the canonical module/version/page/index model.
use super::deck::query_param;
use super::payload::{b64_field, UNHANDLED};
use super::*;
use qimu_core::import::{ImportBlockSpec, ModuleImportOpened};
use qimu_core::module_model::{
    IndexMergeChoice, IndexMergeResolution, ModuleIndexEntry, ModuleMergeRequest, VersionKind,
    VersionMergeRequest,
};
use qimu_core::semver::Increment;

/// An optional string field, validated explicitly: absent or
/// null is `None`, a string is `Some`, anything else is an
/// error naming the field — never silently treated as absent
/// (the server route of the same shape validates identically).
fn optional_string_field<'a>(body: &'a Value, field: &str) -> Result<Option<&'a str>, String> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("{field} 必须是字符串")),
    }
}

/// Route dispatch for the canonical model. The match only
/// routes: each arm body lives in its own handler below
/// (converge batch 5, mechanical extraction — arm bodies
/// verbatim; the closure's early `return` is the handler's).
pub(super) fn dispatch(
    local: &LocalStore,
    method: &str,
    seg: &[&str],
    query: &str,
    body: &Value,
) -> Option<Result<Value, String>> {
    let result = (|| -> Result<Value, String> {
        match (method, seg) {
            ("POST", ["v1","index-entry-moves"]) => {
                let req: qimu_core::module_model::IndexMoveRequest = serde_json::from_value(body.clone()).map_err(|e| e.to_string())?;
                let mut store = local.store.lock().unwrap();
                match (store.get_module_index(&req.source)?.is_some(), store.get_module_index(&req.target)?.is_some()) {
                    (false,false) => return Err(UNHANDLED.into()),
                    (true,true) => store.move_index_entries_atomic(&req, &local.owner.display_name)?,
                    _ => return Err("跨库不能剪切，请先复制到同一库".into()),
                }
                Ok(json!({"ok":true}))
            }
            ("GET", ["v1", "module-search"]) => get_module_search(local, query),
            ("GET", ["v1", "update-effect-stats"]) => get_update_effect_stats(local),
            ("GET", ["v1", "modules"]) => get_modules(local, query),
            ("GET", ["v1", "modules", "trashed"]) => get_modules_trashed(local),
            ("POST", ["v1", "modules"]) => post_modules(local, body),
            ("GET", ["v1", "modules", id]) => get_modules_by_id(local, id),
            ("PUT", ["v1", "modules", id]) => put_modules_by_id(local, body, id),
            ("DELETE", ["v1", "modules", id]) => delete_modules_by_id(local, id),
            ("POST", ["v1", "modules", id, "restore"]) => post_modules_by_id_restore(local, id),
            ("POST", ["v1", "modules", id, "purge"]) => post_modules_by_id_purge(local, id),
            ("POST", ["v1", "modules", id, "folder"]) => post_modules_by_id_folder(local, body, id),
            ("POST", ["v1", "modules", id, "duplicate"]) => post_modules_by_id_duplicate(local, body, id),
            ("POST", ["v1", "module-versions", version_id, "transfer"]) => post_module_versions_by_version_id_transfer(local, body, version_id),
            ("POST", ["v1", "module-indexes", index_id, "duplicate"]) => post_module_indexes_by_index_id_duplicate(local, body, index_id),
            ("POST", ["v1", "modules", id, "in-use-pin"]) => post_modules_by_id_in_use_pin(local, body, id),
            ("POST", ["v1", "modules", id, "in-use-pin", "clear"]) => post_modules_by_id_in_use_pin_clear(local, id),
            ("POST", ["v1", "modules", "combine"]) => post_modules_combine(local, body),
            ("POST", ["v1", "modules", "reseat"]) => post_modules_reseat(local, body),
            ("POST", ["v1", "modules", module_id, "import-pptx"]) => post_modules_by_module_id_import_pptx(local, body, module_id),
            ("POST", ["v1", "module-imports", "open"]) => post_module_imports_open(local, body),
            ("POST", ["v1", "module-imports", "commit"]) => post_module_imports_commit(local, body),
            ("GET", ["v1", "module-imports", "index-failures"]) => get_module_imports_index_failures(local),
            ("POST", ["v1", "module-imports", "index-failures", failure_id, "retry"]) => post_module_imports_index_failures_by_failure_id_retry(local, failure_id),
            ("POST", ["v1", "module-imports", "index-failures", failure_id, "dismiss"]) => post_module_imports_index_failures_by_failure_id_dismiss(local, failure_id),
            ("POST", ["v1", "module-imports", "open-lazy"]) => post_module_imports_open_lazy(local, body),
            ("GET", ["v1", "module-imports", "pending"]) => get_module_imports_pending(local),
            ("POST", ["v1", "module-imports", pending_id, "split"]) => post_module_imports_by_pending_id_split(local, body, pending_id),
            ("DELETE", ["v1", "module-imports", pending_id]) => delete_module_imports_by_pending_id(local, pending_id),
            ("POST", ["v1", "modules", module_id, "versions"]) => post_modules_by_module_id_versions(local, body, module_id),
            ("POST", ["v1", "module-versions", version_id, "rename"]) => post_module_versions_by_version_id_rename(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "cache-draft"]) => post_module_versions_by_version_id_cache_draft(local, version_id),
            ("GET", ["v1", "module-versions", version_id, "org-cache"]) => get_module_versions_by_version_id_org_cache(local, version_id),
            ("POST", ["v1", "module-versions", version_id, "formalize"]) => post_module_versions_by_version_id_formalize(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "republish"]) => post_module_versions_by_version_id_republish(local, body, version_id),
            ("GET", ["v1", "modules", module_id, "import-stats"]) => get_modules_by_module_id_import_stats(local, module_id),
            ("DELETE", ["v1", "module-versions", version_id]) => delete_module_versions_by_version_id(local, version_id),
            ("POST", ["v1", "module-versions", version_id, "restore"]) => post_module_versions_by_version_id_restore(local, version_id),
            ("POST", ["v1", "module-versions", version_id, "purge"]) => post_module_versions_by_version_id_purge(local, version_id),
            ("GET", ["v1", "module-versions", version_id]) => get_module_versions_by_version_id(local, version_id),
            ("GET", ["v1", "module-versions", version_id, "languages"]) => get_module_versions_by_version_id_languages(local, version_id),
            ("POST", ["v1", "module-versions", version_id, "languages"]) => post_module_versions_by_version_id_languages(local, body, version_id),
            ("DELETE", ["v1", "module-versions", version_id, "languages", language]) => delete_module_versions_by_version_id_languages_by_language(local, version_id, language),
            ("POST", ["v1", "module-versions", version_id, "revise-language"]) => post_module_versions_by_version_id_revise_language(local, body, version_id),
            ("GET", ["v1", "module-versions", version_id, "pages"]) => get_module_versions_by_version_id_pages(local, query, version_id),
            ("GET", ["v1", "module-versions", version_id, "thumb"]) => get_module_versions_by_version_id_thumb(local, query, version_id),
            ("POST", ["v1", "module-versions", version_id, "pages"]) => post_module_versions_by_version_id_pages(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "page-references"]) => post_module_versions_by_version_id_page_references(local, body, version_id),
            ("PUT", ["v1", "module-pages", page_id]) => put_module_pages_by_page_id(local, body, page_id),
            ("GET", ["v1", "module-pages", page_id, "content"]) => get_module_pages_by_page_id_content(local, page_id),
            ("GET", ["v1", "module-pages", page_id, "revisions"]) => get_module_pages_by_page_id_revisions(local, page_id),
            ("GET", ["v1", "module-pages", page_id, "revisions", revision_id]) => get_module_pages_by_page_id_revisions_by_revision_id(local, page_id, revision_id),
            ("POST", ["v1", "module-pages", page_id, "revisions", revision_id, "restore"]) => post_module_pages_by_page_id_revisions_by_revision_id_restore(local, page_id, revision_id),
            ("POST", ["v1", "module-pages", page_id, "revisions", revision_id, "publish"]) => post_module_pages_by_page_id_revisions_by_revision_id_publish(local, page_id, revision_id),
            ("GET", ["v1", "module-pages", page_id, "backrefs"]) => get_module_pages_by_page_id_backrefs(local, page_id),
            ("DELETE", ["v1", "module-page-references", reference_id]) => delete_module_page_references_by_reference_id(local, reference_id),
            ("POST", ["v1", "module-versions", version_id, "pages", "reorder"]) => post_module_versions_by_version_id_pages_reorder(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "edit-lock"]) => post_module_versions_by_version_id_edit_lock(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "edit-unlock"]) => post_module_versions_by_version_id_edit_unlock(local, body, version_id),
            ("POST", ["v1", "module-versions", version_id, "replace-deck"]) => post_module_versions_by_version_id_replace_deck(local, body, version_id),
            ("POST", ["v1", "page-ref-ops", "copy"]) => post_page_ref_ops_copy(local, body),
            ("POST", ["v1", "page-ref-ops", "move"]) => post_page_ref_ops_move(local, body),
            ("POST", ["v1", "page-ref-ops", "delete"]) => post_page_ref_ops_delete(local, body),
            ("POST", ["v1", "page-ref-ops", "reorder"]) => post_page_ref_ops_reorder(local, body),
            ("POST", ["v1", "page-ref-ops", "from-refs"]) => post_page_ref_ops_from_refs(local, body),
            ("POST", ["v1", "module-pages", "merge"]) => post_module_pages_merge(local, body),
            ("POST", ["v1", "module-pages", "unmerge"]) => post_module_pages_unmerge(local, body),
            ("POST", ["v1", "module-pages", "merge-preview"]) => post_module_pages_merge_preview(local, body),
            ("GET", ["v1", "module-pages", "suspected-pairs"]) => get_module_pages_suspected_pairs(local),
            ("POST", ["v1", "module-pages", "translation-links"]) => post_module_pages_translation_links(local, body),
            ("DELETE", ["v1", "module-pages", "translation-links", link_id]) => delete_module_pages_translation_links_by_link_id(local, link_id),
            ("POST", ["v1", "module-pages", "translation-links", link_id, "review"]) => post_module_pages_translation_links_by_link_id_review(local, link_id),
            ("GET", ["v1", "module-pages", "translation-links", link_id, "number-check"]) => get_module_pages_translation_links_by_link_id_number_check(local, link_id),
            ("GET", ["v1", "module-pages", page_id, "translation-links"]) => get_module_pages_by_page_id_translation_links(local, page_id),
            ("POST", ["v1", "module-pages", page_id, "translation-review"]) => post_module_pages_by_page_id_translation_review(local, page_id),
            ("GET", ["v1", "module-pages", "organize-report"]) => get_module_pages_organize_report(local, query),
            ("GET", ["v1", "modules", module_id, "trashed-versions"]) => get_modules_by_module_id_trashed_versions(local, module_id),
            ("POST", ["v1", "modules", module_id, "versions", "reorder"]) => post_modules_by_module_id_versions_reorder(local, body, module_id),
            ("POST", ["v1", "modules", target, "versions", "transfer-batch"]) => {
                // Audit C5: landing fields default to "no seat"
                // when an older client omits them, instead of a
                // deserialization refusal.
                let mut body = body.clone();
                if let Some(obj) = body.as_object_mut() {
                    for field in ["card", "before", "after"] {
                        obj.entry(field).or_insert(Value::Null);
                    }
                    obj.entry("at_gap").or_insert(json!(false));
                }
                let req: qimu_core::module_model::VersionTransferBatch =
                    serde_json::from_value(body).map_err(|e| e.to_string())?;
                let mut store = local.store.lock().unwrap();
                match (store.get_module_record(&req.source_module_id)?.is_some(),
                       store.get_module_record(target)?.is_some()) {
                    (false, false) => Err(UNHANDLED.to_string()),
                    (true, true) => {
                        let merged = store.transfer_module_versions(target, &req)?;
                        Ok(json!({ "merged": merged }))
                    }
                    _ => Err("不能跨本地库与组织库移动版本".into()),
                }
            }
            ("POST", ["v1", "modules", module_id, "versions", "copy"]) => post_modules_by_module_id_versions_copy(local, body, module_id),
            ("POST", ["v1", "module-versions", "merge"]) => post_module_versions_merge(local, body),
            ("POST", ["v1", "modules", "merge"]) => post_modules_merge(local, body),
            ("POST", ["v1", "modules", "paste-cut"]) => {
                let request = serde_json::from_value(body.clone())
                    .map_err(|e| format!("模块粘贴请求无效：{e}"))?;
                let outcome = local.store.lock().unwrap().paste_cut_module(&request)?;
                Ok(json!({ "outcome": outcome }))
            }
            ("POST", ["v1", "modules", "simple-bind-check"]) => post_modules_simple_bind_check(local, body),
            ("POST", ["v1", "modules", "merge-simple-bind"]) => post_modules_merge_simple_bind(local, body),
            ("GET", ["v1", "module-indexes"]) => get_module_indexes(local),
            ("POST", ["v1", "module-indexes"]) => post_module_indexes(local, body),
            // The static segments (`reorder`, `trashed`) must
            // stay ahead of the `["v1", "module-indexes",
            // index_id]` arms below so the literal wins over
            // the capture — the same seat `modules/trashed`
            // holds above. They do not collide with each
            // other (different methods), nor with the
            // `{index_id}/restore|purge` arms (one segment
            // deeper).
            ("POST", ["v1", "module-indexes", "reorder"]) => post_module_indexes_reorder(local, body),
            ("GET", ["v1", "module-indexes", "trashed"]) => get_module_indexes_trashed(local),
            ("GET", ["v1", "module-indexes", index_id]) => get_module_indexes_by_index_id(local, index_id),
            ("PUT", ["v1", "module-indexes", index_id]) => put_module_indexes_by_index_id(local, body, index_id),
            ("DELETE", ["v1", "module-indexes", index_id]) => delete_module_indexes_by_index_id(local, index_id),
            ("POST", ["v1", "module-indexes", index_id, "restore"]) => post_module_indexes_by_index_id_restore(local, index_id),
            ("POST", ["v1", "module-indexes", index_id, "purge"]) => post_module_indexes_by_index_id_purge(local, index_id),
            ("GET", ["v1", "module-indexes", index_id, "commit-graph"]) => {
                let store = local.store.lock().unwrap();
                if store.get_module_index(index_id)?.is_none() {
                    return Err(UNHANDLED.to_string());
                }
                store.module_index_commit_graph(index_id)
            }
            ("GET", ["v1", "module-indexes", index_id, "branches"]) => get_module_indexes_by_index_id_branches(local, index_id),
            ("POST", ["v1", "module-indexes", index_id, "branches"]) => post_module_indexes_by_index_id_branches(local, body, index_id),
            ("GET", ["v1", "module-indexes", index_id, "branches", branch]) => get_module_indexes_by_index_id_branches_by_branch(local, query, index_id, branch),
            ("GET", ["v1", "module-indexes", index_id, "branches", branch, "commits"]) => get_module_indexes_by_index_id_branches_by_branch_commits(local, index_id, branch),
            ("POST", ["v1", "module-indexes", index_id, "branches", branch, "commits"]) => post_module_indexes_by_index_id_branches_by_branch_commits(local, query, body, index_id, branch),
            ("GET", ["v1", "module-indexes", index_id, "compare"]) => get_module_indexes_by_index_id_compare(local, query, index_id),
            ("GET", ["v1", "module-indexes", index_id, "commits", commit_id]) => get_module_indexes_by_index_id_commits_by_commit_id(local, query, index_id, commit_id),
            ("POST", ["v1", "module-indexes", index_id, "pins"]) => post_module_indexes_by_index_id_pins(local, body, index_id),
            ("GET", ["v1", "module-indexes", index_id, "pins"]) => get_module_indexes_by_index_id_pins(local, query, index_id),
            ("DELETE", ["v1", "module-indexes", index_id, "pins"]) => delete_module_indexes_by_index_id_pins(local, index_id),
            ("GET", ["v1", "module-indexes", index_id, "exports"]) => get_module_indexes_by_index_id_exports(local, index_id),
            ("POST", ["v1", "module-indexes", index_id, "exports"]) => post_module_indexes_by_index_id_exports(local, body, index_id),
            ("GET", ["v1", "module-indexes", index_id, "lineage"]) => get_module_indexes_by_index_id_lineage(local, index_id),
            ("POST", ["v1", "module-indexes", index_id, "lineage"]) => post_module_indexes_by_index_id_lineage(local, body, index_id),
            ("POST", ["v1", "module-assemblies"]) => post_module_assemblies(local, body),
            ("GET", ["v1", "module-assemblies"]) => get_module_assemblies(local),
            ("GET", ["v1", "module-assemblies", assembly_id]) => get_module_assemblies_by_assembly_id(local, assembly_id),
            ("POST", ["v1", "module-assemblies", assembly_id, "rename"]) => post_module_assemblies_by_assembly_id_rename(local, body, assembly_id),
            ("POST", ["v1", "module-assemblies", assembly_id, "reorder"]) => post_module_assemblies_by_assembly_id_reorder(local, body, assembly_id),
            ("POST", ["v1", "module-assemblies", assembly_id, "delete"]) => post_module_assemblies_by_assembly_id_delete(local, assembly_id),
            ("POST", ["v1", "module-indexes", index_id, "branches", "merge-plan"]) => post_module_indexes_by_index_id_branches_merge_plan(local, body, index_id),
            ("POST", ["v1", "module-indexes", index_id, "branches", "merge"]) => post_module_indexes_by_index_id_branches_merge(local, body, index_id),
            _ => Err("__NO_ROUTE__".into()),
        }
    })();
    if matches!(&result, Err(e) if e == "__NO_ROUTE__") {
        None
    } else {
        Some(result)
    }
}

// --- Versions, languages and pages ---

fn post_modules_by_module_id_versions(local: &LocalStore, body: &Value, module_id: &str) -> Result<Value, String> {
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

fn post_module_versions_by_version_id_rename(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

/// Create the editable draft of a server-version cache
/// (line C): same module, independent page entities, so
/// the formalized draft submits as the next version of
/// the same enterprise module. A version that is not
/// cache refuses by name.
fn post_module_versions_by_version_id_cache_draft(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    if store.get_module_version(version_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let version = store.create_draft_from_org_cache(version_id)?;
    Ok(json!({ "version": version }))
}

/// The cache identity of one version (line C): the mark
/// the #31 card badge and the edit entries read.
fn get_module_versions_by_version_id_org_cache(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    if store.get_module_version(version_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    Ok(json!({ "org_cache": store.org_cache_version(version_id)? }))
}

fn post_module_versions_by_version_id_formalize(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
    let increment: Increment =
        serde_json::from_value(body.get("increment").cloned().unwrap_or(Value::Null))
            .map_err(|e| format!("版本增量类型无效：{e}"))?;
    let mut store = local.store.lock().unwrap();
    let version = store.formalize_module_version(version_id, increment)?;
    Ok(json!({ "version": version }))
}

/// Republish a historical formal version as a new formal
/// version under a caller-chosen number (ruling
/// 2026-12-21, 我方新增): the source version's content
/// lands again as the module's newest formal version, so
/// follow-latest references move to it while fixed
/// references keep their pin. Core validates the source
/// (formal, active) and the number (format, no collision
/// with an active formal number); this arm only routes.
/// A version this library does not hold is UNHANDLED, so
/// an organization module's republish reaches the server
/// twin instead of failing against the local store (the
/// cache-draft arm's discipline).
fn post_module_versions_by_version_id_republish(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
    let number = body.get("number").and_then(Value::as_str).unwrap_or_default().trim();
    if number.is_empty() {
        return Err("缺少新版本号".into());
    }
    let mut store = local.store.lock().unwrap();
    if store.get_module_version(version_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let version = store.republish_module_version(version_id, number)?;
    Ok(json!({ "version": version }))
}

/// One module's import ledger plus its reference counts
/// (ruling 2026-12-21): the #31 detail panel's numbers
/// and the republish dialog's impact sizing ride this
/// one read — import batches / occurrences / reuses /
/// last import time from the occurrence ledger, and the
/// follow-latest vs fixed reference counts over indexes
/// and presentations. A module this library does not
/// hold is UNHANDLED for the server twin.
fn get_modules_by_module_id_import_stats(local: &LocalStore, module_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    if store.get_module_record(module_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let stats = store.module_import_stats(module_id)?;
    let (latest_index_refs, fixed_index_refs, latest_demo_refs, fixed_demo_refs) =
        store.module_latest_reference_counts(module_id)?;
    Ok(json!({
        "batches": stats.batches,
        "occurrences": stats.occurrences,
        "reused": stats.reused,
        "last_created_ms": stats.last_created_ms,
        "latest_index_refs": latest_index_refs,
        "fixed_index_refs": fixed_index_refs,
        "latest_demo_refs": latest_demo_refs,
        "fixed_demo_refs": fixed_demo_refs,
    }))
}

fn delete_module_versions_by_version_id(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    // Deletion moves the version into the recycle bin; it is
    // not physical removal (rulings 2026-12-05 23:46-23:48).
    let mut store = local.store.lock().unwrap();
    store.delete_module_version(version_id)?;
    Ok(json!({ "ok": true }))
}

fn post_module_versions_by_version_id_restore(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    let outcome = store.restore_module_version(version_id)?;
    Ok(json!({
        "version": outcome.version,
        "renumbered": outcome.renumbered,
        "original_number": outcome.original_number
    }))
}

fn post_module_versions_by_version_id_purge(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    store.purge_module_version(version_id)?;
    Ok(json!({ "ok": true }))
}

fn get_module_versions_by_version_id(local: &LocalStore, version_id: &str) -> Result<Value, String> {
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

fn get_module_versions_by_version_id_languages(local: &LocalStore, version_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let languages = store.list_module_languages(version_id)?;
    Ok(json!({ "version_id": version_id, "languages": languages }))
}

fn post_module_versions_by_version_id_languages(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
    let language = body
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let store = local.store.lock().unwrap();
    let (language, page_group) = store.ensure_module_language(version_id, language)?;
    Ok(json!({ "language": language, "page_group": page_group }))
}

fn delete_module_versions_by_version_id_languages_by_language(local: &LocalStore, version_id: &str, language: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    store.delete_module_language(version_id, language)?;
    Ok(json!({ "ok": true }))
}

fn post_module_versions_by_version_id_revise_language(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

fn get_module_versions_by_version_id_pages(local: &LocalStore, query: &str, version_id: &str) -> Result<Value, String> {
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
    // Translation-link facts (line C) ride each page row:
    // how many optional cross-language associations touch
    // the page, and whether it currently wears the
    // derived stale-translation mark. A facts read failure
    // omits the marks (display only), never the pages.
    let page_ids: Vec<String> = pages.iter().map(|p| p.id.clone()).collect();
    let facts = store
        .module_page_translation_facts(&page_ids)
        .unwrap_or_default();
    let pages: Vec<Value> = pages
        .into_iter()
        .map(|page| {
            let (link_count, stale) = facts
                .get(&page.id)
                .copied()
                .unwrap_or((0, false));
            let mut row = serde_json::to_value(&page).unwrap_or(Value::Null);
            if let Some(obj) = row.as_object_mut() {
                obj.insert("translation_link_count".into(), json!(link_count));
                obj.insert("translation_stale".into(), json!(stale));
            }
            row
        })
        .collect();
    Ok(json!({
        "version_id": version_id,
        "requested_language": requested_language,
        "language": resolved.language,
        "fallback": resolved.language != requested_language.trim().to_ascii_lowercase(),
        "pages": pages
    }))
}

fn get_module_versions_by_version_id_thumb(local: &LocalStore, query: &str, version_id: &str) -> Result<Value, String> {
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

fn post_module_versions_by_version_id_pages(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

fn post_module_versions_by_version_id_page_references(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

fn put_module_pages_by_page_id(local: &LocalStore, body: &Value, page_id: &str) -> Result<Value, String> {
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
    // Shared-page edit scope (line B1/B1b): when the caller
    // names `edit_scope`, the edit MUST land under that
    // scope through the core scoped seats and the response
    // echoes it — never silently as update-all. An unknown
    // scope is refused before anything writes. Callers that
    // name no scope keep the standing behaviour exactly.
    let scope = match body.get("edit_scope").and_then(Value::as_str) {
        None => None,
        Some("update_all") => Some(qimu_core::module_model::PageEditScope::UpdateAll),
        Some("current_position_only") => {
            Some(qimu_core::module_model::PageEditScope::CurrentPositionOnly)
        }
        Some("pending_publish") => {
            Some(qimu_core::module_model::PageEditScope::PendingPublish)
        }
        Some(other) => return Err(format!("未知的页面编辑范围：{other}")),
    };
    let reference_id = body
        .get("reference_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if scope == Some(qimu_core::module_model::PageEditScope::CurrentPositionOnly)
        && reference_id.is_none()
    {
        return Err("仅改当前位置须指明当前引用".into());
    }
    let notes_text = body.get("notes_text").and_then(Value::as_str);
    let mut store = local.store.lock().unwrap();
    // With content bytes attached, the shared entity's
    // content is replaced through the canonical content
    // service (line C); the hash-only form keeps the
    // metadata-only edit semantics.
    let has_bytes = body
        .get("data_base64")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let response = match scope {
        Some(scope) if has_bytes => {
            let bytes = b64_field(body, "data_base64")?;
            // Notes ride the scoped snapshot itself: under a
            // non-default scope a follow-up notes write would
            // touch the original entity the scope isolates.
            let outcome = store.update_module_page_content_with_scope(
                page_id,
                reference_id,
                scope,
                &bytes,
                title,
                description,
                notes_text,
            )?;
            json!({
                "ok": true,
                "content_hash": outcome.revision.snapshot.content_hash,
                "page_id": outcome.page_id,
                "edit_scope": scope.as_str(),
            })
        }
        Some(scope) => {
            // Metadata form: absent notes keep the standing
            // notes inside the snapshot.
            let notes = match notes_text {
                Some(notes) => notes.to_string(),
                None => store
                    .get_module_page_notes_text(page_id)?
                    .unwrap_or_default(),
            };
            let outcome = store.edit_module_page_meta_with_scope(
                page_id,
                reference_id,
                scope,
                title,
                description,
                &notes,
            )?;
            json!({
                "ok": true,
                "page_id": outcome.page_id,
                "edit_scope": scope.as_str(),
            })
        }
        None if has_bytes => {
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
            // Speaker notes (讲稿) ride the same edit when
            // the caller sends the field (line N1); an absent
            // field leaves the recorded notes untouched.
            if let Some(notes_text) = notes_text {
                store.set_module_page_notes_text(page_id, notes_text)?;
            }
            json!({ "ok": true, "content_hash": new_hash })
        }
        None => {
            store.update_module_page(page_id, hash, title, description)?;
            if let Some(notes_text) = notes_text {
                store.set_module_page_notes_text(page_id, notes_text)?;
            }
            json!({ "ok": true })
        }
    };
    Ok(response)
}

fn get_module_pages_by_page_id_content(local: &LocalStore, page_id: &str) -> Result<Value, String> {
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

// ---- Page revision ledger (line B1c over line B1's core) ----
// Thin adapter routes for the revision history panel: the
// ledger, its standing rules and every write live in
// qimu-core's module_model revisions layer; these handlers
// only name the page, check the revision belongs to it,
// and hand the row back in its stored shape.

fn get_module_pages_by_page_id_revisions(local: &LocalStore, page_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let revisions = store.list_module_page_revisions(page_id)?;
    Ok(json!({ "page_id": page_id, "revisions": revisions }))
}

fn get_module_pages_by_page_id_revisions_by_revision_id(local: &LocalStore, page_id: &str, revision_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    // No single-row core seat: the ledger list is the
    // read, and the named row is picked from it — the
    // same rows the panel's list just showed.
    let revision = store
        .list_module_page_revisions(page_id)?
        .into_iter()
        .find(|r| r.id == revision_id)
        .ok_or_else(|| "修订不存在".to_string())?;
    Ok(json!({ "revision": revision }))
}

fn post_module_pages_by_page_id_revisions_by_revision_id_restore(local: &LocalStore, page_id: &str, revision_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    // Restoring records a NEW current revision naming the
    // restored row; no history row is ever rewritten.
    let revision = store.restore_module_page_revision(page_id, revision_id)?;
    Ok(json!({ "revision": revision }))
}

fn post_module_pages_by_page_id_revisions_by_revision_id_publish(local: &LocalStore, page_id: &str, revision_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    // The pending revision's explicit publish seat: only a
    // revision still standing pending_publish may take
    // effect this way — a history row goes through restore,
    // the current row is already presenting. Applying it
    // by hand is the core's restore-of-pending act: the
    // pending snapshot becomes current as a new
    // revision, and the pending row itself stays in
    // the ledger as history.
    let pending = store
        .list_module_page_revisions(page_id)?
        .into_iter()
        .find(|r| r.id == revision_id)
        .ok_or_else(|| "修订不存在".to_string())?;
    if pending.status != qimu_core::module_model::PageRevisionStatus::PendingPublish {
        return Err("该修订不是待发布状态，不能发布生效".into());
    }
    let revision = store.restore_module_page_revision(page_id, revision_id)?;
    Ok(json!({ "revision": revision }))
}

fn delete_module_page_references_by_reference_id(local: &LocalStore, reference_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    store.delete_module_page_reference(reference_id)?;
    Ok(json!({ "ok": true }))
}

// ---- #106 canonical editor trio (line VN) ----
fn post_module_versions_by_version_id_pages_reorder(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

fn post_module_versions_by_version_id_edit_lock(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

fn post_module_versions_by_version_id_edit_unlock(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

// Unified page-reference operations (page-reference spec
// 2026-12-06, line S2): every entry point that copies,
// moves, deletes or reorders page references goes through
// the one core service, so the rules (logical anchors,
// selection order, single-transaction atomicity) live
// exactly once.
fn post_module_versions_by_version_id_replace_deck(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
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

/// POST /v1/module-pages/translation-links — declare the
/// target page a translation of the source page (line C).
/// Optional and many-to-many; the declaration stamps the
/// source's current content, so the target starts fresh
/// and reads stale only after the source moves.
fn post_module_pages_translation_links(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let source = body
        .get("source_page_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let target = body
        .get("target_page_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if source.is_empty() || target.is_empty() {
        return Err("source_page_id / target_page_id 不能为空".into());
    }
    let store = local.store.lock().unwrap();
    let link = store.link_module_page_translation(source, target)?;
    Ok(json!({ "link": link }))
}

/// DELETE /v1/module-pages/translation-links/{id} — remove
/// one declared association; neither page is touched.
fn delete_module_pages_translation_links_by_link_id(local: &LocalStore, link_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let removed = store.unlink_module_page_translation(link_id)?;
    Ok(json!({ "ok": removed }))
}

/// POST /v1/module-pages/translation-links/{id}/review —
/// the human checked this translation against the source's
/// current content: re-stamp the link, clearing the
/// target's stale mark until the source moves again.
fn post_module_pages_translation_links_by_link_id_review(local: &LocalStore, link_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let link = store
        .review_module_page_translation_link(link_id)?
        .ok_or_else(|| "翻译关联不存在".to_string())?;
    Ok(json!({ "link": link }))
}

/// GET /v1/module-pages/translation-links/{id}/number-check
/// — numeric consistency of the linked pair (line C):
/// model / price / power / dimension / voltage / date /
/// quantity facts, source against translation. Report-only:
/// neither page is edited and the stale state is untouched.
fn get_module_pages_translation_links_by_link_id_number_check(local: &LocalStore, link_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let (link, report) = store
        .check_module_page_translation_numbers(link_id)?
        .ok_or_else(|| "翻译关联不存在".to_string())?;
    Ok(json!({ "link": link, "report": report }))
}

/// GET /v1/module-pages/{id}/translation-links — every
/// association touching the page, both directions, with
/// the derived stale state per link.
fn get_module_pages_by_page_id_translation_links(local: &LocalStore, page_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let links = store.list_module_page_translation_links(page_id)?;
    Ok(json!({ "page_id": page_id, "links": links }))
}

/// POST /v1/module-pages/{id}/translation-review — review
/// every incoming link of the page at once (the page
/// card's mark-reviewed seat).
fn post_module_pages_by_page_id_translation_review(local: &LocalStore, page_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let reviewed = store.review_module_page_translation_links(page_id)?;
    Ok(json!({ "ok": true, "reviewed": reviewed }))
}

fn get_module_pages_suspected_pairs(local: &LocalStore) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let pairs = store.suspected_module_page_pairs()?;
    Ok(json!({ "pairs": serde_json::to_value(pairs).map_err(|e| e.to_string())? }))
}

/// Reverse references for one page entity (line C1): the
/// impact-analysis read behind the shared-page notice —
/// versions, assemblies, index faces, showroom, products
/// and shares presenting the entity, with counts. Read
/// from the local library's own database; the share layer
/// therefore names only share rows this library carries
/// (the authoritative recipient record is the
/// organization server's).
fn get_module_pages_by_page_id_backrefs(local: &LocalStore, page_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let backrefs = store.page_backrefs(page_id)?;
    Ok(json!({ "backrefs": serde_json::to_value(backrefs).map_err(|e| e.to_string())? }))
}

// Smart-organize report (line C): the four read-only
// groupings, optionally scoped to the modules an import
// just landed into (`?modules=id,id`). The report itself
// confirms nothing — merge / build-from-references stay
// their own human-driven flows.
fn get_module_pages_organize_report(local: &LocalStore, query: &str) -> Result<Value, String> {
    let scope: Vec<String> = query_param(query, "modules")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let store = local.store.lock().unwrap();
    let report = store.organize_report(&scope)?;
    Ok(json!({ "report": serde_json::to_value(report).map_err(|e| e.to_string())? }))
}

fn post_modules_by_module_id_versions_reorder(local: &LocalStore, body: &Value, module_id: &str) -> Result<Value, String> {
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

fn post_modules_by_module_id_versions_copy(local: &LocalStore, body: &Value, module_id: &str) -> Result<Value, String> {
    let source_id = body
        .get("source_version_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut store = local.store.lock().unwrap();
    // Same holding rule as the transfer arm (line E): the
    // version-zone copy paste of an organization version into
    // an organization module rides the server versions/copy
    // route; one side held locally is cross-library and
    // refused here; both held stays local.
    let source_held = store.get_module_version(source_id)?.is_some();
    let target_held = store.get_module_record(module_id)?.is_some();
    match (source_held, target_held) {
        (true, true) => {}
        (false, false) => return Err(UNHANDLED.to_string()),
        _ => {
            return Err(
                "版本与目标模块不在同一库中，不能跨本地库与组织库复制".into(),
            )
        }
    }
    // Cache source (line C): a shared-entity draft of a
    // cache version could not be edited (the entity gate
    // protects the cache), so the copy seat forks the
    // pages — the draft it makes is the editable road.
    let version = if body["independent"].as_bool() == Some(true)
        || store.is_org_cache_version(source_id)?
    {
        store.independent_version_copy(source_id, module_id)?
    } else { store.copy_module_version(source_id, module_id, VersionKind::Draft, None)? };
    Ok(json!({ "version": version }))
}

// Whole-module duplicate (line S3): the clipboard copy's
// landing — every active version travels, page entities
// shared; folder_id absent files the copy with its source.
// A module this library does not hold is an organization/
// server object: fall through to the server duplicate route
// (line E) instead of answering a local not-found; a locally
// held module is duplicated here and never reaches REST.
fn post_modules_by_id_duplicate(local: &LocalStore, body: &Value, id: &str) -> Result<Value, String> {
    let folder = body.get("folder_id").and_then(Value::as_str);
    let mut store = local.store.lock().unwrap();
    if store.get_module_record(id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let module = store.duplicate_module(id, folder)?;
    Ok(json!({ "module": module }))
}

fn post_module_versions_by_version_id_transfer(local: &LocalStore, body: &Value, version_id: &str) -> Result<Value, String> {
    let target = body
        .get("target_module_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if target.is_empty() {
        return Err("缺少目标模块".into());
    }
    let mut store = local.store.lock().unwrap();
    // Organization/server path (line E): neither side held
    // locally falls through to the server transfer route;
    // exactly one side held is a cross-library move, which
    // no route can land whole — refused here in local words
    // (收进我的库 is the explicit road between the layers).
    // Both sides held stays local, core guards and all.
    let version_held = store.get_module_version(version_id)?.is_some();
    let target_held = store.get_module_record(target)?.is_some();
    match (version_held, target_held) {
        (true, true) => {}
        (false, false) => return Err(UNHANDLED.to_string()),
        _ => {
            return Err(
                "版本与目标模块不在同一库中，不能跨本地库与组织库过户".into(),
            )
        }
    }
    let version = store.transfer_module_version(version_id, target)?;
    Ok(json!({ "version": version }))
}

// Index structure duplicate (line S3): every branch head's
// entries verbatim into a fresh index; folder_id absent
// files the copy with its source. An index this library
// does not hold is an organization/server object: fall
// through to the server duplicate route (tail line C)
// instead of answering a local not-found; a locally held
// index is duplicated here and never reaches REST.
fn post_module_indexes_by_index_id_duplicate(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
    let folder = body.get("folder_id").and_then(Value::as_str);
    let mut store = local.store.lock().unwrap();
    if store.get_module_index(index_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let index = store.duplicate_module_index(index_id, folder, &local.owner.display_name)?;
    Ok(json!({ "index": index }))
}

fn post_module_versions_merge(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let req: VersionMergeRequest = serde_json::from_value(body.clone())
        .map_err(|e| format!("合并请求无效：{e}"))?;
    let mut store = local.store.lock().unwrap();
    let outcome = store.merge_module_versions(&req)?;
    Ok(json!({ "outcome": outcome }))
}

// --- Page-reference operations and page merge ---

fn post_page_ref_ops_copy(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_page_ref_ops_move(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_page_ref_ops_delete(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

// Build new modules out of existing page references
// (line XT-2, gaps G1/G2): the bottom bar's
// per-page-block (per_page) and whole-group-block
// (group) seats. The build is reference-only — no
// page entity is created or copied — and each
// built version's kind follows its source version.
fn post_page_ref_ops_reorder(local: &LocalStore, body: &Value) -> Result<Value, String> {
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
fn post_page_ref_ops_from_refs(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_module_pages_merge(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

// The merge confirmation's data and the suspected
// pair list, canonical form (line VI): the same
// core derivations as the server routes. Read-only;
// the merge arm above stays the only writer.
fn post_module_pages_unmerge(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let merge_id = body
        .get("merge_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut store = local.store.lock().unwrap();
    let outcome = store.unmerge_module_pages(merge_id)?;
    Ok(serde_json::to_value(outcome).map_err(|e| e.to_string())?)
}

fn post_module_pages_merge_preview(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let a_id = body.get("a_id").and_then(Value::as_str).unwrap_or_default();
    let b_id = body.get("b_id").and_then(Value::as_str).unwrap_or_default();
    let store = local.store.lock().unwrap();
    let preview = store.module_page_merge_preview(a_id, b_id)?;
    Ok(serde_json::to_value(preview).map_err(|e| e.to_string())?)
}

// --- Version order, copy and merge ---

fn get_modules_by_module_id_trashed_versions(local: &LocalStore, module_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let versions = store.list_trashed_module_versions(module_id)?;
    // Each row carries the version's language codes (line
    // 91-thumb): the bin card's cover must name a group
    // the version actually holds — resolving through the
    // preference chain alone leaves a version whose only
    // group is outside the preference + base order with
    // no cover at all.
    let mut out = Vec::with_capacity(versions.len());
    for v in &versions {
        let mut value =
            serde_json::to_value(v).map_err(|e| e.to_string())?;
        let languages: Vec<String> = store
            .list_module_languages(&v.id)?
            .into_iter()
            .map(|l| l.language)
            .collect();
        value["languages"] = json!(languages);
        out.push(value);
    }
    Ok(json!({ "versions": out }))
}

fn post_modules_merge(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let req: ModuleMergeRequest = serde_json::from_value(body.clone())
        .map_err(|e| format!("模块合并请求无效：{e}"))?;
    let mut store = local.store.lock().unwrap();
    let outcome = store.merge_module(&req)?;
    Ok(json!({ "outcome": outcome }))
}

fn post_modules_simple_bind_check(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_modules_merge_simple_bind(local: &LocalStore, body: &Value) -> Result<Value, String> {
    let req: ModuleMergeRequest = serde_json::from_value(body.clone())
        .map_err(|e| format!("简单绑定请求无效：{e}"))?;
    let mut store = local.store.lock().unwrap();
    let outcome = store.merge_module_simple_bind(&req)?;
    Ok(json!({ "outcome": outcome }))
}

// --- Indexes, branches, pins, exports, lineage ---

fn get_module_indexes(local: &LocalStore) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    Ok(json!({ "indexes": store.list_module_indexes()? }))
}

fn post_module_indexes(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_module_indexes_reorder(local: &LocalStore, body: &Value) -> Result<Value, String> {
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
    // The paste landing seam (tail line C, the line-E
    // reseat caliber): a batch this library holds none of
    // is an organization batch and reseats on the server
    // route; a mixed batch can reseat on neither side
    // whole and is refused here; a locally held batch
    // stays local.
    let held = ids
        .iter()
        .filter(|id| {
            store
                .get_module_index(id)
                .map(|index| index.is_some())
                .unwrap_or(false)
        })
        .count();
    if held == 0 {
        return Err(UNHANDLED.to_string());
    }
    if held != ids.len() {
        return Err("要重排的索引不在同一库中".into());
    }
    store.reseat_module_indexes(&ids)?;
    Ok(json!({ "ok": true }))
}

fn get_module_indexes_by_index_id(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let index = store
        .get_module_index(index_id)?
        .ok_or_else(|| "索引不存在".to_string())?;
    let branches = store.list_module_index_branches(index_id)?;
    Ok(json!({ "index": index, "branches": branches }))
}

fn put_module_indexes_by_index_id(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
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

fn get_module_indexes_trashed(local: &LocalStore) -> Result<Value, String> {
    // The recycle bin's index rows (user ruling
    // 2026-12-21: index deletion goes to the bin and
    // can be restored; only a manual purge removes
    // it for good). Indexes are local-only objects,
    // so — like `modules/trashed` — this list is the
    // local store's own and never leaves the machine;
    // the server route of the same shape serves the
    // organization face directly, not through here.
    let store = local.store.lock().unwrap();
    Ok(json!({ "indexes": store.list_trashed_module_indexes()? }))
}

fn delete_module_indexes_by_index_id(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    // Deletion moves the index into the recycle bin;
    // it is not physical removal (user ruling
    // 2026-12-21, superseding the DF4 hard-delete
    // caliber). The response shape is unchanged.
    let mut store = local.store.lock().unwrap();
    store.delete_module_index(index_id)?;
    Ok(json!({ "ok": true }))
}

fn post_module_indexes_by_index_id_restore(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    // Bring a binned index back (ruling 2026-12-21);
    // core refuses an id that is not in the bin.
    let mut store = local.store.lock().unwrap();
    store.restore_module_index(index_id)?;
    Ok(json!({ "ok": true }))
}

fn post_module_indexes_by_index_id_purge(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    // The bin's manual purge (ruling 2026-12-21):
    // no automatic expiry, and core refuses an index
    // that is not in the bin, so this seat can never
    // remove a live index.
    let mut store = local.store.lock().unwrap();
    store.purge_module_index(index_id)?;
    Ok(json!({ "ok": true }))
}

fn get_module_indexes_by_index_id_branches(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    Ok(json!({ "branches": store.list_module_index_branches(index_id)? }))
}

fn post_module_indexes_by_index_id_branches(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
    let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
    let from_branch = optional_string_field(body, "from_branch")?;
    let from_commit = optional_string_field(body, "from_commit")?;
    if from_branch.is_some() && from_commit.is_some() {
        return Err("from_commit 与 from_branch 不能同时提供".into());
    }
    let store = local.store.lock().unwrap();
    if let Some(commit) = from_commit {
        store.fork_module_index_commit(index_id, name, commit)?;
    } else {
        store.create_module_index_branch(index_id, name, from_branch)?;
    }
    Ok(json!({ "ok": true }))
}

fn get_module_indexes_by_index_id_branches_by_branch(local: &LocalStore, query: &str, index_id: &str, branch: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let branches = store.list_module_index_branches(index_id)?;
    if !branches.iter().any(|(name, _)| name == branch) {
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

fn get_module_indexes_by_index_id_branches_by_branch_commits(local: &LocalStore, index_id: &str, branch: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let branches = store.list_module_index_branches(index_id)?;
    if !branches.iter().any(|(name, _)| name == branch) {
        return Err("分支不存在".into());
    }
    Ok(json!({ "commits": store.list_module_index_commits(index_id, branch)? }))
}

fn post_module_indexes_by_index_id_branches_by_branch_commits(local: &LocalStore, query: &str, body: &Value, index_id: &str, branch: &str) -> Result<Value, String> {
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

fn get_module_indexes_by_index_id_compare(local: &LocalStore, query: &str, index_id: &str) -> Result<Value, String> {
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

fn get_module_indexes_by_index_id_commits_by_commit_id(local: &LocalStore, query: &str, index_id: &str, commit_id: &str) -> Result<Value, String> {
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

fn post_module_indexes_by_index_id_pins(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
    // Publish: freeze the named commit's resolved
    // versions as the index's pin board (line E).
    let commit_id = body
        .get("commit_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Publish strategy (line B2): a named tier is recorded
    // beside the freeze; absent leaves the stored policy
    // standing (absent = 始终最新 default). Unknown refused.
    let strategy = match optional_string_field(body, "publish_strategy")? {
        None => None,
        Some(raw) => Some(
            qimu_core::module_model::PublishStrategy::parse(raw)?,
        ),
    };
    let tag = optional_string_field(body, "tag")?;
    let mut store = local.store.lock().unwrap();
    let pin_set =
        store.publish_index_commit(index_id, commit_id, strategy, tag)?;
    let publish_strategy = store.get_module_index_publish_strategy(index_id)?;
    Ok(json!({ "pin_set": pin_set, "publish_strategy": publish_strategy.as_str() }))
}

fn get_module_indexes_by_index_id_pins(local: &LocalStore, query: &str, index_id: &str) -> Result<Value, String> {
    // The published face: the frozen board plus its
    // entries resolved through the unified chain for
    // the requested presentation language.
    let store = local.store.lock().unwrap();
    let pin_set = store.list_module_index_pins(index_id)?;
    let requested_language = query_value(query, "language");
    // The published face honours the publish strategy
    // (line B2c): reviewed presents the reviewed list,
    // frozen the captured identities — not the standing
    // chain the working face reads.
    let entries = store.read_module_index_pins_resolved_for_surface(
        index_id,
        qimu_core::module_model::StrategySurface::Showroom,
        requested_language.as_deref(),
    )?;
    let publish_strategy = store.get_module_index_publish_strategy(index_id)?;
    Ok(json!({ "pin_set": pin_set, "entries": entries, "publish_strategy": publish_strategy.as_str() }))
}

fn delete_module_indexes_by_index_id_pins(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    store.clear_module_index_pins(index_id)?;
    Ok(json!({ "ok": true }))
}

fn get_module_indexes_by_index_id_exports(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    // The canonical export ledger (line YQ): the
    // index detail's 导出记录 tab.
    let store = local.store.lock().unwrap();
    if store.get_module_index(index_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let mut snapshots = store.index_export_snapshots(index_id)?;
    let exports: Vec<Value> = store.list_module_index_exports(index_id)?.into_iter().map(|row| {
        let mut value = json!(row);
        if let Some(snapshot) = snapshots.remove(&row.id) {
            value["snapshot"] = snapshot;
        }
        value
    }).collect();
    Ok(json!({ "exports": exports }))
}

fn post_module_indexes_by_index_id_exports(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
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
    let mut store = local.store.lock().unwrap();
    if store.get_module_index(index_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    let row = match body.get("snapshot").filter(|v| v.is_object()) {
        Some(snapshot) => store.record_index_export_snapshot(index_id, kind, file_name, byte_count, snapshot)?,
        None => store.record_module_index_export(index_id, kind, file_name, byte_count)?,
    };
    Ok(json!({ "export": row }))
}

fn get_module_indexes_by_index_id_lineage(local: &LocalStore, index_id: &str) -> Result<Value, String> {
    // The canonical index lineage (line YQ): the
    // index detail's 派生关系 tab.
    let store = local.store.lock().unwrap();
    if store.get_module_index(index_id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    Ok(json!({ "lineage": store.module_index_lineage(index_id)? }))
}

fn post_module_indexes_by_index_id_lineage(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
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
    if source_index_id.is_empty() || source_index_id == index_id {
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

fn post_module_indexes_by_index_id_branches_merge_plan(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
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

fn post_module_indexes_by_index_id_branches_merge(local: &LocalStore, body: &Value, index_id: &str) -> Result<Value, String> {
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
    let expected = body.get("expected_heads").cloned()
        .map(serde_json::from_value).transpose().map_err(|e| e.to_string())?;
    let outcome = store.merge_module_index_branches_checked(
        index_id,
        target,
        source,
        &local.owner.display_name,
        message,
        &resolutions,
        expected,
    )?;
    Ok(json!({ "outcome": outcome }))
}

// --- Assemblies ---

fn post_module_assemblies(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn get_module_assemblies(local: &LocalStore) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let assemblies = store.list_module_assemblies()?;
    Ok(json!({ "assemblies": assemblies }))
}

fn get_module_assemblies_by_assembly_id(local: &LocalStore, assembly_id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let detail = store
        .get_module_assembly(assembly_id)?
        .ok_or_else(|| "拼装不存在".to_string())?;
    Ok(json!({ "assembly": detail.assembly, "pages": detail.pages }))
}

fn post_module_assemblies_by_assembly_id_rename(local: &LocalStore, body: &Value, assembly_id: &str) -> Result<Value, String> {
    let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
    let store = local.store.lock().unwrap();
    let assembly = store.rename_module_assembly(assembly_id, name)?;
    Ok(json!({ "assembly": assembly }))
}

fn post_module_assemblies_by_assembly_id_reorder(local: &LocalStore, body: &Value, assembly_id: &str) -> Result<Value, String> {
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

fn post_module_assemblies_by_assembly_id_delete(local: &LocalStore, assembly_id: &str) -> Result<Value, String> {
    // Deleting an assembly removes only the
    // assembly and its reference rows — the page
    // entities stand (§2.6, line ZC).
    let store = local.store.lock().unwrap();
    store.delete_module_assembly(assembly_id)?;
    Ok(json!({ "ok": true }))
}

// --- Modules and module imports ---

fn get_module_search(local: &LocalStore, query: &str) -> Result<Value, String> {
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

fn get_update_effect_stats(local: &LocalStore) -> Result<Value, String> {
    // The home face's update-effect counts (line C): five
    // real counts over the local library only — pages
    // updated this month, showrooms / products the
    // follow-latest machinery auto-updated this month
    // (event ledger, recording since schema 24), stale
    // fixed-pin pages, and content-package de-duplication
    // with its saved bytes. Local-only by construction:
    // the counts describe this library, and an unlogged-in
    // client still reads them without any server contact.
    let store = local.store.lock().unwrap();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let stats = store.update_effect_stats(now_ms)?;
    Ok(json!({ "stats": stats }))
}

fn get_modules(local: &LocalStore, query: &str) -> Result<Value, String> {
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

fn get_modules_trashed(local: &LocalStore) -> Result<Value, String> {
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
    // Each row carries a cover version (line 91-thumb):
    // the bin card's cover slot resolves a VERSION id
    // through the thumbnail channel, and the face used
    // to hand it the module id, which never resolves —
    // module cards stood coverless. The cover is the
    // module's first trashed formal version (the list
    // reads newest-trashed first), else its first
    // trashed version, with that version's language
    // codes riding along for the same reason the
    // version rows carry theirs.
    let mut out = Vec::with_capacity(modules.len());
    for m in &modules {
        let mut value =
            serde_json::to_value(m).map_err(|e| e.to_string())?;
        let versions = store.list_trashed_module_versions(&m.module.id)?;
        let cover = versions
            .iter()
            .find(|v| v.kind == VersionKind::Formal)
            .or_else(|| versions.first());
        match cover {
            Some(v) => {
                let languages: Vec<String> = store
                    .list_module_languages(&v.id)?
                    .into_iter()
                    .map(|l| l.language)
                    .collect();
                value["cover_version_id"] = json!(v.id);
                value["cover_languages"] = json!(languages);
            }
            None => {
                value["cover_version_id"] = json!("");
                value["cover_languages"] = json!([]);
            }
        }
        out.push(value);
    }
    Ok(json!({ "modules": out }))
}

fn post_modules(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn get_modules_by_id(local: &LocalStore, id: &str) -> Result<Value, String> {
    let store = local.store.lock().unwrap();
    let module = store
        .get_module_record(id)?
        .ok_or_else(|| "模块不存在".to_string())?;
    let versions = store.list_module_versions(id)?;
    Ok(json!({ "module": module, "versions": versions }))
}

fn put_modules_by_id(local: &LocalStore, body: &Value, id: &str) -> Result<Value, String> {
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

fn delete_modules_by_id(local: &LocalStore, id: &str) -> Result<Value, String> {
    // Deletion moves the whole module into the
    // recycle bin; it is not physical removal
    // (line XT-1, gap G5; rulings 2026-12-05
    // 23:46-23:48 carried to module level).
    let mut store = local.store.lock().unwrap();
    store.delete_module_record(id)?;
    Ok(json!({ "ok": true }))
}

fn post_modules_by_id_restore(local: &LocalStore, id: &str) -> Result<Value, String> {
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

// Re-file a module under another folder (line UF):
// the #30 wall's card drop onto a folder section and
// the card menu's move-to-folder land here. Filing
// only — identity, versions and references stay.
fn post_modules_by_id_purge(local: &LocalStore, id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    store.purge_module_record(id)?;
    Ok(json!({ "ok": true }))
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
fn post_modules_by_id_folder(local: &LocalStore, body: &Value, id: &str) -> Result<Value, String> {
    let folder = body
        .get("folder_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let store = local.store.lock().unwrap();
    // An organization module's re-file (the module cut paste,
    // line E) rides the server folder route; a locally held
    // module is re-filed here and never reaches REST.
    if store.get_module_record(id)?.is_none() {
        return Err(UNHANDLED.to_string());
    }
    store.update_module_folder(id, folder)?;
    let module = store
        .get_module_record(id)?
        .ok_or_else(|| "模块不存在".to_string())?;
    Ok(json!({ "module": module }))
}

// Return the module to the automatic mode
// （保持最新）: clear the in-use pin so the
// resolution derives the greatest active
// formal number again (line YC). The #31
// version section's 保持最新 button lands here.
fn post_modules_by_id_in_use_pin(local: &LocalStore, body: &Value, id: &str) -> Result<Value, String> {
    let version_id = body
        .get("version_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut store = local.store.lock().unwrap();
    let module = store.set_module_in_use_pin(id, version_id)?;
    Ok(json!({ "module": module }))
}

// Combine whole modules into one new module
// (line XT-2, gap G3): each source contributes the
// version its wall card presents and survives
// untouched — the opposite of a merge, and never
// routed through one.
fn post_modules_by_id_in_use_pin_clear(local: &LocalStore, id: &str) -> Result<Value, String> {
    let mut store = local.store.lock().unwrap();
    let module = store.clear_module_in_use_pin(id)?;
    Ok(json!({ "module": module }))
}

// Reseat a batch of modules inside their shared
// home folder group (line WK): the #30 wall's
// in-wall drag sort. Filing is never touched here —
// the core refuses a cross-folder batch whole, and
// the wall re-files a cross-group drop through the
// folder route above before it reseats.
fn post_modules_combine(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn post_modules_reseat(local: &LocalStore, body: &Value) -> Result<Value, String> {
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
    // The paste landing seam (line E): a batch this library
    // holds none of is an organization batch and reseats on
    // the server route; a mixed batch can reseat on neither
    // side whole and is refused here; a locally held batch
    // (and the empty no-op) stays local.
    let held = ids
        .iter()
        .filter(|id| {
            store
                .get_module_record(id)
                .map(|m| m.is_some())
                .unwrap_or(false)
        })
        .count();
    if !ids.is_empty() && held == 0 {
        return Err(UNHANDLED.to_string());
    }
    if held != ids.len() {
        return Err("要重排的模块不在同一库中".into());
    }
    store.reseat_modules(&ids, before)?;
    Ok(json!({ "reseated": ids.len() }))
}

/// The page order an imported fingerprint sequence takes
/// inside a version's own sequence: for each imported
/// position, the slot it occupies in the version. An
/// identity order (same sequence) and a sequence the
/// version does not hold whole both answer empty — only
/// a true permutation is reported, which is exactly the
/// shape a custom-order index would carry. Duplicate
/// fingerprints consume distinct slots in order.
fn import_page_order(imported: &[String], version_pages: &[String]) -> Vec<usize> {
    if imported.len() != version_pages.len() || imported.is_empty() {
        return Vec::new();
    }
    let mut used = vec![false; version_pages.len()];
    let mut order = Vec::with_capacity(imported.len());
    for fingerprint in imported {
        let Some(slot) = version_pages
            .iter()
            .enumerate()
            .find(|(i, fp)| !used[*i] && *fp == fingerprint)
            .map(|(i, _)| i)
        else {
            return Vec::new();
        };
        used[slot] = true;
        order.push(slot);
    }
    if order.iter().copied().eq(0..order.len()) {
        Vec::new()
    } else {
        order
    }
}

/// Placement facts for one landed into-existing import
/// block (ruling 2026-12-21): whether the block reused a
/// standing version (its id already stood in the module
/// before the commit), the language group the block's
/// pages match, and the permutation the imported order
/// takes inside that group. Core's commit returns only
/// (version, count), so the dispatch derives these from
/// the pre-commit snapshot and the opened fingerprints —
/// the completion prompt (reuse wording, custom-order
/// index offer) reads them off the response.
fn import_placement(
    store: &qimu_core::store::Store,
    pre_version_ids: &[String],
    version: &qimu_core::module_model::ModuleVersion,
    imported_fingerprints: &[String],
) -> (bool, String, Vec<usize>) {
    let reused = pre_version_ids.iter().any(|id| id == &version.id);
    let languages = store.list_module_languages(&version.id).unwrap_or_default();
    for group in &languages {
        let pages = store
            .list_module_pages(&version.id, &group.language)
            .unwrap_or_default();
        let fingerprints: Vec<String> =
            pages.iter().map(|p| p.fingerprint.clone()).collect();
        if fingerprints.len() == imported_fingerprints.len() {
            let order = import_page_order(imported_fingerprints, &fingerprints);
            // A whole-set match in any order: the group is
            // the block's landing group whether the order
            // came back identity (empty) or a permutation.
            let mut a = fingerprints.clone();
            let mut b = imported_fingerprints.to_vec();
            a.sort();
            b.sort();
            if a == b {
                return (reused, group.language.clone(), order);
            }
        }
    }
    let language = languages
        .first()
        .map(|g| g.language.clone())
        .unwrap_or_default();
    (reused, language, Vec::new())
}

/// Withdraw the permutation index core's into-existing
/// commit builds on its own (ruling 2026-12-21: a
/// reordered reuse only gets its custom-order index when
/// the user confirms the completion prompt — the client
/// then builds it through the standing index routes).
/// The index is identified by diffing the index list
/// across the commit under the store lock; it is binned
/// and purged, and a failure to withdraw is reported to
/// the caller instead of silently leaving it standing.
fn withdraw_auto_permutation_index(
    store: &mut qimu_core::store::Store,
    pre_index_ids: &[String],
) -> Result<(), String> {
    let now = store.list_module_indexes()?;
    for index in now.iter().filter(|ix| !pre_index_ids.contains(&ix.id)) {
        store.delete_module_index(&index.id)?;
        store.purge_module_index(&index.id)?;
    }
    Ok(())
}

fn post_modules_by_module_id_import_pptx(local: &LocalStore, body: &Value, module_id: &str) -> Result<Value, String> {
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
    // Placement snapshot (ruling 2026-12-21): the
    // module's standing version ids and the index list,
    // read before the commit so the response can name
    // reuse and withdraw core's auto permutation index.
    let pre_version_ids: Vec<String> = store
        .list_module_versions(module_id)
        .unwrap_or_default()
        .into_iter()
        .map(|v| v.id)
        .collect();
    let pre_index_ids: Vec<String> = store
        .list_module_indexes()
        .unwrap_or_default()
        .into_iter()
        .map(|ix| ix.id)
        .collect();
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
        let block_fingerprints: Vec<Vec<String>> = plan
            .iter()
            .map(|block| {
                block
                    .pages
                    .iter()
                    .filter_map(|i| opened.pages.get(*i))
                    .map(|p| p.fingerprint.clone())
                    .collect()
            })
            .collect();
        let landed =
            store.commit_module_import_planned(module_id, &opened, &plan, &bytes)?;
        let page_count: usize = landed.iter().map(|(_, n)| *n).sum();
        let mut any_permutation = false;
        let versions: Vec<Value> = landed
            .into_iter()
            .enumerate()
            .map(|(n, (version, count))| {
                let (reused, lang, order) = import_placement(
                    &store,
                    &pre_version_ids,
                    &version,
                    block_fingerprints.get(n).map(Vec::as_slice).unwrap_or(&[]),
                );
                any_permutation |= !order.is_empty();
                json!({
                    "version": version, "page_count": count,
                    "reused": reused, "language": lang, "page_order": order,
                })
            })
            .collect();
        let mut warning = String::new();
        if any_permutation {
            if let Err(e) = withdraw_auto_permutation_index(&mut store, &pre_index_ids) {
                warning = format!("自动排列索引未能撤下：{e}");
            }
        }
        return Ok(json!({
            "versions": versions, "page_count": page_count,
            "index_warning": warning,
        }));
    }
    // One-shot: open here so the imported fingerprint
    // sequence is known for the placement facts — the
    // same open + commit sequence import_module_pptx
    // itself runs.
    if store.get_module_record(module_id)?.is_none() {
        return Err("模块不存在".into());
    }
    // Core derives the stem from the filename itself
    // (line A): pass the real filename so the import
    // ledger records it whole.
    let opened = store.open_module_import(&bytes, language, filename)?;
    let imported: Vec<String> =
        opened.pages.iter().map(|p| p.fingerprint.clone()).collect();
    let (version, page_count) = store.commit_module_import(module_id, &opened, &bytes)?;
    let (reused, lang, order) =
        import_placement(&store, &pre_version_ids, &version, &imported);
    let mut warning = String::new();
    if !order.is_empty() {
        if let Err(e) = withdraw_auto_permutation_index(&mut store, &pre_index_ids) {
            warning = format!("自动排列索引未能撤下：{e}");
        }
    }
    Ok(json!({
        "version": version,
        "page_count": page_count,
        "reused": reused,
        "language": lang,
        "page_order": order,
        "index_warning": warning,
    }))
}

fn post_module_imports_open(local: &LocalStore, body: &Value) -> Result<Value, String> {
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
    // Real filename, not the stem (line A): core
    // derives the stem and the ledger keeps the whole
    // name. An unnamed deck keeps the standing fallback.
    let open_name = if filename.trim().is_empty() {
        "未命名"
    } else {
        filename
    };
    let mut store = local.store.lock().unwrap();
    let opened = store.open_module_import(&bytes, language, open_name)?;
    let report = store.check_module_import_duplicate(&opened)?;
    let plan = opened.plan.clone();
    Ok(json!({
        "opened": opened,
        "plan": plan,
        "duplicate": report.matched,
        "incomparable_indexes": report.incomparable_indexes
    }))
}

fn post_module_imports_commit(local: &LocalStore, body: &Value) -> Result<Value, String> {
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
    let page_count: usize = landed.iter().map(|(_, _, n, _, _)| *n).sum();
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
        .map(|(module, version, count, _language, placement)| {
            json!({ "module": module, "version": version, "page_count": count, "reused": placement.reused, "page_order": placement.page_order })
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

fn get_module_imports_index_failures(local: &LocalStore) -> Result<Value, String> {
    // The durable index_failed records (line P5-5):
    // imports whose content landed but whose
    // auto-index build failed, kept for retry or
    // dismissal (design V2 §4.3, amendment note 5).
    let store = local.store.lock().unwrap();
    let failures = store.list_import_index_failures()?;
    Ok(json!({ "failures": failures }))
}

fn post_module_imports_index_failures_by_failure_id_retry(local: &LocalStore, failure_id: &str) -> Result<Value, String> {
    // Rebuild one recorded auto-index from its
    // stored payload; success clears the record.
    let mut store = local.store.lock().unwrap();
    let index_id =
        store.retry_import_index_failure(failure_id, &local.owner.display_name)?;
    let index_name = store.get_module_index(&index_id)?.map(|index| index.name);
    Ok(json!({ "index_id": index_id, "index_name": index_name }))
}

fn post_module_imports_index_failures_by_failure_id_dismiss(local: &LocalStore, failure_id: &str) -> Result<Value, String> {
    // Give up on one recorded auto-index; the
    // imported content is not touched.
    let store = local.store.lock().unwrap();
    store.dismiss_import_index_failure(failure_id)?;
    Ok(json!({ "ok": true }))
}

fn post_module_imports_open_lazy(local: &LocalStore, body: &Value) -> Result<Value, String> {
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

fn get_module_imports_pending(local: &LocalStore) -> Result<Value, String> {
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

fn post_module_imports_by_pending_id_split(local: &LocalStore, body: &Value, pending_id: &str) -> Result<Value, String> {
    // Land one page of a lazy import (or re-drive
    // its completion jump): with `index`, that
    // page; without, the first page still pending.
    // Each landing is its own transaction; the
    // completing step builds the auto-index and
    // deletes the record. With `batch_ms` (perf line
    // P4) the step instead lands pages in deck order
    // until the budget elapses, the deck loaded once
    // for the batch — the client's large-deck road,
    // regaining control per batch for progress. The
    // budget is clamped so one call can never hold
    // the store lock unboundedly.
    let index = body
        .get("index")
        .and_then(Value::as_u64)
        .map(|i| i as usize);
    let batch_ms = body
        .get("batch_ms")
        .and_then(Value::as_u64)
        .map(|ms| ms.min(5_000));
    let mut store = local.store.lock().unwrap();
    let outcome = match (index, batch_ms) {
        (None, Some(ms)) => store.split_module_import_batch(
            pending_id,
            &local.owner.display_name,
            std::time::Duration::from_millis(ms),
        )?,
        _ => store.split_module_import_page(pending_id, index, &local.owner.display_name)?,
    };
    Ok(
        serde_json::to_value(outcome)
            .map_err(|e| format!("懒拆结果序列化失败：{e}"))?,
    )
}

fn delete_module_imports_by_pending_id(local: &LocalStore, pending_id: &str) -> Result<Value, String> {
    // The design §8.1 spelling of the dismissal;
    // the handler semantics live here.
    let mut store = local.store.lock().unwrap();
    store.dismiss_module_lazy_import(pending_id)?;
    Ok(json!({ "ok": true }))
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
