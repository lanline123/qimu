//! Local-first dispatch for the canonical module/version/page/index model.
use super::*;
use qimu_core::module_model::{
    ModuleIndexEntry, ModuleVersion, VersionKind, VersionMergeRequest,
};

pub(super) fn dispatch(
    local: &LocalStore,
    method: &str,
    seg: &[&str],
    body: &Value,
) -> Option<Result<Value, String>> {
    let result = match (method, seg) {
        ("GET", ["v1", "modules"]) => {
            let store = local.store.lock().unwrap();
            store.list_module_records().map(|modules| json!({ "modules": modules }))
        }
        ("POST", ["v1", "modules"]) => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
            let description = body.get("description").and_then(Value::as_str).unwrap_or_default();
            let group = body.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
                .unwrap_or(&local.default_group_id);
            let folder = body.get("folder_id").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.create_module_in_group(name, description, group, folder)
                .map(|module| json!({ "module": module }))
        }
        ("GET", ["v1", "modules", id]) => {
            let store = local.store.lock().unwrap();
            match store.get_module_record(id)? {
                Some(module) => {
                    let versions = store.list_module_versions(id)?;
                    Ok(json!({ "module": module, "versions": versions }))
                }
                None => Err("模块不存在".into()),
            }
        }
        ("PUT", ["v1", "modules", id]) => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
            let description = body.get("description").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.update_module_record(id, name, description)?;
            store.get_module_record(id)
                .map_err(|e| e)?
                .map(|module| json!({ "module": module }))
                .ok_or_else(|| "模块不存在".into())
        }
        ("POST", ["v1", "modules", module_id, "versions"]) => {
            let kind: VersionKind = serde_json::from_value(
                body.get("kind").cloned().unwrap_or(Value::Null)
            ).map_err(|e| format!("版本类型无效：{e}"))?;
            let number = body.get("number").and_then(Value::as_str);
            let store = local.store.lock().unwrap();
            store.create_module_version(module_id, kind, number)
                .map(|version| json!({ "version": version }))
        }
        ("POST", ["v1", "module-versions", version_id, "formalize"]) => {
            let number = body.get("number").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.formalize_module_version(version_id, number)
                .map(|version| json!({ "version": version }))
        }
        ("DELETE", ["v1", "module-versions", version_id]) => {
            let mut store = local.store.lock().unwrap();
            store.delete_module_version(version_id).map(|_| json!({ "ok": true }))
        }
        ("GET", ["v1", "module-versions", version_id, "languages"]) => {
            let store = local.store.lock().unwrap();
            store.list_module_languages(version_id)
                .map(|languages| json!({ "version_id": version_id, "languages": languages }))
        }
        ("POST", ["v1", "module-versions", version_id, "languages"]) => {
            let language = body.get("language").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.ensure_module_language(version_id, language)
                .map(|(language, page_group)| json!({ "language": language, "page_group": page_group }))
        }
        ("DELETE", ["v1", "module-versions", version_id, "languages", language]) => {
            let store = local.store.lock().unwrap();
            store.delete_module_language(version_id, language).map(|_| json!({ "ok": true }))
        }
        ("POST", ["v1", "module-versions", version_id, "correspondences"]) => {
            let left = body.get("left_group_id").and_then(Value::as_str).unwrap_or_default();
            let right = body.get("right_group_id").and_then(Value::as_str).unwrap_or_default();
            let relation = body.get("relation").and_then(Value::as_str).unwrap_or("corresponds");
            let store = local.store.lock().unwrap();
            store.add_module_group_correspondence(left, right, relation).map(|_| json!({ "ok": true }))
        }
        ("GET", ["v1", "module-versions", version_id, "pages"]) => {
            let language = query_value(seg, "language").unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.list_module_pages(version_id, &language)
                .map(|pages| json!({ "version_id": version_id, "language": language, "pages": pages }))
        }
        ("POST", ["v1", "module-versions", version_id, "pages"]) => {
            let language = body.get("language").and_then(Value::as_str).unwrap_or_default();
            let hash = body.get("content_hash").and_then(Value::as_str).unwrap_or_default();
            let title = body.get("title").and_then(Value::as_str).unwrap_or_default();
            let description = body.get("description").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.append_module_page(version_id, language, hash, title, description)
                .map(|page| json!({ "page": page }))
        }
        ("PUT", ["v1", "module-pages", page_id]) => {
            let hash = body.get("content_hash").and_then(Value::as_str).unwrap_or_default();
            let title = body.get("title").and_then(Value::as_str).unwrap_or_default();
            let description = body.get("description").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.update_module_page(page_id, hash, title, description)
                .map(|_| json!({ "ok": true }))
        }
        ("DELETE", ["v1", "module-pages", page_id]) => {
            let mut store = local.store.lock().unwrap();
            store.delete_module_page(page_id).map(|_| json!({ "ok": true }))
        }
        ("POST", ["v1", "module-versions", version_id, "pages", "reorder"]) => {
            let language = body.get("language").and_then(Value::as_str).unwrap_or_default();
            let ids = body.get("ordered_page_ids").and_then(Value::as_array)
                .into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
            let store = local.store.lock().unwrap();
            store.reorder_module_pages(version_id, language, &ids).map(|_| json!({ "ok": true }))
        }
        ("POST", ["v1", "module-versions", "merge"]) => {
            let req: VersionMergeRequest = serde_json::from_value(body.clone())
                .map_err(|e| format!("合并请求无效：{e}"))?;
            let mut store = local.store.lock().unwrap();
            store.merge_module_versions(&req).map(|outcome| json!({ "outcome": outcome }))
        }
        ("GET", ["v1", "module-indexes"]) => {
            let store = local.store.lock().unwrap();
            store.list_module_indexes().map(|indexes| json!({ "indexes": indexes }))
        }
        ("POST", ["v1", "module-indexes"]) => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
            let group = body.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
                .unwrap_or(&local.default_group_id);
            let folder = body.get("folder_id").and_then(Value::as_str).unwrap_or_default();
            let mut store = local.store.lock().unwrap();
            store.create_module_index_in_group(name, group, folder)
                .map(|index| json!({ "index": index }))
        }
        ("GET", ["v1", "module-indexes", index_id]) => {
            let store = local.store.lock().unwrap();
            match store.get_module_index(index_id)? {
                Some(index) => {
                    let branches = store.list_module_index_branches(index_id)?;
                    Ok(json!({ "index": index, "branches": branches }))
                }
                None => Err("索引不存在".into()),
            }
        }
        ("PUT", ["v1", "module-indexes", index_id]) => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
            let folder = body.get("folder_id").and_then(Value::as_str).unwrap_or_default();
            let store = local.store.lock().unwrap();
            store.update_module_index(index_id, name, folder)?;
            store.get_module_index(index_id)?.map(|index| json!({ "index": index }))
                .ok_or_else(|| "索引不存在".into())
        }
        ("GET", ["v1", "module-indexes", index_id, "branches"]) => {
            let store = local.store.lock().unwrap();
            store.list_module_index_branches(index_id)
                .map(|branches| json!({ "branches": branches }))
        }
        ("POST", ["v1", "module-indexes", index_id, "branches"]) => {
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default();
            let from = body.get("from_branch").and_then(Value::as_str);
            let store = local.store.lock().unwrap();
            store.create_module_index_branch(index_id, name, from).map(|_| json!({ "ok": true }))
        }
        ("GET", ["v1", "module-indexes", index_id, "branches", branch]) => {
            let store = local.store.lock().unwrap();
            let branches = store.list_module_index_branches(index_id)?;
            if !branches.iter().any(|(name, _)| name == branch) {
                return Some(Err("分支不存在".into()));
            }
            match store.get_module_index_branch_head(index_id, branch)? {
                None => Ok(json!({ "branch": branch, "head": null, "entries": [] })),
                Some(commit_id) => {
                    let commit = store.get_module_index_commit(&commit_id)?.ok_or_else(|| "提交不存在".to_string())?;
                    let entries = store.read_module_index_entries(&commit_id)?;
                    Ok(json!({ "branch": branch, "head": commit, "entries": entries }))
                }
            }
        }
        ("GET", ["v1", "module-indexes", index_id, "branches", branch, "commits"]) => {
            let store = local.store.lock().unwrap();
            store.list_module_index_commits(index_id, branch)
                .map(|commits| json!({ "commits": commits }))
        }
        ("POST", ["v1", "module-indexes", index_id, "branches", branch, "commits"]) => {
            let message = body.get("message").and_then(Value::as_str).unwrap_or_default();
            let entries: Vec<ModuleIndexEntry> = serde_json::from_value(
                body.get("entries").cloned().unwrap_or_else(|| json!([]))
            ).map_err(|e| format!("索引条目无效：{e}"))?;
            let mut store = local.store.lock().unwrap();
            let commit_id = store.commit_module_index_entries(index_id, branch, &local.owner.display_name, message, &entries)?;
            let commit = store.get_module_index_commit(&commit_id)?.ok_or_else(|| "提交不存在".to_string())?;
            let entries = store.read_module_index_entries(&commit_id)?;
            Ok(json!({ "commit": commit, "entries": entries }))
        }
        ("GET", ["v1", "module-indexes", index_id, "commits", commit_id]) => {
            let store = local.store.lock().unwrap();
            let commit = store.get_module_index_commit(commit_id)?.ok_or_else(|| "提交不存在".to_string())?;
            if commit.index_id != *index_id { return Some(Err("提交不存在".into())); }
            let entries = store.read_module_index_entries(commit_id)?;
            Ok(json!({ "commit": commit, "entries": entries }))
        }
        _ => return None,
    };
    Some(result)
}

fn query_value(_seg: &[&str], _key: &str) -> Option<String> {
    // The local dispatcher receives the path with its query string stripped.
    None
}
