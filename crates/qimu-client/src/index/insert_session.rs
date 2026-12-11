//! 插入选页会话（用户裁定 2026-12-11）：生命周期与确认写路。
//!
//! #20.1.1 的「从页面库选择并插入」（插入缝圆形 + 与缝右键
//! 座位）直达 #30 选页，不再在索引面内开插入面板。会话状态
//! 本体在 index/mod.rs 的 InsertPickSession；本文件是它在
//! App 上的生命周期——开启（捕获插入缝与已在索引的模块集、
//! 互斥清理、跳 #30）、取消（回 #20.1.1、缝保持定位）、
//! 确认（接现行 ConfirmPick 写路在缝处整单插入）。#30 的
//! 会话面（置灰＋单击切换＋顶部横条）在 content/wall.rs，
//! 只读写这份状态，不另立住所。
//!
//! 与「重选页面」全局口径的区别（不要混用）：重选是另一
//! 入口的语义——全部条目模块回显激活、确认后条目集合等于
//! 激活集；本会话是插入新条目，已在索引的模块置灰不可选，
//! 确认只把新选模块按选序插进捕获的插入缝，既有条目不动。

use super::canonical::{
    canonical_entry_module_id, CanonicalAction,
};
use super::*;

impl App {
    /// Open the insert-pick session from #20.1.1's
    /// 「从页面库选择并插入」 seat (user ruling
    /// 2026-12-11): capture the located seam and the
    /// modules already holding entries in the open index
    /// (the wall greys those, unselectable), then land
    /// straight on the #30 wall in its picking posture.
    /// Opening runs the standing mutual-exclusion
    /// cleanup — no build session, replace/version
    /// picker or panel selection stands beside it.
    pub(crate) fn insert_pick_open(&mut self) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return;
        };
        let anchor = match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Seam(anchor)
                if anchor.list == self.canonical_list_id() =>
            {
                anchor.clone()
            }
            _ => {
                self.msg = "插入失败：没有激活的插入缝".to_string();
                return;
            }
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let mut taken_modules: Vec<String> = Vec::new();
        for entry in &stored {
            let module_id = canonical_entry_module_id(entry);
            if !module_id.is_empty() && !taken_modules.contains(&module_id) {
                taken_modules.push(module_id);
            }
        }
        self.page_ref.target.picker_opened();
        self.build_index = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_replace_for = None;
        self.index.canonical_version_for = None;
        self.index.canonical_pick_selection.clear();
        self.insert_pick = Some(InsertPickSession {
            index_id,
            anchor,
            taken_modules,
            picks: Vec::new(),
            drill_module: None,
        });
        self.navigate_to(Page::Content);
        self.msg =
            "在 #30 点选要插入的模块（已在索引中的置灰不可选），顶部横条点确认插入"
                .to_string();
    }

    /// Cancel the session: the picks are discarded,
    /// nothing is inserted, and the user returns to
    /// #20.1.1 with the seam still located (spec SS3.5 —
    /// cancelling the picker keeps the insertion
    /// position, so a paste can still land there).
    pub(crate) fn insert_pick_cancel(&mut self) {
        if self.insert_pick.take().is_some() {
            self.page_ref.target.picker_cancelled();
            self.navigate_to(Page::Index);
            self.msg = "已取消插入".to_string();
        }
    }

    /// Confirm the session: run the standing insertion
    /// (ConfirmPick, through the same apply path the
    /// index face spends) with the session's picks at
    /// the captured seam — slot discipline, landing
    /// language and the commit are judged exactly as a
    /// panel confirm judged them. ConfirmPick clears
    /// the pick selection only on success; that clearing
    /// is the success signal here. On success the
    /// session is spent and the user returns to
    /// #20.1.1; on any refusal the session stands on
    /// #30 untouched, so the picks can be corrected and
    /// confirmed again.
    pub(crate) fn insert_pick_confirm(&mut self) {
        let Some(session) = self.insert_pick.clone() else {
            return;
        };
        if session.picks.is_empty() {
            self.msg = "还没有选择要插入的模块".to_string();
            return;
        }
        // The landing index is the session's own, however
        // the user wandered mid-session: re-open it so
        // the confirm writes there and the return lands
        // on its #20.1.1 face.
        self.index.canonical_selected_id = Some(session.index_id.clone());
        self.page_ref.target.activate_seam(session.anchor.clone());
        self.index.canonical_pick_selection = session.picks.clone();
        self.canonical_apply_actions(vec![CanonicalAction::ConfirmPick], &[], &[]);
        if self.index.canonical_pick_selection.is_empty() {
            self.insert_pick = None;
            self.navigate_to(Page::Index);
        } else {
            // Refused: the message already names why;
            // drop the seeded selection so no stale picks
            // leak into another flow, keep the session.
            self.index.canonical_pick_selection.clear();
        }
    }
}
