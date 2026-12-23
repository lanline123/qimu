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
//!
//! 同一会话还承载「模块更换」替换（用户裁定 2026-12-11，
//! 取代 2026-12-04 单选面板）：#20.1.1 条目卡上的「模块
//! 更换」按钮直达同一 #30 选择面、同一确定/取消页头，
//! Ctrl/Shift+左键多选模块，确定后删除被替换条目、多选
//! 模块按选序在其位置插入；取消不写任何东西回原地。模式
//! 开关是会话的 replace 种子（index/mod.rs）。

use super::canonical::{
    canonical_commit_row, canonical_entry_id, canonical_entry_module_id,
    canonical_latest_formal, canonical_pick_entry, canonical_pick_slot,
    canonical_stored_entry_slot, CanonicalAction,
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
        self.change_version = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
        self.insert_pick = Some(InsertPickSession {
            index_id,
            anchor: Some(anchor),
            replace: None,
            pick_anchor: None,
            taken_modules,
            picks: Vec::new(),
            drill_module: None,
            sort_draft: None,
            sort_drag: None,
        });
        self.navigate_to(Page::Content);
    }

    /// Cancel the session: the picks are discarded,
    /// nothing is inserted, and the user returns to
    /// #20.1.1 with the seam still located (spec SS3.5 —
    /// cancelling the picker keeps the insertion
    /// position, so a paste can still land there).
    pub(crate) fn insert_pick_cancel(&mut self) {
        if let Some(session) = self.insert_pick.take() {
            if session.index_id.starts_with("release_"){
                self.navigate_to(Page::Showroom);
                return
            }
            if let Some(seed) = &session.replace {
                // The replacement's cancel writes nothing
                // and returns to the entry's #20.1.1 face
                // exactly as it stood — the session's own
                // index and branch, the confirm's landing.
                self.index.canonical_selected_id = Some(session.index_id.clone());
                self.index.canonical_branch = seed.branch.clone();
                self.navigate_to(Page::Index);
            } else {
                self.page_ref.target.picker_cancelled();
                self.index.canonical_selected_id = Some(session.index_id);
                self.navigate_to(Page::Index);
            }
        }
    }

    /// Open the 模块更换 replacement session from the
    /// entry card's 「模块更换」 button on #20.1.1 (user
    /// ruling 2026-12-11, replacing the 2026-12-04
    /// single-select panel): capture the entry, its
    /// module and the branch, then land straight on the
    /// #30 wall in the same picking posture as the
    /// insert session — same 确定 / 取消 header, same
    /// double-click drill into #31 for a concrete
    /// version. Every module already in the index stands
    /// greyed and unselectable, the replaced entry's own
    /// module included: the confirm deletes that entry
    /// and inserts the Ctrl/Shift multi-selected modules
    /// at its position, so re-picking what is being
    /// replaced away (or a sibling's slot) is not
    /// offered. Opening runs the standing
    /// mutual-exclusion cleanup.
    pub(crate) fn release_replace_open(&mut self,release:String,commit:String,position:usize,module_id:String) {
        self.build_index=None;
        self.change_version=None;
        self.insert_pick=Some(InsertPickSession {
            index_id:release,anchor:None,replace:Some(CanonicalReplaceSeed{
                entry_id:position.to_string(),branch:commit,module_id,
            }), pick_anchor:None,taken_modules:Vec::new(),picks:Vec::new(),
            drill_module:None,sort_draft:None,sort_drag:None,
        });
        self.navigate_to(Page::Content);
    }

    pub(crate) fn replace_pick_open(&mut self, entry_id: String) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return;
        };
        let (stored, _) = self.canonical_head_entries(&index_id);
        let Some(entry) = stored
            .iter()
            .find(|e| canonical_entry_id(e) == entry_id)
            .cloned()
        else {
            return;
        };
        let module_id = canonical_entry_module_id(&entry);
        if module_id.is_empty() {
            return;
        }
        let mut taken_modules: Vec<String> = Vec::new();
        for entry in &stored {
            let held = canonical_entry_module_id(entry);
            if !held.is_empty() && !taken_modules.contains(&held) {
                taken_modules.push(held);
            }
        }
        self.build_index = None;
        self.change_version = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
        self.insert_pick = Some(InsertPickSession {
            index_id,
            anchor: None,
            replace: Some(CanonicalReplaceSeed {
                entry_id,
                branch: self.index.canonical_branch.clone(),
                module_id,
            }),
            pick_anchor: None,
            taken_modules,
            picks: Vec::new(),
            drill_module: None,
            sort_draft: None,
            sort_drag: None,
        });
        self.navigate_to(Page::Content);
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
        if session.replace.is_some() {
            self.replace_pick_confirm(&session);
            return;
        }
        if session.picks.is_empty() {
            self.msg = "还没有选择要插入的模块".to_string();
            return;
        }
        // The landing index is the session's own, however
        // the user wandered mid-session: re-open it so
        // the confirm writes there and the return lands
        // on its #20.1.1 face.
        self.index.canonical_selected_id = Some(session.index_id.clone());
        if let Some(anchor) = &session.anchor {
            self.page_ref.target.activate_seam(anchor.clone());
        }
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

    /// Confirm the 模块更换 replacement (user ruling
    /// 2026-12-11): the captured entry is deleted and
    /// the multi-selected modules land at its position
    /// in pick order, in ONE commit. Each pick lands by
    /// the same rules an insert pick lands by — its
    /// version slot judged against the OTHER entries
    /// (the replaced entry's slot is freed by its own
    /// deletion, a sibling's held slot refuses that
    /// pick), the landing language resolved the same
    /// way, drafts never landing. A pick that cannot
    /// land is skipped and named in the receipt; when
    /// nothing can land the session stands on #30
    /// untouched so the selection can be corrected —
    /// the entry is never deleted into an empty
    /// replacement. Success returns to #20.1.1.
    fn replace_pick_confirm(&mut self, session: &InsertPickSession) {
        let Some(seed) = session.replace.clone() else {
            return;
        };
        if session.picks.is_empty() {
            self.msg = "还没有选择替换模块".to_string();
            return;
        }
        // The landing index and branch are the session's
        // own, however the user wandered mid-session.
        let release=session.index_id.starts_with("release_");
        let (stored,pos,taken)=if release {
            let Some(pos)=seed.entry_id.parse::<usize>().ok() else{return};
            (Vec::new(),pos,Vec::new())
        }else{
        self.index.canonical_selected_id = Some(session.index_id.clone());
        self.index.canonical_branch = seed.branch.clone();
        let (stored, _) = self.canonical_head_entries(&session.index_id);
        let Some(pos) = stored
            .iter()
            .position(|e| canonical_entry_id(e) == seed.entry_id)
        else {
            self.msg = "更换失败：条目已不存在".to_string();
            return;
        };
        let taken: Vec<(String, String)> = stored
            .iter()
            .filter(|e| canonical_entry_id(e) != seed.entry_id)
            .map(canonical_stored_entry_slot)
            .collect();
            (stored,pos,taken)
        };
        let mut claimed: Vec<(String, String)> = Vec::new();
        let mut landed: Vec<Value> = Vec::new();
        let mut skipped = 0usize;
        for pick in &session.picks {
            let slot = canonical_pick_slot(&pick.module_id, pick.version_id.as_deref());
            if taken.contains(&slot) || claimed.contains(&slot) {
                skipped += 1;
                continue;
            }
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let anchor = match &pick.version_id {
                Some(version_id) => Some(version_id.clone()),
                None => canonical_latest_formal(&versions),
            };
            let Some(anchor) = anchor else {
                skipped += 1;
                continue;
            };
            let mut language = self.canonical_resolved_landing_language(&anchor);
            if language.is_empty() {
                language = self
                    .call_work("GET", &format!("/v1/module-versions/{anchor}"), None)
                    .ok()
                    .and_then(|v| {
                        v.get("languages")
                            .and_then(Value::as_array)
                            .and_then(|ls| ls.first())
                            .map(|l| s(l, "language"))
                    })
                    .unwrap_or_default();
            }
            if language.is_empty() {
                skipped += 1;
                continue;
            }
            let Some(entry) =
                canonical_pick_entry(&versions, pick.version_id.as_deref(), &language)
            else {
                skipped += 1;
                continue;
            };
            claimed.push(slot);
            landed.push(entry);
        }
        if landed.is_empty() {
            self.msg = "没有可替换的内容（所选版本槽已存在或暂无正式版）".to_string();
            return;
        }
        if release {
            let result=(||->Result<String,String>{
                let local=self.local.as_ref().ok_or(tr("本地库未打开"))?;
                let rows:Vec<qimu_core::module_model::ModuleIndexEntry>=serde_json::from_value(Value::Array(landed)).map_err(|e|e.to_string())?;
                let store=local.store.lock().unwrap();
                store.repair_release_entry(&session.index_id,&seed.branch,pos,&rows)
            })();
            match result {
                Ok(next)=>{
                    self.insert_pick=None;
                    if let SrFrame::Deck(d)=self.showroom.stack.top_mut(){
                        d.item["canon_commit_id"]=json!(next);
                        d.item["refresh_release"]=json!(true);
                    }
                    self.refresh_local();
                    self.navigate_to(Page::Showroom);
                }
                Err(e)=>self.msg=e
            }
            return
        }
        let inserted = landed.len();
        let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
        rows.remove(pos);
        for (offset, entry) in landed.into_iter().enumerate() {
            rows.insert(pos + offset, entry);
        }
        if self.canonical_commit_entries(&session.index_id, rows, "更换条目模块") {
            let after = self.canonical_stored_entries_on(&session.index_id, &seed.branch);
            self.canonical_record_entry_history(vec![(
                session.index_id.clone(),
                seed.branch.clone(),
                stored,
                after,
            )]);
            self.page_ref
                .target
                .reference_deleted(&self.canonical_list_id(), &seed.entry_id);
            self.insert_pick = None;
            self.navigate_to(Page::Index);
            self.msg = if skipped > 0 {
                format!("已更换为 {inserted} 个模块，跳过 {skipped} 个")
            } else {
                format!("已更换为 {inserted} 个模块")
            };
        }
    }
}
