use super::*;

// 详情动作分发：物化门（localize）+ run_detail_act / dispatch_detail_act。

impl App {

    /// The open detail for a unit, from memory when the unit's
    /// frame is on top (the acts drain from its draw, so this
    /// is the normal case) — no fetch, so the locality gate
    /// below can read it offline. Falls back to a fresh read
    /// through the standing snapshot seat.
    fn detail_frame_detail(&mut self, unit_id: &str) -> Option<Value> {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                return Some(st.detail.clone());
            }
        }
        self.unit_detail_snapshot(unit_id)
    }

    /// Locality gate for the #31 write acts (the org-copy
    /// rule, user ruling 2026-12-02, extended to #31 by the
    /// language-marking diagnosis 2026-12-03): a detail
    /// opened on a SERVER-owned block must not write the
    /// server original. For the re-keyable acts the gate
    /// materializes the block's deck into a local copy
    /// (org_copy.rs's front door) and re-keys the act onto
    /// the copy — unit, version and rendition ids remapped;
    /// page entity ids are content-derived, identical on
    /// both sides, and are validated against the copy's page
    /// sets rather than translated. A re-keyable act whose
    /// version has no counterpart in the copy fails here
    /// with the honest reason and writes nothing anywhere.
    /// Acts whose machinery cannot be re-keyed — the
    /// binding family (binding rows are not materialized
    /// content), the working-draft acts (a copy holds no
    /// mirror of the server's working draft), and the
    /// drag / clipboard machines (they carry their own
    /// local-store snapshot guards) — pass through with
    /// their standing behavior; the line report catalogues
    /// each of them.
    fn localize_plan(
        &mut self,
        unit_id: &str,
        act: &DetailAct,
    ) -> Result<Option<(Vec<String>, bool)>, String> {
        let Some(local) = self.local.clone() else {
            return Ok(None);
        };
        if local.has_local_unit(unit_id) {
            return Ok(None);
        }
        // The versions the re-keyable variants write; None
        // for any other variant, which passes through
        // untouched (fn doc).
        let required: Option<Vec<String>> = match &act {
            DetailAct::PublishDraft { version_id, .. }
            | DetailAct::DropVersion(version_id)
            | DetailAct::RenumberVersion { version_id, .. }
            | DetailAct::LangMount { version_id, .. }
            | DetailAct::MarkLangPages { version_id, .. }
            | DetailAct::ReorderPages { version_id, .. } => {
                Some(vec![version_id.clone()])
            }
            DetailAct::ReorderLine { version_ids, .. } => {
                Some(version_ids.clone())
            }
            DetailAct::UseSel {
                version_id: Some(vid),
                ..
            } => Some(vec![vid.clone()]),
            DetailAct::UseSel {
                version_id: None,
                rendition_id,
                ..
            } => {
                // No version rides along: the target line's
                // own versions are the resolution candidates
                // (they establish the copy and its unit; the
                // rendition itself pairs by form + lang
                // below).
                let detail = self
                    .detail_frame_detail(unit_id)
                    .ok_or_else(|| {
                        tr("无法读取这个模块的版本线，操作未执行").to_string()
                    })?;
                let mut ids: Vec<String> = Vec::new();
                for row in rendition_rows(&detail) {
                    if row.rendition_id == *rendition_id {
                        ids.extend(row.versions.iter().map(|v| s(v, "id")));
                        if let Some(w) = &row.working {
                            ids.push(s(w, "id"));
                        }
                    }
                }
                ids.retain(|x| !x.is_empty());
                if ids.is_empty() {
                    return Err(tr("这个版本线在本机副本中没有对应版本，操作未执行").to_string());
                }
                Some(ids)
            }
            _ => None,
        };
        let Some(required) = required else {
            return Ok(None);
        };
        // UseSel's clear form writes only the unit + line, so
        // its candidates resolve leniently — one resolved
        // version establishes the copy; the strict map below
        // serves the acts that write specific versions.
        let lenient = matches!(
            act,
            DetailAct::UseSel {
                version_id: None,
                ..
            }
        );
        Ok(Some((required, lenient)))
    }

    /// The synchronous composition (plan → resolve →
    /// finish), kept for the seats whose plan needs no
    /// build; the converted `run_detail_act` drives the
    /// same stages through the TM pipeline (async P3).
    fn localize_detail_act(
        &mut self,
        unit_id: &str,
        act: DetailAct,
    ) -> Result<(String, DetailAct), String> {
        let Some((required, lenient)) =
            self.localize_plan(unit_id, &act)?
        else {
            return Ok((unit_id.to_string(), act));
        };
        let vmap = if lenient {
            self.org_resolve_version_map_lenient(unit_id, &required)?
        } else {
            self.org_resolve_version_map(unit_id, &required)?
        };
        self.localize_finish(unit_id, act, &vmap)
    }

    /// The post-resolution half of the locality gate
    /// (verbatim): re-key the act onto the copy through
    /// the resolved version map.
    pub(crate) fn localize_finish(
        &mut self,
        unit_id: &str,
        act: DetailAct,
        vmap: &std::collections::HashMap<String, String>,
    ) -> Result<(String, DetailAct), String> {
        let Some(local) = self.local.clone() else {
            return Ok((unit_id.to_string(), act));
        };
        // The copy's unit: any resolved version names it.
        let local_unit = vmap
            .values()
            .next()
            .and_then(|vid| local.local_unit_of_version(vid))
            .ok_or_else(|| {
                tr("本地副本建立后无法定位模块，操作未执行").to_string()
            })?;
        // The copy's detail, answered by the local arm (the
        // store holds the unit now): rendition pairing and
        // page-set validation read it.
        let local_detail = self
            .call_work("GET", &format!("/v1/units/{local_unit}"), None)
            .map_err(|_| {
                tr("本地副本建立后读取失败，操作未执行").to_string()
            })?;
        // The copy's rendition holding a resolved version.
        let local_rid_of = |local_vid: &str| -> Option<String> {
            rendition_rows(&local_detail).into_iter().find_map(|row| {
                let hit = row.versions.iter().any(|v| s(v, "id") == local_vid)
                    || row
                        .working
                        .as_ref()
                        .is_some_and(|w| s(w, "id") == local_vid)
                    || row
                        .latest
                        .as_ref()
                        .is_some_and(|w| s(w, "id") == local_vid);
                if hit {
                    Some(row.rendition_id)
                } else {
                    None
                }
            })
        };
        // The copy version's page entity ids (content-derived:
        // the same ids the server version carries, if the
        // copy truly holds the same pages).
        let local_page_set = |local_vid: &str| -> Vec<String> {
            find_version(&local_detail, local_vid)
                .and_then(|v| v.get("pages"))
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|p| s(p, "id")).collect())
                .unwrap_or_default()
        };
        let remap_version = |vid: &str| -> Result<String, String> {
            vmap.get(vid).cloned().ok_or_else(|| {
                tr("这个版本在本机副本中没有对应版本，操作未执行").to_string()
            })
        };
        let remap_rendition_of = |vid: &str| -> Result<String, String> {
            let lvid = remap_version(vid)?;
            local_rid_of(&lvid).ok_or_else(|| {
                tr("这个版本线在本机副本中没有对应行，操作未执行").to_string()
            })
        };
        let check_pages = |local_vid: &str,
                           server_ids: &[String]|
         -> Result<(), String> {
            let held = local_page_set(local_vid);
            if server_ids.iter().all(|p| held.contains(p)) {
                Ok(())
            } else {
                Err(tr("本地副本的页面与原件不一致，操作未执行").to_string())
            }
        };
        let act = match act {
            DetailAct::PublishDraft {
                version_id,
                note,
                added,
                semver,
                bump,
            } => DetailAct::PublishDraft {
                version_id: remap_version(&version_id)?,
                note,
                added,
                semver,
                bump,
            },
            DetailAct::DropVersion(version_id) => {
                DetailAct::DropVersion(remap_version(&version_id)?)
            }
            DetailAct::RenumberVersion { version_id, from, to } => {
                DetailAct::RenumberVersion {
                    version_id: remap_version(&version_id)?,
                    from,
                    to,
                }
            }
            DetailAct::LangMount {
                version_id,
                lang,
                state,
                toast,
            } => DetailAct::LangMount {
                version_id: remap_version(&version_id)?,
                lang,
                state,
                toast,
            },
            DetailAct::MarkLangPages {
                version_id,
                rendition_id: _,
                page_ids,
                all_page_ids,
                cur_lang,
                lang,
            } => {
                let lvid = remap_version(&version_id)?;
                check_pages(&lvid, &all_page_ids)?;
                check_pages(&lvid, &page_ids)?;
                DetailAct::MarkLangPages {
                    version_id: lvid,
                    rendition_id: remap_rendition_of(&version_id)?,
                    page_ids,
                    all_page_ids,
                    cur_lang,
                    lang,
                }
            }
            DetailAct::ReorderPages {
                version_id,
                page_ids,
                old_page_ids,
            } => {
                let lvid = remap_version(&version_id)?;
                check_pages(&lvid, &old_page_ids)?;
                check_pages(&lvid, &page_ids)?;
                DetailAct::ReorderPages {
                    version_id: lvid,
                    page_ids,
                    old_page_ids,
                }
            }
            DetailAct::ReorderLine {
                rendition_id,
                version_ids,
            } => {
                let first = version_ids.first().cloned().unwrap_or_default();
                let local_rid = remap_rendition_of(&first)?;
                let mut mapped: Vec<String> = Vec::new();
                for vid in &version_ids {
                    mapped.push(remap_version(vid)?);
                }
                let _ = rendition_id;
                DetailAct::ReorderLine {
                    rendition_id: local_rid,
                    version_ids: mapped,
                }
            }
            DetailAct::UseSel {
                rendition_id: _,
                version_id: Some(vid),
                semver,
            } => DetailAct::UseSel {
                rendition_id: remap_rendition_of(&vid)?,
                version_id: Some(remap_version(&vid)?),
                semver,
            },
            DetailAct::UseSel {
                rendition_id,
                version_id: None,
                semver,
            } => {
                // Pair the line by form + lang: the server
                // row (from the open detail) names them; the
                // copy's row with the same pair is the target.
                let detail = self
                    .detail_frame_detail(unit_id)
                    .ok_or_else(|| {
                        tr("无法读取这个模块的版本线，操作未执行").to_string()
                    })?;
                let server_row = rendition_rows(&detail)
                    .into_iter()
                    .find(|r| r.rendition_id == rendition_id)
                    .ok_or_else(|| {
                        tr("这个版本线在本机副本中没有对应行，操作未执行")
                            .to_string()
                    })?;
                let local_rid = rendition_rows(&local_detail)
                    .into_iter()
                    .find(|r| {
                        r.form == server_row.form && r.lang == server_row.lang
                    })
                    .map(|r| r.rendition_id)
                    .ok_or_else(|| {
                        tr("这个版本线在本机副本中没有对应行，操作未执行")
                            .to_string()
                    })?;
                DetailAct::UseSel {
                    rendition_id: local_rid,
                    version_id: None,
                    semver,
                }
            }
            other => other,
        };
        Ok((local_unit, act))
    }

    pub(crate) fn run_detail_act(&mut self, unit_id: &str, bindings: &[Value], act: DetailAct) {
        // Admin in place (relay model, user ruling
        // 2026-12-04): a re-keyable act on a unit this
        // library does not hold dispatches with the server
        // ids as-is — no copy is minted, nothing is
        // re-keyed; the act's writes ride the local
        // dispatch's REST fallthrough onto the server unit
        // itself. The condition mirrors localize_plan's
        // gate (library open, unit foreign, re-keyable
        // variant) plus the admin role; every other
        // combination — employees above all — keeps the
        // standing path below byte for byte.
        let rekeyable = matches!(
            act,
            DetailAct::PublishDraft { .. }
                | DetailAct::DropVersion(_)
                | DetailAct::RenumberVersion { .. }
                | DetailAct::LangMount { .. }
                | DetailAct::MarkLangPages { .. }
                | DetailAct::ReorderPages { .. }
                | DetailAct::ReorderLine { .. }
                | DetailAct::UseSel { .. }
        );
        if rekeyable && self.org_admin_in_place() {
            if let Some(local) = self.local.as_ref() {
                if !local.has_local_unit(unit_id) {
                    self.dispatch_detail_act(unit_id, bindings, act);
                    return;
                }
            }
        }
        // The locality gate (see localize_detail_act): a
        // server-owned block's re-keyable acts run against
        // its materialized local copy — the unit id and the
        // act are re-keyed before any handler sees them, so
        // every write, undo entry and reload below addresses
        // the copy. A gate refusal lands in the same message
        // seat the handlers use.
        // Async P3: the gate's stages drive through the TM
        // pipeline — when the plan needs a build, the act
        // parks as a resolve continuation and the landing
        // finishes the gate (localize_finish) and dispatches;
        // the failure lands in the same message seat.
        let plan = match self.localize_plan(unit_id, &act) {
            Ok(p) => p,
            Err(e) => {
                self.msg = e;
                return;
            }
        };
        match plan {
            None => {
                let (uid2, act2) = match self.localize_detail_act(unit_id, act) {
                    Ok(pair) => pair,
                    Err(e) => {
                        self.msg = e;
                        return;
                    }
                };
                self.dispatch_detail_act(&uid2, bindings, act2);
            }
            Some((required, lenient)) => {
                let job = ResolveJob {
                    unit_id: unit_id.to_string(),
                    mode: if lenient {
                        ResolveMode::Lenient
                    } else {
                        ResolveMode::Strict
                    },
                    pending: required,
                    map: std::collections::HashMap::new(),
                    last_err: None,
                    then: ResolveThen::DetailAct {
                        unit_id: unit_id.to_string(),
                        bindings: bindings.to_vec(),
                        act,
                    },
                };
                self.drive_resolve(job, None);
            }
        }
    }

    /// The act dispatch: everything `run_detail_act` did
    /// after the locality gate, verbatim.
    pub(crate) fn dispatch_detail_act(
        &mut self,
        unit_id: &str,
        bindings: &[Value],
        act: DetailAct,
    ) {
        match act {
            DetailAct::Bind(request) => {
                self.request_page_binding(request, bindings);
            }
            DetailAct::Unbind { binding_id, ok_msg } => {
                self.delete_page_binding_msg(unit_id, &binding_id, &ok_msg);
            }
            DetailAct::MarkMissing {
                from_version_id,
                from_slot,
                to_version_id,
            } => {
                self.apply_missing_mark(unit_id, &from_version_id, from_slot, &to_version_id);
            }
            DetailAct::BindVersionSet {
                target_version_id,
                anchor_version_id,
            } => {
                self.bind_version_into_set_ui(unit_id, &target_version_id, &anchor_version_id);
            }
            DetailAct::UnbindVersionSet { target_version_id } => {
                self.unbind_version_from_set_ui(unit_id, &target_version_id);
            }
            DetailAct::PublishDraft {
                version_id,
                note,
                added,
                semver,
                bump,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/publish-draft"),
                    Some(json!({ "note": note, "bump": bump })),
                ) {
                    Ok(resp) => {
                        let published = resp.get("version").cloned().unwrap_or(Value::Null);
                        let published_semver = s(&published, "semver");
                        let semver = if published_semver.is_empty() {
                            semver
                        } else {
                            published_semver
                        };
                        let pages = i(&published, "page_count");
                        self.msg = format!(
                            "草稿已发布为正式最新版本 {}（{} 页）。",
                            semver, pages
                        );
                        let _ = added;
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("发布草稿失败：{e}"),
                }
            }
            DetailAct::OpenDraftPublish(state) => {
                self.overlays
                    .retain(|overlay| !matches!(overlay, Overlay::DraftPublish(_)));
                self.overlays.push(Overlay::DraftPublish(state));
            }
            DetailAct::PublishWorking {
                working_id,
                rendition_id,
                head_id,
                head_is_draft,
                note,
                added,
                bump,
            } => {
                // Remote landing (async P2-A): a server-owned
                // block's publish chain rides the TM lane;
                // the landing handler speaks this arm's lines.
                if self.content_write_is_remote(unit_id) {
                    self.start_publish_working_remote(
                        unit_id,
                        working_id,
                        rendition_id,
                        head_id,
                        head_is_draft,
                        note,
                        added,
                        bump,
                    );
                    return;
                }
                // Resolve the mirror state first: no working
                // row + a draft head publishes through the
                // draft's own path; no working row + a published
                // head seeds the draft, then publishes it.
                let live_id = match working_id {
                    Some(id) => Some(id),
                    None if head_is_draft => {
                        match self.call_work(
                            "POST",
                            &format!("/v1/versions/{head_id}/publish-draft"),
                            Some(json!({ "note": note, "bump": bump })),
                        ) {
                            Ok(resp) => {
                                // Mirror state: the published thing
                                // IS the draft head, so its own
                                // handler toast applies (@3901).
                                let semver = resp
                                    .get("version")
                                    .map(|v| s(v, "semver"))
                                    .unwrap_or_default();
                                let pages = resp
                                    .get("version")
                                    .map(|v| i(v, "page_count"))
                                    .unwrap_or(0);
                                self.msg = format!(
                                    "草稿已发布为正式最新版本 {}（{} 页）。",
                                    semver, pages
                                );
                                let _ = added;
                                self.reload_unit_detail(unit_id);
                                self.changed(Change::Units);
                                return;
                            }
                            Err(e) => {
                                self.msg = format!("发布草稿失败：{e}");
                                return;
                            }
                        }
                    }
                    None => match self.call_work(
                        "POST",
                        &format!("/v1/renditions/{rendition_id}/seed-working"),
                        Some(json!({})),
                    ) {
                        Ok(resp) => resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty()),
                        Err(e) => {
                            self.msg = format!("建立未定号草稿失败：{e}");
                            return;
                        }
                    },
                };
                let Some(wid) = live_id else {
                    self.msg = "建立未定号草稿失败".into();
                    return;
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{wid}/publish-working"),
                    Some(json!({ "note": note, "bump": bump })),
                ) {
                    Ok(resp) => {
                        let semver = resp
                            .get("version")
                            .map(|v| s(v, "semver"))
                            .unwrap_or_default();
                        self.msg = format!("已发布 {}（新增 {} 页）。", semver, added);
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("发布草稿失败：{e}"),
                }
            }
            DetailAct::InsertWorkingAt {
                working_id,
                rendition_id,
                base_version_id,
                base_semver,
            } => {
                // Remote landing (async P2-A): same routing
                // as PublishWorking above.
                if self.content_write_is_remote(unit_id) {
                    self.start_insert_working_at_remote(
                        unit_id,
                        working_id,
                        rendition_id,
                        base_version_id,
                        base_semver,
                    );
                    return;
                }
                let live_id = match working_id {
                    Some(id) => Some(id),
                    None => match self.call_work(
                        "POST",
                        &format!("/v1/renditions/{rendition_id}/seed-working"),
                        Some(json!({})),
                    ) {
                        Ok(resp) => resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty()),
                        Err(e) => {
                            self.msg = format!("建立未定号草稿失败：{e}");
                            return;
                        }
                    },
                };
                let Some(wid) = live_id else {
                    self.msg = "建立未定号草稿失败".into();
                    return;
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{wid}/insert-at"),
                    Some(json!({ "base_version_id": base_version_id })),
                ) {
                    Ok(resp) => {
                        let new_semver = resp
                            .get("version")
                            .map(|v| s(v, "semver"))
                            .unwrap_or_default();
                        let shifts: Vec<String> = resp
                            .get("shifts")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .map(|sh| {
                                        format!("{} → {}", s(sh, "from"), s(sh, "to"))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.msg = if shifts.is_empty() {
                            format!(
                                "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 落在首位，成为最新版",
                                new_semver, base_semver
                            )
                        } else {
                            format!(
                                "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 级联顺移：{}",
                                new_semver,
                                base_semver,
                                shifts.join("、")
                            )
                        };
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("定号插入失败：{e}"),
                }
            }
            DetailAct::DropVersion(version_id) => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/delete"),
                    None,
                ) {
                    Ok(_) => {
                        self.msg = "草稿已放弃。".into();
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("放弃草稿失败：{e}"),
                }
            }
            DetailAct::ReorderPages {
                version_id,
                page_ids,
                old_page_ids,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": page_ids })),
                ) {
                    Ok(resp) => {
                        // The governed entry may have landed the
                        // order on a freshly seeded working
                        // draft; the undo entry and the toast
                        // address the version that holds it now.
                        let held_id = resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty())
                            .unwrap_or_else(|| version_id.clone());
                        self.msg = if held_id != version_id {
                            "页序已调整 · 已存入未定号草稿，发布时定号".into()
                        } else {
                            "草稿页序已更新".into()
                        };
                        self.push_undo(
                            "调整草稿页序".to_string(),
                            UndoAction::ReorderDraft {
                                version_id: held_id,
                                unit_id: unit_id.to_string(),
                                old_page_ids,
                            },
                        );
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("调整页序失败：{e}"),
                }
            }
            DetailAct::InsertDraggedPages {
                target_version_id,
                at,
                source_version_id,
                source_slot,
            } => {
                // Remote landing lock (async P2-A): while a
                // TM write for this unit is out, the gesture
                // stands down — the in-flight write's landing
                // speaks, and the lane keeps the unit's writes
                // in submission order.
                if self.content_write_is_remote(unit_id)
                    && self.content_write_pending(unit_id)
                {
                    return;
                }
                // The dragged page's own fragment, built
                // through the copy channel's pick (split +
                // reassemble of the one page), so the insert
                // entity-izes it to itself by fingerprint —
                // the version gains a reference to the same
                // page, never a content copy.
                let built = self
                    .version_fragment_bytes(&source_version_id)
                    .and_then(|frag| self.clip_pick_pages(&frag, &[source_slot]));
                match built {
                    Ok(bytes) if self.content_write_is_remote(unit_id) => {
                        // Remote landing (async P2-A): the
                        // insert rides the unit's TM lane; the
                        // landing handler speaks this arm's
                        // lines.
                        let mut ctx = ContentWriteCtx::new(unit_id);
                        ctx.target_version_id = target_version_id.clone();
                        ctx.at = at;
                        if let Err(e) = self.submit_content_write(
                            RemoteKind::ContentInsertDragged,
                            ctx,
                            format!("/v1/versions/{target_version_id}/insert-pages"),
                            Some(json!({ "at": at, "data_base64": b64e(&bytes) })),
                        ) {
                            self.msg = format!("插入页面失败：{e}");
                        }
                    }
                    Ok(bytes) => match self.call_work(
                        "POST",
                        &format!("/v1/versions/{target_version_id}/insert-pages"),
                        Some(json!({ "at": at, "data_base64": b64e(&bytes) })),
                    ) {
                        Ok(resp) => {
                            let held_id = resp
                                .get("version")
                                .map(|v| s(v, "id"))
                                .filter(|x| !x.is_empty())
                                .unwrap_or_else(|| target_version_id.clone());
                            self.msg = if held_id != target_version_id {
                                "已插入页面 · 已存入未定号草稿，发布时定号".into()
                            } else {
                                format!("已插入到草稿第 {} 页之前", at + 1)
                            };
                            self.reload_unit_detail(unit_id);
                            self.changed(Change::Units);
                        }
                        Err(e) => self.msg = format!("插入页面失败：{e}"),
                    },
                    Err(e) => self.msg = format!("插入页面失败：{e}"),
                }
            }
            DetailAct::MarkLangPages {
                version_id,
                page_ids,
                all_page_ids,
                cur_lang,
                lang,
                ..
            } => {
                // Language marking inside #31 (user rulings
                // 2026-12-01 and 2026-12-03): the pick IS the
                // shown version's whole page set → the run
                // relabels THAT VERSION through the
                // per-version write port (language lives on
                // the version; no same-language sibling card
                // can collide with it); a proper subset → the
                // pages migrate into the target language (core
                // decides move vs copy by the source version's
                // status and refuses an emptying move).
                let label = lang_display_name(&lang);
                let mut pick_sorted = page_ids.clone();
                pick_sorted.sort();
                let mut all_sorted = all_page_ids.clone();
                all_sorted.sort();
                if pick_sorted == all_sorted {
                    // The working draft wears no marking entry
                    // of its own (decision point 4, user ruling
                    // 2026-12-03): its language follows the
                    // version it was seeded from — mark that
                    // card, or publish the draft first. The
                    // check reads the open detail; when the
                    // version cannot be found there the write
                    // proceeds (the menus only assemble this
                    // act over an open detail).
                    let is_working = self
                        .unit_detail_snapshot(unit_id)
                        .map(|detail| {
                            rendition_rows(&detail).iter().any(|row| {
                                row.working
                                    .as_ref()
                                    .is_some_and(|w| s(w, "id") == version_id)
                            })
                        })
                        .unwrap_or(false);
                    if is_working {
                        self.msg = "未定号草稿的语言跟随其来源版本，请对来源版本卡标记语言（或先发布草稿）。".into();
                    } else if cur_lang == lang {
                        self.msg = format!("所选页已是{label}。");
                    } else {
                        match self.call_work(
                            "POST",
                            &format!("/v1/versions/{version_id}/language"),
                            Some(json!({ "lang": lang })),
                        ) {
                            Ok(_) => {
                                self.push_undo(
                                    format!("标记语言为{label}"),
                                    UndoAction::VersionLang {
                                        entries: vec![VersionLangSnap {
                                            unit_id: unit_id.to_string(),
                                            version_id: version_id.clone(),
                                            from_lang: cur_lang.clone(),
                                            to_lang: lang.clone(),
                                        }],
                                    },
                                );
                                self.msg = format!("已标记为{label}。");
                                self.reload_unit_detail(unit_id);
                                self.changed(Change::Units);
                            }
                            Err(e) => self.msg = format!("标记语言失败：{e}"),
                        }
                    }
                } else {
                    match self.call_work(
                        "POST",
                        &format!("/v1/units/{unit_id}/move-pages-to-language"),
                        Some(json!({
                            "from_version_id": version_id,
                            "page_ids": page_ids,
                            "lang": lang,
                        })),
                    ) {
                        Ok(resp) => {
                            let moved = i(&resp, "moved");
                            let copied = resp
                                .get("copied")
                                .and_then(|x| x.as_bool())
                                .unwrap_or(false);
                            self.msg = if copied {
                                format!(
                                    "已复制 {moved} 页到{label}版本线，原页保留。"
                                )
                            } else {
                                format!("已将 {moved} 页移到{label}版本线。")
                            };
                            self.reload_unit_detail(unit_id);
                            self.changed(Change::Units);
                        }
                        Err(e) => self.msg = format!("标记语言失败：{e}"),
                    }
                }
            }
            DetailAct::RenumberVersion { version_id, from, to } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/renumber"),
                    Some(json!({ "semver": to })),
                ) {
                    Ok(_) => {
                        self.msg = format!(
                            "版本号已从 {} 改为 {}（编号变更记录已留存，版本身份不变）。",
                            from, to
                        );
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("改号失败：{e}"),
                }
            }
            DetailAct::CutPages { version_id, slots } => {
                self.clip_register_pending_cut(unit_id, &version_id, &slots);
            }
            DetailAct::CopyPages { version_id, slots } => {
                let source = self.unit_name(unit_id);
                self.clip_copy_pages(unit_id, &version_id, &slots, &source);
            }
            DetailAct::DeletePages { version_id, slots } => {
                // The bottom-bar page delete, verbatim: a
                // draft / working shown version gives its
                // pages up; a published selection is
                // explained, never fallen through.
                let editable = match self.content.stack.top() {
                    ContentFrame::Unit(st) if st.unit_id == unit_id => {
                        find_version(&st.detail, &version_id)
                            .map(|v| {
                                let status = s(v, "status");
                                status == "draft" || status == "working"
                            })
                            .unwrap_or(false)
                    }
                    _ => false,
                };
                if !editable {
                    self.say("已发布版本的页面不能删除（请在草稿中操作）");
                } else if self.clip_delete_working_pages(unit_id, &version_id, &slots) {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == unit_id {
                            st.page_anchor = None;
                            st.page_sel.clear();
                        }
                    }
                }
            }
            DetailAct::PageDropOnVersion {
                version_id,
                page_id,
                slot,
                target_version_id,
            } => {
                self.drag_move_page_to_version(
                    unit_id,
                    &version_id,
                    &page_id,
                    slot,
                    &target_version_id,
                );
            }
            DetailAct::PageDropOnSeam {
                version_id,
                page_id,
                slot,
                rendition_id,
                seat,
            } => {
                self.drag_move_page_to_seam(
                    unit_id,
                    &version_id,
                    &page_id,
                    slot,
                    &rendition_id,
                    seat,
                );
            }
            DetailAct::VersionCardDrop {
                source_version_id,
                target_version_id,
            } => {
                self.drag_merge_version_card(
                    unit_id,
                    &source_version_id,
                    &target_version_id,
                );
            }
            DetailAct::UseSel {
                rendition_id,
                version_id,
                semver,
            } => {
                let body = match &version_id {
                    Some(vid) => json!({ "rendition_id": rendition_id, "version_id": vid }),
                    None => json!({ "rendition_id": rendition_id }),
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/use-sel"),
                    Some(body),
                ) {
                    Ok(_) => {
                        self.msg = if version_id.is_none() {
                            "已恢复默认使用版。".into()
                        } else {
                            format!("已选用 {}。", semver)
                        };
                        self.reload_unit_detail(unit_id);
                    }
                    Err(e) => self.msg = format!("选用失败：{e}"),
                }
            }
            DetailAct::LangMount {
                version_id,
                lang,
                state,
                toast,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/lang-mount"),
                    Some(json!({
                        "version_id": version_id,
                        "lang": lang,
                        "state": state,
                    })),
                ) {
                    Ok(_) => {
                        self.msg = toast;
                        self.reload_unit_detail(unit_id);
                    }
                    Err(e) => self.msg = format!("更新语言挂载失败：{e}"),
                }
            }
            DetailAct::ReorderLine {
                rendition_id,
                version_ids,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/line-order"),
                    Some(json!({
                        "rendition_id": rendition_id,
                        "version_ids": version_ids,
                    })),
                ) {
                    Ok(_) => {
                        self.msg = "版本排序完成，版本号已同步调整。".into();
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("版本排序失败：{e}"),
                }
            }
        }
    }
}

