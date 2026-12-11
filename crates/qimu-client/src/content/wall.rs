use super::*;

// 模块墙本体：导航/主区与 canonical 模块/版本工作区（线 Q）。
// 旧文件夹流墙面已整体退役（六阶段线 R2，裁定 D1）。

impl App {
    pub(crate) fn ct_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row with the new-folder button at its right
        // end (user ruling 2026-11-24, correcting the same-day
        // removal): the button moved here from the tree's 全部 row.
        self.sr_folder_header(ui, "content");
        let mut selected = self.content.folder_filter.clone();
        // 未分类 entry (user ruling 2026-12-02): the content
        // tree carries the sentinel row like the index tree —
        // it is the explicit "no folder" target for imports
        // (selected == Some(""), read as folder_id None by the
        // import entries; see act_import_ppt). The selection
        // changes create / import targets only; what renders
        // is governed by the filter anchor below, never by
        // the selection (folder flow ruling 2026-11-24, kept
        // as the dual-state default).
        let anchor = self.content.folder_anchor.clone();
        let gestures = self.folder_tree(ui, &mut selected, true, "content", anchor.as_deref());
        // The landing is the shared outlet's now (user
        // ruling 2026-12-05): from any depth a click returns
        // to the wall and scrolls to the folder's block —
        // the 2026-11-26 deep-page discipline is superseded.
        // content_wall takes the intent later in this same
        // frame (the sidebar renders before the body).
        self.tree_click_landing(TreeDomain::Content, &gestures, selected);
    }

    pub(crate) fn ct_main_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out: a frame's form state is rendered
        // alongside &mut self, which borrowing the stack would
        // forbid. A placeholder wall frame sits in the taken
        // frame's place meanwhile — it is never rendered; the
        // taken frame is what gets drawn.
        let depth = self.content.stack.depth();
        let mut frame = self
            .content
            .stack
            .replace_top(ContentFrame::Wall(WallState::default()));
        let closed = match &mut frame {
            ContentFrame::Unit(st) => {
                self.rendering_unit = Some(st.unit_id.clone());
                if let Some(light_pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    let modal_above = light_pos + 1 < self.overlays.len();
                    let light_unit = st.unit_id.clone();
                    // Keep the Unit frame back on the stack while light_ui
                    // runs so light_ui and binding callbacks can inspect it.
                    self.content.stack.replace_top(frame);
                    if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                        let next = ui
                            .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                            .inner;
                        if let Some(back) = next {
                            let at = light_pos.min(self.overlays.len());
                            self.overlays.insert(at, back);
                        }
                    }
                    self.rendering_unit = None;
                    let _ = light_unit;
                    if let Some(unit_id) = self.pending_unit_reload.take() {
                        self.reload_unit_detail(&unit_id);
                    }
                    return;
                }
                // #101 mount: the whole page rides the ONE
                // standard body frame (line WR) — sides 22,
                // top 20, bottom 14 from body_frame itself,
                // the same seat as #30 / #20. The title row
                // and the body below it both live inside this
                // frame; the hand-composed split that stood
                // here (sides zeroed at the mount, the title
                // row and the body each re-applying their own
                // 22px inside) is retired — one margin, one
                // source.
                body_frame().show(ui, |ui| {
                    self.unit_detail(ui, st);
                });
                self.rendering_unit = None;
                st.closed
            }
            ContentFrame::Wall(_) => {
                self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
                if self.content.cache_open {
                    // The cache view replaces the wall this
                    // frame, so a scroll intent registered from
                    // the sidebar has nowhere to land: drop it
                    // rather than letting it fire when the wall
                    // comes back (direction B: only the click
                    // made while the wall shows may scroll it).
                    self.content.scroll_intent = None;
                    self.content_cache_body(ui);
                } else {
                    self.module_workspace_ui(ui);
                }
                false
            }
        };
        if self.content.stack.depth() == depth {
            if closed {
                self.content.stack.pop();
            } else {
                self.content.stack.replace_top(frame);
            }
        }
        if let Some(unit_id) = self.pending_unit_reload.take() {
            self.reload_unit_detail(&unit_id);
        }
        // The whole-module delete confirm stands on this
        // face (line XT-6, gap G5): the bottom bar armed it,
        // the face renders and answers it.
        self.module_delete_confirm_ui(ui);
    }

    /// The whole-module delete confirmation (line XT-6, gap
    /// G5): the bottom bar's module targets arm
    /// `module_delete_confirm` (deck_bar/delete.rs) and this
    /// face renders the US standard confirm — one module is
    /// named with its version count, several are confirmed in
    /// one merged sentence (the XT plan's wording contract).
    /// Only the confirmed answer runs the module-bin route
    /// (line XT-1) per module; successes shed their selection
    /// and drop the bin face's memo so it re-reads.
    fn module_delete_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(pending) = self.content.module_delete_confirm.clone() else {
            return;
        };
        let (title, body) = if pending.len() == 1 {
            let (_, name, count) = &pending[0];
            let body = if *count > 0 {
                format!(
                    "{}「{}」{} {} {}",
                    tr("模块"),
                    name,
                    tr("及其全部"),
                    count,
                    tr("个版本将整体移入回收站，可随时恢复。")
                )
            } else {
                format!(
                    "{}「{}」{}",
                    tr("模块"),
                    name,
                    tr("将整体移入回收站，可随时恢复。")
                )
            };
            (tr("删除模块"), body)
        } else {
            let names = pending
                .iter()
                .map(|(_, n, _)| format!("「{n}」"))
                .collect::<Vec<_>>()
                .join("、");
            let total: usize = pending.iter().map(|(_, _, c)| c).sum();
            (
                tr("删除模块"),
                format!(
                    "{} {} {}（{}）{} {} {}",
                    tr("选中的"),
                    pending.len(),
                    tr("个模块"),
                    names,
                    tr("及其全部"),
                    total,
                    tr("个版本将整体移入回收站，可随时恢复。")
                ),
            )
        };
        let outcome = crate::modal_kit::confirm(
            ui.ctx(),
            egui::Id::new("module_delete_confirm"),
            crate::modal_kit::ConfirmSpec::danger(
                &title,
                &body,
                &tr("移入回收站"),
            ),
        );
        use crate::modal_kit::ConfirmOutcome;
        match outcome {
            ConfirmOutcome::Pending => {}
            ConfirmOutcome::Cancelled | ConfirmOutcome::Alt => {
                self.content.module_delete_confirm = None;
            }
            ConfirmOutcome::Confirmed => {
                self.content.module_delete_confirm = None;
                let mut ok = 0usize;
                let mut ok_ids: Vec<String> = Vec::new();
                let mut failures: Vec<String> = Vec::new();
                for (id, name, _) in &pending {
                    match self.call_work(
                        "DELETE",
                        &format!("/v1/modules/{id}"),
                        None,
                    ) {
                        Ok(_) => {
                            ok += 1;
                            ok_ids.push(id.clone());
                            self.content.module_multi.retain(|m| m != id);
                            if self.content.module_selected_id.as_deref()
                                == Some(id.as_str())
                            {
                                self.content.module_selected_id = None;
                            }
                        }
                        Err(e) => {
                            failures.push(format!("「{name}」：{e}"));
                        }
                    }
                }
                if ok > 0 {
                    // Line YS: the batch joins the application
                    // history as one record — its undo restores
                    // every module the confirm binned.
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::ModuleTrashed {
                            module_ids: ok_ids,
                        },
                    );
                    self.trash.loaded = false;
                    self.changed(Change::Units);
                    self.changed(Change::Trash);
                }
                let mut lines: Vec<String> = Vec::new();
                if pending.len() == 1 && ok == 1 {
                    lines.push(craft_i18n::fmt(
                        tr("「{name}」已整体移入回收站"),
                        &[("name", pending[0].1.as_str())],
                    ));
                } else if ok > 0 {
                    lines.push(craft_i18n::fmt(
                        tr("已整体移入回收站 {n} 个模块"),
                        &[("n", &ok.to_string())],
                    ));
                }
                if !failures.is_empty() {
                    lines.push(format!(
                        "{}：{}",
                        tr("未能删除"),
                        failures.join("；")
                    ));
                }
                if !lines.is_empty() {
                    self.say(lines.join("；"));
                }
            }
        }
    }

    /// The toolbar seats' target for one module selected on
    /// this workspace (line UB, gap G-U1): the module's
    /// in-use version — the very version the workspace's own
    /// list read resolves for the card face (the follow-latest
    /// resolution in the presentation language) — with the
    /// module's display name. A module with no formal version
    /// to follow falls back to the version its detail would
    /// show (the #31 face's own default derivation over the
    /// module detail read), so a draft-only module still
    /// names the version on show in its detail.
    pub(crate) fn canonical_module_seat_target(
        &self,
        module_id: &str,
    ) -> Option<(String, String)> {
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let row = modules.iter().find(|m| s(m, "id") == module_id)?;
        let name = s(row, "name");
        let resolved = row
            .get("latest_resolution")
            .map(|r| s(r, "version_id"))
            .unwrap_or_default();
        if !resolved.is_empty() {
            return Some((resolved, name));
        }
        let detail = self
            .call_work("GET", &format!("/v1/modules/{module_id}"), None)
            .ok()?;
        let versions: Vec<crate::content_detail::CanonicalVersion> = detail
            .get("versions")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(crate::content_detail::canonical_version_from)
                    .collect()
            })
            .unwrap_or_default();
        crate::content_detail::canonical_default_version(&versions)
            .map(|vid| (vid, name))
    }

    /// The bottom bar's seat targets over this workspace's
    /// selection (line WC): for each selected module, in
    /// selection order, the version its card face presents
    /// — the follow-latest resolution in the presentation
    /// language, else the draft cover — kept only when
    /// that version presents at least one page. One list
    /// read serves the whole selection, the same read the
    /// single-module seat target spends. Returns
    /// (module_id, version_id, display name) triples.
    pub(crate) fn canonical_wall_seat_targets(
        &self,
        ids: &[String],
    ) -> Vec<(String, String, String)> {
        if ids.is_empty() {
            return Vec::new();
        }
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let Some(row) = modules.iter().find(|m| s(m, "id") == *id) else {
                continue;
            };
            let cover = row
                .get("latest_resolution")
                .filter(|r| !s(r, "version_id").is_empty())
                .or_else(|| {
                    row.get("draft_cover")
                        .filter(|d| !s(d, "version_id").is_empty())
                });
            let Some(cover) = cover else { continue };
            let pages = cover
                .get("page_count")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if pages >= 1 {
                out.push((id.clone(), s(cover, "version_id"), s(row, "name")));
            }
        }
        out
    }

    /// The one module's wall seat with the page count of
    /// the group it presents (line XT-5, gap G4): the same
    /// cover read canonical_wall_seat_targets spends — the
    /// follow-latest resolution in the presentation
    /// language, else the draft cover — but unfiltered, so
    /// the caller can gate on the count itself. The count
    /// is the cover's presented-group page count (the list
    /// read's own figure: the resolved language's group).
    /// Returns (version_id, display name, page count).
    pub(crate) fn canonical_module_seat_presentation(
        &self,
        module_id: &str,
    ) -> Option<(String, String, usize)> {
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self
            .call_work(
                "GET",
                &format!("/v1/modules?language={requested_language}"),
                None,
            )
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let row = modules.iter().find(|m| s(m, "id") == module_id)?;
        let cover = row
            .get("latest_resolution")
            .filter(|r| !s(r, "version_id").is_empty())
            .or_else(|| {
                row.get("draft_cover")
                    .filter(|d| !s(d, "version_id").is_empty())
            })?;
        let pages = cover
            .get("page_count")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Some((s(cover, "version_id"), s(row, "name"), pages.max(0) as usize))
    }

    /// Run the module-level merge (line M route) from the
    /// wall: the source module's versions all transfer into
    /// the target as drafts and the source dissolves. No
    /// renumber prompt — a module merge never asks (ruling
    /// 2026-12-05 23:52). Shared by the card menu's two-step
    /// arm and the card drop, which fires it directly on
    /// release: no confirmation stands between a drop and
    /// the merge (user ruling 2026-12-07 13:25, line YK).
    fn module_merge_into(
        &mut self,
        source: &str,
        target: &str,
        source_name: &str,
        target_name: &str,
    ) {
        match self.call_work("POST", "/v1/modules/merge", Some(json!({
            "source_module_id": source, "target_module_id": target
        }))) {
            Ok(v) => {
                let outcome = v.get("outcome").cloned().unwrap_or(Value::Null);
                let moved = outcome.get("transferred_version_ids")
                    .and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                let demoted = outcome.get("demoted_formal_count")
                    .and_then(Value::as_u64).unwrap_or(0);
                self.after_module_absorbed(source, target);
                self.msg = format!("「{source_name}」已合并到「{target_name}」：{moved} 个版本过户为草稿（{demoted} 个正式版脱号），来源模块已消解");
            }
            Err(e) => self.msg = format!("模块合并失败：{e}"),
        }
    }

    /// The selection fixups every absorb-the-source road
    /// shares once the source module is gone: the wall's
    /// selection follows to the target, the source leaves the
    /// multi-selection, and a two-step merge arming clears.
    fn after_module_absorbed(&mut self, source: &str, target: &str) {
        if self.content.module_selected_id.as_deref() == Some(source) {
            self.content.module_selected_id = Some(target.to_string());
        }
        self.content.module_multi.retain(|m| m != source);
        self.content.module_merge_module_source = None;
    }

    /// A card dropped onto another card (line YO): probe
    /// first, then split — no dialog either way. An eligible
    /// pair simple-binds (the source formal version's page
    /// groups move into the target's in-use version and the
    /// source dissolves); an ineligible pair takes the
    /// ordinary merge and the receipt names the reason it did
    /// not bind. A probe or bind failure merges nothing and
    /// says so — no half state, no silent downgrade.
    fn module_drop_merge(&mut self, source: &str, target: &str, target_name: &str) {
        let body = json!({
            "source_module_id": source, "target_module_id": target
        });
        let probe =
            match self.call_work("POST", "/v1/modules/simple-bind-check", Some(body.clone())) {
                Ok(v) => v.get("probe").cloned().unwrap_or(Value::Null),
                Err(e) => {
                    self.msg = format!("简单绑定失败：{e}");
                    return;
                }
            };
        if probe
            .get("eligible")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            match self.call_work("POST", "/v1/modules/merge-simple-bind", Some(body)) {
                Ok(_) => {
                    self.after_module_absorbed(source, target);
                    self.msg = format!("已简单绑定到《{target_name}》");
                }
                Err(e) => self.msg = format!("简单绑定失败：{e}"),
            }
            return;
        }
        let reason = simple_bind_block_reason(&probe);
        match self.call_work("POST", "/v1/modules/merge", Some(body)) {
            Ok(_) => {
                self.after_module_absorbed(source, target);
                self.msg = format!("已按普通合并处理，未简单绑定：{reason}");
            }
            Err(e) => self.msg = format!("模块合并失败：{e}"),
        }
    }
    /// Re-file a module under another folder (line UF): the
    /// card drop onto a folder section and the card menu's
    /// move-to-folder land on the one canonical filing route —
    /// placement only, never a merge (move ≠ merge).
    pub(crate) fn module_move_to_folder(&mut self, module_id: &str, folder_id: &str) {
        match self.call_work("POST", &format!("/v1/modules/{module_id}/folder"), Some(json!({
            "folder_id": folder_id
        }))) {
            Ok(_) => self.msg = "模块已移动到文件夹".to_string(),
            Err(e) => self.msg = format!("移动模块失败：{e}"),
        }
    }

    /// Perform a #30 card drag's seat drop (line WK): the
    /// batch lands in `folder` (None = the folder-less root
    /// group) in front of `before` (None = the group's end).
    /// Dropping the batch in front of one of its own members,
    /// or exactly where it already sits, is a quiet no-op —
    /// the folder drag's caliber (the retired wall's
    /// card_drag_move, on the canonical routes). A drop
    /// inside the batch's own group is a pure reseat
    /// (POST /v1/modules/reseat); a drop into another group
    /// re-files each stray member first (the standing folder
    /// route — the core clears its seat on the way in) and
    /// reseats the batch at the seam there, so one drop does
    /// rehome + seat together.
    fn module_card_drop_move(
        &mut self,
        modules: &[Value],
        display_order: &[String],
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        let folder_of = |id: &str| -> String {
            modules
                .iter()
                .find(|m| s(m, "id") == id)
                .map(|m| s(m, "folder_id"))
                .unwrap_or_default()
        };
        let target = folder.clone().unwrap_or_default();
        // Already exactly there? Only a same-group drop can
        // be: simulate it on the display order and compare.
        if ids.iter().all(|id| folder_of(id) == target) {
            let mut next: Vec<String> = display_order
                .iter()
                .filter(|id| !ids.contains(id))
                .cloned()
                .collect();
            let at = match &before {
                Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
                None => {
                    // The target group's end in display order:
                    // just past its last remaining member.
                    let mut end = next.len();
                    for (idx, id) in next.iter().enumerate() {
                        if folder_of(id) == target {
                            end = idx + 1;
                        }
                    }
                    end
                }
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == display_order {
                return;
            }
        }
        let moved = ids.len();
        // Rehome the strays first (their seats clear
        // server-side), then reseat the batch at the seam in
        // its group.
        for id in &ids {
            if folder_of(id) != target {
                self.module_move_to_folder(id, &target);
            }
        }
        match self.call_work(
            "POST",
            "/v1/modules/reseat",
            Some(json!({ "ids": ids, "before_id": before })),
        ) {
            Ok(_) => self.msg = format!("已移动 {moved} 个模块"),
            Err(e) => self.msg = format!("移动失败：{e}"),
        }
    }

    /// Revise the language of a module's only page group
    /// (user ruling 2026-12-06 23:35): the card menu's
    /// 修订语言 lands on the one canonical route — the core
    /// renames the group in a single transaction and
    /// re-validates the one-version / one-group gate there,
    /// so the menu's payload gate is only the display half.
    fn module_revise_language(&mut self, version_id: &str, language: &str) {
        match self.call_work(
            "POST",
            &format!("/v1/module-versions/{version_id}/revise-language"),
            Some(json!({ "language": language })),
        ) {
            Ok(_) => self.msg = format!("页面集语言已修订为「{language}」"),
            Err(e) => self.msg = format!("修订语言失败：{e}"),
        }
    }

    /// The #30 wall (line UF): the original wall's form —
    /// folder sections under the shared #30 group headers,
    /// the standard-card grid, covers through the canonical
    /// thumbnail channel — over the canonical module list
    /// read (the same read `canonical_module_seat_target`
    /// resolves from: each module's follow-latest
    /// presentation in the presentation language, line A2).
    /// Version management lives on the #31 detail face
    /// (user ruling 2026-12-06 22:47 — no side panel on
    /// this wall; the card open gesture drills into #31);
    /// the face's writes are all canonical module-model
    /// routes.
    ///
    /// The old wall's gestures were re-judged one by one
    /// under the new foundation, never revived wholesale:
    /// card drags re-file (drop on a folder section) or arm
    /// the module-merge confirmation (drop on a module
    /// card); the drag-bind / simple-binding composite drops
    /// have no canonical equivalent and are not carried;
    /// the jump-to-this-wall pick sessions stay hosted by
    /// the canonical pick panels on the index face (their
    /// landings unchanged) — the wall restores the browsing
    /// gestures only (select, double-click drills to #31).
    fn module_workspace_ui(&mut self, ui: &mut egui::Ui) {
        // The list read carries each module's follow-latest card
        // presentation, resolved per language (line A2): the
        // requested language is the global content-language
        // preference (`pref_lang`, line L1) — the same first
        // choice the legacy wall's cover walk takes. Each row
        // also carries its folder_id (the core module record),
        // which is all the section partition needs (gap G-U4:
        // the read was never folder-blind; the old face never
        // grouped by it).
        let pref = self.pref_lang();
        let requested_language = if pref.is_empty() {
            "zh".to_string()
        } else {
            pref
        };
        let modules = self.call_work("GET", &format!("/v1/modules?language={requested_language}"), None)
            .ok().and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();

        // The 重选页面 sort face (user ruling 2026-12-11):
        // while its draft order stands, this wall renders
        // the thumbnail sort face instead of the picking
        // wall — the session underneath is untouched until
        // the sort face's own 确认 writes the draft back.
        if self
            .build_index
            .as_ref()
            .is_some_and(|sess| sess.sort_draft.is_some())
        {
            self.reselect_sort_body(ui, &modules);
            return;
        }

        // No filter banner on this wall (user ruling
        // 2026-12-06 19:12): the double-click filter and
        // its anchor stand exactly as they were, but the
        // standing "正在筛选" line and its clear button
        // (line UK, after DIAG-30-ONEFOLDER) are removed —
        // the filter carries no notice, and leaving it is
        // the sidebar's plain click, as before.

        // No head block on this wall (user ruling 2026-12-06
        // 18:07): the title-with-count, the name search, the
        // create-module form and the import button that the
        // shell swap (line UF) restored at the top are all
        // removed — the wall opens straight on its sections.
        // The core create/import capabilities stay; their
        // entries live elsewhere (module creation in the
        // empty-folder placeholder, import on the standing
        // funnels: file drop, Ctrl+V paste, the #20 box).
        // No back link at the head either: the home
        // deep-jump's return is the bottom bar's back button
        // (back convergence, user ruling 2026-12-06 17:50).

        // The build-an-index session's top bar (line XN-2):
        // while a session stands, this wall is its picking
        // face and the bar is the session's head — the name,
        // the landing folder, the picks in their order, and
        // the session's two exits. The skeleton
        // (index/build_session.rs) owns the state it binds;
        // this workspace only renders it.
        if self.build_index.is_some() {
            self.build_index_bar(ui, &modules);
        }
        // The insert-pick session's top bar (user ruling
        // 2026-12-11): while it stands, this wall is the
        // #20.1.1 insert's picking face — the picks in
        // their order and the session's two exits. The
        // skeleton (index/insert_session.rs) owns the
        // state it binds; this workspace only renders it.
        if self.insert_pick.is_some() {
            self.insert_pick_bar(ui, &modules);
        }

        // The module-merge arm banner (the two-step gesture's
        // standing state, completable from any card's menu or
        // by dropping the source card onto its target).
        if let Some(source) = self.content.module_merge_module_source.clone() {
            let source_name = modules.iter().find(|m| s(m, "id") == source)
                .map(|m| s(m, "name")).filter(|n| !n.is_empty())
                .unwrap_or(source.clone());
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 20,
                    right: 20,
                    top: 12,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("模块合并来源：{source_name}（点目标模块卡菜单的「合并到此模块」，或把来源卡拖到目标卡上）"));
                        if ui.small_button("取消").clicked() { self.content.module_merge_module_source = None; }
                    });
                });
        }

        // The folder sections (gap G-U4): the sidebar seats
        // land here — the one-shot scroll intent is taken now
        // and spent inside the scroll area, the filter anchor
        // admits its subtree, and the partition is this
        // frame's pure function of the list read and the
        // folder table (the #20 canonical list's discipline,
        // line DF3, carried to this wall).
        let wall_scroll = self.content.scroll_intent.take();
        let wall_anchor = self.content.folder_anchor.clone();
        let folder_set = wall_anchor
            .as_ref()
            .map(|anchor| module_folder_subtree(&self.folders, anchor));
        // The toolbar search's landing on this wall (line
        // XW, user ruling 2026-12-07 09:21): the term the
        // toolbar run left in `module_search` narrows the
        // list by name / description before the partition —
        // the wall presents the matches in its own sections,
        // and an empty term (the search's exit) restores
        // the full wall. While a search stands, the empty
        // folders' placeholder sections do not render:
        // they are create/import entries, not matches.
        let searching = !self.content.module_search.trim().is_empty();
        let shown_modules: Vec<Value> = if searching {
            modules
                .iter()
                .filter(|m| {
                    crate::workspace_controls::wall_search_hit(
                        &self.content.module_search,
                        &[&s(m, "name"), &s(m, "description")],
                    )
                })
                .cloned()
                .collect()
        } else {
            modules.clone()
        };
        let sections = module_wall_sections(
            &shown_modules,
            &self.folders,
            &self.lang_priority_codes(),
            folder_set.as_ref(),
            !searching,
        );
        let listed = sections.iter().map(|sec| sec.rows.len()).sum::<usize>();

        // Card intents, collected during the grid render and
        // spent after it (the canonical faces' discipline:
        // navigation and writes never run inside the scroll
        // render's closures).
        let mut acts: Vec<ModuleWallAct> = Vec::new();
        let mut display_order: Vec<String> = Vec::new();
        // The card drag's source, in the version drag's
        // homegrown posture: state on ContentState, set at
        // drag start (a later element in this same render
        // already sees it), spent by the drop checks below,
        // cleared once the pointer lifts.
        let mut drag_source = if self.build_index.is_some() || self.insert_pick.is_some() {
            // A build session suspends the card drag whole
            // (line XN-2): no source is taken up, so the
            // body's drag resolve never runs in a session.
            None
        } else {
            self.content.module_card_drag.clone()
        };
        let released = ui.input(|i| i.pointer.any_released());
        // The card context menu's data, precomputed here:
        // the menu renders inside nested closures, which
        // never reach back into self (the canonical faces'
        // discipline — render from locals, collect actions).
        let folder_menu: Vec<(String, String)> = self.folders.iter()
            .filter(|f| s(f, "scope") == "content")
            .filter_map(|f| {
                let fid = s(f, "id");
                if fid.is_empty() {
                    None
                } else {
                    Some((
                        fid,
                        crate::index_controls::folder_chain_label(
                            &self.folders,
                            f,
                            &self.lang_priority_codes(),
                        ),
                    ))
                }
            })
            .collect();
        let merge_source_now = self.content.module_merge_module_source.clone();
        let modules_len = modules.len();
        // The 修订语言 menu's candidates (user ruling
        // 2026-12-06 23:35): the configured content
        // languages — the same universe the translate flow
        // picks its targets from — as (code, name) pairs.
        let lang_options = self.lang_options.clone();

        // No version panel on this wall (user ruling
        // 2026-12-06 22:47): version management lives on
        // the #31 detail face, reached by the card open
        // gesture — the wall is the pure card wall.
        let mut blank_clear = false;
        // The drag resolve's geometry (line WK): every card's
        // rect with its home folder, every section block's
        // rect, and the empty folders' placeholder rects —
        // rebuilt by the body render below and read by its
        // closing resolve, the folder tree's row-rects
        // discipline.
        let mut card_rects: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
        let mut block_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
        let mut empty_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
        let mut ctx = ModuleWallRenderCtx {
            wall_scroll,
            wall_anchor: wall_anchor.as_deref(),
            listed,
            sections: &sections,
            folder_menu: &folder_menu,
            lang_options: &lang_options,
            merge_source_now: merge_source_now.as_deref(),
            modules_len,
            released,
            drag_source: &mut drag_source,
            display_order: &mut display_order,
            acts: &mut acts,
            blank_clear: &mut blank_clear,
            card_rects: &mut card_rects,
            block_rects: &mut block_rects,
            empty_rects: &mut empty_rects,
        };
        self.module_wall_body(ui, &mut ctx);

        // The drag state outlives the render only while the
        // drag does.
        self.content.module_card_drag = if released { None } else { drag_source };

        // (In a build session a blank click clears nothing:
        // the picks are the session's own state, and the
        // standing selection this clear serves is neither
        // read nor written while the session stands — line
        // XN-2, XN plan §3.3.)
        if blank_clear
            && self.build_index.is_none()
            && self.insert_pick.is_none()
            && acts.is_empty()
            && self.overlays.is_empty()
            && self.content.module_pending_create.is_none()
            && self.content.module_rename.is_none()
        {
            self.content.module_selected_id = None;
            self.content.module_multi.clear();
        }

        // A wall module's display name, for the merge
        // receipt (line YK): the name the wall shows, the
        // id itself when the row carries none.
        let name_of = |id: &str| {
            modules
                .iter()
                .find(|m| s(m, "id") == id)
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_string())
        };

        // Spend the collected card intents.
        for act in acts {
            match act {
                ModuleWallAct::Select { id, ctrl, shift } => {
                    if shift {
                        // The display-order range between the
                        // anchor and the clicked card replaces
                        // the multi set; the anchor stays.
                        if let Some(anchor) = self.content.module_selected_id.clone() {
                            let a = display_order.iter().position(|m| m == &anchor);
                            let b = display_order.iter().position(|m| m == &id);
                            if let (Some(a), Some(b)) = (a, b) {
                                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                                self.content.module_multi =
                                    display_order[lo..=hi].to_vec();
                            }
                        } else {
                            self.content.module_selected_id = Some(id);
                            self.content.module_multi.clear();
                        }
                    } else if ctrl {
                        if let Some(at) = self.content.module_multi.iter().position(|m| m == &id) {
                            self.content.module_multi.remove(at);
                        } else {
                            self.content.module_multi.push(id.clone());
                        }
                        self.content.module_selected_id = Some(id);
                    } else {
                        self.content.module_selected_id = Some(id);
                        self.content.module_multi.clear();
                    }
                }
                ModuleWallAct::Open(id) => {
                    // The drill lands on the #31 detail face
                    // (open_unit_detail's canonical frame);
                    // version management lives there — this
                    // wall keeps no panel state (user ruling
                    // 2026-12-06 22:47).
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::BuildToggle(id) => {
                    if let Some(session) = &mut self.build_index {
                        session.toggle_module(&id);
                    }
                }
                ModuleWallAct::InsertToggle { id, ctrl, shift } => {
                    if let Some(session) = &mut self.insert_pick {
                        if session.replace.is_some() {
                            // The 模块更换 replacement's
                            // gestures (user ruling
                            // 2026-12-11): Ctrl/Shift+click
                            // multi-selects, a plain click
                            // single-selects — the wall's
                            // standing selection model on
                            // the picks.
                            session.wall_click(&id, ctrl, shift, &display_order);
                        } else {
                            session.toggle_module(&id);
                        }
                    }
                }
                ModuleWallAct::InsertDrill(id) => {
                    if let Some(session) = &mut self.insert_pick {
                        // 先入选再下钻，the build session's
                        // posture: a card drilled into
                        // before it was ever clicked gains
                        // the follow-latest pick at the
                        // drill's door; the #31 confirm is
                        // what re-pins it to the chosen
                        // version, and leaving #31
                        // unconfirmed keeps this pick
                        // exactly as it stands here.
                        if session.pick_for(&id).is_none() {
                            session.toggle_module(&id);
                        }
                        session.drill_module = Some(id.clone());
                    }
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::BuildDrill(id) => {
                    if let Some(session) = &mut self.build_index {
                        // 先入选再下钻 (XN plan §3.3): a card
                        // drilled into before it was ever
                        // clicked gains the follow-latest
                        // pick at the drill's door; the
                        // confirm in #31 is what re-pins it
                        // (line XN-3), and leaving #31
                        // unconfirmed keeps this pick exactly
                        // as it stands here.
                        if session.pick_for(&id).is_none() {
                            session.toggle_module(&id);
                        }
                        session.drill_module = Some(id.clone());
                    }
                    self.content.module_selected_id = Some(id.clone());
                    self.open_unit_detail(&id);
                }
                ModuleWallAct::Rename(id, name, description) => {
                    self.content.module_rename = Some((id, name, description));
                }
                ModuleWallAct::MoveFolder(id, folder) => {
                    self.module_move_to_folder(&id, &folder);
                }
                ModuleWallAct::ReviseLanguage(version_id, language) => {
                    self.module_revise_language(&version_id, &language);
                }
                ModuleWallAct::MergeSource(id) => {
                    self.content.module_merge_module_source = Some(id);
                }
                ModuleWallAct::MergeInto(target) => {
                    if let Some(source) = self.content.module_merge_module_source.clone() {
                        if source != target {
                            self.module_merge_into(
                                &source,
                                &target,
                                &name_of(&source),
                                &name_of(&target),
                            );
                        }
                    }
                }
                ModuleWallAct::CancelMergeSource => {
                    self.content.module_merge_module_source = None;
                }
                ModuleWallAct::DropMerge(source, target) => {
                    // A card dropped onto another card lands
                    // on release — no confirmation stands
                    // between the drop and the landing (user
                    // ruling 2026-12-07 13:25, line YK). The
                    // landing itself splits on the simple-bind
                    // probe (line YO): eligible pairs bind,
                    // the rest merge ordinarily and the
                    // receipt says why they did not bind.
                    if source != target {
                        self.module_drop_merge(&source, &target, &name_of(&target));
                    }
                }
                ModuleWallAct::DropSeat(ids, folder, before) => {
                    self.module_card_drop_move(
                        &modules,
                        &display_order,
                        ids,
                        folder,
                        before,
                    );
                }
                ModuleWallAct::EmptyNew(folder) => {
                    self.content.folder_filter = Some(folder.clone());
                    self.content.module_pending_create = Some(folder);
                }
                ModuleWallAct::EmptyImport(folder) => {
                    // The root bucket's key is a section pseudo
                    // key, not a folder id: map it back to the
                    // no-folder sentinel here, exactly as the
                    // EmptyNew create dialog below maps it, so
                    // the import funnel (which normalizes only
                    // the "" sentinel, 2026-12-02 caliber) never
                    // receives "__root__" as a pseudo folder id.
                    let folder = if folder == "__root__" {
                        String::new()
                    } else {
                        folder
                    };
                    self.act_import_ppt_into(Some(folder));
                }
            }
        }

        // The empty-folder placeholder's create dialog: the
        // wall-top create form is gone (user ruling
        // 2026-12-06 18:07), so the placeholder's entry
        // takes the name here, in the rename dialog's
        // posture. The write is the removed form's own POST,
        // filed into the folder the placeholder stands for.
        if self.content.module_pending_create.is_some() {
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("新建模块")
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.content.module_new_name)
                            .hint_text("输入模块名称")
                            .desired_width(260.0),
                    );
                    ui.horizontal(|ui| {
                        confirm = ui.button("创建模块").clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                let name = self.content.module_new_name.trim().to_string();
                if name.is_empty() {
                    self.msg = "请先填写模块名称".to_string();
                } else if let Some(folder) = self.content.module_pending_create.take() {
                    let folder_id = if folder == "__root__" {
                        String::new()
                    } else {
                        folder
                    };
                    match self.call_work(
                        "POST",
                        "/v1/modules",
                        Some(json!({
                            "name": name, "description": "",
                            "group_id": self.content.import_group,
                            "folder_id": folder_id
                        })),
                    ) {
                        Ok(v) => {
                            let id = v.get("module").map(|m| s(m, "id")).unwrap_or_default();
                            self.content.module_new_name.clear();
                            if !id.is_empty() {
                                self.content.module_selected_id = Some(id);
                            }
                            self.msg = "模块已创建".to_string();
                        }
                        Err(e) => self.msg = format!("创建模块失败：{e}"),
                    }
                }
            } else if cancel {
                self.content.module_pending_create = None;
            }
        }

        // The card rename dialog: the write carries the full
        // (name, description) pair — the route treats an
        // absent field as empty, so the description rides
        // back verbatim.
        if self.content.module_rename.is_some() {
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("重命名模块")
                .collapsible(false).resizable(false)
                .show(ui.ctx(), |ui| {
                    if let Some((_, draft, _)) = &mut self.content.module_rename {
                        ui.add(egui::TextEdit::singleline(draft)
                            .hint_text("模块名称").desired_width(260.0));
                    }
                    ui.horizontal(|ui| {
                        confirm = ui.button("确认").clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                if let Some((mid, name, description)) = self.content.module_rename.take() {
                    let name = name.trim().to_string();
                    if name.is_empty() {
                        self.msg = "模块名称不能为空".to_string();
                        self.content.module_rename = Some((mid, name, description));
                    } else {
                        match self.call_work("PUT", &format!("/v1/modules/{mid}"), Some(json!({
                            "name": name, "description": description
                        }))) {
                            Ok(_) => self.msg = "模块已重命名".to_string(),
                            Err(e) => self.msg = format!("重命名失败：{e}"),
                        }
                    }
                }
            } else if cancel {
                self.content.module_rename = None;
            }
        }
    }

    /// The build-an-index session's top bar (line XN-2,
    /// XN plan §3.3): the session's head on its picking
    /// face. Left to right: the name field (the name lives
    /// here, per ruling point Q1 — validated by the
    /// skeleton's finish, never by a dialog in front of the
    /// wall), the landing folder switch (the create
    /// dialog's own list caliber: index-scope folders by
    /// chain label, "" as 未分类（根目录）), and the
    /// session's two exits — 完成 onto the skeleton's
    /// whole-order create write path, 取消 discarding the
    /// picks. Both are session exits, not page navigation:
    /// the page-level back stays the bottom bar's alone
    /// (back convergence, user ruling 2026-12-06 17:50).
    ///
    /// Below the head row, the picks ride as chips IN PICK
    /// ORDER: module name, its strategy （保持最新 / 固定
    /// vX), its place number, and the reorder / remove
    /// seats. Reorder and remove edit the session's picks
    /// Vec and nothing else — the finish writes the picks
    /// as the new index's first commit in exactly this
    /// order (the skeleton's write path reads the Vec as
    /// it stands), so the bar IS the pre-commit order, not
    /// a picture of it. A fixed pick's version number
    /// resolves off the module detail read — the pick
    /// panel's own source (index/canonical.rs).
    /// The insert-pick session's top bar (user ruling
    /// 2026-12-11): the picks in their order with their
    /// strategies, and the session's two exits — 确认插入
    /// lands them at the captured seam and returns to
    /// #20.1.1, 取消 returns with nothing inserted and
    /// the seam still located. Modules already in the
    /// index stand greyed on the wall below; this bar
    /// only ever names the new picks.
    fn insert_pick_bar(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        let Some(session) = self.insert_pick.clone() else {
            return;
        };
        let mut chips: Vec<(String, String)> = Vec::new();
        for pick in &session.picks {
            let name = modules
                .iter()
                .find(|m| s(m, "id") == pick.module_id)
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| pick.module_id.clone());
            let strategy = match &pick.version_id {
                None => tr("保持最新").to_string(),
                Some(version_id) => {
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                        .ok();
                    let number = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default()
                        .iter()
                        .find(|v| s(v, "id") == *version_id)
                        .map(|v| s(v, "number"))
                        .filter(|n| !n.is_empty());
                    match number {
                        Some(n) => craft_i18n::fmt(tr("固定 v{n}"), &[("n", &n)]).to_string(),
                        None => tr("固定版").to_string(),
                    }
                }
            };
            chips.push((name, strategy));
        }
        let mut swap: Option<(usize, usize)> = None;
        let mut remove: Option<String> = None;
        let mut confirm = false;
        let mut cancel = false;
        let last = chips.len().saturating_sub(1);
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // The bar's head speaks the session's
                    // mode (user ruling 2026-12-11): the
                    // seam insert and the entry card's
                    // 模块更换 replacement share this face
                    // and its 确定 / 取消 seats; only the
                    // title, the gesture hint and the
                    // confirm's name differ.
                    let replacing = session.replace.is_some();
                    ui.label(
                        egui::RichText::new(tr(if replacing {
                            "模块更换"
                        } else {
                            "选择页面插入"
                        }))
                        .strong(),
                    );
                    ui.label(
                        egui::RichText::new(tr(if replacing {
                            "Ctrl/Shift+单击多选替换模块，单击单选；双击进详情选具体版本；已在索引中的模块置灰不可选。确定后原条目删除、所选模块在其位置插入。"
                        } else {
                            "单击模块卡选中，再点一次取消；双击进详情选具体版本；已在索引中的模块置灰不可选。"
                        }))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn_primary(
                            ui,
                            tr(if replacing { "确定" } else { "确认插入" }),
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                        if btn_weak(ui, tr("取消")).clicked() {
                            cancel = true;
                        }
                    });
                });
                ui.add_space(6.0);
                if chips.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("尚未选择模块"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for (pos, (name, strategy)) in chips.iter().enumerate() {
                            ui.group(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}. {} \u{b7} {}",
                                            pos + 1,
                                            name,
                                            strategy
                                        ))
                                        .size(12.0),
                                    );
                                    if ui
                                        .add_enabled(
                                            pos > 0,
                                            egui::Button::new(
                                                egui::RichText::new("\u{2039}").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("前移"))
                                        .clicked()
                                    {
                                        swap = Some((pos, pos - 1));
                                    }
                                    if ui
                                        .add_enabled(
                                            pos < last,
                                            egui::Button::new(
                                                egui::RichText::new("\u{203a}").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("后移"))
                                        .clicked()
                                    {
                                        swap = Some((pos, pos + 1));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("\u{d7}").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("移除"))
                                        .clicked()
                                    {
                                        remove =
                                            Some(session.picks[pos].module_id.clone());
                                    }
                                });
                            });
                        }
                    });
                }
            });
        if let Some(session) = &mut self.insert_pick {
            if let Some(module_id) = remove {
                session.picks.retain(|p| p.module_id != module_id);
            }
            if let Some((a, b)) = swap {
                if a < session.picks.len() && b < session.picks.len() {
                    session.picks.swap(a, b);
                }
            }
        }
        if confirm {
            self.insert_pick_confirm();
        } else if cancel {
            self.insert_pick_cancel();
        }
    }

    fn build_index_bar(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        let Some(session) = self.build_index.clone() else {
            return;
        };
        // Display data, resolved from the standing reads:
        // module names off this wall's own list read (its
        // rows are in hand), a fixed pick's number off the
        // module detail read.
        let mut chips: Vec<(String, String)> = Vec::new();
        for pick in &session.picks {
            let name = modules
                .iter()
                .find(|m| s(m, "id") == pick.module_id)
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| pick.module_id.clone());
            let strategy = match &pick.version_id {
                None => tr("保持最新").to_string(),
                Some(version_id) => {
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                        .ok();
                    let number = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default()
                        .iter()
                        .find(|v| s(v, "id") == *version_id)
                        .map(|v| s(v, "number"))
                        .filter(|n| !n.is_empty());
                    match number {
                        Some(n) => craft_i18n::fmt(tr("固定 v{n}"), &[("n", &n)]).to_string(),
                        None => tr("固定版").to_string(),
                    }
                }
            };
            chips.push((name, strategy));
        }
        let priority = self.lang_priority_codes();
        let folder_options: Vec<(String, String)> =
            std::iter::once((String::new(), tr("未分类（根目录）").to_string()))
                .chain(self.folders.iter().filter_map(|f| {
                    if s(f, "scope") != "index" {
                        return None;
                    }
                    let fid = s(f, "id");
                    if fid.is_empty() {
                        None
                    } else {
                        Some((
                            fid,
                            crate::index_controls::folder_chain_label(&self.folders, f, &priority),
                        ))
                    }
                }))
                .collect();
        let current_folder_label = folder_options
            .iter()
            .find(|(fid, _)| *fid == session.folder)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| tr("未分类（根目录）").to_string());

        // The bar renders from the session snapshot and
        // collects its edits; they land on the session
        // after the draw, the finish last of all, so the
        // finish reads the name / folder / picks exactly
        // as the bar last showed them.
        let mut name_edit = session.name.clone();
        let mut folder_edit = session.folder.clone();
        let mut swap: Option<(usize, usize)> = None;
        let mut remove: Option<usize> = None;
        let mut finish = false;
        let mut cancel = false;
        let mut open_sort = false;
        let last = chips.len().saturating_sub(1);
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // The 重选页面 head (user rulings
                    // 2026-12-04 23:28 / 2026-12-11): the
                    // same bar, naming the index being
                    // re-picked instead of the new-index
                    // name/folder seats below.
                    if let Some(seed) = &session.reselect {
                        ui.label(egui::RichText::new(tr("重选页面")).strong());
                        ui.label(
                            egui::RichText::new(seed.index_name.clone())
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    } else {
                    ui.label(egui::RichText::new(tr("新建索引")).strong());
                    if let Some(template) = &session.template {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("模板：{name}"),
                                &[("name", template.name.as_str())],
                            ))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut name_edit)
                            .hint_text(tr("输入索引名称"))
                            .desired_width(220.0),
                    );
                    ui.label(tr("建在："));
                    egui::ComboBox::from_id_salt("build-index-folder")
                        .selected_text(current_folder_label)
                        .show_ui(ui, |ui| {
                            for (fid, label) in &folder_options {
                                ui.selectable_value(&mut folder_edit, fid.clone(), label.clone());
                            }
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // The 重选页面 head is one row of
                        // three seats (user ruling
                        // 2026-12-11): 页面排序, then 确认,
                        // then 取消, reading left to right —
                        // added in reverse under this
                        // right-to-left layout. The plain
                        // build keeps its 完成 / 取消 pair.
                        if btn_weak(ui, tr("取消")).clicked() {
                            cancel = true;
                        }
                        if session.reselect.is_some() {
                            if btn_primary(ui, tr("确认")).clicked() {
                                finish = true;
                            }
                            if btn_default(ui, tr("页面排序")).clicked() {
                                open_sort = true;
                            }
                        } else if btn_primary(ui, tr("完成")).clicked() {
                            finish = true;
                        }
                    });
                });
                if session.reselect.is_some() {
                    // No chips row on the reselect head
                    // (user ruling 2026-12-11): the long
                    // numbered pick string is retired —
                    // order lives on the 页面排序 thumbnail
                    // face, and each card's foot line names
                    // its own place and strategy.
                } else if chips.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            tr("单击模块卡加入索引，再点一次取消；双击卡片进详情，为它钉一个固定版本。"),
                        )
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (pos, (name, strategy)) in chips.iter().enumerate() {
                            ui.group(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}. {} · {}",
                                            pos + 1,
                                            name,
                                            strategy
                                        ))
                                        .size(12.0),
                                    );
                                    if ui
                                        .add_enabled(
                                            pos > 0,
                                            egui::Button::new(
                                                egui::RichText::new("‹").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("前移"))
                                        .clicked()
                                    {
                                        swap = Some((pos, pos - 1));
                                    }
                                    if ui
                                        .add_enabled(
                                            pos < last,
                                            egui::Button::new(
                                                egui::RichText::new("›").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("后移"))
                                        .clicked()
                                    {
                                        swap = Some((pos, pos + 1));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("×").size(11.0),
                                            ),
                                        )
                                        .on_hover_text(tr("移除"))
                                        .clicked()
                                    {
                                        remove = Some(pos);
                                    }
                                });
                            });
                        }
                    });
                }
            });
        if let Some(session) = &mut self.build_index {
            if open_sort {
                session.sort_draft = Some(session.picks.clone());
                session.sort_drag = None;
            }
            if name_edit != session.name {
                session.name = name_edit;
            }
            if folder_edit != session.folder {
                session.folder = folder_edit;
            }
            if let Some(pos) = remove {
                if pos < session.picks.len() {
                    session.picks.remove(pos);
                }
            }
            if let Some((a, b)) = swap {
                if a < session.picks.len() && b < session.picks.len() {
                    session.picks.swap(a, b);
                }
            }
        }
        if finish {
            self.build_index_finish();
        } else if cancel {
            self.build_index_cancel();
        }
    }


    /// The 重选页面 sort face (user ruling 2026-12-11):
    /// 页面排序 on the reselect head opens this face over
    /// the #30 session — the sequence thumbnails view's
    /// tile wall form (280 tiles through the standard
    /// page thumbnail, showroom_columns' grid) carrying
    /// one tile per pick in draft order, dragged with the
    /// thumbnails wall's own seam discipline
    /// (deck_drag_target). The top row is the #30 session
    /// head's form: 页面排序 named at the left, 确认 then
    /// 取消 at the right. 确认 writes the draft back as
    /// the session's pick order and returns to the #30
    /// picking wall; 取消 (or Esc) discards the draft —
    /// the picks stand exactly as they were. Nothing here
    /// writes outside the session.
    fn reselect_sort_body(&mut self, ui: &mut egui::Ui, modules: &[Value]) {
        let Some(session) = self.build_index.clone() else {
            return;
        };
        let Some(draft) = session.sort_draft.clone() else {
            return;
        };
        // Tile data in draft order: name and cover version
        // off the wall's own list read (a fixed pick covers
        // with its pinned version), strategy wording the
        // retired chips row's own.
        let mut tiles: Vec<(String, String, String)> = Vec::new();
        for pick in &draft {
            let module = modules.iter().find(|m| s(m, "id") == pick.module_id);
            let name = module
                .map(|m| s(m, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| pick.module_id.clone());
            let cover = match &pick.version_id {
                Some(version_id) => version_id.clone(),
                None => module
                    .and_then(|m| {
                        m.get("latest_resolution")
                            .filter(|v| v.is_object())
                            .map(|res| s(res, "version_id"))
                            .filter(|v| !v.is_empty())
                            .or_else(|| {
                                m.get("draft_cover")
                                    .filter(|v| v.is_object())
                                    .map(|dc| s(dc, "version_id"))
                            })
                    })
                    .unwrap_or_default(),
            };
            let strategy = match &pick.version_id {
                None => tr("保持最新").to_string(),
                Some(version_id) => {
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                        .ok();
                    let number = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default()
                        .iter()
                        .find(|v| s(v, "id") == *version_id)
                        .map(|v| s(v, "number"))
                        .filter(|n| !n.is_empty());
                    match number {
                        Some(n) => craft_i18n::fmt(tr("固定 v{n}"), &[("n", &n)]).to_string(),
                        None => tr("固定版").to_string(),
                    }
                }
            };
            tiles.push((name, cover, strategy));
        }
        let mut confirm = false;
        let mut cancel = false;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr("页面排序")).strong());
                    if let Some(seed) = &session.reselect {
                        ui.label(
                            egui::RichText::new(seed.index_name.clone())
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ui.label(
                        egui::RichText::new(tr("拖动缩略图调整顺序"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn_weak(ui, tr("取消")).clicked() {
                            cancel = true;
                        }
                        if btn_primary(ui, tr("确认")).clicked() {
                            confirm = true;
                        }
                    });
                });
            });
        let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("reselect-sort-thumbs")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if tiles.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("尚未选择模块"))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            return;
                        }
                        let total = tiles.len();
                        let (cols, cell_w) = showroom_columns(ui, 280.0);
                        for row_start in (0..total).step_by(cols) {
                            let row_end = (row_start + cols).min(total);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                for idx in row_start..row_end {
                                    let (name, cover, strategy) = &tiles[idx];
                                    ui.vertical(|ui| {
                                        ui.set_width(cell_w);
                                        let page = ShowroomPage {
                                            version_id: cover.clone(),
                                            slot: 0,
                                            note: String::new(),
                                        };
                                        let response = self.showroom_page_thumbnail(
                                            ui,
                                            &page,
                                            cell_w,
                                            session.sort_drag == Some(idx),
                                            false,
                                        );
                                        rects.push((idx, response.rect));
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{}. {} \u{b7} {}",
                                                idx + 1,
                                                name,
                                                strategy
                                            ))
                                            .size(11.0)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                    });
                                }
                            });
                            if row_end < total {
                                ui.add_space(12.0);
                            }
                        }
                    });
            });
        // The drag, on the thumbnails wall's discipline: a
        // press on a tile holds it, the seam paints where
        // it would land, the release moves it in the draft
        // and nowhere else.
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if let Some(pos) = pointer {
            if primary_down
                && session.sort_drag.is_none()
                && ui.input(|i| i.pointer.primary_pressed())
            {
                if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                    if let Some((idx, _)) = rects.iter().find(|(_, r)| r.contains(origin)) {
                        if let Some(sess) = &mut self.build_index {
                            sess.sort_drag = Some(*idx);
                        }
                    }
                }
            }
            if let Some(from) = session.sort_drag {
                let target = deck_drag_target(&rects, pos);
                let painter = ui.painter();
                if let Some((_, r)) = rects.get(target) {
                    let x = r.left() - 6.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                } else if let Some((_, r)) = rects.last() {
                    let x = r.right() + 6.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                }
                if let Some((_, cover, _)) = tiles.get(from) {
                    let ghost_w = rects
                        .get(from)
                        .map(|(_, r)| r.width())
                        .unwrap_or(280.0);
                    let ghost = egui::Rect::from_min_size(
                        pos - egui::vec2(ghost_w / 2.0, 10.0),
                        egui::vec2(ghost_w, ghost_w * 9.0 / 16.0),
                    );
                    if let Some(tex) = self.thumb(cover, 0) {
                        painter.image(
                            tex.id(),
                            ghost,
                            egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(1.0, 1.0),
                            ),
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                        );
                    } else {
                        painter.rect_filled(ghost, 0.0, palette_color(HOVER_BG));
                    }
                    painter.rect_stroke(
                        ghost,
                        0.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Middle,
                    );
                }
                if ui.input(|i| i.pointer.primary_released()) {
                    if let Some(sess) = &mut self.build_index {
                        sess.sort_drag = None;
                        if let Some(draft) = &mut sess.sort_draft {
                            if from < draft.len() {
                                let pick = draft.remove(from);
                                let mut at = target;
                                if at > from {
                                    at -= 1;
                                }
                                let at = at.min(draft.len());
                                draft.insert(at, pick);
                            }
                        }
                    }
                }
            }
        } else if !primary_down {
            if let Some(sess) = &mut self.build_index {
                sess.sort_drag = None;
            }
        }
        if confirm {
            if let Some(sess) = &mut self.build_index {
                if let Some(draft) = sess.sort_draft.take() {
                    sess.picks = draft;
                }
                sess.sort_drag = None;
            }
        } else if cancel {
            if let Some(sess) = &mut self.build_index {
                sess.sort_draft = None;
                sess.sort_drag = None;
            }
        }
    }

    /// Render the #30 module wall's scrollable folder sections
    /// inside a uniform 20px frame, matching the #20 wall's
    /// vertical-flow discipline.
    fn module_wall_body(&mut self, ui: &mut egui::Ui, ctx: &mut ModuleWallRenderCtx<'_>) {
        let mut content_rects: Vec<egui::Rect> = Vec::new();
        // The build-an-index session branch (line XN-2,
        // user ruling 2026-12-07 03:32): while a session
        // stands, this wall is its picking face. The
        // exception's boundaries (XN plan §3.7): it lives
        // only while the session stands and only on this
        // wall; it changes only what a plain click means —
        // toggling the module's pick, never the standing
        // selection — while a double click still drills
        // into #31, now with the session's drill armed;
        // and the moment the session ends, every gesture
        // below is the standing one again, byte for byte.
        let in_session = self.build_index.is_some() || self.insert_pick.is_some();
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("canonical-module-wall")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if matches!(ctx.wall_scroll, Some(None)) {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                        }
                        // No empty-wall sentence: with no
                        // modules the wall shows only its
                        // sections and their placeholder cards
                        // (the create / import entries live on
                        // those cards) — the unfiltered empty
                        // sentence goes the way of the filtered
                        // one (user rulings 2026-12-06 19:12
                        // and 2026-12-07 08:53).
                        // The drag resolve's wall clip (line
                        // WK): the section blocks span it.
                        let wall_clip = ui.clip_rect();
                        for (at, sec) in ctx.sections.iter().enumerate() {
                            if at > 0 {
                                ui.add_space(8.0);
                            }
                            // The shared group header (user ruling
                            // 2026-12-05: every wall's group headers take
                            // the #30 form — the folder's ancestor-chain
                            // label, its note beside it, the full-width
                            // rule; no count rides along).
                            let sec_hdr = group_header(
                                ui,
                                &sec.label,
                                sec.note.as_deref(),
                                sec.depth,
                                |_| {},
                            );
                            content_rects.push(sec_hdr);
                            // The section's drag geometry
                            // (line WK): its block spans from
                            // the header to the section's foot;
                            // its folder in the drag machine's
                            // shape (None = the folder-less
                            // root group).
                            let sec_top = sec_hdr.top();
                            let sec_folder: Option<String> = if sec.key == "__root__" {
                                None
                            } else {
                                Some(sec.key.clone())
                            };
                            if let Some(Some(want)) = &ctx.wall_scroll {
                                let hit = if want.is_empty() {
                                    sec.key == "__root__"
                                } else {
                                    sec.key == *want
                                };
                                if hit {
                                    ui.scroll_to_rect(sec_hdr, Some(egui::Align::TOP));
                                }
                            }
                            // (A dragged module card dropped on
                            // the section header re-files into
                            // this section's folder — the drag
                            // resolve at the end of this body
                            // reads it as the block's append
                            // seat, line WK.)
                            // An empty real folder's placeholder (the
                            // #30 form, as the #20 list paints it): a
                            // bordered frame under the group header with
                            // the two create entries for THIS folder.
                            // Shown on the standing grouped list and
                            // under a filter anchor alike (absorbed
                            // from PR #14, user ruling 2026-12-06
                            // 18:32); the root bucket shows it as
                            // well — the other pseudo sections never
                            // do (note None marks them).
                            if (sec.note.is_some() || sec.key == "__root__") && sec.rows.is_empty()
                            {
                                // The shared empty-placeholder card
                                // (widgets::empty_placeholder_card, line
                                // WR): the standard-card geometry and
                                // the measured create-entry pair are
                                // the helper's; this face keeps only
                                // its rect bookkeeping and its acts.
                                let (rect, want_new, want_import) = empty_placeholder_card(
                                    ui,
                                    tr("新建模块"),
                                    tr("导入 PPT"),
                                );
                                content_rects.push(rect);
                                ctx.empty_rects.push((sec_folder.clone(), rect));
                                // (In a build session the
                                // placeholder's create entries
                                // stand down with the rest of
                                // the wall's write gestures —
                                // line XN-2; the placeholder
                                // card itself still paints.)
                                if want_new && !in_session {
                                    ctx.acts.push(ModuleWallAct::EmptyNew(sec.key.clone()));
                                }
                                if want_import && !in_session {
                                    ctx.acts.push(ModuleWallAct::EmptyImport(sec.key.clone()));
                                }
                            }
                            if !sec.rows.is_empty() {
                                // The standard-card grid (showroom_columns'
                                // streaming count at the 280 minimum, std_card
                                // bodies — the #20 wall's posture, line UC).
                                let prev_spacing = ui.spacing().item_spacing;
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                                let (columns, card_w) = showroom_columns(ui, 280.0);
                                for row in sec.rows.chunks(columns) {
                                    ui.horizontal_top(|ui| {
                                        for module in row {
                                            let id = s(module, "id");
                                            ctx.display_order.push(id.clone());
                                            // In a build session the
                                            // card's selected face is
                                            // its pick state (line
                                            // XN-2): a picked card
                                            // wears the standard
                                            // selected stroke, an
                                            // unpicked one does not,
                                            // and the standing
                                            // selection is neither
                                            // read nor written here.
                                            let session_pick_pos = self
                                                .build_index
                                                .as_ref()
                                                .and_then(|sess| {
                                                    sess.picks
                                                        .iter()
                                                        .position(|p| p.module_id == id)
                                                })
                                                .or_else(|| {
                                                    self.insert_pick
                                                        .as_ref()
                                                        .and_then(|sess| {
                                                            sess.picks.iter().position(|p| {
                                                                p.module_id == id
                                                            })
                                                        })
                                                });
                                            // The insert session's
                                            // greyed set (user
                                            // ruling 2026-12-11):
                                            // a module already in
                                            // the index stands
                                            // dimmed with its
                                            // reason and takes no
                                            // click — this is an
                                            // insert of new
                                            // entries, never the
                                            // 重选页面 active echo.
                                            let insert_greyed = self
                                                .insert_pick
                                                .as_ref()
                                                .is_some_and(|sess| sess.is_taken(&id));
                                            // In the 模块更换
                                            // replacement the
                                            // replaced entry's own
                                            // module greys with its
                                            // own reason.
                                            let replace_current = self
                                                .insert_pick
                                                .as_ref()
                                                .and_then(|sess| sess.replace.as_ref())
                                                .is_some_and(|seed| seed.module_id == id);
                                            let selected = match session_pick_pos {
                                                Some(_) => true,
                                                None if in_session => false,
                                                None => {
                                                    self.content.module_selected_id.as_deref()
                                                        == Some(id.as_str())
                                                        || self
                                                            .content
                                                            .module_multi
                                                            .iter()
                                                            .any(|m| m == &id)
                                                }
                                            };
                                            let name = s(module, "name");
                                            let description = s(module, "description");
                                            // Card face (line A2 semantics):
                                            // the module's follow-latest
                                            // presentation, resolved per
                                            // language by the list read. A
                                            // fallback presentation wears the
                                            // shared fallback mark (ruling
                                            // 2026-12-06 00:19: one mark for
                                            // both fallback kinds).
                                            let res = module
                                                .get("latest_resolution")
                                                .cloned()
                                                .unwrap_or(Value::Null);
                                            // The card's tag data rides
                                            // beside the summary (user
                                            // ruling 2026-12-06 23:08):
                                            // 语言 / 页数 / 草稿 left the
                                            // summary text line for the
                                            // standard card's merged tag
                                            // row; the summary keeps only
                                            // the version descriptor that
                                            // is none of the four tags.
                                            let (cover, summary, fell_back, tag_draft, tag_language, tag_pages) = if res.is_object() {
                                                let number = res
                                                    .get("number")
                                                    .and_then(Value::as_str)
                                                    .unwrap_or("—");
                                                let language = s(&res, "language");
                                                let pages = res
                                                    .get("page_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                let fell = res
                                                    .get("fell_back")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                (
                                                    s(&res, "version_id"),
                                                    // The summary names
                                                    // the presented
                                                    // version's standing:
                                                    // 在用 while the
                                                    // landing is the
                                                    // module's pinned
                                                    // in-use version
                                                    // (line YC), 最新正式版
                                                    // for the derived
                                                    // greatest number.
                                                    if res
                                                        .get("pinned")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        format!("{} v{number}", tr("在用"))
                                                    } else {
                                                        format!("{} v{number}", tr("最新正式版"))
                                                    },
                                                    fell,
                                                    false,
                                                    language,
                                                    Some(pages as i64),
                                                )
                                            } else if let Some(dc) = module
                                                .get("draft_cover")
                                                .filter(|v| v.is_object())
                                            {
                                                let language = s(dc, "language");
                                                let pages = dc
                                                    .get("page_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                let fell = dc
                                                    .get("fell_back")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                (
                                                    s(dc, "version_id"),
                                                    String::new(),
                                                    fell,
                                                    true,
                                                    language,
                                                    Some(pages as i64),
                                                )
                                            } else {
                                                let drafts = module
                                                    .get("draft_count")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                (
                                                    String::new(),
                                                    "暂无正式版".to_string(),
                                                    false,
                                                    drafts > 0,
                                                    String::new(),
                                                    None,
                                                )
                                            };
                                            let mut tags = CardTags {
                                                draft: tag_draft,
                                                language: tag_language,
                                                pages: tag_pages,
                                                missing: fell_back && !cover.is_empty(),
                                                ..Default::default()
                                            };
                                            // The #30 caliber (user ruling
                                            // 2026-12-06 23:08): the module
                                            // wall shows no 页数 and no
                                            // 草稿 tag; 语言 and 缺译
                                            // ride as usual.
                                            tags.show_draft = false;
                                            tags.show_pages = false;
                                            // The session pick badge
                                            // (line XN-2): a picked
                                            // card names its place in
                                            // the bar's order and its
                                            // strategy, so the wall
                                            // and the bar cannot tell
                                            // different stories. A
                                            // fixed pick's number
                                            // resolves off the module
                                            // detail read — the pick
                                            // panel's own source.
                                            let pick_badge = session_pick_pos.map(|pos| {
                                                let strategy = match self
                                                    .build_index
                                                    .as_ref()
                                                    .and_then(|sess| sess.pick_for(&id))
                                                    .or_else(|| {
                                                        self.insert_pick
                                                            .as_ref()
                                                            .and_then(|sess| {
                                                                sess.pick_for(&id)
                                                            })
                                                    })
                                                    .and_then(|pick| pick.version_id.clone())
                                                {
                                                    None => tr("保持最新").to_string(),
                                                    Some(version_id) => {
                                                        let detail = self
                                                            .call_work(
                                                                "GET",
                                                                &format!("/v1/modules/{id}"),
                                                                None,
                                                            )
                                                            .ok();
                                                        let number = detail
                                                            .as_ref()
                                                            .and_then(|d| {
                                                                d.get("versions")
                                                                    .and_then(Value::as_array)
                                                                    .cloned()
                                                            })
                                                            .unwrap_or_default()
                                                            .iter()
                                                            .find(|v| {
                                                                s(v, "id") == version_id
                                                            })
                                                            .map(|v| s(v, "number"))
                                                            .filter(|n| !n.is_empty());
                                                        match number {
                                                            Some(n) => craft_i18n::fmt(
                                                                tr("固定 v{n}"),
                                                                &[("n", &n)],
                                                            )
                                                            .to_string(),
                                                            None => tr("固定版").to_string(),
                                                        }
                                                    }
                                                };
                                                craft_i18n::fmt(
                                                    tr("已选 · 第 {n} 位 · {strategy}"),
                                                    &[
                                                        ("n", &(pos + 1).to_string()),
                                                        ("strategy", &strategy),
                                                    ],
                                                )
                                                .to_string()
                                            });
                                            let formal_count = module
                                                .get("formal_count")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0);
                                            let draft_count = module
                                                .get("draft_count")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0);
                                            let created = fmt_time(i(module, "created_ms"));
                                            let resp = self.std_card(
                                                ui,
                                                StdCard {
                                                    width: card_w,
                                                    min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                                    title: &name,
                                                    cover: &cover,
                                                    cover_page: 0,
                                                    cover_lang: None,
                                                    selected,
                                                    scope: None,
                                                    variant: CardVariant::Normal,
                                                },
                                                |app, ui| {
                                                    if insert_greyed {
                                                        ui.label(
                                                            egui::RichText::new(tr(
                                                                if replace_current {
                                                                    "当前条目"
                                                                } else {
                                                                    "已在索引中"
                                                                },
                                                            ))
                                                            .size(11.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    }
                                                    if !summary.is_empty() {
                                                        ui.label(
                                                            egui::RichText::new(summary)
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    }
                                                    card_tag_row(ui, &tags, |ui| {
                                                        // The resolved version's
                                                        // review mark propagates
                                                        // up to the card (ruling
                                                        // 2026-12-04 22:38). The
                                                        // 缺译 mark rides the
                                                        // merged tags now (the
                                                        // tags' `missing` field).
                                                        app.paint_review_chip_for(ui, &cover);
                                                    });
                                                    std_list_card_meta(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{formal_count} 个正式版 · {draft_count} 份草稿 · {created}"
                                                            ))
                                                            .size(11.0)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        );
                                                    });
                                                    // The pick badge line
                                                    // stands at the card's
                                                    // foot, below the meta
                                                    // line (user ruling
                                                    // 2026-12-11, named on
                                                    // the 重选页面 session;
                                                    // the one shared line
                                                    // serves every picking
                                                    // session alike). In a
                                                    // session the line
                                                    // always holds its
                                                    // height: an unpicked
                                                    // card renders the
                                                    // same label empty, so
                                                    // toggling a pick never
                                                    // collapses or grows
                                                    // the card. Outside a
                                                    // session no line
                                                    // renders at all.
                                                    if in_session {
                                                        ui.label(
                                                            egui::RichText::new(
                                                                pick_badge
                                                                    .as_deref()
                                                                    .unwrap_or("\u{00a0}"),
                                                            )
                                                            .size(11.5)
                                                            .color(palette_color(ACCENT)),
                                                        );
                                                    }
                                                },
                                            );
                                            if insert_greyed {
                                                ui.painter().rect_filled(
                                                    resp.response.rect,
                                                    egui::CornerRadius::same(6),
                                                    egui::Color32::from_rgba_unmultiplied(
                                                        128, 128, 128, 90,
                                                    ),
                                                );
                                            }
                                            content_rects.push(resp.response.rect);
                                            // The drag resolve's card
                                            // geometry (line WK): the
                                            // card's rect with its
                                            // home folder, in display
                                            // order.
                                            ctx.card_rects.push((
                                                id.clone(),
                                                {
                                                    let f = s(module, "folder_id");
                                                    if f.is_empty() {
                                                        None
                                                    } else {
                                                        Some(f)
                                                    }
                                                },
                                                resp.response.rect,
                                            ));
                                            // The whole card senses click and
                                            // drag through the standard
                                            // card's gesture signals (user
                                            // ruling 2026-12-06 21:42, read
                                            // in the component — cards.rs
                                            // std_card_signals): a click
                                            // selects (the shared selection
                                            // model — plain moves the anchor
                                            // and clears the multi set,
                                            // Ctrl/⌘ toggles, Shift takes the
                                            // display-order range), a double
                                            // click drills into #31, and a
                                            // drag carries the module card
                                            // payload.
                                            let card_signals = std_card_signals(
                                                ui,
                                                resp.response.rect,
                                                ui.scope_id()
                                                    .with(("canonical-module-card", id.as_str())),
                                                if in_session {
                                                    // A picking card is
                                                    // click-only (line
                                                    // XN-2): the session
                                                    // suspends the card
                                                    // drag, so no drag
                                                    // can start here.
                                                    egui::Sense::click()
                                                } else {
                                                    egui::Sense::click_and_drag()
                                                },
                                            );
                                            let card_resp = &card_signals.response;
                                            if !in_session && card_resp.drag_started() {
                                                // The drag's press
                                                // record (line WK,
                                                // the CardPress
                                                // discipline): the
                                                // dragged set in
                                                // display order —
                                                // the effective
                                                // selection when
                                                // the pressed card
                                                // belongs to it, the
                                                // pressed card alone
                                                // otherwise — with
                                                // the card's title,
                                                // grip and size for
                                                // the shared ghost.
                                                let ids: Vec<String> = if selected {
                                                    let mut wanted: Vec<String> =
                                                        Vec::new();
                                                    if let Some(anchor) =
                                                        &self.content.module_selected_id
                                                    {
                                                        wanted.push(anchor.clone());
                                                    }
                                                    for m in &self.content.module_multi {
                                                        if !wanted.contains(m) {
                                                            wanted.push(m.clone());
                                                        }
                                                    }
                                                    let mut ordered: Vec<String> =
                                                        Vec::new();
                                                    for sec in ctx.sections.iter() {
                                                        for row in sec.rows.iter() {
                                                            let rid = s(row, "id");
                                                            if wanted.contains(&rid) {
                                                                ordered.push(rid);
                                                            }
                                                        }
                                                    }
                                                    if ordered.is_empty() {
                                                        vec![id.clone()]
                                                    } else {
                                                        ordered
                                                    }
                                                } else {
                                                    vec![id.clone()]
                                                };
                                                let grab_pos = card_resp
                                                    .interact_pointer_pos()
                                                    .unwrap_or(resp.response.rect.center());
                                                *ctx.drag_source = Some(ModuleCardDrag {
                                                    ids,
                                                    title: name.clone(),
                                                    grab: grab_pos
                                                        - resp.response.rect.min,
                                                    size: resp.response.rect.size(),
                                                });
                                            }
                                            if self.insert_pick.is_some() {
                                                // The insert
                                                // session's gestures
                                                // (user ruling
                                                // 2026-12-11): a
                                                // greyed module
                                                // (already in the
                                                // index) takes no
                                                // click at all; a
                                                // plain click
                                                // toggles the
                                                // module's pick; a
                                                // double click
                                                // drills into #31
                                                // to choose its
                                                // concrete version
                                                // (the drill bar
                                                // there lands it).
                                                if insert_greyed {
                                                    // Inert.
                                                } else if card_signals.open {
                                                    ctx.acts.push(
                                                        ModuleWallAct::InsertDrill(
                                                            id.clone(),
                                                        ),
                                                    );
                                                } else if card_signals.select {
                                                    let (ctrl, shift) = ui.input(|i| {
                                                        (
                                                            i.modifiers.ctrl
                                                                || i.modifiers.command,
                                                            i.modifiers.shift,
                                                        )
                                                    });
                                                    ctx.acts.push(
                                                        ModuleWallAct::InsertToggle {
                                                            id: id.clone(),
                                                            ctrl,
                                                            shift,
                                                        },
                                                    );
                                                }
                                            } else if in_session {
                                                // The session's two
                                                // gestures (line XN-2,
                                                // XN plan §3.3): a
                                                // plain click toggles
                                                // the module's pick —
                                                // Ctrl/Shift are not
                                                // read, the toggle is
                                                // the whole meaning of
                                                // a session click —
                                                // and a double click
                                                // drills into #31 to
                                                // pin the version
                                                // (the drill line
                                                // XN-3's confirm bar
                                                // reads). OPEN is
                                                // consumed first, the
                                                // standing chain's
                                                // own order, so a
                                                // drill never lands
                                                // as a toggle.
                                                if card_signals.open {
                                                    ctx.acts.push(ModuleWallAct::BuildDrill(
                                                        id.clone(),
                                                    ));
                                                } else if card_signals.select {
                                                    ctx.acts.push(ModuleWallAct::BuildToggle(
                                                        id.clone(),
                                                    ));
                                                }
                                            } else if card_signals.open {
                                                ctx.acts.push(ModuleWallAct::Open(id.clone()));
                                            } else if card_signals.select {
                                                let (ctrl, shift) = ui.input(|i| {
                                                    (
                                                        i.modifiers.ctrl || i.modifiers.command,
                                                        i.modifiers.shift,
                                                    )
                                                });
                                                ctx.acts.push(ModuleWallAct::Select {
                                                    id: id.clone(),
                                                    ctrl,
                                                    shift,
                                                });
                                            }
                                            // (A dragged card released
                                            // over this one arms the
                                            // merge confirmation — the
                                            // drag resolve at the end
                                            // of this body reads the
                                            // card's centre as the
                                            // merge target, line WK;
                                            // the drop itself never
                                            // merges.)
                                            // The 修订语言 gate rides
                                            // the list payload (user
                                            // ruling 2026-12-06
                                            // 23:35): Some only for a
                                            // one-version module whose
                                            // version wears exactly
                                            // one language page group,
                                            // naming the version and
                                            // the group's language.
                                            let revise_gate = module
                                                .get("language_revision")
                                                .filter(|v| v.is_object())
                                                .map(|v| (s(v, "version_id"), s(v, "language")));
                                            // The menu as data (line
                                            // WS): pick ids — 0/1
                                            // the flat entries, 100
                                            // + row the folder
                                            // submenu (row 0 =
                                            // 未分类), 200 + row
                                            // the revise-language
                                            // submenu, 300.. the
                                            // merge block.
                                            let mut wall_nodes: Vec<CardMenuNode> =
                                                Vec::new();
                                            wall_nodes.push(CardMenuNode::item(0, "打开详情"));
                                            wall_nodes.push(CardMenuNode::item(1, "重命名…"));
                                            let mut folder_nodes: Vec<CardMenuNode> =
                                                vec![CardMenuNode::item(100, "未分类")];
                                            for (row, (_fid, label)) in
                                                ctx.folder_menu.iter().enumerate()
                                            {
                                                folder_nodes.push(CardMenuNode::item(
                                                    101 + row,
                                                    label,
                                                ));
                                            }
                                            wall_nodes.push(CardMenuNode::submenu(
                                                "移动到文件夹",
                                                folder_nodes,
                                            ));
                                                // 修订语言 (user ruling
                                                // 2026-12-06 23:35):
                                                // the whole page set's
                                                // language, offered only
                                                // where the gate stands
                                                // open — a module with
                                                // several versions, or
                                                // a version with several
                                                // page sets, shows the
                                                // item greyed, never
                                                // armed. The current
                                                // language stands
                                                // disabled in the list:
                                                // picking it would be a
                                                // no-op anyway. The
                                                // current language
                                                // always stands in the
                                                // list, even when the
                                                // configured list does
                                                // not carry it.
                                                let mut lang_labels: Vec<String> =
                                                    Vec::new();
                                                match &revise_gate {
                                                    Some((_version_id, current)) => {
                                                        // The items wear language
                                                        // NAMES through the one
                                                        // helper, never codes
                                                        // (user ruling 2026-12-07
                                                        // 13:24, on the 01:16
                                                        // names-not-codes rule):
                                                        // the pair's stored name
                                                        // is not the painted
                                                        // text — the helper is.
                                                        lang_labels = ctx
                                                            .lang_options
                                                            .iter()
                                                            .map(|(code, _name)| {
                                                                let name =
                                                                    lang_display_name(code);
                                                                if code == current {
                                                                    format!("{name} · 当前")
                                                                } else {
                                                                    name
                                                                }
                                                            })
                                                            .collect();
                                                        if !ctx
                                                            .lang_options
                                                            .iter()
                                                            .any(|(code, _)| code == current)
                                                        {
                                                            lang_labels.push(format!(
                                                                "{} · 当前",
                                                                lang_display_name(current)
                                                            ));
                                                        }
                                                        let mut lang_nodes: Vec<CardMenuNode> =
                                                            Vec::new();
                                                        for (row, label) in
                                                            lang_labels.iter().enumerate()
                                                        {
                                                            let enabled = row
                                                                < ctx.lang_options.len()
                                                                && ctx.lang_options[row].0
                                                                    != *current;
                                                            lang_nodes.push(
                                                                CardMenuNode::item_enabled(
                                                                    200 + row,
                                                                    label,
                                                                    enabled,
                                                                ),
                                                            );
                                                        }
                                                        wall_nodes.push(CardMenuNode::submenu(
                                                            "修订语言",
                                                            lang_nodes,
                                                        ));
                                                    }
                                                    None => {
                                                        wall_nodes.push(CardMenuNode::item_enabled(
                                                            200,
                                                            "修订语言",
                                                            false,
                                                        ));
                                                    }
                                                }
                                                wall_nodes.push(CardMenuNode::Separator);
                                                if ctx.merge_source_now == Some(id.as_str()) {
                                                    wall_nodes.push(CardMenuNode::Label("待合并来源"));
                                                    wall_nodes.push(CardMenuNode::item(300, "取消合并"));
                                                } else if ctx.merge_source_now.is_some() {
                                                    wall_nodes.push(CardMenuNode::item(301, "合并到此模块"));
                                                } else if ctx.modules_len > 1 {
                                                    wall_nodes.push(CardMenuNode::item(302, "设为合并来源"));
                                                }
                                                match if in_session {
                                                    // The session suspends
                                                    // the card menu's
                                                    // writes (XN plan
                                                    // §3.3): the nodes
                                                    // above are data
                                                    // only, and in a
                                                    // session the menu
                                                    // never opens.
                                                    None
                                                } else {
                                                    card_context_menu(
                                                        &card_resp,
                                                        160.0,
                                                        &wall_nodes,
                                                    )
                                                } {
                                                    Some(0) => {
                                                        ctx.acts.push(ModuleWallAct::Open(id.clone()));
                                                    }
                                                    Some(1) => {
                                                        ctx.acts.push(ModuleWallAct::Rename(
                                                            id.clone(),
                                                            name.clone(),
                                                            description.clone(),
                                                        ));
                                                    }
                                                    Some(n) if (100..200).contains(&n) => {
                                                        let target = if n == 100 {
                                                            String::new()
                                                        } else {
                                                            ctx.folder_menu[n - 101].0.clone()
                                                        };
                                                        ctx.acts.push(ModuleWallAct::MoveFolder(
                                                            id.clone(),
                                                            target,
                                                        ));
                                                    }
                                                    Some(n) if (200..300).contains(&n) => {
                                                        if let Some((version_id, _current)) =
                                                            &revise_gate
                                                        {
                                                            let code =
                                                                ctx.lang_options[n - 200].0.clone();
                                                            ctx.acts.push(
                                                                ModuleWallAct::ReviseLanguage(
                                                                    version_id.clone(),
                                                                    code,
                                                                ),
                                                            );
                                                        }
                                                    }
                                                    Some(300) => {
                                                        ctx.acts.push(ModuleWallAct::CancelMergeSource);
                                                    }
                                                    Some(301) => {
                                                        ctx.acts.push(ModuleWallAct::MergeInto(id.clone()));
                                                    }
                                                    Some(302) => {
                                                        ctx.acts.push(ModuleWallAct::MergeSource(id.clone()));
                                                    }
                                                    _ => {}
                                                }
                                        }
                                    });
                                }
                                ui.spacing_mut().item_spacing = prev_spacing;
                            }
                            ui.add_space(4.0);
                            // The section's block rect for
                            // the drag resolve (line WK):
                            // header top to the section's
                            // foot, spanning the wall clip.
                            ctx.block_rects.push((
                                sec_folder,
                                egui::Rect::from_min_max(
                                    egui::pos2(wall_clip.left(), sec_top),
                                    egui::pos2(wall_clip.right(), ui.cursor().top()),
                                ),
                            ));
                        }
                        if blank_click_clear(ui, &content_rects) {
                            *ctx.blank_clear = true;
                        }
                    });
            });
        // The card drag's resolve (line WK): the shared drag
        // machine's feedback layer and the drop itself,
        // resolved after the body render when every card
        // rect is known — the retired wall's card_drag_resolve
        // shape on this wall's re-judged landings (line UF):
        // a lone card's centre on another card arms the
        // module-merge confirmation (the dashed onto frame;
        // the drop itself never merges), every other seat is
        // the shared drag_seam_target's — a seat inside the
        // batch's own group reseats it there, a seat in
        // another group rehomes + reseats in one drop. The
        // ghost is the shared transparent title ghost on the
        // Foreground layer, so it survives the trip over the
        // fixed sidebar, where the tree paints its own dashed
        // target frame and takes the drop (folders.rs). The
        // tree payload rides warm while the drag runs, the
        // dnd discipline every wall's payload keeps.
        if let Some(drag) = ctx.drag_source.clone() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                *ctx.drag_source = None;
            } else {
                if !ctx.released {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        ModuleFolderDrag {
                            ids: drag.ids.clone(),
                        },
                    );
                }
                if let Some(pos) = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                }) {
                    enum Drop {
                        Seam(Option<String>, Option<String>),
                        Merge(String),
                    }
                    let mut target: Option<Drop> = None;
                    // The merge target is checked first,
                    // against the hovered card: a lone source
                    // on a different card's centre (the hit
                    // geometry is the retired wall's — the
                    // card's centre is the merge, the gaps
                    // are the seam). A multi-card drag can
                    // never merge: it falls through to the
                    // plain seam, so a mistaken merge can
                    // never happen.
                    if drag.ids.len() == 1 {
                        if let Some((hid, hrect)) = ctx
                            .card_rects
                            .iter()
                            .find(|(_, _, r)| r.contains(pos))
                            .map(|(id, _, r)| (id.clone(), *r))
                        {
                            if hid != drag.ids[0] {
                                let centre = egui::Rect::from_center_size(
                                    hrect.center(),
                                    hrect.size() * 0.5,
                                );
                                if centre.contains(pos) {
                                    // ONTO feedback: the
                                    // folder tree's dashed
                                    // frame.
                                    let r = hrect.shrink(0.5);
                                    let stroke =
                                        egui::Stroke::new(1.0, palette_color(ACCENT));
                                    let corners = [
                                        r.left_top(),
                                        r.right_top(),
                                        r.right_bottom(),
                                        r.left_bottom(),
                                        r.left_top(),
                                    ];
                                    for shape in egui::Shape::dashed_line(
                                        &corners,
                                        stroke,
                                        5.0,
                                        4.0,
                                    ) {
                                        ui.painter().add(shape);
                                    }
                                    target = Some(Drop::Merge(hid));
                                }
                            }
                        }
                    }
                    if target.is_none() {
                        target = drag_seam_target(
                            ctx.card_rects,
                            ctx.block_rects,
                            pos,
                            None,
                        )
                        .map(|(folder, before)| Drop::Seam(folder, before));
                    }
                    // Seam feedback, in the folder drag's
                    // language: a 2pt accent line in the gap
                    // at the seat (the shared
                    // drag::paint_drag_seam).
                    if let Some(Drop::Seam(folder, before)) = &target {
                        paint_drag_seam(
                            ui.painter(),
                            ctx.card_rects,
                            ctx.empty_rects,
                            ui.clip_rect(),
                            folder,
                            before,
                        );
                    }
                    // The ghost, painted last so it floats
                    // over the wall — the folder ghost's
                    // language: transparent, accent outline
                    // and text only, wearing the pressed
                    // card's size and grip, clamped to the
                    // screen so the trip to the sidebar tree
                    // keeps it.
                    let ghost = drag_ghost_rect(
                        pos,
                        drag.grab,
                        drag.size,
                        ui.ctx().content_rect(),
                    );
                    paint_drag_ghost_on(
                        &ui.ctx().layer_painter(egui::LayerId::new(
                            egui::Order::Foreground,
                            egui::Id::new("module-card-drag-ghost"),
                        )),
                        ghost,
                        &drag.title,
                        drag.ids.len(),
                    );
                    // Perform the drop on release.
                    if ctx.released {
                        match target {
                            Some(Drop::Merge(tid)) => {
                                ctx.acts.push(ModuleWallAct::DropMerge(
                                    drag.ids[0].clone(),
                                    tid,
                                ));
                            }
                            Some(Drop::Seam(folder, before)) => {
                                ctx.acts.push(ModuleWallAct::DropSeat(
                                    drag.ids.clone(),
                                    folder,
                                    before,
                                ));
                            }
                            None => {}
                        }
                    }
                }
            }
        }
    }
}


// ---------------------------------------------------------------------------
// The #30 wall's folder sections (line UF): the #20 canonical
// list's partition discipline (line DF3) carried to module
// rows — the header label / note / depth come from the shared
// index_controls helpers, so the two walls cannot drift apart
// on the header's field caliber.
// ---------------------------------------------------------------------------

struct ModuleWallRenderCtx<'a> {
    wall_scroll: Option<Option<String>>,
    wall_anchor: Option<&'a str>,
    listed: usize,
    sections: &'a [ModuleSection],
    folder_menu: &'a [(String, String)],
    lang_options: &'a [(String, String)],
    merge_source_now: Option<&'a str>,
    modules_len: usize,
    released: bool,
    drag_source: &'a mut Option<ModuleCardDrag>,
    display_order: &'a mut Vec<String>,
    acts: &'a mut Vec<ModuleWallAct>,
    blank_clear: &'a mut bool,
    card_rects: &'a mut Vec<(String, Option<String>, egui::Rect)>,
    block_rects: &'a mut Vec<(Option<String>, egui::Rect)>,
    empty_rects: &'a mut Vec<(Option<String>, egui::Rect)>,
}

/// One folder section of the module wall: the modules filed
/// under one content folder (or the folder-less bucket).
struct ModuleSection {
    key: String,
    label: String,
    note: Option<String>,
    depth: usize,
    rows: Vec<Value>,
}

/// Card intents collected during the wall's grid render and
/// spent after it (navigation and writes never run inside
/// the scroll render's closures).
enum ModuleWallAct {
    Select { id: String, ctrl: bool, shift: bool },
    Open(String),
    /// A build-session card click (line XN-2): toggle the
    /// module's pick in the standing session.
    BuildToggle(String),
    /// An insert-session card click (user ruling
    /// 2026-12-11): toggle the module's pick in the
    /// standing insert-pick session.
    InsertToggle {
        id: String,
        ctrl: bool,
        shift: bool,
    },
    /// An insert-session double click: pick the module
    /// first if it stands unpicked, arm the #31 drill
    /// on it, and open the detail — the version choice
    /// is the drill's confirm.
    InsertDrill(String),
    /// A build-session double click (line XN-2): pick the
    /// module first if it stands unpicked, arm the #31
    /// drill on it, and open the detail — the pin itself
    /// is the drill's confirm (line XN-3).
    BuildDrill(String),
    Rename(String, String, String),
    MoveFolder(String, String),
    ReviseLanguage(String, String),
    MergeSource(String),
    MergeInto(String),
    CancelMergeSource,
    DropMerge(String, String),
    /// A card drag's seat drop (line WK): the dragged batch,
    /// its landing group (None = the folder-less root group)
    /// and the seat it lands in front of (None = the group's
    /// end) — spent by module_card_drop_move.
    DropSeat(Vec<String>, Option<String>, Option<String>),
    EmptyNew(String),
    EmptyImport(String),
}

/// Render the simple-bind probe's block reason for the drop
/// receipt (line YO): one wording per probe gate, with the
/// overlap gate naming the colliding languages by NAME, never
/// by code (the 2026-12-07 names-not-codes rule).
fn simple_bind_block_reason(probe: &Value) -> String {
    match probe.get("blocked_code").and_then(Value::as_str) {
        Some("target_has_no_in_use_version") => "目标模块尚无在用版本".to_string(),
        Some("language_overlap") => {
            let names: Vec<String> = probe
                .get("overlap_languages")
                .and_then(Value::as_array)
                .map(|codes| {
                    codes
                        .iter()
                        .filter_map(Value::as_str)
                        .map(lang_display_name)
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() {
                "目标在用版本已有相同语言的页面集".to_string()
            } else {
                format!("目标在用版本已有{}页面集", names.join("、"))
            }
        }
        _ => "源模块正式版本不唯一".to_string(),
    }
}
/// The folder set a filter anchor displays (the dual-state
/// caliber, user ruling 2026-12-04): the anchor's whole
/// subtree in the content scope. The Some("") 未分类 anchor
/// yields just the empty id. The index wall's pure form is
/// `canonical_folder_subtree`; this is its content-scope twin.
fn module_folder_subtree(
    folders: &[Value],
    anchor: &str,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    set.insert(anchor.to_string());
    if anchor.is_empty() {
        return set;
    }
    let mut frontier = vec![anchor.to_string()];
    while let Some(parent) = frontier.pop() {
        for f in folders
            .iter()
            .filter(|f| s(f, "scope") == "content" && s(f, "parent_id") == parent)
        {
            let id = s(f, "id");
            if set.insert(id.clone()) {
                frontier.push(id);
            }
        }
    }
    set
}

/// Section order ranks over the folder table: content-scope
/// folders in a stable `sort` order, walked depth-first down
/// the parent chain; a folder the walk never reaches keeps
/// its sorted place at the end.
fn module_folder_rank(folders: &[Value]) -> std::collections::HashMap<String, usize> {
    let mut scoped: Vec<&Value> = folders
        .iter()
        .filter(|f| s(f, "scope") == "content")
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

/// Group canonical modules into folder sections for the
/// wall: sections follow the folder tree; a dangling-folder
/// bucket sits after every known folder, the folder-less
/// bucket last. An admitted real folder with no module under
/// it still heads a section — empty folders show their
/// group header (user ruling 2026-12-05, the #30 caliber) —
/// when `admit_empty` stands (the wall passes it standing).
/// Within a section, seated modules present by seat ahead of
/// the unseated in list order (line WK — the module record's
/// `seat`, numbered per folder group by the core's
/// reseat_modules; the sort is stable, so the unseated keep
/// the list read's creation order).
fn module_wall_sections(
    modules: &[Value],
    folders: &[Value],
    priority: &[String],
    visible: Option<&std::collections::HashSet<String>>,
    admit_empty: bool,
) -> Vec<ModuleSection> {
    let mut buckets: Vec<(String, String, Vec<Value>)> = Vec::new();
    let mut bucket_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for item in modules.iter() {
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
            let label = if folder_id.is_empty() {
                "根目录".to_string()
            } else {
                match folders.iter().find(|f| s(f, "id") == folder_id) {
                    Some(f) => crate::index_controls::folder_chain_label(folders, f, priority),
                    None => "未分类".to_string(),
                }
            };
            bucket_at.insert(key.clone(), buckets.len());
            buckets.push((key, label, vec![item.clone()]));
        }
    }
    let mut sections: Vec<ModuleSection> = Vec::new();
    for (key, label, mut rows) in buckets {
        // The seat order within the group (line WK): seated
        // first by seat, the unseated behind in list order.
        rows.sort_by_key(|m| {
            let seat = m.get("seat").and_then(Value::as_i64).unwrap_or(0);
            (seat == 0, seat)
        });
        let (note, depth) = crate::index_controls::section_header_extras(folders, &key);
        sections.push(ModuleSection {
            key,
            label,
            note,
            depth,
            rows,
        });
    }
    if admit_empty {
        for f in folders.iter().filter(|f| s(f, "scope") == "content") {
            let id = s(f, "id");
            if id.is_empty() || bucket_at.contains_key(&id) {
                continue;
            }
            if let Some(set) = visible {
                if !set.contains(&id) {
                    continue;
                }
            }
            let (note, depth) = crate::index_controls::section_header_extras(folders, &id);
            sections.push(ModuleSection {
                label: crate::index_controls::folder_chain_label(folders, f, priority),
                note,
                depth,
                rows: Vec::new(),
                key: id,
            });
        }
    }
    let rank = module_folder_rank(folders);
    sections.sort_by_key(|sec| match rank.get(&sec.key) {
        Some(&at) => (0usize, at),
        None if sec.key == "__root__" => (2, 0),
        None => (1, 0),
    });
    sections
}