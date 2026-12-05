//! 索引选页流：选页条、版本选页、新建索引选页与插入序入口（自 index.rs 纯搬移）。

use super::*;

impl App {
    /// 选页 on an index entry: jump to the content page in pick mode,
    /// with the entry's block opened (§3.10 scenario 44). The
    /// entry's version policy travels into the opened detail
    /// (audit R1): the #101 header's policy segment describes
    /// THIS entry's hold on the block, so entering through a
    /// different entry of the same block re-reads that entry's
    /// policy — the states never bleed into each other.
    pub(crate) fn start_pick_pages(&mut self, pos: usize, re: &Value, sel: Vec<bool>) {
        let entry = re.get("entry").cloned().unwrap_or(json!({}));
        let resolved = re.get("resolved").cloned().unwrap_or(Value::Null);
        let policy = entry_policy_view(&entry, &resolved);
        let unit_id = s(&entry, "unit_id");
        self.pick = Some(PickState::Pages {
            index_name: self.current_index_name(),
            entry_pos: pos,
            unit_id: unit_id.clone(),
            unit_name: re
                .get("unit_name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            version_id: s(&resolved, "id"),
            sel,
        });
        if let Some(item) = self
            .units
            .iter()
            .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == unit_id)
        {
            let unit = item.get("unit").cloned().unwrap_or(json!({}));
            let fid = s(&unit, "folder_id");
            self.content.folder_filter = if fid.is_empty() { None } else { Some(fid) };
        }
        self.page = Page::Content;
        self.open_unit_detail(&unit_id);
        // Stamp the entry policy onto the freshly opened frame
        // (open_unit_detail may have refused — a lazy wrapper or
        // a mid-import page — in which case there is no frame to
        // stamp and nothing to show).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                st.entry_policy = Some(policy);
            }
        }
    }

    /// The context bar shown on the content page while a pick mode
    /// (pages / insert) is active.
    pub(crate) fn pick_bar(&mut self, ui: &mut egui::Ui) {
        // The 更换版本 session's bar (user ruling 2026-12-04
        // 23:20): while an entry's module #31 stands open for
        // the swap, the bar is the session's own and nothing
        // else renders here. (A swap session and a pick never
        // stand together — both are entered from the index
        // detail, which only one flow can leave at a time.)
        if self.version_swap.is_some() {
            self.version_swap_bar(ui);
            return;
        }
        let Some(pick) = self.pick.clone() else {
            return;
        };
        // The version-dive's bar (user ruling 2026-12-02):
        // while a block's #31 is open for the Insert /
        // CreateIndex pick, the bar is the dive's own — 确定
        // records the version the detail points at and
        // returns to the wall pick, 取消 / Esc returns
        // recording nothing (an earlier confirmed choice for
        // the block stands). A target whose frame has
        // already closed (the back button pops the detail
        // without asking the bar) is stale: drop it and
        // render the pick's own bar below.
        if self.pick_version_for.is_some() && self.pick_version_target().is_none() {
            self.pick_version_for = None;
        }
        if self.pick_version_target().is_some() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.cancel_pick_version();
                return;
            }
            let name = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    s(&st.detail.get("unit").cloned().unwrap_or(json!({})), "name")
                }
                _ => String::new(),
            };
            let mut confirm_ver = false;
            let mut cancel_ver = false;
            egui::Frame::NONE
                .fill(palette_color(CHIP_BLUE_BG))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("为「{name}」选择版本"),
                                &[("name", name.as_str())],
                            ))
                            .strong()
                            .size(13.0),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button("取消").clicked() {
                                    cancel_ver = true;
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(tr("确定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    confirm_ver = true;
                                }
                            },
                        );
                    });
                });
            ui.add_space(10.0);
            if confirm_ver {
                self.confirm_pick_version();
            } else if cancel_ver {
                self.cancel_pick_version();
            }
            return;
        }
        // The create pick's Esc (user ruling 2026-12-02):
        // cancel the whole flow back to #20, nothing created.
        // The face consumes the key here, in its own render
        // pass (the Bind pick's discipline — the app-level
        // back key stands down via esc_interaction_active).
        // While the name dialog is open the key is the
        // dialog's own (its Modal settles it), so the bar
        // consumes only when no dialog is up.
        if matches!(pick, PickState::CreateIndex { .. })
            && self.create_index_dialog.is_none()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.cancel_pick();
            return;
        }
        // The Insert pick's Esc (user report 2026-12-04:
        // Esc was dead in this pick — no face consumed it,
        // and the app-level back key reads the wall's back
        // label, which is None at the wall root, so the key
        // silently did nothing while the bar's 取消 button
        // worked). The same cancel the bar's button runs:
        // back to the index detail, the entry set untouched
        // — consumed here in the bar's own pass, the
        // CreateIndex discipline above, with the app-level
        // back key standing down for the live pick
        // (esc_interaction_active). The one overlay this
        // pick can raise is the insert-order overlay; while
        // it is up the overlay stack owns the frame's keys,
        // so the bar consumes only when no overlay is open.
        // The version dive's Esc is settled above, before
        // this arm can see the key.
        if matches!(pick, PickState::Insert { .. })
            && self.overlays.is_empty()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.cancel_pick();
            return;
        }
        // The swap pick's Esc (user ruling 2026-12-04
        // 23:24): at the wall it cancels the whole swap back
        // to the index detail, the entry untouched — the
        // Insert discipline above, consumed here in the
        // bar's own pass with the app-level back key standing
        // down (esc_interaction_active). Inside the version
        // dive the key is already settled at the top of this
        // fn (the dive's own cancel steps back to the wall,
        // the session alive) — the layering the spec rules:
        // #31 Esc → #30 pick, #30 Esc → cancel.
        if matches!(pick, PickState::SwapModule { .. })
            && self.overlays.is_empty()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.cancel_pick();
            return;
        }
        // The Bind session's Esc inside a #31 frame (the
        // 2026-12-03 layering, completed on the same
        // 2026-12-04 report's sweep): the wall face
        // consumes its own Esc (content_wall), but inside
        // a unit frame no face consumed the key while the
        // app-level back key stands down for the whole
        // session — Esc was dead in #31 too. The bar rides
        // both mounts, so the arm keys on the frame: on a
        // unit frame the press steps the session back one
        // level (bind_pick_escape — deck view, dive frame,
        // then the session cancel), exactly the back
        // button's layering on this page; on the wall the
        // wall's own consumer keeps the key.
        if matches!(pick, PickState::Bind { .. })
            && matches!(self.content.stack.top(), ContentFrame::Unit(_))
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.bind_pick_escape();
            return;
        }
        let is_bind = matches!(pick, PickState::Bind { .. });
        let mut confirm = false;
        let mut insert = false;
        let mut order = false;
        let mut cancel = false;
        let mut bind_confirm = false;
        let mut create_open = false;
        let mut swap_confirm = false;
        egui::Frame::NONE
            .fill(palette_color(CHIP_BLUE_BG))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    match &pick {
                        PickState::Pages { index_name, unit_name, .. } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "为索引「{index_name}」选页 · {unit_name}"
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::Insert {
                            index_name,
                            at,
                            selected,
                            replace,
                            ..
                        } => {
                            ui.label(
                                egui::RichText::new(match replace {
                                    Some(_) => format!(
                                        "为索引「{index_name}」重选页面 · 已选 {} 项",
                                        selected.len()
                                    ),
                                    None => format!(
                                        "为索引「{index_name}」插入条目 · 已选 {} 项 · 插入到第 {at} 条之后",
                                        selected.len()
                                    ),
                                })
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::SwapModule {
                            index_name,
                            entry_pos,
                            ..
                        } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "为索引「{index_name}」更换模块 · 将替换第 {} 条",
                                    entry_pos + 1
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::CreateIndex {
                            anchor, selected, ..
                        } => {
                            // The effective-set rule, counted the
                            // way the wall renders it (the Bind
                            // arm's counting): the multi set when
                            // it holds anything, else the anchor.
                            let n = if selected.is_empty() {
                                usize::from(anchor.is_some())
                            } else {
                                selected.len()
                            };
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("新建索引 · 选模块 · 已选 {n} 个"),
                                    &[("n", n.to_string().as_str())],
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                        PickState::Bind {
                            light,
                            anchor,
                            selected,
                            blocks,
                            ..
                        } => {
                            // The unified bind session's bar
                            // (user ruling 2026-12-03): the
                            // anchor page it binds for, and the
                            // take so far — the page picks'
                            // effective set (the multi set when
                            // it holds anything, else the anchor
                            // alone) plus the whole blocks taken
                            // on the wall, one count.
                            let n = (if selected.is_empty() {
                                usize::from(anchor.is_some())
                            } else {
                                selected.len()
                            }) + blocks.len();
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("为第 {page} 页绑定 · 已选 {n} 项"),
                                    &[
                                        ("page", (light.slot + 1).to_string().as_str()),
                                        ("n", n.to_string().as_str()),
                                    ],
                                ))
                                .strong()
                                .size(13.0),
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                        match &pick {
                            PickState::Pages { sel, .. } => {
                                if ui
                                    .add_enabled(
                                        sel.iter().any(|b| *b),
                                        egui::Button::new(
                                            egui::RichText::new("确认选页")
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    confirm = true;
                                }
                            }
                            PickState::Insert {
                                selected, replace, ..
                            } => {
                                let enabled = !selected.is_empty();
                                if ui
                                    .add_enabled(
                                        enabled,
                                        egui::Button::new(
                                            egui::RichText::new(if replace.is_some() {
                                                "确认替换"
                                            } else {
                                                "插入"
                                            })
                                            .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    insert = true;
                                }
                                if ui.add_enabled(enabled, egui::Button::new("调整顺序")).clicked() {
                                    order = true;
                                }
                            }
                            PickState::SwapModule { .. } => {
                                // 确定 alone on the right (user
                                // ruling 2026-12-04 23:24): no
                                // 调整顺序 in this mode — the
                                // swap takes exactly one module,
                                // there is no order to adjust.
                                // Always live: the radio seed
                                // guarantees a selection (the
                                // home module at worst, whose
                                // confirm is a no-op exit).
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(tr("确定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    swap_confirm = true;
                                }
                            }
                            PickState::Bind {
                                anchor,
                                selected,
                                blocks,
                                ..
                            } => {
                                // The session's take, counted the
                                // way the faces render it: the
                                // page picks' effective set plus
                                // the whole blocks taken on the
                                // wall.
                                let n = (if selected.is_empty() {
                                    usize::from(anchor.is_some())
                                } else {
                                    selected.len()
                                }) + blocks.len();
                                if ui
                                    .add_enabled(
                                        n > 0,
                                        egui::Button::new(
                                            egui::RichText::new(tr("确认绑定"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    bind_confirm = true;
                                }
                            }
                            PickState::CreateIndex {
                                anchor, selected, ..
                            } => {
                                let n = if selected.is_empty() {
                                    usize::from(anchor.is_some())
                                } else {
                                    selected.len()
                                };
                                if ui
                                    .add_enabled(
                                        n > 0,
                                        egui::Button::new(
                                            egui::RichText::new(tr("创建索引"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    create_open = true;
                                }
                            }
                        }
                    });
                });
            });
        ui.add_space(10.0);
        if is_bind {
            // The Bind pick settles through its own pair: both
            // exits return to the stashed #105 light, confirm
            // after writing the bindings (content_drawer.rs).
            if cancel {
                self.cancel_bind_pick();
            } else if bind_confirm {
                self.confirm_bind_pick();
            }
        } else if create_open {
            self.open_create_index_dialog();
        } else if swap_confirm {
            self.confirm_swap_module();
        } else if cancel {
            self.cancel_pick();
        } else if insert {
            self.confirm_insert_pick();
        } else if order {
            self.open_insert_order();
        } else if confirm {
            self.confirm_pick_pages();
        }
    }

    /// Page entity ids of a version, in reference order, from the
    /// data the client already holds: the open unit detail's
    /// version lists first, then the index detail's. Empty when
    /// the version is not loaded anywhere.
    pub(super) fn version_page_ids(&self, version_id: &str) -> Vec<String> {
        fn ids_of(versions: &[Value], version_id: &str) -> Option<Vec<String>> {
            let v = versions.iter().find(|v| s(v, "id") == version_id)?;
            let pages = v.get("pages")?.as_array()?;
            Some(
                pages
                    .iter()
                    .map(|p| p.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string())
                    .collect(),
            )
        }
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if let Some(rends) = st.detail.get("renditions").and_then(|r| r.as_array()) {
                for r in rends {
                    if let Some(vs) = r.get("versions").and_then(|v| v.as_array()) {
                        if let Some(ids) = ids_of(vs, version_id) {
                            return ids;
                        }
                    }
                }
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top() {
            for vs in d.unit_versions.values() {
                if let Some(ids) = ids_of(vs, version_id) {
                    return ids;
                }
            }
        }
        Vec::new()
    }

    pub(super) fn cancel_pick(&mut self) {
        self.pick = None;
        self.pick_version_for = None;
        self.pick_click_snap = None;
        self.close_unit_detail();
        self.page = Page::Index;
    }

    pub(super) fn confirm_pick_pages(&mut self) {
        let Some(PickState::Pages {
            entry_pos,
            sel,
            version_id,
            ..
        }) = self.pick.clone()
        else {
            return;
        };
        let chosen: Vec<usize> = sel
            .iter()
            .enumerate()
            .filter(|(_, b)| **b)
            .map(|(n, _)| n)
            .collect();
        if chosen.is_empty() {
            self.msg = "至少选一页".into();
            return;
        }
        let mut es = self.current_entries();
        if entry_pos >= es.len() {
            self.msg = "条目已变化，请重新选页".into();
            self.pick = None;
            return;
        }
        if chosen.len() == sel.len() {
            es[entry_pos]["excerpt_slots"] = Value::Null;
        } else {
            // Excerpts address pages by entity id (the version's
            // reference sequence), so a later insert/delete in the
            // block can no longer shift what the excerpt means.
            let page_ids = self.version_page_ids(&version_id);
            if page_ids.len() == sel.len() && page_ids.iter().all(|id| !id.is_empty()) {
                es[entry_pos]["excerpt_slots"] = json!(chosen
                    .iter()
                    .map(|n| page_ids[*n].clone())
                    .collect::<Vec<_>>());
            } else {
                es[entry_pos]["excerpt_slots"] =
                    json!(chosen.iter().map(|n| n.to_string()).collect::<Vec<_>>());
            }
        }
        self.pick = None;
        self.close_unit_detail();
        self.page = Page::Index;
        self.commit_entries(es, "摘录选页");
    }

    pub(super) fn insert_pick_for_item(&self, item: &Value) -> Option<InsertPick> {
        let unit = item.get("unit").cloned().unwrap_or(json!({}));
        let unit_id = s(&unit, "id");
        if unit_id.is_empty() || self.lazy_unit_page.contains_key(&unit_id) {
            return None;
        }
        let rendition = item
            .get("renditions")
            .and_then(|r| r.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|r| r.get("latest").map(|l| l.is_object()).unwrap_or(false))
            })?;
        let rendition_id = s(&rendition.get("rendition").cloned().unwrap_or(json!({})), "id");
        let latest = rendition.get("latest").cloned().unwrap_or(json!({}));
        let version_id = s(&latest, "id");
        let semver = s(&latest, "semver");
        (!unit_id.is_empty() && !rendition_id.is_empty() && !version_id.is_empty())
            .then_some(InsertPick {
                unit_id,
                rendition_id,
                version_id,
                semver,
            })
    }

    /// The active pick's version choice for one block (the
    /// Insert and CreateIndex picks share the version-dive;
    /// the other variants never carry choices).
    pub(crate) fn pick_version(&self, unit_id: &str) -> Option<PickVersion> {
        let versions = match &self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return None,
        };
        versions.iter().find(|v| v.unit_id == unit_id).cloned()
    }

    fn set_pick_version(&mut self, ver: PickVersion) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        if let Some(slot) = versions.iter_mut().find(|v| v.unit_id == ver.unit_id) {
            *slot = ver;
        } else {
            versions.push(ver);
        }
    }

    fn clear_pick_version(&mut self, unit_id: &str) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        versions.retain(|v| v.unit_id != unit_id);
    }

    /// Drop the version choices of blocks no longer in the
    /// pick's selection — a choice lives and dies with its
    /// block's selection (user ruling 2026-12-02). Both
    /// selection feeds call this after every change.
    fn prune_pick_versions(&mut self, keep: &[String]) {
        let versions = match &mut self.pick {
            Some(PickState::Insert { versions, .. }) => versions,
            Some(PickState::CreateIndex { versions, .. }) => versions,
            _ => return,
        };
        versions.retain(|v| keep.iter().any(|id| id == &v.unit_id));
    }

    /// The version-dive's target when it is live: the block
    /// whose #31 stands open on top of the wall for the
    /// Insert / CreateIndex / SwapModule pick (the pick bar renders the
    /// dive's confirm bar there). A target whose frame has
    /// closed — the ordinary back button pops the detail
    /// without consulting the bar — reads inactive, which
    /// IS the dive's cancel semantics: nothing is recorded
    /// on any exit but 确定.
    pub(crate) fn pick_version_target(&self) -> Option<String> {
        let uid = self.pick_version_for.as_ref()?;
        if !matches!(
            self.pick,
            Some(PickState::Insert { .. })
                | Some(PickState::CreateIndex { .. })
                | Some(PickState::SwapModule { .. })
        ) {
            return None;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) if st.unit_id == *uid => Some(uid.clone()),
            _ => None,
        }
    }

    /// Double-click on a wall card in the Insert /
    /// CreateIndex pick: dive into the block's #31 to
    /// choose the version its entry will take (user ruling
    /// 2026-12-02). The click that opened the dive already
    /// fed the selection once — a plain feed converges the
    /// set — so the pre-click snapshot (taken by the card's
    /// dispatch just before the feed) is restored first:
    /// the dive never costs the user their other picks. The
    /// block itself is then ensured selected,
    /// non-destructively, and the detail is landed on the
    /// line the entry will take (the recorded choice when
    /// one exists, its version preselected; else the
    /// default resolution's line).
    pub(crate) fn pick_version_dive(&mut self, item: &Value, now: f64) {
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该模块暂无可用版本".into();
            return;
        }
        if let Some((snap_uid, at, snap)) = self.pick_click_snap.take() {
            if snap_uid == uid && now - at <= 0.5 {
                self.pick = Some(snap);
            }
        }
        let mut insert_add = false;
        match &mut self.pick {
            Some(PickState::CreateIndex {
                anchor, selected, ..
            }) => {
                let in_set = if selected.is_empty() {
                    anchor.as_deref() == Some(uid.as_str())
                } else {
                    selected.iter().any(|x| x == &uid)
                };
                if !in_set {
                    // The Ctrl-click materialization, minus
                    // the toggle: seed the set with the
                    // anchor's implicit membership, then add.
                    if selected.is_empty() {
                        if let Some(a) = anchor.clone() {
                            selected.push(a);
                        }
                    }
                    selected.push(uid.clone());
                    *anchor = Some(uid.clone());
                }
            }
            Some(PickState::Insert { .. }) => {
                insert_add = !self.insert_pick_selected(&uid);
            }
            _ => return,
        }
        if insert_add {
            self.toggle_insert_pick_item(item);
        }
        let prior = self.pick_version(&uid);
        let default_rend = self.insert_pick_for_item(item).map(|p| p.rendition_id);
        self.open_unit_detail(&uid);
        let opened = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == uid
        );
        if !opened {
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if let Some(v) = &prior {
                st.selected_rendition = Some(v.rendition_id.clone());
                st.selected_version = Some(v.version_id.clone());
                st.selected_working_card = false;
            } else if let Some(rend) = &default_rend {
                st.selected_rendition = Some(rend.clone());
            }
        }
        self.pick_version_for = Some(uid);
    }

    /// The version the open #31 currently points at, in the
    /// dive's terms: the shown rendition line (the segctl's
    /// line, else the first row), and within it the
    /// selected version card — the working card and no
    /// selection both resolve to the line's latest published
    /// version (the switch_entry_version rule: the latest
    /// is a follow, not a lock). None when the line has no
    /// published version at all.
    fn detail_pick_version(&self, uid: &str) -> Option<PickVersion> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        if st.unit_id != uid {
            return None;
        }
        let rows = rendition_rows(&st.detail);
        let row = rows
            .iter()
            .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
            .or_else(|| rows.first())?;
        let latest = row.latest.clone()?;
        let chosen = if st.selected_working_card {
            latest.clone()
        } else if let Some(vid) = &st.selected_version {
            row.versions
                .iter()
                .find(|v| s(v, "id") == *vid)
                .cloned()
                .unwrap_or_else(|| latest.clone())
        } else {
            latest.clone()
        };
        Some(PickVersion {
            unit_id: uid.to_string(),
            rendition_id: row.rendition_id.clone(),
            version_id: s(&chosen, "id"),
            semver: s(&chosen, "semver"),
            locked: s(&chosen, "id") != s(&latest, "id"),
        })
    }

    /// The dive's 确定 (the pick bar in #31): record the
    /// pointed-at version as the block's choice and return
    /// to the wall pick. A choice identical to the default
    /// resolution — the default line, at its latest — is
    /// NOT recorded: the block simply follows the default
    /// again and any earlier choice for it clears (the
    /// switch_entry_version rule, extended to the line).
    /// The re-pick (replace mode) is the one exception
    /// (user ruling 2026-12-04 23:28): its confirm settles
    /// the index's whole entry set against the session's
    /// records, so a dive the user confirmed must leave
    /// its record even when it lands on the default — a
    /// cleared choice there would read as "never dived"
    /// and silently restore the entry the dive meant to
    /// move. When the shown line has no published version
    /// the dive stays open and says why.
    pub(super) fn confirm_pick_version(&mut self) {
        // The swap pick's dive settles the whole swap on
        // its 确定 (user ruling 2026-12-04 23:24): module
        // and pointed-at version land in one commit,
        // straight back to the index — where the Insert /
        // CreateIndex dive below only records the choice
        // and returns to the wall pick.
        if matches!(self.pick, Some(PickState::SwapModule { .. })) {
            self.confirm_swap_dive();
            return;
        }
        let Some(uid) = self.pick_version_for.clone() else {
            return;
        };
        let Some(pv) = self.detail_pick_version(&uid) else {
            self.msg = tr("该版本线暂无已发布版本，无法指定").to_owned();
            return;
        };
        let default = self
            .units
            .iter()
            .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == uid)
            .and_then(|u| self.insert_pick_for_item(u));
        let is_default = !pv.locked
            && default
                .as_ref()
                .is_some_and(|d| d.rendition_id == pv.rendition_id);
        let repick = matches!(
            self.pick,
            Some(PickState::Insert { replace: Some(_), .. })
        );
        if is_default && !repick {
            self.clear_pick_version(&uid);
        } else {
            self.set_pick_version(pv);
        }
        self.pick_version_for = None;
        self.close_unit_detail();
    }

    /// The dive's 取消 (the pick bar's button, and Esc):
    /// leave #31 recording nothing — an earlier confirmed
    /// choice for the block stands.
    pub(super) fn cancel_pick_version(&mut self) {
        self.pick_version_for = None;
        self.close_unit_detail();
    }

    /// The 更换版本 bar (user ruling 2026-12-04 23:20): the
    /// shared pick bar's own frame and discipline — 确认更换
    /// commits the version the detail points at on the
    /// entry's line, 取消 / Esc returns changing nothing.
    /// A session whose frame has closed (the detail's own
    /// back settles the return through the maintenance
    /// ticket) is stale: drop it and render nothing.
    fn version_swap_bar(&mut self, ui: &mut egui::Ui) {
        let Some(session) = self.version_swap.clone() else {
            return;
        };
        let on_target = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == session.unit_id
        );
        if !on_target {
            self.version_swap = None;
            return;
        }
        // The session's return rides the maintenance
        // ticket: once the ticket is gone (the detail's
        // own back settled the return without the bar),
        // the session is over even if its frame stands
        // again later — drop it rather than resurrect
        // the bar over a plain visit.
        let ticket_live = self.index_maintenance_return.as_ref().is_some_and(|r| {
            r.index_id == session.index_id && r.entry_pos == session.entry_pos
        });
        if !ticket_live {
            self.version_swap = None;
            return;
        }
        // Esc is the bar's own cancel (the pick states'
        // discipline): consumed here only while no overlay
        // is up — an open overlay (a #105 light over the
        // detail, say) owns the frame's keys first. The
        // app-level back key stands down for the session
        // (esc_interaction_active).
        if self.overlays.is_empty() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel_version_swap();
            return;
        }
        let mut confirm = false;
        let mut cancel = false;
        egui::Frame::NONE
            .fill(palette_color(CHIP_BLUE_BG))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(craft_i18n::fmt(
                            tr("为索引「{name}」更换版本 · 第 {n} 条"),
                            &[
                                ("name", session.index_name.as_str()),
                                ("n", (session.entry_pos + 1).to_string().as_str()),
                            ],
                        ))
                        .strong()
                        .size(13.0),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(tr("确认更换"))
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(ACCENT)
                                    .corner_radius(6),
                                )
                                .clicked()
                            {
                                confirm = true;
                            }
                        },
                    );
                });
            });
        ui.add_space(10.0);
        if confirm {
            self.confirm_version_swap();
        } else if cancel {
            self.cancel_version_swap();
        }
    }

    /// The version the open #31 points at for the swap
    /// session, read on the ENTRY's own rendition line (the
    /// retired popup narrowed to that line; the swap keeps
    /// the narrowing): the card selection when it names a
    /// version of the line; the line's latest when the
    /// working card is the pick (the dive's rule — a draft
    /// is never a lock target); the entry's current version
    /// when nothing on the line is picked. Err names why no
    /// version can be read: "no_line" — the line is gone or
    /// has no published version; "other_line" — the standing
    /// selection sits on another line (the full-display wall
    /// lets a click land anywhere; only this line's picks
    /// count for the entry).
    fn detail_swap_version(&self, session: &VersionSwapSession) -> Result<PickVersion, &'static str> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return Err("no_line");
        };
        if st.unit_id != session.unit_id {
            return Err("no_line");
        }
        let rows = rendition_rows(&st.detail);
        let Some(row) = rows.iter().find(|r| r.rendition_id == session.rendition_id) else {
            return Err("no_line");
        };
        let Some(latest) = row.latest.clone() else {
            return Err("no_line");
        };
        let make = |v: &Value| PickVersion {
            unit_id: session.unit_id.clone(),
            rendition_id: row.rendition_id.clone(),
            version_id: s(v, "id"),
            semver: s(v, "semver"),
            locked: s(v, "id") != s(&latest, "id"),
        };
        if let Some(vid) = &st.selected_version {
            if let Some(v) = row.versions.iter().find(|v| &s(v, "id") == vid) {
                return Ok(make(v));
            }
            if st.selected_working_card
                && row.working.as_ref().is_some_and(|w| &s(w, "id") == vid)
            {
                return Ok(make(&latest));
            }
            if *vid != session.current_version_id {
                return Err("other_line");
            }
        }
        // No pick on the line (or the echoed current
        // version, handled above when it still stands): the
        // current version when it still stands on the line,
        // else the line's latest.
        if let Some(v) = row
            .versions
            .iter()
            .find(|v| s(v, "id") == session.current_version_id)
        {
            return Ok(make(v));
        }
        Ok(make(&latest))
    }

    /// The swap bar's 确认更换： commit the pointed-at
    /// version through switch_entry_version (the line's
    /// latest restores follow-latest; a historical pick
    /// locks the entry to it) and return to the index
    /// detail on the maintenance ticket. A line with
    /// nothing to point at keeps the session open and says
    /// why (the dive's discipline).
    pub(super) fn confirm_version_swap(&mut self) {
        let Some(session) = self.version_swap.clone() else {
            return;
        };
        match self.detail_swap_version(&session) {
            Ok(pv) => {
                self.version_swap = None;
                self.switch_entry_version(
                    session.entry_pos,
                    &pv.version_id,
                    &pv.semver,
                    !pv.locked,
                );
                if !self.return_from_index_maintenance() {
                    self.page = Page::Index;
                }
            }
            Err("other_line") => {
                self.msg = tr("请先点选该条目版本线中的一个版本").to_owned();
            }
            Err(_) => {
                self.msg = tr("该版本线暂无已发布版本，无法指定").to_owned();
            }
        }
    }

    /// The swap bar's 取消 (and Esc): return to the index
    /// detail on the maintenance ticket, the entry
    /// untouched. Without a ticket (defensive), close the
    /// detail and land on the index page.
    pub(super) fn cancel_version_swap(&mut self) {
        self.version_swap = None;
        if !self.return_from_index_maintenance() {
            self.close_unit_detail();
            self.page = Page::Index;
        }
    }

    /// One wall-card click in the swap pick: the radio feed
    /// (user ruling 2026-12-04 23:24) — the clicked module
    /// becomes the selection and the previous one releases;
    /// clicking the selected card simply re-selects it, so
    /// the selection can never be emptied from the wall. A
    /// block that cannot form an entry refuses with the
    /// sibling picks' message.
    pub(crate) fn swap_pick_select(&mut self, item: &Value) {
        if !matches!(self.pick, Some(PickState::SwapModule { .. })) {
            return;
        }
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该模块暂无可用版本".into();
            return;
        }
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        if let Some(PickState::SwapModule { selected, .. }) = &mut self.pick {
            *selected = uid;
        }
    }

    /// Double-click on a wall card in the swap pick: dive
    /// into the candidate's #31 to point at the concrete
    /// version the swapped entry will take (user ruling
    /// 2026-12-04 23:24). The dived module becomes the
    /// selection (the radio feed — a dive is a pick of that
    /// module, pending its version). The detail lands on
    /// the take the entry will inherit: for the home module
    /// its current line and resolved version are
    /// preselected; for any other module its default line
    /// (the Insert resolution) with nothing preselected —
    /// an untouched 确定 there reads as the line's latest,
    /// a follow (detail_pick_version's rule).
    pub(crate) fn swap_version_dive(&mut self, item: &Value) {
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该模块暂无可用版本".into();
            return;
        }
        let (home, default_rend) = match &self.pick {
            Some(PickState::SwapModule { home, .. }) => (
                home.clone(),
                self.insert_pick_for_item(item).map(|p| p.rendition_id),
            ),
            _ => return,
        };
        if let Some(PickState::SwapModule { selected, .. }) = &mut self.pick {
            *selected = uid.clone();
        }
        self.open_unit_detail(&uid);
        let opened = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == uid
        );
        if !opened {
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if uid == home.unit_id {
                st.selected_rendition = Some(home.rendition_id.clone());
                if !home.version_id.is_empty() {
                    st.selected_version = Some(home.version_id.clone());
                }
                st.selected_working_card = false;
            } else if let Some(rend) = &default_rend {
                st.selected_rendition = Some(rend.clone());
            }
        }
        self.pick_version_for = Some(uid);
    }

    /// The swap pick's wall 确定 (no dive): re-point the
    /// entry at the selected module on the module's in-use
    /// take — the entry model's default resolution for a
    /// fresh reference (pick_entry_json with no version
    /// choice): follow-latest on the line the wall item
    /// resolves to, excerpts cleared (they addressed the
    /// old module's pages). Confirming the home module
    /// untouched exits without a commit: rebuilding that
    /// entry from the default resolution would silently
    /// drop a locked pin to follow-latest.
    pub(super) fn confirm_swap_module(&mut self) {
        let Some(PickState::SwapModule {
            entry_pos,
            home,
            selected,
            ..
        }) = self.pick.clone()
        else {
            return;
        };
        if selected == home.unit_id {
            self.cancel_pick();
            return;
        }
        let Some(pick) = self
            .units
            .iter()
            .find(|u| {
                s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == selected
            })
            .and_then(|u| self.insert_pick_for_item(u))
        else {
            self.msg = "该模块暂无可用版本".into();
            return;
        };
        let mut es = self.current_entries();
        if entry_pos >= es.len() {
            self.pick = None;
            self.page = Page::Index;
            self.msg = "条目已变化，请重新更换".into();
            return;
        }
        es[entry_pos] = pick_entry_json(&pick, None);
        self.pick = None;
        self.page = Page::Index;
        // An entry op (user ruling 2026-12-05 12:43): the
        // set is built from the original entries
        // (current_entries), so the commit passes while a
        // switched view stands and re-applies the switch.
        self.commit_entries_entry_op(es, "模块更换");
    }

    /// The swap dive's 确定 (the pick bar in the
    /// candidate's #31): settle module AND the pointed-at
    /// version in one commit, straight back to the index
    /// (user ruling 2026-12-04 23:24). The version lands by
    /// the 更换版本 rule the dive's PickVersion already
    /// encodes: the line's latest keeps the entry on
    /// follow-latest for the chosen line, a historical
    /// version locks it (pick_entry_json). When the shown
    /// line has no published version the dive stays open
    /// and says why — the shared dive's guard.
    pub(super) fn confirm_swap_dive(&mut self) {
        let Some(uid) = self.pick_version_for.clone() else {
            return;
        };
        let Some(PickState::SwapModule { entry_pos, .. }) = self.pick.clone()
        else {
            return;
        };
        let Some(pv) = self.detail_pick_version(&uid) else {
            self.msg = tr("该版本线暂无已发布版本，无法指定").to_owned();
            return;
        };
        let Some(base) = self
            .units
            .iter()
            .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == uid)
            .and_then(|u| self.insert_pick_for_item(u))
        else {
            self.msg = "该模块暂无可用版本".into();
            return;
        };
        let mut es = self.current_entries();
        if entry_pos >= es.len() {
            self.pick = None;
            self.pick_version_for = None;
            self.close_unit_detail();
            self.page = Page::Index;
            self.msg = "条目已变化，请重新更换".into();
            return;
        }
        es[entry_pos] = pick_entry_json(&base, Some(&pv));
        self.pick = None;
        self.pick_version_for = None;
        self.close_unit_detail();
        self.page = Page::Index;
        // An entry op, like the wall confirm's (user
        // ruling 2026-12-05 12:43).
        self.commit_entries_entry_op(es, "模块更换");
    }

    pub(crate) fn insert_pick_selected(&self, unit_id: &str) -> bool {
        matches!(
            &self.pick,
            Some(PickState::Insert { selected, .. })
                if selected.iter().any(|pick| pick.unit_id == unit_id)
        )
    }

    pub(crate) fn toggle_insert_pick_item(&mut self, item: &Value) {
        if !matches!(self.pick, Some(PickState::Insert { .. })) {
            return;
        }
        let Some(pick) = self.insert_pick_for_item(item) else {
            self.msg = "该模块暂无可用版本".into();
            return;
        };
        if let Some(PickState::Insert { selected, .. }) = &mut self.pick {
            toggle_insert_pick(selected, pick);
        }
        // A block toggled out of the selection takes its
        // version choice with it (the choice lives and dies
        // with the selection).
        if let Some(PickState::Insert { selected, .. }) = &self.pick {
            let keep: Vec<String> = selected.iter().map(|p| p.unit_id.clone()).collect();
            self.prune_pick_versions(&keep);
        }
    }

    /// Whether the create pick's effective set holds this
    /// unit: the multi set when it holds anything, else the
    /// anchor alone (the wall model's rule, the Bind pick's
    /// counting).
    pub(crate) fn create_index_pick_selected(&self, unit_id: &str) -> bool {
        match &self.pick {
            Some(PickState::CreateIndex { anchor, selected, .. }) => {
                if selected.is_empty() {
                    anchor.as_deref() == Some(unit_id)
                } else {
                    selected.iter().any(|id| id == unit_id)
                }
            }
            _ => false,
        }
    }

    /// One wall-card click in the create pick: feed the
    /// shared wall selection model (select.rs) over the
    /// pick's own anchor / multi set, keyed by unit id — the
    /// Bind pick's keying. A block that cannot form an entry
    /// (no rendition with a latest version) refuses with the
    /// Insert pick's message; unsplit lazy wrappers never
    /// reach this fn (their click boosts the split, in the
    /// card's own dispatch). The Shift order is the wall's
    /// display order with un-pickable blocks removed, so a
    /// range can never sweep one into the selection.
    pub(crate) fn feed_create_index_pick(&mut self, item: &Value, mods: egui::Modifiers) {
        if self.insert_pick_for_item(item).is_none() {
            self.msg = "该模块暂无可用版本".into();
            return;
        }
        let uid = s(&item.get("unit").cloned().unwrap_or(json!({})), "id");
        let order: Vec<String> = self
            .wall_display_order()
            .into_iter()
            .filter(|id| {
                self.units.iter().any(|u| {
                    s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == *id
                        && self.insert_pick_for_item(u).is_some()
                })
            })
            .collect();
        if let Some(PickState::CreateIndex {
            anchor, selected, ..
        }) = &mut self.pick
        {
            apply_wall_select(anchor, selected, &order, &uid, mods);
        }
        // Blocks that left the effective set take their
        // version choices with them (a choice lives and dies
        // with the selection).
        if let Some(PickState::CreateIndex {
            anchor, selected, ..
        }) = &self.pick
        {
            let keep: Vec<String> = if selected.is_empty() {
                anchor.iter().cloned().collect()
            } else {
                selected.clone()
            };
            self.prune_pick_versions(&keep);
        }
    }

    /// The create pick's confirm: resolve the effective set
    /// to entries (the Insert pick's per-block resolution —
    /// the rendition carrying a latest version) and open the
    /// one-step dialog that collects the name. Entries follow
    /// the wall's display order, not click order, so the new
    /// index reads the way the wall showed it.
    pub(super) fn open_create_index_dialog(&mut self) {
        let Some(PickState::CreateIndex {
            folder,
            anchor,
            selected,
            versions,
        }) = self.pick.clone()
        else {
            return;
        };
        let ids: Vec<String> = if selected.is_empty() {
            anchor.into_iter().collect()
        } else {
            selected
        };
        if ids.is_empty() {
            return;
        }
        let mut ordered: Vec<String> = self
            .wall_display_order()
            .into_iter()
            .filter(|id| ids.contains(id))
            .collect();
        for id in &ids {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        let mut picks: Vec<InsertPick> = Vec::new();
        for id in &ordered {
            if let Some(item) = self
                .units
                .iter()
                .find(|u| s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == *id)
            {
                // A block with a version choice resolves to
                // the choice (its line + version); the rest
                // take the default latest resolution.
                if let Some(v) = versions.iter().find(|v| &v.unit_id == id) {
                    picks.push(InsertPick {
                        unit_id: id.clone(),
                        rendition_id: v.rendition_id.clone(),
                        version_id: v.version_id.clone(),
                        semver: v.semver.clone(),
                    });
                } else if let Some(p) = self.insert_pick_for_item(item) {
                    picks.push(p);
                }
            }
        }
        if picks.is_empty() {
            self.msg = "该模块暂无可用版本".into();
            return;
        }
        // The create form's group defaults to the first group
        // (the abolished page form's defaulting, kept).
        let new_group = self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        self.create_index_dialog = Some(CreateIndexDialog {
            name: String::new(),
            group: new_group,
            scope: "company".into(),
            folder,
            picks,
            versions: versions
                .into_iter()
                .filter(|v| ids.contains(&v.unit_id))
                .collect(),
        });
    }

    /// The create flow's one-step dialog (modal_kit form):
    /// name + group + scope, the folder shown read-only in
    /// the subtitle — it was fixed by the #20 context the
    /// flow started from. Submitting runs the same create
    /// call the abolished #20.2 form ran and lands on the
    /// new index's detail, exactly where the form landed;
    /// a failed create keeps the dialog open, as the form
    /// kept its page. Cancelling the dialog returns to the
    /// pick with the selection intact.
    pub(crate) fn create_index_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.create_index_dialog.take() else {
            return;
        };
        let folder_label = dlg
            .folder
            .as_deref()
            .map(|fid| {
                let p = index_controls::resolve_folder_path(&self.folders, fid, &self.lang_priority_codes());
                if p.is_empty() {
                    tr("未分类").to_string()
                } else {
                    p
                }
            })
            .unwrap_or_else(|| tr("未分类").to_string());
        let subtitle = craft_i18n::fmt(
            tr("已选 {n} 个模块 · 归属目录：{folder}"),
            &[
                ("n", dlg.picks.len().to_string().as_str()),
                ("folder", folder_label.as_str()),
            ],
        );
        let mut submit = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("create-index"),
                tr("新建索引"),
                ChromeIcon::NewIndex,
            )
            .subtitle(&subtitle)
            .width(460.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("名称"));
                ui.add_space(6.0);
                let name_resp = ui.add_sized(
                    [ui.available_width(), 28.0],
                    egui::TextEdit::singleline(&mut dlg.name).hint_text(tr("输入索引名称")),
                );
                if name_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !dlg.name.trim().is_empty()
                {
                    submit = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        super::modal_kit::section_label(ui, tr("内容组"));
                        ui.add_space(6.0);
                        egui::ComboBox::from_id_salt("create_index_group")
                            .selected_text(self.group_name(&dlg.group.clone()))
                            .show_ui(ui, |ui| {
                                for g in self.groups.clone() {
                                    ui.selectable_value(&mut dlg.group, s(&g, "id"), s(&g, "name"));
                                }
                            });
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        super::modal_kit::section_label(ui, tr("公开范围"));
                        ui.add_space(6.0);
                        let current_scope = index_controls::IndexScope::from_api(&dlg.scope);
                        egui::ComboBox::from_id_salt("create_index_scope")
                            .selected_text(current_scope.label())
                            .show_ui(ui, |ui| {
                                for sc in index_controls::IndexScope::ALL {
                                    let api = sc.api_str().to_string();
                                    ui.selectable_value(&mut dlg.scope, api, sc.label());
                                }
                            });
                    });
                });
                if super::modal_kit::footer(ui, tr("创建索引"), !dlg.name.trim().is_empty()) {
                    submit = true;
                }
            },
        );
        if submit {
            let entries: Vec<Value> = dlg
                .picks
                .iter()
                .map(|p| {
                    let ver = dlg.versions.iter().find(|v| v.unit_id == p.unit_id);
                    pick_entry_json(p, ver)
                })
                .collect();
            let r = self.call_work(
                "POST",
                "/v1/indexes",
                Some(json!({
                    "name": dlg.name.trim(),
                    "group_id": dlg.group,
                    "folder_id": dlg.folder,
                    "scope": dlg.scope,
                    "entries": entries,
                })),
            );
            match r {
                Ok(v) => {
                    let id = s(&v, "id");
                    self.pick = None;
                    self.refresh_all();
                    self.page = Page::Index;
                    self.open_index_detail_as(&id, "main".into());
                }
                Err(e) => {
                    self.msg = format!("创建失败：{e}");
                    self.create_index_dialog = Some(dlg);
                }
            }
        } else if !dialog.should_close() {
            self.create_index_dialog = Some(dlg);
        }
    }

    pub(super) fn open_insert_order(&mut self) {
        let Some(PickState::Insert { selected, .. }) = &self.pick else {
            return;
        };
        if selected.is_empty() {
            self.msg = "请先选择要插入的模块".into();
            return;
        }
        self.overlays
            .push(Overlay::InsertOrder(InsertOrderState::new(selected.clone())));
    }

    pub(super) fn confirm_insert_pick(&mut self) {
        let Some(PickState::Insert {
            at,
            selected,
            replace,
            versions,
            index_name: _,
        }) = self.pick.clone()
        else {
            return;
        };
        if selected.is_empty() {
            self.msg = "请先选择要插入的模块".into();
            return;
        }
        let mut es = self.current_entries();
        // 重选页面 (replace mode) is the index's GLOBAL
        // re-pick (user ruling 2026-12-04 23:28): the
        // confirm settles the whole entry set — it becomes
        // exactly the session's activated modules, in
        // session order — instead of replacing the one
        // anchored entry in place (the pre-23:28 landing,
        // removed). The cancel path never reaches here, so
        // a cancelled re-pick leaves the index untouched.
        if replace.is_some() {
            let settled = self.settle_repick(&selected, &versions, &es);
            self.pick = None;
            self.page = Page::Index;
            // Commit routing: a re-pick commits through
            // the re-pick commit (user ruling 2026-12-04
            // 02:16 — 重选页面 is excepted from the switched
            // view's read-only discipline by name); it
            // passes while switched and re-applies the
            // switch on the reload the commit triggers.
            self.commit_entries_repick(settled, "重选页面");
            return;
        }
        let mut at = at.min(es.len());
        for pick in selected {
            // A block with a version choice enters on its
            // choice (locked to the version, or on its
            // chosen line); the rest follow the latest.
            let ver = versions.iter().find(|v| v.unit_id == pick.unit_id);
            es.insert(at, pick_entry_json(&pick, ver));
            at += 1;
        }
        self.pick = None;
        self.page = Page::Index;
        // A fresh insertion commits through the
        // insert-class commit (insert opening, user ruling
        // 2026-12-04 01:43, 乙): it passes while switched
        // and re-applies the switch on the reload its
        // commit triggers; every other entry commit keeps
        // standing down while switched.
        self.commit_entries_insert(es, "插入条目");
    }

    /// Whether a recorded version choice restates what an
    /// existing entry already says — the same locked
    /// version, or follow-latest on the entry's own line.
    /// A restating choice is no change: the settle reuses
    /// the entry row verbatim (its excerpt and every other
    /// field stand), only a choice that MOVES the landing
    /// rewrites the row.
    fn pick_choice_restates_entry(entry: &Value, choice: &PickVersion) -> bool {
        let locked_id = entry
            .get("policy")
            .and_then(|p| p.get("locked"))
            .and_then(|l| l.get("version_id"))
            .and_then(|v| v.as_str());
        match locked_id {
            Some(vid) => choice.locked && choice.version_id == vid,
            None => {
                !choice.locked && choice.rendition_id == s(entry, "rendition_id")
            }
        }
    }

    /// The re-pick's global settle (user ruling
    /// 2026-12-04 23:28, follow rule completed 23:30): one
    /// output entry per activated module, in the session's
    /// selection order (the order overlay's order IS the
    /// selection's order). Per module:
    /// - a version choice the dive recorded and that
    ///   MOVES the module's landing rewrites the row on
    ///   the choice (latest → follow on its line, older →
    ///   locked to it);
    /// - a module already in the index whose landing the
    ///   session never moved keeps its original row
    ///   VERBATIM — matched by module, so its pin / follow
    ///   state and excerpt all stand;
    /// - a newly activated module lands on the module's
    ///   in-use version (`repick_landing_entry`).
    /// Modules the session deactivated simply have no
    /// output row; an original whose module never made it
    /// into the selection (it resolved to nothing at seed
    /// time) drops the same way — the settled set IS the
    /// activated set.
    fn settle_repick(
        &self,
        selected: &[InsertPick],
        versions: &[PickVersion],
        originals: &[Value],
    ) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::with_capacity(selected.len());
        for pick in selected {
            let orig = originals
                .iter()
                .find(|e| s(e, "unit_id") == pick.unit_id);
            let choice = versions.iter().find(|v| v.unit_id == pick.unit_id);
            let entry = match (orig, choice) {
                (Some(e), Some(c)) if Self::pick_choice_restates_entry(e, c) => {
                    e.clone()
                }
                (_, Some(c)) => pick_entry_json(pick, Some(c)),
                (Some(e), None) => e.clone(),
                (None, None) => self.repick_landing_entry(pick),
            };
            out.push(entry);
        }
        out
    }

    /// A newly activated module's entry in a re-pick
    /// settle, landed on the module's IN-USE version — the
    /// three-key derivation (language priority, then the
    /// use marker, then the highest number) the #30 wall
    /// cover itself runs (`wall_cover_row`). The follow
    /// rule (user ruling 2026-12-04 23:30): when the
    /// landing IS the line's head, the entry is written
    /// follow-latest, so it keeps following the module's
    /// new versions from here on; when the landing sits
    /// below the head — the use marker is the only key
    /// that can hold it there — the entry locks to the
    /// landing version. The head test reruns the row's
    /// derivation with the use marker stripped and
    /// compares where it lands. A module the wall data
    /// cannot resolve falls back to the pick's own
    /// default resolution, the plain insert's landing.
    fn repick_landing_entry(&self, pick: &InsertPick) -> Value {
        let codes = self.lang_priority_codes();
        let item = self.units.iter().find(|u| {
            s(&u.get("unit").cloned().unwrap_or(json!({})), "id") == pick.unit_id
        });
        if let Some(item) = item {
            if let Some(rends) = item.get("renditions").and_then(|r| r.as_array()) {
                if let Some((row, in_use)) = wall_cover_row(&codes, rends) {
                    let rendition_id =
                        s(&row.get("rendition").cloned().unwrap_or(json!({})), "id");
                    let version_id = s(&in_use, "id");
                    if !rendition_id.is_empty() && !version_id.is_empty() {
                        let landing = InsertPick {
                            unit_id: pick.unit_id.clone(),
                            rendition_id,
                            version_id: version_id.clone(),
                            semver: s(&in_use, "semver"),
                        };
                        let mut bare = row.clone();
                        if let Some(obj) = bare.as_object_mut() {
                            obj.remove("use_sel");
                        }
                        let at_head = wall_cover_version(&bare, &codes)
                            .map(|h| s(&h, "id"))
                            .is_some_and(|id| id == version_id);
                        if at_head {
                            return pick_entry_json(&landing, None);
                        }
                        return pick_entry_json(
                            &landing,
                            Some(&PickVersion {
                                unit_id: pick.unit_id.clone(),
                                rendition_id: landing.rendition_id.clone(),
                                version_id,
                                semver: landing.semver.clone(),
                                locked: true,
                            }),
                        );
                    }
                }
            }
        }
        pick_entry_json(pick, None)
    }

}
