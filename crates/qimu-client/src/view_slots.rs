//! 视图槽位：五视图的存活定义（用户裁定 2026-12-01）——
//! 同一类型的视图全站只存一份：普通（104）/ 缩略（100）/
//! 备注（101）/ 模块视图（31.1）/ 放映（播放与演示者共用一槽）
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
//! （build_index_notes），索引详情（20.1）/ 索引总览（20）/
//! 模块墙（30）选中进备注走同一槽、同一 101 实现，不再被
//! 演示厅链接管、不走托
//! 管拒绝、永不外跳。开新关旧时旧视图未提交的编辑先提交
//! 再回写宿主；保存失败不打断（用户裁定 2026-12-01
//! 13:17，覆盖 R2 的阻塞分支）：失败的草稿另存本模块末尾
//! 的待恢复区（~/.qimu/view-recovery/），新视图照常打开，
//! 下次打开同一对象时恢复。
//! 其余槽位：普通视图的载荷仍住演示厅栈帧
//! （SrFrame::Normal），模块视图仍住 App::embedded_normal，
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
//! 四期（普通 / 模块）：普通槽与模块槽已迁入——普通
//! 视图（104）的载荷 SrNormalState 自演示厅栈帧收编（SrFrame::Normal
//! 退役），模块视图的载荷 UnitNormalState 自
//! App::embedded_normal 收编（字段已删），两槽各带 home
//! 作用域、互不关闭。至此五类视图全部入槽，open_view 五
//! 臂全走槽位路径。
//!
//! 改道（用户裁定 2026-12-01 13:36）：模块视图 31.1
//! 废止——open_unit_view 不再构造 UnitNormalState，而是
//! 把单位目标改道到大图预览 105（content_detail.rs 的
//! open_unit_light，Unit 上下文）。UnitView 槽自此无入口
//! 填充；其槽字段、UnitNormalState 本体与 present.rs 的
//! 嵌入式编辑器一系已由清理线删除（2026-12-01）。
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
/// 31-hosted unit view) — NOT the normal view: the two
/// are different pages with different definitions (ruling
/// 2026-12-01 00:16 / 00:29), each with its own slot, and
/// neither closes the other. Show is one slot shared by
/// Play and Presenter (ruling 2026-12-01 00:30: one show
/// at a time is the physical fact of the hosted session).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewKind {
    /// 普通视图 (104, the showroom deck's normal view).
    Normal,
    /// 缩略视图 (100, the native sequence thumbnails).
    Thumbnails,
    /// 备注视图 (101, the script / notes view).
    Notes,
    /// 模块视图 (31.1, the unit view hosted on 31) —
    /// ABOLISHED (ruling 2026-12-01 13:36): the kind stays
    /// as the bar dispatch's unit arm, but its slot path
    /// now opens the 大图预览 105 (see open_unit_view);
    /// the unit slot itself has been removed.
    UnitView,
    /// 放映 (Play 102 / Presenter 103, one shared slot).
    Show,
}

/// The App-level view slots: one instance per view kind,
/// site-wide. A slot outlives page switches (navigation
/// never tears a slot down); where a slot renders is its
/// payload's own home-scope rule. Opening a view of a kind
/// replaces that kind's slot — prepare the new payload
/// first, then close the old and open the new.
pub(super) struct ViewSlots {
    /// 普通视图 104 — live since phase 4: the
    /// SrNormalState payload off the retired
    /// SrFrame::Normal, carrying its home page.
    pub(super) normal: Option<SrNormalState>,
    /// 缩略视图 100 — live since phase 1: the native
    /// sequence thumbnails state, constructors and renderer
    /// in seq_thumbs.rs.
    pub(super) thumbnails: Option<SeqThumbsState>,
    /// 备注视图 101 — live since phase 2: the present /
    /// notes state (SrPresentState with its home scope and
    /// host), constructors and renderer in present.rs.
    pub(super) notes: Option<SrPresentState>,
    /// 放映 102 / 演示者 103 — live since phase 3: the
    /// in-process hosted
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
            show: None,
        }
    }
}

impl App {
    /// The one view-opening entry (view slots, phase 1):
    /// every bar view button migrates to this entry kind by
    /// kind, phase by phase. All five kinds run their
    /// slot paths today - thumbnails (phase 1), notes
    /// (phase 2), show (phase 3), normal and the unit view
    /// (phase 4) - each arm below is its slot entry.
    pub(super) fn open_view(&mut self, ui: &mut egui::Ui, kind: ViewKind, target: &BarViewTarget) {
        match kind {
            ViewKind::Thumbnails => self.open_thumbnails_view(ui, target),
            // Phase 4: the normal view and the content
            // block's view run their slot paths (a unit
            // target reroutes between the two inside).
            ViewKind::Normal => self.open_normal_view(target),
            ViewKind::UnitView => self.open_unit_view(target),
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
    /// A mode call that finds the slot occupied by a live
    /// hosted show is the one exception: it switches that
    /// show's presenter mode in place (the guest's own
    /// in-show write) and starts nothing.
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
        // A mode switch of the live hosted show (the
        // BUG-1/2 adaptation): while a hosted show occupies
        // the slot the guest owns the window and this
        // client's navigation state is frozen, so a Play /
        // Presenter call that reaches this entry addresses
        // that show — flip the guest's presenter mode in
        // place, the write DeckCraft's own presenter window
        // performs on itself, instead of closing the slot
        // and restarting the show at the target's page
        // (which dropped the current slide, the timer and
        // the pen strokes). A call for the mode already
        // live changes nothing. The doors below run only
        // when no show is live.
        if matches!(mode, DcMode::Play | DcMode::Presenter) {
            if let Some(show) = &mut self.view_slots.show {
                show.set_presenter(matches!(mode, DcMode::Presenter));
                return;
            }
        }
        match target {
            BarViewTarget::Showroom { item, pages, from } => {
                let (item, pages, from) = (item.clone(), pages.clone(), *from);
                let id = s(&item, "id");
                let title = s(&item, "title");
                // A language-switched deck (langviews line,
                // user ruling 2026-12-03): the by-id door
                // below would rebuild the show from the
                // stored deck — the original language. The
                // switched show is the target's page
                // sequence itself (the deck frame's
                // switched pages, which the bar resolved),
                // so it presents along the page-sequence
                // road instead.
                let switched = matches!(
                    self.showroom.stack.top(),
                    SrFrame::Deck(d)
                        if s(&d.item, "id") == id && d.view_lang.is_some()
                );
                if switched {
                    self.present_switched_pages(&title, &pages, mode, from);
                    return;
                }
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
                // A language-switched index (langviews
                // line): the by-id door below assembles the
                // stored index — the original language. The
                // switched show is the open frame's view
                // payload flattened, presented along the
                // page-sequence road instead.
                let switched_pages: Option<Vec<ShowroomPage>> = None;
                if let Some(pages) = switched_pages {
                    let title = if name.is_empty() {
                        "索引".to_string()
                    } else {
                        name.clone()
                    };
                    self.present_switched_pages(&title, &pages, mode, *from);
                    return;
                }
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

    /// Present a language-switched host's page sequence
    /// (langviews line, user ruling 2026-12-03): a switched
    /// deck or index has no stored show in the switched
    /// language to resolve, so its show runs along the
    /// page-sequence road — the Pages target's own road:
    /// direct construction from the pages' entities
    /// first, the composed-bytes hosted start behind it.
    /// The failure surface is that road's own （演示失败
    /// message）; the deck door's built-in fallback does
    /// not apply — it presents a stored deck, and there is
    /// none in the switched language.
    fn present_switched_pages(
        &mut self,
        title: &str,
        pages: &[ShowroomPage],
        mode: DcMode,
        from: usize,
    ) {
        if let Some(spec) = self.pages_deck_spec(pages) {
            if self.try_direct_show(title, &spec, mode, from) {
                return;
            }
        }
        match self.share_pages_bytes(pages) {
            Ok(bytes) => {
                self.open_deck_views(title, &bytes, pages.len() as i64, mode, from);
            }
            Err(e) => {
                self.msg = format!("演示失败：{e}");
            }
        }
    }

    /// Close the show slot, if occupied: drop the hosted
    /// session and run the same teardown as a natural show
    /// end (restore the host's fonts / visuals). Called by
    /// the hosted start functions before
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
        }
    }

    /// Open the notes view (101) for a bar target — the
    /// phase-2 slot path. Every target builds its payload
    /// to completion BEFORE the slot is touched, then
    /// installs it (install_notes_slot: the old opening
    /// commits its uncommitted edit and folds back into
    /// its host first; a failed build leaves the open view
    /// exactly as it was, and a failed close-old save no
    /// longer blocks — the unfiled draft is stashed into
    /// the view-recovery area and the new view opens,
    /// ruling 2026-12-01 13:17). The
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
                // Chain exclusivity with the normal slot
                // (view slots phase 4): the notes page opens
                // over the deck, so an open 104 closes
                // first, with its full close-out.
                if self.normal_here() {
                    self.close_normal_slot();
                }
                if let Some(mut st) = self.build_deck_notes(&item, &pages) {
                    // A switched deck's switch state rides
                    // its frame, not the builder (langviews
                    // line): adopt it — counterpart scripts
                    // and captions in, page order locked —
                    // exactly as the chain entry does.
                    self.adopt_deck_switch_notes(&mut st);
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

    /// Close the group-A sibling slots homed on `home`
    /// (the notes and normal views), each by its standing
    /// close discipline — the exclusivity
    /// install_normal_slot already enforces for its own
    /// installs (user ruling 2026-12-01 14:12: 缩略 /
    /// 备注 / 普通 are mutually exclusive peers). A view
    /// switch must leave exactly one group-A view standing
    /// on a page: a sibling left open underneath
    /// resurfaces when the covering view folds, so back
    /// from the switched-to view would land on the
    /// previous view instead of the page both were
    /// entered from (line WN, user ruling 2026-12-07:
    /// back from any of the three views returns to the
    /// one entering page). Slots homed on other pages are
    /// not this page's to close and stay alive.
    pub(super) fn close_group_a_siblings(&mut self, home: Page) {
        if self
            .view_slots
            .notes
            .as_ref()
            .is_some_and(|n| n.home == home)
        {
            self.drop_notes_slot();
        }
        if self
            .view_slots
            .normal
            .as_ref()
            .is_some_and(|n| n.home == home)
        {
            self.close_normal_slot();
        }
    }

    /// Open the thumbnails view (100) for a bar target —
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
                // deck page itself (100): the deck frame is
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
                    // The normal view is a slot now (phase
                    // 4): "switch to thumbnails" on the deck
                    // closes the slot with its close-out.
                    if self.normal_here() {
                        self.close_normal_slot();
                        return;
                    }
                    match self.showroom.stack.top() {
                        SrFrame::Deck(_) => return,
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
                    self.close_group_a_siblings(st.home);
                    self.view_slots.thumbnails = Some(st);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                let st = self.build_pages_thumbs(title, pages);
                self.close_group_a_siblings(st.home);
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
                self.close_group_a_siblings(st.home);
                self.view_slots.thumbnails = Some(st);
            }
        }
    }

    /// Whether the normal view (104) is up on the current
    /// page: the slot holds a payload whose home is this
    /// page (the seq_thumbs home discipline). The bottom
    /// bar's lit state, the back key and the page identity
    /// all read this one predicate.
    pub(super) fn normal_here(&self) -> bool {
        self.view_slots
            .normal
            .as_ref()
            .is_some_and(|st| st.home == self.page)
    }

    /// Open the normal view (104) for a bar target — the
    /// phase-4 slot path. Every target kind lands in the
    /// one normal slot (a unit target is the unit view's,
    /// rerouted below). The deck route opens natively over
    /// its deck frame; the index and sequence routes build
    /// their payloads to completion BEFORE the slot is
    /// touched, then replace it (open-new-closes-old, the
    /// close carrying the 104 close-out and its order
    /// prompt). No route here is hosted and none jumps
    /// externally (ruling 2026-12-01 00:43) — the hosted
    /// attempt the unified opener used to make first, and
    /// its refusal message, are retired with this path.
    fn open_normal_view(&mut self, target: &BarViewTarget) {
        match target {
            BarViewTarget::Showroom { item, from, .. } => {
                let item_id = s(item, "id");
                if self.page == Page::Showroom {
                    // A notes view open over the deck
                    // closes first (the chain's standing
                    // interop, in slot form): its close
                    // settles the open editor and folds the
                    // saved scripts into the deck frame
                    // synchronously, so the normal view
                    // opens over the restored deck in the
                    // same call - no parking, the frame-era
                    // fold-back wait is gone.
                    if self.notes_here()
                        && self.view_slots.notes.as_ref().is_some_and(|st| {
                            st.host == NotesHost::Deck && s(&st.item, "id") == item_id
                        })
                    {
                        self.close_notes_view();
                    }
                    // The same deck's view is already the
                    // slot's: the click re-reads at the
                    // target position instead of rebuilding
                    // (the old frame never stacked twice
                    // either).
                    if self.normal_here()
                        && self
                            .view_slots
                            .normal
                            .as_ref()
                            .is_some_and(|st| s(&st.item, "id") == item_id)
                    {
                        if let Some(st) = &mut self.view_slots.normal {
                            let last = st.pages.len().saturating_sub(1);
                            st.selected_page = (*from).min(last);
                        }
                        // A sequence thumbnails slot homed
                        // on this page would keep covering
                        // the slot's own view (the workspace
                        // arbitration draws it first), so
                        // the switch has to fold it or the
                        // click changes nothing on screen
                        // (group-A exclusivity, ruling
                        // 2026-12-01 14:12 — the install
                        // path below closes the same
                        // siblings for the rebuild case).
                        if self
                            .view_slots
                            .thumbnails
                            .as_ref()
                            .is_some_and(|t| t.home == Page::Showroom)
                        {
                            self.view_slots.thumbnails = None;
                        }
                        return;
                    }
                }
                self.close_deck_light();
                // The deck must be the stack top for the
                // payload build: navigate to it when the
                // chain is elsewhere (the wall route).
                let on_deck = matches!(self.showroom.stack.top(),
                    SrFrame::Deck(d) if s(&d.item, "id") == item_id);
                if !on_deck {
                    self.open_showroom_deck(item);
                }
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    d.selected_page = Some(*from);
                }
                if let Some(st) = self.build_deck_normal() {
                    self.install_normal_slot(st);
                }
            }
            BarViewTarget::Index {
                index_id,
                branch,
                name,
                from,
            } => {
                if let Some(st) = self.build_index_normal(index_id, branch, name, *from) {
                    self.install_normal_slot(st);
                }
            }
            BarViewTarget::Pages { title, pages } => {
                if let Some(st) = self.build_pages_normal(title, pages, 0) {
                    self.install_normal_slot(st);
                }
            }
            BarViewTarget::Unit { .. } => self.open_unit_view(target),
        }
    }

    /// The bar's unit-target landing — since the 31.1
    /// abolition (user ruling 2026-12-01 13:36) this no
    /// longer opens the content block's own view: a unit
    /// target opens the 大图预览 105 on the target's
    /// version at its page (content_detail.rs'
    /// open_unit_light, the Unit context), from any entry
    /// (31, an index-detail single entry, the pages wall)
    /// alike. Any other target kind is the normal view's;
    /// reroute.
    fn open_unit_view(&mut self, target: &BarViewTarget) {
        match target {
            BarViewTarget::Unit {
                unit_id,
                title: _,
                version,
                from,
                single_page,
            } => {
                self.open_unit_light(unit_id, version, *from, *single_page);
            }
            _ => self.open_normal_view(target),
        }
    }
}

/// The view-recovery stash (user ruling 2026-12-01
/// 13:17): when open-new-closes-old settles the old view
/// and a save does not file, the new view opens anyway —
/// the unfiled draft is serialized here instead of
/// blocking the open (the R2 branch this supersedes
/// kept the old view and refused the new one). Drafts
/// live under ~/.qimu/view-recovery/, one JSON file per
/// stash, named {kind}-{identity}-{unix seconds}.json
/// with the identity's non-alphanumeric characters
/// folded to '_'; the JSON body carries the
/// authoritative identity key, so a file whose name
/// merely resembles another object's never restores
/// into it. A draft older than
/// VIEW_RECOVERY_MAX_AGE_SECS counts as expired: it is
/// not restored and not deleted, it just stays on disk.
pub(super) const VIEW_RECOVERY_MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;

pub(super) fn view_recovery_dir() -> std::path::PathBuf {
    qimu_home().join("view-recovery")
}

pub(super) fn view_recovery_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn view_recovery_stem(kind: &str, key: &str) -> String {
    let mut stem = String::with_capacity(kind.len() + key.len() + 1);
    stem.push_str(kind);
    stem.push('-');
    for ch in key.chars() {
        stem.push(if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            ch
        } else {
            '_'
        });
    }
    stem
}

/// Write one recovery draft (the payload must carry
/// "kind", "key" and "saved_at"); false when the file
/// could not be written — the caller then keeps its old
/// behaviour, because a draft that cannot even be
/// stashed must not be dropped on the floor either.
pub(super) fn stash_view_recovery(kind: &str, payload: &Value) -> bool {
    let key = s(payload, "key");
    let dir = view_recovery_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let path = dir.join(format!(
        "{}-{}.json",
        view_recovery_stem(kind, &key),
        view_recovery_now()
    ));
    match serde_json::to_string_pretty(payload) {
        Ok(text) => std::fs::write(path, text).is_ok(),
        Err(_) => false,
    }
}

/// Find the newest unexpired recovery draft for
/// (kind, key): the file's path and its parsed body.
/// The file is NOT removed here — the caller deletes
/// it only once the draft has actually landed in the
/// freshly opened view, so an identity mismatch (the
/// draft's pages are gone from the new payload) leaves
/// the file in place, unrestored and undeleted.
pub(super) fn find_view_recovery(
    kind: &str,
    key: &str,
) -> Option<(std::path::PathBuf, Value)> {
    let dir = view_recovery_dir();
    let prefix = format!("{}-", view_recovery_stem(kind, key));
    let mut best: Option<(u64, std::path::PathBuf, Value)> = None;
    for entry in std::fs::read_dir(&dir).ok()?.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(body) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if s(&body, "kind") != kind || s(&body, "key") != key {
            continue;
        }
        let saved_at = body.get("saved_at").and_then(Value::as_u64).unwrap_or(0);
        if saved_at == 0
            || view_recovery_now().saturating_sub(saved_at) > VIEW_RECOVERY_MAX_AGE_SECS
        {
            continue;
        }
        let newer = match &best {
            None => true,
            Some((t, _, _)) => saved_at > *t,
        };
        if newer {
            best = Some((saved_at, path, body));
        }
    }
    best.map(|(_, path, body)| (path, body))
}
