//! 剪贴板粘贴分发的接线层（线 S3，用户 2026-12-15 六能力
//! 裁定）：载荷类 × 落点面的判定只在
//! `page_ref_state::paste_route` 一张表里，本文件只做三件
//! 事——登记当前面是哪一面（`clip_face`）、把各面的选择组
//! 装成载荷（`clip_selection_payload`，底栏座位与 Ctrl+C/X
//! 共用）、执行分发表路由到本文件的落点（#30 墙 / #20 墙 /
//! 演示「我的」/ 产品墙与详情）。#31 与 #20.1.1 的执行本体
//! 在它们自己的面里（ref_ops / pasteboard），本文件只把路
//! 由交过去。
//!
//! 落点对账（第二批线 A）：粘贴执行读激活缝/卡的 ListId
//! 分区身份（S4 缝座位登记的同一身份，构造器在
//! page_ref_state）——文件夹与缝邻居决定落夹与落位，
//! 不再以选择卡/筛选为锚（S3 留尾的换锚在此落地）；
//! 无激活目标时各面保留既有回退（选择卡/筛选/组尾），
//! #30 与 #31/#20.1.1 仍无目标即失败（规范 §五）。
//!
//! 内部优先（S3 修两处）：内部载荷与当前面兼容时 Ctrl+V 必
//! 走内部（修 #30 内部载荷被忽略、直落外部通道）；不兼容
//! 时回退外部通道（修 #31 Versions 载荷报错不回退——现在
//! Versions 在 #31 有版本区落点，其余不兼容组合回退外部，
//! 不报错吞粘贴）。判定入口是 `clip_paste_internal`：返回
//! true 表示已处理，false 表示调用方走外部/文件通道。

use super::*;
use crate::page_ref_state::{
    deck_paste_seat, deck_slot_collision, paste_route, ActivationTarget, ClipCard,
    ClipCardDomain, ClipIndex, ClipLanShare, ClipModule, ClipOp, ClipItem, ClipPayload,
    ClipPresentation, ListId, PasteFace, PasteOutcome, PasteRoute, WorkspaceKind,
};

/// 一次粘贴的分区落点（见 `App::clip_landing`）。
pub(crate) struct ClipLanding {
    /// 分区后缀：文件夹 ID（空串＝未分类），收藏分区为
    /// 保留字 "favorites"。
    pub suffix: String,
    /// 缝的前置邻居；卡目标时为卡本身。
    pub before: Option<String>,
    /// 缝的后置邻居（落点在其前）；卡目标为 None，
    /// 执行面按行序算卡的下一张。
    pub after: Option<String>,
    /// 卡目标的卡 ID（缝目标为 None）。
    pub card: Option<String>,
}

impl App {
    /// 选择会话纯选择（用户 2026-12-15 裁定）：插入/更换/
    /// 重选/换版会话进行中，复制/剪切/粘贴座位一律站下
    /// ——会话的卡片只作选择，会话底下的墙不被剪贴板改
    /// 动。弦与菜单共用此门（菜单在会话中本就不开，弦
    /// 此前漏过）。
    pub(crate) fn clip_session_active(&self) -> bool {
        self.build_index.is_some()
            || self.insert_pick.is_some()
            || self.change_version.is_some()
            || self.index.canonical_pick_open
    }

    /// 激活缝/卡在某分区前缀下的落点（第二批线 A 的共享
    /// 解析）：缝给出分区后缀（文件夹）与前后邻居，卡给
    /// 出分区后缀与卡本身（落其后一位，邻居由执行面按
    /// 当前行序算）。身份不属该前缀返回 None，执行面走
    /// 自己的回退锚。
    pub(crate) fn clip_landing(&self, prefix: &str) -> Option<ClipLanding> {
        match self.page_ref.target.current() {
            ActivationTarget::Seam(anchor) => anchor
                .list
                .key
                .strip_prefix(prefix)
                .map(|suffix| ClipLanding {
                    suffix: suffix.to_string(),
                    before: anchor.before.clone(),
                    after: anchor.after.clone(),
                    card: None,
                }),
            ActivationTarget::Card(card) => {
                card.list.key.strip_prefix(prefix).map(|suffix| {
                    ClipLanding {
                        suffix: suffix.to_string(),
                        before: Some(card.reference_id.clone()),
                        after: None,
                        card: Some(card.reference_id.clone()),
                    }
                })
            }
            ActivationTarget::None => None,
        }
    }

    /// 当前面登记为哪个落点面。只登记、不判载荷——兼容与否
    /// 是分发表的事。未接线的面点名登记（Registered），表里
    /// 一律不兼容，Ctrl+V 回退外部通道。
    pub(crate) fn clip_face(&self) -> PasteFace {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Wall(_) => PasteFace::ModuleWall,
                ContentFrame::Unit(_) => PasteFace::UnitDetail,
            },
            Page::Index => {
                if self.index.canonical_selected_id.is_some() {
                    PasteFace::IndexEntries
                } else {
                    PasteFace::IndexWall
                }
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Wall if self.showroom.zone == "library" => PasteFace::ShowroomMine,
                SrFrame::Wall | SrFrame::History(_) => PasteFace::ShowroomOther,
                SrFrame::Deck(_) => PasteFace::ShowroomDetail,
            },
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Wall => PasteFace::ProductWall,
                ProductsFrame::Detail(_) => PasteFace::ProductDetail,
            },
            Page::Home => PasteFace::Registered("home"),
            Page::Trash => PasteFace::Registered("trash"),
            Page::Settings => PasteFace::Registered("settings"),
            Page::Messages => PasteFace::Registered("messages"),
            Page::Media => PasteFace::Registered("media"),
            Page::Search => PasteFace::Search,
            Page::Params => PasteFace::Registered("params"),
        }
    }

    /// 当前面的选择组装成的载荷（线 S3）：#30 墙的模块选择、
    /// #20 墙的索引选择、演示墙的演示选择、产品墙/详情的卡
    /// 片选择。#31 页选择与 #20.1.1 条目选择有它们自己的座
    /// 位（页引用/条目载荷），不在这里重复组装。返回值带量
    /// 词供回报文案（「已复制 N 个模块」）。
    pub(crate) fn clip_selection_payload(
        &self,
    ) -> Option<(ClipPayload, ListId, &'static str)> {
        self.clip_selection_payload_checked().ok().flatten()
    }

    /// 组装的拒绝口径（尾巴线 B）：选择含不可登记种类或
    /// 跨载荷类时整单拒绝并说明——剪贴板只有一类载荷，
    /// 静默丢掉非演示分享只登记其余（旧过滤）会让回报
    /// 计数与选择不符。底栏座位读上面的 Option 形（拒绝
    /// 即置灰），弦/菜单读这里的拒绝文案。
    fn clip_selection_payload_checked(
        &self,
    ) -> Result<Option<(ClipPayload, ListId, &'static str)>, String> {
        if let Some(refusal) = self.clip_selection_refusal() {
            return Err(refusal);
        }
        Ok(self.clip_selection_payload_inner())
    }

    fn clip_selection_payload_inner(
        &self,
    ) -> Option<(ClipPayload, ListId, &'static str)> {
        match self.clip_face() {
            PasteFace::ModuleWall => {
                let ids = if !self.content.module_multi.is_empty() {
                    self.content.module_multi.clone()
                } else {
                    self.content.module_selected_id.clone().into_iter().collect()
                };
                if ids.is_empty() {
                    return None;
                }
                // 来源身份与缝同形：激活卡的分区（点卡顶缝
                // 后激活卡即选择所在分区），无激活卡时墙级。
                let source = match self.page_ref.target.current() {
                    ActivationTarget::Card(card)
                        if card.list.kind == WorkspaceKind::ContentWall
                            && card.list.key != "wall:30" =>
                    {
                        card.list.clone()
                    }
                    _ => ListId::module_wall_whole(),
                };
                Some((
                    ClipPayload::Modules(
                        ids.into_iter()
                            .map(|module_id| ClipModule { module_id })
                            .collect(),
                    ),
                    source,
                    "个模块",
                ))
            }
            PasteFace::IndexWall => {
                let ids = if !self.index.canonical_wall_multi.is_empty() {
                    self.index.canonical_wall_multi.clone()
                } else {
                    self.index
                        .canonical_wall_selected_id
                        .clone()
                        .into_iter()
                        .collect()
                };
                if ids.is_empty() {
                    return None;
                }
                let branch = self.index.canonical_branch.clone();
                Some((
                    ClipPayload::Indexes(
                        ids.into_iter()
                            .map(|index_id| ClipIndex {
                                index_id,
                                branch: branch.clone(),
                            })
                            .collect(),
                    ),
                    match self.clip_landing("index-wall:") {
                        Some(landing) => ListId::index_wall(&landing.suffix),
                        None => ListId::index_wall_whole(),
                    },
                    "个索引",
                ))
            }
            PasteFace::ShowroomMine | PasteFace::ShowroomOther => {
                if matches!(self.showroom.stack.top(), SrFrame::History(_)) {
                    return None;
                }
                // 非演示分享载荷组装（尾巴线 B，item_id 语义
                // 已核实）：showroom→演示、module_index→
                // 索引（item_id 即索引 id）、product→产品卡
                // （item_id 即产品 id）；其余种类与跨类选择
                // 由 clip_selection_refusal 整单拒绝，这里
                // 只组装同类全集，不再静默过滤。
                let selection = self.clip_showroom_selection();
                if selection.is_empty() {
                    return None;
                }
                // 来源身份：我的区读激活分区的缝身份（收藏/
                // 本地文件夹），其余区读整墙身份（与调序座
                // 位的个人座位键同形）。
                let source = if self.showroom.zone == "library" {
                    match self.clip_landing("showroom-library:") {
                        Some(landing) if landing.suffix == "favorites" => {
                            ListId::showroom_favorites()
                        }
                        Some(landing) => {
                            ListId::showroom_library(&landing.suffix)
                        }
                        None => ListId::showroom_zone("library"),
                    }
                } else {
                    ListId::showroom_zone(&self.showroom.zone)
                };
                match selection[0].1.as_str() {
                    "module_index" => Some((
                        ClipPayload::Indexes(
                            selection
                                .into_iter()
                                .map(|(index_id, _, _)| ClipIndex {
                                    index_id,
                                    branch: "main".to_string(),
                                })
                                .collect(),
                        ),
                        source,
                        "个索引",
                    )),
                    "product" => Some((
                        ClipPayload::Cards {
                            domain: ClipCardDomain::Product,
                            items: selection
                                .into_iter()
                                .map(|(id, _, _)| ClipCard {
                                    id,
                                    product_id: String::new(),
                                })
                                .collect(),
                        },
                        source,
                        "个产品",
                    )),
                    _ => Some((
                        ClipPayload::Presentations(
                            selection
                                .into_iter()
                                .map(|(item_id, _, title)| ClipPresentation {
                                    local: self.showroom_is_local(&item_id),
                                    item_id,
                                    title,
                                })
                                .collect(),
                        ),
                        source,
                        "份演示",
                    )),
                }
            }
            PasteFace::Search => {
                // 搜索命中载荷（尾巴线 B）：同类全集登记，
                // 页面命中登记其引用身份（core 锚引用），
                // 跨类由 refusal 整单拒绝。
                let hits = self.clip_search_selection();
                if hits.is_empty() {
                    return None;
                }
                use crate::workspace_controls::SearchTarget as T;
                let source = ListId::search();
                match &hits[0].target {
                    T::Module(_) => Some((
                        ClipPayload::Modules(
                            hits.iter()
                                .filter_map(|hit| match &hit.target {
                                    T::Module(id) => Some(ClipModule {
                                        module_id: id.clone(),
                                    }),
                                    _ => None,
                                })
                                .collect(),
                        ),
                        source,
                        "个模块",
                    )),
                    T::Index(_) => Some((
                        ClipPayload::Indexes(
                            hits.iter()
                                .filter_map(|hit| match &hit.target {
                                    T::Index(id) => Some(ClipIndex {
                                        index_id: id.clone(),
                                        branch: self
                                            .index
                                            .canonical_branch
                                            .clone(),
                                    }),
                                    _ => None,
                                })
                                .collect(),
                        ),
                        source,
                        "个索引",
                    )),
                    T::Page { .. } => Some((
                        ClipPayload::PageRefs(
                            hits.iter()
                                .filter_map(|hit| match &hit.target {
                                    T::Page {
                                        page_id,
                                        reference_id,
                                        ..
                                    } if !reference_id.is_empty() => {
                                        Some(ClipItem {
                                            reference_id: reference_id
                                                .clone(),
                                            page_id: page_id.clone(),
                                        })
                                    }
                                    _ => None,
                                })
                                .collect(),
                        ),
                        source,
                        "页",
                    )),
                }
            }
            PasteFace::ProductWall => {
                let ids = if !self.products.multi.is_empty() {
                    self.products.multi.clone()
                } else {
                    self.products.selected.clone().into_iter().collect()
                };
                if ids.is_empty() {
                    return None;
                }
                let source = match self.clip_landing("product-wall:") {
                    Some(landing) => ListId::product_wall(&landing.suffix),
                    None => {
                        // 无激活目标：首选产品所在分区。
                        let folder = ids
                            .first()
                            .and_then(|first| {
                                self.products
                                    .items
                                    .iter()
                                    .find(|row| s(row, "id") == *first)
                                    .map(|row| s(row, "folder_id"))
                            })
                            .unwrap_or_default();
                        ListId::product_wall(&folder)
                    }
                };
                Some((
                    ClipPayload::Cards {
                        domain: ClipCardDomain::Product,
                        items: ids
                            .into_iter()
                            .map(|id| ClipCard {
                                id,
                                product_id: String::new(),
                            })
                            .collect(),
                    },
                    source,
                    "个产品",
                ))
            }
            PasteFace::ProductDetail => {
                let ProductsFrame::Detail(st) = self.products.stack.top() else {
                    return None;
                };
                // 材料多选整批登记（S2 选择模型已并入材料，
                // S3 的单选载荷在此对齐）：有效选择全集，
                // 来源分区读首选材料的文件夹。
                let ids = effective_selection(&st.mat_selected, &st.mat_multi);
                if ids.is_empty() {
                    return None;
                }
                let folder = st.detail["materials"]
                    .as_array()
                    .and_then(|rows| {
                        rows.iter()
                            .find(|row| s(row, "id") == ids[0])
                            .map(|row| s(row, "folder_id"))
                    })
                    .unwrap_or_default();
                Some((
                    ClipPayload::Cards {
                        domain: ClipCardDomain::Material,
                        items: ids
                            .into_iter()
                            .map(|id| ClipCard {
                                id,
                                product_id: st.product_id.clone(),
                            })
                            .collect(),
                    },
                    ListId::product_materials(&st.product_id, &folder),
                    "个材料",
                ))
            }
            _ => None,
        }
    }

    /// 演示墙选择的种类分类（尾巴线 B 共享组装）：每张
    /// 选中卡的 (item_id, item_kind, title)——种类读分享
    /// 记录/收藏引用（两处同形 item_kind+item_id），无记录
    /// 者是演示本体（组织/群组/本地墙）。组装、拒绝判定与
    /// 菜单置灰读同一分类，不各判一份。
    pub(crate) fn clip_showroom_selection(
        &self,
    ) -> Vec<(String, String, String)> {
        self.showroom
            .targets()
            .into_iter()
            .map(|id| {
                let record = self
                    .inbox
                    .iter()
                    .chain(self.library_refs.iter())
                    .find(|rec| s(rec, "item_id") == id);
                let kind = record
                    .map(|rec| s(rec, "item_kind"))
                    .filter(|kind| !kind.is_empty())
                    .unwrap_or_else(|| "showroom".to_string());
                let title = record
                    .map(|rec| s(rec, "title"))
                    .filter(|title| !title.is_empty())
                    .or_else(|| {
                        self.local_showroom
                            .iter()
                            .chain(self.showroom_live.iter())
                            .find(|it| s(it, "id") == id)
                            .map(|it| s(it, "title"))
                    })
                    .unwrap_or_default();
                (id, kind, title)
            })
            .collect()
    }

    /// 分享种类是否有剪贴板载荷类（菜单置灰与组装同判）。
    pub(crate) fn clip_share_kind_mappable(kind: &str) -> bool {
        matches!(kind, "showroom" | "module_index" | "product")
    }

    /// 搜索页的选中命中（选择序，位置身份解析回命中行）。
    pub(crate) fn clip_search_selection(
        &self,
    ) -> Vec<crate::workspace_controls::SearchHit> {
        effective_selection(
            &self.workspace_controls.search_anchor,
            &self.workspace_controls.search_multi,
        )
        .iter()
        .filter_map(|pos| pos.parse::<usize>().ok())
        .filter_map(|pos| self.workspace_controls.search_hits.get(pos).cloned())
        .collect()
    }

    /// 选择组装的拒绝文案（见 clip_selection_payload_checked）。
    fn clip_selection_refusal(&self) -> Option<String> {
        // #12.5 history rows are version references, not
        // decks: copy/cut stand grey there (the version
        // order is the number order — no drag, no seam, no
        // clipboard payload; 发送到演示页面 makes the wall
        // shortcut instead). Registering the composite
        // `show@release` id pasted a phantom deck copy.
        if self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::History(_))
            && self.showroom.active_card().is_some()
        {
            return Some(
                tr("历史版本不能复制或剪切：用「发送到演示页面」创建快捷方式")
                    .to_string(),
            );
        }
        match self.clip_face() {
            PasteFace::ShowroomMine | PasteFace::ShowroomOther => {
                let selection = self.clip_showroom_selection();
                if let Some((_, kind, _)) = selection
                    .iter()
                    .find(|(_, kind, _)| !Self::clip_share_kind_mappable(kind))
                {
                    return Some(format!(
                        "所选含暂不支持复制的分享种类（{kind}），未登记剪贴板"
                    ));
                }
                let mut kinds: Vec<&str> =
                    selection.iter().map(|(_, kind, _)| kind.as_str()).collect();
                kinds.sort_unstable();
                kinds.dedup();
                (kinds.len() > 1).then(|| {
                    "所选种类不同（演示/索引/产品），剪贴板一次只能登记一类，请同类选择后复制"
                        .to_string()
                })
            }
            PasteFace::Search => {
                use crate::workspace_controls::SearchTarget as T;
                let hits = self.clip_search_selection();
                if hits.iter().any(|hit| {
                    matches!(&hit.target, T::Page { reference_id, .. } if reference_id.is_empty())
                }) {
                    return Some(
                        "所选页面命中没有引用身份，未登记剪贴板".to_string(),
                    );
                }
                let mut kinds: Vec<&str> = hits
                    .iter()
                    .map(|hit| match hit.target {
                        T::Module(_) => "module",
                        T::Index(_) => "index",
                        T::Page { .. } => "page",
                    })
                    .collect();
                kinds.sort_unstable();
                kinds.dedup();
                (kinds.len() > 1).then(|| {
                    "所选命中种类不同（模块/索引/页面），剪贴板一次只能登记一类，请同类选择后复制"
                        .to_string()
                })
            }
            _ => None,
        }
    }

    /// 页地址（version:slot+语言组）解析为页面引用载荷条目
    /// （尾巴线 B 共享解析）：读该版本该语言组的页面行，
    /// 按 position 取槽位行（行序即 position 序，缺 position
    /// 时按下标），引用身份与实体身份分开带回。演示详情
    /// 页卡只有 version:slot 身份，复制/剪切经此登记真引用，
    /// 粘到 #31/#30 走既有分发表。
    pub(crate) fn clip_page_ref_item(
        &self,
        version_id: &str,
        slot: usize,
        lang: &str,
    ) -> Result<ClipItem, String> {
        let language = if lang.is_empty() {
            self.pref_lang()
        } else {
            lang.to_string()
        };
        let resp = self.call_work(
            "GET",
            &format!(
                "/v1/module-versions/{version_id}/pages?language={}",
                query_component(&language)
            ),
            None,
        )?;
        let rows = resp
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let row = rows
            .iter()
            .find(|row| i(row, "position") == slot as i64)
            .or_else(|| rows.get(slot))
            .ok_or_else(|| "该页不在本地库，无法登记页面引用".to_string())?;
        let reference_id = s(row, "reference_id");
        let page_id = s(row, "id");
        if reference_id.is_empty() || page_id.is_empty() {
            return Err("该页不在本地库，无法登记页面引用".to_string());
        }
        Ok(ClipItem {
            reference_id,
            page_id,
        })
    }

    /// 演示详情页卡的复制/剪切登记（尾巴线 B）：菜单、弦与
    /// 底栏座位共用——解析引用身份后登记 PageRefs 载荷，
    /// 来源是演示详情页墙。切换语言视图只读：复制可登记
    /// 所呈语言组的引用，剪切站下（allow_cut 由面判定）。
    pub(crate) fn clip_register_deck_page(
        &mut self,
        item_id: &str,
        page: &ShowroomPage,
        cut: bool,
        allow_cut: bool,
    ) -> bool {
        if self.clip_session_active() {
            return false;
        }
        if cut && !allow_cut {
            self.msg = "切换语言视图只读，不能剪切页面".to_string();
            return true;
        }
        match self.clip_page_ref_item(&page.version_id, page.slot, &page.lang) {
            Ok(item) => {
                self.page_ref.clipboard.set_payload(
                    if cut { ClipOp::Cut } else { ClipOp::Copy },
                    ClipPayload::PageRefs(vec![item]),
                    ListId::deck(item_id),
                );
                self.msg = if cut {
                    "已剪切 1 页：粘贴成功后来源引用才会移除".to_string()
                } else {
                    "已复制 1 页".to_string()
                };
            }
            Err(e) => {
                self.msg = format!(
                    "{}失败：{e}",
                    if cut { "剪切" } else { "复制" }
                );
            }
        }
        true
    }

    /// 材料选择的复制/剪切登记（详情面菜单入口，理由见
    /// clip_paste_materials_into）：载荷与来源分区与弦
    /// 路径的 clip_selection_payload 同形。
    pub(crate) fn clip_register_materials(
        &mut self,
        product_id: &str,
        ids: Vec<String>,
        folder: &str,
        cut: bool,
    ) {
        if ids.is_empty() || self.clip_session_active() {
            return;
        }
        let count = ids.len();
        self.page_ref.clipboard.set_payload(
            if cut { ClipOp::Cut } else { ClipOp::Copy },
            ClipPayload::Cards {
                domain: ClipCardDomain::Material,
                items: ids
                    .into_iter()
                    .map(|id| ClipCard {
                        id,
                        product_id: product_id.to_string(),
                    })
                    .collect(),
            },
            ListId::product_materials(product_id, folder),
        );
        self.msg = if cut {
            format!("已剪切 {count} 个材料：到目标位置粘贴即完成移动")
        } else {
            format!("已复制 {count} 个材料")
        };
    }

    /// 单对象登记（搜索命中/最近行，第二批线 A）：种类
    /// 决定载荷类，来源读整墙身份（无分区上下文）。
    /// kind: "unit" | "index" | "showroom"。
    pub(crate) fn clip_register_typed(
        &mut self,
        kind: &str,
        id: &str,
        title: &str,
        cut: bool,
    ) {
        if self.clip_session_active() {
            return;
        }
        let (payload, source, label) = match kind {
            "unit" => (
                ClipPayload::Modules(vec![ClipModule {
                    module_id: id.to_string(),
                }]),
                ListId::module_wall_whole(),
                "模块",
            ),
            "index" => (
                ClipPayload::Indexes(vec![ClipIndex {
                    index_id: id.to_string(),
                    branch: self.index.canonical_branch.clone(),
                }]),
                ListId::index_wall_whole(),
                "索引",
            ),
            "showroom" => {
                // A composite history id registers only as
                // the wall shortcut it actually is; a bare
                // history reference has no payload.
                if id.contains('@')
                    && !self.local_showroom.iter().any(|x| {
                        s(x, "id") == id
                            && x["release_shortcut"].as_bool() == Some(true)
                    })
                {
                    self.msg = tr(
                        "历史版本不能复制或剪切：用「发送到演示页面」创建快捷方式",
                    )
                    .to_string();
                    return;
                }
                (
                    ClipPayload::Presentations(vec![ClipPresentation {
                        item_id: id.to_string(),
                        title: title.to_string(),
                        local: self.showroom_is_local(id),
                    }]),
                    ListId::showroom_zone("library"),
                    "演示",
                )
            }
            _ => return,
        };
        self.page_ref.clipboard.set_payload(
            if cut { ClipOp::Cut } else { ClipOp::Copy },
            payload,
            source,
        );
        self.msg = if cut {
            format!("已剪切{label}「{title}」：到目标位置粘贴即完成移动")
        } else {
            format!("已复制{label}「{title}」")
        };
    }

    /// 局域网待保存行的复制/剪切登记（旧尾 T3）：对象
    /// 与落点与全站分享行一致——登记 LanShares 载荷，
    /// 粘到「我的」/收藏走 LAN 保存闸入库（分发表
    /// ShowroomMine/ShowroomFavoritesFromLanShares）。
    /// 登记剪切不动待保存行、不撤回分享：剪切粘贴
    /// 降级为复制（同组织分享），接收方删记录与
    /// 分享者撤回仍只走各自原入口。
    pub(crate) fn clip_register_lan_share(
        &mut self,
        code: &str,
        title: &str,
        cut: bool,
    ) {
        if code.is_empty() || self.clip_session_active() {
            return;
        }
        self.page_ref.clipboard.set_payload(
            if cut { ClipOp::Cut } else { ClipOp::Copy },
            ClipPayload::LanShares(vec![ClipLanShare {
                code: code.to_string(),
                title: title.to_string(),
            }]),
            ListId::showroom_zone("inbox"),
        );
        self.msg = if cut {
            format!(
                "已剪切局域网分享「{title}」：粘贴到「我的」按复制保存，待保存行不删、不撤回"
            )
        } else {
            format!("已复制局域网分享「{title}」：到「我的」粘贴即保存到我的库")
        };
    }

    /// Ctrl+C / Ctrl+X 在 S3 面上的登记（底栏座位走同一组
    /// 装）：有选择才登记并返回 true，弦才被消费。
    pub(crate) fn clip_register_selection(&mut self, cut: bool) -> bool {
        if self.clip_session_active() {
            return false;
        }
        // 演示详情：选中页卡登记引用载荷（解析在登记时做，
        // 不进每帧组装——底栏座位另有廉价形，见 deck_bar）。
        if self.clip_face() == PasteFace::ShowroomDetail {
            let deck = match self.showroom.stack.top() {
                SrFrame::Deck(st) => st.selected_page.and_then(|at| {
                    deck_display_pages(st).get(at).cloned().map(|page| {
                        (s(&st.item, "id"), page, st.view_lang.is_none())
                    })
                }),
                SrFrame::Wall | SrFrame::History(_) => None,
            };
            return match deck {
                Some((item_id, page, allow_cut)) => {
                    self.clip_register_deck_page(&item_id, &page, cut, allow_cut)
                }
                None => false,
            };
        }
        // #20.1.1 条目（Q7）：激活条目卡的整批登记走面内
        // service copy / cut——底栏座位与条目菜单的同一
        // 落点；此前弦在此面组装不出载荷（clip_face 的
        // IndexEntries 不在组装表里），条目复制/剪切只
        // 有菜单与底栏，Ctrl+C/X 是死的。
        if self.clip_face() == PasteFace::IndexEntries
            && self.canonical_entry_clip_ready()
        {
            if cut {
                self.canonical_service_cut();
            } else {
                self.canonical_service_copy();
            }
            return true;
        }
        // #31 版本区（Q7）：标记版本集登记 Versions 载荷
        // ——版本卡菜单 ClipCopyVersions / ClipCutVersions
        // 与底栏座位的同一形状（来源身份与版本区缝同
        // 形）。页选择优先由弦的上一段处理；到这里说明
        // 页选择为空，标记集是本面站立的选择。无标记时
        // 不登记（活动版本不是选择，复制它走版本卡菜
        // 单/底栏的显式座位，不由弦猜）。
        if self.clip_face() == PasteFace::UnitDetail {
            let marked = match self.content.stack.top() {
                ContentFrame::Unit(st) => st
                    .canonical
                    .as_ref()
                    .filter(|cu| cu.found && !cu.clip_version_selection.is_empty())
                    .map(|cu| (st.unit_id.clone(), cu.clip_version_selection.clone())),
                _ => None,
            };
            if let Some((unit_id, version_ids)) = marked {
                let count = version_ids.len();
                let versions = version_ids
                    .into_iter()
                    .map(|version_id| crate::page_ref_state::ClipVersion {
                        module_id: unit_id.clone(),
                        version_id,
                    })
                    .collect();
                let source = crate::page_ref_state::ListId::versions(&unit_id);
                if cut {
                    self.page_ref.clipboard.set_cut_versions(versions, source);
                    self.msg = format!(
                        "已剪切 {count} 个版本：移走最后一个正式版会直接合并整个模块（此路径豁免合并确认弹窗）（含剩余草稿），粘贴到索引只添加引用"
                    );
                } else {
                    self.page_ref.clipboard.set_copy_versions(versions, source);
                    self.msg =
                        format!("已复制 {count} 个版本：粘贴到索引将生成钉住该版本的条目");
                }
                return true;
            }
            return false;
        }
        let (payload, source, noun) = match self.clip_selection_payload_checked() {
            Ok(Some(assembled)) => assembled,
            Ok(None) => return false,
            Err(refusal) => {
                self.msg = refusal;
                return true;
            }
        };
        let count = payload.item_ids().len();
        self.page_ref.clipboard.set_payload(
            if cut { ClipOp::Cut } else { ClipOp::Copy },
            payload,
            source,
        );
        self.msg = if cut {
            format!("已剪切 {count} {noun}：到目标位置粘贴即完成移动")
        } else {
            format!("已复制 {count} {noun}")
        };
        true
    }

    /// Ctrl+V 的内部分发（线 S3）：剪贴板为空或载荷与当前面
    /// 不兼容时返回 false，调用方回退外部/文件通道；兼容时
    /// 执行并返回 true——成功失败都在内部回报，不再落外部。
    pub(crate) fn clip_paste_internal(&mut self) -> bool {
        if self.clip_session_active() {
            return false;
        }
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            return false;
        };
        if clip.payload.is_empty() {
            return false;
        }
        let route = paste_route(clip.payload.kind(), self.clip_face());
        match route {
            PasteRoute::Incompatible => false,
            PasteRoute::ModuleIntoVersionZone if clip.op == ClipOp::Cut => {
                self.canonical_paste_key();
                true
            }
            PasteRoute::ModuleIntoVersionZone => false,
            // #31 的两格执行本体在 ref_ops（页组/版本区）。
            PasteRoute::PageGroup | PasteRoute::VersionZone => {
                self.canonical_paste_key();
                true
            }
            // #20.1.1 的三格执行本体在 pasteboard。
            PasteRoute::IndexEntriesFromVersions
            | PasteRoute::IndexEntriesFromEntries
            | PasteRoute::IndexEntriesFromModules => {
                self.canonical_service_paste();
                true
            }
            PasteRoute::ModuleWallFromModules => {
                self.clip_paste_modules_to_wall(&clip);
                true
            }
            PasteRoute::ModuleWallFromPageRefs => {
                self.clip_paste_page_refs_to_wall(&clip);
                true
            }
            PasteRoute::IndexWallFromIndexes => {
                self.clip_paste_indexes_to_wall(&clip);
                true
            }
            PasteRoute::ShowroomMineFromPresentations
            | PasteRoute::ShowroomFavoritesFromPresentations => {
                self.clip_paste_presentations_to_mine(&clip);
                true
            }
            PasteRoute::ShowroomMineFromLanShares
            | PasteRoute::ShowroomFavoritesFromLanShares => {
                self.clip_paste_lan_shares_to_mine(&clip);
                true
            }
            PasteRoute::ProductWallFromCards => {
                self.clip_paste_products_to_wall(&clip);
                true
            }
            PasteRoute::ProductDetailFromCards => {
                self.clip_paste_materials_to_detail(&clip);
                true
            }
            PasteRoute::DeckWorkingOrder => {
                self.clip_paste_into_deck(&clip);
                true
            }
        }
    }

    /// 一个版本的整段页（演示详情单位载荷的展开，旧尾
    /// T1）：按语言偏好（条目载荷带其落地语言时用它）
    /// 读该版本语言组，页序即 position 序，语言戳读解
    /// 析后的实际组。版本不在本库或组内无页整单失败。
    fn clip_deck_version_pages(
        &self,
        version_id: &str,
        language: &str,
    ) -> Result<Vec<ShowroomPage>, String> {
        let language = if language.is_empty() {
            self.pref_lang()
        } else {
            language.to_string()
        };
        let resp = self.call_work(
            "GET",
            &format!(
                "/v1/module-versions/{version_id}/pages?language={}",
                query_component(&language)
            ),
            None,
        )?;
        let resolved = s(&resp, "language");
        let mut rows: Vec<(i64, ShowroomPage)> = resp
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|row| {
                let position = i(row, "position");
                usize::try_from(position).ok().map(|slot| {
                    (
                        position,
                        ShowroomPage {
                            version_id: version_id.to_string(),
                            slot,
                            note: String::new(),
                            lang: resolved.clone(),
                        },
                    )
                })
            })
            .collect();
        rows.sort_by_key(|(position, _)| *position);
        let pages: Vec<ShowroomPage> =
            rows.into_iter().map(|(_, page)| page).collect();
        if pages.is_empty() {
            return Err("所粘版本在本库没有可呈现的页面".to_string());
        }
        Ok(pages)
    }

    /// 模块的最新活动正式版（latest 槽的解析版本，与
    /// #20.1.1 模块粘贴同一读法：正式行取最大号，回收
    /// 站/已消耗行不进列表）。
    fn clip_deck_latest_formal(&self, module_id: &str) -> Result<String, String> {
        let detail = self.call_work("GET", &format!("/v1/modules/{module_id}"), None)?;
        detail
            .get("versions")
            .and_then(Value::as_array)
            .and_then(|versions| {
                versions
                    .iter()
                    .filter(|v| s(v, "kind") == "formal")
                    .max_by_key(|v| {
                        qimu_core::semver::SemVer::parse_lenient(&s(v, "number"))
                    })
                    .map(|v| s(v, "id"))
            })
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "所粘模块没有可引用的正式版".to_string())
    }

    /// 页引用/版本/条目/模块 → 演示详情个人工作序（分
    /// 发表 DeckWorkingOrder，旧尾 T1）：与外部片段粘贴
    /// 同一落点座（deck_paste_seat：定位缝→激活卡后→
    /// 选中页后→末尾，空 deck 落缝 0）、同一工作序、
    /// 同一另存通道——原稿钉版永不写。页引用逐页入序
    /// （引用解析回其站立地址，实体不复制）；版本/条
    /// 目/模块按（模块，版本）单位整段入序，latest 槽
    /// 解析到最新正式版、fixed 槽钉所带版本，解析版本
    /// 已在工作序或载荷内同槽重复时整单失败（不静默
    /// 覆盖/重复插入，deck_slot_collision）。全部校验
    /// 在插入前完成，失败时工作序、激活目标与剪贴板
    /// 一律不变（§7.3）。剪切降级复制（引用型落点，
    /// §4.5 同理）：来源不删、剪切状态不消费，可重复
    /// 粘。切换语言视图只读，粘贴站下并说明。
    fn clip_paste_into_deck(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let (item_id, switched, selected, order) = match self.showroom.stack.top() {
            SrFrame::Deck(st) => (
                s(&st.item, "id"),
                st.view_lang.is_some(),
                st.selected_page,
                deck_display_pages(st),
            ),
            SrFrame::Wall | SrFrame::History(_) => return,
        };
        if switched {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            self.msg = "粘贴失败：切换语言视图只读，回到原语言再粘贴".to_string();
            return;
        }
        // 展开载荷为页段 + 单位槽候选；任一失败整单失败。
        let expanded: Result<
            (Vec<ShowroomPage>, Vec<(String, String, String)>, &'static str),
            String,
        > = (|| {
            match &clip.payload {
                ClipPayload::PageRefs(items) => {
                    let local = self
                        .local
                        .clone()
                        .ok_or_else(|| "本地库不可用".to_string())?;
                    let mut pages = Vec::new();
                    for item in items {
                        let (version_id, lang, slot) = local
                            .page_reference_address(&item.reference_id)
                            .ok_or_else(|| {
                                "所粘页面引用已不在本地库".to_string()
                            })?;
                        pages.push(ShowroomPage {
                            version_id,
                            slot,
                            note: String::new(),
                            lang,
                        });
                    }
                    Ok((pages, Vec::new(), "页"))
                }
                ClipPayload::Versions(versions) => {
                    let mut pages = Vec::new();
                    let mut candidates = Vec::new();
                    for v in versions {
                        pages.extend(self.clip_deck_version_pages(&v.version_id, "")?);
                        candidates.push((
                            v.module_id.clone(),
                            format!("fixed:{}", v.version_id),
                            v.version_id.clone(),
                        ));
                    }
                    Ok((pages, candidates, "个版本"))
                }
                ClipPayload::Entries(entries) => {
                    let mut pages = Vec::new();
                    let mut candidates = Vec::new();
                    for e in entries {
                        let latest =
                            qimu_core::module_model::entry_policy_is_latest(
                                &e.policy_json,
                            );
                        let version_id = if latest {
                            self.clip_deck_latest_formal(&e.module_id)?
                        } else {
                            e.version_id.clone()
                        };
                        pages.extend(
                            self.clip_deck_version_pages(&version_id, &e.language)?,
                        );
                        candidates.push((
                            e.module_id.clone(),
                            if latest {
                                "latest".to_string()
                            } else {
                                format!("fixed:{}", e.version_id)
                            },
                            version_id,
                        ));
                    }
                    Ok((pages, candidates, "条条目"))
                }
                ClipPayload::Modules(modules) => {
                    let mut pages = Vec::new();
                    let mut candidates = Vec::new();
                    for m in modules {
                        let version_id =
                            self.clip_deck_latest_formal(&m.module_id)?;
                        pages.extend(self.clip_deck_version_pages(&version_id, "")?);
                        candidates.push((
                            m.module_id.clone(),
                            "latest".to_string(),
                            version_id,
                        ));
                    }
                    Ok((pages, candidates, "个模块"))
                }
                _ => Err("这类内容不能粘贴到演示详情".to_string()),
            }
        })();
        let (pages, candidates, noun) = match expanded {
            Ok(expanded) if !expanded.0.is_empty() => expanded,
            Ok(_) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = "粘贴失败：剪贴板为空".to_string();
                return;
            }
            Err(e) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = format!("粘贴失败：{e}（工作序未改动，剪贴板保留）");
                return;
            }
        };
        let mut present: Vec<String> = Vec::new();
        for page in &order {
            if !present.contains(&page.version_id) {
                present.push(page.version_id.clone());
            }
        }
        if deck_slot_collision(&present, &candidates).is_some() {
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            self.msg =
                "粘贴失败：所粘版本已在本演示工作序中（同一版本整段只入一次），未重复插入"
                    .to_string();
            return;
        }
        let ids: Vec<String> = order
            .iter()
            .map(|pg| format!("{}:{}", pg.version_id, pg.slot))
            .collect();
        let seat = deck_paste_seat(
            &ids,
            self.page_ref.target.current(),
            &ListId::deck(&item_id),
            selected,
        );
        let count = pages.len();
        let units = candidates.len();
        if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
            if s(&st.item, "id") != item_id {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = "粘贴失败：演示已切换".to_string();
                return;
            }
            let mut next = deck_display_pages(st);
            let at = seat.min(next.len());
            for (k, page) in pages.into_iter().enumerate() {
                next.insert(at + k, page);
            }
            st.reorder = Some(next);
            st.selected_page = Some(at + count - 1);
            st.saved_copy = None;
        }
        let outcome = if clip.op == ClipOp::Cut {
            PasteOutcome::CutDowngradedToIndex
        } else {
            PasteOutcome::CopySucceeded
        };
        self.page_ref.on_paste_outcome(outcome);
        self.msg = if clip.op == ClipOp::Cut {
            format!(
                "已粘贴 {count} 页到工作序（剪切降级为复制：来源保留、剪切状态未消费，可重复粘贴）；点「另存为我的演示」生成新稿，原稿不变"
            )
        } else if units > 0 {
            format!(
                "已粘贴 {units} {noun}整段 {count} 页到工作序；点「另存为我的演示」生成新稿，原稿不变"
            )
        } else {
            format!(
                "已粘贴 {count} 页到工作序；点「另存为我的演示」生成新稿，原稿不变"
            )
        };
    }

    /// #30 墙的粘贴落点：激活缝（文件夹＋后邻居）或激活卡
    /// （其文件夹、卡后一位）。没有激活目标返回 None——粘贴
    /// 不默认追加（规范 §五），调用方回报先点缝/卡。
    fn clip_wall_landing(&self) -> Option<(String, Option<String>)> {
        match self.page_ref.target.current() {
            ActivationTarget::Seam(anchor)
                if anchor.list.kind == WorkspaceKind::ContentWall =>
            {
                Some((anchor.list.key.clone(), anchor.after.clone()))
            }
            ActivationTarget::Card(card)
                if card.list.kind == WorkspaceKind::ContentWall =>
            {
                let folder = card.list.key.clone();
                // 卡后一位：同文件夹显示序（座位序、未座在后）
                // 中该卡的下一张；读不到就落组尾。
                let next = self
                    .call_work("GET", "/v1/modules", None)
                    .ok()
                    .and_then(|v| {
                        let mut rows: Vec<Value> = v
                            .get("modules")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|m| s(m, "folder_id") == folder)
                            .collect();
                        rows.sort_by_key(|m| {
                            let seat = m.get("seat").and_then(Value::as_i64).unwrap_or(0);
                            (seat == 0, seat)
                        });
                        let pos = rows.iter().position(|m| s(m, "id") == card.reference_id)?;
                        rows.get(pos + 1).map(|m| s(m, "id"))
                    });
                Some((folder, next))
            }
            _ => None,
        }
    }

    /// 模块 → #30（分发表 ModuleWallFromModules）：复制＝整
    /// 模块副本落缝（duplicate 路由＋reseat 到缝位）；剪切＝
    /// 移籍改夹＋reseat，身份存续，真剪切消费剪切状态。
    fn clip_paste_modules_to_wall(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let modules = clip.modules().to_vec();
        let Some((folder, before)) = self.clip_wall_landing() else {
            self.msg = "粘贴失败：先点击一条插入缝或一张模块卡片定位落点".to_string();
            return;
        };
        let mut landed: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        for m in &modules {
            let result = match clip.op {
                ClipOp::Copy => self
                    .call_work(
                        "POST",
                        &format!("/v1/modules/{}/duplicate", m.module_id),
                        Some(json!({ "folder_id": folder })),
                    )
                    .map(|v| {
                        v.get("module")
                            .map(|module| s(module, "id"))
                            .unwrap_or_default()
                    }),
                ClipOp::Cut => self
                    .call_work(
                        "POST",
                        &format!("/v1/modules/{}/folder", m.module_id),
                        Some(json!({ "folder_id": folder })),
                    )
                    .map(|_| m.module_id.clone()),
            };
            match result {
                Ok(id) if !id.is_empty() => landed.push(id),
                Ok(_) => {
                    failure = Some("副本没有返回模块身份".to_string());
                    break;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if !landed.is_empty() {
            // 落缝：整批 reseat 到后邻居之前（邻居在批内或
            // 缺席时落组尾，core 的 reseat 口径）。
            let before = before.filter(|b| !landed.contains(b));
            let _ = self.call_work(
                "POST",
                "/v1/modules/reseat",
                Some(json!({ "ids": landed, "before_id": before })),
            );
        }
        match (failure, clip.op) {
            (None, ClipOp::Copy) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                self.msg = format!("已粘贴 {} 个模块副本（含全部版本）", landed.len());
            }
            (None, ClipOp::Cut) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
                self.msg = format!("已移动 {} 个模块", landed.len());
            }
            (Some(e), _) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = if landed.is_empty() {
                    format!("粘贴失败：{e}")
                } else {
                    format!("已落 {} 个，其余失败：{e}（剪贴板保留）", landed.len())
                };
            }
        }
    }

    /// 页引用 → #30（分发表 ModuleWallFromPageRefs，用户
    /// 2026-12-15 裁定）：整组建一个新模块落缝（from-refs 的
    /// group 形）；剪切在建成后移除来源引用，真移动消费。
    fn clip_paste_page_refs_to_wall(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let items = clip.page_items().to_vec();
        let Some((folder, before)) = self.clip_wall_landing() else {
            self.msg = "粘贴失败：先点击一条插入缝或一张模块卡片定位落点".to_string();
            return;
        };
        let reference_ids: Vec<String> =
            items.iter().map(|i| i.reference_id.clone()).collect();
        let built = self.call_work(
            "POST",
            "/v1/page-ref-ops/from-refs",
            Some(json!({
                "reference_ids": reference_ids,
                "mode": "group",
                "folder_id": folder,
            })),
        );
        let module_id = match built {
            Ok(v) => v
                .get("modules")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("module"))
                .map(|m| s(m, "id"))
                .unwrap_or_default(),
            Err(e) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = format!("粘贴失败：{e}");
                return;
            }
        };
        if !module_id.is_empty() {
            let before = before.filter(|b| b != &module_id);
            let _ = self.call_work(
                "POST",
                "/v1/modules/reseat",
                Some(json!({ "ids": [module_id], "before_id": before })),
            );
        }
        if clip.op == ClipOp::Cut {
            // 来源引用在新模块建成后才移除（§7.3）。
            match self.call_work(
                "POST",
                "/v1/page-ref-ops/delete",
                Some(json!({ "reference_ids": reference_ids })),
            ) {
                Ok(_) => {
                    self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
                    self.msg = format!("已把 {} 页整组移成一个新模块", items.len());
                }
                Err(e) => {
                    self.msg = format!(
                        "新模块已建成，但来源引用移除失败：{e}（剪切状态保留）"
                    );
                }
            }
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
            self.msg = format!("已把 {} 页整组建成一个新模块", items.len());
        }
    }

    /// 索引 → #20 墙（分发表 IndexWallFromIndexes）：复制＝
    /// 结构副本落缝；剪切＝改夹＋reseat，身份存续。落点读
    /// 激活缝/卡的分区身份（index-wall:{folder}，S4 缝座
    /// 位）：缝落其后邻居之前、卡落其后一位；无激活目标
    /// 时回退选择卡/文件夹筛选组尾（S3 的锚，第二批线 A
    /// 换锚完成）。
    fn clip_paste_indexes_to_wall(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let indexes = clip.indexes().to_vec();
        let rows: Vec<Value> = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let landing = self.clip_landing("index-wall:");
        let anchor = self
            .index
            .canonical_wall_selected_id
            .clone()
            .filter(|id| rows.iter().any(|r| s(r, "id") == *id));
        let folder = match &landing {
            Some(landing) => landing.suffix.clone(),
            None => match &anchor {
                Some(id) => rows
                    .iter()
                    .find(|r| s(r, "id") == *id)
                    .map(|r| s(r, "folder_id"))
                    .unwrap_or_default(),
                None => self.index.canonical_filter.clone().unwrap_or_default(),
            },
        };
        let mut landed: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        for ix in &indexes {
            let result = match clip.op {
                ClipOp::Copy => self
                    .call_work(
                        "POST",
                        &format!("/v1/module-indexes/{}/duplicate", ix.index_id),
                        Some(json!({ "folder_id": folder })),
                    )
                    .map(|v| {
                        v.get("index")
                            .map(|index| s(index, "id"))
                            .unwrap_or_default()
                    }),
                ClipOp::Cut => {
                    // 改夹走索引管理写（name/note 原样带回）。
                    let row = rows.iter().find(|r| s(r, "id") == ix.index_id);
                    match row {
                        Some(row) => self
                            .call_work(
                                "PUT",
                                &format!("/v1/module-indexes/{}", ix.index_id),
                                Some(json!({
                                    "name": s(row, "name"),
                                    "folder_id": folder,
                                    "note": s(row, "note"),
                                })),
                            )
                            .map(|_| ix.index_id.clone()),
                        None => Err("所剪索引已不存在".to_string()),
                    }
                }
            };
            match result {
                Ok(id) if !id.is_empty() => landed.push(id),
                Ok(_) => {
                    failure = Some("副本没有返回索引身份".to_string());
                    break;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        let mut reorder_failure: Option<String> = None;
        if !landed.is_empty() {
            // 落缝：目标文件夹组全序重排，落批插在锚卡之后
            // （无锚落组尾），reorder 路由收全组新序。组序先
            // 按墙面显示序（主索引优先、seat 序，同
            // canonical_index_sections 的排序键）排好再插批
            // ——此前直接用列表读的原始行序写回全组 seat，
            // 一次粘贴会把目标组既有顺序按读序重排（#20
            // 线 B）。
            let main_pairs =
                crate::index_controls::main_index_pairs(&self.folders);
            let mut group_rows: Vec<&Value> = rows
                .iter()
                .filter(|r| s(r, "folder_id") == folder)
                .filter(|r| !landed.contains(&s(r, "id")))
                .collect();
            group_rows.sort_by_key(|r| {
                let seat = i(r, "seat");
                (
                    !main_pairs.contains(&(folder.clone(), s(r, "id"))),
                    seat == 0,
                    seat,
                )
            });
            let mut group: Vec<String> =
                group_rows.iter().map(|r| s(r, "id")).collect();
            // 落位：缝的后邻居之前 / 卡的后一位 / 回退锚
            // 卡后一位 / 组尾。
            let at = match &landing {
                Some(landing) => match (&landing.after, &landing.card) {
                    (Some(after), _) => group
                        .iter()
                        .position(|g| g == after)
                        .unwrap_or(group.len()),
                    (None, Some(card)) => group
                        .iter()
                        .position(|g| g == card)
                        .map(|pos| pos + 1)
                        .unwrap_or(group.len()),
                    (None, None) => group.len(),
                },
                None => anchor
                    .as_ref()
                    .and_then(|id| group.iter().position(|g| g == id))
                    .map(|pos| pos + 1)
                    .unwrap_or(group.len()),
            };
            for (k, id) in landed.iter().enumerate() {
                group.insert(at + k, id.clone());
            }
            if let Err(e) = self.call_work(
                "POST",
                "/v1/module-indexes/reorder",
                Some(json!({ "index_ids": group })),
            ) {
                reorder_failure = Some(e);
            }
        }
        // 落批成为墙面选集（#20 线 B）：粘贴后选中落点批，
        // 反馈与后续动作都对着刚落下的卡；成功时激活目标
        // 随 outcome 清除后重座到落批末卡之后，复制可多次
        // 粘贴且每次都落在同一目标组（此前第二次 Ctrl+V
        // 回退到源选集锚卡，副本落回源文件夹）。
        if !landed.is_empty() {
            self.index.canonical_wall_selected_id = landed.last().cloned();
            self.index.canonical_wall_multi = landed.clone();
            self.index.canonical_wall_blank_menu = None;
        }
        match (failure, clip.op) {
            (None, ClipOp::Copy) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                self.msg = format!("已粘贴 {} 个索引副本（结构原样）", landed.len());
            }
            (None, ClipOp::Cut) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
                self.msg = format!("已移动 {} 个索引", landed.len());
            }
            (Some(e), _) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = if landed.is_empty() {
                    format!("粘贴失败：{e}")
                } else {
                    format!("已落 {} 个，其余失败：{e}（剪贴板保留）", landed.len())
                };
            }
        }
        if let Some(e) = reorder_failure {
            // 落夹已成、落位未成：报真状态，不冒充全成。
            self.msg = format!(
                "{}；但落位排序失败：{e}（已在目标文件夹，位置未定）",
                self.msg
            );
        } else if !landed.is_empty()
            && self.page_ref.clipboard.current().is_some_and(|clip| {
                clip.op == ClipOp::Copy
            })
        {
            // 复制保留剪贴板：重座落点到落批之后供重复粘贴。
            // 剪切成功已消费剪贴板，不重座（目标已清除）。
            if let Some(last) = landed.last() {
                self.page_ref.target.activate_card(
                    ListId::index_wall(&folder),
                    last.clone(),
                );
            }
        }
    }

    /// 演示 → 「我的」（分发表 ShowroomMineFromPresentations，
    /// 用户 2026-12-15 裁定）：复制＝复制为新演示（既有
    /// copy_presentation 通道：本地按引用复制、组织演示落
    /// 地为本地副本）；组织演示剪切降级为复制（不消费剪切
    /// 状态）；本地演示剪切粘回「我的」＝真移动（已在本库，
    /// 身份存续，消费剪切状态）。
    ///
    /// 落点读激活缝/卡的分区身份（第二批线 A）：收藏分区
    /// 粘贴＝保存到我的库（分发表 ShowroomFavorites 格，
    /// 不复制本体，剪切降级）；本地文件夹分区粘贴落夹该
    /// 文件夹（本地剪切真移动＝改夹），缝位以个人座位表
    /// （showroom:library）定序；无激活目标落未分类组尾，
    /// 既有口径。
    fn clip_paste_presentations_to_mine(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let items = clip.presentations().to_vec();
        let landing = self.clip_landing("showroom-library:");
        // 收藏分区：保存到我的库，不复制本体。保存是异步
        // 写（尾巴线 B）：提交成功只报「已提交保存」，真
        // 成功由落地文案说；提交点拒绝（离线/门控）失败
        // 文案已站立，绝不覆盖成成功，粘贴按失败回报、
        // 剪贴板与激活目标保留。
        if landing
            .as_ref()
            .is_some_and(|landing| landing.suffix == "favorites")
        {
            let landing = landing.expect("checked above");
            let mut submitted_ids: Vec<String> = Vec::new();
            let mut already = 0usize;
            let mut refused = 0usize;
            for item in &items {
                if item.local {
                    already += 1;
                    continue;
                }
                if self.save_showroom_to_library(&json!({
                    "id": item.item_id,
                    "title": item.title,
                })) {
                    submitted_ids.push(item.item_id.clone());
                } else {
                    refused += 1;
                }
            }
            // 缝位预座只给已提交者：收藏行异步到达，个人座
            // 位表先记位（行未到时座位惰性）；当前序读个人
            // 座位后的显示序，不洗掉既有收藏序。
            if !submitted_ids.is_empty() {
                let fav_order = self.apply_personal_seats(
                    "favorites",
                    self.library_refs
                        .iter()
                        .map(|e| s(e, "item_id"))
                        .collect::<Vec<String>>(),
                    |id| id.clone(),
                );
                let before = match (&landing.after, &landing.card) {
                    (Some(after), _) => Some(after.clone()),
                    (None, Some(card)) => fav_order
                        .iter()
                        .position(|id| id == card)
                        .and_then(|pos| fav_order.get(pos + 1).cloned()),
                    (None, None) => None,
                };
                self.reorder(
                    "favorites",
                    &fav_order,
                    &submitted_ids,
                    before.as_deref(),
                );
            }
            if submitted_ids.is_empty() && refused > 0 {
                // 失败文案已由保存座位站立，不覆盖。
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                return;
            }
            let submitted = submitted_ids.len();
            if clip.op == ClipOp::Cut {
                self.page_ref
                    .on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
                self.msg = if submitted > 0 {
                    format!(
                        "已提交保存 {submitted} 份演示到我的库（收藏）；来源保留，剪切状态未消费"
                    )
                } else {
                    "所粘演示已在我的库；来源保留，剪切状态未消费".to_string()
                };
            } else {
                self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                self.msg = if submitted > 0 && refused > 0 {
                    format!(
                        "已提交保存 {submitted} 份演示到我的库（收藏），{refused} 份提交失败"
                    )
                } else if submitted > 0 {
                    format!("已提交保存 {submitted} 份演示到我的库（收藏）")
                } else {
                    let _ = already;
                    "所粘演示已在我的库".to_string()
                };
            }
            return;
        }
        let folder = landing.as_ref().map(|landing| landing.suffix.clone());
        // 缝位（尾巴线 B）：有激活缝/卡时整批一个座位批次
        // ——本地成员粘贴时登记、组织成员随飞行携带、落
        // 地时登记，批次序由 reorder 的批次记录保（完成
        // 序不乱批序）；无激活目标无座位（组尾既有口径）。
        let seat_before = landing.as_ref().map(|landing| {
            let order = self.apply_personal_seats(
                "showroom:library",
                self.local_showroom
                    .iter()
                    .map(|e| s(e, "id"))
                    .collect::<Vec<String>>(),
                |id| id.clone(),
            );
            match (&landing.after, &landing.card) {
                (Some(after), _) => Some(after.clone()),
                (None, Some(card)) => order
                    .iter()
                    .position(|id| id == card)
                    .and_then(|pos| order.get(pos + 1).cloned()),
                (None, None) => None,
            }
        });
        let batch = seat_before.as_ref().map(|_| {
            format!(
                "paste:{}:{}",
                items
                    .first()
                    .map(|item| item.item_id.as_str())
                    .unwrap_or_default(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default()
            )
        });
        let make_seat = |index: usize| {
            batch.as_ref().map(|batch| crate::reorder::CanonLandSeat {
                batch: batch.clone(),
                index,
                total: items.len(),
                before: seat_before.clone().flatten(),
            })
        };
        let mut copied = 0usize;
        let mut submitted = 0usize;
        let mut failed = 0usize;
        let mut downgraded = false;
        for (index, item) in items.iter().enumerate() {
            if clip.op == ClipOp::Cut && item.local {
                // 本地演示真移动：改夹到落点文件夹（无落点
                // 分区时原地落定），身份不变。
                if let Some(folder) = &folder {
                    self.set_library_item_folder(&item.item_id, folder);
                }
                if let Some(seat) = make_seat(index) {
                    self.canon_land_seat_record(
                        &seat,
                        Some(item.item_id.clone()),
                    );
                }
                copied += 1;
                continue;
            }
            if clip.op == ClipOp::Cut && !item.local {
                downgraded = true;
            }
            match self.copy_presentation_to_folder(
                &json!({
                    "id": item.item_id,
                    "title": item.title,
                }),
                folder.as_deref(),
                make_seat(index),
            ) {
                crate::org_copy::CopyPresentationOutcome::Landed(new_id) => {
                    if let Some(seat) = make_seat(index) {
                        self.canon_land_seat_record(&seat, Some(new_id));
                    }
                    copied += 1;
                }
                crate::org_copy::CopyPresentationOutcome::Submitted => {
                    submitted += 1;
                }
                crate::org_copy::CopyPresentationOutcome::Failed => {
                    if let Some(seat) = make_seat(index) {
                        self.canon_land_seat_record(&seat, None);
                    }
                    failed += 1;
                }
            }
        }
        if copied == 0 && submitted == 0 && failed > 0 {
            // 失败文案已由复制座位站立，不覆盖成成功。
            self.page_ref.on_paste_outcome(PasteOutcome::Failed);
            return;
        }
        if clip.op == ClipOp::Cut && !downgraded {
            self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
            self.msg = format!("已移动 {} 份演示到「我的」", items.len());
        } else if downgraded {
            self.page_ref
                .on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
            self.msg =
                if submitted > 0 {
                    "组织演示不能剪走：已按复制提交落地为新演示，剪切状态保留".to_string()
                } else {
                    "组织演示不能剪走：已按复制落地为新演示，剪切状态保留".to_string()
                };
        } else {
            self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
            self.msg = if submitted > 0 && copied > 0 {
                format!(
                    "已复制 {copied} 份演示为新演示，{submitted} 份组织演示落地中，在「我的」"
                )
            } else if submitted > 0 {
                format!("{submitted} 份组织演示落地为新演示中，在「我的」")
            } else {
                format!("已复制 {copied} 份演示为新演示，在「我的」")
            };
        }
    }

    /// 产品卡 → 产品墙（分发表 ProductWallFromCards）：复制
    /// ＝深复制（材料行复制、被引不复制）；剪切＝改夹移动，
    /// 身份存续。落点读激活缝/卡的分区身份
    /// （product-wall:{folder}，第二批线 A）：落夹该文件
    /// 夹、落位缝邻居之前（调序座位 reorder "products"）；
    /// 无激活目标回退文件夹筛选/选择，无则与来源同夹
    /// （复制）或原地落定（剪切），既有口径。
    fn clip_paste_products_to_wall(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let Some((_, cards)) = clip.cards() else {
            return;
        };
        let cards = cards.to_vec();
        let landing = self.clip_landing("product-wall:");
        let folder: Option<Option<String>> = match &landing {
            Some(landing) => Some(if landing.suffix.is_empty() {
                None
            } else {
                Some(landing.suffix.clone())
            }),
            None => match (
                &self.products.folder_filter,
                &self.products.folder_sel,
            ) {
                (Some(f), _) | (_, Some(f)) => {
                    if f.is_empty() {
                        Some(None)
                    } else {
                        Some(Some(f.clone()))
                    }
                }
                _ => None,
            },
        };
        let mut landed_ids: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        for card in &cards {
            let result = match clip.op {
                ClipOp::Copy => {
                    let mut body = json!({});
                    if let Some(folder) = &folder {
                        body["folder_id"] = match folder {
                            Some(f) => json!(f),
                            None => Value::Null,
                        };
                    }
                    self.call_work(
                        "POST",
                        &format!("/v1/products/{}/duplicate", card.id),
                        Some(body),
                    )
                    .map(|v| {
                        v.get("product")
                            .map(|product| s(product, "id"))
                            .unwrap_or_default()
                    })
                }
                ClipOp::Cut => match &folder {
                    // 无落夹指定：已在墙上，真移动原地落定。
                    None => Ok(card.id.clone()),
                    Some(folder) => self
                        .call_work(
                            "PATCH",
                            &format!("/v1/products/{}", card.id),
                            Some(json!({
                                "folder_id": match folder {
                                    Some(f) => json!(f),
                                    None => Value::Null,
                                }
                            })),
                        )
                        .map(|_| card.id.clone()),
                },
            };
            match result {
                Ok(id) if !id.is_empty() => landed_ids.push(id),
                Ok(_) => {
                    failure = Some("副本没有返回产品身份".to_string());
                    break;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        // 缝位定序：落批插到缝后邻居之前（卡目标落其后
        // 一位），调序座位统一接口。
        if let Some(landing) = &landing {
            if !landed_ids.is_empty() {
                // 只传本地持有产品：墙上混有 admin 下发行
                // 时 core reorder 整单拒收（第二批线 A）。
                let mut order: Vec<String> = self
                    .products
                    .items
                    .iter()
                    .filter(|row| s(row, "origin") != "admin")
                    .map(|row| s(row, "id"))
                    .collect();
                for id in &landed_ids {
                    if !order.contains(id) {
                        order.push(id.clone());
                    }
                }
                let before = match (&landing.after, &landing.card) {
                    (Some(after), _) => Some(after.clone()),
                    (None, Some(card)) => order
                        .iter()
                        .position(|id| id == card)
                        .and_then(|pos| order.get(pos + 1).cloned()),
                    (None, None) => None,
                };
                self.reorder("products", &order, &landed_ids, before.as_deref());
            }
        }
        let landed = landed_ids.len();
        self.products.stale = true;
        match (failure, clip.op) {
            (None, ClipOp::Copy) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                self.msg = format!("已粘贴 {landed} 个产品副本（深复制）");
            }
            (None, ClipOp::Cut) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
                self.msg = format!("已移动 {landed} 个产品");
            }
            (Some(e), _) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = if landed == 0 {
                    format!("粘贴失败：{e}")
                } else {
                    format!("已落 {landed} 个，其余失败：{e}（剪贴板保留）")
                };
            }
        }
    }

    /// 材料卡 → 产品详情（分发表 ProductDetailFromCards）：
    /// 复制＝材料行全字段复制进当前产品；剪切＝过户移动，
    /// 身份存续。落点读激活缝/卡的分区身份
    /// （product-materials:{product}:{folder}，第二批线
    /// A）：落夹该文件夹、落位缝邻居之前；粘贴后详情面
    /// 重读（此前只标墙 stale，详情不见新材料）。
    fn clip_paste_materials_to_detail(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
    ) {
        let ProductsFrame::Detail(st) = self.products.stack.top() else {
            return;
        };
        let target_product = st.product_id.clone();
        self.clip_paste_materials_into(clip, &target_product);
    }

    /// 材料粘贴执行本体（目标产品显式传入）：详情面渲染
    /// 中栈顶是占位墙帧（帧取出纪律），材料卡菜单的粘贴
    /// 必须走此入口并在返回后重读自己的 st——此前菜单
    /// 复制/剪切/粘贴读栈顶详情帧，渲染中恒为占位墙，
    /// 三座全死（第二批线 A 查实）。
    pub(crate) fn clip_paste_materials_into(
        &mut self,
        clip: &crate::page_ref_state::ClipboardState,
        target_product: &str,
    ) {
        let Some((_, cards)) = clip.cards() else {
            return;
        };
        let cards = cards.to_vec();
        let target_product = target_product.to_string();
        let landing =
            self.clip_landing(&format!("product-materials:{target_product}:"));
        let mut landed_ids: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        for card in &cards {
            let verb = match clip.op {
                ClipOp::Copy => "duplicate",
                ClipOp::Cut => "transfer",
            };
            let result = self
                .call_work(
                    "POST",
                    &format!(
                        "/v1/products/{}/materials/{}/{verb}",
                        card.product_id, card.id
                    ),
                    Some(json!({ "target_product_id": target_product })),
                )
                .map(|v| s(&v, "id"));
            match result {
                Ok(id) if !id.is_empty() => {
                    // 落夹：缝分区的文件夹（跨产品复制/过户
                    // 本体落未分组，缝指定时在此归夹）。
                    if let Some(landing) = &landing {
                        let _ = self.call_work(
                            "PATCH",
                            &format!(
                                "/v1/products/{target_product}/materials/{id}"
                            ),
                            Some(json!({ "folder_id": landing.suffix })),
                        );
                    }
                    landed_ids.push(id);
                }
                Ok(_) => {
                    failure = Some("材料副本没有返回身份".to_string());
                    break;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if let Some(landing) = &landing {
            if !landed_ids.is_empty() {
                // 当前材料序读回（不读栈帧：菜单路径渲染
                // 中栈顶是占位墙）＋落批，缝位定序。
                let mut order: Vec<String> = self
                    .call_work("GET", &format!("/v1/products/{target_product}"), None)
                    .ok()
                    .and_then(|v| {
                        v.get("materials")
                            .and_then(Value::as_array)
                            .map(|rows| {
                                rows.iter().map(|row| s(row, "id")).collect()
                            })
                    })
                    .unwrap_or_default();
                for id in &landed_ids {
                    if !order.contains(id) {
                        order.push(id.clone());
                    }
                }
                let before = match (&landing.after, &landing.card) {
                    (Some(after), _) => Some(after.clone()),
                    (None, Some(card)) => order
                        .iter()
                        .position(|id| id == card)
                        .and_then(|pos| order.get(pos + 1).cloned()),
                    (None, None) => None,
                };
                self.reorder(
                    &format!("product-materials:{target_product}"),
                    &order,
                    &landed_ids,
                    before.as_deref(),
                );
            }
        }
        let landed = landed_ids.len();
        self.products.stale = true;
        // 详情面重读：新材料即刻可见（帧取出—重读—放回，
        // pd_main_body 的栈纪律）。
        if landed > 0 {
            let frame = self.products.stack.replace_top(ProductsFrame::Wall);
            if let ProductsFrame::Detail(mut st) = frame {
                self.pd_reload_detail(&mut st);
                self.products.stack.replace_top(ProductsFrame::Detail(st));
            }
        }
        match (failure, clip.op) {
            (None, ClipOp::Copy) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CopySucceeded);
                self.msg = format!("已粘贴 {landed} 个材料（全字段复制）");
            }
            (None, ClipOp::Cut) => {
                self.page_ref.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
                self.msg = format!("已移动 {landed} 个材料到本产品");
            }
            (Some(e), _) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                self.msg = if landed == 0 {
                    format!("粘贴失败：{e}")
                } else {
                    format!("已落 {landed} 个，其余失败：{e}（剪贴板保留）")
                };
            }
        }
    }
}
