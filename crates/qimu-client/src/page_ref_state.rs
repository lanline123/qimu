//! 页面引用操作的状态层（页面引用规范 §三/§四/§五/§六.1/§十一）：
//! Target Manager（互斥激活目标＋逻辑锚点）与 Clipboard Manager
//! （应用级单份引用剪贴板），外加粘贴目标解析纯函数。
//!
//! 本模块只持有状态与纯函数：不读数据、不执行数据变更。数据操作
//! 归核心操作服务（Page Reference Operation Service），UI 接入归
//! 各页面线；本模块是它们之间的状态契约。
//!
//! 载荷种类（线 L4 扩展、线 S3 扩类）：剪贴板只有一份、管理
//! 器只有一个，但载荷有多类——页面引用（§四的原形）、索引条
//! 目（#20.1.1 的条目级复制/剪切）、模块版本（§4.5 经用户
//! 2026-12-06 01:21 裁定：跨到 #20 的单位是（模块，版本）），
//! 以及 S3 按用户 2026-12-15 六能力裁定补齐的模块 / 索引 /
//! 演示 / 卡片（产品·材料）四类。Copy/Cut 与载荷种类正交：
//! 消费规则只看 op 与粘贴结果（§5.2），降级与否由粘贴方按
//! 目标工作区判定、结果以 `PasteOutcome` 回报。
//!
//! 粘贴分发表（线 S3）：载荷类 × 落点面一张表
//! （`paste_route`），各面只登记自己的落点（`PasteFace`），
//! 不再各自判断载荷。内部载荷与落点面兼容时优先于外部通道
//! （PowerPoint/WPS 捕获与文件通道）；不兼容时回退外部通道，
//! 而不是报错吞掉这次粘贴。未登记的面（搜索 / 消息 / 最近 /
//! 回收站 / 投稿 / 演示厅全部·组织·分享·群组 / 媒体 / 设置
//! 等）以 `PasteFace::Registered` 点名登记，一律不兼容——
//! 它们接线时在表里加行，不另起判断。
//!
//! 与旧剪贴板域的关系：旧域以「片段文件＋页面实体 ID＋槽位
//! 下标」为货币，服务宿主互通与旧模型页搬移；本模块以「引用
//! ID＋用户选择顺序」为货币，是新基座页面引用操作唯一的状态
//! 来源。旧域已在六阶段 R4（裁定 D3）整体退役——宿主互通的
//! 捕获通道由 host_capture 接管并把捕获页归入本模块的剪贴板。
//!
//! 状态隔离（§十一）：激活目标、剪贴板、操作历史三者独立存储、
//! 独立生命周期，互不隐含清除对方——唯一的联动是粘贴结果的消费
//! 规则（§5.2），且两侧各自按自己的表执行。

// ---------------------------------------------------------------------
// 基础身份类型
// ---------------------------------------------------------------------

/// 工作区类别。粘贴降级规则（§4.5）只认 `Index`（#20）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum WorkspaceKind {
    /// #20 索引工作区（含 #20.1.1 条目墙）。
    Index,
    /// #30 模块墙 / 页面选择界面。
    ContentWall,
    /// #31 模块详情 / 编辑界面。
    UnitDetail,
    /// 其他承载页面列表的工作区。
    Other,
}

/// 一个页面列表的稳定身份：工作区类别＋列表键。
///
/// `key` 由承载面给出，必须在应用内唯一标识这个列表（如某索引的
/// 条目表、某模块某版本某语言页面组），不得包含数组下标等易变成
/// 分——列表身份要在列表内容重排后仍然指向同一个列表（§6.2）。
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ListId {
    pub kind: WorkspaceKind,
    pub key: String,
}

impl ListId {
    pub(crate) fn new(kind: WorkspaceKind, key: impl Into<String>) -> Self {
        Self {
            kind,
            key: key.into(),
        }
    }

    // 全站列表身份的唯一构造处（第二批线 A 对账）：缝座位、
    // 卡片激活、剪贴板来源、粘贴落点解析四处读同一身份，
    // 各面不得再手写键字符串——S4 的缝身份与 S3 的分表落
    // 点靠这里对齐，键形漂移在构造器一处改、全站跟随。
    // 分区墙的身份是「墙＋文件夹分区」：空文件夹＝未分类
    // 分区，身份不依赖任何卡片存在（空夹缝同此身份）。

    /// #30 模块墙的一个文件夹分区（键＝文件夹 ID 本身，
    /// 未分类为空串——#30 的既有身份，host 通道同读）。
    pub(crate) fn module_wall(folder: &str) -> Self {
        Self::new(WorkspaceKind::ContentWall, folder.to_string())
    }

    /// #30 墙整体（剪贴板来源在选择跨分区、无激活卡时
    /// 的墙级身份；缝/卡目标永远是分区身份）。
    pub(crate) fn module_wall_whole() -> Self {
        Self::new(WorkspaceKind::ContentWall, "wall:30")
    }

    /// #31 的一个页面组（语言组）。
    pub(crate) fn page_group(group_id: &str) -> Self {
        Self::new(WorkspaceKind::UnitDetail, format!("group:{group_id}"))
    }

    /// #31 的版本区（某模块的版本墙）。
    pub(crate) fn versions(module_id: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("versions:{module_id}"))
    }

    /// #105 右栏的一个语言组（以版本＋语言命名组，
    /// 组行重排后身份不变）。
    pub(crate) fn light_rail(version_id: &str, code: &str) -> Self {
        Self::new(
            WorkspaceKind::Other,
            format!("light:{version_id}:{code}"),
        )
    }

    /// #20 索引墙的一个文件夹分区。
    pub(crate) fn index_wall(folder: &str) -> Self {
        Self::new(WorkspaceKind::Index, format!("index-wall:{folder}"))
    }

    /// #20 墙整体（来源身份的墙级形，同 module_wall_whole）。
    pub(crate) fn index_wall_whole() -> Self {
        Self::new(WorkspaceKind::Index, "wall:20")
    }

    /// #20.1.1 某索引某分支的条目表（来源解析按
    /// `{index}#{branch}` 读回，pasteboard 的既有形）。
    pub(crate) fn index_entries(index_id: &str, branch: &str) -> Self {
        Self::new(WorkspaceKind::Index, format!("{index_id}#{branch}"))
    }

    /// 演示厅「我的」本地演示的一个文件夹分区。
    pub(crate) fn showroom_library(folder: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("showroom-library:{folder}"))
    }

    /// 演示厅「我的」的收藏分区（与本地分区同前缀、
    /// 保留字后缀——粘贴执行据此分流收藏落点）。
    pub(crate) fn showroom_favorites() -> Self {
        Self::new(WorkspaceKind::Other, "showroom-library:favorites")
    }

    /// 演示厅一个区的整墙（全部/组织/分享/群组：无缝
    /// 分区，卡片激活与剪贴板来源的墙级身份；键与调序
    /// 座位的个人座位表键同形 showroom:{zone}）。
    pub(crate) fn showroom_zone(zone: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("showroom:{zone}"))
    }

    /// 搜索结果页（命中载荷的来源身份；无缝/卡目标）。
    pub(crate) fn search() -> Self {
        Self::new(WorkspaceKind::Other, "search")
    }

    /// #12.5 历史版本页（版本引用列表：激活卡互斥高亮
    /// 的身份；无缝、无拖拽调序、无剪贴板落点）。
    pub(crate) fn showroom_history(show: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("showroom-history:{show}"))
    }

    /// 演示详情的页墙（个人工作序；缝/卡目标与粘贴落点
    /// 同读此身份，旧尾 T1）。
    pub(crate) fn deck(item_id: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("deck:{item_id}"))
    }

    /// #40 产品墙的一个文件夹分区。
    pub(crate) fn product_wall(folder: &str) -> Self {
        Self::new(WorkspaceKind::Other, format!("product-wall:{folder}"))
    }

    /// 产品详情材料墙的一个文件夹分区。
    pub(crate) fn product_materials(product_id: &str, folder: &str) -> Self {
        Self::new(
            WorkspaceKind::Other,
            format!("product-materials:{product_id}:{folder}"),
        )
    }
}

// ---------------------------------------------------------------------
// Target Manager（§三、§十二.1）
// ---------------------------------------------------------------------

/// 插入缝的逻辑锚点（§3.3）：目标列表身份＋前置引用 ID＋后置引用
/// ID。`before`/`after` 为 None 表示列表头/尾边界（边界恒存在）。
/// 禁止用数组下标作为缝的长期身份——下标只在解析的瞬间出现。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SeamAnchor {
    pub list: ListId,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// 激活卡片目标：一张页面卡片＝它所在列表＋它的引用 ID（§2.4：
/// 引用 ID 才是列表操作的操作对象，不是页面实体 ID）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct CardTarget {
    pub list: ListId,
    pub reference_id: String,
}

/// 全局唯一的激活目标（§3.2）：互斥枚举，结构上不可能同时激活
/// 插入缝与卡片，不维护两个互不相关的布尔变量。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) enum ActivationTarget {
    #[default]
    None,
    Seam(SeamAnchor),
    Card(CardTarget),
}

/// 锚点对当前列表内容的解析结果（§3.4）。下标只活在这一瞬间：
/// 它是「当前列表顺序下应插入的位置」，不是缝的身份。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AnchorResolution {
    /// 锚点完好（前后引用均存在且相邻）：插入下标 0..=len。
    Exact(usize),
    /// 仅复制：单侧锚点消失（或两侧不再相邻）后的降级插入下标。
    Degraded(usize),
    /// 锚点失效：复制时双侧消失，或剪切时任一校验不过。
    Invalid,
}

impl SeamAnchor {
    /// 在当前列表顺序 `current`（引用 ID 序列）下解析本锚点，
    /// 按复制口径（§3.4）：允许单侧降级，双侧消失才失败。
    pub(crate) fn resolve_for_copy(&self, current: &[String]) -> AnchorResolution {
        let pos = |id: &Option<String>| id.as_ref().and_then(|i| current.iter().position(|c| c == i));
        match (&self.before, &self.after) {
            (None, None) => {
                if current.is_empty() {
                    AnchorResolution::Exact(0)
                } else {
                    // 记录时是空表唯一位置，表已非空：降级落表头。
                    AnchorResolution::Degraded(0)
                }
            }
            (None, Some(_)) => match pos(&self.after) {
                Some(0) => AnchorResolution::Exact(0),
                Some(p) => AnchorResolution::Degraded(p),
                None => AnchorResolution::Degraded(0), // 后置消失，前置（表头边界）尚在
            },
            (Some(_), None) => match pos(&self.before) {
                Some(p) if p + 1 == current.len() => AnchorResolution::Exact(current.len()),
                Some(p) => AnchorResolution::Degraded(p + 1),
                None => AnchorResolution::Degraded(current.len()), // 前置消失，后置（表尾边界）尚在
            },
            (Some(_), Some(_)) => match (pos(&self.before), pos(&self.after)) {
                (Some(pb), Some(pa)) if pa == pb + 1 => AnchorResolution::Exact(pa),
                // 两侧都在但不再相邻：以「落后置引用之前」为准降级。
                (Some(_), Some(pa)) => AnchorResolution::Degraded(pa),
                (Some(pb), None) => AnchorResolution::Degraded(pb + 1),
                (None, Some(pa)) => AnchorResolution::Degraded(pa),
                (None, None) => AnchorResolution::Invalid,
            },
        }
    }

    /// 按剪切移动口径解析（§3.4）：前后引用必须仍然存在且保持
    /// 原相邻关系，任一不过即失效，不自动调整位置。
    pub(crate) fn resolve_for_cut(&self, current: &[String]) -> AnchorResolution {
        let pos = |id: &Option<String>| id.as_ref().and_then(|i| current.iter().position(|c| c == i));
        match (&self.before, &self.after) {
            (None, None) => {
                if current.is_empty() {
                    AnchorResolution::Exact(0)
                } else {
                    AnchorResolution::Invalid
                }
            }
            (None, Some(_)) => match pos(&self.after) {
                Some(0) => AnchorResolution::Exact(0),
                _ => AnchorResolution::Invalid,
            },
            (Some(_), None) => match pos(&self.before) {
                Some(p) if p + 1 == current.len() => AnchorResolution::Exact(current.len()),
                _ => AnchorResolution::Invalid,
            },
            (Some(_), Some(_)) => match (pos(&self.before), pos(&self.after)) {
                (Some(pb), Some(pa)) if pa == pb + 1 => AnchorResolution::Exact(pa),
                _ => AnchorResolution::Invalid,
            },
        }
    }
}

/// 粘贴结果（§5.2 的行）：Target 与 Clipboard 各自按自己的消费表
/// 解释同一结果，两侧互不代行。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PasteOutcome {
    /// 复制粘贴成功。
    CopySucceeded,
    /// 剪切真正移动成功。
    CutMoveSucceeded,
    /// 剪切粘到引用型落点（#20 条目 §4.5、演示详情工作
    /// 序旧尾 T1）、降级为复制并成功：来源保留、剪切状
    /// 态不消费，可重复粘。
    CutDowngradedToIndex,
    /// 操作失败（来源、目标、状态一律不变，§7.3）。
    Failed,
}

impl PasteOutcome {
    pub(crate) fn is_success(self) -> bool {
        !matches!(self, PasteOutcome::Failed)
    }
}

/// Target Manager：当前工作区的激活目标（§11.1）。
/// 范围＝当前工作区，离开工作区时清除（§3.5/§6.1）。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct TargetManager {
    target: ActivationTarget,
}

impl TargetManager {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn current(&self) -> &ActivationTarget {
        &self.target
    }

    /// 点击插入缝主体（§3.1）：激活该缝，替换任何旧目标（§3.2）。
    pub(crate) fn activate_seam(&mut self, anchor: SeamAnchor) {
        self.target = ActivationTarget::Seam(anchor);
    }

    /// 点击页面卡片：激活该卡，替换任何旧目标（§3.2）。
    pub(crate) fn activate_card(&mut self, list: ListId, reference_id: impl Into<String>) {
        self.target = ActivationTarget::Card(CardTarget {
            list,
            reference_id: reference_id.into(),
        });
    }

    /// 清除目标（§3.2 的「清除目标」行）。
    pub(crate) fn clear(&mut self) {
        self.target = ActivationTarget::None;
    }

    /// 点击圆形 + 进入 #30 选页：保留当前插入位置（§3.5）。
    /// 显式钩子——接入方必须调它而不是「什么都不做」，以便生命
    /// 周期规则集中在本类型内演进。
    pub(crate) fn picker_opened(&mut self) {}

    /// 取消 #30 选页返回：保留原插入位置（§3.5）。
    pub(crate) fn picker_cancelled(&mut self) {}

    /// 选页确认并成功插入：清除激活位置（§3.5）。
    pub(crate) fn insert_succeeded(&mut self) {
        self.clear();
    }

    /// 粘贴结果对激活目标的消费（§5.2）：任一成功都清除，失败
    /// 保留——失败时激活目标不变是 §7.3 的硬性要求。
    pub(crate) fn on_paste_outcome(&mut self, outcome: PasteOutcome) {
        if outcome.is_success() {
            self.clear();
        }
    }

    /// 离开当前工作区：清除激活目标（§3.5/§6.1）。剪贴板不受
    /// 影响——那是另一个独立状态（§十一），不在本类型权限内。
    pub(crate) fn leave_workspace(&mut self) {
        self.clear();
    }

    /// 某引用被删除时的目标失效处理（§3.5 末行）：被删的正是
    /// 激活卡片的引用 → 清除目标。插入缝的锚点邻居被删不在此
    /// 清除：锚点的降级/失效由粘贴时的 `resolve_for_copy` /
    /// `resolve_for_cut` 按 §3.4 判定——否则复制的单侧降级规则
    /// 将永无触发机会。
    pub(crate) fn reference_deleted(&mut self, list: &ListId, reference_id: &str) {
        if let ActivationTarget::Card(card) = &self.target {
            if card.list == *list && card.reference_id == reference_id {
                self.clear();
            }
        }
    }
}

impl ClipboardState {
    /// 页面引用载荷的只读视图：载荷不是页面引用时为空切片。
    pub(crate) fn page_items(&self) -> &[ClipItem] {
        match &self.payload {
            ClipPayload::PageRefs(items) => items,
            _ => &[],
        }
    }

    /// 索引条目载荷的只读视图：载荷不是条目时为空切片。
    pub(crate) fn entries(&self) -> &[ClipEntry] {
        match &self.payload {
            ClipPayload::Entries(entries) => entries,
            _ => &[],
        }
    }

    /// 版本载荷的只读视图：载荷不是版本时为空切片。
    pub(crate) fn versions(&self) -> &[ClipVersion] {
        match &self.payload {
            ClipPayload::Versions(versions) => versions,
            _ => &[],
        }
    }

    /// 模块载荷的只读视图（线 S3）。
    pub(crate) fn modules(&self) -> &[ClipModule] {
        match &self.payload {
            ClipPayload::Modules(modules) => modules,
            _ => &[],
        }
    }

    /// 索引载荷的只读视图（线 S3）。
    pub(crate) fn indexes(&self) -> &[ClipIndex] {
        match &self.payload {
            ClipPayload::Indexes(indexes) => indexes,
            _ => &[],
        }
    }

    /// 演示载荷的只读视图（线 S3）。
    pub(crate) fn presentations(&self) -> &[ClipPresentation] {
        match &self.payload {
            ClipPayload::Presentations(items) => items,
            _ => &[],
        }
    }

    /// 局域网分享载荷的只读视图（旧尾 T3）：载荷不是
    /// LAN 分享时为空切片。
    pub(crate) fn lan_shares(&self) -> &[ClipLanShare] {
        match &self.payload {
            ClipPayload::LanShares(items) => items,
            _ => &[],
        }
    }

    /// 卡片载荷的只读视图（线 S3）：域与条目，载荷不是卡片
    /// 时为 None。
    pub(crate) fn cards(&self) -> Option<(ClipCardDomain, &[ClipCard])> {
        match &self.payload {
            ClipPayload::Cards { domain, items } => Some((*domain, items)),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------
// Clipboard Manager（§四、§十二.2）
// ---------------------------------------------------------------------

/// 剪贴板操作类型（§4.1）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ClipOp {
    Copy,
    Cut,
}

/// 剪贴板中的一条目：（页面引用 ID, 页面实体 ID），按用户选择
/// 顺序排列（§4.1/§7.1——不是来源列表顺序）。引用 ID 是操作
/// 对象身份；实体 ID 供粘贴时指向原实体（§4.3：不复制实体）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipItem {
    pub reference_id: String,
    pub page_id: String,
}

/// 剪贴板中的一条索引条目（线 L4）：#20.1.1 条目级复制/剪切
/// 的载荷。保存的是存储条目的完整提交行字段——粘贴时按落点
/// 规则加工：复制剥掉 payload 里的 entry_id（核心为新条目铸
/// 新 ID，线 O 纪律）；剪切移动原样携带（同一索引内移动时，
/// ID 由核心按「父头部含有才保留」规则存续；跨索引移动时在
/// 目标索引铸新 ID、来源条目随即移除）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipEntry {
    /// 来源索引中这条条目的稳定 ID（线 O）。
    pub entry_id: String,
    pub module_id: String,
    pub version_id: String,
    pub language: String,
    pub policy_json: String,
    /// 存储条目的 payload 原文（entry_id 在其中）。
    pub entry_json: String,
}

/// 剪贴板中的一条版本载荷（线 L4，§4.5 经用户 2026-12-06
/// 01:21 裁定）：跨到 #20 的剪切/粘贴单位是（模块，版本）。
/// 一个载荷内的版本同属一个模块（来源面是某模块的 #31 版本
/// 墙），版本 ID 按用户选择顺序排列（§7.1）；粘到 #20.1.1 时
/// 逐版本生成条目——先引用模块、再引用对应版本，fixed 钉在
/// 所剪版本。版本永不离开所属模块：这种粘贴对 Cut 也只按复
/// 制执行（降级），不删来源、不消费剪切状态。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipVersion {
    pub module_id: String,
    pub version_id: String,
}

/// 剪贴板中的一个模块（线 S3，用户 2026-12-15 裁定）：复制
/// ＝整模块副本含全部版本（core `duplicate_module`）；剪切粘
/// #30＝移籍改夹＋reseat，身份存续的真剪切。载荷只带模块
/// ID——内容在粘贴时从库里读，剪贴板不存快照（与版本载荷
/// 同一口径）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipModule {
    pub module_id: String,
}

/// 剪贴板中的一个索引（线 S3）：复制＝结构副本落缝（core
/// `duplicate_index`：条目结构原样、引用不复制）；剪切粘
/// #20 墙＝改夹＋reseat，身份存续。`branch` 是复制时所在的
/// 分支（结构副本复制全部分支，落点面据此知道来源面）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipIndex {
    pub index_id: String,
    pub branch: String,
}

/// 剪贴板中的一份演示（线 S3）：复制粘「我的」＝复制为新演
/// 示；组织演示剪切降级为复制（不消费剪切状态，§4.5 同
/// 理）；本地演示剪切粘「我的」＝真移动（身份存续）。
/// `local` 是复制时这份演示是否在本库（决定降级与否的唯一
/// 事实，粘贴时不再猜）；`title` 供组织演示落地命名与回报。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipPresentation {
    pub item_id: String,
    pub title: String,
    pub local: bool,
}

/// 剪贴板中的一份局域网分享（旧尾 T3）：待保存行
/// （lan_share.rs）的复制/剪切对象。载荷只带待保存
/// 记录的键（分享码，或链接分享的 locator）与标题——
/// 内容不在本机、凭据（完整 token / 分享密码）不进
/// 剪贴板，粘贴时回待保存记录现读并走既有 LAN 保存
/// 闸（分享者主机为服务器、下线/过期/密码判定不变）。
/// 剪切与组织分享同口径降级为复制：登记剪切不删
/// 待保存行、不撤回分享，粘贴不消费剪切状态；接收方
/// 删记录与分享者撤回仍只走各自原入口。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipLanShare {
    pub code: String,
    pub title: String,
}

/// 卡片载荷的域（线 S3）：产品墙的产品卡与产品详情的材料
/// 卡共用一类载荷、域来区分——两者的复制语义不同（产品＝
/// 深复制，材料行复制、被引不复制；材料＝材料行全字段），
/// 落点面也不同（产品墙 / 产品详情）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ClipCardDomain {
    Product,
    Material,
}

/// 剪贴板中的一张卡（线 S3）：`id` 是产品 ID 或材料 ID；
/// 材料卡另带来源 `product_id`（剪切移动的来源核对与同产品
/// 落夹判定），产品卡该字段为空。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipCard {
    pub id: String,
    pub product_id: String,
}

/// 剪贴板载荷（线 L4，S3 扩类）：一份剪贴板只有一类载荷。
/// Copy/Cut（`ClipboardState::op`）与载荷类别正交，消费规则
/// （§5.2）只看 op 与粘贴结果，不看载荷类别。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ClipPayload {
    /// 页面引用（§4.1 的原形）：（引用 ID, 实体 ID），选择顺序。
    PageRefs(Vec<ClipItem>),
    /// 索引条目（线 L4）：存储条目的提交行，选择顺序。
    Entries(Vec<ClipEntry>),
    /// 模块版本（线 L4，§4.5 裁定口径）：（模块，版本），选择顺序。
    Versions(Vec<ClipVersion>),
    /// 模块（线 S3）：模块 ID，选择顺序。
    Modules(Vec<ClipModule>),
    /// 索引（线 S3）：（索引，分支），选择顺序。
    Indexes(Vec<ClipIndex>),
    /// 演示（线 S3）：演示条目，选择顺序。
    Presentations(Vec<ClipPresentation>),
    /// 局域网分享（旧尾 T3）：待保存行，选择顺序。
    LanShares(Vec<ClipLanShare>),
    /// 卡片（线 S3）：域＋条目，选择顺序。
    Cards {
        domain: ClipCardDomain,
        items: Vec<ClipCard>,
    },
}

/// 载荷类别（线 S3）：分发表的行键。卡片类带域——产品卡与
/// 材料卡在表里是两行，不靠落点面再分辨。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ClipPayloadKind {
    PageRefs,
    Entries,
    Versions,
    Modules,
    Indexes,
    Presentations,
    LanShares,
    Cards(ClipCardDomain),
}

impl ClipPayload {
    pub(crate) fn kind(&self) -> ClipPayloadKind {
        match self {
            ClipPayload::PageRefs(_) => ClipPayloadKind::PageRefs,
            ClipPayload::Entries(_) => ClipPayloadKind::Entries,
            ClipPayload::Versions(_) => ClipPayloadKind::Versions,
            ClipPayload::Modules(_) => ClipPayloadKind::Modules,
            ClipPayload::Indexes(_) => ClipPayloadKind::Indexes,
            ClipPayload::Presentations(_) => ClipPayloadKind::Presentations,
            ClipPayload::LanShares(_) => ClipPayloadKind::LanShares,
            ClipPayload::Cards { domain, .. } => ClipPayloadKind::Cards(*domain),
        }
    }

    /// 载荷条目的身份 ID 集（选择顺序）：剪切的来源验证快照
    /// （§4.4/§6.2）统一从这里取，各类载荷不再各写一份。
    pub(crate) fn item_ids(&self) -> Vec<String> {
        match self {
            ClipPayload::PageRefs(items) => {
                items.iter().map(|i| i.reference_id.clone()).collect()
            }
            ClipPayload::Entries(entries) => {
                entries.iter().map(|e| e.entry_id.clone()).collect()
            }
            ClipPayload::Versions(versions) => {
                versions.iter().map(|v| v.version_id.clone()).collect()
            }
            ClipPayload::Modules(modules) => {
                modules.iter().map(|m| m.module_id.clone()).collect()
            }
            ClipPayload::Indexes(indexes) => {
                indexes.iter().map(|i| i.index_id.clone()).collect()
            }
            ClipPayload::Presentations(items) => {
                items.iter().map(|i| i.item_id.clone()).collect()
            }
            ClipPayload::LanShares(items) => {
                items.iter().map(|i| i.code.clone()).collect()
            }
            ClipPayload::Cards { items, .. } => {
                items.iter().map(|c| c.id.clone()).collect()
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.item_ids().is_empty()
    }
}

// ---------------------------------------------------------------------
// 粘贴分发表（线 S3）：载荷类 × 落点面，一张表
// ---------------------------------------------------------------------

/// 粘贴落点面：每个面只登记自己是哪一面，载荷兼容与否全在
/// `paste_route` 一张表里。已接线的最小面是 #30 / #31 / #20
/// （墙与条目墙两面）/ 演示「我的」/ 产品（墙与详情两面）；
/// 分区面（UnitPageGroup/UnitVersionZone/ShowroomFavorites）
/// 与缝的分区身份同粒度：菜单与缝段的粘贴可用性读分区面，
/// 整面只供弦路由。其余面以 `Registered` 点名登记（搜索、消息、最近、回收
/// 站、投稿、演示厅其余四区、媒体、设置……），表里一律不兼
/// 容——接线时给它一个变体并在表里加行，不在面内另判载荷。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum PasteFace {
    /// #30 模块墙（缝/卡目标的 list key＝文件夹，邻居＝模块）。
    ModuleWall,
    /// #31 模块详情整面（页墙＋版本区两落点，弦路由
    /// 按载荷再分；菜单/缝段的可用性读下面两个分区面，
    /// 不读整面——页卡菜单粘版本落版本区、版本卡菜单
    /// 粘页引用无落点，整面判定会把后者误亮）。
    UnitDetail,
    /// #31 页墙 / #105 右栏（页面组落点，只收页引用）。
    UnitPageGroup,
    /// #31 版本区（只收版本载荷）。
    UnitVersionZone,
    /// #20 索引墙（未打开索引时的卡墙）。
    IndexWall,
    /// #20.1.1 条目墙（已打开索引的条目列表）。
    IndexEntries,
    /// 演示厅「我的」区（本地演示分区落点）。
    ShowroomMine,
    /// 演示厅「我的」收藏分区（粘贴＝保存到我的库，
    /// 与本地分区的复制落地是两条路）。
    ShowroomFavorites,
    /// 演示厅其余区（全部/组织/分享/群组）：只登记，不接粘贴。
    ShowroomOther,
    /// 演示详情页墙（尾巴线 B 登记复制/剪切，旧尾 T1 接
    /// 粘贴）：详情是个人工作序，粘贴落工作序（与外部片
    /// 段粘贴同一落点、同一另存通道，原稿钉版不动）——
    /// 页引用逐页入序，版本/条目/模块按（模块，版本）
    /// 单位整段入序；剪切降级复制（引用型落点，§4.5 同
    /// 理：工作序未另存前不删来源、不消费剪切状态，可
    /// 重复粘）。
    ShowroomDetail,
    /// 搜索结果页（尾巴线 B）：命中复制/剪切登记对应载荷
    /// （模块/索引/页面引用），删除走统一解析器；搜索豁免
    /// 缝/拖且无粘贴落点，分发表一律不兼容。
    Search,
    /// #40 产品墙。
    ProductWall,
    /// 产品详情（材料墙）。
    ProductDetail,
    /// 已点名登记、尚未接线的面（名字即登记点）。
    Registered(&'static str),
}

/// 分发表的格：这次粘贴走哪条执行路，或不兼容（回退外部
/// 通道）。执行路的语义由用户 2026-12-15 裁定逐格定死，执行
/// 本体在各落点面（面只登记落点，不重判载荷）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PasteRoute {
    /// 页引用 → #31 页面组（§五原路）。
    PageGroup,
    /// 页引用 → #30：整组建一个新模块落缝。
    ModuleWallFromPageRefs,
    /// 版本 → #31 版本区：复制＝新草稿落入；剪切跨模块＝真
    /// 过户（正式脱号变草稿、原模块至少留一正式版守卫）。
    VersionZone,
    /// Cut module → #31 version list.
    ModuleIntoVersionZone,
    /// 版本 → #20.1.1：逐版本钉版条目（§4.5，剪切降级复制）。
    IndexEntriesFromVersions,
    /// 条目 → #20.1.1：复制铸新条目、剪切真移动（线 L4 原路）。
    IndexEntriesFromEntries,
    /// 模块 → #20.1.1：逐模块一条保持最新条目。
    IndexEntriesFromModules,
    /// 模块 → #30：复制＝整模块副本、剪切＝移籍改夹＋reseat。
    ModuleWallFromModules,
    /// 索引 → #20 墙：复制＝结构副本落缝、剪切＝改夹＋reseat。
    IndexWallFromIndexes,
    /// 演示 → 「我的」：复制为新演示；组织演示剪切降级复制。
    ShowroomMineFromPresentations,
    /// 演示 → 收藏分区：保存到我的库（收藏），不复制
    /// 本体；剪切降级（来源不删、不消费剪切状态）。
    ShowroomFavoritesFromPresentations,
    /// 局域网分享 → 「我的」（旧尾 T3）：落点与组织
    /// 分享行一致；执行走既有 LAN 保存闸（分享者
    /// 在线才取回入库），剪切降级为复制。
    ShowroomMineFromLanShares,
    /// 局域网分享 → 收藏分区：同上，保存到我的库；
    /// 剪切降级（来源不删、不消费剪切状态）。
    ShowroomFavoritesFromLanShares,
    /// 产品卡 → 产品墙：深复制（材料行复制、被引不复制）；
    /// 剪切＝改夹移动，身份存续。
    ProductWallFromCards,
    /// 材料卡 → 产品详情：材料行全字段复制；剪切＝过户移动。
    ProductDetailFromCards,
    /// 页引用/版本/条目/模块 → 演示详情个人工作序（旧尾
    /// T1）：落点读激活缝/卡、其次选中页后、末尾兜底
    /// （deck_paste_seat，外部片段粘贴同座）；单位载荷
    /// （版本/条目/模块）整段入序，版本已在工作序或载
    /// 荷内槽位重复时整单失败（deck_slot_collision）；
    /// 剪切降级复制、不消费剪切状态。
    DeckWorkingOrder,
    /// 不兼容：内部载荷不落此面，粘贴回退外部通道。
    Incompatible,
}

impl PasteRoute {
    pub(crate) fn is_compatible(self) -> bool {
        !matches!(self, PasteRoute::Incompatible)
    }
}

/// 粘贴分发表（线 S3）：载荷类 × 落点面 → 执行路。唯一判
/// 定处——面内不得再按载荷类别分支决定去留；表外组合一律
/// 不兼容，调用方回退外部通道（内部兼容载荷优先于外部通
/// 道，不兼容不报错吞粘贴）。
pub(crate) fn paste_route(kind: ClipPayloadKind, face: PasteFace) -> PasteRoute {
    use ClipCardDomain::{Material, Product};
    use ClipPayloadKind as K;
    use PasteFace as F;
    use PasteRoute as R;
    match (kind, face) {
        (K::PageRefs, F::UnitDetail) => R::PageGroup,
        (K::PageRefs, F::UnitPageGroup) => R::PageGroup,
        (K::PageRefs, F::ModuleWall) => R::ModuleWallFromPageRefs,
        (K::Versions, F::UnitDetail) => R::VersionZone,
        (K::Versions, F::UnitVersionZone) => R::VersionZone,
        (K::Modules, F::UnitDetail | F::UnitVersionZone) => R::ModuleIntoVersionZone,
        (K::Versions, F::IndexEntries) => R::IndexEntriesFromVersions,
        (K::Entries, F::IndexEntries) => R::IndexEntriesFromEntries,
        (K::Modules, F::IndexEntries) => R::IndexEntriesFromModules,
        (K::Modules, F::ModuleWall) => R::ModuleWallFromModules,
        (K::Indexes, F::IndexWall) => R::IndexWallFromIndexes,
        (K::Presentations, F::ShowroomMine) => R::ShowroomMineFromPresentations,
        (K::Presentations, F::ShowroomFavorites) => {
            R::ShowroomFavoritesFromPresentations
        }
        (K::LanShares, F::ShowroomMine) => R::ShowroomMineFromLanShares,
        (K::LanShares, F::ShowroomFavorites) => {
            R::ShowroomFavoritesFromLanShares
        }
        (K::Cards(Product), F::ProductWall) => R::ProductWallFromCards,
        (K::Cards(Material), F::ProductDetail) => R::ProductDetailFromCards,
        (K::PageRefs, F::ShowroomDetail) => R::DeckWorkingOrder,
        (K::Versions, F::ShowroomDetail) => R::DeckWorkingOrder,
        (K::Entries, F::ShowroomDetail) => R::DeckWorkingOrder,
        (K::Modules, F::ShowroomDetail) => R::DeckWorkingOrder,
        _ => R::Incompatible,
    }
}

/// 演示详情粘贴落点（旧尾 T1，内部载荷与外部片段共用
/// 一座）：激活缝在本 deck 页墙上时落缝位（缝线亮着的
/// 位置就是落点，指示与执行一致；按复制口径解析，单
/// 侧邻居消失降级、双侧消失才放弃缝）；其次激活卡落
/// 卡后一位；再其次选中页后一位；都没有落末尾（外部
/// 片段粘贴的既有口径：选中页后/末尾，paste phase 2）。
/// 空 deck 恒落 0（空墙缝 0）。`ids` 是工作序的页身份
/// 序（version:slot，与缝座位登记同形）；下标只活在解
/// 析瞬间，不是缝的身份（§3.3）。
pub(crate) fn deck_paste_seat(
    ids: &[String],
    target: &ActivationTarget,
    deck_list: &ListId,
    selected: Option<usize>,
) -> usize {
    match target {
        ActivationTarget::Seam(anchor) if anchor.list == *deck_list => {
            match anchor.resolve_for_copy(ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => {
                    return at.min(ids.len());
                }
                AnchorResolution::Invalid => {}
            }
        }
        ActivationTarget::Card(card) if card.list == *deck_list => {
            if let Some(at) = ids.iter().position(|id| *id == card.reference_id) {
                return at + 1;
            }
        }
        _ => {}
    }
    selected
        .map(|sel| (sel + 1).min(ids.len()))
        .unwrap_or(ids.len())
}

/// 演示详情单位载荷的撞槽判定（旧尾 T1）：候选是
/// （模块，槽，解析版本）——版本载荷槽=fixed:{version}、
/// 条目按其 policy（latest/fixed:{version}）、模块槽=
/// latest，与 #20.1.1 同一槽空间。工作序是页序、不存
/// 条目槽，latest/fixed 之别在工作序与另存副本里都不
/// 存续（另存按页序组成固定段），故候选的解析版本已
/// 在工作序中即视为该槽已占；候选彼此同槽（同一模块
/// 两条 latest、同一版本两条 fixed）同样撞。命中返回
/// 首个撞槽候选下标，调用方整单失败、不静默覆盖/重
/// 复插入（§7.2 同理）。页引用载荷是页级重复、合法，
/// 不走此判定。
pub(crate) fn deck_slot_collision(
    present_version_ids: &[String],
    candidates: &[(String, String, String)],
) -> Option<usize> {
    let mut seen_slots: Vec<(&str, &str)> = Vec::new();
    let mut seen_versions: Vec<&str> = Vec::new();
    for (at, (module_id, slot, version_id)) in candidates.iter().enumerate() {
        // Same resolved version twice also collides even
        // across slots (latest resolving to the fixed
        // version beside it): the working order keeps no
        // slot distinction, so the segment would land
        // twice (T-group audit fix-forward).
        if present_version_ids.iter().any(|v| v == version_id)
            || seen_slots.contains(&(module_id.as_str(), slot.as_str()))
            || seen_versions.contains(&version_id.as_str())
        {
            return Some(at);
        }
        seen_slots.push((module_id.as_str(), slot.as_str()));
        seen_versions.push(version_id.as_str());
    }
    None
}

/// 应用级单份剪贴板内容（§4.1）。始终至多一份：新复制/新剪切
/// 整体替换旧内容（§4.2），不维护多个队列。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ClipboardState {
    pub op: ClipOp,
    /// 载荷，按用户选择顺序（§7.1）。
    pub payload: ClipPayload,
    /// 来源列表及工作区身份（§4.1）：跨工作区粘贴时来源由此
    /// 定位，不依赖任何数组下标（§6.2）。
    pub source: ListId,
    /// 剪切来源验证快照（§4.4/§6.2）：被剪引用的 ID 集（保持
    /// 选择顺序存储，验证时按集合用）。粘贴前由操作服务逐个
    /// 核对仍在来源列表中——无关页面重排不影响，无关引用 ID
    /// 不在快照内、永不误删。Copy 时为空（复制不验证来源）。
    pub verify_refs: Vec<String>,
}

/// Clipboard Manager：应用级剪贴板状态（§11.2）。
/// 范围＝整个应用，切换工作区时保留（§6.1）。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct ClipboardManager {
    state: Option<ClipboardState>,
    /// 剪切态视觉的查询集（用户裁定 2026-12-21 11:33：
    /// 被剪的卡片/行要有样式改变，代表它被剪切了）：当前
    /// 载荷为 Cut 时的条目身份 ID 集（与 verify_refs 同
    /// 源，`ClipPayload::item_ids` 的口径），Copy 或空剪
    /// 贴板时恒空。各面渲染时经 `is_cut` 查这一份唯一真
    /// 相，不各自存状态；集合在登记时一次建好，每帧每卡
    /// 只做一次哈希查，不遍历载荷 Vec。生命周期与 state
    /// 严格同进退：整体替换（改剪/改复制）、Esc、程序性
    /// 清空、真移动粘贴消费都经下面四个入口同步重建/清
    /// 空——降级粘贴不消费，剪切态随之保留（与消费口径
    /// 一致：来源还在、还能再粘，样式就不该消失）。
    cut_ids: std::collections::HashSet<String>,
}

impl ClipboardManager {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn current(&self) -> Option<&ClipboardState> {
        self.state.as_ref()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.state.is_none()
    }

    /// 剪切态统一查询（用户裁定 2026-12-21）：身份为
    /// `id`、类别为 `kind` 的对象是否正躺在剪切载荷里。
    /// Copy 永不命中（登记复制时查询集即清空）；类别不
    /// 符不命中（同 ID 的另一类对象不跟着变淡——产品卡
    /// 与材料卡靠域区分，演示分享卡的索引/产品形态走
    /// `is_cut_any` 点名多类）；空 ID 永不命中（无身份的
    /// 卡不许整墙误淡）。O(1)：查登记时建好的集合。
    pub(crate) fn is_cut(&self, kind: ClipPayloadKind, id: &str) -> bool {
        !id.is_empty()
            && matches!(&self.state, Some(s) if s.op == ClipOp::Cut && s.payload.kind() == kind)
            && self.cut_ids.contains(id)
    }

    /// `is_cut` 的多类形：一张卡的身份可能以数种类别进
    /// 载荷的面用（演示墙分享卡：演示/索引/产品三形态同
    /// 一 item_id，组装时按种类分流——见
    /// clipboard_dispatch 的 clip_showroom_selection）。
    pub(crate) fn is_cut_any(&self, kinds: &[ClipPayloadKind], id: &str) -> bool {
        kinds.iter().any(|kind| self.is_cut(*kind, id))
    }

    /// 当前剪切载荷的类别（Copy/空时 None）：面渲染入口
    /// 先问一次、整墙无剪切态时整段跳过查询用。
    pub(crate) fn cut_kind(&self) -> Option<ClipPayloadKind> {
        match &self.state {
            Some(s) if s.op == ClipOp::Cut => Some(s.payload.kind()),
            _ => None,
        }
    }

    /// 整体替换的唯一入口（§4.2）：任何新复制/新剪切——不论
    /// 载荷类别——都经这里成为唯一一份剪贴板。剪切态查
    /// 询集随之整体重建：改剪别的对象、改复制，旧剪切
    /// 态同帧消失，不留残影。
    fn set(&mut self, op: ClipOp, payload: ClipPayload, source: ListId, verify_refs: Vec<String>) {
        self.cut_ids = if op == ClipOp::Cut {
            verify_refs.iter().cloned().collect()
        } else {
            std::collections::HashSet::new()
        };
        self.state = Some(ClipboardState {
            op,
            payload,
            source,
            verify_refs,
        });
    }

    /// 状态与剪切态查询集同进退的唯一清空入口。
    fn drop_state(&mut self) {
        self.state = None;
        self.cut_ids.clear();
    }

    /// 新复制：整体替换旧复制或旧剪切（§4.2）。
    pub(crate) fn set_copy(&mut self, items: Vec<ClipItem>, source: ListId) {
        self.set(ClipOp::Copy, ClipPayload::PageRefs(items), source, Vec::new());
    }

    /// 新剪切：整体替换旧复制或旧剪切（§4.2），并登记来源验证
    /// 快照（§4.4）。注意这只是「登记」剪切：来源引用此刻不删，
    /// 真正移动在粘贴提交成功后才发生（§4.4/§7.3）。
    pub(crate) fn set_cut(&mut self, items: Vec<ClipItem>, source: ListId) {
        let verify_refs = items.iter().map(|i| i.reference_id.clone()).collect();
        self.set(ClipOp::Cut, ClipPayload::PageRefs(items), source, verify_refs);
    }

    /// 条目复制（线 L4）：整体替换，载荷是存储条目的提交行。
    pub(crate) fn set_copy_entries(&mut self, entries: Vec<ClipEntry>, source: ListId) {
        self.set(ClipOp::Copy, ClipPayload::Entries(entries), source, Vec::new());
    }

    /// 条目剪切（线 L4）：整体替换，来源验证快照＝被剪条目的
    /// entry_id 集（§6.2：粘贴前按 ID 核对仍在来源索引头部）。
    pub(crate) fn set_cut_entries(&mut self, entries: Vec<ClipEntry>, source: ListId) {
        let verify_refs = entries.iter().map(|e| e.entry_id.clone()).collect();
        self.set(ClipOp::Cut, ClipPayload::Entries(entries), source, verify_refs);
    }

    /// 版本复制（线 L4）：整体替换，载荷是（模块，版本）列表。
    pub(crate) fn set_copy_versions(&mut self, versions: Vec<ClipVersion>, source: ListId) {
        self.set(ClipOp::Copy, ClipPayload::Versions(versions), source, Vec::new());
    }

    /// 版本剪切（线 L4）：整体替换，来源验证快照＝被剪版本 ID
    /// 集。登记语义同 §4.4：版本此刻不删、不离开模块；粘到
    /// #20 时按 §4.5 降级为复制（见 `PasteOutcome` 的消费表）；
    /// 粘到 #31 版本区（线 S3）才真过户，登记时同样不动来源。
    pub(crate) fn set_cut_versions(&mut self, versions: Vec<ClipVersion>, source: ListId) {
        let verify_refs = versions.iter().map(|v| v.version_id.clone()).collect();
        self.set(ClipOp::Cut, ClipPayload::Versions(versions), source, verify_refs);
    }

    /// 通用登记（线 S3）：任意载荷类经同一入口整体替换，剪切
    /// 的来源验证快照统一取载荷条目 ID 集（§4.4/§6.2）。新载
    /// 荷类的复制/剪切座位只组装载荷，不再各写 setter。
    pub(crate) fn set_payload(&mut self, op: ClipOp, payload: ClipPayload, source: ListId) {
        let verify_refs = if op == ClipOp::Cut {
            payload.item_ids()
        } else {
            Vec::new()
        };
        self.set(op, payload, source, verify_refs);
    }

    /// Esc：清除当前待处理剪贴板（§4.2/§4.5——降级到 #20 的待
    /// 剪切状态也只由 Esc 取消）。只动剪贴板，不动激活目标。
    pub(crate) fn escape(&mut self) {
        self.drop_state();
    }

    /// 清除剪贴板（与 `escape` 同效，语义入口分开：程序性清空
    /// 用此，用户的 Esc 手势用 `escape`）。
    pub(crate) fn clear(&mut self) {
        self.drop_state();
    }

    /// 粘贴结果对剪贴板的消费（§4.2/§5.2）：只有真正移动成功
    /// 才消费剪切内容；复制成功保留（可重复粘贴，§4.3）；剪切
    /// 降级到 #20 成功不消费（§4.5）；失败一律保留（§7.3）。
    pub(crate) fn on_paste_outcome(&mut self, outcome: PasteOutcome) {
        if matches!(outcome, PasteOutcome::CutMoveSucceeded) {
            self.drop_state();
        }
    }
}

// ---------------------------------------------------------------------
// 粘贴目标解析（§五）——纯函数，不执行数据变更
// ---------------------------------------------------------------------

/// 粘贴计划的目标描述：操作服务据此执行，UI 据此提示。
/// `downgrade` 标记目标工作区为 #20（§4.5）：剪贴板为 Cut 时
/// 本次粘贴必须按复制执行（不删来源、不消费剪切状态）；为
/// Copy 时该标记无额外效果。是否降级最终由操作服务结合剪贴
/// 板 op 判定，本层只负责标出目标侧条件。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum PasteTargetPlan {
    /// 插入缝指定位置（§五首行）。
    AtSeam { anchor: SeamAnchor, downgrade: bool },
    /// 激活卡片之后（§五次行）。
    AfterCard { card: CardTarget, downgrade: bool },
    /// 没有任何激活目标：粘贴失败（§五末行）。禁止默认追加到
    /// 列表末尾——本变体就是那条禁令的类型级表达。
    NoTarget,
}

/// 给定当前激活目标与目标工作区类别，产出粘贴计划（§五）。
/// 目标优先级由互斥枚举的结构保证，不靠运行时判断两个状态。
pub(crate) fn resolve_paste_target(target: &ActivationTarget, dest: WorkspaceKind) -> PasteTargetPlan {
    let downgrade = dest == WorkspaceKind::Index;
    match target {
        ActivationTarget::None => PasteTargetPlan::NoTarget,
        ActivationTarget::Seam(anchor) => PasteTargetPlan::AtSeam {
            anchor: anchor.clone(),
            downgrade,
        },
        ActivationTarget::Card(card) => PasteTargetPlan::AfterCard {
            card: card.clone(),
            downgrade,
        },
    }
}

// ---------------------------------------------------------------------
// 聚合状态：两个独立状态的持有者（§十一）
// ---------------------------------------------------------------------

/// 页面引用操作状态的聚合持有者。`target` 与 `clipboard` 是
/// 两个独立状态（§十一）：本结构只提供必须成对发生的联动
/// （粘贴消费、工作区切换），不提供任何「顺带清对方」的捷径。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct PageRefState {
    pub target: TargetManager,
    pub clipboard: ClipboardManager,
}

impl PageRefState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 切换工作区（§6.1）：清除激活目标，保留应用级剪贴板与
    /// 其来源状态。操作历史同理保留，但历史不在本模块范围内。
    pub(crate) fn on_workspace_switch(&mut self) {
        self.target.leave_workspace();
    }

    /// 以当前激活目标为目标工作区 `dest` 产出粘贴计划（§五）。
    pub(crate) fn paste_plan(&self, dest: WorkspaceKind) -> PasteTargetPlan {
        resolve_paste_target(self.target.current(), dest)
    }

    /// 一次粘贴落定后，把结果同时交给两个状态各自消费
    /// （§5.2）：目标按成功清、失败留；剪贴板只在真正移动
    /// 成功时被消费。两侧规则不同、互不代行。
    pub(crate) fn on_paste_outcome(&mut self, outcome: PasteOutcome) {
        self.target.on_paste_outcome(outcome);
        self.clipboard.on_paste_outcome(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(kind: WorkspaceKind, key: &str) -> ListId {
        ListId::new(kind, key)
    }

    fn seam(before: Option<&str>, after: Option<&str>) -> SeamAnchor {
        SeamAnchor {
            list: list(WorkspaceKind::Index, "idx:1"),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        }
    }

    fn items(ids: &[&str]) -> Vec<ClipItem> {
        ids.iter()
            .map(|id| ClipItem {
                reference_id: (*id).to_string(),
                page_id: format!("page-of-{id}"),
            })
            .collect()
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    // ---- §十四 A：插入目标 ----

    #[test]
    fn seam_activation_and_replacement() {
        let mut t = TargetManager::new();
        t.activate_seam(seam(None, Some("r1")));
        assert!(matches!(t.current(), ActivationTarget::Seam(_)));
        // 点击另一条插入缝替换原位置。
        t.activate_seam(seam(Some("r1"), Some("r2")));
        match t.current() {
            ActivationTarget::Seam(a) => {
                assert_eq!(a.before.as_deref(), Some("r1"));
                assert_eq!(a.after.as_deref(), Some("r2"));
            }
            other => panic!("expected seam, got {other:?}"),
        }
    }

    #[test]
    fn card_and_seam_are_mutually_exclusive() {
        let mut t = TargetManager::new();
        t.activate_seam(seam(None, Some("r1")));
        // 点击卡片后，原插入缝状态被替换——枚举结构保证不同时存在。
        t.activate_card(list(WorkspaceKind::Index, "idx:1"), "r9");
        match t.current() {
            ActivationTarget::Card(c) => assert_eq!(c.reference_id, "r9"),
            other => panic!("expected card, got {other:?}"),
        }
        // 反之亦然。
        t.activate_seam(seam(Some("r2"), None));
        assert!(matches!(t.current(), ActivationTarget::Seam(_)));
    }

    #[test]
    fn picker_roundtrip_keeps_target() {
        let mut t = TargetManager::new();
        t.activate_seam(seam(Some("r1"), Some("r2")));
        let before = t.current().clone();
        t.picker_opened(); // 进入 #30 选页不清除激活位置
        assert_eq!(t.current(), &before);
        t.picker_cancelled(); // 取消选页后返回，激活位置仍然存在
        assert_eq!(t.current(), &before);
    }

    #[test]
    fn insert_success_clears_and_failure_keeps_target() {
        let mut t = TargetManager::new();
        t.activate_seam(seam(None, Some("r1")));
        t.on_paste_outcome(PasteOutcome::Failed); // 粘贴失败保留激活目标
        assert!(matches!(t.current(), ActivationTarget::Seam(_)));
        t.on_paste_outcome(PasteOutcome::CopySucceeded); // 粘贴成功消费激活目标
        assert_eq!(t.current(), &ActivationTarget::None);
        t.activate_card(list(WorkspaceKind::UnitDetail, "unit:1"), "r3");
        t.insert_succeeded(); // 选页确认并成功插入同样清除
        assert_eq!(t.current(), &ActivationTarget::None);
    }

    #[test]
    fn leaving_workspace_clears_target_but_not_clipboard() {
        let mut s = PageRefState::new();
        s.target.activate_seam(seam(None, Some("r1")));
        s.clipboard
            .set_cut(items(&["r1"]), list(WorkspaceKind::UnitDetail, "unit:1"));
        s.on_workspace_switch(); // §6.1：清目标、留剪贴板
        assert_eq!(s.target.current(), &ActivationTarget::None);
        assert!(s.clipboard.current().is_some());
    }

    #[test]
    fn deleting_the_active_card_clears_target() {
        let mut t = TargetManager::new();
        let l = list(WorkspaceKind::Index, "idx:1");
        t.activate_card(l.clone(), "r5");
        t.reference_deleted(&l, "r6"); // 删的是别的引用：不动
        assert!(matches!(t.current(), ActivationTarget::Card(_)));
        t.reference_deleted(&l, "r5"); // 删的正是激活目标对应的引用：清除
        assert_eq!(t.current(), &ActivationTarget::None);
    }

    #[test]
    fn deleting_a_seam_neighbour_keeps_the_anchor() {
        // §3.4 的降级规则以「锚点邻居可能消失而缝仍在」为前提：
        // 邻居被删不清除缝，失效判定留给粘贴时的解析。
        let mut t = TargetManager::new();
        let l = list(WorkspaceKind::Index, "idx:1");
        t.activate_seam(seam(Some("r1"), Some("r2")));
        t.reference_deleted(&l, "r1");
        assert!(matches!(t.current(), ActivationTarget::Seam(_)));
    }

    // ---- §十四 B：粘贴目标 ----

    #[test]
    fn paste_plan_follows_the_single_active_target() {
        let mut s = PageRefState::new();
        // 没有任何目标时粘贴失败——计划层就只有 NoTarget，无末尾追加。
        assert_eq!(s.paste_plan(WorkspaceKind::UnitDetail), PasteTargetPlan::NoTarget);
        s.target.activate_seam(seam(Some("r1"), Some("r2")));
        match s.paste_plan(WorkspaceKind::UnitDetail) {
            PasteTargetPlan::AtSeam { anchor, downgrade } => {
                assert_eq!(anchor.after.as_deref(), Some("r2"));
                assert!(!downgrade);
            }
            other => panic!("expected AtSeam, got {other:?}"),
        }
        s.target.activate_card(list(WorkspaceKind::UnitDetail, "unit:1"), "r7");
        match s.paste_plan(WorkspaceKind::UnitDetail) {
            PasteTargetPlan::AfterCard { card, .. } => assert_eq!(card.reference_id, "r7"),
            other => panic!("expected AfterCard, got {other:?}"),
        }
    }

    #[test]
    fn clipboard_keeps_user_selection_order_verbatim() {
        // §7.1：来源列表顺序是 C、A、B，用户选择顺序 A、B、C 时
        // 剪贴板必须原样保存 A、B、C，不许按来源顺序重排。
        let mut c = ClipboardManager::new();
        c.set_copy(items(&["a", "b", "c"]), list(WorkspaceKind::ContentWall, "wall:30"));
        let st = c.current().expect("clipboard set");
        let order: Vec<&str> = st.page_items().iter().map(|i| i.reference_id.as_str()).collect();
        assert_eq!(order, ["a", "b", "c"]);
        // 实体 ID 与引用 ID 成对保存（粘贴指向原实体，不复制实体）。
        assert_eq!(st.page_items()[0].page_id, "page-of-a");
    }

    // ---- §十四 E：跨到 #20 ----

    #[test]
    fn cut_to_index_marks_downgrade_and_never_consumes_the_cut() {
        let mut s = PageRefState::new();
        s.clipboard
            .set_cut(items(&["r1", "r2"]), list(WorkspaceKind::ContentWall, "wall:30"));
        s.target.activate_seam(seam(None, Some("x1")));
        // #30 剪切、目标是 #20：计划必须带降级标记。
        match s.paste_plan(WorkspaceKind::Index) {
            PasteTargetPlan::AtSeam { downgrade, .. } => assert!(downgrade),
            other => panic!("expected AtSeam, got {other:?}"),
        }
        // 降级粘贴成功：激活目标清除（§5.2），待剪切状态保留（§4.5）。
        s.on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
        assert_eq!(s.target.current(), &ActivationTarget::None);
        let st = s.clipboard.current().expect("cut must survive downgrade paste");
        assert_eq!(st.op, ClipOp::Cut);
        // 可以重复粘贴：再次激活目标，计划仍然成立。
        s.target.activate_card(list(WorkspaceKind::Index, "idx:1"), "x9");
        assert!(matches!(
            s.paste_plan(WorkspaceKind::Index),
            PasteTargetPlan::AfterCard { downgrade: true, .. }
        ));
        // 按 Esc 才取消待剪切状态。
        s.clipboard.escape();
        assert!(s.clipboard.is_empty());
    }

    #[test]
    fn consumption_rules_match_the_spec_table() {
        let src = list(WorkspaceKind::UnitDetail, "unit:1");
        // 复制粘贴成功：保留复制内容。
        let mut c = ClipboardManager::new();
        c.set_copy(items(&["r1"]), src.clone());
        c.on_paste_outcome(PasteOutcome::CopySucceeded);
        assert!(c.current().is_some());
        // 真正移动成功：消费剪切内容。
        let mut c = ClipboardManager::new();
        c.set_cut(items(&["r1"]), src.clone());
        c.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
        assert!(c.current().is_none());
        // 失败：剪贴板不变（§7.3）。
        let mut c = ClipboardManager::new();
        c.set_cut(items(&["r1"]), src.clone());
        c.on_paste_outcome(PasteOutcome::Failed);
        assert!(c.current().is_some());
        // 新操作整体替换旧操作（§4.2），不维护多个队列。
        c.set_copy(items(&["r8"]), src.clone());
        let st = c.current().expect("replaced");
        assert_eq!(st.op, ClipOp::Copy);
        assert_eq!(st.page_items().len(), 1);
        assert_eq!(st.page_items()[0].reference_id, "r8");
        assert!(st.verify_refs.is_empty(), "copy carries no source verification");
        // 剪切登记时快照＝被剪引用 ID 集（§6.2 按 ID 验证）。
        let mut c = ClipboardManager::new();
        c.set_cut(items(&["r3", "r1"]), src);
        let st = c.current().expect("cut set");
        assert_eq!(st.verify_refs, ids(&["r3", "r1"]));
    }

    // ---- §十四 F：锚点解析（纯函数部分） ----

    #[test]
    fn anchor_resolution_copy_degrades_cut_is_strict() {
        let cur = ids(&["r1", "r2", "r3"]);
        // 前后锚点正常：精确插入。
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_copy(&cur), AnchorResolution::Exact(1));
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_cut(&cur), AnchorResolution::Exact(1));
        // 前置消失：复制降级到后置之前；剪切失效。
        let cur2 = ids(&["r2", "r3"]);
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_copy(&cur2), AnchorResolution::Degraded(0));
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_cut(&cur2), AnchorResolution::Invalid);
        // 后置消失：复制降级到前置之后；剪切失效。
        let cur3 = ids(&["r1", "r3"]);
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_copy(&cur3), AnchorResolution::Degraded(1));
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_cut(&cur3), AnchorResolution::Invalid);
        // 两侧都消失：复制也失败，要求重新选择位置。
        let cur4 = ids(&["r3"]);
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_copy(&cur4), AnchorResolution::Invalid);
        // 无关页面重排不影响剪切锚点（§6.2 的同理）：邻居仍相邻即有效。
        let cur5 = ids(&["r3", "r1", "r2"]);
        assert_eq!(seam(Some("r1"), Some("r2")).resolve_for_cut(&cur5), AnchorResolution::Exact(2));
        // 表头/表尾边界缝。
        assert_eq!(seam(None, Some("r1")).resolve_for_cut(&cur), AnchorResolution::Exact(0));
        assert_eq!(seam(Some("r3"), None).resolve_for_cut(&cur), AnchorResolution::Exact(3));
    }

    // ---- 线 L4：条目/版本载荷（§4.5 裁定口径） ----

    fn clip_entries(ids: &[&str]) -> Vec<ClipEntry> {
        ids.iter()
            .map(|id| ClipEntry {
                entry_id: (*id).to_string(),
                module_id: format!("module-of-{id}"),
                version_id: format!("version-of-{id}"),
                language: "zh".to_string(),
                policy_json: "{\"mode\":\"locked\"}".to_string(),
                entry_json: format!("{{\"entry_id\":\"{id}\"}}"),
            })
            .collect()
    }

    fn clip_versions(module: &str, ids: &[&str]) -> Vec<ClipVersion> {
        ids.iter()
            .map(|id| ClipVersion {
                module_id: module.to_string(),
                version_id: (*id).to_string(),
            })
            .collect()
    }

    #[test]
    fn version_payload_keeps_selection_order_source_and_verify_snapshot() {
        // §7.1 + §4.4：版本载荷按选择顺序原样保存（不按版本墙
        // 顺序重排），来源面与验证快照一并登记。
        let mut c = ClipboardManager::new();
        let src = list(WorkspaceKind::UnitDetail, "module:m1");
        c.set_cut_versions(clip_versions("m1", &["v3", "v1"]), src.clone());
        let st = c.current().expect("clipboard set");
        assert_eq!(st.op, ClipOp::Cut);
        assert_eq!(st.source, src);
        let got: Vec<(&str, &str)> = st
            .versions()
            .iter()
            .map(|v| (v.module_id.as_str(), v.version_id.as_str()))
            .collect();
        assert_eq!(got, [("m1", "v3"), ("m1", "v1")]);
        assert_eq!(st.verify_refs, ids(&["v3", "v1"]));
        assert!(st.page_items().is_empty(), "one clipboard, one payload kind");
        assert!(st.entries().is_empty());
    }

    #[test]
    fn version_cut_pasted_to_index_is_not_consumed_and_only_escape_cancels() {
        // §4.5 全行（状态侧）：降级粘贴成功不消费剪切状态、可
        // 重复粘贴、只有 Esc 取消待剪切状态。
        let mut s = PageRefState::new();
        s.clipboard.set_cut_versions(
            clip_versions("m1", &["v2"]),
            list(WorkspaceKind::UnitDetail, "module:m1"),
        );
        s.target.activate_seam(seam(None, Some("x1")));
        match s.paste_plan(WorkspaceKind::Index) {
            PasteTargetPlan::AtSeam { downgrade, .. } => assert!(downgrade),
            other => panic!("expected AtSeam, got {other:?}"),
        }
        s.on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
        // 目标被消费（§5.2），剪切状态保留——同一载荷可再粘。
        assert_eq!(s.target.current(), &ActivationTarget::None);
        let st = s.clipboard.current().expect("downgraded cut survives");
        assert_eq!(st.op, ClipOp::Cut);
        assert_eq!(st.versions().len(), 1);
        s.target.activate_card(list(WorkspaceKind::Index, "idx:1"), "x7");
        s.on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
        assert!(s.clipboard.current().is_some(), "repeat paste stays possible");
        s.clipboard.escape();
        assert!(s.clipboard.is_empty(), "Esc is the only cancel");
    }

    #[test]
    fn entry_payload_consumption_follows_the_same_table() {
        // 条目载荷与页面引用载荷共用消费表（§5.2）：复制成功
        // 保留、真正移动成功消费、失败保留。
        let src = list(WorkspaceKind::Index, "idx:1#main");
        let mut c = ClipboardManager::new();
        c.set_copy_entries(clip_entries(&["e1"]), src.clone());
        c.on_paste_outcome(PasteOutcome::CopySucceeded);
        assert!(c.current().is_some());
        let mut c = ClipboardManager::new();
        c.set_cut_entries(clip_entries(&["e1", "e2"]), src.clone());
        let st = c.current().expect("cut set");
        assert_eq!(st.verify_refs, ids(&["e1", "e2"]), "cut verifies by entry_id");
        c.on_paste_outcome(PasteOutcome::Failed);
        assert!(c.current().is_some());
        c.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
        assert!(c.current().is_none(), "a true entry move consumes the cut");
    }

    #[test]
    fn a_new_operation_replaces_the_payload_kind_too() {
        // §4.2：始终只有一份剪贴板——新操作连载荷类别一起替换，
        // 不留上一类的残骸。
        let mut c = ClipboardManager::new();
        c.set_copy(items(&["r1"]), list(WorkspaceKind::ContentWall, "wall:30"));
        c.set_cut_versions(
            clip_versions("m9", &["v1"]),
            list(WorkspaceKind::UnitDetail, "module:m9"),
        );
        let st = c.current().expect("replaced");
        assert_eq!(st.op, ClipOp::Cut);
        assert!(st.page_items().is_empty());
        assert_eq!(st.versions().len(), 1);
        assert_eq!(st.versions()[0].module_id, "m9");
    }

    // ---- §十一：状态隔离 ----

    #[test]
    fn target_and_clipboard_are_independent_states() {
        let mut s = PageRefState::new();
        s.clipboard
            .set_copy(items(&["r1"]), list(WorkspaceKind::ContentWall, "wall:30"));
        // 剪贴板操作不产生激活目标。
        assert_eq!(s.target.current(), &ActivationTarget::None);
        s.target.activate_card(list(WorkspaceKind::Index, "idx:1"), "r1");
        // Esc 只清剪贴板，不顺带清激活目标。
        s.clipboard.escape();
        assert!(s.clipboard.is_empty());
        assert!(matches!(s.target.current(), ActivationTarget::Card(_)));
    }

    // ---- 交叉点：语言偏好重建（L3）× 激活目标 / 剪贴板 ----

    #[test]
    fn language_rebuild_clears_the_target_and_keeps_the_clipboard() {
        // 语言规范 §五（线 L3 落地）：偏好变更＝展示上下文全量
        // 重建——App 的 rebuild 对本状态只做一个动作
        // `page_ref.target.clear()`（缝与卡片目标全清），而剪贴板
        // 是应用级操作上下文、不属于展示上下文，必须原样保留
        // （L3 口径：清缝不清剪贴板）。
        let mut s = PageRefState::new();
        s.clipboard
            .set_cut(items(&["r1", "r2"]), list(WorkspaceKind::UnitDetail, "unit:1"));
        s.target.activate_seam(seam(Some("r0"), Some("r3")));
        s.target.clear();
        assert_eq!(s.target.current(), &ActivationTarget::None);
        // 缝清掉后粘贴无目标必失败——不回落成末尾追加（§五）。
        assert_eq!(s.paste_plan(WorkspaceKind::UnitDetail), PasteTargetPlan::NoTarget);
        // 待剪切状态逐字保留：仍是剪切、选择序不变、来源验证
        // 快照不变，重建后仍可继续粘贴/移动。
        let st = s.clipboard.current().expect("clipboard survives a language rebuild");
        assert_eq!(st.op, ClipOp::Cut);
        assert_eq!(st.page_items().len(), 2);
        assert_eq!(st.page_items()[0].reference_id, "r1");
        assert_eq!(st.page_items()[1].reference_id, "r2");
        assert_eq!(st.verify_refs, ids(&["r1", "r2"]));
    }

    // ---- 线 S3：扩载荷类与粘贴分发表 ----

    #[test]
    fn paste_route_table_is_the_single_compatibility_judge() {
        use ClipCardDomain::{Material, Product};
        use ClipPayloadKind as K;
        use PasteFace as F;
        use PasteRoute as R;
        // 已接线最小面的每一格（用户 2026-12-15 裁定逐格）。
        assert_eq!(paste_route(K::PageRefs, F::UnitDetail), R::PageGroup);
        assert_eq!(paste_route(K::PageRefs, F::ModuleWall), R::ModuleWallFromPageRefs);
        assert_eq!(paste_route(K::Versions, F::UnitDetail), R::VersionZone);
        // 分区面粒度（第二批线 A）：页组只收页引用、版本
        // 区只收版本、收藏只收演示——菜单/缝段可用性读
        // 分区面，整面 UnitDetail 只供弦路由。
        assert_eq!(paste_route(K::PageRefs, F::UnitPageGroup), R::PageGroup);
        assert_eq!(paste_route(K::Versions, F::UnitVersionZone), R::VersionZone);
        assert_eq!(paste_route(K::Modules, F::UnitDetail), R::ModuleIntoVersionZone);
        assert_eq!(paste_route(K::Modules, F::UnitVersionZone), R::ModuleIntoVersionZone);
        assert_eq!(
            paste_route(K::Presentations, F::ShowroomFavorites),
            R::ShowroomFavoritesFromPresentations
        );
        assert_eq!(paste_route(K::Versions, F::IndexEntries), R::IndexEntriesFromVersions);
        assert_eq!(paste_route(K::Entries, F::IndexEntries), R::IndexEntriesFromEntries);
        assert_eq!(paste_route(K::Modules, F::IndexEntries), R::IndexEntriesFromModules);
        assert_eq!(paste_route(K::Modules, F::ModuleWall), R::ModuleWallFromModules);
        assert_eq!(paste_route(K::Indexes, F::IndexWall), R::IndexWallFromIndexes);
        assert_eq!(
            paste_route(K::Presentations, F::ShowroomMine),
            R::ShowroomMineFromPresentations
        );
        // 局域网分享（旧尾 T3）：落点与组织分享行一致
        // （「我的」/收藏），其余面不兼容——含分享区
        // 本身（ShowroomOther，行上粘贴置灰同分享卡）。
        assert_eq!(
            paste_route(K::LanShares, F::ShowroomMine),
            R::ShowroomMineFromLanShares
        );
        assert_eq!(
            paste_route(K::LanShares, F::ShowroomFavorites),
            R::ShowroomFavoritesFromLanShares
        );
        assert_eq!(paste_route(K::Cards(Product), F::ProductWall), R::ProductWallFromCards);
        assert_eq!(
            paste_route(K::Cards(Material), F::ProductDetail),
            R::ProductDetailFromCards
        );
        // 演示详情工作序（旧尾 T1）：页引用/版本/条目/模
        // 块四类落工作序；索引/演示/卡片载荷无落点。
        for kind in [K::PageRefs, K::Versions, K::Entries, K::Modules] {
            assert_eq!(paste_route(kind, F::ShowroomDetail), R::DeckWorkingOrder);
        }
        // 表外一律不兼容（回退外部通道，不报错）：含卡片域错位、
        // 演示粘其余区、已登记未接线面。
        for (kind, face) in [
            (K::Versions, F::ModuleWall),
            (K::Versions, F::UnitPageGroup),
            (K::PageRefs, F::UnitVersionZone),
            (K::Modules, F::ShowroomFavorites),
            (K::Modules, F::UnitPageGroup),
            (K::Indexes, F::IndexEntries),
            (K::Presentations, F::ShowroomOther),
            (K::LanShares, F::ShowroomOther),
            (K::LanShares, F::ModuleWall),
            (K::LanShares, F::IndexWall),
            (K::LanShares, F::ShowroomDetail),
            (K::Indexes, F::ShowroomDetail),
            (K::Presentations, F::ShowroomDetail),
            (K::Cards(Product), F::ShowroomDetail),
            (K::PageRefs, F::Search),
            (K::Cards(Product), F::ProductDetail),
            (K::Cards(Material), F::ProductWall),
            (K::Modules, F::Search),
            (K::PageRefs, F::Registered("trash")),
        ] {
            assert_eq!(paste_route(kind, face), R::Incompatible, "{kind:?} x {face:?}");
            assert!(!paste_route(kind, face).is_compatible());
        }
    }

    // ---- 旧尾 T1：演示详情粘贴落点与撞槽 ----

    #[test]
    fn deck_paste_seat_prefers_seam_then_card_then_selected_then_end() {
        let deck = ListId::deck("d1");
        let order = ids(&["v1:0", "v1:1", "v2:0"]);
        let seam_at = |before: Option<&str>, after: Option<&str>| {
            ActivationTarget::Seam(SeamAnchor {
                list: deck.clone(),
                before: before.map(str::to_string),
                after: after.map(str::to_string),
            })
        };
        // 定位缝就是落点：缝在 v1:1 与 v2:0 之间落 2，
        // 不被选中页（0）带偏——指示与执行一致。
        assert_eq!(
            deck_paste_seat(&order, &seam_at(Some("v1:1"), Some("v2:0")), &deck, Some(0)),
            2
        );
        // 头缝落 0、尾缝落末尾。
        assert_eq!(deck_paste_seat(&order, &seam_at(None, Some("v1:0")), &deck, None), 0);
        assert_eq!(
            deck_paste_seat(&order, &seam_at(Some("v2:0"), None), &deck, None),
            3
        );
        // 缝单侧邻居消失按复制口径降级（落后置之前）。
        assert_eq!(
            deck_paste_seat(&order, &seam_at(Some("gone:0"), Some("v2:0")), &deck, None),
            2
        );
        // 缝双侧消失放弃缝，回退选中页后。
        assert_eq!(
            deck_paste_seat(&order, &seam_at(Some("gone:0"), Some("gone:1")), &deck, Some(0)),
            1
        );
        // 激活卡落卡后一位。
        let card = ActivationTarget::Card(CardTarget {
            list: deck.clone(),
            reference_id: "v1:0".to_string(),
        });
        assert_eq!(deck_paste_seat(&order, &card, &deck, Some(2)), 1);
        // 别面（别 deck）的缝/卡不算本面落点。
        let other = ActivationTarget::Seam(SeamAnchor {
            list: ListId::deck("d2"),
            before: None,
            after: Some("v1:0".to_string()),
        });
        assert_eq!(deck_paste_seat(&order, &other, &deck, Some(1)), 2);
        // 无目标：选中页后；无选中：末尾；空 deck：0。
        assert_eq!(deck_paste_seat(&order, &ActivationTarget::None, &deck, Some(2)), 3);
        assert_eq!(deck_paste_seat(&order, &ActivationTarget::None, &deck, None), 3);
        assert_eq!(deck_paste_seat(&[], &ActivationTarget::None, &deck, None), 0);
        assert_eq!(deck_paste_seat(&[], &seam_at(None, None), &deck, None), 0);
    }

    #[test]
    fn deck_slot_collision_fails_whole_on_present_version_or_duplicate_slot() {
        let present = ids(&["v1", "v2"]);
        let cand = |m: &str, slot: &str, v: &str| {
            (m.to_string(), slot.to_string(), v.to_string())
        };
        // 解析版本已在工作序：latest 与 fixed 都撞（工作
        // 序不存槽别，整段重复插入即静默重复）。
        assert_eq!(
            deck_slot_collision(&present, &[cand("m1", "latest", "v1")]),
            Some(0)
        );
        assert_eq!(
            deck_slot_collision(&present, &[cand("m9", "fixed:v2", "v2")]),
            Some(0)
        );
        // 载荷内同槽重复撞（同模块两条 latest）。
        assert_eq!(
            deck_slot_collision(
                &present,
                &[cand("m3", "latest", "v3"), cand("m3", "latest", "v4")]
            ),
            Some(1)
        );
        // 同模块 latest 与 fixed 是不同槽、版本也不同：不撞。
        assert_eq!(
            deck_slot_collision(
                &present,
                &[cand("m3", "latest", "v3"), cand("m3", "fixed:v4", "v4")]
            ),
            None
        );
        // 空候选不撞。
        assert_eq!(deck_slot_collision(&present, &[]), None);
    }

    #[test]
    fn new_payload_kinds_register_through_the_one_entry() {
        let src = list(WorkspaceKind::ContentWall, "wall:30");
        let mut c = ClipboardManager::new();
        c.set_payload(
            ClipOp::Cut,
            ClipPayload::Modules(vec![
                ClipModule { module_id: "m2".into() },
                ClipModule { module_id: "m1".into() },
            ]),
            src.clone(),
        );
        let st = c.current().expect("modules set");
        assert_eq!(st.payload.kind(), ClipPayloadKind::Modules);
        // 选择顺序原样（§7.1），验证快照＝被剪模块 ID 集。
        assert_eq!(st.modules()[0].module_id, "m2");
        assert_eq!(st.verify_refs, ids(&["m2", "m1"]));
        assert!(st.page_items().is_empty() && st.versions().is_empty());
        // 新操作连载荷类别一起替换（§4.2），卡片域随载荷走。
        c.set_payload(
            ClipOp::Copy,
            ClipPayload::Cards {
                domain: ClipCardDomain::Material,
                items: vec![ClipCard { id: "mat1".into(), product_id: "p1".into() }],
            },
            src,
        );
        let st = c.current().expect("cards set");
        assert_eq!(
            st.payload.kind(),
            ClipPayloadKind::Cards(ClipCardDomain::Material)
        );
        assert!(st.modules().is_empty());
        assert!(st.verify_refs.is_empty(), "copy carries no source verification");
        let (domain, items) = st.cards().expect("cards view");
        assert_eq!(domain, ClipCardDomain::Material);
        assert_eq!(items[0].product_id, "p1");
        // 消费表与旧载荷同表（§5.2）：复制成功保留、真移动消费。
        c.on_paste_outcome(PasteOutcome::CopySucceeded);
        assert!(c.current().is_some());
        c.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
        assert!(c.current().is_none());
    }

    #[test]
    fn lan_share_payload_registers_and_cut_downgrades() {
        // 旧尾 T3：LAN 待保存行复制/剪切登记 LanShares
        // 载荷（只带记录键+标题，不带凭据）；剪切的
        // 验证快照＝被剪记录键集，粘贴降级为复制时
        // 不消费剪切状态（与组织分享同口径，剪切不
        // 绕过撤回/删记录语义）。
        let src = ListId::showroom_zone("inbox");
        let mut c = ClipboardManager::new();
        c.set_payload(
            ClipOp::Cut,
            ClipPayload::LanShares(vec![ClipLanShare {
                code: "ABCD2345".into(),
                title: "局域网稿".into(),
            }]),
            src.clone(),
        );
        let st = c.current().expect("lan shares set");
        assert_eq!(st.payload.kind(), ClipPayloadKind::LanShares);
        assert_eq!(st.lan_shares()[0].code, "ABCD2345");
        assert_eq!(st.verify_refs, ids(&["ABCD2345"]));
        assert!(st.presentations().is_empty() && st.modules().is_empty());
        // 降级粘贴成功：剪贴板保留（可再粘/走原入口
        // 删记录或等分享者撤回），不被消费。
        c.on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
        assert!(c.current().is_some());
        // 复制登记无验证快照，整体替换旧剪切。
        c.set_payload(
            ClipOp::Copy,
            ClipPayload::LanShares(vec![ClipLanShare {
                code: "WXYZ6789".into(),
                title: "另一份".into(),
            }]),
            src,
        );
        let st = c.current().expect("lan copy set");
        assert_eq!(st.op, ClipOp::Copy);
        assert!(st.verify_refs.is_empty());
        assert_eq!(st.payload.item_ids(), ids(&["WXYZ6789"]));
    }

    #[test]
    fn cut_state_query_tracks_the_one_clipboard() {
        // 剪切态视觉（用户裁定 2026-12-21）：查询只认当
        // 前唯一剪贴板——剪切命中、复制永不命中、类别不
        // 符不命中、空 ID 不命中；改剪/改复制/Esc/真移
        // 动消费后旧态立即消失，降级粘贴不消费则保留。
        let src = ListId::module_wall_whole();
        let mut c = ClipboardManager::new();
        assert_eq!(c.cut_kind(), None);
        assert!(!c.is_cut(ClipPayloadKind::Modules, "m1"));

        c.set_payload(
            ClipOp::Cut,
            ClipPayload::Modules(vec![
                ClipModule { module_id: "m1".into() },
                ClipModule { module_id: "m2".into() },
            ]),
            src.clone(),
        );
        assert_eq!(c.cut_kind(), Some(ClipPayloadKind::Modules));
        assert!(c.is_cut(ClipPayloadKind::Modules, "m1"));
        assert!(c.is_cut(ClipPayloadKind::Modules, "m2"));
        assert!(!c.is_cut(ClipPayloadKind::Modules, "m3"));
        assert!(!c.is_cut(ClipPayloadKind::Indexes, "m1"), "kind must match");
        assert!(!c.is_cut(ClipPayloadKind::Modules, ""), "empty id never fades");
        assert!(c.is_cut_any(
            &[ClipPayloadKind::Presentations, ClipPayloadKind::Modules],
            "m1"
        ));

        // 降级粘贴不消费：剪切态保留（来源还在）。
        c.on_paste_outcome(PasteOutcome::CutDowngradedToIndex);
        assert!(c.is_cut(ClipPayloadKind::Modules, "m1"));
        // 粘贴失败保留。
        c.on_paste_outcome(PasteOutcome::Failed);
        assert!(c.is_cut(ClipPayloadKind::Modules, "m1"));

        // 改复制别的对象：旧剪切态消失，复制永不呈剪切态。
        c.set_payload(
            ClipOp::Copy,
            ClipPayload::Modules(vec![ClipModule { module_id: "m1".into() }]),
            src.clone(),
        );
        assert_eq!(c.cut_kind(), None);
        assert!(!c.is_cut(ClipPayloadKind::Modules, "m1"));

        // 改剪别的对象：只有新对象呈剪切态。
        c.set_payload(
            ClipOp::Cut,
            ClipPayload::Indexes(vec![ClipIndex {
                index_id: "i1".into(),
                branch: "main".into(),
            }]),
            src.clone(),
        );
        assert!(!c.is_cut(ClipPayloadKind::Modules, "m1"));
        assert!(c.is_cut(ClipPayloadKind::Indexes, "i1"));

        // Esc 取消：剪切态消失。
        c.escape();
        assert_eq!(c.cut_kind(), None);
        assert!(!c.is_cut(ClipPayloadKind::Indexes, "i1"));

        // 真移动粘贴消费：剪切态消失。页引用走专用
        // setter 同样登记（reference_id 是身份）。
        c.set_cut(items(&["r1"]), src);
        assert!(c.is_cut(ClipPayloadKind::PageRefs, "r1"));
        c.on_paste_outcome(PasteOutcome::CutMoveSucceeded);
        assert!(!c.is_cut(ClipPayloadKind::PageRefs, "r1"));
    }
}
