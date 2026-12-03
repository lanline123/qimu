use super::*;

// 转正与版本卡拖拽：草稿转正、合并、跨版本搬页。

impl App {
    /// 卷入即转正 (user ruling 2026-12-03): when a drag /
    /// cut / copy gesture is about to trigger a binding or
    /// a grouping that NAMES a version, a draft caught in
    /// the gesture — as the source or as the target — first
    /// formalizes IN PLACE (the same row keeps its id, so
    /// every reference the gesture is about to write stays
    /// valid), and only then does the gesture land. Drafts
    /// the gesture does not touch are never formalized.
    /// BOTH draft forms count (scope ruling 2026-12-03
    /// 10:36): the working draft takes its number through
    /// the standing publish-working channel, and a parked
    /// draft (status "draft") through its own publish-draft
    /// channel. Since the unnumbered-draft ruling
    /// (2026-12-03), BOTH forms are unnumbered, so both
    /// take their number at this publish, by the same bump
    /// (see formalize_bump): there is no preallocated
    /// number left to keep. Returns whether the caller may
    /// proceed: a version that is not a draft needs
    /// nothing and passes; a failed publish refuses the
    /// gesture with its own toast, before anything else
    /// has moved. The formalization itself records NO undo
    /// entry — publishing is not undoable anywhere in this
    /// app, and the gesture's own undo (bindings removal,
    /// the merge inverse) restores page content while the
    /// version keeps the number it took.
    pub(super) fn formalize_working_version(
        &mut self,
        unit_id: &str,
        version_id: &str,
    ) -> bool {
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            // Nothing can be verified — and nothing may be
            // published blind (core would refuse a
            // non-working version anyway). The gesture
            // proceeds unformalized, exactly as it did
            // before this rule existed.
            return true;
        };
        let Some(version) = find_version(&detail, version_id) else {
            return true;
        };
        let status = s(version, "status");
        if status == "draft" {
            // Parked draft: publish-draft WITH the shared
            // formalize bump (the empty note leaves the
            // draft's stored note standing).
            let bump = formalize_bump(&detail, version_id);
            return match self.call_work(
                "POST",
                &format!("/v1/versions/{version_id}/publish-draft"),
                Some(json!({ "note": "", "bump": bump })),
            ) {
                Ok(_) => true,
                Err(e) => {
                    self.say(format!("草稿转正失败：{e}（动作未执行）"));
                    false
                }
            };
        }
        if status != "working" {
            return true;
        }
        let bump = formalize_bump(&detail, version_id);
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/publish-working"),
            Some(json!({ "note": "", "bump": bump })),
        ) {
            Ok(_) => true,
            Err(e) => {
                self.say(format!("草稿转正失败：{e}（动作未执行）"));
                false
            }
        }
    }

    /// Binding same-number (user ruling 2026-12-03): the
    /// binding-involvement sibling of
    /// formalize_working_version. When a BINDING gesture
    /// (never a merge or a move — those keep the standing
    /// helper) catches a draft, the draft formalizes in
    /// place exactly as there, with one difference: a draft
    /// whose binding counterpart already carries a number
    /// takes the COUNTERPART's number verbatim (core's
    /// matched publish) instead of bumping, so the bound
    /// pair shares one number while the binding stands.
    /// Since the unnumbered-draft ruling (2026-12-03) BOTH
    /// draft forms are unnumbered, so the matched path now
    /// serves the parked draft (publish-draft with
    /// match_version_id) exactly as it serves the working
    /// draft; a pair of still-unnumbered drafts resolves
    /// like a pair of working drafts — the side formalized
    /// first bumps, the second matches it. `partner` names
    /// the counterpart version (its unit may differ —
    /// cross-block binding); `partner_number` lets a caller
    /// that has JUST formalized the counterpart within this
    /// same gesture pass the number it took, since the open
    /// frame's cached detail would still show the
    /// counterpart unnumbered. Returns the number the
    /// version carries afterwards ("" when it carries none
    /// — not a draft, or unverifiable), or None when a
    /// publish failed: the failure toast is already spoken
    /// and the gesture must stop, exactly as with
    /// formalize_working_version.
    pub(super) fn formalize_bind_version(
        &mut self,
        unit_id: &str,
        version_id: &str,
        partner: Option<(&str, &str)>,
        partner_number: Option<&str>,
    ) -> Option<String> {
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            // Unverifiable: proceed unformalized, the
            // standing posture (see formalize_working_version).
            return Some(String::new());
        };
        let Some(version) = find_version(&detail, version_id) else {
            return Some(String::new());
        };
        let status = s(version, "status");
        if status != "draft" && status != "working" {
            return Some(s(version, "semver"));
        }
        // Resolve the counterpart's number — the caller's
        // fresh override first, else the counterpart's own
        // row as its store reports it now. Only a PUBLISHED
        // counterpart lends its number: drafts are
        // unnumbered (2026-12-03) and have none to lend, so
        // a still-unnumbered counterpart lends nothing and
        // this draft takes the standing bump — the
        // counterpart, formalized after it in the same
        // gesture, then matches THIS number in turn.
        let match_num: Option<String> = partner_number
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let (p_unit, p_vid) = partner?;
                let p_detail = self.unit_detail_snapshot(p_unit)?;
                let pv = find_version(&p_detail, p_vid)?;
                let pst = s(pv, "status");
                let num = s(pv, "semver");
                if pst == "normal" && !num.is_empty() {
                    Some(num)
                } else {
                    None
                }
            });
        // The draft's own publish channel: publish-draft for
        // the parked form, publish-working for the working
        // form — both accept the matched number the same
        // way since the unnumbered-draft ruling.
        let route = if status == "draft" {
            format!("/v1/versions/{version_id}/publish-draft")
        } else {
            format!("/v1/versions/{version_id}/publish-working")
        };
        if let (Some((_, p_vid)), Some(_)) = (partner, &match_num) {
            return match self.call_work(
                "POST",
                &route,
                Some(json!({ "note": "", "match_version_id": p_vid })),
            ) {
                Ok(resp) => Some(
                    resp.get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default(),
                ),
                Err(e) => {
                    self.say(format!("草稿转正失败：{e}（动作未执行）"));
                    None
                }
            };
        }
        let bump = formalize_bump(&detail, version_id);
        match self.call_work(
            "POST",
            &route,
            Some(json!({ "note": "", "bump": bump })),
        ) {
            Ok(resp) => Some(
                resp.get("version")
                    .map(|v| s(v, "semver"))
                    .unwrap_or_default(),
            ),
            Err(e) => {
                self.say(format!("草稿转正失败：{e}（动作未执行）"));
                None
            }
        }
    }

    /// Version card dropped onto another version card
    /// (user ruling 2026-12-03): the source version's
    /// pages run through the standing page-level language
    /// split — the merge gestures' own semantics, widened
    /// from one page to the whole version. Different
    /// language: every source page binds to the target's
    /// pages in sequence order (overflow onto the target's
    /// last page, bind_split_batch's caliber) and the
    /// source stands untouched. Same language: every page
    /// moves into the target （成组） and the source
    /// dissolves — see merge_version_card_same_lang. A
    /// working draft on either side formalizes first
    /// （卷入即转正）; an unresolved language on either
    /// side refuses the whole gesture — a card drop never
    /// half-lands on a guess.
    pub(super) fn drag_merge_version_card(
        &mut self,
        unit_id: &str,
        source_version_id: &str,
        target_version_id: &str,
    ) {
        if source_version_id == target_version_id {
            self.say("源版本与目标版本相同，未执行");
            return;
        }
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("并入失败：无法读取模块（源版本未动）");
            return;
        };
        let (Some(src_lang), Some(dst_lang)) = (
            detail_version_lang(&detail, source_version_id),
            detail_version_lang(&detail, target_version_id),
        ) else {
            self.say("并入失败：无法确认版本语言（源版本未动）");
            return;
        };
        if src_lang != dst_lang {
            // Binding involvement: both sides formalize
            // through the matched channel (binding
            // same-number, user ruling 2026-12-03) — the
            // side formalized second takes the first side's
            // resulting number, so the bound pair shares
            // one number whichever side carried one first.
            let Some(src_num) = self.formalize_bind_version(
                unit_id,
                source_version_id,
                Some((unit_id, target_version_id)),
                None,
            ) else {
                return;
            };
            let ov = (!src_num.is_empty()).then_some(src_num.as_str());
            if self
                .formalize_bind_version(
                    unit_id,
                    target_version_id,
                    Some((unit_id, source_version_id)),
                    ov,
                )
                .is_none()
            {
                return;
            }
            let anchor_ids =
                detail_version_page_ids(&detail, target_version_id).unwrap_or_default();
            let src_ids =
                detail_version_page_ids(&detail, source_version_id).unwrap_or_default();
            if anchor_ids.is_empty() {
                self.say("绑定失败：目标版本没有页面可配对（源版本未动）");
                return;
            }
            if src_ids.is_empty() {
                self.say("绑定失败：源版本没有页面可绑定");
                return;
            }
            let source_pages: Vec<(String, i64)> = src_ids
                .iter()
                .enumerate()
                .map(|(idx, pid)| (pid.clone(), idx as i64))
                .collect();
            let total = source_pages.len();
            let (landed, added) = self.bind_split_batch(
                unit_id,
                target_version_id,
                anchor_ids.len(),
                0,
                unit_id,
                source_version_id,
                &source_pages,
            );
            if landed == 0 {
                self.say("绑定失败：绑定未能写入（源版本未动）");
                return;
            }
            self.push_bind_split_undo(unit_id, added);
            self.reload_unit_detail(unit_id);
            self.changed(Change::Units);
            if landed < total {
                self.say(format!(
                    "已绑定 {landed}/{total} 页（{}，语言不同未并入页面）· 源版本保留",
                    lang_display_name(&src_lang)
                ));
            } else {
                self.say(format!(
                    "已将 {total} 页按序绑定（{}，语言不同未并入页面）· 源版本保留",
                    lang_display_name(&src_lang)
                ));
            }
            return;
        }
        // Merge involvement: the standing formalize, one
        // number per side — same-number is a binding-only
        // rule and never reaches a merge.
        if !self.formalize_working_version(unit_id, source_version_id) {
            return;
        }
        if !self.formalize_working_version(unit_id, target_version_id) {
            return;
        }
        self.merge_version_card_same_lang(
            unit_id,
            source_version_id,
            target_version_id,
            &detail,
        );
    }

    /// The same-language half of the version-card drop:
    /// the source version's whole page sequence appends
    /// into the target's editable endpoint (a published
    /// target receives through its seeded working draft —
    /// the standing move governance, never an in-place
    /// rewrite of a published row) through the governed
    /// insert channel, and the source then dissolves
    /// through the standing version delete (its publish
    /// pin guard included). A refused dissolve rolls the
    /// insert back out, so the gesture is atomic-or-
    /// nothing. The undo is ONE MergedVersion entry: the
    /// source's full capture (row + tags + bindings, taken
    /// before the insert) against the endpoint's pre /
    /// post rows — core's undo writes the endpoint back
    /// and resurrects the source exactly (the #30 card
    /// merge's snapshot discipline, one version over).
    fn merge_version_card_same_lang(
        &mut self,
        unit_id: &str,
        source_version_id: &str,
        target_version_id: &str,
        detail: &Value,
    ) {
        // The local snapshots are taken one at a time and
        // owned outright — no store borrow may be held
        // across the &mut self landings between them (the
        // drag_move_page_to_version discipline).
        let snap_full = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version_full(source_version_id));
        let Some((src_row, src_tags, src_bindings)) = snap_full else {
            self.say("并入失败：源版本不在本地库中（源版本未动）");
            return;
        };
        let src_ids =
            detail_version_page_ids(detail, source_version_id).unwrap_or_default();
        if src_ids.is_empty() {
            self.say("并入失败：源版本没有页面可并入");
            return;
        }
        let eff_dst = match self.move_editable_endpoint(target_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("并入失败：{e}（源版本未动）"));
                return;
            }
        };
        if eff_dst == source_version_id {
            self.say("并入失败：目标版本的草稿即来源版本（未执行）");
            return;
        }
        let snap_pre = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(&eff_dst));
        let Some(dst_pre) = snap_pre else {
            self.say("并入失败：目标版本不在本地库中（源版本未动）");
            return;
        };
        let frag = match self.version_fragment_bytes(source_version_id) {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("并入失败：{e}（源版本未动）"));
                return;
            }
        };
        if let Err(e) = self.call_work(
            "POST",
            &format!("/v1/versions/{eff_dst}/insert-pages"),
            Some(json!({
                "at": dst_pre.page_count.max(0) as usize,
                "data_base64": b64e(&frag),
            })),
        ) {
            self.say(format!("并入失败：{e}（源版本未动）"));
            return;
        }
        // The insert landed. From here the gesture must
        // either complete (dissolve + undo entry) or roll
        // the insert back out — never strand a copy.
        let rollback_insert = |app: &mut Self| {
            let _ = app.call_work(
                "POST",
                &format!("/v1/versions/{eff_dst}/remove-pages"),
                Some(json!({ "page_ids": src_ids })),
            );
        };
        let snap_post = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(&eff_dst));
        let Some(dst_post) = snap_post else {
            rollback_insert(self);
            self.say("并入失败：无法记录目标版本状态（源版本未动）");
            return;
        };
        if let Err(e) = self.call_work(
            "POST",
            &format!("/v1/versions/{source_version_id}/delete"),
            None,
        ) {
            rollback_insert(self);
            self.say(format!("并入失败：{e}（源版本未动）"));
            return;
        }
        let n = src_ids.len();
        self.push_undo(
            format!("并入版本（{n} 页）"),
            UndoAction::MergedVersion {
                unit_id: unit_id.to_string(),
                src: src_row,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            },
        );
        self.reload_unit_detail(unit_id);
        self.changed(Change::Units);
        if eff_dst != target_version_id {
            self.say(format!(
                "已将源版本全部 {n} 页并入目标版本的未定号草稿（源版本已消解）"
            ));
        } else {
            self.say(format!("已将源版本全部 {n} 页并入目标版本（源版本已消解）"));
        }
    }

    /// Page-wall drag dropped on a version card (user
    /// supplement 2026-12-02): the one dragged page moves
    /// into the target version — through both versions'
    /// editable endpoints (a published target receives
    /// through its seeded working draft; the page lands
    /// in the draft only), appended at the target's end —
    /// with the folder drop's discipline verbatim:
    /// atomic move or nothing, the never-empty source
    /// refused up front, one MovedVersionPages undo
    /// entry, the wall's selection shifting with the
    /// commit.
    pub(super) fn drag_move_page_to_version(
        &mut self,
        unit_id: &str,
        src_version_id: &str,
        page_id: &str,
        slot: usize,
        target_version_id: &str,
    ) {
        // Language split (user ruling 2026-12-02): a page
        // dropped on a version of ANOTHER language does not
        // move — it binds to that version's pages, paired by
        // sequence order (its own ordinal, clamped to the
        // target's last page), and stays in its own version.
        // An unresolved language on either side refuses the
        // whole gesture (user ruling 2026-12-03 18:51,
        // aligning this path with the version-card drop):
        // a page whose language cannot be confirmed never
        // silently degrades into the plain move below.
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("移动失败：无法读取模块（源页未动）");
            return;
        };
        let (Some(src_lang), Some(dst_lang)) = (
            detail_version_lang(&detail, src_version_id),
            detail_version_lang(&detail, target_version_id),
        ) else {
            self.say("移动失败：无法确认版本语言（源页未动）");
            return;
        };
        if src_lang != dst_lang {
                    let anchor_ids =
                        detail_version_page_ids(&detail, target_version_id)
                            .unwrap_or_default();
                    if anchor_ids.is_empty() {
                        self.say(tr("绑定失败：目标版本没有页面可配对（源页未动）"));
                        return;
                    }
                    // 卷入即转正 (user ruling 2026-12-03):
                    // the binding names both versions, so a
                    // working draft on either side takes its
                    // number first, in place, before the
                    // binding lands — through the matched
                    // channel (binding same-number, user
                    // ruling 2026-12-03), so the pair shares
                    // one number. A failed formalization
                    // stops the gesture with its own toast.
                    let Some(src_num) = self.formalize_bind_version(
                        unit_id,
                        src_version_id,
                        Some((unit_id, target_version_id)),
                        None,
                    ) else {
                        return;
                    };
                    let ov = (!src_num.is_empty()).then_some(src_num.as_str());
                    if self
                        .formalize_bind_version(
                            unit_id,
                            target_version_id,
                            Some((unit_id, src_version_id)),
                            ov,
                        )
                        .is_none()
                    {
                        return;
                    }
                    let anchor_slot = slot.min(anchor_ids.len() - 1);
                    let (landed, added) = self.bind_split_batch(
                        unit_id,
                        target_version_id,
                        anchor_ids.len(),
                        anchor_slot,
                        unit_id,
                        src_version_id,
                        &[(page_id.to_string(), slot as i64)],
                    );
                    if landed == 0 {
                        self.say(tr("绑定失败：绑定未能写入（源页未动）"));
                        return;
                    }
                    self.push_bind_split_undo(unit_id, added);
                    self.reload_unit_detail(unit_id);
                    self.changed(Change::Units);
                    self.say(craft_i18n::fmt(
                        tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页（语言不同，未并入页面）"),
                        &[
                            ("from", &(anchor_slot + 1).to_string()),
                            ("lang", &lang_display_name(&src_lang)),
                            ("to", &(slot + 1).to_string()),
                        ],
                    ));
                    return;
        }
        let page_ids = [page_id.to_string()];
        let eff_src = match self.move_editable_endpoint(src_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let eff_dst = match self.move_editable_endpoint(target_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        if eff_src == eff_dst {
            self.say("页面已在此版本，未移动");
            return;
        }
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, &page_ids) {
                Ok(pair) => pair,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
        if src_before_ids.len() == 1 {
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
        let dst_pos = dst_before_ids.len();
        if let Err(e) = self.call_move_pages(&eff_src, &eff_dst, &page_ids, None) {
            self.say(format!("移动失败：{e}（源页未动）"));
            return;
        }
        let mut dst_after_ids = dst_before_ids.clone();
        dst_after_ids.push(page_id.to_string());
        self.push_undo(
            "移动 1 页".to_string(),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src.clone(),
                src_unit_id: unit_id.to_string(),
                src_before_ids,
                moved: moved_snaps,
                legs: vec![MovedPageLeg {
                    dst_version_id: eff_dst.clone(),
                    dst_unit_id: unit_id.to_string(),
                    dst_before_ids,
                    dst_after_ids,
                    dst_pos,
                    page_ids: page_ids.to_vec(),
                    dst_created_unit: false,
                }],
            },
        );
        self.shift_wall_selection_after_removal(unit_id, slot);
        self.reload_unit_detail(unit_id);
        self.changed(Change::Units);
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the move named both versions and the page
        // has now landed — a draft on either side formalizes
        // in place. AFTER the landing, on purpose (the
        // diagnosis' fixed order): formalizing first would
        // turn the version normal, and the editable-endpoint
        // rule would then divert the page into a fresh seed,
        // stranding it outside the very version the gesture
        // grouped it with; the source is symmetric (its page
        // must leave the draft itself, not a seed of its
        // published form). A failed formalization speaks
        // through the hook's own toast and suppresses the
        // success line; the landing itself stands and stays
        // undoable.
        let src_ok = self.formalize_working_version(unit_id, src_version_id);
        let dst_ok = self.formalize_working_version(unit_id, target_version_id);
        if src_ok && dst_ok {
            if eff_dst != target_version_id {
                self.say("已移动 1 页 · 已存入未定号草稿，发布时定号");
            } else {
                self.say("已移动 1 页");
            }
        }
    }

    /// Page-wall drag dropped on a version seam band
    /// (user supplement 2026-12-02): the seam births a
    /// new version holding only the dragged page, and
    /// the page then leaves the source endpoint through
    /// the governed remove channel — the drag form of
    /// the cut seam paste's move completion, with the
    /// same pre-flight (endpoint, snapshot, never-empty)
    /// before any birth and the same honest degrade (a
    /// failed removal leaves the page in the source and
    /// the born version standing as a copy).
    pub(super) fn drag_move_page_to_seam(
        &mut self,
        unit_id: &str,
        src_version_id: &str,
        page_id: &str,
        slot: usize,
        rendition_id: &str,
        seat: usize,
    ) {
        // Language split (user ruling 2026-12-02): a page
        // dropped on a seam of ANOTHER language's line does
        // not birth a version there — it binds to the seam
        // base version's pages instead, paired by sequence
        // order, and stays in its own version. An
        // unresolved language on either side refuses the
        // whole gesture (user ruling 2026-12-03 18:51,
        // aligning this path with the version-card drop):
        // a page whose language cannot be confirmed never
        // silently degrades into the birth + move below.
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("移动失败：无法读取模块（源页未动）");
            return;
        };
        let line_lang = rendition_rows(&detail)
            .iter()
            .find(|r| r.rendition_id == rendition_id)
            .map(|r| {
                let code = lang_code_of(&r.lang);
                if code.is_empty() {
                    "zh".to_string()
                } else {
                    code
                }
            });
        let (Some(src_lang), Some(line_lang)) = (
            detail_version_lang(&detail, src_version_id),
            line_lang,
        ) else {
            self.say("移动失败：无法确认版本语言（源页未动）");
            return;
        };
        if src_lang != line_lang {
                    let anchor = seam_anchor_version(&detail, rendition_id, seat);
                    let Some((anchor_vid, anchor_ids)) = anchor else {
                        self.say(tr("绑定失败：目标版本线没有页面可配对（源页未动）"));
                        return;
                    };
                    if anchor_ids.is_empty() {
                        self.say(tr("绑定失败：目标版本没有页面可配对（源页未动）"));
                        return;
                    }
                    // 卷入即转正 (user ruling 2026-12-03):
                    // the seam bind names the source version
                    // and the anchor — a working draft on
                    // either side takes its number first,
                    // through the matched channel (binding
                    // same-number, user ruling 2026-12-03).
                    let Some(src_num) = self.formalize_bind_version(
                        unit_id,
                        src_version_id,
                        Some((unit_id, anchor_vid.as_str())),
                        None,
                    ) else {
                        return;
                    };
                    let ov = (!src_num.is_empty()).then_some(src_num.as_str());
                    if self
                        .formalize_bind_version(
                            unit_id,
                            &anchor_vid,
                            Some((unit_id, src_version_id)),
                            ov,
                        )
                        .is_none()
                    {
                        return;
                    }
                    let anchor_slot = slot.min(anchor_ids.len() - 1);
                    let (landed, added) = self.bind_split_batch(
                        unit_id,
                        &anchor_vid,
                        anchor_ids.len(),
                        anchor_slot,
                        unit_id,
                        src_version_id,
                        &[(page_id.to_string(), slot as i64)],
                    );
                    if landed == 0 {
                        self.say(tr("绑定失败：绑定未能写入（源页未动）"));
                        return;
                    }
                    self.push_bind_split_undo(unit_id, added);
                    self.reload_unit_detail(unit_id);
                    self.changed(Change::Units);
                    self.say(craft_i18n::fmt(
                        tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页（语言不同，未并入页面）"),
                        &[
                            ("from", &(anchor_slot + 1).to_string()),
                            ("lang", &lang_display_name(&src_lang)),
                            ("to", &(slot + 1).to_string()),
                        ],
                    ));
                    return;
        }
        let page_ids = [page_id.to_string()];
        let eff_src = match self.move_editable_endpoint(src_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, &page_ids) {
                Ok(pair) => pair,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
        if src_before_ids.len() == 1 {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let Some(snap) = moved_snaps.first() else {
            return;
        };
        let bytes = match b64d(&snap.frag_b64) {
            Ok(b) => b,
            Err(_) => {
                self.say("移动失败：页面片段损坏（源页未动）");
                return;
            }
        };
        let born = self.paste_birth_at_seam(
            &bytes,
            unit_id.to_string(),
            rendition_id.to_string(),
            seat,
            false,
        );
        if born == 0 {
            // The birth spoke for itself; the source is
            // untouched.
            return;
        }
        match self.remove_pages_with_undo(unit_id, &eff_src, src_before_ids, moved_snaps) {
            Ok(()) => {
                self.shift_wall_selection_after_removal(unit_id, slot);
                self.msg = format!("{} · 源页已移走，移动完成", self.msg);
                self.reload_unit_detail(unit_id);
            }
            Err(e) => {
                self.msg = format!(
                    "{} · 源页移除失败（{e}），该页按复制处理",
                    self.msg
                );
            }
        }
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the gesture named the source version and
        // its page now stands in the born version — a draft
        // source formalizes in place, after the removal leg
        // (formalizing first would seed the endpoint and
        // the page would leave the seed, not the draft).
        // The born version needs nothing (numbered at
        // birth). A failed formalization speaks through the
        // hook's own toast; the landing stands.
        self.formalize_working_version(unit_id, src_version_id);
    }

}
