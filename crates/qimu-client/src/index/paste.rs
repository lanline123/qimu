//! 索引条目剪贴板：条目复制/剪切、粘贴落点与 PPT 插入（自 index.rs 纯搬移）。

use super::*;

impl App {
    /// The open index detail's effective entry selection, for
    /// the deck bar (count / delete / cut / copy light on it).
    pub(crate) fn idx_entry_targets(&self) -> Vec<usize> {
        match self.index.stack.top() {
            IndexFrame::Detail(d) => d.entry_targets(),
            _ => Vec::new(),
        }
    }

    /// Deck-bar / Delete-key removal of the index detail's
    /// selected entries: the entries leave the index through a
    /// commit; the content blocks themselves are untouched —
    /// entry removal is not a trash operation (the prototype's
    /// delete-entry semantics, and the five-kind ruling's
    /// index-entry face).
    pub(crate) fn idx_remove_selected_entries(&mut self) {
        let positions = self.idx_entry_targets();
        if positions.is_empty() {
            return;
        }
        let mut es = self.current_entries();
        let mut sorted = positions;
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        for p in sorted {
            if p < es.len() {
                es.remove(p);
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.entry_anchor = None;
            d.entry_sel.clear();
            d.confirm_remove_entry = None;
        }
        // The card 删除's sibling seat (user ruling
        // 2026-12-05 12:43): the set is the original
        // entries (current_entries), so this removal is
        // an entry op — it passes while a switched view
        // stands and re-applies the switch.
        self.commit_entries_entry_op(es, "删除条目");
    }

    /// Copy / cut index entries through the PPT clipboard
    /// channel (user ruling 2026-11-27 — the existing channel,
    /// not a new one): the fragment is assembled from each
    /// selected entry's RESOLVED version, restricted to its
    /// excerpt pages when the entry carries excerpt_slots,
    /// through the same split + assemble machinery
    /// clip_bytes_from_units uses. A cut additionally removes
    /// the entries from the source index once the clipboard
    /// holds their pages; the content blocks stay in the
    /// library. Returns full success, like clip_copy_units.
    pub(crate) fn clip_copy_entries(&mut self, positions: &[usize], cut: bool) -> bool {
        let what = if cut { "剪切条目" } else { "复制条目" };
        if !self.need_identity_local(what) {
            return false;
        }
        if positions.is_empty() {
            self.say("先选中条目");
            return false;
        }
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.detail.clone(),
            _ => return false,
        };
        let resolved = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for &pos in positions {
            let Some(row) = resolved.get(pos) else {
                self.say("选中的条目已不存在");
                return false;
            };
            let entry = row.get("entry").cloned().unwrap_or(json!({}));
            let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
            let name = row
                .get("unit_name")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !ver.is_object() {
                self.say(format!("条目「{name}」没有可用版本，无法{what}"));
                return false;
            }
            let vid = s(&ver, "id");
            let frag = match self.version_fragment_bytes(&vid) {
                Ok(b) => b,
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            };
            let effective = match entry.get("excerpt_slots").and_then(|x| x.as_array()) {
                Some(slots) if !slots.is_empty() => {
                    let pages = excerpt_positions_json(&ver, slots);
                    match self.clip_pick_pages(&frag, &pages) {
                        Ok(b) => b,
                        Err(e) => {
                            self.say(format!("{what}失败：{e}"));
                            return false;
                        }
                    }
                }
                _ => frag,
            };
            let pkg = match qimu_core::pptx::Package::load(&effective) {
                Ok(p) => p,
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            };
            match qimu_core::pptx::split(&pkg) {
                Ok(parts) => singles.extend(parts),
                Err(e) => {
                    self.say(format!("{what}失败：{e}"));
                    return false;
                }
            }
        }
        if singles.is_empty() {
            self.say("没有可复制的页面");
            return false;
        }
        let bytes = match qimu_core::assemble::assemble(&singles)
            .and_then(|p| p.to_bytes().map_err(|e| e.to_string()))
        {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("{what}失败：{e}"));
                return false;
            }
        };
        let label = if positions.len() == 1 {
            resolved
                .get(positions[0])
                .and_then(|r| r.get("unit_name"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string()
        } else {
            format!("{} 个条目", positions.len())
        };
        if !self.clip_store(&bytes, &label, false, "in_app") {
            return false;
        }
        if !cut {
            return true;
        }
        let mut es = self.current_entries();
        let mut sorted = positions.to_vec();
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        for p in sorted {
            if p < es.len() {
                es.remove(p);
            }
        }
        self.commit_entries(es, "剪切条目");
        true
    }

    /// The open index detail's flattened page-entity id
    /// sequence (every entry's resolved pages, in entry
    /// order) — the duplicate guard's view of the index.
    /// A page whose version payload carries no entity id
    /// contributes "" and can never be part of a verified
    /// duplicate run.
    fn index_detail_page_ids(&self) -> Vec<String> {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return Vec::new(),
        };
        let values: std::collections::HashMap<String, Vec<String>> =
            version_value_map(detail)
                .iter()
                .map(|(vid, v)| (vid.clone(), version_page_ids(v)))
                .collect();
        let count = detail["resolved_entries"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        let positions: Vec<usize> = (0..count).collect();
        detail_entry_pages(detail, &positions)
            .iter()
            .map(|p| {
                values
                    .get(&p.version_id)
                    .and_then(|ids| ids.get(p.slot))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Paste into the open index detail: publish the clipboard
    /// fragment as content block(s) (clip_paste's own split /
    /// group shapes and page naming), then append entries for
    /// the new blocks to the current index through the insert
    /// commit — the landing confirm_insert_pick uses.
    /// Like the insert confirm, this records no undo entry:
    /// entry commits carry their own history in the index's
    /// commit graph.
    /// Paste into the open index at the plan's landing
    /// (paste plan §2.4 — the #7c caliber change): just after
    /// the effective selection, else the end. The append this
    /// used to be survives only as the no-selection default.
    /// A pinned insertion seam (B line, user ruling
    /// 2026-12-02) outranks the selection rule: while a pin
    /// stands, the paste lands at the seam.
    pub(crate) fn clip_paste_into_index(&mut self, split_into_blocks: bool) {
        // Internal channel (dual-channel separation
        // 2026-12-02): the take inside serves the in-app
        // fragment only and never starts a bridge capture,
        // so no resume is armed here any more. (The
        // external dispatch reaches this same landing after
        // its capture has been stored into the in-app
        // clipboard, so the replay-free read below picks
        // the captured pages up from the store.)
        let at = self.idx_seam_landing();
        self.clip_paste_into_index_inner(split_into_blocks, at);
    }

    /// The open index detail's pinned insertion seam, if one
    /// stands (B line): the position a strip click pinned,
    /// read from the detail frame.
    pub(super) fn idx_pinned_seam(&self) -> Option<usize> {
        match self.index.stack.top() {
            IndexFrame::Detail(d) => d.pinned_seam,
            _ => None,
        }
    }

    /// The landing every position-less insertion into the
    /// open index detail resolves through (B line): the
    /// pinned seam when one stands, else the paste plan
    /// §2.4 rule (just after the effective selection), else
    /// None — the end.
    pub(super) fn idx_seam_landing(&self) -> Option<usize> {
        self.idx_pinned_seam()
            .or_else(|| self.idx_entry_targets().into_iter().max().map(|m| m + 1))
    }

    /// Paste into the open index at an explicit entry
    /// position — the insert strip's 粘贴到此位 (paste plan
    /// §2.3).
    pub(super) fn clip_paste_into_index_at(
        &mut self,
        at: usize,
        split_into_blocks: bool,
    ) {
        // Internal channel (dual-channel separation
        // 2026-12-02): no capture, no resume arming — see
        // clip_paste_into_index.
        self.clip_paste_into_index_inner(split_into_blocks, Some(at));
    }

    /// Whole-PPT file insertion into the open index detail
    /// (B line, user ruling 2026-12-02): one .pptx file's
    /// pages go through the import channel — the A line's
    /// shared backend (import_deck_pinned_entries: pages
    /// land in the page library deduped, uncategorized) —
    /// and the pinned entries it returns are spliced into
    /// THIS index at the seam landing (idx_seam_landing),
    /// in file page order. The index only ever holds the
    /// entries; the content lives in the library. A backend
    /// Err is atomic (nothing imported, nothing committed)
    /// and is said as it stands.
    pub(super) fn clip_insert_pptx_bytes_into_index(&mut self, filename: &str, bytes: &[u8]) {
        let deck = match self.import_deck_pinned_entries(filename, bytes) {
            Ok(d) => d,
            Err(e) => {
                self.say(format!("导入 PPT 失败：{e}"));
                return;
            }
        };
        if deck.entries.is_empty() {
            return;
        }
        let mut es = self.current_entries();
        let mut seat = self
            .idx_seam_landing()
            .map(|a| a.min(es.len()))
            .unwrap_or(es.len());
        for e in deck.entries {
            es.insert(seat, e);
            seat += 1;
        }
        self.commit_entries_insert(es, "插入 PPT");
    }

    /// The file-shaped callers of the insertion above: the
    /// CF_HDROP paste route (clipboard.rs) and the insert
    /// strip's file choice. Files validate one by one
    /// (paste_import_files' rule: a moved/deleted or
    /// non-.pptx path is named and skipped, never a batch
    /// rollback); each good file inserts through its own
    /// commit, in the order given.
    pub(crate) fn clip_insert_pptx_files_into_index(&mut self, files: Vec<std::path::PathBuf>) {
        let mut bad: Vec<String> = Vec::new();
        for f in files {
            let ok = f
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
                && f.is_file();
            if !ok {
                bad.push(
                    f.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                );
                continue;
            }
            match std::fs::read(&f) {
                Ok(bytes) => {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.clip_insert_pptx_bytes_into_index(&name, &bytes);
                }
                Err(e) => {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.say(craft_i18n::fmt(
                        tr("读取「{name}」失败：{e}"),
                        &[("name", name.as_str()), ("e", e.to_string().as_str())],
                    ));
                }
            }
        }
        if !bad.is_empty() {
            self.say(format!("{} 不是可导入的 PPT 文件，已跳过", bad.join("、")));
        }
    }

    fn clip_paste_into_index_inner(
        &mut self,
        split_into_blocks: bool,
        at: Option<usize>,
    ) {
        // Insert opening (user ruling 2026-12-04 01:43,
        // 乙): paste into the open detail is insert-class
        // and lands through the insert commit below, so
        // the switched view no longer refuses it here.
        // (This funnel once refused while switched because
        // paste publishes blocks before it commits
        // entries, and the standing commit gate would have
        // stranded those blocks half-landed; the insert
        // commit passes while switched, so nothing
        // strands.)
        let Some(bytes) = self.clip_source_bytes() else {
            return;
        };
        self.clip_paste_bytes_into_index(&bytes, split_into_blocks, at);
    }

    /// The entry-insertion body the index detail's FRAGMENT
    /// routes land through (clipboard paste, strip paste):
    /// the duplicate guard, the entry derivation and the
    /// commit at `at`.
    ///
    /// ALIGNMENT CLOSED (user layered-paste caliber
    /// 2026-12-02, deviation 1): the per-page form runs
    /// through the SAME shared backend as whole-PPT file
    /// insertion — import_deck_pinned_entries with the
    /// fragment bytes as the 「剪贴板.pptx」 deck. Pages land
    /// in the page library through the import channel
    /// (deduped; a page the library already holds resolves
    /// to the version that holds it, history included) and
    /// every entry PINS that resolved version. The fragment
    /// route no longer publishes fresh blocks per page, so
    /// the same gesture — file or fragment — lands the same
    /// way. The backend's failure caliber is atomic and is
    /// said as 粘贴失败：… here, this body's standing voice.
    /// The whole form keeps its ruled shape (the fragment
    /// publishes as ONE multi-page block — the 整组 caliber
    /// the #30 wall's whole-form button also runs), but its
    /// entry now pins the version the publish created
    /// instead of following latest: every entry this body
    /// writes is a pinned reference. The seam / selection
    /// landing (the callers' `at`) and the same-order
    /// duplicate guard below stay at this layer.
    fn clip_paste_bytes_into_index(
        &mut self,
        bytes: &[u8],
        split_into_blocks: bool,
        at: Option<usize>,
    ) {
        // Duplicate guard (paste phase 2 item 3): the
        // whole segment already sits in this index's
        // flattened page sequence, in order — pasting it
        // again would double it in silence. Checked before
        // anything is published, so a refused paste leaves
        // no orphan blocks.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = self.index_detail_page_ids();
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该索引中（同序），未重复粘贴",
                        frag.len()
                    );
                    return;
                }
            }
        }
        let mut es = self.current_entries();
        let mut seat = at.map(|a| a.min(es.len())).unwrap_or(es.len());
        if split_into_blocks {
            // Per-page form — the shared backend (see the
            // doc above). Its entries are consumed verbatim,
            // in deck order, spliced at the seat; the
            // backend's whole-deck `duplicate` report is the
            // overview creation's concern, not this
            // landing's (the file route ignores it too).
            let deck = match self.import_deck_pinned_entries("剪贴板.pptx", bytes) {
                Ok(d) => d,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            if deck.entries.is_empty() {
                self.msg = "粘贴失败：新建模块暂无可用版本".into();
                return;
            }
            for e in deck.entries {
                es.insert(seat, e);
                seat += 1;
            }
        } else {
            // Whole form — one multi-page block, one entry
            // pinned to the version the publish created.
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
            // Paste-language fix (user ruling 2026-12-05):
            // the whole-form block is born in its source
            // group's language, off the fragment's standing
            // provenance (the shared whole-form decision).
            let group_lang = self
                .clip_source_page_langs(bytes)
                .and_then(|v| paste_group_lang(&v));
            let Some(nid) = self.publish_bytes_as_unit(
                bytes,
                &name,
                "剪贴板整组成块",
                group_lang.as_deref(),
            ) else {
                return;
            };
            // Resolve the new block's list item into its
            // entry (the same derivation the insert pick
            // uses), pinned to the version the publish
            // created: the pick's version id, with the
            // semver read off the same rendition latest.
            let list = match self.call_work("GET", "/v1/units", None) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            let items = list
                .get("units")
                .and_then(|u| u.as_array())
                .cloned()
                .unwrap_or_default();
            let item = items.iter().find(|it| {
                it.get("unit")
                    .map(|u| s(u, "id") == nid)
                    .unwrap_or(false)
            });
            let entry = item.and_then(|it| {
                let pick = self.insert_pick_for_item(it)?;
                let latest = it
                    .get("renditions")
                    .and_then(|r| r.as_array())
                    .and_then(|arr| {
                        arr.iter()
                            .find(|r| {
                                r.get("latest").map(|l| l.is_object()).unwrap_or(false)
                            })
                            .and_then(|r| r.get("latest"))
                            .cloned()
                    })
                    .unwrap_or(json!({}));
                Some(json!({
                    "unit_id": pick.unit_id,
                    "rendition_id": pick.rendition_id,
                    "policy": { "locked": { "version_id": pick.version_id } },
                    "locked_semver": s(&latest, "semver"),
                    "excerpt_slots": Value::Null,
                }))
            });
            let Some(entry) = entry else {
                self.msg = "粘贴失败：新建模块暂无可用版本".into();
                return;
            };
            es.insert(seat, entry);
        }
        self.commit_entries_insert(es, "粘贴条目");
    }

    /// #20 detail landing of a deferred cut (stage 3):
    /// the open index's insertion seam is a COPY seat by
    /// the stage-3 ruling — the cut pages publish into the
    /// index as new blocks through the ordinary body, the
    /// source pages stay, and the record is NOT consumed
    /// (it can still be moved into a block afterwards, and
    /// creating an index must never consume it). The
    /// fragment the record pairs with is the cut pages
    /// (stage 2); the bytes come straight from that
    /// recorded fragment (clip_cut_fragment_bytes,
    /// internalclip fix 2026-12-02) — the landing consumes
    /// the record's OWN pages, never a fresh take.
    pub(crate) fn copy_cut_into_index_detail(&mut self, cut: &PendingCut, split_into_blocks: bool) {
        // The deferred-cut landing into the open detail
        // writes entries like every other paste route —
        // insert-class, so it lands while switched too
        // (user ruling 2026-12-04 01:43, 乙).
        paste_log(
            "clip_paste",
            &format!(
                "deferred cut degrades to copy at index detail: {} pages",
                cut.page_ids.len()
            ),
        );
        let Some(bytes) = self.clip_cut_fragment_bytes() else {
            return;
        };
        let at = self.idx_seam_landing();
        let msg_before = self.msg.clone();
        self.clip_paste_bytes_into_index(&bytes, split_into_blocks, at);
        self.note_cut_degraded_copy(&msg_before);
    }

    /// #20 overview landing of a deferred cut (stage 3):
    /// pasting here creates a NEW index, which by the
    /// stage-3 ruling must never consume the record — the
    /// same degrade as the detail seam: the pages land as
    /// a copy through the ordinary creation, the source
    /// pages stay, the record stands.
    pub(crate) fn copy_cut_into_index_overview(
        &mut self,
        cut: &PendingCut,
        split_into_blocks: bool,
    ) {
        paste_log(
            "clip_paste",
            &format!(
                "deferred cut degrades to copy at index overview: {} pages",
                cut.page_ids.len()
            ),
        );
        let Some(bytes) = self.clip_cut_fragment_bytes() else {
            return;
        };
        let msg_before = self.msg.clone();
        self.paste_into_index_overview(&bytes, split_into_blocks);
        self.note_cut_degraded_copy(&msg_before);
    }

    /// The degrade note for a cut pasted into an index
    /// (stage 3): the landing bodies speak their failures
    /// into msg （粘贴失败… / …未重复… / the no-library
    /// refusal) and their successes through the commit
    /// summary, which moves msg. When msg moved and names
    /// no failure, the paste landed — append the part the
    /// summary cannot know: this was a cut, handled as a
    /// copy, and the record still stands.
    fn note_cut_degraded_copy(&mut self, msg_before: &str) {
        if self.msg != msg_before
            && !self.msg.starts_with("粘贴失败")
            && !self.msg.contains("未重复")
            && !self.msg.contains("无法保存到索引")
        {
            self.say("剪切到索引按复制处理：源页保留，待剪切未消费");
        }
    }

    /// Paste landing on the index overview (#20, paste plan
    /// §3 #7; extended by the user caliber of 2026-12-02 —
    /// 「复制一整个 PPT 文件，或者 PPT 内的某几页，粘贴进来，
    /// 成为一个新的索引」): the overview has no page sequence
    /// of its own, so a paste is always a creation — the
    /// pages land in the page library and become a NEW index
    /// in page order, scoped company like the combine path's
    /// creation. Both paste entries land here: Ctrl+V (always
    /// the per-page form, resolved through the shared import
    /// backend — pages import folder-less into 未分类 and
    /// each entry pins the version the import resolved) and
    /// the deck-bar buttons (their own split flag — the
    /// 整组 form publishes the fragment as ONE multi-page
    /// block homed in 未分类 and the index holds its single
    /// entry). The index's folder home is the sidebar folder context,
    /// captured the way act_new_index captures it: a real
    /// folder is an explicit choice and becomes the home;
    /// 全部 / 未分类 (None / Some("")) fall through to
    /// folder_id None （未分类）. The name takes the
    /// clipboard's source label when it names one (a bridge
    /// capture reads 「PowerPoint 剪贴板」). On success the
    /// paste lands on the new index's detail — the landing
    /// the create-index confirm takes.
    pub(crate) fn paste_into_index_overview(
        &mut self,
        bytes: &[u8],
        split_into_blocks: bool,
    ) {
        // Architecture guard (user ruling 2026-12-02): with
        // no local library open, a paste here would create
        // the index — and, on the whole-form branch below,
        // publish its block — on the server. Index content
        // must never touch the server, so the landing refuses
        // as a whole, before any branch can write. The
        // per-page branch is covered by the shared backend's
        // own refusal as well; this gate is what stops the
        // whole-form publish path (which never calls the
        // backend) and the local duplicate lookup that
        // precedes it, and it keeps the refusal to one
        // message for every form.
        if self.local.is_none() {
            self.msg = tr("本地库未打开，无法保存到索引（请重启启幕或检查本地库状态）").to_string();
            return;
        }
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        // Resolve the fragment into the new index's entries;
        // the two forms resolve differently (see each branch)
        // and share only the creation tail below.
        let entries: Vec<Value> = if split_into_blocks {
            // Per-page form — the shared index-PPT backend
            // (indexseam A-line, importing.rs): the fragment
            // runs through the PPT import channel, whose stage
            // 1 registers every page as a content-addressed
            // entity in the page library (folder-less —
            // 未分类; a page the library already holds is
            // reused, never stored twice; a page held by an
            // older version resolves to THAT version), and
            // every page comes back as an entry PINNED to the
            // version the import resolved it to. Consumed
            // verbatim — this landing never re-derives
            // entries, and the backend's failure caliber is
            // atomic (no per-page partial success).
            let resolved =
                match self.import_deck_pinned_entries("剪贴板.pptx", bytes) {
                    Ok(r) => r,
                    Err(e) => {
                        self.msg = if e.starts_with("导入失败") {
                            e
                        } else {
                            format!("粘贴失败：{e}")
                        };
                        return;
                    }
                };
            // Whole-deck duplicate, reported by the backend's
            // staged open on RESOLVED page sequences: the same
            // sequence already lives in an index, so minting
            // this one would twin it in silence — refused,
            // with the existing index named (the caliber the
            // fingerprint seq guard set for this landing; the
            // pasted pages themselves stay imported — the
            // import channel's landing is the library's,
            // independent of this index).
            if let Some(dup) = &resolved.duplicate {
                self.msg = format!(
                    "同样的页序已存在索引「{}」，未重复新建",
                    s(dup, "index_name")
                );
                return;
            }
            resolved.entries
        } else {
            // Whole form: the fragment publishes as ONE
            // multi-page block homed in 未分类
            // (clip_paste_into_index's whole-form naming and
            // note) and the index holds its single entry,
            // derived the way the insert pick derives it. The
            // fingerprint sequence guard stays on this form:
            // a fragment whose page sequence exactly matches
            // an existing index's must not silently become a
            // second index of the same deck (paste phase 2
            // item 3, plan §4.4).
            if let Some(name) = self.seq_fp_duplicate_name(bytes) {
                self.msg = format!("同样的页序已存在索引「{name}」，未重复新建");
                return;
            }
            let block_name = if source.is_empty() {
                "剪贴板模块".to_string()
            } else {
                source.clone()
            };
            // Paste-language fix (user ruling 2026-12-05):
            // as in the detail landing, the whole-form
            // block is born in its source group's language.
            let group_lang = self
                .clip_source_page_langs(bytes)
                .and_then(|v| paste_group_lang(&v));
            let Some(uid) = self.publish_bytes_as_unit_to(
                bytes,
                &block_name,
                "剪贴板整组成块",
                None,
                group_lang.as_deref(),
            ) else {
                // The publish left the failure in self.msg.
                return;
            };
            let list = match self.call_work("GET", "/v1/units", None) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            };
            let items = list
                .get("units")
                .and_then(|u| u.as_array())
                .cloned()
                .unwrap_or_default();
            let entry = items
                .iter()
                .find(|it| {
                    it.get("unit")
                        .map(|u| s(u, "id") == uid)
                        .unwrap_or(false)
                })
                .and_then(|item| self.insert_pick_for_item(item))
                .map(|pick| {
                    json!({
                        "unit_id": pick.unit_id,
                        "rendition_id": pick.rendition_id,
                        "policy": { "locked": { "version_id": pick.version_id } },
                        "locked_semver": pick.semver,
                        "excerpt_slots": Value::Null,
                    })
                });
            match entry {
                Some(e) => vec![e],
                None => {
                    self.msg = "粘贴失败：新建模块暂无可用版本".into();
                    return;
                }
            }
        };
        let name = if source.is_empty() || source.contains("剪贴板") {
            "剪贴板索引".to_string()
        } else {
            format!("{source} 剪贴板")
        };
        let group_id =
            self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        // Folder home: the sidebar context at paste time,
        // captured with act_new_index's rule (see the doc
        // comment above).
        let folder_id = self
            .index
            .overview_folder
            .clone()
            .filter(|f| !f.is_empty());
        match self.call_work(
            "POST",
            "/v1/indexes",
            Some(json!({
                "name": name,
                "group_id": group_id,
                "folder_id": folder_id,
                "scope": "company",
                "entries": entries,
            })),
        ) {
            Ok(v) => {
                let new_id = s(&v, "id");
                if !new_id.is_empty() {
                    self.push_undo(
                        format!("粘贴新建索引「{name}」"),
                        UndoAction::CreatedIndex { id: new_id.clone() },
                    );
                }
                self.mark(Change::Units);
                self.mark(Change::Indexes);
                if new_id.is_empty() {
                    self.mark(Change::IndexMeta);
                } else {
                    self.mark_index_meta(&new_id);
                }
                self.flush_dirty_now();
                self.say(format!(
                    "已新建索引「{name}」（{} 个条目）",
                    entries.len()
                ));
                // Land on the new index's detail (the
                // create-index confirm's landing). A failed
                // load leaves its own line in self.msg and
                // the user stays on the overview.
                if !new_id.is_empty() {
                    self.open_index_detail_as(&new_id, "main".into());
                }
            }
            Err(e) => {
                self.msg = format!("新建索引失败：{e}");
            }
        }
    }

}
