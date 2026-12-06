use super::*;

// 剪切搬入详情：待剪切页移入打开模块的版本缝 / 页面落点。
// （按语言分流成绑的 bind_split_batch / cut_bind_split /
// copy_bind_split 已随页绑定模型退役，线 R1。）

impl App {
    /// #31 landing of a deferred cut (stage 3): the cut
    /// pages MOVE into the open block through the core's
    /// atomic move-pages. The landing resolution mirrors
    /// paste_into_unit_detail exactly — a pinned VERSION
    /// seam outranks the page landing; the page landing's
    /// position is the page seam / just after the selected
    /// page / the end — with move semantics at each seat:
    ///
    /// - Version seam: the seam births the cut pages as
    ///   new version(s) in the gesture's form (per-page:
    ///   one version per page; whole: a single version),
    ///   and the cut then completes — the pages leave the
    ///   source endpoint through the governed remove
    ///   channel (user supplement 2026-12-02, superseding
    ///   the stage-3 degrade-to-copy at this seat). The
    ///   move's pre-flight runs before any birth, and the
    ///   removal leg runs only when every birth landed.
    /// - Page landing: the move runs source -> the shown
    ///   line's editable endpoint (the shown draft/working
    ///   version itself, or the working draft a sealed
    ///   shown version seeds — stage-1 contract), at the
    ///   resolved position clamped to the target's length.
    ///   Source and target resolving to the same version
    ///   collapse into the primitive's same-version form.
    ///   A version card selected on the displayed line
    ///   retargets the landing to that version, appended
    ///   at its end (same supplement).
    ///
    /// The record is consumed only when the move has
    /// landed; every refusal keeps it and says the source
    /// pages did not move.
    pub(crate) fn move_cut_into_unit_detail(&mut self, cut: PendingCut, per_page: bool) {
        // Version-seam resolution, the copy path's head
        // hook verbatim (keep in step with
        // paste_into_unit_detail): a pin fires only on the
        // displayed line.
        let vh_seam = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let (rid, seat) = st.vh_pinned_seam.clone()?;
            let rows = rendition_rows(&st.detail);
            let shown_id = st
                .selected_rendition
                .clone()
                .filter(|id| rows.iter().any(|r| &r.rendition_id == id))
                .or_else(|| rows.first().map(|r| r.rendition_id.clone()))?;
            if rid != shown_id {
                return None;
            }
            Some((st.unit_id.clone(), rid, seat))
        })();
        if let Some((unit_id, rid, seat)) = vh_seam {
            // Seam landing of a cut (user supplement
            // 2026-12-02): the seam births the cut pages
            // as new version(s) — per-page or whole, the
            // gesture's form — and the cut then COMPLETES:
            // the pages leave the source endpoint through
            // the governed remove channel, so the gesture
            // is a move, not the copy the stage-3 landing
            // degraded to. The move's pre-flight (endpoint,
            // snapshot, never-empty) runs BEFORE any
            // birth: a refused move births nothing and
            // keeps both the record and the pin. The
            // removal leg runs only when every birth
            // landed; a partial run keeps the record and
            // says the source pages stayed (the born
            // versions stand as copies).
            let eff_src = match self.move_editable_endpoint(&cut.version_id) {
                Ok(v) => v,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
            let (src_before_ids, moved_snaps) =
                match self.cut_move_snapshot(&eff_src, &cut.page_ids) {
                    Ok(pair) => pair,
                    Err(e) => {
                        self.say(format!("移动失败：{e}（源页未动）"));
                        return;
                    }
                };
            if src_before_ids.len() == cut.page_ids.len() {
                self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
                return;
            }
            let Some(bytes) = self.clip_cut_fragment_bytes() else {
                return;
            };
            let total = qimu_core::pptx::Package::load(&bytes)
                .ok()
                .and_then(|p| qimu_core::pptx::slides(&p).ok())
                .map(|v| v.len())
                .unwrap_or(cut.page_ids.len());
            let born =
                self.paste_birth_at_seam(&bytes, unit_id.clone(), rid, seat, per_page);
            if born == 0 {
                // The birth spoke for itself; the record
                // stands and the source is untouched.
                return;
            }
            if born < total {
                self.msg = format!("{} · 剪切未完成：源页未移走，待剪切保留", self.msg);
                return;
            }
            match self.remove_pages_with_undo(
                &cut.unit_id,
                &eff_src,
                src_before_ids,
                moved_snaps,
            ) {
                Ok(()) => {
                    self.clear_pending_cut();
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.msg = format!("{} · 源页已移走，剪切完成", self.msg);
                    self.reload_unit_detail(&unit_id);
                    // 卷入即转正 (user ruling 2026-12-03,
                    // both draft forms): the completed cut
                    // named its source version — a draft
                    // source formalizes in place now that
                    // its pages have left it. (The born
                    // versions are numbered at birth.) A
                    // failed formalization speaks through
                    // the hook's own toast; the landing
                    // stands.
                    self.formalize_working_version(&cut.unit_id, &cut.version_id);
                }
                Err(e) => {
                    self.msg = format!(
                        "{} · 剪切按复制处理：源页保留，待剪切未消费（移除失败：{e}）",
                        self.msg
                    );
                }
            }
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.vh_pinned_seam.is_some() {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        // Page landing position, the copy path's
        // resolution verbatim: the shown version, the
        // pinned page seam else just after the selected
        // page else the end — unless a version card is
        // selected on the displayed line (user supplement
        // 2026-12-02): the card is the gesture's most
        // recent, most specific aim, so the move targets
        // THAT version and appends at its end; the wall's
        // page seam pin yields to the card (and is
        // consumed with the commit, as on every landing).
        let Some((unit_id, _shown_version_id, dst_input, at)) = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let shown = unit_wall_shown_version(st, &self.lang_priority_codes())?;
            let version_id = s(&shown, "id");
            if version_id.is_empty() {
                return None;
            }
            let page_count = i(&shown, "page_count").max(0) as usize;
            let rows = rendition_rows(&st.detail);
            let row = rows
                .iter()
                .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
                .or_else(|| rows.first());
            let card_target: Option<(String, usize)> = (|| {
                let row = row?;
                if st.selected_working_card {
                    return row
                        .working
                        .as_ref()
                        .map(|v| (s(v, "id"), i(v, "page_count").max(0) as usize));
                }
                let vid = st.selected_version.clone()?;
                let v = row
                    .working
                    .iter()
                    .chain(row.versions.iter())
                    .find(|v| s(v, "id") == vid)?;
                Some((vid, i(v, "page_count").max(0) as usize))
            })();
            match card_target {
                Some((target_id, target_len)) => {
                    Some((st.unit_id.clone(), version_id, target_id, target_len))
                }
                None => {
                    let at = st
                        .pinned_seam
                        .map(|seat| seat.min(page_count))
                        .or_else(|| st.selected_page.map(|sel| (sel + 1).min(page_count)))
                        .unwrap_or(page_count);
                    Some((st.unit_id.clone(), version_id.clone(), version_id, at))
                }
            }
        })() else {
            return;
        };
        // Effective endpoints (stage-1 contract: the
        // primitive only writes draft / working versions;
        // a sealed endpoint lands on its rendition's
        // working draft).
        let eff_src = match self.move_editable_endpoint(&cut.version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let eff_dst = match self.move_editable_endpoint(&dst_input) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let (src_before_ids, moved_snaps) = match self.cut_move_snapshot(&eff_src, &cut.page_ids) {
            Ok(pair) => pair,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let page_count = cut.page_ids.len();
        if eff_src == eff_dst {
            // Same-version form: dst_pos addresses the
            // sequence AFTER the moved pages leave it
            // (stage-1 contract), so the landing position
            // shifts left by the moved pages that stood
            // before it.
            let moved_before = moved_snaps.iter().filter(|r| r.slot < at).count();
            // The clamp keeps a card-targeted append (its
            // `at` names the CARD's length, which a seeded
            // endpoint's sequence need not share) inside
            // the post-removal sequence.
            let dst_pos = (at - moved_before).min(src_before_ids.len() - page_count);
            // Already standing as one block exactly at
            // the landing: the gesture is satisfied
            // without a write.
            let in_place = moved_snaps
                .iter()
                .enumerate()
                .all(|(i, r)| r.slot == dst_pos + i);
            if in_place {
                self.clear_pending_cut();
                self.say("所选页面已在此处，未移动");
                return;
            }
            let mut dst_after_ids: Vec<String> = src_before_ids
                .iter()
                .filter(|id| !cut.page_ids.contains(id))
                .cloned()
                .collect();
            for (i, pid) in cut.page_ids.iter().enumerate() {
                dst_after_ids.insert(dst_pos + i, pid.clone());
            }
            match self.call_move_pages(&eff_src, &eff_dst, &cut.page_ids, Some(dst_pos)) {
                Ok(_) => {
                    self.push_undo(
                        format!("移动 {page_count} 页"),
                        UndoAction::MovedVersionPages {
                            src_version_id: eff_src.clone(),
                            src_unit_id: cut.unit_id.clone(),
                            src_before_ids: src_before_ids.clone(),
                            moved: moved_snaps,
                            legs: vec![MovedPageLeg {
                                dst_version_id: eff_dst.clone(),
                                dst_unit_id: unit_id.clone(),
                                dst_before_ids: src_before_ids,
                                dst_after_ids,
                                dst_pos,
                                page_ids: cut.page_ids.clone(),
                                dst_created_unit: false,
                            }],
                        },
                    );
                    self.clear_pending_cut();
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.reload_unit_detail(&unit_id);
                    self.changed(Change::Units);
                    // 卷入即转正 (user ruling 2026-12-03,
                    // both draft forms): source and target
                    // are the one named version here — a
                    // draft formalizes in place with the
                    // moved pages inside it, now that the
                    // move has landed. A failure speaks
                    // through the hook's own toast and
                    // suppresses the success line.
                    let src_ok =
                        self.formalize_working_version(&cut.unit_id, &cut.version_id);
                    let dst_ok = self.formalize_working_version(&unit_id, &dst_input);
                    if src_ok && dst_ok {
                        self.say(format!("已移动 {page_count} 页"));
                    }
                }
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                }
            }
            return;
        }
        // Cross-version: the never-empty-source rule,
        // refused before the call.
        if src_before_ids.len() == page_count {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let Some(dst_before_ids) = self
            .local
            .as_ref()
            .and_then(|l| l.redo_snapshot_version_page_ids(&eff_dst))
        else {
            self.say("移动失败：目标版本不在本地库中（源页未动）");
            return;
        };
        let dst_pos = at.min(dst_before_ids.len());
        let mut dst_after_ids = dst_before_ids.clone();
        for (i, pid) in cut.page_ids.iter().enumerate() {
            dst_after_ids.insert(dst_pos + i, pid.clone());
        }
        match self.call_move_pages(&eff_src, &eff_dst, &cut.page_ids, Some(dst_pos)) {
            Ok(resp) => {
                // Anchor the undo to the versions the
                // move's report names (the effective
                // endpoints, echoed back after the write).
                let src_id = resp
                    .get("src_version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| eff_src.clone());
                let dst_id = resp
                    .get("dst_version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| eff_dst.clone());
                self.push_undo(
                    format!("移动 {page_count} 页"),
                    UndoAction::MovedVersionPages {
                        src_version_id: src_id,
                        src_unit_id: cut.unit_id.clone(),
                        src_before_ids,
                        moved: moved_snaps,
                        legs: vec![MovedPageLeg {
                            dst_version_id: dst_id,
                            dst_unit_id: unit_id.clone(),
                            dst_before_ids,
                            dst_after_ids,
                            dst_pos,
                            page_ids: cut.page_ids.clone(),
                            dst_created_unit: false,
                        }],
                    },
                );
                self.clear_pending_cut();
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    st.pinned_seam = None;
                    st.seam_press = None;
                    st.page_anchor = None;
                    st.page_sel.clear();
                }
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                // 卷入即转正 (user ruling 2026-12-03, both
                // draft forms): the move named both versions
                // and has now landed — a draft on either side
                // formalizes in place, AFTER the landing (the
                // fixed order: formalizing first would seed
                // the endpoints and strand the pages outside
                // the versions the gesture named). A failure
                // speaks through the hook's own toast and
                // suppresses the success line; the landing
                // stands and stays undoable.
                let src_ok =
                    self.formalize_working_version(&cut.unit_id, &cut.version_id);
                let dst_ok = self.formalize_working_version(&unit_id, &dst_input);
                if src_ok && dst_ok {
                    if eff_dst != dst_input {
                        self.say(format!(
                            "已移动 {page_count} 页 · 已存入未定号草稿，发布时定号"
                        ));
                    } else {
                        self.say(format!("已移动 {page_count} 页"));
                    }
                }
            }
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
            }
        }
    }

    /// After a page leaves the open block's shown version
    /// through a drag move: the wall's slot-addressed
    /// selections retire or shift down past the removed
    /// slot (the folder drop's tail, verbatim — the
    /// reorder drop's discipline).
    pub(super) fn shift_wall_selection_after_removal(&mut self, unit_id: &str, slot: usize) {
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                st.page_anchor = None;
                st.page_sel.clear();
                if let Some(sel) = st.selected_page {
                    st.selected_page = match sel.cmp(&slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(sel - 1),
                        std::cmp::Ordering::Less => Some(sel),
                    };
                }
                if let Some(UnitVisualSel::Page(s)) = st.visual_sel {
                    st.visual_sel = match s.cmp(&slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => {
                            Some(UnitVisualSel::Page(s - 1))
                        }
                        std::cmp::Ordering::Less => Some(UnitVisualSel::Page(s)),
                    };
                }
            }
        }
    }

}
