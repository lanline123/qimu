use super::*;

// 卡片拖拽执行：移动与拖卡合并（双路线入口）。

impl App {
    /// Perform a card drag's move: rehome the batch into
    /// `folder` (None = the folder-less tail group) seated in
    /// front of `before` (None = the group's end). Dropping the
    /// batch in front of one of its own members, or exactly
    /// where it already sits, is a quiet no-op — the folder
    /// drag's caliber. Used by the wall's own resolution and by
    /// the sidebar folder tree's card drop.
    pub(crate) fn card_drag_move(
        &mut self,
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
    ) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        // Already exactly there? Only a same-folder drop can
        // be: simulate it on the display order and compare.
        let cur_folder = |id: &str| -> Option<String> {
            let f = self
                .units
                .iter()
                .find(|it| {
                    it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                        == Some(id)
                })
                .map(|it| {
                    it.get("unit")
                        .and_then(|u| u.get("folder_id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .unwrap_or_default();
            if !f.is_empty() && self.folders.iter().any(|x| s(x, "id") == f) {
                Some(f)
            } else {
                None
            }
        };
        if ids.iter().all(|id| cur_folder(id) == folder) {
            let order = self.wall_display_order();
            let mut next: Vec<String> = order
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
                        if cur_folder(id) == folder {
                            end = idx + 1;
                        }
                    }
                    end
                }
            };
            for (k, id) in ids.iter().enumerate() {
                next.insert(at + k, id.clone());
            }
            if next == order {
                return;
            }
        }
        if !self.need_identity_local("移动模块") {
            return;
        }
        // Undo snapshot (Ctrl+Z): move_units renumbers the
        // whole library's seats, so the pre-image is every
        // unit's home + seat, taken before the call.
        let undo_positions = self
            .local
            .as_ref()
            .map(|l| l.undo_snapshot_unit_positions());
        let moved = ids.len();
        match self.call_work(
            "POST",
            "/v1/units/move",
            Some(json!({
                "ids": ids,
                "folder_id": folder,
                "before_id": before,
            })),
        ) {
            Ok(_) => {
                self.msg = format!("已移动 {} 个模块", moved);
                if let Some(positions) = undo_positions {
                    // Post-image (multi-open §4.5): every unit's
                    // home + seat with the move in effect — the
                    // undo entry's guard image, so the restore
                    // can refuse when another window reorders
                    // the library in between.
                    let post = self
                        .local
                        .as_ref()
                        .map(|l| l.undo_snapshot_unit_positions())
                        .unwrap_or_default();
                    let label = if moved == 1 {
                        "移动模块".to_string()
                    } else {
                        format!("移动 {moved} 个模块")
                    };
                    self.push_undo(label, UndoAction::MoveUnits { positions, post });
                }
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("移动失败：{e}"),
        }
    }

    /// Perform a card drag's merge (merge model of user
    /// ruling 2026-12-05; see
    /// Store::merge_unit_into_target): EVERY version row
    /// of the source MOVES into the target as a draft —
    /// the rows themselves, ids and pages intact, live
    /// rows unnumbered — whatever the two modules'
    /// shapes; the merge never binds (binding is a
    /// separate, explicit step) and never formalizes.
    /// The source dissolves
    /// (the source does NOT go to the trash; what moved
    /// was the reference layer, and its page entities stay
    /// in the page store). Nothing the target already
    /// holds is touched: its displayed version keeps
    /// exactly the pages it had, and the dragged pages
    /// arrive as separate version cards in its line.
    pub(crate) fn card_drag_merge(&mut self, source: &str, target: &str, w: &mut WallState) {
        if !self.need_identity_local("并入页面") {
            return;
        }
        let target_name = self
            .units
            .iter()
            .find(|it| {
                it.get("unit").and_then(|u| u.get("id")).and_then(|v| v.as_str())
                    == Some(target)
            })
            .map(|it| it.get("unit").map(|u| s(u, "name")).unwrap_or_default())
            .unwrap_or_default();
        // Undo snapshot (Ctrl+Z): the source unit's full
        // pre-image (the merge dissolves it). No target
        // pre-image is taken — the merge touches no target
        // row, so the undo's target side is the moved
        // versions' own post-images plus the renditions
        // the merge created in the target, grabbed
        // after the call. If any snapshot is unavailable
        // the merge still runs — it simply records no
        // undo entry.
        let undo_snap = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_unit(source));
        let merge_resp = self.call_work(
            "POST",
            &format!("/v1/units/{target}/merge-into-target"),
            Some(json!({ "source_id": source })),
        );
        match merge_resp {
            Ok(v) => {
                if let (Some(local), Some(src_snap)) = (self.local.clone(), undo_snap) {
                    let created_ids: Vec<String> = v
                        .get("versions")
                        .and_then(|vs| vs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|ver| s(ver, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let created_snaps: Vec<_> = created_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_version(id))
                        .collect();
                    let created_rend_ids: Vec<String> = v
                        .get("renditions")
                        .and_then(|rs| rs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|rend| s(rend, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let created_rends: Vec<_> = created_rend_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_rendition(id))
                        .collect();
                    // The merge's reference rebinds (the
                    // store migrated every reference by
                    // identity onto the surviving module):
                    // the undo entry carries them so the one
                    // Ctrl+Z rolls the migration back with
                    // the merge.
                    let rebinds: MergeRebinds = v
                        .get("rebinds")
                        .and_then(|r| serde_json::from_value(r.clone()).ok())
                        .unwrap_or_default();
                    if !created_ids.is_empty()
                        && created_snaps.len() == created_ids.len()
                        && created_rends.len() == created_rend_ids.len()
                    {
                        self.push_undo(
                            format!("并入页面到《{target_name}》"),
                            UndoAction::MergeIntoTarget {
                                target_id: target.to_string(),
                                source: src_snap,
                                created: created_snaps,
                                created_renditions: created_rends,
                                rebinds,
                            },
                        );
                    }
                }
                // One road, one message: every moved
                // version became a draft of the target.
                self.msg = craft_i18n::fmt(
                    tr("已并入《{target}》，其版本已转为草稿"),
                    &[("target", &target_name)],
                );
                // The source unit is gone: prune it from the
                // selection so the deck bar never counts a
                // dissolved card.
                w.multi.retain(|id| id != source);
                if w.selected.as_deref() == Some(source) {
                    w.selected = None;
                }
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("并入失败：{e}"),
        }
    }

    /// The merge drop confirmation (user ruling
    /// 2026-12-05 16:19): while a drop stands parked in
    /// `w.merge_confirm`, paint the choice — the plain
    /// merge always, the 「简单绑定」 combo only when
    /// the drop-time probe found the pair eligible —
    /// and run exactly what the user picks. Rendered
    /// from content_wall every frame until it resolves.
    pub(crate) fn merge_confirm_ui(&mut self, ui: &mut egui::Ui, w: &mut WallState) {
        let Some(mc) = w.merge_confirm.clone() else {
            return;
        };
        let src_name = self.unit_name(&mc.source);
        let tgt_name = self.unit_name(&mc.target);
        let mut choice: Option<bool> = None;
        let mut cancel = false;
        egui::Window::new(tr("合并"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(craft_i18n::fmt(
                    tr("将《{source}》并入《{target}》？"),
                    &[("source", &src_name), ("target", &tgt_name)],
                ));
                ui.horizontal(|ui| {
                    if ui.button(tr("合并")).clicked() {
                        choice = Some(false);
                    }
                    if mc.simple_number.is_some() && ui.button(tr("简单绑定")).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(tr("取消")).clicked() {
                        cancel = true;
                    }
                });
            });
        if cancel {
            w.merge_confirm = None;
        } else if let Some(simple) = choice {
            w.merge_confirm = None;
            if simple {
                self.card_drag_simple_bind(&mc.source, &mc.target, w);
            } else {
                self.card_drag_merge(&mc.source, &mc.target, w);
            }
        }
    }

    /// Perform the 「简单绑定」 combo (user ruling
    /// 2026-12-05 16:19): the merge's twin — the same
    /// drop, run through the combo route: the source's
    /// single version moves in as a draft, formalizes
    /// straight onto the target set's number and joins
    /// the set, in one store transaction. The undo
    /// capture mirrors the merge's, plus the published
    /// row's id and the anchor it joined through, so
    /// ONE Ctrl+Z rolls the whole chain back.
    pub(crate) fn card_drag_simple_bind(&mut self, source: &str, target: &str, w: &mut WallState) {
        if !self.need_identity_local("简单绑定") {
            return;
        }
        let target_name = self.unit_name(target);
        let undo_snap = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_unit(source));
        let resp = self.call_work(
            "POST",
            &format!("/v1/units/{target}/merge-simple-bind"),
            Some(json!({ "source_id": source })),
        );
        match resp {
            Ok(v) => {
                if let (Some(local), Some(src_snap)) = (self.local.clone(), undo_snap) {
                    let created_ids: Vec<String> = v
                        .get("versions")
                        .and_then(|vs| vs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|ver| s(ver, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let published_id = v
                        .get("published")
                        .map(|p| s(p, "id"))
                        .unwrap_or_default();
                    let anchor_id = v
                        .get("info")
                        .map(|i| s(i, "anchor_version_id"))
                        .unwrap_or_default();
                    let mut created_snaps: Vec<_> = created_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_version(id))
                        .collect();
                    // The combo published the moved row
                    // after the merge leg: the undo image
                    // must name the MERGE's after-image
                    // (the draft the merge left), not the
                    // published state the snapshot just
                    // read — the merge undo/redo pair
                    // guards on and replays the draft
                    // image, and the combo undo restores
                    // the row to it before running. The
                    // matched publish changed exactly the
                    // number and the status on this row
                    // (no note is passed, so its note is
                    // kept), which makes this adjustment
                    // exact.
                    if let Some(snap) =
                        created_snaps.iter_mut().find(|r| r.id == published_id)
                    {
                        snap.semver.clear();
                        snap.major = 0;
                        snap.minor = 0;
                        snap.patch = 0;
                        snap.status = "draft".to_string();
                    }
                    let created_rend_ids: Vec<String> = v
                        .get("renditions")
                        .and_then(|rs| rs.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|rend| s(rend, "id"))
                                .filter(|id| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let created_rends: Vec<_> = created_rend_ids
                        .iter()
                        .filter_map(|id| local.undo_snapshot_rendition(id))
                        .collect();
                    let rebinds: MergeRebinds = v
                        .get("rebinds")
                        .and_then(|r| serde_json::from_value(r.clone()).ok())
                        .unwrap_or_default();
                    if !created_ids.is_empty()
                        && created_snaps.len() == created_ids.len()
                        && created_rends.len() == created_rend_ids.len()
                        && !published_id.is_empty()
                        && !anchor_id.is_empty()
                    {
                        self.push_undo(
                            format!("简单绑定到《{target_name}》"),
                            UndoAction::SimpleBind {
                                target_id: target.to_string(),
                                source: src_snap,
                                created: created_snaps,
                                created_renditions: created_rends,
                                rebinds,
                                published_version_id: published_id,
                                anchor_version_id: anchor_id,
                            },
                        );
                    }
                }
                self.msg = craft_i18n::fmt(
                    tr("已简单绑定到《{target}》"),
                    &[("target", &target_name)],
                );
                w.multi.retain(|id| id != source);
                if w.selected.as_deref() == Some(source) {
                    w.selected = None;
                }
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("简单绑定失败：{e}"),
        }
    }

}
