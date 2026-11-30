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
//! 其余四槽只建空槽定义：普通 / 备注的载荷仍住演示厅栈
//! 帧（SrFrame::Normal / SrFrame::Present），内容块视图
//! 仍住 App::embedded_normal，放映仍住 App::hosted，按
//! 评估分期逐期收编（二期备注、三期放映、四期普通）。
//! open_view 是统一打开入口：一期由底栏缩略钮接入；其余
//! 类型的臂暂经 open_bar_view 的既有路线（槽位本身不落
//! 载荷），各期迁入时逐臂替换。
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
    /// 备注视图 #212 — payload migrates off the showroom
    /// stack in phase 2 (SrPresentState plus its home
    /// context); empty until then.
    pub(super) notes: Option<SrPresentState>,
    /// 内容块视图 — payload migrates from
    /// App::embedded_normal in its own phase
    /// (UnitNormalState); empty until then.
    pub(super) unit: Option<UnitNormalState>,
    /// 放映 — payload migrates from App::hosted in phase 3
    /// (the hosted show session); empty until then.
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
    /// kind, phase by phase. The thumbnails kind runs the
    /// slot discipline today (open_thumbnails_view); the
    /// other kinds still route through the standing unified
    /// opener (open_bar_view) with their mode — their slots
    /// stay empty until their phases land, and each phase
    /// replaces one of these arms with its slot path.
    pub(super) fn open_view(&mut self, ui: &mut egui::Ui, kind: ViewKind, target: &BarViewTarget) {
        match kind {
            ViewKind::Thumbnails => self.open_thumbnails_view(ui, target),
            // Transitional routing (slots not yet migrated):
            // the normal view's bar route, which the unit
            // view's own bar entry also rides today.
            ViewKind::Normal | ViewKind::UnitView => self.open_bar_view(ui, target, DcMode::Normal),
            ViewKind::Notes => self.open_bar_view(ui, target, DcMode::Notes),
            // Transitional routing: the two show buttons keep
            // their direct Play / Presenter calls until
            // phase 3; this arm is the slot entry's defined
            // route for the kind in the meantime.
            ViewKind::Show => self.open_bar_view(ui, target, DcMode::Play),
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
                        SrFrame::Present(_) => {
                            if let SrFrame::Present(st) = self.showroom.stack.top_mut() {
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
