//! 索引页入口：新建索引动作与主体分发（恒新基座索引面）。
//!
//! 旧总览墙与旧详情栈已于六阶段批次 2 整批删除（线 I-2）：
//! 本文件只剩两个活函数——`act_new_index`（全入口共用的新建
//! 索引动作，落 #30 的建索引会话，线 XN-1）与 `ix_main_body`
//! （页面主体分发，恒 canonical 面）。

use super::*;

impl App {
    /// 新建索引 (the index page's pill button, also its toolbar
    /// slot): open the build-an-index session on the #30
    /// wall (line XN-1, user ruling 2026-12-07 03:32) —
    /// the user picks modules on the wall, orders them in
    /// the session's top bar, drills into #31 to pin
    /// versions, and the bar's finish runs the standing
    /// create write path. A new index is a LOCAL object
    /// (user ruling 2026-12-06 11:00): it is born in the
    /// local library, inside the index module only —
    /// never in the organization, never on a server — and
    /// the session carries no scope or visibility control
    /// (sharing is the later, explicit showroom push; the
    /// scope is chosen at publish time, ruling 2026-12-06
    /// 11:03). Every live entry to this function — the #20
    /// toolbar slot, the file menu, the index menu, the
    /// home launcher — now lands on that session; the
    /// one-step create dialog it used to open is retired
    /// by line XN-4.
    pub(crate) fn act_new_index(&mut self) {
        if !self.need_identity_local("新建索引") {
            return;
        }
        // The session's folder landing defaults to the
        // folder the user was standing in (a create started
        // from inside a folder keeps that folder — user
        // ruling 2026-11-24): the canonical face's seat
        // (line DF3); 全部 / 未分类 (None / Some("")) fall
        // through to the root landing. The entry context IS
        // the default; the session's top bar still lets the
        // user change it before finishing.
        let seat = self
            .index
            .canonical_folder
            .clone()
            .filter(|f| !f.is_empty());
        self.navigate_to(Page::Content);
        self.build_index_open(seat, Vec::new(), true);
    }

    /// 从模板新建 (the file menu's second create entry,
    /// line YW): land on the index face with the template
    /// picker standing — choosing an index there opens the
    /// build session on #30 seeded with that index's entry
    /// structure (index/template.rs). The template is any
    /// existing index; there is no separate template
    /// library, and the picker itself writes nothing.
    pub(crate) fn act_new_index_from_template(&mut self) {
        if !self.need_identity_local("从模板新建") {
            return;
        }
        self.navigate_to(Page::Index);
        self.index.canonical_template_pick_open = true;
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
