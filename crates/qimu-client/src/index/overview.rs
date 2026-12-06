//! 索引总览墙：帧主体、卡片渲染、文件夹筛选分区与拖拽排序（自 index.rs 纯搬移）。

use super::*;

impl App {
    /// 新建索引 (the index page's pill button, also its toolbar
    /// slot): open the canonical face's one-step create dialog
    /// on #20 (line G3 — name + folder landing + the two-stage
    /// module pick, one confirm). A new index is a LOCAL
    /// object (user ruling 2026-12-06 11:00): it is born in
    /// the local library, inside the index module only —
    /// never in the organization, never on a server — and
    /// the dialog carries no scope or visibility control
    /// (sharing is the later, explicit showroom push; the
    /// scope is chosen at publish time, ruling 2026-12-06
    /// 11:03). Every live entry to this function — the #20
    /// toolbar slot, the file menu, the index menu, the home
    /// launcher — now lands on that dialog.
    ///
    /// The legacy flow this entry used to start (the #30-wall
    /// `PickState::CreateIndex` pick confirming into the old
    /// name/scope dialog and its POST /v1/indexes) is retired
    /// to UNREACHABLE by this rewrite: this was its only
    /// constructor, so the pick state can no longer be
    /// entered and the old dialog can no longer be armed.
    /// Its code is not deleted here; it is phase-6 stock.
    pub(crate) fn act_new_index(&mut self) {
        if !self.need_identity_local("新建索引") {
            return;
        }
        // The dialog's folder landing defaults to the folder
        // the user was standing in (a create started from
        // inside a folder keeps that folder — user ruling
        // 2026-11-24): the canonical face's seat first (line
        // DF3), the legacy overview seat behind it for
        // entries arriving from legacy chrome; 全部 / 未分类
        // (None / Some("")) fall through to the root landing.
        // The entry context IS the default; the dialog still
        // lets the user change it before confirming.
        let seat = self
            .index
            .canonical_folder
            .clone()
            .or_else(|| self.index.overview_folder.clone())
            .filter(|f| !f.is_empty());
        self.navigate_to(Page::Index);
        self.canonical_open_create_index(seat);
    }

    /// Index content for the overview, detail, or create frame.
    pub(crate) fn ix_main_body(&mut self, ui: &mut egui::Ui) {
        // Line E: the canonical index surface stands in for the
        // whole legacy stack while it is open (the content wall's
        // module-workspace pattern). Line DF1: it is the page's
        // default face, so this branch is the page's normal path.
        if self.index.canonical_workspace {
            // A deep link (home recents, search, a share or
            // showroom jump) may have pushed a legacy detail
            // frame under this face. The face owns the page:
            // retire the frame, so the shared chrome that still
            // reads the legacy stack (deck-bar share / delete /
            // view targets, the nav tree's detail-folder read)
            // never acts on a face the user cannot see. The
            // legacy stack itself is phase-6 deletion stock.
            if matches!(self.index.stack.top(), IndexFrame::Detail(_)) {
                self.index.stack.pop_to(0);
            }
            self.canonical_index_workspace_ui(ui);
            return;
        }
        // Frame-state take-out, same pattern as the content page:
        // a placeholder overview frame sits in the taken frame's
        // place meanwhile and is never rendered.
        let mut frame = self
            .index
            .stack
            .replace_top(IndexFrame::Overview(OverviewState::default()));
        // #406 above the index detail (user ruling 2026-11-30):
        // a Light pushed by an entry card's thumbnail
        // double-click renders INSTEAD of the detail body —
        // the exact pattern ct_main_body uses above the unit
        // frame. The detail frame goes back on the stack
        // while light_ui runs; the overlay hands itself back
        // when it stays open.
        if matches!(frame, IndexFrame::Detail(_)) {
            if let Some(light_pos) = self
                .overlays
                .iter()
                .rposition(|o| matches!(o, Overlay::Light(_)))
            {
                let modal_above = light_pos + 1 < self.overlays.len();
                self.index.stack.replace_top(frame);
                if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                    let next = ui
                        .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                        .inner;
                    if let Some(back) = next {
                        let at = light_pos.min(self.overlays.len());
                        self.overlays.insert(at, back);
                    }
                }
                return;
            }
        }
        let mut outcome: Option<Option<String>> = None;
        let mut action = None;
        // Both faces narrow the shared frame's right margin
        // to 12 — the content wall's mount form (user ruling
        // 2026-11-30), extended to the overview on the user's
        // 2026-12-02 ruling that the scroll bar ride the
        // content box's right edge, and to the detail face
        // later the same day: the other 10 of the page's
        // 22px right line is each scroll area's right reserve
        // (see their content_margin), which parks the
        // floating scroll bar in the gap at the box's right
        // instead of over the last column. Non-scroll detail
        // content that rides the right line hands the reserve
        // back (the backbar's compensation frame in
        // index_detail, the snapshot faces' header frames),
        // so every painted right edge stays on the 22px line.
        body_frame()
            .inner_margin(egui::Margin {
                left: PAGE_PAD_L as i8,
                right: 12,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| match &mut frame {
                IndexFrame::Detail(st) => {
                    // No in-body crumb row on this page (audit
                    // 2026-11-27 against the rendered prototype:
                    // its #7 editor body starts at the backbar;
                    // the only crumb-like text is the shell
                    // chrome's static path label). Return runs
                    // through the deck bar's back button.
                    if !st.closed {
                        self.index_detail(ui, st, &mut action);
                        self.index_more_dialog(ui.ctx(), st, &mut action);
                        self.index_merge_dialog(ui.ctx(), st, &mut action);
                    }
                    if st.closed {
                        outcome = Some(None);
                    }
                }
                IndexFrame::Overview(ov) => {
                    if let Some(id) = self.index_overview(ui, ov, &mut action) {
                        outcome = Some(Some(id));
                    }
                }
            });

        // Put the frame back before dispatching actions that read or reload it.
        self.index.stack.replace_top(frame);
        match outcome {
            Some(open_after) => {
                self.index.stack.pop();
                if let Some(id) = open_after {
                    self.open_index_detail_as(&id, "main".into());
                }
            }
            None => match action {
                Some(IndexDetailAction::Reload) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.snapshot = None;
                        st.compare = None;
                        st.compare_pick = None;
                    }
                    self.load_index_detail();
                }
                Some(IndexDetailAction::ChangeBranch(branch)) => self.change_index_branch(branch),
                Some(IndexDetailAction::FocusCommit { branch, id }) => {
                    let branch_changed = matches!(
                        self.index.stack.top(),
                        IndexFrame::Detail(st) if st.branch != branch
                    );
                    if branch_changed {
                        self.change_index_branch(branch.clone());
                    }
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        if st.branch == branch {
                            st.view = IndexDetailView::Commits;
                            st.selected_commit = Some(id);
                        }
                    }
                }
                Some(IndexDetailAction::OpenGraphTarget {
                    index,
                    branch,
                    commit,
                }) => {
                    self.open_index_detail_as(&index, branch.clone());
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        if st.index_id == index && st.branch == branch {
                            st.view = if commit.is_some() {
                                IndexDetailView::Commits
                            } else {
                                IndexDetailView::Lineage
                            };
                            st.selected_commit = commit;
                        }
                    }
                }
                Some(IndexDetailAction::OpenUnit(unit_id, entry_pos)) => {
                    let (ret, _unit_name, policy) = match self.index.stack.top() {
                        IndexFrame::Detail(st) => {
                            let re = st
                                .detail
                                .get("resolved_entries")
                                .and_then(|rows| rows.as_array())
                                .and_then(|rows| rows.get(entry_pos));
                            (
                                Some(IndexMaintenanceReturn {
                                    index_id: st.index_id.clone(),
                                    branch: st.branch.clone(),
                                    entry_pos,
                                }),
                                re.and_then(|re| re.get("unit_name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                re.map(|re| {
                                    entry_policy_view(&re["entry"], &re["resolved"])
                                }),
                            )
                        }
                        _ => (None, String::new(), None),
                    };
                    self.close_unit_detail();
                    self.index_maintenance_return = ret;
                    self.open_unit_detail(&unit_id);
                    let opened = matches!(
                        self.content.stack.top(),
                        ContentFrame::Unit(st) if st.unit_id == unit_id
                    );
                    if opened {
                        if let (Some(policy), ContentFrame::Unit(st)) =
                            (policy, self.content.stack.top_mut())
                        {
                            st.entry_policy = Some(policy);
                        }
                        self.page = Page::Content;
                    } else {
                        self.index_maintenance_return = None;
                    }
                }
                Some(IndexDetailAction::SwapVersion(entry_pos)) => {
                    // 更换版本 (user ruling 2026-12-04 23:20):
                    // the entry's module #31 under the shared
                    // pick bar — the all-versions popup is
                    // retired. The jump rides the maintenance
                    // return ticket like 页面维护's; the
                    // session names the entry and its line,
                    // and the opened frame is landed on the
                    // entry's rendition with its current
                    // version selected, so the version wall
                    // echoes it. A failed open drops both the
                    // ticket and the session.
                    let (ret, unit_id, rendition_id, version_id, policy) =
                        match self.index.stack.top() {
                            IndexFrame::Detail(st) => {
                                let re = st
                                    .detail
                                    .get("resolved_entries")
                                    .and_then(|rows| rows.as_array())
                                    .and_then(|rows| rows.get(entry_pos));
                                let entry = re
                                    .and_then(|re| re.get("entry"))
                                    .cloned()
                                    .unwrap_or(json!({}));
                                (
                                    Some(IndexMaintenanceReturn {
                                        index_id: st.index_id.clone(),
                                        branch: st.branch.clone(),
                                        entry_pos,
                                    }),
                                    s(&entry, "unit_id"),
                                    s(&entry, "rendition_id"),
                                    re.and_then(|re| re.get("resolved"))
                                        .map(|r| s(r, "id"))
                                        .unwrap_or_default(),
                                    re.map(|re| {
                                        entry_policy_view(&re["entry"], &re["resolved"])
                                    }),
                                )
                            }
                            _ => (
                                None,
                                String::new(),
                                String::new(),
                                String::new(),
                                None,
                            ),
                        };
                    let index_name = self.current_index_name();
                    let swap_index_id = ret
                        .as_ref()
                        .map(|r| r.index_id.clone())
                        .unwrap_or_default();
                    self.close_unit_detail();
                    self.index_maintenance_return = ret;
                    self.version_swap = Some(VersionSwapSession {
                        index_id: swap_index_id,
                        index_name,
                        entry_pos,
                        unit_id: unit_id.clone(),
                        rendition_id: rendition_id.clone(),
                        current_version_id: version_id.clone(),
                    });
                    self.open_unit_detail(&unit_id);
                    let opened = matches!(
                        self.content.stack.top(),
                        ContentFrame::Unit(st) if st.unit_id == unit_id
                    );
                    if opened {
                        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                            if let Some(policy) = policy {
                                st.entry_policy = Some(policy);
                            }
                            if !rendition_id.is_empty() {
                                st.selected_rendition = Some(rendition_id);
                            }
                            if !version_id.is_empty() {
                                st.selected_version = Some(version_id);
                                st.selected_working_card = false;
                            }
                        }
                        self.page = Page::Content;
                    } else {
                        self.index_maintenance_return = None;
                        self.version_swap = None;
                    }
                }
                Some(IndexDetailAction::Export(kind)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top() {
                        let index = st.detail.get("index").cloned().unwrap_or_default();
                        self.export_index_file(&index, kind);
                    }
                }
                Some(IndexDetailAction::Commit(entries, message)) => {
                    // The wall's Commit producers are the
                    // entry ops （保持最新 / 删除条目 — entry
                    // ops, user ruling 2026-12-05 12:43) and
                    // the drag reorder （排序变更): the drag's
                    // press never arms while a switched view
                    // stands, so no reorder commit can arrive
                    // switched, and the entry-op class —
                    // pass while switched, re-apply after —
                    // is the one channel both producers are
                    // correct under.
                    self.commit_entries_entry_op(entries, message);
                }
                Some(IndexDetailAction::Insert(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    self.pick = Some(PickState::Insert {
                        index_name: self.current_index_name(),
                        at,
                        selected: Vec::new(),
                        replace: None,
                        versions: Vec::new(),
                    });
                    self.close_unit_detail();
                    self.page = Page::Content;
                }
                Some(IndexDetailAction::PasteAt(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    self.clip_paste_into_index_at(at, true);
                }
                Some(IndexDetailAction::InsertPptxAt(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                    }
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PowerPoint", &["pptx"])
                        .pick_file()
                    {
                        self.clip_insert_pptx_files_into_index(vec![path]);
                    }
                }
                Some(IndexDetailAction::ArmInsertChoice(choice)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = choice;
                        // Arming the strip's choice pins its
                        // seam (B line): the strip the user
                        // clicked is the insertion line until
                        // it is spent or retired. Cancelling
                        // the choice leaves the pin standing —
                        // Esc retires it.
                        if let Some(at) = choice {
                            st.pinned_seam = Some(at);
                        }
                    }
                }
                Some(IndexDetailAction::ActivateSeam(at)) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.insert_choice = None;
                        st.pinned_seam = Some(at);
                        st.entry_anchor = None;
                        st.entry_sel.clear();
                    }
                }
                Some(IndexDetailAction::RePick(pos)) => {
                    // Seed the pick with the index's whole
                    // current take (user ruling 2026-12-04
                    // 02:16, echo widened on the user's
                    // 2026-12-04 report: entering from one
                    // entry lit only that entry's block, the
                    // rest of the index's blocks read
                    // unselected): EVERY entry's resolved
                    // block enters the pick already selected
                    // — its wall card renders active — so
                    // the wall echoes what the index now
                    // involves, and a plain click toggles a
                    // block off or another on. The set is
                    // gathered per entry from the detail's
                    // own resolved rows (locked and
                    // follow-latest alike, each by its
                    // actual resolution, in the switched
                    // view as at home — the rows are the
                    // detail's own unswitched payload: the
                    // pick writes real entries, so the home
                    // resolution is the truth to echo) and
                    // deduped by module: a block several
                    // entries resolve to enters once, on
                    // its first entry's resolution. A
                    // locked entry also seeds its version
                    // choice, so an unchanged confirm
                    // reproduces the locked row instead of
                    // silently dropping the pin to
                    // follow-latest. An entry that resolves
                    // to nothing (its module is gone) or
                    // carries no rendition seeds nothing —
                    // the user picks fresh for it. The
                    // confirm is the index's global settle
                    // (user ruling 2026-12-04 23:28): the
                    // entry set becomes exactly the
                    // session's activated modules in
                    // session order, surviving modules
                    // keeping their original rows verbatim
                    // (settle_repick in pick.rs); the
                    // anchored entry is only the door the
                    // flow was entered through.
                    let (seed_sel, seed_ver) = match self.index.stack.top() {
                        IndexFrame::Detail(st) => {
                            let rows = st
                                .detail
                                .get("resolved_entries")
                                .and_then(|r| r.as_array())
                                .cloned()
                                .unwrap_or_default();
                            let mut sel: Vec<InsertPick> = Vec::new();
                            let mut ver: Vec<PickVersion> = Vec::new();
                            for row in &rows {
                                let entry =
                                    row.get("entry").cloned().unwrap_or(json!({}));
                                let resolved =
                                    row.get("resolved").cloned().unwrap_or(Value::Null);
                                let unit_id = s(&entry, "unit_id");
                                let rendition_id = s(&entry, "rendition_id");
                                let version_id = s(&resolved, "id");
                                if unit_id.is_empty()
                                    || rendition_id.is_empty()
                                    || version_id.is_empty()
                                    || sel.iter().any(|p| p.unit_id == unit_id)
                                {
                                    continue;
                                }
                                sel.push(InsertPick {
                                    unit_id: unit_id.clone(),
                                    rendition_id: rendition_id.clone(),
                                    version_id,
                                    semver: s(&resolved, "semver"),
                                });
                                if let EntryPolicyView::Locked { semver } =
                                    entry_policy_view(&entry, &resolved)
                                {
                                    let locked_id = entry
                                        .get("policy")
                                        .and_then(|p| p.get("locked"))
                                        .and_then(|l| l.get("version_id"))
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    ver.push(PickVersion {
                                        unit_id,
                                        rendition_id,
                                        version_id: locked_id,
                                        semver,
                                        locked: true,
                                    });
                                }
                            }
                            (sel, ver)
                        }
                        _ => (Vec::new(), Vec::new()),
                    };
                    // The re-picked entry becomes the wall's
                    // anchored one (the pick is a singular
                    // operation; the ActivateSeam precedent
                    // for settling selection state at a
                    // dispatch).
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.entry_anchor = Some(pos);
                        st.entry_sel.clear();
                    }
                    self.pick = Some(PickState::Insert {
                        index_name: self.current_index_name(),
                        at: pos,
                        selected: seed_sel,
                        replace: Some(pos),
                        versions: seed_ver,
                    });
                    self.close_unit_detail();
                    self.page = Page::Content;
                }
                Some(IndexDetailAction::SwapModule(pos)) => {
                    // 模块更换 (user ruling 2026-12-04
                    // 23:24): seed the swap pick with the
                    // entry's current take, read off the
                    // detail's own resolved rows the way the
                    // re-pick seed reads them — the entry's
                    // module enters selected, the wall
                    // scroll-locates its card, and a dive
                    // back into that same module preselects
                    // the version the entry now resolves to.
                    let home = match self.index.stack.top() {
                        IndexFrame::Detail(st) => st
                            .detail
                            .get("resolved_entries")
                            .and_then(|rows| rows.as_array())
                            .and_then(|rows| rows.get(pos))
                            .map(|row| {
                                let entry =
                                    row.get("entry").cloned().unwrap_or(json!({}));
                                let resolved =
                                    row.get("resolved").cloned().unwrap_or(Value::Null);
                                InsertPick {
                                    unit_id: s(&entry, "unit_id"),
                                    rendition_id: s(&entry, "rendition_id"),
                                    version_id: s(&resolved, "id"),
                                    semver: s(&resolved, "semver"),
                                }
                            }),
                        _ => None,
                    };
                    let Some(home) = home.filter(|h| !h.unit_id.is_empty()) else {
                        return;
                    };
                    // The swapped entry becomes the detail's
                    // anchored one, so the return lands on it
                    // (the re-pick dispatch's settling, same
                    // reason).
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.entry_anchor = Some(pos);
                        st.entry_sel.clear();
                    }
                    let seed_unit = home.unit_id.clone();
                    self.pick = Some(PickState::SwapModule {
                        index_name: self.current_index_name(),
                        entry_pos: pos,
                        home,
                        selected: seed_unit.clone(),
                    });
                    self.close_unit_detail();
                    // Locate the seeded module's card: the
                    // wall's one-shot scroll target (the
                    // paste route's mechanism) — the first
                    // render that builds the card scrolls it
                    // into view. close_unit_detail leaves the
                    // wall frame on top of the content stack.
                    if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                        w.scroll_to_unit = Some(seed_unit);
                    }
                    self.page = Page::Content;
                }
                Some(IndexDetailAction::SwitchVersion(pos, id, semver, is_latest)) => {
                    // Every strip pick lands, in both views
                    // (pin-by-number model, user ruling
                    // 2026-12-05 13:51): the strip in the
                    // switched view offers the PRESENTED
                    // line's versions, and picking one pins
                    // the NUMBER it stands in — the write
                    // names the picked row itself, and
                    // resolution reads the pin by identity
                    // into that number's binding set, so a
                    // presented line's historical version
                    // lands exactly like an own-line one.
                    // The presented line's latest reads as
                    // follow-latest on the base entry, as
                    // before. (The refusal this dispatch
                    // used to arbitrate — a presented-line
                    // historical pick refused with a way
                    // out — is retired with the model that
                    // made the pin cross renditions unsafely:
                    // resolution no longer looks only inside
                    // the entry's own rendition.)
                    self.switch_entry_version(pos, &id, &semver, is_latest);
                }
                Some(IndexDetailAction::OpenSnapshot { commit_id, label }) => {
                    let (id, cached) = match self.index.stack.top() {
                        IndexFrame::Detail(st) => (
                            st.index_id.clone(),
                            st.tag_snapshots.get(&commit_id).cloned(),
                        ),
                        _ => (String::new(), None),
                    };
                    if !id.is_empty() {
                        let data = match cached {
                            Some(Ok(v)) => Ok(v),
                            _ => self.fetch_snapshot(&id, &commit_id),
                        };
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            if st.index_id == id {
                                st.tag_snapshots.insert(commit_id.clone(), data.clone());
                                st.snapshot = Some(SnapshotView {
                                    commit_id,
                                    label,
                                    data,
                                    lang_data: None,
                                    present: Default::default(),
                                });
                                st.compare = None;
                            }
                        }
                        // A snapshot opened under a standing
                        // switch presents in the switched
                        // language from its first frame (user
                        // ruling 2026-12-04 01:01).
                        self.ensure_snapshot_lang();
                    }
                }
                Some(IndexDetailAction::CloseSnapshot) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.snapshot = None;
                    }
                }
                Some(IndexDetailAction::ExportSnapshot) => {
                    self.export_snapshot_file();
                }
                Some(IndexDetailAction::ExportCommitSnapshot { commit_id, label }) => {
                    self.export_commit_snapshot_file(&commit_id, &label);
                }
                Some(IndexDetailAction::OpenCompare { a, b }) => {
                    let id = match self.index.stack.top() {
                        IndexFrame::Detail(st) => st.index_id.clone(),
                        _ => String::new(),
                    };
                    if !id.is_empty() {
                        let a_data = self.fetch_snapshot(&id, &a);
                        let b_data = self.fetch_snapshot(&id, &b);
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            if st.index_id == id {
                                st.compare = Some(CompareView {
                                    a,
                                    b,
                                    a_data,
                                    b_data,
                                });
                                st.compare_pick = None;
                            }
                        }
                    }
                }
                Some(IndexDetailAction::CloseCompare) => {
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        st.compare = None;
                    }
                }
                None => {}
            },
        }
    }

    /// Render a single index overview card and handle selection / double-click open.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_index_overview_card(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        x: &Value,
        card_w: f32,
        card_h: f32,
        order: &[String],
        my_name: &str,
        main_pairs: &std::collections::HashSet<(String, String)>,
    ) -> Option<String> {
        let mut open = None;
        let xid = s(x, "id");
        let selected = if ov.multi.is_empty() {
            ov.selected.as_deref() == Some(xid.as_str())
        } else {
            ov.multi.contains(&xid)
        };
        let scope = IndexScope::of(x);
        let title = self.obj_name(x, "name", None);
        let cover = self.cover_vid(&xid);
        let cover_fb = self.cover_fell_back(&xid);
        let is_history = s(x, "lifecycle") == "history";
        let resp = self.std_card(
            ui,
            StdCard {
                width: card_w,
                min_height: card_h,
                title: &title,
                cover: &cover,
                cover_page: 0,
                selected,
                // No scope tint on the frame (user ruling
                // 2026-12-01, superseding the C05 scope-frame
                // design on this wall): an unselected card
                // wears the same neutral CARD_BORDER as every
                // other wall; the scope reads in the tag-row
                // text and the overview filter dots only.
                scope: None,
                variant: if !my_name.is_empty() && s(x, "maintainer") == my_name {
                    CardVariant::Mine
                } else {
                    CardVariant::Normal
                },
            },
            |app, ui| {
                card_tag_row(ui, None, |ui| {
                    if let Some(tag) = app.index_tags.get(&xid) {
                        chip(
                            ui,
                            &format!("V{tag}"),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                    }
                    // The main-index test reads the
                    // partition's prebuilt pair set (the
                    // per-card folders rescan was O(F) with
                    // two String allocations per folder, per
                    // card, per frame).
                    let home = s(x, "folder_id");
                    let is_main = !home.is_empty()
                        && main_pairs.contains(&(home, xid.clone()));
                    if is_main {
                        chip(
                            ui,
                            tr("主索引"),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                    }
                    match s(x, "lifecycle").as_str() {
                        "history" => chip(
                            ui,
                            tr("历史"),
                            palette_color(TEXT_WEAK),
                            palette_color(CHIP_GRAY_BG),
                        ),
                        "void" => chip(
                            ui,
                            tr("已作废"),
                            palette_color(ROSE),
                            ROSE_SOFT_BG,
                        ),
                        _ => {}
                    }
                    // Fallback presentation (the
                    // preference has no counterpart;
                    // the cover stands in the first
                    // language): the wall 缺译 mark,
                    // the detail faces' own chip
                    // (user ruling 2026-12-04).
                    if cover_fb && !cover.is_empty() {
                        chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                    }
                    let meta = format!(
                        "{} · {}",
                        scope.label(),
                        s(x, "maintainer")
                    );
                    ui.label(
                        egui::RichText::new(meta)
                            .size(10.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
            },
        );
        let rect = resp.response.rect;
        ov.card_rects.push(rect);
        // The drag machine's geometry: the card's id and its
        // home folder group (the partition's own grouping —
        // folder_id verbatim, empty for the root group). The
        // overview's ONE press is built after the render from
        // this geometry (see index_overview's tail): it
        // serves both drags the wall owns — the in-wall
        // reseat and the move-to-folder filing the sidebar
        // consumes (user ruling 2026-12-02: one press, drop
        // resolved by target).
        ov.drag_rects.push((
            xid.clone(),
            {
                let f = s(x, "folder_id");
                if f.is_empty() { None } else { Some(f) }
            },
            rect,
        ));
        if is_history {
            ui.painter().rect_filled(
                rect,
                6.0,
                palette_color(PANEL_BG).gamma_multiply(0.35),
            );
        }
        // While an overview drag is armed, the cards it
        // carries wear the content wall's armed wash.
        let drag_armed = matches!(&ov.press, Some(p) if p.gate.armed);
        if drag_armed
            && ov
                .press
                .as_ref()
                .is_some_and(|p| p.ids.iter().any(|id| id == &xid))
        {
            ui.painter().rect_filled(
                rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        let click = ui.interact(
            rect,
            ui.scope_id().with(("idx_card", &xid)),
            egui::Sense::click(),
        );
        // The hover text formats lazily — only a card the
        // pointer actually rests on pays the three-parameter
        // format and the time format; every other card used
        // to pay it on every frame for a tooltip that never
        // shows.
        let click = if click.hovered() {
            click.on_hover_text(craft_i18n::fmt(
                tr("双击打开编辑 · {maintainer} · {scope} · {time}"),
                &[
                    ("maintainer", s(x, "maintainer").as_str()),
                    ("scope", scope.label()),
                    ("time", fmt_time(i(x, "created_ms")).as_str()),
                ],
            ))
        } else {
            click
        };
        let stroke = if !selected && (click.hovered() || click.has_focus()) {
            Some(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        } else {
            None
        };
        if let Some(stroke) = stroke {
            ui.painter().rect_stroke(
                rect,
                6.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        // An armed drag owns this gesture: no select, no
        // open — the drop resolves by target after the
        // render (the reseat) or in the sidebar (the
        // filing). Read off the press, or off a live
        // payload: on the release frame the sidebar may
        // already have retired the press, and the payload
        // (read as this pass's snapshot) is what keeps the
        // gesture's last frame from also landing as a click
        // (the showroom card's discipline).
        let idx_armed = drag_armed
            || egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx())
                .is_some_and(|p| p.ids.iter().any(|t| t == &xid));
        if idx_armed {
        } else if click.double_clicked() {
            open = Some(xid);
        } else if click.clicked() {
            // The shared selection model (the content
            // wall's semantics): plain = fresh single,
            // Ctrl/⌘ toggles, Shift ranges over the grid's
            // display order.
            let mods = ui.input(|i| i.modifiers);
            ov.select_click(order, &xid, mods);
        }
        open
    }

    /// The folder set the #20 overview's filter state
    /// displays: the anchor folder's whole subtree — the
    /// folder itself plus every descendant folder of the
    /// index scope — with each folder still sectioned
    /// separately downstream (the partition buckets by
    /// folder_id as before, and the batch38 section order
    /// keeps the subtree's relative DFS order). The
    /// subtree caliber is the 2026-12-02 ruling's; what
    /// the dual-state ruling (user ruling 2026-12-04)
    /// changed is the input: the set keys on the filter
    /// anchor (a double-click) instead of the plain
    /// selection, and a None anchor yields None here and
    /// passes every index. The Some("") 未分类 sentinel
    /// yields just the empty id, so folder-less indexes
    /// alone pass, exactly as the strict equality test
    /// read before. The set is a pure function of the
    /// anchor and the folder table, so the partition
    /// cache's key (the anchor plus folders_gen) already
    /// covers its invalidation — no key change. An anchor
    /// whose folder has left the table degrades to the
    /// singleton set: the strict behavior for that folder
    /// alone.
    fn index_selection_folder_set(
        &self,
        filter: &Option<String>,
    ) -> Option<std::collections::HashSet<String>> {
        let root = filter.as_ref()?;
        let mut set = std::collections::HashSet::new();
        set.insert(root.clone());
        if root.is_empty() {
            // 未分类: the sentinel names the folder-less
            // bucket only — top-level folders carry
            // parent_id "" too and are NOT its children.
            return Some(set);
        }
        let mut frontier = vec![root.clone()];
        while let Some(parent) = frontier.pop() {
            for f in self
                .folders
                .iter()
                .filter(|f| s(f, "scope") == "index" && s(f, "parent_id") == parent)
            {
                let id = s(f, "id");
                if set.insert(id.clone()) {
                    frontier.push(id);
                }
            }
        }
        Some(set)
    }

    /// Membership test against index_selection_folder_set
    /// (None = the 全部 selection, everything passes).
    fn index_selection_folder_ok(
        set: &Option<std::collections::HashSet<String>>,
        folder_id: &str,
    ) -> bool {
        match set {
            None => true,
            Some(set) => set.contains(folder_id),
        }
    }

    /// The overview partition's input key over the current
    /// tables and view state (see OverviewPartitionKey).
    fn overview_partition_key(
        &self,
        hist_open: &std::collections::HashSet<String>,
        filter: &Option<String>,
    ) -> OverviewPartitionKey {
        OverviewPartitionKey {
            indexes_gen: self.indexes_gen,
            folders_gen: self.folders_gen,
            controls: self.index.overview_controls.clone(),
            hist_open: hist_open.clone(),
            filter: filter.clone(),
        }
    }

    /// (Re)build the overview state's partition cache when
    /// its key has moved; a key hit leaves the cached
    /// partition untouched, so an unchanged frame — every
    /// frame of a drag in progress — pays no clone, no
    /// partition and no sort for the display order.
    fn fill_overview_partition(
        &self,
        ov: &mut OverviewState,
        filter: &Option<String>,
    ) {
        let key = self.overview_partition_key(&ov.hist_open, filter);
        if ov
            .partition_cache
            .as_ref()
            .is_some_and(|c| c.key == key)
        {
            return;
        }
        let folder_set = self.index_selection_folder_set(filter);
        let scoped_items: Vec<Value> = self
            .indexes
            .iter()
            .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
            .filter(|x| self.index.overview_controls.matches_scope(x))
            .cloned()
            .collect();
        let sections = index_controls::partition_overview_indexes(
            &scoped_items,
            &self.folders,
            &self.index.overview_controls,
            &ov.hist_open,
            &self.lang_priority_codes(),
            folder_set.as_ref(),
        );
        let order: Vec<String> = sections
            .iter()
            .flat_map(|sec| sec.cards.iter().map(|x| s(x, "id")))
            .collect();
        let main_pairs = index_controls::main_index_pairs(&self.folders);
        ov.partition_cache = Some(OverviewPartitionCache {
            key,
            sections,
            order,
            main_pairs,
        });
    }

    /// The #20 overview grid's display order (index ids):
    /// the same list index_overview builds for its
    /// Shift+click ranges — the folder sections' cards in
    /// render order; in the relationships face (#21)
    /// the filtered items in list
    /// order. The deck bar's wall export reads it to run a
    /// multi-selection in the order the user sees (user
    /// ruling 2026-12-02).
    pub(crate) fn index_overview_display_order(&self) -> Vec<String> {
        let filter = self.index.overview_filter.clone();
        // One filter semantics for both faces of the
        // index pages (subtree, see
        // index_selection_folder_set): the relationships
        // list below and the overview partition further
        // down read the same filter anchor, so they
        // must not disagree about what it covers.
        let folder_set = self.index_selection_folder_set(&filter);
        if self.index.overview_controls.relationships {
            return self
                .indexes
                .iter()
                .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
                .filter(|x| self.index.overview_controls.matches(x))
                .map(|x| s(x, "id"))
                .collect();
        }
        let hist_open = match self.index.stack.top() {
            IndexFrame::Overview(ov) => &ov.hist_open,
            _ => return Vec::new(),
        };
        // The overview's partition cache is this order's
        // single source when its key still holds (the fill
        // in index_overview is the only writer; a stale key
        // falls through to the direct computation below,
        // which is also the cold path before the overview's
        // first frame).
        if let IndexFrame::Overview(ov) = self.index.stack.top() {
            let key = self.overview_partition_key(hist_open, &filter);
            if let Some(cache) = &ov.partition_cache {
                if cache.key == key {
                    return cache.order.clone();
                }
            }
        }
        let scoped_items: Vec<Value> = self
            .indexes
            .iter()
            .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
            .filter(|x| self.index.overview_controls.matches_scope(x))
            .cloned()
            .collect();
        let sections = index_controls::partition_overview_indexes(
            &scoped_items,
            &self.folders,
            &self.index.overview_controls,
            hist_open,
            &self.lang_priority_codes(),
            folder_set.as_ref(),
        );
        sections
            .iter()
            .flat_map(|sec| sec.cards.iter().map(|x| s(x, "id")))
            .collect()
    }

    /// Landing of an overview index drag on a folder row
    /// (move-to-folder, user ruling 2026-12-02), consumed by
    /// the index scope's folder tree: file every dragged
    /// index into the target folder through the existing
    /// move_index_to_folder route — the very call #20.1's
    /// move dialog applies, one POST per index in drag
    /// order. The filing is a move: each index leaves its
    /// previous folder for the target. Indexes already
    /// filed there stay silent partners; when nothing
    /// actually moves the drop says nothing, exactly like a
    /// same-folder deck drop. A target that is no longer a
    /// folder of the index scope fails honestly and files
    /// nothing; a backend failure mid-batch stops the batch
    /// and reports its error after refreshing, so the wall
    /// shows the true post-state of the indexes that did
    /// move. A fully landed drop registers ONE batch undo
    /// entry (IndexFolderFiled: every moved index's previous
    /// folder), so Ctrl+Z files the whole batch back — the
    /// #20.1 move dialog registers the same way (user ruling
    /// 2026-12-02: index filing lines up with the deck /
    /// inbox / unit filings, which all register).
    pub(crate) fn index_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == "index")
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = self.index_folder_of(id);
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        let mut moved = 0usize;
        for (id, _) in &entries {
            match self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/folder"),
                Some(json!({ "folder_id": folder_id.clone() })),
            ) {
                Ok(_) => moved += 1,
                Err(e) => {
                    // The landed subset really moved: it
                    // registers for undo before the failure is
                    // reported, so Ctrl+Z can file back what
                    // the batch managed to land (merge-time
                    // fold-in: the filing lines up with the
                    // other surfaces even on a partial drop).
                    if moved > 0 {
                        let landed: Vec<(String, String)> =
                            entries[..moved].to_vec();
                        self.push_undo(
                            if moved == 1 {
                                tr("把索引移入文件夹").to_string()
                            } else {
                                craft_i18n::fmt(
                                    tr("把 {n} 份索引移入文件夹"),
                                    &[("n", &moved.to_string())],
                                )
                            },
                            UndoAction::IndexFolderFiled {
                                entries: landed,
                            },
                        );
                    }
                    self.refresh_all();
                    self.msg =
                        craft_i18n::fmt(tr("移动失败：{e}"), &[("e", &e)]);
                    return;
                }
            }
        }
        self.push_undo(
            if moved == 1 {
                tr("把索引移入文件夹").to_string()
            } else {
                craft_i18n::fmt(
                    tr("把 {n} 份索引移入文件夹"),
                    &[("n", &moved.to_string())],
                )
            },
            UndoAction::IndexFolderFiled { entries },
        );
        self.refresh_all();
        let name = s(&folder, "name");
        self.msg = if moved == 1 {
            craft_i18n::fmt(
                tr("已把索引移入文件夹「{folder}」"),
                &[("folder", &name)],
            )
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份索引移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }

    /// Index overview: folder-grouped standard cards + inline per-folder
    /// history toggle. No title bar tops this page (user ruling 2026-11-30:
    /// the page_title_bar that carried the overview title,
    /// folder scope and in-scope count was removed; the
    /// standard part itself stays for #7c's backbar).
    pub(super) fn index_overview(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        action: &mut Option<IndexDetailAction>,
    ) -> Option<String> {
        // Card drag housekeeping (the content wall's shape,
        // on the shared LongPressGate): the overview's ONE
        // press serves both drags this wall owns — the
        // in-wall reseat and the move-to-folder filing (user
        // ruling 2026-12-02: one press, the drop resolved by
        // target). The gate runs here; once armed it sets /
        // keeps warm the ONE payload, IndexFolderDrag: the
        // sidebar's index tree consumes it for the filing,
        // and the wall's own machinery reads it for the
        // abort discipline (Escape clears the payload at
        // pass start) and the cards' click suppression — the
        // reseat resolve itself works off the press state,
        // never the payload, so a second payload type for
        // the wall's internal reads was pure duplication
        // (it was set twice per frame and read back by the
        // same wall that set it). The press itself is
        // created after the scroll render, when this frame's
        // card rects exist; each consumer retires the press
        // it consumes (the folder tree during its render,
        // the resolve after the wall's), and the post-render
        // watch retires whatever is left when the gesture
        // ends, so a release nobody consumed is a cancel.
        enum IndexPressStep {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut ov.press {
            None => IndexPressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => IndexPressStep::Keep,
                LongPressStep::Cancel => IndexPressStep::Cancel,
                LongPressStep::Arm => IndexPressStep::Arm,
            },
        };
        match step {
            IndexPressStep::Cancel => ov.press = None,
            IndexPressStep::Arm => {
                if let Some(press) = &ov.press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        IndexFolderDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            IndexPressStep::Keep => {}
        }
        if let Some(press) = &ov.press {
            if press.gate.armed {
                // Keep the payload warm every frame, the
                // way dnd_drag_source does for its own drags.
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    IndexFolderDrag {
                        ids: press.ids.clone(),
                    },
                );
                // No ghost here: the wall resolve paints the
                // drag ghost after the render, over the cards
                // (same grip, same inks, clamped to the wall);
                // a second painting from the housekeeping was
                // covered by the cards or clipped everywhere
                // else — pure duplication.
            }
        }
        // Escape aborts a drag at the plugin level (the
        // payload is cleared at pass start): mirror that
        // in the press state so the ghost disappears too.
        if matches!(&ov.press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            ov.press = None;
        }
        // Per-frame content rects for the blank-click hit
        // test: the card renderer and the section headers
        // push theirs below.
        ov.card_rects.clear();
        ov.drag_rects.clear();
        ov.block_rects.clear();
        // One-shot scroll intent from a sidebar folder
        // click (dual-state tree, user ruling 2026-12-04):
        // taken here, spent inside the scroll area below —
        // on the section the click named, or at the top
        // for the 全部 row. A frame on the relationships
        // face retires it unspent (that face has no folder
        // sections to land on).
        let overview_scroll = self.index.overview_scroll.take();
        let filter = self.index.overview_filter.clone();
        let folder_set = self.index_selection_folder_set(&filter);
        // No leading spacers (top-height unification, user
        // ruling 2026-11-28): the overview's first section head
        // follows the frame top directly — the two add_spaces
        // that stood here ate the ix frame's tightened 12pt
        // top and then some.
        if self.deep_source == Some(Page::Home) {
            ui.horizontal(|ui| {
                if text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0) {
                    self.deep_source = None;
                    self.page = Page::Home;
                }
            });
            ui.add_space(6.0);
        }
        // Line E: entry into the canonical (new-foundation) index
        // surface. The legacy wall below stays untouched until
        // phase 6 removes it.
        ui.horizontal(|ui| {
            if text_action(ui, "索引（新基座）", palette_color(ACCENT_DEEP), 13.0) {
                self.index.canonical_workspace = true;
                self.index.canonical_history = None;
                self.index.canonical_pins_open = false;
            }
        });
        ui.add_space(6.0);
        if self.index.overview_controls.relationships {
            let items: Vec<Value> = self
                .indexes
                .iter()
                .filter(|x| Self::index_selection_folder_ok(&folder_set, &s(x, "folder_id")))
                .filter(|x| self.index.overview_controls.matches(x))
                .cloned()
                .collect();
            if items.is_empty() {
                ov.selected = None;
                ov.multi.clear();
                ui.label(egui::RichText::new(tr("当前筛选下没有索引")).color(palette_color(TEXT_WEAK)));
                return None;
            }
            self.index_overview_relationships(ui, ov, &items, action);
            return None;
        }
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        // The display partition comes from the overview's
        // cache (see OverviewPartitionCache): while its key
        // holds, this frame reuses the partition verbatim —
        // no clone of the index table, no repartition, no
        // sort. The cache is taken out for the render (the
        // render borrows the state mutably throughout) and
        // restored at the end; a history toggle flipped
        // mid-render changes the key, so the restored entry
        // simply misses on the next frame, exactly when the
        // pre-cache code would have recomputed too.
        self.fill_overview_partition(ov, &filter);
        let cache = ov
            .partition_cache
            .take()
            .expect("partition cache filled above");
        if cache.sections.is_empty() {
            ov.partition_cache = Some(cache);
            ov.selected = None;
            ov.multi.clear();
            ui.label(egui::RichText::new(tr("当前筛选下没有索引")).color(palette_color(TEXT_WEAK)));
            return None;
        }
        let active_only = self.index.overview_controls.is_active_only();
        // Display order for Shift+click ranges: the
        // sections' cards in render order — the
        // partition's own order.
        let order: &[String] = &cache.order;
        let sections = &cache.sections;
        let main_pairs = &cache.main_pairs;
        // Row virtualization (the content wall's FLOW
        // discipline, on this wall's constant row height):
        // at FLOW_VIRTUALIZE_MIN cards or more, a card row
        // whose rect misses the visible band — the scroll
        // viewport widened by one screenful above and below
        // — is one equal-height spacer instead of built
        // cards. A spacer row registers no card geometry:
        // its cards cannot be pressed and no seam target
        // reads them, exactly as on the content wall.
        // Anything not yet measured builds for real, so the
        // first frames render exactly like the plain wall;
        // below the threshold the wall takes the plain path.
        let total_cards: usize = sections
            .iter()
            .map(|sec| sec.cards.len())
            .sum::<usize>();
        let virt = total_cards >= FLOW_VIRTUALIZE_MIN;
        let mut open = None;
        // The empty-folder placeholder's button intents,
        // collected during the section render and spent
        // after it (below): the actions navigate away or
        // open the system file picker, neither of which
        // belongs inside the scroll render.
        let mut empty_new: Option<String> = None;
        let mut empty_import: Option<String> = None;
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink (the fork egui default
            // is [true, true]): for a vertical-only area the
            // DISABLED axis follows the content's width, so a
            // wall whose widest row is two cards wide parks
            // its floating bar at that row's right edge —
            // mid-content — instead of at the content box's
            // edge the reserve below computes for (#20 scroll
            // fix, 2026-12-04). The #30 wall never showed it:
            // its folder rules allocate the full width in
            // every block, pinning the content's minimum width
            // to the box. This wall's rows are only as wide as
            // their cards, so pin the width to the available
            // box here; the vertical axis keeps its
            // shrink-to-content behaviour.
            .auto_shrink([false, true])
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to this wall
            // 2026-12-02): the floating scroll bar allocates
            // no layout width and paints over the content's
            // right edge, so this 10pt right content margin
            // parks the bar in the gap the overview mount's
            // narrowed frame margin leaves (12 + 10 = the
            // page's 22px right line). The grid's right edge
            // stays on that line, bar or no bar, and the
            // content width — hence the card math and the
            // virtualization calibration — is exactly what
            // it was at the full 22 margin.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
            if matches!(overview_scroll, Some(None)) {
                ui.scroll_to_cursor(Some(egui::Align::TOP));
            }
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            let avail = ui.available_width();
            // The wall's horizontal extent, for the folder
            // sections' block regions (the drag machine's
            // block fallback spans the wall, as the content
            // wall's folder blocks span its flow).
            let wall_clip = ui.clip_rect();
            // The virtualization band: the visible band of
            // the scroll viewport, widened by one screenful
            // above and below (the content wall's band).
            let band = egui::Rect::from_min_max(
                egui::pos2(wall_clip.min.x, wall_clip.min.y - wall_clip.height()),
                egui::pos2(wall_clip.max.x, wall_clip.max.y + wall_clip.height()),
            );
            if (ov.row_h_ppp - ui.ctx().pixels_per_point()).abs() > 0.001 {
                ov.row_h_cal.clear();
                ov.row_h_ppp = ui.ctx().pixels_per_point();
            }
            // The vertical layout's trailing spacing after
            // each row widget: a built row's cursor advance
            // is its height plus this, which is how the row
            // height is measured for the spacers.
            let row_gap = ui.spacing().item_spacing.y;
            // Column count follows the #211 standard (user
            // ruling 2026-11-30: the #6 and #7 card widths take
            // #211 as the standard): the divisor is
            // showroom_columns' 280 minimum plus the 12 gap, so
            // the count is the #211 count, and with the ring
            // back-out below the PAINTED minimum is 280 -- the
            // width a #211 tile allocates outright.
            let per_row = ((avail + 12.0) / 292.0).floor().max(1.0);
            let per_row_n = (per_row as usize).max(1);
            // A painted wall card is its content width plus
            // the flush frame's 2×1.5 stroke ring (egui
            // Frame::widget_rect), so the content width backs
            // the ring out in full: per_row painted cards plus
            // the 12px gaps between them then total avail, and
            // the grid's right edge lands on the content
            // box's right edge (user ruling 2026-11-30).
            let card_w = ((avail + 12.0) / per_row - 15.0).floor().max(3.0);
            let cover_h = card_w * 9.0 / 16.0;
            let card_h = cover_h + CARD_BODY_H;
            for (idx_sec, sec) in sections.iter().enumerate() {
                if idx_sec > 0 {
                    // 8 here plus the 4 after each block
                    // totals the #30 wall's 12px block gap.
                    ui.add_space(8.0);
                }
                // The shared group header (user ruling
                // 2026-12-05: every wall's group headers
                // take the #30 form — the folder's
                // ancestor-chain label, its note beside
                // it, the full-width rule; the old
                // 「· N 份」 count goes with the old form).
                // The pseudo sections paint theirs too:
                // the folder-less bucket (「根目录」) and
                // a bucket whose folder is gone
                // (「未分类」) are filing buckets
                // alongside the real folders, not a
                // header-less tail (user ruling
                // 2026-12-05). The history fold chip is
                // a functional control, not part of the
                // header form: it rides in the header
                // row through the extra slot.
                let mut hist_chip = |ui: &mut egui::Ui| {
                    if active_only && sec.history_count > 0 {
                        let expanded = ov.hist_open.contains(&sec.key);
                        let label = if expanded {
                            format!("历史（{}）· 收起", sec.history_count)
                        } else {
                            format!("历史（{}）", sec.history_count)
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(label)
                                        .size(11.5)
                                        .color(palette_color(if expanded {
                                            ACCENT_DEEP
                                        } else {
                                            TEXT_WEAK
                                        })),
                                )
                                .fill(if expanded {
                                    CHIP_BLUE_BG
                                } else {
                                    palette_color(CHIP_GRAY_BG)
                                })
                                .corner_radius(4),
                            )
                            .clicked()
                        {
                            if expanded {
                                ov.hist_open.remove(&sec.key);
                            } else {
                                ov.hist_open.insert(sec.key.clone());
                            }
                        }
                    }
                };
                let sec_hdr = group_header(
                    ui,
                    &sec.label,
                    sec.note.as_deref(),
                    sec.depth,
                    |ui| hist_chip(ui),
                );
                ov.card_rects.push(sec_hdr);
                // The click's scroll landing (see the take
                // at the top): the section whose folder the
                // sidebar click named — the folder-less
                // bucket's section answers to the 未分类
                // sentinel. Section headers always build
                // (only card rows virtualize), so the rect
                // is real even in a long wall.
                if let Some(Some(want)) = &overview_scroll {
                    let hit = if want.is_empty() {
                        sec.key == "__root__"
                    } else {
                        sec.key == *want
                    };
                    if hit {
                        ui.scroll_to_rect(sec_hdr, Some(egui::Align::TOP));
                    }
                }
                let drag_mark = ov.drag_rects.len();
                // The section's grid bottom over built AND
                // spacer rows alike (a spacer row's bottom is
                // its top plus the calibrated height), so the
                // block region below spans the whole grid
                // even where virtualization skipped the cards.
                let mut grid_bottom = sec_hdr.bottom();
                // An empty real folder's placeholder (user
                // ruling 2026-12-05, the #30 form — the
                // content wall's empty-folder frame): a
                // one-card frame in the first card slot
                // under the group header, carrying the two
                // create entries for THIS folder — 新建索引
                // starts the create pick homed here, 导入
                // PPT runs the picker import whose built
                // index files here. Only the standing
                // grouped wall shows it: never under a
                // filter anchor, never for the pseudo
                // buckets (「根目录」 is the key check; a
                // dangling-folder bucket can never reach
                // the counts below — a bucketed section
                // whose items all filtered out is dropped
                // by the partition, and an all-history one
                // carries its history count), and only when
                // the folder holds no index at all. The
                // frame is not a card: it registers no drag
                // geometry and no display-order seat; its
                // rect joins card_rects only so a press on
                // it never reads as a blank click.
                if filter.is_none()
                    && sec.key != "__root__"
                    && sec.cards.is_empty()
                    && sec.active_count == 0
                    && sec.history_count == 0
                {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(card_w, card_h),
                        egui::Sense::hover(),
                    );
                    ov.card_rects.push(rect);
                    ui.painter().rect_stroke(
                        rect,
                        6.0,
                        egui::Stroke::new(1.0, palette_color(CARD_BORDER)),
                        egui::StrokeKind::Middle,
                    );
                    let mut want_new = false;
                    let mut want_import = false;
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(rect),
                        |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space((rect.height() - 28.0) / 2.0);
                                // Both button widths are
                                // measured up front to centre
                                // the pair (the #30
                                // placeholder's doctrine): a
                                // plain horizontal row inside a
                                // centred column spans the full
                                // width and lays out from the
                                // left edge, so an unmeasured
                                // row leaves the pair sitting
                                // left (user report 2026-12-05).
                                // A button's width is its 12.5
                                // label plus the style's button
                                // padding (10.0 a side).
                                let new_label = tr("新建索引");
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
                                    ui.add_space((w - new_w - 8.0 - import_w).max(0.0) / 2.0);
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
                    // The button scope must not size this
                    // block (the #30 placeholder's lesson,
                    // its collapsed-placeholder bug): the
                    // scope's placer advance would pull the
                    // cursor back up into the frame, so
                    // re-assert the frame's own advance —
                    // the placeholder occupies exactly one
                    // card height in the flow.
                    ui.advance_cursor_after_rect(rect);
                    if want_new {
                        empty_new = Some(sec.key.clone());
                    }
                    if want_import {
                        empty_import = Some(sec.key.clone());
                    }
                    grid_bottom = grid_bottom.max(rect.bottom());
                }
                for row in sec.cards.chunks(per_row_n) {
                    let top = ui.cursor().min.y;
                    let known_h = ov.row_h_cal.get(&card_h.to_bits()).copied();
                    let spacer = virt && known_h.is_some_and(|h| {
                        !band.intersects(egui::Rect::from_min_size(
                            egui::pos2(band.min.x, top),
                            egui::vec2(band.width(), h),
                        ))
                    });
                    if spacer {
                        let h = known_h.expect("spacer implies a measured height");
                        ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), h),
                            egui::Sense::hover(),
                        );
                        grid_bottom = grid_bottom.max(top + h);
                    } else {
                        ui.horizontal_top(|ui| {
                            for x in row {
                                if let Some(hit) = self.render_index_overview_card(
                                    ui,
                                    ov,
                                    x,
                                    card_w,
                                    card_h,
                                    order,
                                    &my_name,
                                    main_pairs,
                                ) {
                                    open = Some(hit);
                                }
                            }
                        });
                        // Calibrate this card height from the
                        // built row's advance (its height plus
                        // the layout's trailing spacing).
                        let measured = ui.cursor().min.y - top - row_gap;
                        if measured > 0.0 {
                            ov.row_h_cal.insert(card_h.to_bits(), measured);
                            grid_bottom = grid_bottom.max(top + measured);
                        }
                    }
                }
                // The section's block region for the drag
                // machine: from the header's top to the
                // section's last card bottom (the header's
                // own bottom when the section shows no
                // cards), spanning the wall.
                let sec_folder: Option<String> = if sec.key == "__root__" {
                    None
                } else {
                    Some(sec.key.clone())
                };
                let mut block_bottom = grid_bottom;
                for (_, _, r) in &ov.drag_rects[drag_mark..] {
                    block_bottom = block_bottom.max(r.bottom());
                }
                ov.block_rects.push((
                    sec_folder,
                    egui::Rect::from_min_max(
                        egui::pos2(wall_clip.left(), sec_hdr.top()),
                        egui::pos2(wall_clip.right(), block_bottom),
                    ),
                ));
                ui.add_space(4.0);
            }
            // Blank click clears the selection (the
            // shared wall model).
            if blank_click_clear(ui, &ov.card_rects) {
                ov.selected = None;
                ov.multi.clear();
            }
        });
        // A fresh primary press on a card starts the
        // overview drag's long-press watch (the gate
        // housekeeping at this function's top arms it).
        // Created here, after the render, because this wall
        // collects its card geometry centrally into
        // drag_rects — the press must name a real-built card,
        // the same reason the content wall creates its press
        // against real-built cards only. A press while
        // another is live, or while a pick is running, never
        // starts.
        if ov.press.is_none()
            && self.pick.is_none()
            && ui.input(|i| i.pointer.primary_pressed())
        {
            let pos = ui.input(|i| i.pointer.interact_pos());
            if let Some(pos) = pos {
                if let Some((pid, pfolder, prect)) = ov
                    .drag_rects
                    .iter()
                    .find(|(_, _, r)| r.contains(pos))
                    .map(|(id, f, r)| (id.clone(), f.clone(), *r))
                {
                    // The dragged set: the wall's effective
                    // selection when the pressed card belongs
                    // to it, else the pressed card alone — in
                    // display order, and restricted to the
                    // pressed card's home folder group: seats
                    // exist only inside a folder partition, so
                    // members homed elsewhere do not travel
                    // (their move is a rehome, another
                    // gesture's business).
                    let targets = ov.targets();
                    let ids: Vec<String> = if targets.iter().any(|t| t == &pid) {
                        order
                            .iter()
                            .filter(|id| {
                                targets.contains(id)
                                    && self.index_home_folder(id) == pfolder
                            })
                            .cloned()
                            .collect()
                    } else {
                        vec![pid.clone()]
                    };
                    if !ids.is_empty() {
                        let title = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == pid)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        let now = ui.input(|i| i.time);
                        ov.press = Some(IndexPress {
                            ids,
                            title,
                            folder: pfolder,
                            gate: LongPressGate::start(now, pos),
                            grab: pos - prect.min,
                            size: prect.size(),
                        });
                    }
                }
            }
        }
        self.index_overview_drag_resolve(ui, ov, order);
        // The press watch ends with the gesture.
        if !ui.input(|i| i.pointer.primary_down()) {
            ov.press = None;
        }
        // The partition cache goes back for the next frame
        // (and for the deck bar's display-order read below
        // this render in the same frame).
        ov.partition_cache = Some(cache);
        // The empty-folder placeholder's buttons, spent now
        // that the render is done. 新建索引 stands the
        // sidebar in the clicked folder first — the standing
        // folder IS the create's home in act_new_index's
        // capture — and 导入 PPT runs the index-landing
        // picker import for it. Either supersedes a card
        // open collected this frame: one click cannot
        // honestly produce both.
        if let Some(fid) = empty_new {
            self.index.overview_folder = Some(fid);
            self.act_new_index();
            return None;
        }
        if let Some(fid) = empty_import {
            self.act_import_ppt_for_index(fid);
            return None;
        }
        open
    }

    /// An index's home folder group for the overview drag:
    /// its folder_id verbatim — None for the folder-less root
    /// group (the partition's own grouping: a dangling
    /// folder_id is its own group there, and it is here too).
    pub(super) fn index_home_folder(&self, id: &str) -> Option<String> {
        let f = self
            .indexes
            .iter()
            .find(|x| s(x, "id") == id)
            .map(|x| s(x, "folder_id"))
            .unwrap_or_default();
        if f.is_empty() {
            None
        } else {
            Some(f)
        }
    }

    /// The overview drag's drop resolution, run after the
    /// overview render with this frame's card geometry — the
    /// content wall's card_drag_resolve shape, on the shared
    /// drag machine: the seam target and its painting are
    /// drag::drag_seam_target / drag::paint_drag_seam (the
    /// very functions #30's resolve calls), the ghost is
    /// drag::paint_drag_ghost over drag::drag_ghost_rect.
    /// The one local difference is the landing: the seat is
    /// restricted to the pressed card's home folder group (a
    /// reseat never rehomes — cross-folder travel is the
    /// folder tree's drag), and the drop calls the indexes'
    /// reseat route instead of the units' move.
    pub(super) fn index_overview_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        ov: &mut OverviewState,
        order: &[String],
    ) {
        let Some(press) = ov.press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        let Some(pos) = pos else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        let target = drag_seam_target(
            &ov.drag_rects,
            &ov.block_rects,
            pos,
            Some(&press.folder),
        );
        // Seam feedback, in the folder drag's language: a
        // 2pt accent line in the gap at the seat.
        if let Some((folder, before)) = &target {
            paint_drag_seam(ui.painter(), &ov.drag_rects, &[], clip, folder, before);
        }
        // The ghost, painted last so it floats over the
        // wall — a multi-card drag says how many cards are
        // travelling.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if ui.input(|i| i.pointer.any_released()) {
            if let Some((_, before)) = target {
                self.index_drag_reorder(press.ids.clone(), press.folder.clone(), before, order);
            }
        }
    }

    /// Perform an overview drag's reseat: the batch seats in
    /// front of `before` inside its home folder group (None
    /// appends to the group) — card_drag_move's shape, on the
    /// indexes' reseat route. The undo snapshot discipline is
    /// MoveUnits': the reseat renumbers the whole group's
    /// seats, so the pre-image is every index's seat, taken
    /// before the call, with the post-image as the undo's
    /// guard.
    pub(super) fn index_drag_reorder(
        &mut self,
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
        order: &[String],
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        // Already exactly there? Simulate the drop on the
        // group's display order and compare (card_drag_move's
        // no-op gate: a drop that changes nothing makes no
        // call and leaves no undo entry).
        {
            let group: Vec<String> = order
                .iter()
                .filter(|id| self.index_home_folder(id) == folder)
                .cloned()
                .collect();
            let mut next: Vec<String> =
                group.iter().filter(|id| !ids.contains(id)).cloned().collect();
            let at = match &before {
                Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
                None => next.len(),
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == group {
                return;
            }
        }
        if !self.need_identity_local("重排索引") {
            return;
        }
        // Undo snapshot (Ctrl+Z): the reseat renumbers the
        // whole group's seats, so the pre-image is every
        // index's seat, taken before the call.
        let undo_positions = self
            .local
            .as_ref()
            .map(|l| l.undo_snapshot_index_positions());
        let moved = ids.len();
        match self.call_work(
            "POST",
            "/v1/indexes/reorder",
            Some(json!({
                "ids": ids,
                "before_id": before,
            })),
        ) {
            Ok(_) => {
                let n = moved.to_string();
                self.msg = if moved == 1 {
                    tr("已重排索引").to_string()
                } else {
                    craft_i18n::fmt(tr("已重排 {n} 个索引"), &[("n", n.as_str())])
                };
                if let Some(positions) = undo_positions {
                    // Post-image (multi-open §4.5): every
                    // index's seat with the reseat in effect —
                    // the undo entry's guard image, so the
                    // restore can refuse when another window
                    // reseats in between.
                    let post = self
                        .local
                        .as_ref()
                        .map(|l| l.undo_snapshot_index_positions())
                        .unwrap_or_default();
                    let label = if moved == 1 {
                        tr("重排索引").to_string()
                    } else {
                        craft_i18n::fmt(tr("重排 {n} 个索引"), &[("n", n.as_str())])
                    };
                    self.push_undo(label, UndoAction::MoveIndexes { positions, post });
                }
                self.changed(Change::Indexes);
            }
            Err(e) => {
                self.msg = craft_i18n::fmt(tr("重排失败：{e}"), &[("e", e.as_str())]);
            }
        }
    }

}
