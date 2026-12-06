//! 索引页入口：新建索引动作与主体分发（恒新基座索引面）。
//!
//! 旧总览墙与旧详情栈已于六阶段批次 2 整批删除（线 I-2）：
//! 本文件只剩两个活函数——`act_new_index`（全入口共用的新建
//! 索引动作，落 canonical 一步建索引对话框）与 `ix_main_body`
//! （页面主体分发，恒 canonical 面）。

use super::*;

impl App {
    /// 新建索引 (the index page's pill button, also its toolbar
    /// slot): open the canonical face's one-step create dialog
    /// on #20 (line G3 — name + folder landing + the two-stage
    /// module pick, one confirm). A new index is a LOCAL
    /// object (user ruling 2026-12-06 11:00): it is born in
    /// the local library, inside the index module only —
    /// never in the organization, never on a server — and
    /// the dialog carries no scope or visibility control
    /// (sharing is the later, explicit showroom push; the
    /// scope is chosen at publish time, ruling 2026-12-06
    /// 11:03). Every live entry to this function — the #20
    /// toolbar slot, the file menu, the index menu, the home
    /// launcher — now lands on that dialog.
    pub(crate) fn act_new_index(&mut self) {
        if !self.need_identity_local("新建索引") {
            return;
        }
        // The dialog's folder landing defaults to the folder
        // the user was standing in (a create started from
        // inside a folder keeps that folder — user ruling
        // 2026-11-24): the canonical face's seat (line DF3);
        // 全部 / 未分类 (None / Some("")) fall through to the
        // root landing. The entry context IS the default; the
        // dialog still lets the user change it before
        // confirming.
        let seat = self
            .index
            .canonical_folder
            .clone()
            .filter(|f| !f.is_empty());
        self.navigate_to(Page::Index);
        self.canonical_open_create_index(seat);
    }

    /// Index page body: the canonical index surface is the
    /// page's only face (line DF1 made it the default; phase
    /// 6 batch 2 removed the legacy overview/detail stack
    /// wholesale, so there is no other branch to take).
    pub(crate) fn ix_main_body(&mut self, ui: &mut egui::Ui) {
        self.canonical_index_workspace_ui(ui);
    }

    /// Deep-link landing for a legacy index id (home recents,
    /// search, share / showroom / product jumps, the external
    /// control face, QIMU_OPEN): the id belongs to the legacy
    /// index space and has no canonical counterpart, so the
    /// landing is the canonical index face itself (DF2 G12 —
    /// the expected degradation; each source face re-points
    /// to canonical ids as it migrates). This replaces the
    /// retired `open_index_detail(_as)`, which pushed a
    /// legacy detail frame that the canonical face then had
    /// to retire at render (line DF1).
    pub(crate) fn open_index_face(&mut self) {
        self.navigate_to(Page::Index);
    }
}
