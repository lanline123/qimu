//! 视图槽位：五视图的存活定义（用户裁定 2026-12-01）——
//! 同一类型的视图全站只存一份：普通（#216）/ 缩略（#211）/
//! 备注（#212）/ 内容块视图 / 放映（播放与演示者共用一槽）
//! 各占 App 上的一槽。开着未关，槽位跨页存活（渲染仍认
//! 宿主页作用域，出画规则在各视图本体）；开一个新的同类
//! 型视图时，先备齐新视图的数据、再关旧开新（评估 R2：
//! 备数据阶段不动槽位，构造失败时旧视图原样留存）。视图
//! 实例不再绑任何页面的钻取栈：演示厅栈只剩墙 / 稿件 /
//! 预览帧，底栏分发不再有跨栈接管（deck_chain_switch 的
//! 缩略路径已在一期退役）。
//!
//! 一期（本模块落地）：缩略槽已迁入——载荷就是
//! seq_thumbs::SeqThumbsState（原 App::seq_thumbs 字段
//! 收编），构造 / 渲染内核原样复用，只换持有与打开路径。
//! 二期（备注）：备注槽落载荷——SrPresentState 连同 home /
//! host 作用域迁入槽位（构造与渲染在 present.rs），栈帧
//! SrFrame::Present 就此退役；索引侧补原生入口构造器
//! （build_index_notes），#7c / #7 总览 / #6 墙面选中进备注
//! 走同一槽、同一 #212 实现，不再被演示厅链接管、不走托
//! 管拒绝、永不外跳。开新关旧时旧视图未提交的编辑先提交
//! 再回写宿主，保存失败则旧槽保留、新视图不开（R2）。
//! 其余槽位：普通视图的载荷仍住演示厅栈帧
//! （SrFrame::Normal），内容块视图仍住 App::embedded_normal，
//! 放映仍住 App::hosted，按评估分期逐期收编（三期放映、
//! 四期普通）。open_view 是统一打开入口：缩略 / 备注已由
//! 本模块的槽位路径接入；普通 / 放映暂经 open_bar_view 的
//! 既有路线（槽位本身不落载荷），各期迁入时逐臂替换。
//!
//! 三期（放映）：放映槽已迁入——载荷就是进程内托管放映
//! 会话 hosted_show::HostedShow（原 App::hosted 字段收
//! 编），播放与演示者共用此槽。底栏两钮（开始演示 / 演
//! 示者视图）改走 open_show_view 槽位入口（open_view 的
//! Show 臂是其 Play 面），目标改吃 page-scoped 解析——
//! 演示厅残留稿链不再劫持放映目标。放映分发全程不读
//! 「放映打开方式」设置、不外跳：四扇门（present.rs）对
//! Play / Presenter 一律只走进程内托管（直构为默认通
//! 路、字节路托管兜底），引擎预检与 dc_jump 兜底只余编
//! 辑模式的过渡分支（二期 / 四期领地）；本地文件门
//! （present_local_via_deckcraft）的引擎分支本期一并划
//! 除。设置字段与设置页保留，划界结果见三期报告。
//!
//! 永不外跳（用户裁定 2026-12-01 00:43）：五视图不走任何
//! 外部打开路径，「放映打开方式」设置对五视图按钮的作用
//! 域作废。open_view 骨架自身不读该设置、不直调外部打开
//! （dc_jump / PowerPoint / WPS 桥只属于底栏三个外部打开
//! 钮）；过渡臂经 open_bar_view 既有路线时，其引擎 / 外
//! 跳分支属三期划界工作——二三四期逐类迁入槽位时，每类
//! 必须落在本机原生 / 进程内路径上，不许把外跳带进槽位
//! 路径（详见本期报告的接口约定）。

use super::*;

/// The five view kinds of the slot definition (user ruling
/// 2026-12-01). UnitView is the content block's view (the
/// #101-hosted unit view) — NOT the normal view: the two
/// are different pages with different definitions (ruling
/// 2026-12-01 00:16 / 00:29), each with its own slot, and
/// neither closes the other. Show is one slot shared by
/// Play and Presenter (ruling 2026-12-01 00:30: one show
/// at a time is the physical fact of the hosted session).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewKind {
    /// 普通视图 (#216, the showroom deck's normal view).
    Normal,
    /// 缩略视图 (#211, the native sequence thumbnails).
    Thumbnails,
    /// 备注视图 (#212, the script / notes view).
    Notes,
    /// 内容块视图 (the unit view hosted on #101).
    UnitView,
    /// 放映 (Play / Presenter, one shared slot).
    Show,
}

/// The App-level view slots: one instance per view kind,
/// site-wide. A slot outlives page switches (navigation
/// never tears a slot down); where a slot renders is its
/// payload's own home-scope rule. Opening a view of a kind
/// replaces that kind's slot — prepare the new payload
/// first, then close the old and open the new.
pub(super) struct ViewSlots {
    /// 普通视图 #216 — payload migrates off the showroom
    /// stack in phase 4 (SrNormalState plus its home
    /// context); empty until then.
    pub(super) normal: Option<SrNormalState>,
    /// 缩略视图 #211 — live since phase 1: the native
    /// sequence thumbnails state, constructors and renderer
    /// in seq_thumbs.rs.
    pub(super) thumbnails: Option<SeqThumbsState>,
    /// 备注视图 #212 — live since phase 2: the present /
    /// notes state (SrPresentState with its home scope and
    /// host), constructors and renderer in present.rs.
    pub(super) notes: Option<SrPresentState>,
    /// 内容块视图 — payload migrates from
    /// App::embedded_normal in its own phase
    /// (UnitNormalState); empty until then.
    pub(super) unit: Option<UnitNormalState>,
    /// 放映 — live since phase 3: the in-process hosted
    /// show session (hosted_show::HostedShow, the old
    /// App::hosted field collected into the slot). Play
    /// and Presenter share this one slot; while it runs,
    /// the eframe App forwards the frame to the guest and
    /// qimu's own UI is not drawn. Starting a new show
    /// closes the old one first (close_show_slot, called
    /// by the hosted start functions).
    pub(super) show: Option<hosted_show::HostedShow>,
}

impl ViewSlots {
    pub(super) fn new() -> Self {
        Self {
            normal: None,
            thumbnails: None,
            notes: None,
            unit: None,
            show: None,
        }
    }
}

impl App {
    /// The one view-opening entry (view slots, phase 1):
    /// every bar view button migrates to this entry kind by
    /// kind, phase by phase. The thumbnails and notes kinds
    /// run the slot discipline today (open_thumbnails_view /
    /// open_notes_view); the other kinds still route through
    /// the standing unified opener (open_bar_view) with
    /// their mode — their slots stay empty until their
    /// phases land, and each phase replaces one of these
    /// arms with its slot path.
    pub(super) fn open_view(&mut self, ui: &mut egui::Ui, kind: ViewKind, target: &BarViewTarget) {
        match kind {
            ViewKind::Thumbnails => self.open_thumbnails_view(ui, target),
            // Transitional routing (slots not yet migrated):
            // the normal view's bar route, which the unit
            // view's own bar entry also rides today.
            ViewKind::Normal | ViewKind::UnitView => self.open_bar_view(ui, target, DcMode::Normal),
            ViewKind::Notes => self.open_notes_view(ui, target),
            // The show slot's entry (phase 3): open_view's
            // Show face is Play; the bar's Presenter button
            // calls open_show_view directly with its mode —
            // both land on the same slot entry.
            ViewKind::Show => self.open_show_view(ui, target, DcMode::Play),
        }
    }

    /// Open a show (Play / Presenter) for a bar target —
    /// the phase-3 slot path. The two modes share the one
    /// show slot: the hosted start functions close an
    /// occupied slot before the new session is adopted
    /// (close_show_slot), so a new show replaces the old.
    /// The dispatch itself is the doors' own per-kind
    /// resolution (the same doors open_bar_view fed), and
    /// every door is fenced for show modes inside
    /// present.rs: no 「放映打开方式」 read, no external
    /// jump — the in-process hosted show is the only
    /// engine (direct construction by default, the byte
    /// road's hosted start behind it), with the showroom
    /// door's standing in-process fallback (the built-in
    /// presenter) when hosting cannot start at all. Other
    /// kinds' slots are not touched: a slot survives until
    /// its own kind replaces or closes it.
    pub(super) fn open_show_view(
        &mut self,
        ui: &mut egui::Ui,
        target: &BarViewTarget,
        mode: DcMode,
    ) {
        match target {
            BarViewTarget::Showroom { item, pages, from } => {
                let (item, pages, from) = (item.clone(), pages.clone(), *from);
                let id = s(&item, "id");
                let title = s(&item, "title");
                if !self.present_via_deckcraft(&id, &title, mode, from) {
                    // The built-in fallback honours the mode
                    // (2026-11-30): Presenter starts with
                    // the speaker view on.
                    self.start_presentation(ui, &item, &pages, matches!(mode, DcMode::Presenter));
                }
            }
            BarViewTarget::Index {
                index_id,
                branch,
                name,
                from,
            } => {
                self.present_index_id_views(index_id, branch, name, mode, *from);
            }
            BarViewTarget::Unit {
                title,
                version,
                from,
                single_page,
                ..
            } => {
                if *single_page {
                    self.present_unit_page_version(title, version, mode, *from);
                } else {
                    self.present_unit_version(title, version, mode, *from);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                let (title, pages) = (title.clone(), pages.clone());
                // The direct road composes the temporary
                // index from the pages' entities: each
                // selected page with the note the selection
                // resolved for it, no assembly.
                if let Some(spec) = self.pages_deck_spec(&pages) {
                    if self.try_direct_show(&title, &spec, mode, 0) {
                        return;
                    }
                }
                match self.share_pages_bytes(&pages) {
                    Ok(bytes) => {
                        self.open_deck_views(&title, &bytes, pages.len() as i64, mode, 0);
                    }
                    Err(e) => {
                        self.msg = format!("演示失败：{e}");
                    }
                }
            }
        }
    }

    /// Close the show slot, if occupied: drop the hosted
    /// session and run the same teardown as a natural show
    /// end (restore the host's fonts / visuals, put the
    /// main window back after a presenter dual-screen
    /// move). Called by the hosted start functions before
    /// a new session is adopted — opening a new show
    /// closes the old one (the slot definition). While a
    /// show is live the guest owns the window, so a start
    /// normally finds the slot empty (App::ui reaps a
    /// finished show before any bar code runs); this is
    /// the discipline that makes the replacement true at
    /// the ownership point regardless of the caller.
    pub(super) fn close_show_slot(&mut self) {
        if self.view_slots.show.take().is_some() {
            if let Some(ctx) = &self.egui_ctx {
                hosted_show::HostedShow::restore_host_ui(ctx);
            }
            self.presenter_restore_main_window();
        }
    }

    /// Open the notes view (#212) for a bar target — the
    /// phase-2 slot path. Every target builds its payload
    /// to completion BEFORE the slot is touched, then
    /// installs it (install_notes_slot: the old opening
    /// commits its uncommitted edit and folds back into
    /// its host first; a failed build or a failed close-old
    /// save leaves the open view exactly as it was). The
    /// showroom target is the deck chain's own deck — the
    /// bar resolved it page-scoped, so a chain left open on
    /// the stack is never hijacked by another page's click,
    /// and opening here never touches the stack beyond
    /// closing a 普通视图 frame over that same deck (its
    /// fold-back lands before the notes read the deck).
    pub(super) fn open_notes_view(&mut self, _ui: &mut egui::Ui, target: &BarViewTarget) {
        match target {
            BarViewTarget::Showroom { item, pages, .. } => {
                let (item, pages) = (item.clone(), pages.clone());
                self.close_normal_frame_for_notes(&s(&item, "id"));
                if let Some(st) = self.build_deck_notes(&item, &pages) {
                    self.install_notes_slot(st);
                }
            }
            BarViewTarget::Index {
                index_id,
                branch,
                name,
                ..
            } => {
                if let Some(st) = self.build_index_notes(index_id, branch, name) {
                    self.install_notes_slot(st);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                let st = self.build_pages_notes(title, pages);
                self.install_notes_slot(st);
            }
            BarViewTarget::Unit {
                title,
                version,
                from,
                single_page,
                ..
            } => {
                let st = self.build_unit_notes(title, version, *single_page, *from);
                self.install_notes_slot(st);
            }
        }
    }

    /// Open the thumbnails view (#211) for a bar target —
    /// the phase-1 slot path. Sequence targets (Index /
    /// Pages / Unit) build their payload to completion
    /// BEFORE the slot is touched, then replace it (the old
    /// view closes as the new one opens; a failed build
    /// leaves the old view exactly as it was). The deck
    /// page is not a slot occupant — see the Showroom arm.
    fn open_thumbnails_view(&mut self, ui: &mut egui::Ui, target: &BarViewTarget) {
        match target {
            BarViewTarget::Showroom { .. } => {
                // A showroom deck's thumbnails face is the
                // deck page itself (#211): the deck frame is
                // the deck detail page, not a view slot (the
                // slot holds sequence payloads). Opening it
                // still closes an open sequence thumbnails
                // slot — one thumbnails view site-wide.
                self.view_slots.thumbnails = None;
                if self.page == Page::Showroom {
                    // The notes view is a slot over this page
                    // now, not a frame: switching to thumbnails
                    // (the deck page itself) closes it first,
                    // its fold-back landing in the deck frame
                    // beneath (close_notes_view is home-gated,
                    // so a notes view homed on another page is
                    // not this page's to close).
                    self.close_notes_view();
                    // Inside an open chain on the showroom
                    // page, "switch to thumbnails" closes the
                    // view frame on top of the deck: the
                    // frame's closed flag folds its state
                    // back in showroom_body (the chain
                    // switch's old move, now scoped to the
                    // page the user is actually looking at —
                    // a chain left open on the showroom stack
                    // no longer swallows clicks from other
                    // pages).
                    match self.showroom.stack.top() {
                        SrFrame::Deck(_) => return,
                        SrFrame::Normal(_) => {
                            if let SrFrame::Normal(st) = self.showroom.stack.top_mut() {
                                st.closed = true;
                            }
                            return;
                        }
                        _ => {}
                    }
                }
                // The wall / preview route: the standing
                // showroom arm of the unified opener (hosted
                // attempt first, the deck page as the native
                // fallback), unchanged this phase — its
                // engine / external branches are the phase-3
                // boundary under the never-jump ruling (see
                // the module head).
                self.open_bar_view(ui, target, DcMode::Thumbnails);
            }
            BarViewTarget::Index {
                index_id,
                branch,
                name,
                ..
            } => {
                if let Some(st) = self.build_index_thumbs(index_id, branch, name) {
                    self.view_slots.thumbnails = Some(st);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                let st = self.build_pages_thumbs(title, pages);
                self.view_slots.thumbnails = Some(st);
            }
            BarViewTarget::Unit {
                unit_id,
                title,
                version,
                from,
                single_page,
            } => {
                let st = self.build_unit_thumbs(unit_id, title, version, *single_page, *from);
                self.view_slots.thumbnails = Some(st);
            }
        }
    }
}
