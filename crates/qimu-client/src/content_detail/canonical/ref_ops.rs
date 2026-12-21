//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// Execute a page-reference delete through the unified
    /// service and record it (§7.3). `pages` is the face's
    /// current rows of the affected group, used to enrich
    /// the removed snapshots (§9.2). Returns how many
    /// references were removed.
    pub(crate) fn page_ref_delete(
        &mut self,
        pages: &[CanonicalPage],
        reference_ids: &[String],
    ) -> Result<usize, String> {
        if reference_ids.is_empty() {
            return Ok(0);
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/delete",
                Some(json!({ "reference_ids": reference_ids })),
            )
            .map_err(|e| e.to_string())?;
        let enrich = enrichment_from_pages(pages);
        let record = delete_record_from_outcome(&resp, &enrich);
        let RefOpRecord::Delete { removed } = &record else {
            return Ok(0);
        };
        let count = removed.len();
        let removed: Vec<(String, String)> = removed
            .iter()
            .map(|r| (r.group_id.clone(), r.reference_id.clone()))
            .collect();
        if count == 0 {
            return Ok(0);
        }
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        // §3.5 last row: deleting the reference an active
        // card target points at clears that target (the
        // Target Manager decides which targets qualify).
        for (group_id, reference_id) in removed {
            let list = ListId::page_group(&group_id);
            self.page_ref
                .target
                .reference_deleted(&list, &reference_id);
        }
        Ok(count)
    }

    /// Execute a paste of the app clipboard's page references
    /// into one page group (spec §5): the target comes from
    /// the Target Manager's paste plan, the copy/move choice
    /// from the Clipboard Manager, the data change from the
    /// unified service, and the record lands in the history
    /// (§7.3). Clipboard/target consumption follows §5.2 via
    /// `PageRefState::on_paste_outcome` on both outcomes.
    /// `pages` / `version_id` / `pages_language` describe the
    /// destination face for the after-card lookup and the
    /// enrichment read.
    pub(crate) fn page_ref_paste(
        &mut self,
        group_id: &str,
        pages: &[CanonicalPage],
        version_id: &str,
        pages_language: &str,
    ) -> Result<String, String> {
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            return Err("剪贴板为空".to_string());
        };
        let items: Vec<ClipItem> = clip.page_items().to_vec();
        if items.is_empty() {
            return Err("剪贴板中没有页面引用".to_string());
        }
        // Target (§5): the seam or the card of THIS face's
        // list, resolved against the shown rows; no target
        // means no paste (never an implicit append).
        let anchor = match self.page_ref.paste_plan(WorkspaceKind::UnitDetail) {
            PasteTargetPlan::AtSeam { anchor, .. } => {
                // The #105 rail's seam lists name their
                // group by (version, language) in the key
                // (light:{version}:{code}); their caller
                // resolves that group and passes its id
                // here, so the group check is the caller's
                // resolution, not this string compare.
                if group_of_list(&anchor.list) != Some(group_id)
                    && !anchor.list.key.starts_with("light:")
                {
                    return Err(
                        "激活的插入位置不属于当前页面组".to_string()
                    );
                }
                json!({
                    "group_id": group_id,
                    "before_reference_id": anchor.before,
                    "after_reference_id": anchor.after,
                })
            }
            PasteTargetPlan::AfterCard { card, .. } => {
                if group_of_list(&card.list) != Some(group_id)
                    && !card.list.key.starts_with("light:")
                {
                    return Err("激活的卡片不属于当前页面组".to_string());
                }
                let after = pages
                    .iter()
                    .position(|p| p.reference_id == card.reference_id)
                    .and_then(|pos| pages.get(pos + 1))
                    .map(|p| p.reference_id.clone());
                json!({
                    "group_id": group_id,
                    "before_reference_id": card.reference_id,
                    "after_reference_id": after,
                })
            }
            PasteTargetPlan::NoTarget => {
                return Err(
                    "没有激活目标：先点击一张页面卡片再粘贴".to_string()
                );
            }
        };
        let source_ids: Vec<String> =
            items.iter().map(|i| i.reference_id.clone()).collect();
        let (path, is_cut) = match clip.op {
            ClipOp::Copy => ("/v1/page-ref-ops/copy", false),
            ClipOp::Cut => ("/v1/page-ref-ops/move", true),
        };
        let resp = match self.call_work(
            "POST",
            path,
            Some(json!({
                "source_reference_ids": source_ids,
                "anchor": anchor,
            })),
        ) {
            Ok(resp) => resp,
            Err(e) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                return Err(e.to_string());
            }
        };
        // Enrich the created snapshots from a fresh read of
        // the destination group (every created row is in
        // it); the removed half of a move enriches from the
        // face's rows where they are visible there.
        let mut enrich = enrichment_from_pages(pages);
        if !version_id.is_empty() && !pages_language.is_empty() {
            let read = format!(
                "/v1/module-versions/{version_id}/pages?language={pages_language}"
            );
            if let Ok(fresh) = self.call_work("GET", &read, None) {
                let (_, _, fresh_pages) = canonical_pages_from(&fresh);
                enrich.extend(enrichment_from_pages(&fresh_pages));
            }
        }
        let record = if is_cut {
            move_record_from_outcome(&resp, &enrich)
        } else {
            copy_record_from_outcome(&resp, &enrich)
        };
        let count = items.len();
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        self.page_ref.on_paste_outcome(if is_cut {
            PasteOutcome::CutMoveSucceeded
        } else {
            PasteOutcome::CopySucceeded
        });
        Ok(if is_cut {
            format!("已移动 {count} 页")
        } else {
            format!("已粘贴 {count} 页")
        })
    }

    /// Move shown references into another language group
    /// of the same version (line VB, user ruling 2026-12-06
    /// 23:08 — the page card's 标记语言 menu): the unified
    /// service's move through its standing route, anchored
    /// on the (version, language) pair so the landing names
    /// the group itself — an EMPTY target group is landable
    /// this way, which the clipboard detour (cut, switch the
    /// global preference, click a card of the target group
    /// to arm the paste) could never do, an empty group
    /// having no card to click (DIAG-31-LANGMARK). The
    /// created reference is born 'manual' by the service's
    /// own stamp (page_ref_ops' insert_new_refs), and the
    /// move records into the app history like a cut-paste
    /// (§9). `pages` is the face's shown rows, for the
    /// removed half's snapshot enrichment.
    pub(crate) fn page_ref_move_to_language(
        &mut self,
        reference_ids: &[String],
        version_id: &str,
        language: &str,
        pages: &[CanonicalPage],
    ) -> Result<String, String> {
        self.page_ref_move_to_language_at(
            reference_ids,
            version_id,
            language,
            None,
            None,
            true,
            pages,
        )
    }

    /// The language move at a named seam (the #105 rail
    /// drag's cross-group landing): `before` / `after`
    /// are the seam's neighbour reference ids in the
    /// target group; both None with `append` set is the
    /// standing append-after-last form, both None without
    /// it is the group-head seam. The anchor names the
    /// (version, language) pair plus the neighbours, so
    /// the unified service inserts at exactly that
    /// position — cross-group insertion at a seam is the
    /// service's own capability (the paste anchor's
    /// shape), no new channel.
    pub(crate) fn page_ref_move_to_language_at(
        &mut self,
        reference_ids: &[String],
        version_id: &str,
        language: &str,
        before: Option<String>,
        after: Option<String>,
        append: bool,
        pages: &[CanonicalPage],
    ) -> Result<String, String> {
        // The target group's current rows, for the anchor
        // and the created half's enrichment: the strict
        // move resolution wants the seam named — appended
        // after the group's last reference, or the bare
        // (version, language) anchor while the group is
        // still empty.
        let read =
            format!("/v1/module-versions/{version_id}/pages?language={language}");
        let fresh_pages = match self.call_work("GET", &read, None) {
            Ok(fresh) => {
                let (_, _, rows) = canonical_pages_from(&fresh);
                rows
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut anchor = json!({
            "version_id": version_id,
            "language": language,
        });
        if append {
            if let Some(last) = fresh_pages.last() {
                anchor["before_reference_id"] = json!(last.reference_id);
            }
        } else {
            if let Some(before) = &before {
                anchor["before_reference_id"] = json!(before);
            }
            if let Some(after) = &after {
                anchor["after_reference_id"] = json!(after);
            }
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/move",
                Some(json!({
                    "source_reference_ids": reference_ids,
                    "anchor": anchor,
                })),
            )
            .map_err(|e| e.to_string())?;
        let mut enrich = enrichment_from_pages(pages);
        enrich.extend(enrichment_from_pages(&fresh_pages));
        let record = move_record_from_outcome(&resp, &enrich);
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        Ok(craft_i18n::fmt(
            tr("已将 {n} 页标记为 {lang}"),
            &[("n", &reference_ids.len().to_string()),
              ("lang", &lang_display_name(language))],
        ))
    }

    /// Move one shown reference into another version's
    /// presented-language group (line WK — the page card
    /// dropped on a version card). The presented language
    /// is read the way the face's own fill reads it: the
    /// global content-language preference resolved against
    /// the target version's groups, the version's first
    /// group when the preference names none of them — the
    /// group the target version would present. From there
    /// the landing is the language move's own shape: the
    /// unified service's move onto the (version, language)
    /// anchor, appended after the group's last reference,
    /// recorded into the app history the same way.
    /// `target_label` names the version in the report.
    pub(crate) fn page_ref_move_to_version(
        &mut self,
        reference_ids: &[String],
        source_language: &str,
        target_version_id: &str,
        target_label: &str,
        pages: &[CanonicalPage],
    ) -> Result<String, String> {
        let target = self
            .call_work(
                "GET",
                &format!("/v1/module-versions/{target_version_id}"),
                None,
            )
            .map_err(|e| e.to_string())?;
        let groups: Vec<String> = target
            .get("languages")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|g| g.get("language").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if groups.is_empty() {
            return Err("目标版本还没有页面组".to_string());
        }
        let language = source_language;
        if !groups.iter().any(|g| g == language) {
            return Err(format!("目标版本没有 {language} 语言组，请先添加该语言组"));
        }
        let read = format!(
            "/v1/module-versions/{target_version_id}/pages?language={language}"
        );
        let fresh_pages = match self.call_work("GET", &read, None) {
            Ok(fresh) => {
                let (_, _, rows) = canonical_pages_from(&fresh);
                rows
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut anchor = json!({
            "version_id": target_version_id,
            "language": language,
        });
        if let Some(last) = fresh_pages.last() {
            anchor["before_reference_id"] = json!(last.reference_id);
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/move",
                Some(json!({
                    "source_reference_ids": reference_ids,
                    "anchor": anchor,
                })),
            )
            .map_err(|e| e.to_string())?;
        let mut enrich = enrichment_from_pages(pages);
        enrich.extend(enrichment_from_pages(&fresh_pages));
        let record = move_record_from_outcome(&resp, &enrich);
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        Ok(format!("已移动 {} 页到 {target_label} / {language}", reference_ids.len()))
    }

    /// Record a freshly executed store-domain operation into
    /// the application history (line YS). Store-domain records
    /// replay on the LOCAL store, so they are only recorded
    /// while a local library is open — an operation that ran
    /// against a server in REST-fallback mode belongs to that
    /// server's library, not to this history. External
    /// (showroom) records describe client state and are
    /// recorded directly by their producers.
    pub(crate) fn hist_record_local(&mut self, rec: crate::page_history::RefOpRecord) {
        if self.local.is_some() {
            PAGE_REF_HISTORY.lock().unwrap().record(rec);
        }
    }

    /// Undo/redo against the app-level history (§9): the
    /// replay runs on the local store directly, through the
    /// history layer's mechanical primitives — never through
    /// the old session undo stack. Returns the recorded
    /// summary of what was reverted / re-applied.
    ///
    /// Line YS widened the record domain beyond page
    /// references, and two record shapes do not replay on the
    /// store alone: EXTERNAL records (showroom seats / filing)
    /// are client-settings state, applied by
    /// `apply_external_history` before their stack move is
    /// committed; a RemovedDecks record additionally carries
    /// org deck ids whose local shadows this method lifts
    /// (undo) / re-sets (redo) around the store replay — the
    /// shadow set is client state too.
    pub(crate) fn page_ref_history_apply(
        &mut self,
        undo: bool,
    ) -> Result<Option<String>, String> {
        let record = {
            let history = PAGE_REF_HISTORY.lock().unwrap();
            if undo {
                history.peek_undo_record()
            } else {
                history.peek_redo_record()
            }
        };
        let Some(record) = record else {
            return Ok(None);
        };
        // A replay writes the store directly (no call_work,
        // no changed() on every path): invalidate here.
        self.invalidate_refs_cache();
        if record.is_external() {
            self.apply_external_history(&record, undo)?;
            let mut history = PAGE_REF_HISTORY.lock().unwrap();
            return Ok(history.commit_external(undo));
        }
        let Some(local) = self.local.clone() else {
            return Err("本地库未打开".to_string());
        };
        let org_ids: Vec<String> = match &record {
            crate::page_history::RefOpRecord::RemovedDecks { org_ids, .. } => {
                org_ids.clone()
            }
            _ => Vec::new(),
        };
        let summary = record.summary();
        let done = {
            let mut history = PAGE_REF_HISTORY.lock().unwrap();
            let mut store = local.store.lock().unwrap();
            if undo {
                history.undo(&mut *store)
            } else {
                history.redo(&mut *store)
            }?
        };
        if done && !org_ids.is_empty() {
            for id in &org_ids {
                if undo {
                    self.org_shadow_remove(id);
                } else {
                    self.org_shadow_add(id);
                }
            }
            self.changed(Change::ShowroomLive);
        }
        Ok(if done { Some(summary) } else { None })
    }

    /// The Ctrl+Z / Ctrl+Y path on canonical faces (keys.rs
    /// dispatches here): apply, report, and refresh the face
    /// in front.
    pub(crate) fn page_ref_history_key(&mut self, undo: bool) {
        match self.page_ref_history_apply(undo) {
            Ok(Some(summary)) => {
                self.say(if undo {
                    format!("已撤销：{summary}")
                } else {
                    format!("已重做：{summary}")
                });
                self.refresh_after_page_ref_history();
            }
            Ok(None) => {}
            Err(e) => self.say(format!("操作失败：{e}")),
        }
    }

    /// After a history replay changed page references under
    /// the canonical faces, refresh the face in front (the
    /// #31 snapshot reloads; the #30 wall re-reads its list
    /// every frame already; the #20 index workspace re-reads
    /// its heads on every frame and action, so an entry-set
    /// replay needs no reload there either).
    pub(crate) fn refresh_after_page_ref_history(&mut self) {
        let unit_id = match self.content.stack.top() {
            ContentFrame::Unit(st) if st.canonical.is_some() => {
                Some(st.unit_id.clone())
            }
            _ => None,
        };
        if let Some(unit_id) = unit_id {
            self.reload_canonical_frame(&unit_id);
        }
        // A Canon light on top re-reads its groups: the
        // replay may have moved references under it.
        if self.canon_light_topmost().is_some() {
            if let Some(pos) = self.overlays.iter().rposition(|o| {
                matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Canon))
            }) {
                if let Overlay::Light(mut light) = self.overlays.remove(pos) {
                    self.refresh_canonical_light(&mut light);
                    self.overlays.insert(pos, Overlay::Light(light));
                }
            }
        }
        // Line YS: the widened record domain touches state
        // beyond the canonical faces — the sidebar folder tree
        // (folder records) and the bin (trash / version /
        // module records). Both re-read cheaply and lazily:
        // the folder list reloads outright, the bin page just
        // drops its loaded flag and re-reads on next render.
        self.reload_folders();
        self.trash.loaded = false;
        self.changed(Change::Trash);
    }

    /// Whether the face in front takes the application
    /// history's chords (the key dispatch of line W): the
    /// #31 canonical unit detail, the #30 canonical
    /// module wall, or the #20 canonical index workspace
    /// (line G9 — its entry operations record into the same
    /// history, so the chords belong to the same stack there).
    ///
    /// Line YS: the history is application-global (§9.5) and,
    /// since the old session stacks retired with ruling D4,
    /// no other undo system competes for the chords anywhere
    /// — while the widened record domain's producers (the
    /// sidebar folder tree on every page, the showroom walls,
    /// the bin) sit on faces the old test never named. The
    /// chords therefore belong to the application history on
    /// every page; the key handlers' own gates (no widget
    /// focus, no dialog open) keep them out of text editing
    /// and modal flows, exactly as before.
    pub(crate) fn page_ref_face_active(&self) -> bool {
        true
    }

    /// Whether the face in front is the canonical #31 unit
    /// detail (the paste chord's face test).
    pub(crate) fn canonical_unit_face_active(&self) -> bool {
        // The content stack survives page switches (shell.rs
        // navigate_to), so the stack top alone does not name
        // the face in front: off the content page a standing
        // #31 frame is dormant, and its selection must not
        // claim another face's chords (#20 line B, user
        // ruling 2026-12-21: Ctrl+C/X on the index wall
        // registered the stale #31 page selection instead of
        // the selected indexes).
        if self.page != Page::Content {
            return false;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => {
                st.canonical.as_ref().is_some_and(|cu| cu.found)
            }
            _ => false,
        }
    }

    /// The canonical #31 face's clipboard payload for the
    /// copy/cut chords: Some((items, source)) when the top
    /// frame is the canonical unit face (items empty when
    /// nothing is selected), None on any other face.
    pub(crate) fn canonical_clip_source(
        &self,
    ) -> Option<(Vec<ClipItem>, ListId)> {
        // Face-in-front gate, as canonical_unit_face_active
        // above: without it the copy/cut chords on every
        // other page (the #20 wall included) spent a dormant
        // #31 frame's page selection whenever one stood.
        if self.page != Page::Content {
            return None;
        }
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        let cu = st.canonical.as_ref().filter(|cu| cu.found)?;
        let list = cu.page_list_id()?;
        // The payload walks the selection in the shown
        // group's presentation order (line YA — the
        // selection records no click order any more).
        let items = cu
            .selected_in_shown_order()
            .into_iter()
            .map(|p| ClipItem {
                reference_id: p.reference_id.clone(),
                page_id: p.id.clone(),
            })
            .collect();
        Some((items, list))
    }

    /// The canonical #31 face's Delete-chord context:
    /// (unit id, shown rows, selected reference ids in
    /// the shown group's presentation order), or None
    /// when the chord is not this face's.
    pub(crate) fn canonical_delete_ctx(
        &self,
    ) -> Option<(String, Vec<CanonicalPage>, Vec<String>)> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        let cu = st.canonical.as_ref().filter(|cu| cu.found)?;
        let ids: Vec<String> = cu
            .selected_in_shown_order()
            .into_iter()
            .map(|p| p.reference_id.clone())
            .collect();
        if ids.is_empty() {
            return None;
        }
        Some((st.unit_id.clone(), cu.pages.clone(), ids))
    }

    /// The Ctrl+V path on the canonical #31 face: the
    /// dispatch table (line S3) routes by payload — page
    /// references land in the shown page group (the standing
    /// service paste), versions land in the version zone
    /// (`canonical_paste_versions_to_zone`). Before S3 a
    /// Versions payload here errored inside the page paste
    /// with no fallback; now it has its own landing, and
    /// payloads with no #31 landing never reach this face
    /// (the chord falls back to the external channel).
    pub(crate) fn canonical_paste_key(&mut self) {
        let unit_id = match self.content.stack.top() {
            ContentFrame::Unit(st)
                if st.canonical.as_ref().is_some_and(|cu| cu.found) =>
            {
                st.unit_id.clone()
            }
            _ => return,
        };
        if self.has_cut_module_for_paste() {
            match self.canonical_paste_cut_module(&unit_id) {
                Ok(msg) => {
                    self.say(msg);
                    self.reload_canonical_frame(&unit_id);
                }
                Err(e) => self.say(format!("粘贴失败：{e}")),
            }
            return;
        }
        let is_versions = self
            .page_ref
            .clipboard
            .current()
            .is_some_and(|clip| !clip.versions().is_empty());
        if is_versions {
            match self.canonical_paste_versions_to_zone(&unit_id) {
                Ok(msg) => {
                    self.say(msg);
                    self.reload_canonical_frame(&unit_id);
                }
                Err(e) => self.say(format!("粘贴失败：{e}")),
            }
            return;
        }
        let ctx = match self.content.stack.top() {
            ContentFrame::Unit(st) => st.canonical.as_ref().and_then(|cu| {
                cu.current_group_id().map(|group_id| {
                    (
                        group_id,
                        cu.pages.clone(),
                        cu.selected().map(|v| v.id.clone()).unwrap_or_default(),
                        cu.pages_language.clone(),
                    )
                })
            }),
            _ => None,
        };
        let Some((group_id, pages, version_id, language)) = ctx else {
            return;
        };
        match self.page_ref_paste(&group_id, &pages, &version_id, &language) {
            Ok(msg) => {
                self.say(msg);
                self.reload_canonical_frame(&unit_id);
            }
            Err(e) => self.say(format!("粘贴失败：{e}")),
        }
    }

    pub(crate) fn has_cut_module_for_paste(&self) -> bool {
        self.page_ref.clipboard.current().is_some_and(|clip| {
            clip.op == ClipOp::Cut && !clip.modules().is_empty()
        })
    }

    pub(crate) fn canonical_paste_cut_module(&mut self, unit_id: &str) -> Result<String, String> {
        let clip = self.page_ref.clipboard.current()
            .filter(|clip| clip.op == ClipOp::Cut)
            .ok_or_else(|| "请先剪切来源模块".to_string())?;
        let [source] = clip.modules() else {
            return Err("每次可剪切并粘贴一个模块；模块内的所有版本可以一起迁入".into());
        };
        let source_id = source.module_id.clone();
        let key = format!("versions:{unit_id}");
        let landing = self.clip_landing(&key).filter(|landing| landing.suffix.is_empty());
        if landing.is_none() && !matches!(
            self.page_ref.target.current(), crate::page_ref_state::ActivationTarget::None
        ) {
            return Err("请点版本卡或版本之间的缝；模块不能粘进页面卡".into());
        }
        let card = landing.as_ref().and_then(|l| l.card.as_deref());
        let gap = landing.as_ref().filter(|l| l.card.is_none());
        let outcome = self.call_work("POST", "/v1/modules/paste-cut", Some(json!({
            "source_module_id": source_id,
            "target_module_id": unit_id,
            "target_version_id": card,
            "at_gap": gap.is_some(),
            "before_version_id": gap.and_then(|l| l.after.as_deref()),
            "after_version_id": gap.and_then(|l| l.before.as_deref()),
        })))?;
        self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
        self.content.module_wall_cache = None;
        let outcome = &outcome["outcome"];
        if outcome["bound_version_id"].is_string() {
            let languages = outcome["added_languages"].as_array().into_iter().flatten()
                .filter_map(Value::as_str).map(lang_display_name).collect::<Vec<_>>().join("、");
            Ok(format!("已绑定{languages}页面集；引用已改绑，来源模块已移除"))
        } else {
            let count = outcome["inserted_version_ids"].as_array().map_or(0, Vec::len);
            Ok(format!("已迁入 {count} 个独立版本，保留正式版和草稿身份；来源模块已移除"))
        }
    }

    /// Cross-module cuts commit as a block. Removing the last formal
    /// absorbs the source; same-module formal reseats still require a tier.
    pub(crate) fn canonical_paste_versions_to_zone(
        &mut self,
        unit_id: &str,
    ) -> Result<String, String> {
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            return Err("剪贴板为空".to_string());
        };
        let versions = clip.versions().to_vec();
        if versions.is_empty() {
            return Err("剪贴板中没有版本".to_string());
        }
        // 落点读激活缝/卡的版本区身份（versions:{module}，
        // 第二批线 A）：落定的草稿逐个 reseat 到缝位——
        // 草稿调序无号副作用（reorder_versions 的草稿形）；
        // 无激活目标落版本区尾，既有口径。
        let landing = self
            .clip_landing(&format!("versions:{unit_id}"))
            .filter(|landing| landing.suffix.is_empty());
        if clip.op == ClipOp::Cut
            && versions.iter().any(|v| v.module_id != unit_id)
        {
            // Mixed-source cuts (audit C4): group by source
            // module in clipboard order and transfer each
            // group as its own batch — the pre-batch behaviour
            // could move these, so refusing the whole paste
            // was a regression. Versions already in the target
            // stay for the same-module reseat below only when
            // nothing cross-module moved; a mixed paste that
            // includes target versions moves the cross-module
            // groups and reports the target ones as unmoved.
            // Ruling 2026-12-20 (exemption): when a group
            // carries its source's last formal version the
            // source module merges whole WITHOUT a merge
            // confirmation dialog — the cut-time notice is
            // the告知, this path is exempt from the standing
            // merge-dialog rule.
            let mut groups: Vec<(String, Vec<String>)> = Vec::new();
            for v in &versions {
                if v.module_id == unit_id {
                    continue;
                }
                match groups.iter_mut().find(|(src, _)| *src == v.module_id) {
                    Some((_, ids)) => ids.push(v.version_id.clone()),
                    None => groups.push((v.module_id.clone(), vec![v.version_id.clone()])),
                }
            }
            let in_target = versions.iter().filter(|v| v.module_id == unit_id).count();
            let mut moved = 0usize;
            let mut merged_sources = 0usize;
            for (group_index, (source, ids)) in groups.iter().enumerate() {
                // Only the first group takes the named landing
                // seat; later groups append after it in order.
                let seat = (group_index == 0).then_some(landing.as_ref()).flatten();
                let result = self.call_work(
                    "POST",
                    &format!("/v1/modules/{unit_id}/versions/transfer-batch"),
                    Some(json!({
                        "source_module_id": source,
                        "version_ids": ids,
                        "card": seat.and_then(|l| l.card.as_ref()),
                        "before": seat.and_then(|l| l.before.as_ref()),
                        "after": seat.and_then(|l| l.after.as_ref()),
                        "at_gap": seat.is_some_and(|l| l.card.is_none()),
                    })),
                );
                match result {
                    Ok(response)
                        if response.get("merged").and_then(Value::as_bool).is_some() =>
                    {
                        moved += ids.len();
                        if response.get("merged").and_then(Value::as_bool) == Some(true) {
                            merged_sources += 1;
                        }
                    }
                    Ok(_) => {
                        self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                        return Err(format!(
                            "移动结果未确认：已移动 {moved} 个版本，请刷新后核对再决定是否重试"
                        ));
                    }
                    Err(error) => {
                        self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                        return Err(if moved > 0 {
                            format!("已移动 {moved} 个版本，其余未移动：{error}")
                        } else {
                            error
                        });
                    }
                }
            }
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            let mut note = if merged_sources > 0 {
                format!(
                    "已移动 {moved} 个版本，其中 {merged_sources} 个来源模块已整体合并（末版合并豁免确认弹窗），正式版和草稿均已保留，共同跟随的同语言条目已锁定"
                )
            } else {
                format!("已移动 {moved} 个版本，移入后为草稿")
            };
            if in_target > 0 {
                note.push_str(&format!(
                    "；另有 {in_target} 个版本本就在此模块，未移动"
                ));
            }
            return Ok(note);
        }
        // Same-module cut paste (§4.5, ruling 2026-12-20):
        // a formal card reseated inside its own list is a
        // move and renumbers through the tier pick. Arm the
        // pick for the first formal the landing would
        // actually move (single-card order, the shape
        // reorder_versions accepts) and keep the clipboard;
        // the pick's MoveVersion act does the reseat. No
        // landing seat means no move was named, so refuse
        // rather than report a keep-number placement.
        if clip.op == ClipOp::Cut
            && versions.iter().any(|v| v.module_id == unit_id)
        {
            let detail = self.call_work(
                "GET",
                &format!("/v1/modules/{unit_id}"),
                None,
            )?;
            let rows: Vec<(String, bool)> = detail
                .get("versions")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .map(|row| {
                            (
                                s(row, "id"),
                                s(row, "kind") == "formal",
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let order: Vec<String> =
                rows.iter().map(|(id, _)| id.clone()).collect();
            if versions.iter().any(|v| !order.contains(&v.version_id)) {
                return Err("版本归属已变化，请重新剪切".into());
            }
            let formal_home: Vec<String> = versions
                .iter()
                .filter(|v| v.module_id == unit_id)
                .filter(|v| {
                    rows.iter()
                        .any(|(id, formal)| *formal && id == &v.version_id)
                })
                .map(|v| v.version_id.clone())
                .collect();
            if !formal_home.is_empty() {
                let Some(landing) = &landing else {
                    return Err(
                        "同模块移动正式版须先点落点缝或卡，再选改号档位；未移动"
                            .to_string(),
                    );
                };
                let before = match (&landing.after, &landing.card) {
                    (Some(after), _) => Some(after.clone()),
                    (None, Some(card)) => order
                        .iter()
                        .position(|id| id == card)
                        .and_then(|pos| order.get(pos + 1).cloned()),
                    (None, None) => None,
                };
                for id in &formal_home {
                    let Some(from) = order.iter().position(|v| v == id)
                    else {
                        continue;
                    };
                    let mut new_order = order.clone();
                    new_order.remove(from);
                    let at = before
                        .as_ref()
                        .and_then(|b| {
                            new_order.iter().position(|v| v == b)
                        })
                        .unwrap_or(new_order.len());
                    new_order.insert(at, id.clone());
                    if new_order != order {
                        if let ContentFrame::Unit(st) =
                            self.content.stack.top_mut()
                        {
                            if st.unit_id == unit_id {
                                if let Some(cu) = &mut st.canonical {
                                    cu.version_move_pick =
                                        Some((id.clone(), new_order));
                                }
                            }
                        }
                        return Ok(
                            "移动正式版将改号，请选小修改/大修改/新版本；其余版本选完后再粘贴一次"
                                .to_string(),
                        );
                    }
                }
            }
        }
        let mut landed = 0usize;
        let mut landed_ids: Vec<String> = Vec::new();
        for version in &versions {
            if clip.op == ClipOp::Cut && version.module_id == unit_id {
                // Already home: no transfer call (a formal
                // there refuses by design, §4.5); the reseat
                // below moves drafts, and a formal the
                // landing leaves in place simply stands.
                landed += 1;
                landed_ids.push(version.version_id.clone());
                continue;
            }
            let result = self.call_work(
                "POST",
                &format!("/v1/modules/{unit_id}/versions/copy"),
                Some(json!({ "source_version_id": version.version_id })),
            );
            match result {
                Ok(v) => {
                    landed += 1;
                    let id = v
                        .get("version")
                        .map(|version| s(version, "id"))
                        .unwrap_or_default();
                    if !id.is_empty() {
                        landed_ids.push(id);
                    }
                }
                Err(e) => {
                    self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                    return Err(if landed == 0 {
                        e
                    } else {
                        format!("已落 {landed} 个版本，其余失败：{e}（剪贴板保留）")
                    });
                }
            }
        }
        // The versions have landed by here; a reseat failure
        // must not report the paste itself as failed (the
        // caller would keep the cut state and a retry would
        // duplicate copies / re-transfer landed versions).
        // It rides the success message as a warning instead,
        // and the clipboard outcome below still consumes.
        let mut reseat_warning: Option<String> = None;
        if let Some(landing) = &landing {
            // 缝位 reseat：当前版本序读回，落批逐个移到缝
            // 后邻居之前（卡目标落其后一位）——每步是单卡
            // 移动形（reorder_versions 只收单卡移动的排列）。
            match self.call_work("GET", &format!("/v1/modules/{unit_id}"), None) {
                Err(e) => {
                    reseat_warning = Some(format!(
                        "版本已放入，但落点排序未完成，请直接调整顺序：{e}"
                    ));
                }
                Ok(detail) => {
                    let mut order: Vec<String> = detail
                        .get("versions")
                        .and_then(Value::as_array)
                        .map(|rows| rows.iter().map(|row| s(row, "id")).collect())
                        .unwrap_or_default();
                    let before = match (&landing.after, &landing.card) {
                        (Some(after), _) => Some(after.clone()),
                        (None, Some(card)) => order
                            .iter()
                            .position(|id| id == card)
                            .and_then(|pos| order.iter().skip(pos + 1).find(|id| !landed_ids.contains(id)).cloned()),
                        (None, None) => None,
                    };
                    for id in &landed_ids {
                        let Some(from) = order.iter().position(|v| v == id) else {
                            continue;
                        };
                        let prev_order = order.clone();
                        order.remove(from);
                        let at = before
                            .as_ref()
                            .and_then(|b| order.iter().position(|v| v == b))
                            .unwrap_or(order.len());
                        order.insert(at, id.clone());
                        if order == prev_order {
                            // Already at the landing seat: not
                            // a move, so no reorder call (a
                            // formal standing here must not be
                            // renumbered, §4.5).
                            continue;
                        }
                        if let Err(e) = self.call_work(
                            "POST",
                            &format!("/v1/modules/{unit_id}/versions/reorder"),
                            Some(json!({
                                "moved_version_id": id,
                                "ordered_version_ids": order,
                                "increment": Value::Null,
                            })),
                        ) {
                            reseat_warning = Some(format!(
                                "版本已放入，但落点排序失败，请直接调整顺序：{e}"
                            ));
                            break;
                        }
                    }
                }
            }
        }
        self.page_ref.on_paste_outcome(match clip.op {
            ClipOp::Copy => PasteOutcome::CopySucceeded,
            ClipOp::Cut => PasteOutcome::CutMoveSucceeded,
        });
        let done = match clip.op {
            ClipOp::Copy => format!("已创建 {landed} 个草稿，页面与来源共享"),
            ClipOp::Cut => {
                format!("已在当前模块放置 {landed} 个版本")
            }
        };
        Ok(match reseat_warning {
            Some(warning) => format!("{done}；{warning}"),
            None => done,
        })
    }

    /// Execute one deferred page-reference wiring action.
    /// Unlike `run_canonical_act` this runner never touches
    /// the face's dialog state; data-changing actions reload
    /// the snapshot through the standing path.
    pub(crate) fn run_canonical_ref_act(
        &mut self,
        unit_id: &str,
        st: &mut UnitState,
        act: CanonicalRefAct,
    ) {
        let clipboard_only = matches!(
            act,
            CanonicalRefAct::CopySelection { .. }
                | CanonicalRefAct::CutSelection { .. }
        );
        let result: Result<Option<String>, String> = (|| {
            match act {
                CanonicalRefAct::CopySelection { items, source } => {
                    let count = items.len();
                    self.page_ref.clipboard.set_copy(items, source);
                    Ok(Some(format!("已复制 {count} 页")))
                }
                CanonicalRefAct::CutSelection { items, source } => {
                    let count = items.len();
                    self.page_ref.clipboard.set_cut(items, source);
                    Ok(Some(format!(
                        "已剪切 {count} 页：粘贴成功后来源引用才会移除"
                    )))
                }
                CanonicalRefAct::PasteRefs => {
                    if self.has_cut_module_for_paste() {
                        return self.canonical_paste_cut_module(unit_id).map(Some);
                    }
                    // The dispatch table's VersionZone cell
                    // (line S3): a versions payload pastes
                    // into the version zone, not the page
                    // group — the in-face paste seat and the
                    // chord speak one routing.
                    if self
                        .page_ref
                        .clipboard
                        .current()
                        .is_some_and(|clip| !clip.versions().is_empty())
                    {
                        let msg = self.canonical_paste_versions_to_zone(unit_id)?;
                        return Ok(Some(msg));
                    }
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let Some(group_id) = cu.current_group_id() else {
                        return Err("当前没有可粘贴的页面组".to_string());
                    };
                    let version_id = cu
                        .selected()
                        .map(|v| v.id.clone())
                        .unwrap_or_default();
                    let msg = self.page_ref_paste(
                        &group_id,
                        &cu.pages,
                        &version_id,
                        &cu.pages_language,
                    )?;
                    Ok(Some(msg))
                }
                CanonicalRefAct::DeleteSelection { reference_ids } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let pages = cu.pages.clone();
                    let count =
                        self.page_ref_delete(&pages, &reference_ids)?;
                    Ok(Some(format!("已删除 {count} 条页面引用")))
                }
                CanonicalRefAct::MoveRefToLanguage {
                    reference_ids,
                    language,
                    create_group,
                } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let Some(version) = cu.selected() else {
                        return Ok(None);
                    };
                    let version_id = version.id.clone();
                    let pages = cu.pages.clone();
                    if create_group {
                        // The standing group-creation seat
                        // (the same POST the 添加语言组
                        // button lands on): the group exists
                        // before the move names it as its
                        // anchor.
                        self.call_work(
                            "POST",
                            &format!(
                                "/v1/module-versions/{version_id}/languages"
                            ),
                            Some(json!({ "language": language })),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    let msg = self.page_ref_move_to_language(
                        &reference_ids,
                        &version_id,
                        &language,
                        &pages,
                    )?;
                    // The moved references have new ids in the
                    // target group; drop them from the selection
                    // now instead of leaving stale ids for the
                    // next draw's reconcile to prune.
                    if let Some(cu) = st.canonical.as_mut() {
                        cu.selected_refs.retain(|id| !reference_ids.contains(id));
                    }
                    Ok(Some(msg))
                }
                CanonicalRefAct::MoveRefToVersion {
                    reference_ids,
                    target_version_id,
                } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let pages = cu.pages.clone();
                    let target_label = cu
                        .versions
                        .iter()
                        .find(|v| v.id == target_version_id)
                        .map(|v| v.label())
                        .unwrap_or_else(|| target_version_id.clone());
                    let msg = self.page_ref_move_to_version(
                        &reference_ids,
                        &cu.pages_language,
                        &target_version_id,
                        &target_label,
                        &pages,
                    )?;
                    if let Some(cu) = st.canonical.as_mut() {
                        cu.selected_refs.retain(|id| !reference_ids.contains(id));
                    }
                    Ok(Some(msg))
                }
                CanonicalRefAct::UndoHistory => {
                    let summary = self.page_ref_history_apply(true)?;
                    Ok(summary.map(|s| format!("已撤销：{s}")))
                }
                CanonicalRefAct::RedoHistory => {
                    let summary = self.page_ref_history_apply(false)?;
                    Ok(summary.map(|s| format!("已重做：{s}")))
                }
            }
        })();
        match result {
            Ok(msg) => {
                if let Some(msg) = msg {
                    self.say(msg);
                }
                if !clipboard_only {
                    self.reload_unit_detail(unit_id);
                }
            }
            Err(e) => self.say(format!("操作失败：{e}")),
        }
    }
}
