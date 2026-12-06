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
    /// Opening runs the create dialog's own mutual-
    /// exclusion cleanup (canonical_open_create_index's
    /// set): no other picker of the index face stands
    /// while the session opens — the insert / replace /
    /// version pickers close and the create dialog
    /// retires. The dialog's face itself is retired by
    /// line XN-4; its write path is this session's finish
    /// now. The session's picks are its OWN Vec, never an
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
        self.index.canonical_create_open = false;
        self.index.canonical_pick_open = false;
        self.index.canonical_replace_for = None;
        self.index.canonical_version_for = None;
        self.index.canonical_pick_selection.clear();
        self.build_index = Some(BuildIndexSession {
            picks: preset,
            name: String::new(),
            folder,
            drill_module: None,
        });
    }

    /// Cancel the session: the picks are discarded, no
    /// index is created, and the #30 wall's standing
    /// gestures resume the moment the field clears — the
    /// wall's session branch keys on the field alone
    /// (line XN-2). The user stays where they stand.
    pub(crate) fn build_index_cancel(&mut self) {
        if self.build_index.take().is_some() {
            self.msg = "已取消新建索引".to_string();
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
    pub(crate) fn build_index_finish(&mut self) {
        let Some(session) = self.build_index.clone() else {
            return;
        };
        let name = session.name.trim().to_string();
        if name.is_empty() {
            self.msg = "请先填写索引名称".to_string();
            return;
        }
        if self.canonical_perform_create_index(&name, &session.folder, &session.picks) {
            self.build_index = None;
            self.navigate_to(Page::Index);
        }
    }
}
