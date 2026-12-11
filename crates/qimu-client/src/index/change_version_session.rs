//! 更换版本会话（用户裁定 2026-12-04 23:20、2026-12-11
//! 真机复述）：生命周期与确认写路。
//!
//! #20.1.1 条目卡的「更换版本」（及版本快览条的「更多」）
//! 不再在索引面内开版本面板，而是直达该条目模块的 #31，
//! 页面与刚聊的选择会话一模一样——顶部淡蓝横条带
//! 「确认更换 / 取消」页头（content_detail/canonical.rs 的
//! unit_drill_bar 与建索引/插入选页共用同一条），在版本
//! 管理中点选版本，确认后按原语义落定（最新正式版→
//! 保持最新、旧正式版→钉版，草稿不可确认）并返回条目
//! 所在的 #20.1.1；取消（或底栏返回/Esc 离开 #31）不写
//! 任何东西，同样返回 #20.1.1。会话状态本体在
//! index/mod.rs 的 ChangeVersionSession；本文件是它在 App
//! 上的生命周期——开启（捕获条目/模块/分支、互斥清理、
//! 跳 #31）、确认（槽位预检＋接现行 ChangeVersion 写路）、
//! 取消。

use super::canonical::{
    canonical_entry_id, canonical_entry_module_id, canonical_latest_formal,
    canonical_policy_is_latest, canonical_stored_entry_slot, CanonicalAction,
};
use super::*;

impl App {
    /// Open the change-version session from #20.1.1's
    /// 「更换版本」 seat (user rulings 2026-12-04 23:20 /
    /// 2026-12-11): capture the entry, its module and the
    /// branch the work face stands on, then land straight
    /// on that module's #31 with the confirm/cancel bar
    /// standing — the same selection-session page the
    /// build/insert drills show, never an in-face panel.
    /// The bar pre-selects the version the entry currently
    /// resolves to (the latest formal while it follows
    /// latest, its pinned version otherwise), so the
    /// standing version is what the user sees selected on
    /// arrival. Opening runs the standing mutual-exclusion
    /// cleanup — no build/insert session or replace picker
    /// stands beside it.
    pub(crate) fn change_version_open(&mut self, entry_id: String) {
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
        let seed_version = if canonical_policy_is_latest(&s(&entry, "policy_json")) {
            let detail = self
                .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            canonical_latest_formal(&versions)
        } else {
            let pinned = s(&entry, "version_id");
            (!pinned.is_empty()).then_some(pinned)
        };
        self.build_index = None;
        self.insert_pick = None;
        self.index.canonical_pick_open = false;
        self.index.canonical_pick_selection.clear();
        self.change_version = Some(ChangeVersionSession {
            index_id,
            branch: self.index.canonical_branch.clone(),
            entry_id,
            module_id: module_id.clone(),
            seed_version,
        });
        self.content.module_selected_id = Some(module_id.clone());
        self.navigate_to(Page::Content);
        self.open_unit_detail(&module_id);
        self.msg =
            "在版本管理中选择版本，顶部横条点确认更换".to_string();
    }

    /// Cancel the session: nothing is written and the
    /// entry keeps its standing version. The caller (the
    /// #31 bar, or its unconfirmed-close path) lands the
    /// user back on #20.1.1.
    pub(crate) fn change_version_cancel(&mut self) {
        if let Some(session) = self.change_version.take() {
            // The landing index and branch are the
            // session's own, however the user wandered
            // mid-session — the confirm's landing, so the
            // caller's return to Page::Index opens the
            // entry's #20.1.1 face exactly as it stood.
            self.index.canonical_selected_id = Some(session.index_id);
            self.index.canonical_branch = session.branch;
            self.msg = "已取消更换版本".to_string();
        }
    }

    /// Confirm the session with the version selected on
    /// #31: run the standing ChangeVersion write (the
    /// landing rule — latest formal follows latest, any
    /// older formal pins — and the commit with its history
    /// record are judged exactly as the retired panel
    /// judged them). A target slot a sibling entry of the
    /// same module already occupies is refused up front
    /// with the reason named (the panel hid those versions;
    /// the #31 wall shows every version, so the bar's
    /// confirm is where the slot discipline speaks — the
    /// core commit re-checks authoritatively either way).
    /// Returns true only when the write landed and the
    /// session is spent; on any refusal the session stands
    /// on #31 untouched, so another version can be chosen
    /// and confirmed again.
    pub(crate) fn change_version_confirm(&mut self, version_id: &str) -> bool {
        let Some(session) = self.change_version.clone() else {
            return false;
        };
        // The landing index and branch are the session's
        // own, however the user wandered mid-session:
        // re-open them so the confirm writes there and the
        // return lands on that #20.1.1 face.
        self.index.canonical_selected_id = Some(session.index_id.clone());
        self.index.canonical_branch = session.branch.clone();
        let (stored, _) = self.canonical_head_entries(&session.index_id);
        let detail = self
            .call_work("GET", &format!("/v1/modules/{}", session.module_id), None)
            .ok();
        let versions = detail
            .as_ref()
            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let latest = canonical_latest_formal(&versions);
        let slot = if latest.as_deref() == Some(version_id) {
            (session.module_id.clone(), "latest".to_string())
        } else {
            (
                session.module_id.clone(),
                format!("fixed:{version_id}"),
            )
        };
        let taken_by_sibling = stored
            .iter()
            .filter(|e| canonical_entry_id(e) != session.entry_id)
            .any(|e| canonical_stored_entry_slot(e) == slot);
        if taken_by_sibling {
            self.msg =
                "该版本槽已被同模块的另一条目占用，请选择其他版本".to_string();
            return false;
        }
        self.canonical_apply_actions(
            vec![CanonicalAction::ChangeVersion {
                entry_id: session.entry_id.clone(),
                version_id: version_id.to_string(),
            }],
            &[],
            &[],
        );
        // The ChangeVersion arm spends the session only on
        // a landed commit; its absence is the success
        // signal here (the insert session's discipline).
        self.change_version.is_none()
    }
}
