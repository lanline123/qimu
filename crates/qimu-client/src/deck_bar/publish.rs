//! 发布 / 提交：发布块、提交索引到本地演示厅、申请公开。

use crate::*;
use super::*;

impl App {
    /// sdBlockPublish: the editor's save-as landing
    /// (App::land_save_as — a publish always lands a new
    /// version) followed by the publish half P3 §8 step 3
    /// specified — in the local
    /// library, find the indexes whose main-head entries carry
    /// this block; exactly one, and its published entries
    /// resolving this block to the version the save just
    /// produced, submits that index through the same
    /// App::push_index_to_showroom the index detail's push
    /// dialog ends in. Zero or several candidate indexes, an
    /// unpublished index, a published set that does not carry
    /// the block, or one still locked to an older version all
    /// stop after the save with a message that says so — the
    /// button never claims a publish that did not happen.
    pub(crate) fn deckbar_publish_block(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(_)))
        else {
            return;
        };
        if !matches!(self.overlays.last(), Some(Overlay::PageEdit(_))) {
            return; // a confirm dialog sits over the editor
        }
        let mut overlay = self.overlays.remove(pos);
        let Overlay::PageEdit(pe) = &mut overlay else {
            self.overlays.insert(pos, overlay);
            return;
        };
        if pe.readonly {
            // Read-only session (phase 2): same answer as
            // the overwrite button — nothing here can land.
            self.msg = tr("只读打开：修改不会保存").into();
            self.overlays.insert(pos, overlay);
            return;
        }
        if !pe.dirty() {
            self.overlays.insert(pos, overlay);
            return;
        }
        let bytes = match pe.core.export_bytes() {
            Ok(bytes) => bytes,
            Err(e) => {
                self.msg = format!("保存失败：{e}");
                pe.save_failed = true;
                self.overlays.insert(pos, overlay);
                return;
            }
        };
        let Some(new_version_id) = self.land_save_as(pe, bytes) else {
            // Save failed; its message stands and the editor
            // stays open, exactly as sdBlockSave leaves it.
            pe.save_failed = true;
            self.overlays.insert(pos, overlay);
            return;
        };
        pe.save_failed = false;
        // Save landed — the publish half runs against the
        // message the save left; the editor stays open on its
        // re-based session (the full editor's posture).
        let saved_msg = self.msg.clone();
        self.publish_saved_block(pe, &new_version_id, &saved_msg);
        self.overlays.insert(pos, overlay);
    }

    /// 提交到演示 (user ruling 2026-11-27): the shared LOCAL
    /// submit action — the top index toolbar's Push button runs
    /// it for its target set.
    /// Each target is pinned into this library's own showroom
    /// list （本地演示） through LocalStore; no network, no
    /// login. Failures name their index and do not stop the
    /// rest; the summary reports the split. An empty target
    /// set prompts — the buttons stay clickable throughout
    /// (button-state standard).
    pub(crate) fn submit_indexes_to_local_showroom(
        &mut self,
        targets: &[(String, String)],
    ) {
        if targets.is_empty() {
            self.msg = "请先选择要提交的索引".into();
            return;
        }
        let mut ok = 0usize;
        let mut failed: Vec<String> = Vec::new();
        {
            let Some(local) = &self.local else {
                self.msg = "本地库未打开，无法提交到演示".into();
                return;
            };
            for (id, name) in targets {
                match local.submit_index_to_local_showroom(id) {
                    Ok(_) => ok += 1,
                    Err(e) => failed.push(format!("「{name}」{e}")),
                }
            }
        }
        if ok > 0 {
            self.refresh_local();
        }
        if failed.is_empty() {
            if targets.len() == 1 {
                self.msg = format!("已提交到演示：{}（本地演示）", targets[0].1);
            } else {
                self.msg = format!("已提交 {ok} 个索引到演示（本地演示）");
            }
        } else if ok == 0 {
            self.msg = format!("提交到演示失败：{}", failed.join("；"));
        } else {
            self.msg = format!(
                "已提交 {ok}/{} 个索引到演示；失败：{}",
                targets.len(),
                failed.join("；")
            );
        }
    }

    /// 申请公开 (user ruling 2026-11-27): the organization
    /// chain's entry — reached from the index context and
    /// the local-demo card's right-click menu (the menu-row
    /// button was removed, user ruling 2026-11-30) — submit
    /// the current / selected index for admin review through
    /// the push dialog (the 申请公开 dialog) and
    /// push_index_to_showroom.
    /// This is the one publish action that needs the server;
    /// the dialog chain carries the existing gates (online,
    /// identity, pending package, governance), so this entry
    /// never greys — with no index in context it prompts.
    fn apply_public(&mut self) {
        let target: Option<(String, String)> = if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => Some((
                    d.index_id.clone(),
                    self.indexes
                        .iter()
                        .find(|x| s(x, "id") == d.index_id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default(),
                )),
                IndexFrame::Overview(ov) => ov.selected.clone().map(|id| {
                    let name = self
                        .indexes
                        .iter()
                        .find(|x| s(x, "id") == id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default();
                    (id, name)
                }),
                _ => None,
            }
        } else {
            None
        };
        match target {
            Some((id, title)) => self.open_push_dialog(&id, &title),
            None => {
                self.msg = if self.page == Page::Index {
                    "请先选择要申请公开的索引".into()
                } else {
                    "申请公开：请先打开一个索引".into()
                };
            }
        }
    }

    /// The publish half of sdBlockPublish (see
    /// deckbar_publish_block): the candidate search runs in
    /// the local library, the submission's home turf — an
    /// organization-side block has no package to build here
    /// and keeps the index detail's road.
    fn publish_saved_block(&mut self, pe: &PageEditState, new_version_id: &str, saved_msg: &str) {
        if pe.unit_id.is_empty() {
            self.msg = format!("{saved_msg}；提交未成：缺少模块上下文");
            return;
        }
        let Some(local) = &self.local else {
            self.msg = format!("{saved_msg}；提交未成：本地库未打开");
            return;
        };
        let hits = local.indexes_with_unit_on_main(&pe.unit_id);
        match hits.len() {
            0 => {
                self.msg = format!(
                    "{saved_msg}；提交未成：本地库中没有包含此模块的索引（先加入索引，或到索引详情提交）"
                );
            }
            1 => {
                let (index_id, index_name) = hits.into_iter().next().unwrap();
                self.publish_saved_block_to_index(
                    pe,
                    new_version_id,
                    saved_msg,
                    &index_id,
                    &index_name,
                );
            }
            _ => {
                self.msg = format!(
                    "{saved_msg}；提交未成：此模块属于多个索引，请到索引详情选择提交"
                );
            }
        }
    }

    /// sdBlockPublish, the one-candidate step: the candidate's
    /// published set (LocalStore::push_preview — the same
    /// resolution the push dialog shows) must carry this block
    /// and resolve it to the version the save produced; then
    /// the submission itself is push_index_to_showroom with
    /// the preview's tag and pins, and only that call's own
    /// success verdict turns the message into 已保存并提交.
    fn publish_saved_block_to_index(
        &mut self,
        pe: &PageEditState,
        new_version_id: &str,
        saved_msg: &str,
        index_id: &str,
        index_name: &str,
    ) {
        let Some(local) = &self.local else {
            self.msg = format!("{saved_msg}；提交未成：本地库未打开");
            return;
        };
        let preview = match local.push_preview(index_id, "main") {
            Some(Ok(preview)) => preview,
            Some(Err(e)) => {
                self.msg = format!("{saved_msg}；提交未成：{e}");
                return;
            }
            None => {
                self.msg = format!("{saved_msg}；提交未成：索引不在本地库中");
                return;
            }
        };
        let Some(tag_id) = preview["published_tag_id"].as_str().map(str::to_owned) else {
            self.msg = format!(
                "{saved_msg}；提交未成：索引「{index_name}」尚未发布版本（请先在索引详情发布）"
            );
            return;
        };
        let empty: Vec<Value> = Vec::new();
        let rows = preview["current_entries"].as_array().unwrap_or(&empty);
        let mut unit_rows = 0usize;
        let mut resolves_to_new = false;
        let mut locked = false;
        for row in rows {
            if s(&row["entry"], "unit_id") != pe.unit_id {
                continue;
            }
            unit_rows += 1;
            if s(&row["resolved"], "id") == new_version_id {
                resolves_to_new = true;
            }
            if row["entry"]["policy"].get("locked").is_some() {
                locked = true;
            }
        }
        if unit_rows == 0 {
            self.msg = format!(
                "{saved_msg}；提交未成：此模块不在索引「{index_name}」的发布版中（请先在索引详情重新发布）"
            );
            return;
        }
        if !resolves_to_new {
            self.msg = if locked {
                format!(
                    "{saved_msg}；提交未成：索引「{index_name}」仍锁定旧版本（请先在索引详情更新条目）"
                )
            } else {
                format!(
                    "{saved_msg}；提交未成：索引「{index_name}」发布版解析到的不是刚保存的新版本"
                )
            };
            return;
        }
        let pins = match crate::prototype_dialogs::preview_pins(rows) {
            Ok(pins) => pins,
            Err(e) => {
                self.msg = format!("{saved_msg}；提交未成：{e}");
                return;
            }
        };
        let flew = self.push_index_to_showroom_inner(
            index_id,
            index_name,
            &tag_id,
            &pins,
            pe.note.trim(),
            None,
            qimu_core::store::SCOPE_ORG_PUBLIC,
            Some(saved_msg.to_string()),
        );
        if !flew {
            // Settled on the spot (a gate, the F9 pre-check
            // or a submission-point refusal spoke in
            // `self.msg`): compose the verdict against the
            // save's message exactly as the synchronous seat
            // did on the call's return.
            let verdict = self.msg.clone();
            self.msg = crate::index_controls::compose_index_submit_msg(
                Some(saved_msg),
                &verdict,
            );
        }
        // In flight (async P2-B): the submission's landing
        // composes the same line when its verdict arrives —
        // the context rides with the flight.
    }
}
