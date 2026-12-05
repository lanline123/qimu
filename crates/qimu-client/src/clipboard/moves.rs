//! 页搬移执行：把已定计划落成跨版本移页、拆分与落墙的调用。

use super::*;

impl App {
    /// 粘贴：逐页成块 (each clipboard page becomes its own block) or
    /// 整组成块 (all pages become one multi-page block).
    /// Behind the unified arbitration (user ruling
    /// 2026-12-02 14:42) the buttons share Ctrl+V's
    /// dispatch decision; the branches below are the
    /// INTERNAL route's body.
    pub(crate) fn clip_paste(&mut self, split_into_blocks: bool) {
        // Paste log P5: the arbitration verdict is logged
        // by paste_route itself; every branch below takes
        // through clip_take / clip_source_bytes, which
        // never capture, so no resume is armed here.
        paste_log(
            "clip_paste",
            &format!(
                "entry split={split_into_blocks} ppt_clip={}",
                self.ppt_clip.is_some()
            ),
        );
        if !self.need_identity_local("粘贴") {
            return;
        }
        // Unified arbitration (user ruling 2026-12-02
        // 14:42): an External verdict delegates the whole
        // gesture to the external dispatch — host pages
        // land in its per-page form there; the buttons'
        // split/group distinction is a property of the
        // in-app fragment's landings below and does not
        // transfer. A Files verdict runs the shared file
        // landing table where this surface has a Ctrl+V
        // landing at all; without one, the standing body
        // below keeps its own answer. Neither route
        // consults or consumes a standing PendingCut. An
        // Internal verdict falls through untouched.
        match self.paste_route() {
            PasteRoute::External => {
                self.paste_dispatch_external();
                return;
            }
            PasteRoute::Files(files) => {
                if let Some(landing) = self.paste_landing() {
                    self.paste_files_landing(landing, files);
                    return;
                }
            }
            PasteRoute::Internal => {}
        }
        // Line DF1: on the canonical index surface (the index
        // page's default face) the paste buttons take the
        // face's own service paste — the one app clipboard's
        // three payloads under the face's target rules. The
        // fragment landings below key on the legacy index
        // stack; under the canonical face the Overview arm
        // would otherwise mint a legacy index out of shadow
        // state the user cannot see.
        if self.page == Page::Index && self.index.canonical_workspace {
            self.canonical_service_paste();
            return;
        }
        // In an open index detail the paste lands as ENTRIES of
        // the current index (user ruling 2026-11-27): the
        // fragment is published as content blocks through this
        // function's own machinery, then inserted through the
        // entry channel confirm_insert_pick lands through.
        if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.copy_cut_into_index_detail(&cut, split_into_blocks);
                return;
            }
            self.clip_paste_into_index(split_into_blocks);
            return;
        }
        // On the index overview (#20) the buttons take the
        // same landing as Ctrl+V (user caliber 2026-12-02:
        // pasting copied pages or a copied file on the index
        // wall creates a NEW index): fragment bytes go to the
        // overview creation with the button's own split form,
        // and a file-only clipboard falls through to the
        // whole-deck import channel, exactly paste_dispatch's
        // split. Without this divert the buttons fell into
        // the generic path below and pasted content blocks
        // into the content wall's folder instead.
        if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.copy_cut_into_index_overview(&cut, split_into_blocks);
                return;
            }
            let nonce_before = self.toast_nonce;
            match self.clip_take() {
                ClipTake::Bytes(bytes) => {
                    self.paste_into_index_overview(&bytes, split_into_blocks)
                }
                // Aligned with paste_dispatch's arm (paste
                // hardening 2026-12-02): batch11 copied the
                // silent `Failed => {}` here; it speaks now,
                // nonce-guarded like the others.
                ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
                ClipTake::Pending => {}
                ClipTake::Empty(miss) => {
                    let files =
                        qimu_bridge::platform_bridge().read_clipboard_files();
                    if files.is_empty() {
                        self.say_clip_miss(&miss);
                    } else {
                        self.paste_import_files(files, None, false);
                    }
                }
            }
            return;
        }
        // Deferred cut (stage 3): on the block detail the
        // buttons take the same move landing Ctrl+V takes
        // (move_cut_into_unit_detail resolves the version
        // seam itself, exactly like paste_into_unit_detail's
        // head hook does for the copy flow).
        if self.page == Page::Content {
            let unit_landing = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    st.deck_view == crate::content_detail::UnitDeckView::Detail
                }
                _ => false,
            };
            if unit_landing {
                if let Some(cut) = self.pending_cut_validate() {
                    // The buttons' own form rides along
                    // (split = per-page, group = whole):
                    // at a pinned version seam it decides
                    // whether the move births one version
                    // per page or a single version.
                    self.move_cut_into_unit_detail(cut, split_into_blocks);
                    return;
                }
            }
        }
        // On the block detail (#31) with a pinned VERSION
        // seam, the buttons take the seam landing (user
        // ruling 2026-12-02): the captured pages birth a new
        // version at the seam — the same landing Ctrl+V
        // takes through paste_into_unit_detail's head hook,
        // which resolves and consumes the pin. A file-only
        // clipboard cannot birth a version (a whole deck is
        // not a page set): it is refused with the direction
        // the index seams give for the same case.
        if self.page == Page::Content {
            let seam_armed = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    st.deck_view
                        == crate::content_detail::UnitDeckView::Detail
                        && st.vh_pinned_seam.is_some()
                }
                _ => false,
            };
            if seam_armed {
                match self.clip_take() {
                    ClipTake::Bytes(bytes) => {
                        self.paste_into_unit_detail_form(&bytes, split_into_blocks)
                    }
                    ClipTake::Failed => {}
                    ClipTake::Pending => {}
                    ClipTake::Empty(miss) => {
                        let files = qimu_bridge::platform_bridge()
                            .read_clipboard_files();
                        if files.is_empty() {
                            self.say_clip_miss(&miss);
                        } else {
                            self.say("整份 PPT 请到页面或索引页粘贴");
                        }
                    }
                }
                return;
            }
        }
        // On the content wall (#30) the buttons take the
        // keyboard route's landing (user ruling 2026-12-02):
        // wall_paste_seat decides the home folder and the
        // seat-before card for both shapes — the per-page
        // form through paste_into_content_wall itself, the
        // whole form through its group twin — instead of the
        // generic path below, which homes every block in the
        // wall's folder FILTER and appends it at the wall's
        // very end (in the 全部 view: the 未分类 tail group,
        // invisible from where the user stands). After the
        // landing the fresh blocks take the selection and
        // scroll into view (focus_pasted_units), the button
        // route's own visibility step.
        if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.move_cut_into_wall(cut, split_into_blocks);
                return;
            }
            let Some(bytes) = self.clip_source_bytes() else {
                return;
            };
            let created = if split_into_blocks {
                self.paste_into_content_wall(&bytes)
            } else {
                let source = self
                    .ppt_clip
                    .as_ref()
                    .map(|m| s(m, "source"))
                    .unwrap_or_default();
                let name = if source.is_empty() {
                    "剪贴板模块".to_string()
                } else {
                    source
                };
                self.paste_group_into_content_wall(&bytes, &name)
                    .map(|uid| vec![uid])
                    .unwrap_or_default()
            };
            if !created.is_empty() {
                self.focus_pasted_units(&created);
            }
            return;
        }
        let Some(bytes) = self.clip_source_bytes() else {
            return;
        };
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        // Undo (Ctrl+Z): the blocks this paste creates, in
        // either shape, recorded as one entry at the end.
        let mut created: Vec<String> = Vec::new();
        if split_into_blocks {
            let pkg = match qimu_core::pptx::Package::load(&bytes) {
                Ok(p) => p,
                Err(e) => {
                    // Paste log + voice (pastefix2b): bare
                    // msg write, same conversion as the
                    // engines above — a repeat of the same
                    // parse failure would never re-display.
                    paste_log("clip_paste", &format!("fragment load failed: {e}"));
                    self.say(format!("粘贴失败：{e}"));
                    return;
                }
            };
            let singles = match qimu_core::pptx::split(&pkg) {
                Ok(v) => v,
                Err(e) => {
                    paste_log("clip_paste", &format!("fragment split failed: {e}"));
                    self.say(format!("粘贴失败：{e}"));
                    return;
                }
            };
            // Report the same {made}/{total} accounting as
            // clip_ungroup_unit (audit M4): a page that fails to
            // serialize or publish is counted and named in the
            // summary, never silently skipped. The duplicate
            // guard (paste dedup, DESIGN §6) judges every page
            // against the pre-gesture library first: a hit page
            // is skipped, its notice persisted, and the summary
            // names the split.
            let total = singles.len();
            let pre_hits: Vec<Option<DupHit>> = singles
                .iter()
                .enumerate()
                .map(|(idx, one)| {
                    self.dup_hit_for_single(one, &clip_page_name(one, idx))
                })
                .collect();
            let hits: Vec<DupHit> =
                pre_hits.iter().flatten().cloned().collect();
            // Paste-language fix (user ruling 2026-12-05):
            // per-page source languages off the standing
            // provenance, as in paste_pages_as_blocks —
            // each block is born in its page's source
            // version language.
            let src_langs = self.clip_source_page_langs(&bytes);
            let mut made = 0usize;
            let mut failed = 0usize;
            for (idx, one) in singles.iter().enumerate() {
                if pre_hits[idx].is_some() {
                    continue;
                }
                let name = clip_page_name(one, idx);
                let Ok(b) = one.to_bytes() else {
                    failed += 1;
                    continue;
                };
                let lang = src_langs
                    .as_ref()
                    .and_then(|v| v.get(idx))
                    .cloned()
                    .flatten();
                if let Some(nid) = self.publish_bytes_as_unit(
                    &b,
                    &name,
                    "剪贴板逐页成块",
                    lang.as_deref(),
                ) {
                    made += 1;
                    created.push(nid);
                } else {
                    failed += 1;
                }
            }
            if !hits.is_empty() {
                self.persist_dup_hits(&hits);
            }
            if let Some(line) =
                paste_page_dup_say(made, hits.len(), failed, total)
            {
                self.say(line);
            } else if failed == 0 {
                self.say(format!("已逐页成块：新建 {made} 个模块"));
            } else {
                self.say(format!(
                    "逐页成块未全部完成：新建 {made}/{total} 个模块，{failed} 页失败"
                ));
            }
        } else {
            let name = if source.is_empty() {
                "剪贴板模块".to_string()
            } else {
                source.clone()
            };
            // Paste-language fix (user ruling 2026-12-05):
            // the group's language comes off the ORIGINAL
            // fragment's provenance (the filtered arm below
            // publishes a subset of it), through the shared
            // whole-form decision.
            let group_lang = self
                .clip_source_page_langs(&bytes)
                .and_then(|v| paste_group_lang(&v));
            // The duplicate guard (paste dedup, DESIGN §6 +
            // ruling 2026-12-02 10:39): the group lands
            // filtered of its duplicate pages — the plan has
            // already persisted the hit pages' notices — and
            // an all-duplicate group creates nothing.
            match self.group_paste_plan(&bytes) {
                GroupPastePlan::AsIs => {
                    if let Some(nid) = self.publish_bytes_as_unit(
                        &bytes,
                        &name,
                        "剪贴板整组成块",
                        group_lang.as_deref(),
                    ) {
                        created.push(nid);
                        // Through say() (pastefix2b): this success
                        // line was the button route's last bare msg
                        // write — a second identical group paste
                        // would have shown nothing at all.
                        self.say("已整组成块：新建 1 个模块");
                    }
                }
                GroupPastePlan::Filtered {
                    bytes: kept,
                    hits,
                    total,
                } => {
                    if let Some(nid) = self.publish_bytes_as_unit(
                        &kept,
                        &name,
                        "剪贴板整组成块",
                        group_lang.as_deref(),
                    ) {
                        created.push(nid);
                        self.say(paste_group_dup_say(total, hits.len()));
                    }
                }
                GroupPastePlan::AllDuplicate { hits, total } => {
                    self.say(paste_group_dup_say(total, hits.len()));
                }
            }
        }
        // Paste log (pastefix2b): the button route's exit —
        // what it made, and what the message seat holds as
        // it leaves (a publish failure's detail rides in
        // msg; this line keeps it attributable to this
        // gesture).
        paste_log(
            "clip_paste",
            &format!("exit created={} msg={:?}", created.len(), self.msg),
        );
        if !created.is_empty() {
            let label = if created.len() == 1 {
                "粘贴成块".to_string()
            } else {
                format!("粘贴成块（{} 个）", created.len())
            };
            self.push_undo(label, UndoAction::CreatedUnits { ids: created });
        }
        // Phase-1 (design §3.1 point 9): both paste shapes only
        // ever add units.
        self.changed(Change::Units);
    }

    // ---------------- 延迟剪切落点 (deferred cut, stage 3) ----------------

    /// The editable endpoint for one side of a page move
    /// (stage-1 contract): the version itself when it
    /// already is a draft / working version; for a sealed
    /// version (published / recalled / rejected), its
    /// rendition's working draft — fetched or seeded
    /// through the governed seed-working route, the landing
    /// reorder / insert take. Sealed rows are never
    /// rewritten in place (user ruling 2026-11-25) and the
    /// core's move primitive refuses them, so the
    /// resolution happens here, before the call. The
    /// returned id is the version the move — and every
    /// undo snapshot — must name.
    pub(crate) fn move_editable_endpoint(&mut self, version_id: &str) -> Result<String, String> {
        let snap = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(version_id))
            .ok_or_else(|| "版本不在本地库中，无法移动页面".to_string())?;
        if snap.status == "draft" || snap.status == "working" {
            return Ok(version_id.to_string());
        }
        let resp = self.call_work(
            "POST",
            &format!("/v1/renditions/{}/seed-working", snap.rendition_id),
            Some(json!({})),
        )?;
        resp.get("version")
            .map(|v| s(v, "id"))
            .filter(|x| !x.is_empty())
            .ok_or_else(|| "建立未定号草稿失败".to_string())
    }

    /// One call of the core's atomic page move (stage 1):
    /// POST /v1/versions/move-pages. Both endpoints must
    /// already be editable (see move_editable_endpoint);
    /// the core validates membership, language equality
    /// and the never-empty-source rule in one transaction
    /// and answers {moved, src_version, dst_version}.
    /// `dst_pos` addresses the target's current sequence
    /// (the post-removal sequence when src == dst); None
    /// appends at the end.
    pub(crate) fn call_move_pages(
        &mut self,
        src_version_id: &str,
        dst_version_id: &str,
        page_ids: &[String],
        dst_pos: Option<usize>,
    ) -> Result<Value, String> {
        self.call_work(
            "POST",
            "/v1/versions/move-pages",
            Some(json!({
                "src_version_id": src_version_id,
                "dst_version_id": dst_version_id,
                "page_ids": page_ids,
                "dst_pos": dst_pos,
            })),
        )
    }

    /// The batched form of the move primitive for the wall
    /// landing's per-page shape (core
    /// `move_version_pages_split`): one page each out of
    /// the source into several freshly-ensured EMPTY
    /// receiving drafts, the source split and rewritten
    /// once for the whole gesture instead of once per
    /// page. `legs` pairs each destination version with
    /// the one page it receives.
    pub(crate) fn call_move_pages_split(
        &mut self,
        src_version_id: &str,
        legs: &[(String, String)],
    ) -> Result<Value, String> {
        let legs_json: Vec<Value> = legs
            .iter()
            .map(|(dst, page)| json!({ "dst_version_id": dst, "page_id": page }))
            .collect();
        self.call_work(
            "POST",
            "/v1/versions/move-pages-split",
            Some(json!({
                "src_version_id": src_version_id,
                "legs": legs_json,
            })),
        )
    }

    /// Birth conversion for a block a page move just
    /// created (user ruling 2026-12-02, option A): once
    /// the pages have landed, the receiving working draft
    /// takes the block's first formal number IN PLACE —
    /// the publish-working machinery converts the very
    /// row the move landed in, so the undo payload's
    /// dst_version_id keeps naming it. The number mirrors
    /// the standing birth paths verbatim: a first version
    /// is 1.0.0 (the unit publish route's
    /// `None => SemVer::new(1, 0, 0)`, import's "version
    /// 1.0.0"); publish-working bases a versionless
    /// rendition on 0.0.0, so the Major bump is what
    /// lands on 1.0.0 (Minor would mint 0.1.0). A block
    /// born any other way — imported, paste-published —
    /// is a normal 1.0.0 with a cover the wall can read;
    /// a move-born block must not stay a draft-only
    /// second-class citizen (the wall's cover and
    /// follow-latest resolution both read `latest`, which
    /// never names a working draft). Err leaves the pages
    /// exactly where they landed — the caller keeps the
    /// block in its draft state and says so.
    pub(crate) fn publish_born_receiving_version(
        &mut self,
        version_id: &str,
        note: &str,
    ) -> Result<(), String> {
        self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/publish-working"),
            Some(json!({ "note": note, "bump": "major" })),
        )
        .map(|_| ())
    }

    /// The undo snapshot of a move's source side, taken
    /// against the EFFECTIVE source version (after
    /// endpoint resolution): its full page-id sequence
    /// plus one RemovedPageSnap per moved page (its
    /// current slot + its own single-page fragment), the
    /// RemoveVersionPages idiom. Err when a page does not
    /// sit in the effective source — the move could not
    /// name it there, so the gesture refuses before
    /// anything is written. (A page entity standing twice
    /// in one version resolves to its first slot, the
    /// same first-occurrence read validate() makes.)
    pub(crate) fn cut_move_snapshot(
        &mut self,
        eff_src_version_id: &str,
        page_ids: &[String],
    ) -> Result<(Vec<String>, Vec<RemovedPageSnap>), String> {
        let frag = self.version_fragment_bytes(eff_src_version_id)?;
        let total = qimu_core::pptx::Package::load(&frag)
            .map_err(|e| e.to_string())
            .and_then(|pkg| qimu_core::pptx::slides(&pkg).map_err(|e| e.to_string()))
            .map(|v| v.len())?;
        let before_ids = match fragment_page_ids(&frag) {
            Some(ids) if ids.len() == total => ids,
            _ => return Err("源版本页面标识缺失".into()),
        };
        let mut removed = Vec::with_capacity(page_ids.len());
        for page_id in page_ids {
            let Some(slot) = before_ids.iter().position(|id| id == page_id) else {
                return Err("剪切的页面已不在源版本中".into());
            };
            let one = self.clip_pick_pages(&frag, &[slot])?;
            match fragment_page_ids(&one) {
                Some(ids) if ids.len() == 1 && &ids[0] == page_id => {}
                _ => return Err("源版本页面标识缺失".into()),
            }
            removed.push(RemovedPageSnap {
                slot,
                page_id: page_id.clone(),
                frag_b64: b64e(&one),
            });
        }
        Ok((before_ids, removed))
    }

    /// Remove already-snapshotted pages from an editable
    /// (draft / working) version through the governed
    /// remove-pages channel and register the removal on
    /// the undo stack — clip_delete_working_pages' tail,
    /// shared with the cut-move completions (a cut whose
    /// pages have landed at their destination removes
    /// them from the source endpoint through this same
    /// channel, so a Ctrl+Z puts every page back at its
    /// recorded slot through the governed insert channel).
    /// The caller owns the message line and any detail
    /// reload; the snapshot pair must come from
    /// cut_move_snapshot over THIS version.
    pub(crate) fn remove_pages_with_undo(
        &mut self,
        unit_id: &str,
        version_id: &str,
        before_ids: Vec<String>,
        removed: Vec<RemovedPageSnap>,
    ) -> Result<(), String> {
        let page_ids: Vec<String> = removed.iter().map(|r| r.page_id.clone()).collect();
        let count = removed.len();
        self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/remove-pages"),
            Some(json!({ "page_ids": page_ids })),
        )?;
        self.push_undo(
            format!("移除 {count} 页"),
            UndoAction::RemoveVersionPages {
                version_id: version_id.to_string(),
                unit_id: unit_id.to_string(),
                before_ids,
                removed,
            },
        );
        self.changed(Change::Units);
        Ok(())
    }

    /// create_blank_unit without the navigation: the wall
    /// move's receiving blocks are born quietly at the
    /// seat (the gesture stays on the wall). Same payload
    /// and folder normalization as create_blank_unit. The
    /// page-move landings pass the source version's
    /// effective language as the new block's lead language:
    /// the block is born in the moved pages' own language
    /// line (its lead rendition and receiving draft take
    /// that language), never as a Chinese-stamped block
    /// silently holding foreign-language pages.
    fn create_blank_unit_quiet(
        &mut self,
        folder: &Option<String>,
        name: &str,
        lead_lang: Option<&str>,
    ) -> Option<String> {
        let r = self.call_work(
            "POST",
            "/v1/units",
            Some(json!({
                "name": name,
                "group_id": self.content.import_group,
                "folder_id": folder.clone().filter(|f| !f.is_empty()),
                "lead_lang": lead_lang,
            })),
        );
        match r {
            Ok(v) => {
                let id = if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                };
                if id.is_empty() {
                    None
                } else {
                    Some(id)
                }
            }
            Err(e) => {
                self.say(format!("新建模块失败：{e}"));
                None
            }
        }
    }

    /// #31 page-wall landing of a page dragged onto a
    /// sidebar folder row (user ruling 2026-12-02): the page
    /// MOVES out of its block into a new single-page block
    /// created in the target folder — one leg of the wall
    /// landing's shape below (blank block first, then the
    /// core's atomic move into its working version), so the
    /// page leaves the source inside the move's own
    /// transaction or not at all. Once landed, the
    /// receiving draft is converted in place into the
    /// block's first formal version (1.0.0, the standing
    /// birth number) — see
    /// publish_born_receiving_version. The source
    /// endpoint goes through move_editable_endpoint: when
    /// the wall shows a
    /// sealed (in-use published) version, the move is taken
    /// out of its seeded working draft — the published row
    /// is never rewritten in place. One undo entry
    /// (MovedVersionPages, the single leg marked
    /// dst_created_unit) takes the page back to its recorded
    /// slot and retires the created block. Only the dragged
    /// page moves: a standing multi-selection on the wall is
    /// not a drag set (the wall's drag has always carried
    /// one page), and the commit renumbers the source, so
    /// the selection retires / shifts with it — the reorder
    /// drop's discipline.
    pub(crate) fn page_folder_drop_move(&mut self, drag: PageFolderDrag, folder_id: String) {
        let fail = |this: &mut Self, e: String| {
            this.say(craft_i18n::fmt(
                tr("移动失败：{e}（源页未动）"),
                &[("e", e.as_str())],
            ));
        };
        let eff_src = match self.move_editable_endpoint(&drag.version_id) {
            Ok(v) => v,
            Err(e) => {
                fail(self, e);
                return;
            }
        };
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, std::slice::from_ref(&drag.page_id)) {
                Ok(pair) => pair,
                Err(e) => {
                    fail(self, e);
                    return;
                }
            };
        // The never-empty-source rule, checked before the
        // block is created (the core would refuse the move
        // otherwise): the source keeps at least one page.
        if src_before_ids.len() == 1 {
            self.say(tr("移动失败：不能把源版本的页面全部移走（至少保留一页）"));
            return;
        }
        let folder_name = self.folder_name(&folder_id);
        let src_name = self.unit_name(&drag.unit_id);
        // The receiving block is born in the moved page's own
        // language line: the source version's effective
        // language becomes the new block's lead language.
        let src_lang = self
            .local
            .as_ref()
            .and_then(|l| l.version_lang(&eff_src));
        let Some(new_unit) = self.create_blank_unit_quiet(
            &Some(folder_id.clone()),
            &src_name,
            src_lang.as_deref(),
        ) else {
            fail(self, tr("新建模块失败").to_string());
            return;
        };
        let dst_version = self
            .local
            .as_ref()
            .and_then(|l| l.ensure_snapshot_working_version(&new_unit))
            .map(|snap| snap.id);
        let Some(dst_version) = dst_version else {
            // No receiving version: the shell must not stay
            // behind as an orphan block.
            self.trash_add("unit", &new_unit);
            fail(self, tr("新模块没有可用的工作版本").to_string());
            return;
        };
        let dst_before_ids = self
            .local
            .as_ref()
            .and_then(|l| l.redo_snapshot_version_page_ids(&dst_version))
            .unwrap_or_default();
        if let Err(e) = self.call_move_pages(
            &eff_src,
            &dst_version,
            std::slice::from_ref(&drag.page_id),
            Some(0),
        ) {
            self.trash_add("unit", &new_unit);
            fail(self, e);
            return;
        }
        // Birth conversion (user ruling 2026-12-02,
        // option A): the new block's receiving draft takes
        // its first formal number in place, so the block
        // is born a normal 1.0.0 like an imported or
        // paste-published one. A conversion failure loses
        // nothing — the page has landed; the block simply
        // stays a draft and the summary says so.
        let born_formal = self
            .publish_born_receiving_version(&dst_version, "拖拽移动新建")
            .is_ok();
        let dst_after_ids = {
            let mut ids = dst_before_ids.clone();
            ids.insert(0, drag.page_id.clone());
            ids
        };
        self.push_undo(
            craft_i18n::fmt(
                tr("把页面移入文件夹「{folder}」"),
                &[("folder", folder_name.as_str())],
            ),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src,
                src_unit_id: drag.unit_id.clone(),
                src_before_ids,
                moved: moved_snaps,
                legs: vec![MovedPageLeg {
                    dst_version_id: dst_version,
                    dst_unit_id: new_unit,
                    dst_after_ids,
                    dst_before_ids,
                    dst_pos: 0,
                    page_ids: vec![drag.page_id.clone()],
                    dst_created_unit: true,
                }],
            },
        );
        // The commit renumbered the source version: the
        // wall's slot-addressed selections retire or shift
        // down past the removed slot (the reorder drop's
        // discipline).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == drag.unit_id {
                st.page_anchor = None;
                st.page_sel.clear();
                if let Some(sel) = st.selected_page {
                    st.selected_page = match sel.cmp(&drag.slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(sel - 1),
                        std::cmp::Ordering::Less => Some(sel),
                    };
                }
                if let Some(UnitVisualSel::Page(s)) = st.visual_sel {
                    st.visual_sel = match s.cmp(&drag.slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => {
                            Some(UnitVisualSel::Page(s - 1))
                        }
                        std::cmp::Ordering::Less => Some(UnitVisualSel::Page(s)),
                    };
                }
            }
        }
        self.reload_unit_detail(&drag.unit_id);
        self.changed(Change::Units);
        if born_formal {
            self.say(craft_i18n::fmt(
                tr("已把这一页移入文件夹「{folder}」，在其中新建为一个模块"),
                &[("folder", folder_name.as_str())],
            ));
        } else {
            self.say(craft_i18n::fmt(
                tr("已把这一页移入文件夹「{folder}」，在其中新建为一个模块（暂为草稿，未能生成正式版本）"),
                &[("folder", folder_name.as_str())],
            ));
        }
    }

    /// #30 wall landing of a deferred cut (stage 3): the
    /// cut pages MOVE onto the wall as new blocks — one
    /// blank block per page in the per-page form, one
    /// block for the whole set in the group form — each
    /// block created empty and filled through the core's
    /// atomic move, so a page leaves the source inside
    /// the move's own transaction or not at all (never a
    /// copy-then-delete by hand, and the batch-15
    /// duplicate guard is never engaged: no fragment is
    /// published here). Every receiving block is then
    /// born formal in place (its draft takes 1.0.0, the
    /// standing birth number — publish_born_receiving_
    /// version). The per-page form lands through ONE
    /// batched core call (move_version_pages_split): the
    /// source is split and rewritten once for the whole
    /// gesture, however many pages it carries; the group
    /// form keeps the single-leg move it always had. The
    /// whole gesture records ONE undo entry
    /// (MovedVersionPages, one leg per created block) and
    /// consumes the record only when every leg has
    /// landed; a preparation failure stops the gesture
    /// before any page moves — legs already prepared
    /// still land, the record stands for the pages still
    /// in the source, and the summary says exactly that.
    pub(crate) fn move_cut_into_wall(&mut self, cut: PendingCut, split_into_blocks: bool) {
        // Effective source + its snapshot first: an early
        // refusal must leave even the wall's seam pin
        // standing (the seat is only resolved once the
        // move is known to be attemptable).
        let eff_src = match self.move_editable_endpoint(&cut.version_id) {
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
        // The never-empty-source rule, checked before any
        // block is created (the core would refuse the last
        // leg mid-gesture otherwise).
        if src_before_ids.len() == cut.page_ids.len() {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let (folder, before) = self.wall_paste_seat();
        let src_name = self.unit_name(&cut.unit_id);
        // Every receiving block is born in the cut pages' own
        // language line (the source version's effective
        // language as the blocks' lead language) — see
        // page_folder_drop_move.
        let src_lang = self
            .local
            .as_ref()
            .and_then(|l| l.version_lang(&eff_src));
        let leg_pages: Vec<Vec<String>> = if split_into_blocks {
            cut.page_ids.iter().map(|id| vec![id.clone()]).collect()
        } else {
            vec![cut.page_ids.clone()]
        };
        // Phase 1 — prepare every receiving block (blank
        // block + ensured receiving draft) BEFORE any page
        // moves. A preparation failure stops the
        // preparation; the blocks already prepared still
        // land in phase 2, the rest of the pages stay in
        // the source — the standing partial-landing
        // discipline, with the move itself now atomic.
        let mut prepared: Vec<(String, String, Vec<String>)> = Vec::new();
        let mut fail_note: Option<String> = None;
        for leg in &leg_pages {
            let Some(unit_id) =
                self.create_blank_unit_quiet(&folder, &src_name, src_lang.as_deref())
            else {
                fail_note = Some("新建模块失败".into());
                break;
            };
            let dst_version = self
                .local
                .as_ref()
                .and_then(|l| l.ensure_snapshot_working_version(&unit_id))
                .map(|snap| snap.id);
            let Some(dst_version) = dst_version else {
                // No receiving version: the shell must not
                // stay behind as an orphan block. Quiet
                // trash (undo_trash_created's direct POST):
                // the user never saw this shell, so it gets
                // no delete toast, no trash undo entry and
                // no refresh of its own — trash_add would
                // give it all three.
                let _ = self.undo_trash_created("unit", std::slice::from_ref(&unit_id));
                fail_note = Some("新模块没有可用的工作版本".into());
                break;
            };
            prepared.push((unit_id, dst_version, leg.clone()));
        }
        // Phase 2 — land the pages, then convert each
        // receiving draft into its block's first formal
        // version in place. A conversion failure never
        // loses a page: the block stays a draft and the
        // summary counts it (`unformal`).
        let mut legs: Vec<MovedPageLeg> = Vec::new();
        let mut created: Vec<String> = Vec::new();
        let mut landed_pages = 0usize;
        let mut unformal = 0usize;
        if split_into_blocks {
            if !prepared.is_empty() {
                let batch: Vec<(String, String)> = prepared
                    .iter()
                    .map(|(_, dst, pages)| (dst.clone(), pages[0].clone()))
                    .collect();
                match self.call_move_pages_split(&eff_src, &batch) {
                    Ok(_) => {
                        for (unit_id, dst_version, pages) in &prepared {
                            landed_pages += pages.len();
                            created.push(unit_id.clone());
                            if self
                                .publish_born_receiving_version(
                                    dst_version,
                                    "剪切移动新建",
                                )
                                .is_err()
                            {
                                unformal += 1;
                            }
                            legs.push(MovedPageLeg {
                                dst_version_id: dst_version.clone(),
                                dst_unit_id: unit_id.clone(),
                                dst_after_ids: pages.clone(),
                                dst_before_ids: Vec::new(),
                                dst_pos: 0,
                                page_ids: pages.clone(),
                                dst_created_unit: true,
                            });
                        }
                    }
                    Err(e) => {
                        // The batch is atomic: nothing
                        // landed, so no prepared shell may
                        // stay behind — all of them go to the
                        // recycle bin quietly, in one call
                        // (see phase 1's note).
                        let shells: Vec<String> = prepared
                            .iter()
                            .map(|(unit_id, _, _)| unit_id.clone())
                            .collect();
                        let _ = self.undo_trash_created("unit", &shells);
                        fail_note = Some(e);
                    }
                }
            }
        } else if let Some((unit_id, dst_version, pages)) = prepared.into_iter().next() {
            let dst_before_ids = self
                .local
                .as_ref()
                .and_then(|l| l.redo_snapshot_version_page_ids(&dst_version))
                .unwrap_or_default();
            match self.call_move_pages(&eff_src, &dst_version, &pages, Some(0)) {
                Ok(_) => {
                    landed_pages += pages.len();
                    created.push(unit_id.clone());
                    if self
                        .publish_born_receiving_version(&dst_version, "剪切移动新建")
                        .is_err()
                    {
                        unformal += 1;
                    }
                    legs.push(MovedPageLeg {
                        dst_version_id: dst_version.clone(),
                        dst_unit_id: unit_id.clone(),
                        dst_after_ids: {
                            let mut ids = dst_before_ids.clone();
                            for (i, pid) in pages.iter().enumerate() {
                                ids.insert(i, pid.clone());
                            }
                            ids
                        },
                        dst_before_ids,
                        dst_pos: 0,
                        page_ids: pages.clone(),
                        dst_created_unit: true,
                    });
                }
                Err(e) => {
                    let _ = self.undo_trash_created("unit", std::slice::from_ref(&unit_id));
                    fail_note = Some(e);
                }
            }
        }
        if legs.is_empty() {
            // Nothing landed (any created shell was
            // trashed above): the record stands and the
            // source is untouched.
            self.changed(Change::Units);
            let note = fail_note.unwrap_or_else(|| "未知错误".into());
            self.say(format!("移动失败：{note}（源页未动）"));
            return;
        }
        // The undo payload names only the pages that
        // actually landed (their snaps ride along).
        let landed_ids: Vec<String> = legs
            .iter()
            .flat_map(|l| l.page_ids.iter().cloned())
            .collect();
        let moved_kept: Vec<RemovedPageSnap> = moved_snaps
            .iter()
            .filter(|r| landed_ids.contains(&r.page_id))
            .cloned()
            .collect();
        self.push_undo(
            format!("移动 {landed_pages} 页到模块墙"),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src,
                src_unit_id: cut.unit_id.clone(),
                src_before_ids,
                moved: moved_kept,
                legs,
            },
        );
        let seat_failed = self.seat_created_units(&created, &folder, &before);
        self.focus_pasted_units(&created);
        self.changed(Change::Units);
        let blocks = created.len();
        // Birth-conversion degrade, stated plainly: a
        // block counted here holds its pages as an
        // unnumbered draft because its conversion to a
        // first formal version failed.
        let formal_note = if unformal > 0 {
            format!("（其中 {unformal} 个模块暂为草稿，未能生成正式版本）")
        } else {
            String::new()
        };
        if landed_pages == cut.page_ids.len() {
            self.clear_pending_cut();
            if seat_failed {
                self.say(format!(
                    "已移动 {landed_pages} 页：新建 {blocks} 个模块（落座失败，已留在文件夹末尾）{formal_note}"
                ));
            } else {
                self.say(format!(
                    "已移动 {landed_pages} 页：新建 {blocks} 个模块{formal_note}"
                ));
            }
        } else {
            let note = fail_note.unwrap_or_else(|| "未知错误".into());
            self.say(format!(
                "移动未全部完成（{note}）：已移动 {landed_pages}/{} 页，其余仍在源版本，待剪切保留{formal_note}",
                cut.page_ids.len()
            ));
        }
    }
}
