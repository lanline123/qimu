//! 新建索引会话（线 XN-1）：生命周期与完成写路。
//!
//! 会话状态本体在 index/mod.rs 的 BuildIndexSession（用户裁定
//! 2026-12-07 03:32 的建索引流程）；本文件是它在 App 上的生命
//! 周期——开启（互斥清理＋落夹播种）、取消、完成（接现行 create
//! 写路整单提交）。#30 的会话面（单击切换＋顶部横条）归线 XN-2、
//! #31 的确认条归线 XN-3，两者只读写这份状态，不另立住所。

use super::*;

impl App {
    /// Open the build-an-index session (user ruling
    /// 2026-12-07 03:32). `folder` is the caller's
    /// explicit landing — the folder an empty-folder
    /// placeholder stood in — and wins over the index
    /// face's folder seat; both empty lands the new index
    /// unfiled, the standing seat rule the create dialog
    /// opened with. `preset` seeds the picks (the bottom
    /// bar's combine-into-index hands over the wall's
    /// selection as follow-latest picks); a plain create
    /// entry passes an empty Vec.
    ///
    /// Opening runs the standing mutual-exclusion
    /// cleanup: no other picker of the index face stands
    /// while the session opens — the insert / replace /
    /// version pickers close and their shared pick
    /// selection clears. (The one-step create dialog
    /// this cleanup once also closed was retired by
    /// line XN-4; its write path is this session's
    /// finish now.) The session's picks are its OWN Vec, never an
    /// alias of the panels' canonical_pick_selection, so
    /// the two flows cannot leak picks into each other.
    ///
    /// The caller navigates: act_new_index and the
    /// placeholder land the user on Page::Content first;
    /// the combine seat already stands there and does not
    /// move.
    pub(crate) fn build_index_open(
        &mut self,
        folder: Option<String>,
        preset: Vec<CanonicalPick>,
        cancel_returns_to_index: bool,
    ) {
        let seat = self
            .index
            .canonical_folder
            .clone()
            .filter(|f| !f.is_empty());
        let folder = folder
            .filter(|f| !f.is_empty())
            .or(seat)
            .unwrap_or_default();
        self.insert_pick = None;
        self.change_version = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
        self.build_index = Some(BuildIndexSession {
            pending_shell: None,
            picks: preset,
            name: String::new(),
            folder,
            drill_module: None,
            template: None,
            reselect: None,
            cancel_returns_to_index,
            sort_draft: None,
            sort_drag: None,
        });
    }

    /// Cancel the session: the picks are discarded and
    /// nothing is written — no index is created, a
    /// reselect leaves the entry set exactly as it
    /// stood. The user returns to the page the session
    /// was opened from (user ruling 2026-12-11): a
    /// reselect lands back on its index's #20.1.1 face
    /// (the seed's index and branch, the finish's own
    /// landing), a plain build opened from the index
    /// face returns there, and only the wall's own
    /// combine seat stays on #30, where its standing
    /// gestures resume the moment the field clears.
    pub(crate) fn build_index_cancel(&mut self) {
        if let Some(session) = self.build_index.take() {
            if let Some(seed) = &session.reselect {
                self.index.canonical_selected_id = Some(seed.index_id.clone());
                self.index.canonical_branch = seed.branch.clone();
                self.navigate_to(Page::Index);
            } else {
                if session.cancel_returns_to_index {
                    self.navigate_to(Page::Index);
                }
            }
        }
    }

    /// Finish the session: validate the name with the
    /// create dialog's standing words, then run the
    /// standing create write path as ONE whole order
    /// (canonical_perform_create_index — per-pick
    /// preparation, the whole-selection slot validation,
    /// the create POST, the first commit; a slot
    /// collision or an unbuildable pick fails the whole
    /// finish with nothing written). On success the
    /// session is spent and the user lands on the index
    /// face with the new index open — the create's
    /// standing landing (XN plan compatibility point
    /// C1). On any refusal the session stands untouched,
    /// so the bar can be corrected and finished again.
    /// A template-seeded session (line YW) additionally
    /// records its derivation in the lineage ledger once
    /// the create lands.
    pub(crate) fn build_index_finish(&mut self) {
        let Some(session) = self.build_index.clone() else {
            return;
        };
        // The 重选页面 finish (user rulings 2026-12-04
        // 23:28 / 2026-12-11): the entry set becomes
        // exactly the final picks, committed on the seed's
        // branch; success lands back on the index face
        // with that index open, refusal keeps the session
        // standing on #30 for correction.
        if let Some(seed) = &session.reselect {
            let (index_id, branch) = (seed.index_id.clone(), seed.branch.clone());
            if self.canonical_reselect_finish() {
                self.build_index = None;
                self.index.canonical_selected_id = Some(index_id);
                self.index.canonical_branch = branch;
                self.navigate_to(Page::Index);
            }
            return;
        }
        let name = session.name.trim().to_string();
        if name.is_empty() {
            self.msg = "请先填写索引名称".to_string();
            return;
        }
        // The open index before the create: the create's
        // landing replaces it with the new index's id, and
        // the template provenance below may only be written
        // against an id that actually changed hands here —
        // never against whatever happened to stand open.
        let before_id = self.index.canonical_selected_id.clone();
        if self.canonical_perform_create_index(&name, &session.folder, &session.picks) {
            // A template-seeded session leaves its
            // provenance in the lineage ledger (line YW):
            // the new index — the create just opened it, so
            // its id is the face's selected id — names the
            // index it was copied from, kind "template",
            // into the same ledger the 派生关系 tab reads
            // (line YQ). The index stands either way; a
            // failed provenance write costs only the record,
            // and the message says exactly that.
            if let Some(template) = &session.template {
                let new_id = self.index.canonical_selected_id.clone().unwrap_or_default();
                let body = json!({
                    "source_index_id": template.index_id,
                    "source_index_name": template.name,
                    "kind": "template",
                });
                // A pending-shell retry lands on the shell
                // the first attempt already opened, so the
                // id did not change hands this finish — it
                // is still the index this session created,
                // and its template provenance still records.
                let is_the_new_index = !new_id.is_empty()
                    && (before_id.as_deref() != Some(new_id.as_str())
                        || session.pending_shell.as_deref() == Some(new_id.as_str()));
                if !is_the_new_index
                    || self
                        .call_work(
                            "POST",
                            &format!("/v1/module-indexes/{new_id}/lineage"),
                            Some(body),
                        )
                        .is_err()
                {
                    self.msg = "索引已创建（模板来源未能记录）".to_string();
                }
            }
            self.build_index = None;
            self.navigate_to(Page::Index);
        }
    }
}
