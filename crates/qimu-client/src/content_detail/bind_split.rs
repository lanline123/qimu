use super::*;

// 绑定分流的剪切/复制/搬入：按页语言分流成组或成绑。

impl App {
    /// The language-split landing shared by the #31 merge
    /// gestures (user ruling 2026-12-02): the incoming pages
    /// do NOT join the target's page wall — each is bound to
    /// a page of the anchor version, paired by sequence
    /// order (incoming page k pairs with anchor page k;
    /// incoming pages past the anchor's end all pair with
    /// its last page — one anchor page may hold many bound
    /// pages). The incoming pages stay in their own block;
    /// nothing is removed anywhere. Rows land through the
    /// plain binding doors (same-unit, or cross with the
    /// page entity named) — deliberately NOT through
    /// apply_page_binding, whose occupation replacement is
    /// #105 / bind-panel semantics: a merge-split binds
    /// additionally, it never steals a page another binding
    /// holds. `pair_offset` is the batch position this
    /// call's first page holds in a wider incoming batch
    /// (a copy split binds per source group; the pairing
    /// counts the whole different-language batch, so a
    /// later group continues where the earlier one left
    /// off); a drag split passes the drop slot so the
    /// binding lands on the page the drop — and its toast —
    /// names, not the first page. Returns (landed,
    /// added_ids): pairs standing at the end (pre-existing
    /// rows count as landed, never as added) and the ids
    /// this call minted.
    pub(super) fn bind_split_batch(
        &mut self,
        owner_unit_id: &str,
        anchor_version_id: &str,
        anchor_len: usize,
        pair_offset: usize,
        source_unit_id: &str,
        source_version_id: &str,
        source_pages: &[(String, i64)],
    ) -> (usize, Vec<String>) {
        let total = source_pages.len();
        if total == 0 || anchor_len == 0 {
            return (0, Vec::new());
        }
        let before = self.fetch_page_bindings(owner_unit_id).unwrap_or_default();
        let before_ids: Vec<String> = before.iter().map(|b| s(b, "id")).collect();
        let stands = |rows: &[Value], from_slot: i64, to_slot: i64| {
            rows.iter().any(|b| {
                s(b, "from_version_id") == anchor_version_id
                    && i(b, "from_slot") == from_slot
                    && s(b, "to_version_id") == source_version_id
                    && i(b, "to_slot") == to_slot
            })
        };
        let mut landed = 0usize;
        for (k, (page_id, src_slot)) in source_pages.iter().enumerate() {
            let anchor_slot = (pair_offset + k).min(anchor_len - 1) as i64;
            if stands(&before, anchor_slot, *src_slot) {
                landed += 1;
                continue;
            }
            let mut body = json!({
                "from_version_id": anchor_version_id,
                "from_slot": anchor_slot,
                "to_version_id": source_version_id,
                "to_slot": src_slot,
            });
            if source_unit_id != owner_unit_id {
                body["to_page_id"] = json!(page_id);
            }
            if self
                .call_work(
                    "POST",
                    &format!("/v1/units/{owner_unit_id}/page-bindings"),
                    Some(body),
                )
                .is_ok()
            {
                landed += 1;
            }
        }
        if landed == 0 {
            return (0, Vec::new());
        }
        let after = self.fetch_page_bindings(owner_unit_id).unwrap_or_default();
        let mut added_ids: Vec<String> = Vec::new();
        for (k, (_, src_slot)) in source_pages.iter().enumerate() {
            let anchor_slot = (pair_offset + k).min(anchor_len - 1) as i64;
            if let Some(row) = after.iter().find(|b| {
                !before_ids.contains(&s(b, "id"))
                    && s(b, "from_version_id") == anchor_version_id
                    && i(b, "from_slot") == anchor_slot
                    && s(b, "to_version_id") == source_version_id
                    && i(b, "to_slot") == *src_slot
            }) {
                let id = s(row, "id");
                if !added_ids.contains(&id) {
                    added_ids.push(id);
                }
            }
        }
        (landed, added_ids)
    }

    /// One Ctrl+Z entry for a landed split batch (the
    /// standing binding-write undo shape, D10): the undo
    /// drops the minted rows and nothing else — the pages
    /// and both blocks are never touched by it.
    pub(super) fn push_bind_split_undo(&mut self, owner_unit_id: &str, added_ids: Vec<String>) {
        if added_ids.is_empty() {
            return;
        }
        let n = added_ids.len();
        self.push_undo(
            format!("绑定 {n} 页"),
            UndoAction::PageBindings {
                unit_id: owner_unit_id.to_string(),
                removed: Vec::new(),
                added_ids,
            },
        );
    }

    /// A deferred cut's language-split attempt at one #31
    /// landing (user ruling 2026-12-02). None = not a split
    /// case — the languages match or could not be positively
    /// resolved — and the caller falls through to the
    /// standing merge path untouched. Some(()) = the split
    /// spoke for itself: fully landed (the record is
    /// consumed WITHOUT removing any page — a binding is a
    /// reference, the source block stands untouched), or
    /// refused / partial (the record and the seam pin stand,
    /// exactly like a refused move).
    fn cut_bind_split(
        &mut self,
        cut: &PendingCut,
        open_unit_id: &str,
        anchor: &CutBindAnchor,
    ) -> Option<()> {
        let open_detail = self.unit_detail_snapshot(open_unit_id)?;
        let src_detail = if cut.unit_id == open_unit_id {
            open_detail.clone()
        } else {
            self.unit_detail_snapshot(&cut.unit_id)?
        };
        let src_lang = detail_version_lang(&src_detail, &cut.version_id)?;
        let src_page_ids = detail_version_page_ids(&src_detail, &cut.version_id)?;
        let mut source_pages: Vec<(String, i64)> = Vec::new();
        for pid in &cut.page_ids {
            let slot = src_page_ids.iter().position(|p| p == pid)? as i64;
            source_pages.push((pid.clone(), slot));
        }
        let (anchor_vid, anchor_ids, anchor_lang) = match anchor {
            CutBindAnchor::Seam {
                rendition_id,
                seat,
            } => {
                let (vid, ids) = seam_anchor_version(&open_detail, rendition_id, *seat)?;
                let lang = detail_version_lang(&open_detail, &vid)?;
                (vid, ids, lang)
            }
            CutBindAnchor::Version { version_id } => {
                let ids = detail_version_page_ids(&open_detail, version_id)?;
                let lang = detail_version_lang(&open_detail, version_id)?;
                (version_id.clone(), ids, lang)
            }
        };
        if src_lang == anchor_lang {
            return None;
        }
        if anchor_ids.is_empty() {
            self.say(tr("绑定失败：目标版本没有页面可配对（源页未动，待剪切保留）"));
            return Some(());
        }
        // 卷入即转正 (user ruling 2026-12-03): the cut's
        // binding names the source version and the anchor —
        // a working draft on either side takes its number
        // first, in place, through the matched channel
        // (binding same-number, user ruling 2026-12-03) so
        // the pair shares one number. A failed
        // formalization refuses the split like any refused
        // landing: the record and the source pages stand.
        let Some(src_num) = self.formalize_bind_version(
            &cut.unit_id,
            &cut.version_id,
            Some((open_unit_id, anchor_vid.as_str())),
            None,
        ) else {
            return Some(());
        };
        let ov = (!src_num.is_empty()).then_some(src_num.as_str());
        if self
            .formalize_bind_version(
                open_unit_id,
                &anchor_vid,
                Some((cut.unit_id.as_str(), cut.version_id.as_str())),
                ov,
            )
            .is_none()
        {
            return Some(());
        }
        let total = source_pages.len();
        let (landed, added) = self.bind_split_batch(
            open_unit_id,
            &anchor_vid,
            anchor_ids.len(),
            0,
            &cut.unit_id,
            &cut.version_id,
            &source_pages,
        );
        if landed == 0 {
            self.say(tr("绑定失败：绑定未能写入（源页未动，待剪切保留）"));
            return Some(());
        }
        self.push_bind_split_undo(open_unit_id, added);
        if landed < total {
            self.msg = craft_i18n::fmt(
                tr("已绑定 {landed}/{total} 页（语言不同，按绑定处理）· 剪切未完成：待剪切保留"),
                &[
                    ("landed", &landed.to_string()),
                    ("total", &total.to_string()),
                ],
            );
            self.reload_unit_detail(open_unit_id);
            self.changed(Change::Units);
            return Some(());
        }
        self.clear_pending_cut();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.pinned_seam = None;
            st.seam_press = None;
            st.page_anchor = None;
            st.page_sel.clear();
        }
        self.reload_unit_detail(open_unit_id);
        self.changed(Change::Units);
        self.say(craft_i18n::fmt(
            tr("已将 {total} 页按序绑定（{lang}，语言不同未并入页面）· 源页保留，剪切完成"),
            &[
                ("total", &total.to_string()),
                ("lang", &lang_display_name(&src_lang)),
            ],
        ));
        Some(())
    }

    /// A copy gesture's language split at one #31 landing
    /// (user ruling 2026-12-02 23:28, extending the merge
    /// split to copy-paste). None = not a split case — no
    /// standing copy provenance for this fragment, a
    /// language that could not be positively resolved, an
    /// anchor with no pages to pair with, or every page
    /// already the anchor's language — and the caller runs
    /// the standing paste path on the whole fragment,
    /// untouched. Some(rest) = the split spoke: the
    /// different-language pages are bound (one undo step
    /// for the whole batch, the cut split's shape), and
    /// the caller lands only rest.same_indices through the
    /// standing path — or finishes on the note alone when
    /// none remain. The provenance record is never
    /// consumed (a copy pastes again; the source pages
    /// never move), and a partial bind is reported as it
    /// stands while the anchor-language pages still land.
    pub(super) fn copy_bind_split(
        &mut self,
        bytes: &[u8],
        open_unit_id: &str,
        anchor: &CutBindAnchor,
    ) -> Option<CopySplitRest> {
        let record = self.clip_copy_source_validate(bytes)?;
        if record.cut {
            // The split is a COPY gesture (paste-language
            // fix, user ruling 2026-12-05): a cut now
            // registers provenance too, but only so its
            // pastes can attribute source languages — the
            // source blocks are in the recycle bin, and
            // binding their pages into the anchor (with
            // the formalization that rides along) is not
            // the cut's meaning. The standing paste path
            // below takes the fragment whole, as it did
            // before cuts registered anything.
            return None;
        }
        let open_detail = self.unit_detail_snapshot(open_unit_id)?;
        let (anchor_vid, anchor_ids, anchor_lang) = match anchor {
            CutBindAnchor::Seam {
                rendition_id,
                seat,
            } => {
                let (vid, ids) = seam_anchor_version(&open_detail, rendition_id, *seat)?;
                let lang = detail_version_lang(&open_detail, &vid)?;
                (vid, ids, lang)
            }
            CutBindAnchor::Version { version_id } => {
                let ids = detail_version_page_ids(&open_detail, version_id)?;
                let lang = detail_version_lang(&open_detail, version_id)?;
                (version_id.clone(), ids, lang)
            }
        };
        if anchor_ids.is_empty() {
            return None;
        }
        // Every page's source language and slot resolved
        // up front: the split is only ever decided on
        // positively-known languages (the merge split's
        // standing discipline), so any miss retires the
        // whole split, never half of it.
        let mut src_details: Vec<(String, Value)> = Vec::new();
        let mut resolved: Vec<(String, i64)> = Vec::with_capacity(record.pages.len());
        for (page_id, src_unit, src_version) in &record.pages {
            let pos = match src_details.iter().position(|(u, _)| u == src_unit) {
                Some(p) => p,
                None => {
                    let detail = self.unit_detail_snapshot(src_unit)?;
                    src_details.push((src_unit.clone(), detail));
                    src_details.len() - 1
                }
            };
            let detail = &src_details[pos].1;
            let lang = detail_version_lang(detail, src_version)?;
            let ids = detail_version_page_ids(detail, src_version)?;
            let slot = ids.iter().position(|p| p == page_id)? as i64;
            resolved.push((lang, slot));
        }
        let mut same_indices: Vec<usize> = Vec::new();
        // The different-language pages, grouped by source
        // (unit, version) with fragment order kept; the
        // pair offset walks the whole different-language
        // batch, so pairing runs by the batch's sequence
        // order exactly as the cut split pairs its batch.
        let mut groups: Vec<((String, String), Vec<(String, i64)>)> = Vec::new();
        let mut diff_langs: Vec<String> = Vec::new();
        for (idx, ((page_id, src_unit, src_version), (lang, slot))) in
            record.pages.iter().zip(resolved.iter()).enumerate()
        {
            if *lang == anchor_lang {
                same_indices.push(idx);
            } else {
                if !diff_langs.contains(lang) {
                    diff_langs.push(lang.clone());
                }
                let key = (src_unit.clone(), src_version.clone());
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, pages)) => pages.push((page_id.clone(), *slot)),
                    None => groups.push((key, vec![(page_id.clone(), *slot)])),
                }
            }
        }
        if groups.is_empty() {
            return None;
        }
        // 卷入即转正 (user ruling 2026-12-03): the copy's
        // bindings name the anchor and every different-
        // language source version — a working draft on any
        // side takes its number first, in place, through
        // the matched channel (binding same-number, user
        // ruling 2026-12-03): with ONE source group the
        // anchor pairs with that source; with several, the
        // anchor formalizes first and every source then
        // matches the anchor's resulting number, so the
        // whole bound set shares one number. A failed
        // formalization halts the split like a failed bind
        // write (the standing halt shape below): nothing is
        // pasted, the copy itself stands.
        let anchor_partner = if groups.len() == 1 {
            Some((groups[0].0 .0.as_str(), groups[0].0 .1.as_str()))
        } else {
            None
        };
        let Some(anchor_num) = self.formalize_bind_version(
            open_unit_id,
            &anchor_vid,
            anchor_partner,
            None,
        ) else {
            return Some(CopySplitRest {
                same_indices: Vec::new(),
                note: String::new(),
                halt: true,
            });
        };
        for ((src_unit, src_version), _) in &groups {
            let ov = (!anchor_num.is_empty()).then_some(anchor_num.as_str());
            if self
                .formalize_bind_version(
                    src_unit,
                    src_version,
                    Some((open_unit_id, anchor_vid.as_str())),
                    ov,
                )
                .is_none()
            {
                return Some(CopySplitRest {
                    same_indices: Vec::new(),
                    note: String::new(),
                    halt: true,
                });
            }
        }
        let diff_total: usize = groups.iter().map(|(_, p)| p.len()).sum();
        let mut landed = 0usize;
        let mut added_all: Vec<String> = Vec::new();
        let mut pair_offset = 0usize;
        for ((src_unit, src_version), pages) in &groups {
            let (n, added) = self.bind_split_batch(
                open_unit_id,
                &anchor_vid,
                anchor_ids.len(),
                pair_offset,
                src_unit,
                src_version,
                pages,
            );
            landed += n;
            added_all.extend(added);
            pair_offset += pages.len();
        }
        if landed == 0 {
            self.say(tr("绑定失败：绑定未能写入（未粘贴）"));
            return Some(CopySplitRest {
                same_indices: Vec::new(),
                note: String::new(),
                halt: true,
            });
        }
        self.push_bind_split_undo(open_unit_id, added_all);
        let names = diff_langs
            .iter()
            .map(|l| lang_display_name(l))
            .collect::<Vec<_>>()
            .join("、");
        let note = if landed < diff_total {
            craft_i18n::fmt(
                tr("已绑定 {landed}/{total} 页（{names}，语言不同未并入页面）· 源页保留"),
                &[
                    ("landed", &landed.to_string()),
                    ("total", &diff_total.to_string()),
                    ("names", &names),
                ],
            )
        } else {
            craft_i18n::fmt(
                tr("已将 {landed} 页按序绑定（{names}，语言不同未并入页面）· 源页保留"),
                &[("landed", &landed.to_string()), ("names", &names)],
            )
        };
        Some(CopySplitRest {
            same_indices,
            note,
            halt: false,
        })
    }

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
            // Language split (user ruling 2026-12-02): cut
            // pages of another language do not birth versions
            // in this line — they bind to the seam base
            // version's pages instead, and the cut completes
            // as a binding. A None from the split (same
            // language, or the languages could not be
            // positively resolved) falls through to the
            // birth + move below, untouched.
            if self
                .cut_bind_split(
                    &cut,
                    &unit_id,
                    &CutBindAnchor::Seam {
                        rendition_id: rid.clone(),
                        seat,
                    },
                )
                .is_some()
            {
                return;
            }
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
        // Language split (user ruling 2026-12-02): cut
        // pages of another language do not move into the
        // targeted version — they bind to its pages instead,
        // paired by sequence order, and stay in their own
        // block. A None from the split (same language, or
        // the languages could not be positively resolved)
        // falls through to the move below, untouched.
        if self
            .cut_bind_split(
                &cut,
                &unit_id,
                &CutBindAnchor::Version {
                    version_id: dst_input.clone(),
                },
            )
            .is_some()
        {
            return;
        }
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
