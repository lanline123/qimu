use super::*;

// 墙面粘贴：落座、成块与粘贴后聚焦。

impl App {
    /// The content wall's paste seat (paste plan §2.4):
    /// (home folder, seat-before unit id) — the pinned seam
    /// first (the read consumes it: a pin is a one-shot
    /// landing), then just after the anchor card in display
    /// order, then a selected empty folder's placeholder (its
    /// folder's end — the only seat an empty folder has), then
    /// the current folder filter's end. An end seat needs no
    /// move after creation: a fresh unit's seat already orders
    /// it last inside its home folder's group.
    pub(crate) fn wall_paste_seat(&mut self) -> (Option<String>, Option<String>) {
        let ContentFrame::Wall(w) = self.content.stack.top_mut() else {
            return (self.content.folder_filter.clone().filter(|f| !f.is_empty()), None);
        };
        if let Some(seat) = w.pinned_seam.take() {
            return seat;
        }
        if let Some(anchor) = &w.selected {
            if let Some(pos) =
                w.card_rects.iter().position(|(id, _, _)| id == anchor)
            {
                let folder = w.card_rects[pos].1.clone();
                let next = w
                    .card_rects
                    .iter()
                    .skip(pos + 1)
                    .find(|(_, f, _)| *f == folder)
                    .map(|(id, _, _)| id.clone());
                return (folder, next);
            }
        }
        if let Some(fid) = &w.empty_selected {
            return (Some(fid.clone()), None);
        }
        (self.content.folder_filter.clone().filter(|f| !f.is_empty()), None)
    }

    /// Ctrl+V landing on the content wall (paste plan §3 #6):
    /// every clipboard page becomes its own block, seated by
    /// the wall's paste seat. Creation homes the blocks in the
    /// seat's folder; a seat in front of an existing card then
    /// lands through the drag's own move channel, so a pasted
    /// batch orders exactly like a dragged one. The summary
    /// keeps clip_paste's {made}/{total} accounting. Returns
    /// the created unit ids in page order — the deck-bar
    /// button route lands here too (clip_paste's wall divert)
    /// and reads them for its visibility step; the keyboard
    /// caller ignores them.
    pub(crate) fn paste_into_content_wall(&mut self, bytes: &[u8]) -> Vec<String> {
        let (folder, before) = self.wall_paste_seat();
        let (created, total, failed, hits) =
            self.paste_pages_as_blocks(bytes, folder.clone());
        // Paste log P7: the landing's exit triple, whichever
        // way the summary below goes.
        paste_log(
            "paste_into_content_wall",
            &format!(
                "exit created={} total={total} failed={failed} duplicates={}",
                created.len(),
                hits.len()
            ),
        );
        if created.is_empty() {
            if let Some(line) =
                paste_page_dup_say(0, hits.len(), failed, total)
            {
                // Nothing was created because pages were
                // duplicates (or duplicates plus failures) —
                // the guard's summary, not a failure line.
                self.say(line);
            } else if total > 0 {
                self.say(format!("粘贴失败：{total} 页均未能成块"));
            } else {
                // Paste hardening (2026-12-02): total == 0 is
                // the fragment-parse-failure case (paste_pages_
                // as_blocks returns (0, 0, 1) when the package
                // cannot be loaded or split) — it used to
                // return in silence on the Ctrl+V route. It
                // speaks now, like every other failure.
                self.say("粘贴失败：片段没能解析出页面".to_string());
            }
            return Vec::new();
        }
        let move_failed = self.seat_created_units(&created, &folder, &before);
        let made = created.len();
        let label = if made == 1 {
            "粘贴成块".to_string()
        } else {
            format!("粘贴成块（{made} 个）")
        };
        self.push_undo(label, UndoAction::CreatedUnits { ids: created.clone() });
        self.changed(Change::Units);
        match paste_page_dup_say(made, hits.len(), failed, total) {
            Some(line) if move_failed => {
                self.say(format!("{line}（落座失败，已留在文件夹末尾）"));
            }
            Some(line) => self.say(line),
            None if move_failed => {
                self.say(format!(
                    "已逐页成块：新建 {made} 个模块（落座失败，已留在文件夹末尾）"
                ));
            }
            None if failed == 0 => {
                self.say(format!("已逐页成块：新建 {made} 个模块"));
            }
            None => {
                self.say(format!(
                    "逐页成块未全部完成：新建 {made}/{total} 个模块，{failed} 页失败"
                ));
            }
        }
        created
    }

    /// Seat freshly created units in front of `before`
    /// inside `folder` through the drag's own move channel —
    /// the landing step the wall paste seat's contract ends
    /// with. An end seat (before = None) needs no move: a
    /// fresh unit already orders last inside its home
    /// folder's group. Returns true when a move was needed
    /// and failed; the batch then stays at the folder's end,
    /// which the caller's summary names. Shared by both wall
    /// paste forms so a pasted batch orders exactly like a
    /// dragged one, whichever gesture created it.
    pub(crate) fn seat_created_units(
        &mut self,
        ids: &[String],
        folder: &Option<String>,
        before: &Option<String>,
    ) -> bool {
        if before.is_none() {
            return false;
        }
        self.call_work(
            "POST",
            "/v1/units/move",
            Some(json!({
                "ids": ids,
                "folder_id": folder,
                "before_id": before,
            })),
        )
        .is_err()
    }

    /// The whole-form landing on the content wall (the deck
    /// bar's PasteGroup button): the whole fragment becomes
    /// ONE block, seated by the same wall_paste_seat the
    /// per-page form and Ctrl+V share — creation homes it in
    /// the seat's folder, a seat in front of an existing
    /// card lands through seat_created_units — so all three
    /// gestures order a pasted block identically. The
    /// summary keeps the button route's own wording,
    /// extended with the per-page form's move-failure
    /// qualifier. Returns the created unit id (the publish
    /// step itself speaks its failures and yields None).
    pub(crate) fn paste_group_into_content_wall(
        &mut self,
        bytes: &[u8],
        name: &str,
    ) -> Option<String> {
        let (folder, before) = self.wall_paste_seat();
        // Paste-language fix (user ruling 2026-12-05): the
        // group's language is read off the ORIGINAL
        // fragment's provenance before the duplicate plan
        // below filters pages out of it — filtering removes
        // copies of pages the library already holds and
        // does not change what language the group speaks.
        let group_lang = self
            .clip_source_page_langs(bytes)
            .and_then(|v| paste_group_lang(&v));
        // Duplicate guard (paste dedup, DESIGN §6 + ruling
        // 2026-12-02 10:39): the group lands filtered of its
        // duplicate pages — the plan has already persisted
        // the hit pages' notices — and an all-duplicate
        // group creates nothing (no empty block, no empty
        // version).
        let (bytes, dup_note) = match self.group_paste_plan(bytes) {
            GroupPastePlan::AsIs => (bytes.to_vec(), None),
            GroupPastePlan::Filtered {
                bytes: kept,
                hits,
                total,
            } => (kept, Some((total, hits.len()))),
            GroupPastePlan::AllDuplicate { hits, total } => {
                paste_log(
                    "paste_group_into_content_wall",
                    &format!(
                        "exit created=0 duplicates={} total={total}",
                        hits.len()
                    ),
                );
                self.say(paste_group_dup_say(total, hits.len()));
                return None;
            }
        };
        let uid = self.publish_bytes_as_unit_to(
            &bytes,
            name,
            "剪贴板整组成块",
            folder.clone(),
            group_lang.as_deref(),
        )?;
        let created = vec![uid.clone()];
        let move_failed = self.seat_created_units(&created, &folder, &before);
        // Paste log: the group landing's exit, read against
        // paste_into_content_wall's own exit line.
        paste_log(
            "paste_group_into_content_wall",
            &format!("exit created=1 move_failed={move_failed}"),
        );
        self.push_undo(
            "粘贴成块".to_string(),
            UndoAction::CreatedUnits { ids: created },
        );
        self.changed(Change::Units);
        if let Some((total, dup)) = dup_note {
            let line = paste_group_dup_say(total, dup);
            if move_failed {
                self.say(format!("{line}（落座失败，已留在文件夹末尾）"));
            } else {
                self.say(line);
            }
        } else if move_failed {
            self.say("已整组成块：新建 1 个模块（落座失败，已留在文件夹末尾）");
        } else {
            self.say("已整组成块：新建 1 个模块");
        }
        Some(uid)
    }

    /// The button paste's visibility step (user ruling
    /// 2026-12-02): the blocks a wall paste just created
    /// take the wall's selection — the first as the anchor,
    /// the whole batch as the multi set when there are
    /// several (the effective-set rule the cards render
    /// by) — and the first is left as the render's one-shot
    /// scroll target, so the paste is seen where it lands
    /// instead of announced from the wall's far end. The
    /// keyboard landing does not take this step; its own
    /// caliber is unchanged.
    pub(crate) fn focus_pasted_units(&mut self, created: &[String]) {
        let Some(first) = created.first() else {
            return;
        };
        let ContentFrame::Wall(w) = self.content.stack.top_mut() else {
            return;
        };
        w.selected = Some(first.clone());
        w.multi = if created.len() > 1 {
            created.to_vec()
        } else {
            Vec::new()
        };
        w.empty_selected = None;
        w.scroll_to_unit = Some(first.clone());
    }

}
