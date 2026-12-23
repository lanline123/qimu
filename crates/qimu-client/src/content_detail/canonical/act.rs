//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(crate) fn run_canonical_act(
        &mut self,
        unit_id: &str,
        st: &mut UnitState,
        act: CanonicalAct,
    ) {
        // Only the editor-open act leaves a dialog standing;
        // every other successful act closes the face's panel
        // before the reload (whose session carry-over would
        // otherwise resurrect it).
        let opens_editor = matches!(
            act,
            CanonicalAct::OpenPageEditor { .. }
                | CanonicalAct::OpenPageLight { .. }
                | CanonicalAct::OpenFullEditor { .. }
        );
        let result: Result<Option<String>, String> = (|| {
            match act {
                CanonicalAct::SelectVersion(version_id) => {
                    // Clicking a version card activates that
                    // version for the face (user ruling
                    // 2026-12-11): the 页面缩略图 section
                    // above shows the clicked version's
                    // page set in the presented language —
                    // it is not fixed on the in-use
                    // version. Refill the shown pages
                    // here, on the act itself, so the
                    // thumbnails switch with the click
                    // rather than only when the trailing
                    // snapshot reload lands; the reload
                    // still follows and reconciles. This
                    // activation is view-only: it never
                    // pins the in-use version (使用 /
                    // 在用 keep that seat).
                    if let Some(mut cu) = st.canonical.take() {
                        let changed =
                            cu.selected_version.as_deref() != Some(version_id.as_str());
                        cu.selected_version = Some(version_id);
                        cu.dialog = None;
                        if changed {
                            cu.selected_refs.clear();
                            cu.selection_group.clear();
                            self.fill_canonical_pages(&mut cu);
                        }
                        st.canonical = Some(cu);
                    }
                    Ok(None)
                }
                CanonicalAct::PinInUse(version_id) => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/in-use-pin"),
                        Some(json!({ "version_id": version_id })),
                    )
                    .map_err(|e| e.to_string())?;
                    // The face presents the version it just
                    // pinned: the selection follows the pin
                    // into the reload (the standing carry
                    // keeps it standing).
                    if let Some(cu) = &mut st.canonical {
                        cu.selected_version = Some(version_id);
                        cu.dialog = None;
                    }
                    Ok(Some(tr("已设为在用").to_string()))
                }
                CanonicalAct::ClearInUsePin => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/in-use-pin/clear"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    // Back in the automatic mode, the face
                    // lands on the derived in-use version —
                    // the same default a fresh open takes.
                    if let Some(cu) = &mut st.canonical {
                        cu.selected_version = canonical_default_version(&cu.versions);
                        cu.dialog = None;
                    }
                    Ok(Some(tr("已恢复保持最新").to_string()))
                }
                CanonicalAct::Formalize {
                    version_id,
                    increment,
                } => {
                    let resp = self
                        .call_work(
                            "POST",
                            &format!("/v1/module-versions/{version_id}/formalize"),
                            Some(json!({ "increment": increment })),
                        )
                        .map_err(|e| e.to_string())?;
                    let number = resp
                        .get("version")
                        .map(|v| s(v, "number"))
                        .unwrap_or_default();
                    Ok(Some(format!("{} v{number}", tr("已转正为"))))
                }
                CanonicalAct::Republish { version_id, number } => {
                    let resp = self
                        .call_work(
                            "POST",
                            &format!("/v1/module-versions/{version_id}/republish"),
                            Some(json!({ "number": number })),
                        )
                        .map_err(|e| e.to_string())?;
                    let new_version = resp.get("version").cloned().unwrap_or(Value::Null);
                    let new_id = s(&new_version, "id");
                    let new_number = s(&new_version, "number");
                    // The face presents the version it just
                    // published: the selection follows into
                    // the reload, as PinInUse's does.
                    if !new_id.is_empty() {
                        if let Some(cu) = &mut st.canonical {
                            cu.selected_version = Some(new_id);
                            cu.dialog = None;
                        }
                    }
                    Ok(Some(format!("{} v{new_number}", tr("已重新发布为"))))
                }
                CanonicalAct::MoveVersion {
                    version_id,
                    ordered_ids,
                    increment,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/versions/reorder"),
                        Some(json!({
                            "moved_version_id": version_id,
                            "ordered_version_ids": ordered_ids,
                            "increment": increment,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已移动版本").to_string()))
                }
                CanonicalAct::Merge {
                    subject_id,
                    consumed_id,
                } => self
                    .merge_version_into(&subject_id, &consumed_id)
                    .map(Some),
                CanonicalAct::MergePages {
                    winner_id,
                    loser_id,
                } => {
                    let resp = self
                        .call_work(
                            "POST",
                            "/v1/module-pages/merge",
                            Some(json!({
                                "winner_id": winner_id,
                                "loser_id": loser_id,
                            })),
                        )
                        .map_err(|e| e.to_string())?;
                    // Line YS: the merge joins the
                    // application history — the outcome's
                    // merge record id is the undo's handle
                    // (the core unmerge is its inverse).
                    let merge_id = s(resp.get("record").unwrap_or(&Value::Null), "id");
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
                                winner_id: winner_id.clone(),
                                loser_id: loser_id.clone(),
                                author: "local".to_string(),
                                moved_refs,
                            },
                        );
                    }
                    Ok(Some(tr("已合并页面：被合并页面的引用已全部改指保留页").to_string()))
                }
                CanonicalAct::ClipCopyVersions { version_ids } => {
                    let count = version_ids.len();
                    let versions = version_ids
                        .iter()
                        .map(|vid| crate::page_ref_state::ClipVersion {
                            module_id: unit_id.to_string(),
                            version_id: vid.clone(),
                        })
                        .collect();
                    // 来源身份与版本区缝同形（第二批线 A）。
                    let source = crate::page_ref_state::ListId::versions(unit_id);
                    self.page_ref.clipboard.set_copy_versions(versions, source);
                    Ok(Some(format!("已复制 {count} 个版本。粘贴到模块将共享页面，粘贴到索引将固定版本")))
                }
                CanonicalAct::ClipCutVersions { version_ids } => {
                    let count = version_ids.len();
                    let versions = version_ids
                        .iter()
                        .map(|vid| crate::page_ref_state::ClipVersion {
                            module_id: unit_id.to_string(),
                            version_id: vid.clone(),
                        })
                        .collect();
                    // 来源身份与版本区缝同形（第二批线 A）。
                    let source = crate::page_ref_state::ListId::versions(unit_id);
                    self.page_ref.clipboard.set_cut_versions(versions, source);
                    Ok(Some(format!(
                        "已剪切 {count} 个版本。移走最后一个正式版会直接合并整个模块（此路径豁免合并确认弹窗）（含剩余草稿），其他跨模块移动转为草稿。粘贴到索引只添加引用"
                    )))
                }
                CanonicalAct::IndependentDraft(source) => {
                    let result = self.call_work("POST", &format!("/v1/modules/{unit_id}/versions/copy"),
                        Some(json!({"source_version_id":source,"independent":true})))?;
                    if let Some(cu) = st.canonical.as_mut() {
                        cu.selected_version = Some(s(&result["version"], "id"));
                    }
                    Ok(Some("已创建独立草稿，页面修改不会同步回来源".into()))
                }
                CanonicalAct::ClipPaste => {
                    if self.has_cut_module_for_paste() {
                        return self.canonical_paste_cut_module(unit_id).map(Some);
                    }
                    self.clip_paste_internal();
                    Ok(None)
                }
                CanonicalAct::TrashVersion(version_id) => {
                    let result = self.call_work(
                        "DELETE",
                        &format!("/v1/module-versions/{version_id}"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    // Line YS: the delete joins the
                    // application history — its undo is the
                    // bin restore of the same version.
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::VersionsTrashed {
                            version_ids: vec![version_id.clone()],
                        },
                    );
                    // The bin page's freshness is the
                    // standing loaded flag: a version
                    // trashed here invalidates its list.
                    self.trash.loaded = false;
                    let count=result["converted"].as_i64().unwrap_or(0);
                    if count>0 {return Ok(Some(craft_i18n::fmt(tr("版本已移入回收站，{count} 处引用已改为跟随最新版本。无正式版本时保留占位。"),&[("count",&count.to_string())])))}
                    Ok(Some(tr("版本已移入回收站").to_string()))
                }
                CanonicalAct::RestoreVersion(version_id) => {
                    let resp = self
                        .call_work(
                            "POST",
                            &format!("/v1/module-versions/{version_id}/restore"),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    // Ruling 2026-12-05 23:48: a restore whose
                    // original number was taken renumbers by
                    // the standing generation rule — and the
                    // user is told.
                    let renumbered = resp
                        .get("renumbered")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if renumbered {
                        let original = resp
                            .get("original_number")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let new_number = resp
                            .get("version")
                            .map(|v| s(v, "number"))
                            .unwrap_or_default();
                        Ok(Some(format!(
                            "{} v{original} {} v{new_number}",
                            tr("已恢复；原版本号"),
                            tr("已被占用，自动改号为")
                        )))
                    } else {
                        Ok(Some(tr("已从回收站恢复").to_string()))
                    }
                }
                CanonicalAct::PurgeVersion(version_id) => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/purge"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已彻底删除").to_string()))
                }
                CanonicalAct::AddPage {
                    version_id,
                    language,
                    title,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/pages"),
                        Some(json!({
                            "language": language,
                            "content_hash": "",
                            "title": title,
                            "description": "",
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已新建页面").to_string()))
                }
                CanonicalAct::ReferencePage {
                    version_id,
                    language,
                    page_id,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/page-references"),
                        Some(json!({
                            "language": language,
                            "page_id": page_id,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已引用该页面（共享同一实体）").to_string()))
                }
                CanonicalAct::RemoveReference(reference_id) => {
                    // Through the unified service (line W):
                    // the deletion is validated as one plan
                    // and recorded for undo (§9).
                    let pages = st
                        .canonical
                        .as_ref()
                        .map(|cu| cu.pages.clone())
                        .unwrap_or_default();
                    self.page_ref_delete(&pages, &[reference_id])?;
                    Ok(Some(tr("已移除引用").to_string()))
                }
                CanonicalAct::CreateAssembly { name, page_ids } => {
                    // A purely local working object (line
                    // ZC): the local dispatch arm is the only
                    // arm, and the receipt names the panel
                    // where the assembly is viewed, reordered
                    // and exported.
                    let resp = self
                        .call_work(
                            "POST",
                            "/v1/module-assemblies",
                            Some(json!({ "name": name, "page_ids": page_ids })),
                        )
                        .map_err(|e| e.to_string())?;
                    let saved = resp
                        .get("assembly")
                        .map(|a| s(a, "name"))
                        .unwrap_or(name);
                    Ok(Some(format!("{}「{}」", tr("已存为拼装"), saved)))
                }
                CanonicalAct::RenameVersion { version_id, name } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/rename"),
                        Some(json!({ "name": name })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已重命名").to_string()))
                }
                CanonicalAct::AddLanguage {
                    version_id,
                    language,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/languages"),
                        Some(json!({ "language": language })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已添加语言组").to_string()))
                }
                CanonicalAct::RemoveLanguage {
                    version_id,
                    language,
                } => {
                    self.call_work(
                        "DELETE",
                        &format!("/v1/module-versions/{version_id}/languages/{language}"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已删除语言组").to_string()))
                }
                CanonicalAct::ReorderPages {
                    version_id,
                    language,
                    ordered_reference_ids,
                } => {
                    // Through the unified service (line W):
                    // the outcome carries both orders, which
                    // is exactly the history record (§9.2).
                    let group_id = st.canonical.as_ref().and_then(|cu| {
                        cu.versions
                            .iter()
                            .find(|v| v.id == version_id)
                            .and_then(|v| {
                                v.languages
                                    .iter()
                                    .find(|l| l.language == language)
                            })
                            .map(|l| l.page_group_id.clone())
                    });
                    let body = match &group_id {
                        Some(group_id) => json!({
                            "group_id": group_id,
                            "ordered_reference_ids": ordered_reference_ids,
                        }),
                        None => json!({
                            "version_id": &version_id,
                            "language": &language,
                            "ordered_reference_ids": ordered_reference_ids,
                        }),
                    };
                    let resp = self
                        .call_work("POST", "/v1/page-ref-ops/reorder", Some(body))
                        .map_err(|e| e.to_string())?;
                    let record =
                        reorder_record_from_outcome(&resp, &version_id, &language);
                    PAGE_REF_HISTORY.lock().unwrap().record(record);
                    Ok(None)
                }
                CanonicalAct::OpenPageRevisions {
                    page_id,
                    page_title,
                } => {
                    // Line B1c: the panel is an overlay
                    // over this face; the unit id rides
                    // along so closing after a restore /
                    // publish reloads the wall.
                    self.open_page_revisions(
                        page_id,
                        page_title,
                        unit_id.to_string(),
                    );
                    Ok(None)
                }
                CanonicalAct::OpenPageEditor { page_id } => {
                    // The editor opens on the canonical
                    // content read (§ S5): the bytes route
                    // proves the content is there and names
                    // its size for the panel.
                    let resp = self
                        .call_work(
                            "GET",
                            &format!("/v1/module-pages/{page_id}/content"),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    let size = resp
                        .get("size")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .max(0) as usize;
                    if let Some(cu) = &mut st.canonical {
                        if let Some(page) =
                            cu.pages.iter().find(|p| p.id == page_id).cloned()
                        {
                            cu.edit_title = page.title.clone();
                            cu.edit_desc = page.description.clone();
                            cu.edit_notes = page.notes_text.clone();
                            cu.edit_content_size = Some(size);
                            cu.dialog = Some(CanonicalDialog::EditPage { page_id });
                            cu.edit_panel_scroll_pending = true;
                        }
                    }
                    Ok(None)
                }
                CanonicalAct::OpenPageLight { version_id, slot } => {
                    // The drill seat (the #20.1.1 entry
                    // tiles' landing): the #105 canonical
                    // light over the shown version, on the
                    // clicked page's slot. A failed open
                    // keeps the standing not-ready report
                    // the other light doors use.
                    if self.open_canonical_light(&version_id, slot) {
                        Ok(None)
                    } else {
                        Err("该页的版本信息未就绪，无法打开预览".to_string())
                    }
                }
                CanonicalAct::OpenFullEditor { version_id } => {
                    // The spec comes from this face's own
                    // snapshot: the module record names the
                    // module, the version row its kind and
                    // number; the edited group is the global
                    // content-language preference's landing
                    // (the editor's load resolves it through
                    // the unified fallback chain). The entry
                    // page is the face's first selected
                    // reference in the shown group's
                    // presentation order when the opened
                    // version is the shown one, else the
                    // group's first page.
                    let cu = st
                        .canonical
                        .as_ref()
                        .ok_or_else(|| "内容未加载".to_string())?;
                    let version = cu
                        .versions
                        .iter()
                        .find(|v| v.id == version_id)
                        .ok_or_else(|| "版本不存在".to_string())?;
                    let page = if cu.selected_version.as_deref() == Some(version_id.as_str())
                    {
                        cu.selected_in_shown_order()
                            .first()
                            .and_then(|first| {
                                cu.pages
                                    .iter()
                                    .position(|p| p.reference_id == first.reference_id)
                            })
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let spec = crate::full_editor::CanonEditorSpec {
                        module_id: unit_id.to_string(),
                        module_name: s(&cu.module, "name"),
                        version_id: version_id.clone(),
                        kind: version.kind.clone(),
                        number: version.number.clone(),
                        language: self.pref_lang(),
                    };
                    self.open_canonical_page_editor(spec, page);
                    Ok(None)
                }
                CanonicalAct::SavePageMeta {
                    page_id,
                    reference_id,
                    scope,
                    content_hash,
                    title,
                    description,
                    notes_text,
                } => {
                    // Line B1b: the picked scope rides the
                    // same PUT through the page_edit_scope
                    // adapter; a narrower scope counts as
                    // landed only on the backend's echo.
                    let mut body = json!({
                        "content_hash": content_hash,
                        "title": title,
                        "description": description,
                        "notes_text": notes_text,
                    });
                    crate::page_edit_scope::merge_scope_fields(
                        &mut body,
                        scope,
                        &reference_id,
                    );
                    let response = self
                        .call_work(
                            "PUT",
                            &format!("/v1/module-pages/{page_id}"),
                            Some(body),
                        )
                        .map_err(|e| e.to_string())?;
                    if !crate::page_edit_scope::scope_acknowledged(
                        &response, scope,
                    ) {
                        return Err(tr(
                            "后端尚未确认所选保存范围，这次修改可能已按「更新所有引用」生效，请核对其他引用位置。",
                        )
                        .to_string());
                    }
                    Ok(Some(scope.landed_message(false)))
                }
                CanonicalAct::ReplacePageContent {
                    page_id,
                    reference_id,
                    scope,
                    data_base64,
                    title,
                    description,
                    notes_text,
                } => {
                    let mut body = json!({
                        "data_base64": data_base64,
                        "fingerprint": "",
                        "title": title,
                        "description": description,
                        "notes_text": notes_text,
                    });
                    crate::page_edit_scope::merge_scope_fields(
                        &mut body,
                        scope,
                        &reference_id,
                    );
                    let response = self
                        .call_work(
                            "PUT",
                            &format!("/v1/module-pages/{page_id}"),
                            Some(body),
                        )
                        .map_err(|e| e.to_string())?;
                    if !crate::page_edit_scope::scope_acknowledged(
                        &response, scope,
                    ) {
                        return Err(tr(
                            "后端尚未确认所选保存范围，这次修改可能已按「更新所有引用」生效，请核对其他引用位置。",
                        )
                        .to_string());
                    }
                    Ok(Some(scope.landed_message(true)))
                }
                CanonicalAct::OpenTranslationLinks {
                    page_id,
                    page_title,
                } => {
                    // Read the page's associations and the
                    // shown version's other-group candidates,
                    // then arm the panel in the session
                    // state; the trailing reload carries it
                    // (preserve_session_from) while its page
                    // stands in the shown group.
                    let panel =
                        self.fetch_translation_panel(st, &page_id, &page_title)?;
                    if let Some(cu) = &mut st.canonical {
                        cu.translation_panel = Some(panel);
                    }
                    Ok(None)
                }
                CanonicalAct::LinkTranslation {
                    source_page_id,
                    target_page_id,
                } => {
                    self.call_work(
                        "POST",
                        "/v1/module-pages/translation-links",
                        Some(json!({
                            "source_page_id": source_page_id,
                            "target_page_id": target_page_id,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    self.refresh_translation_panel(st);
                    Ok(Some(tr("已建立翻译关联").to_string()))
                }
                CanonicalAct::UnlinkTranslation { link_id } => {
                    self.call_work(
                        "DELETE",
                        &format!("/v1/module-pages/translation-links/{link_id}"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    self.refresh_translation_panel(st);
                    Ok(Some(tr("已解除翻译关联").to_string()))
                }
                CanonicalAct::ReviewTranslationLink { link_id } => {
                    self.call_work(
                        "POST",
                        &format!(
                            "/v1/module-pages/translation-links/{link_id}/review"
                        ),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    self.refresh_translation_panel(st);
                    Ok(Some(tr("已标记复核").to_string()))
                }
                CanonicalAct::CheckTranslationNumbers { link_id } => {
                    // Report-only (line C): read the pair's
                    // numeric verdict and raise the report
                    // window; neither page is edited and the
                    // link's stale state stands.
                    let resp = self
                        .call_work(
                            "GET",
                            &format!(
                                "/v1/module-pages/translation-links/{link_id}/number-check"
                            ),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    let report: qimu_core::numcheck::NumCheckReport =
                        serde_json::from_value(
                            resp.get("report").cloned().unwrap_or(Value::Null),
                        )
                        .map_err(|e| e.to_string())?;
                    let title = |key: &str| {
                        resp.get("link")
                            .and_then(|l| l.get(key))
                            .and_then(Value::as_str)
                            .filter(|t| !t.is_empty())
                            .unwrap_or("（无标题）")
                            .to_string()
                    };
                    self.open_numcheck_report(
                        title("source_title"),
                        title("target_title"),
                        report,
                    );
                    Ok(None)
                }
                CanonicalAct::ReviewPageTranslations { page_id } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-pages/{page_id}/translation-review"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    self.refresh_translation_panel(st);
                    Ok(Some(tr("已标记复核，待更新已清除").to_string()))
                }
            }
        })();
        match result {
            Ok(msg) => {
                if let Some(msg) = msg {
                    self.say(msg);
                }
                if !opens_editor {
                    if let Some(cu) = &mut st.canonical {
                        cu.dialog = None;
                        cu.purge_armed = None;
                    }
                }
                self.reload_unit_detail(unit_id);
            }
            Err(e) => {
                self.say(format!("{}：{e}", tr("操作失败")));
            }
        }
    }

    /// Read one page's translation associations plus the
    /// shown version's other-language-group pages as link
    /// candidates (line C). Candidates exclude the page
    /// itself; a same-entity reference in another group is
    /// the same page, never its own translation.
    fn fetch_translation_panel(
        &mut self,
        st: &UnitState,
        page_id: &str,
        page_title: &str,
    ) -> Result<TranslationLinkPanel, String> {
        let resp = self
            .call_work(
                "GET",
                &format!("/v1/module-pages/{page_id}/translation-links"),
                None,
            )
            .map_err(|e| e.to_string())?;
        let links = resp
            .get("links")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|l| TranslationLinkRow {
                id: s(l, "id"),
                source_page_id: s(l, "source_page_id"),
                target_page_id: s(l, "target_page_id"),
                source_title: s(l, "source_title"),
                target_title: s(l, "target_title"),
                stale: l
                    .get("stale")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
            .collect();
        let mut candidates = Vec::new();
        if let Some(cu) = &st.canonical {
            if let Some(version) = cu.selected().cloned() {
                for group in &version.languages {
                    if group.language == cu.pages_language {
                        continue;
                    }
                    let path = format!(
                        "/v1/module-versions/{}/pages?language={}",
                        version.id, group.language
                    );
                    if let Ok(resp) = self.call_work("GET", &path, None) {
                        let (resolved, _fallback, pages) =
                            canonical_pages_from(&resp);
                        if resolved != group.language {
                            continue;
                        }
                        for page in pages {
                            if page.id != page_id {
                                candidates.push(TranslationCandidate {
                                    page_id: page.id,
                                    language: group.language.clone(),
                                    title: page.title,
                                });
                            }
                        }
                    }
                }
            }
        }
        Ok(TranslationLinkPanel {
            page_id: page_id.to_string(),
            page_title: page_title.to_string(),
            links,
            candidates,
        })
    }

    /// Re-read the standing panel's rows after one of its
    /// own writes, so the modal the reload carries over
    /// shows the association set as it now stands. A
    /// failed re-read keeps the standing rows rather than
    /// closing the panel under the user.
    fn refresh_translation_panel(&mut self, st: &mut UnitState) {
        let standing = st
            .canonical
            .as_ref()
            .and_then(|cu| cu.translation_panel.clone());
        if let Some(panel) = standing {
            if let Ok(fresh) =
                self.fetch_translation_panel(st, &panel.page_id, &panel.page_title)
            {
                if let Some(cu) = &mut st.canonical {
                    cu.translation_panel = Some(fresh);
                }
            }
        }
    }
}
