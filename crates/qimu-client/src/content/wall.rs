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
                // #101 mount (user ruling 2026-11-30): only the
                // vertical page padding comes from the body
                // frame, sides zeroed. The title box's horizontal
                // 22px is its own style definition, applied by
                // the title box itself (UNIT_HEADER_SIDE_INSET);
                // the pick bar rides the page side inset — two
                // 22px lines, numerically equal, independently
                // sourced.
                body_frame()
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 20,
                        bottom: 14,
                    })
                    .show(ui, |ui| {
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

    /// Run the module-level merge (line M route) from the
    /// wall: the source module's versions all transfer into
    /// the target as drafts and the source dissolves. No
    /// renumber prompt — a module merge never asks (ruling
    /// 2026-12-05 23:52). Shared by the card menu's two-step
    /// arm and the card drop's confirmation (line UF).
    fn module_merge_into(&mut self, source: &str, target: &str) {
        match self.call_work("POST", "/v1/modules/merge", Some(json!({
            "source_module_id": source, "target_module_id": target
        }))) {
            Ok(v) => {
                let outcome = v.get("outcome").cloned().unwrap_or(Value::Null);
                let moved = outcome.get("transferred_version_ids")
                    .and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                let demoted = outcome.get("demoted_formal_count")
                    .and_then(Value::as_u64).unwrap_or(0);
                if self.content.module_selected_id.as_deref() == Some(source) {
                    self.content.module_selected_id = Some(target.to_string());
                }
                self.content.module_multi.retain(|m| m != source);
                self.content.module_merge_module_source = None;
                self.msg = format!("模块已合并：{moved} 个版本过户为草稿（{demoted} 个正式版脱号），来源模块已消解");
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
                        ui.label(format!("模块合并来源：{source_name}（点目标模块卡菜单的「合并到此模块」，或把来源卡拖到目标卡上确认）"));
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
        let sections = module_wall_sections(
            &modules,
            &self.folders,
            &self.lang_priority_codes(),
            folder_set.as_ref(),
            true,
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
        let mut drag_source = self.content.module_card_drag.clone();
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

        if blank_clear
            && acts.is_empty()
            && self.overlays.is_empty()
            && self.content.module_pending_create.is_none()
            && self.content.module_rename.is_none()
            && self.content.module_pending_merge_drop.is_none()
        {
            self.content.module_selected_id = None;
            self.content.module_multi.clear();
        }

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
                            self.module_merge_into(&source, &target);
                        }
                    }
                }
                ModuleWallAct::CancelMergeSource => {
                    self.content.module_merge_module_source = None;
                }
                ModuleWallAct::DropMerge(source, target) => {
                    self.content.module_pending_merge_drop = Some((source, target));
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

        // The card drop's merge confirmation: the drop armed
        // it, only this explicit confirm runs the merge.
        if let Some((source, target)) = self.content.module_pending_merge_drop.clone() {
            let name_of = |id: &str| modules.iter().find(|m| s(m, "id") == id)
                .map(|m| s(m, "name")).filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_string());
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("合并模块")
                .collapsible(false).resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "将「{}」合并到「{}」：来源的全部版本过户为草稿，来源模块随即消解。",
                        name_of(&source),
                        name_of(&target),
                    ));
                    ui.horizontal(|ui| {
                        confirm = ui.button("确认合并").clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                self.module_merge_into(&source, &target);
                self.content.module_pending_merge_drop = None;
            } else if cancel {
                self.content.module_pending_merge_drop = None;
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

    /// Render the #30 module wall's scrollable folder sections
    /// inside a uniform 20px frame, matching the #20 wall's
    /// vertical-flow discipline.
    fn module_wall_body(&mut self, ui: &mut egui::Ui, ctx: &mut ModuleWallRenderCtx<'_>) {
        let mut content_rects: Vec<egui::Rect> = Vec::new();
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
                        if ctx.listed == 0 && ctx.wall_anchor.is_none() {
                            // The unfiltered empty wall says so. A
                            // filtered-to-empty wall shows only its
                            // sections and their placeholder cards —
                            // the filter-state empty sentence is
                            // removed (user ruling 2026-12-06 19:12).
                            ui.label(
                                egui::RichText::new("暂无模块")
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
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
                                // Match the shared StdCard geometry (#20 / #30):
                                // one card column width and the same 16:9 cover +
                                // standard body height, rather than a full-width
                                // 64px strip that distorts the card grid.
                                let prior_spacing = ui.spacing().item_spacing;
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                                let (_, placeholder_width) = showroom_columns(ui, 280.0);
                                ui.spacing_mut().item_spacing = prior_spacing;
                                let placeholder_height =
                                    placeholder_width * 9.0 / 16.0 + CARD_BODY_H;
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(placeholder_width, placeholder_height),
                                    egui::Sense::hover(),
                                );
                                content_rects.push(rect);
                                ctx.empty_rects.push((sec_folder.clone(), rect));
                                ui.painter().rect_filled(
                                    rect,
                                    6.0,
                                    palette_color(CARD_BG),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    6.0,
                                    egui::Stroke::new(1.5, palette_color(CARD_BORDER)),
                                    egui::StrokeKind::Middle,
                                );
                                let mut want_new = false;
                                let mut want_import = false;
                                ui.scope_builder(
                                    egui::UiBuilder::new().max_rect(rect),
                                    |ui| {
                                        ui.vertical_centered(|ui| {
                                            ui.add_space((rect.height() - 28.0) / 2.0);
                                            let new_label = tr("新建模块");
                                            let new_galley = ui.painter().layout_no_wrap(
                                                new_label.to_string(),
                                                egui::FontId::proportional(12.5),
                                                egui::Color32::WHITE,
                                            );
                                            let new_w = new_galley.size().x + 20.0;
                                            let import_label = tr("导入 PPT");
                                            let import_galley = ui.painter().layout_no_wrap(
                                                import_label.to_string(),
                                                egui::FontId::proportional(12.5),
                                                egui::Color32::WHITE,
                                            );
                                            let import_w = import_galley.size().x + 20.0;
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 0.0;
                                                let w = ui.available_width();
                                                ui.add_space(
                                                    (w - new_w - 8.0 - import_w).max(0.0) / 2.0,
                                                );
                                                if btn_primary(ui, new_label).clicked() {
                                                    want_new = true;
                                                }
                                                ui.add_space(8.0);
                                                if btn_default(ui, import_label).clicked() {
                                                    want_import = true;
                                                }
                                            });
                                        });
                                    },
                                );
                                ui.advance_cursor_after_rect(rect);
                                if want_new {
                                    ctx.acts.push(ModuleWallAct::EmptyNew(sec.key.clone()));
                                }
                                if want_import {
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
                                            let selected = self.content.module_selected_id.as_deref()
                                                == Some(id.as_str())
                                                || self.content.module_multi.iter().any(|m| m == &id);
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
                                                    format!("最新正式版 v{number}"),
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
                                                    selected,
                                                    scope: None,
                                                    variant: CardVariant::Normal,
                                                },
                                                |app, ui| {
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
                                                },
                                            );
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
                                                egui::Sense::click_and_drag(),
                                            );
                                            let card_resp = &card_signals.response;
                                            if card_resp.drag_started() {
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
                                            if card_signals.open {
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
                                            card_resp.context_menu(|ui| {
                                                ui.set_min_width(160.0);
                                                if ui.button("打开详情").clicked() {
                                                    ctx.acts.push(ModuleWallAct::Open(id.clone()));
                                                    ui.close();
                                                }
                                                if ui.button("重命名…").clicked() {
                                                    ctx.acts.push(ModuleWallAct::Rename(
                                                        id.clone(),
                                                        name.clone(),
                                                        description.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                                ui.menu_button("移动到文件夹", |ui| {
                                                    if ui.button("未分类").clicked() {
                                                        ctx.acts.push(ModuleWallAct::MoveFolder(
                                                            id.clone(),
                                                            String::new(),
                                                        ));
                                                        ui.close();
                                                    }
                                                    for (fid, label) in ctx.folder_menu {
                                                        if ui.button(label).clicked() {
                                                            ctx.acts.push(
                                                                ModuleWallAct::MoveFolder(
                                                                    id.clone(),
                                                                    fid.clone(),
                                                                ),
                                                            );
                                                            ui.close();
                                                        }
                                                    }
                                                });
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
                                                // no-op anyway.
                                                match &revise_gate {
                                                    Some((version_id, current)) => {
                                                        ui.menu_button("修订语言", |ui| {
                                                            for (code, _name) in ctx.lang_options {
                                                                let is_current = code == current;
                                                                let label = if is_current {
                                                                    format!("{code} · 当前")
                                                                } else {
                                                                    code.clone()
                                                                };
                                                                if ui
                                                                    .add_enabled(
                                                                        !is_current,
                                                                        egui::Button::new(label),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    ctx.acts.push(
                                                                        ModuleWallAct::ReviseLanguage(
                                                                            version_id.clone(),
                                                                            code.clone(),
                                                                        ),
                                                                    );
                                                                    ui.close();
                                                                }
                                                            }
                                                            // The current
                                                            // language
                                                            // always
                                                            // stands in
                                                            // the list,
                                                            // even when
                                                            // the
                                                            // configured
                                                            // list does
                                                            // not carry
                                                            // it.
                                                            if !ctx
                                                                .lang_options
                                                                .iter()
                                                                .any(|(code, _)| code == current)
                                                            {
                                                                ui.add_enabled(
                                                                    false,
                                                                    egui::Button::new(format!(
                                                                        "{current} · 当前"
                                                                    )),
                                                                );
                                                            }
                                                        });
                                                    }
                                                    None => {
                                                        ui.add_enabled(
                                                            false,
                                                            egui::Button::new("修订语言"),
                                                        );
                                                    }
                                                }
                                                ui.separator();
                                                if ctx.merge_source_now == Some(id.as_str()) {
                                                    ui.label("待合并来源");
                                                    if ui.button("取消合并").clicked() {
                                                        ctx.acts.push(
                                                            ModuleWallAct::CancelMergeSource,
                                                        );
                                                        ui.close();
                                                    }
                                                } else if ctx.merge_source_now.is_some() {
                                                    if ui.button("合并到此模块").clicked() {
                                                        ctx.acts.push(ModuleWallAct::MergeInto(
                                                            id.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                } else if ctx.modules_len > 1 {
                                                    if ui.button("设为合并来源").clicked() {
                                                        ctx.acts.push(ModuleWallAct::MergeSource(
                                                            id.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                }
                                            });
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
                        ui.ctx().screen_rect(),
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