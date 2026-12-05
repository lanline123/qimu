//! 页面引用操作的状态层（页面引用规范 §三/§四/§五/§六.1/§十一）：
//! Target Manager（互斥激活目标＋逻辑锚点）与 Clipboard Manager
//! （应用级单份引用剪贴板），外加粘贴目标解析纯函数。
//!
//! 本模块只持有状态与纯函数：不读数据、不执行数据变更。数据操作
//! 归核心操作服务（Page Reference Operation Service），UI 接入归
//! 各页面线；本模块是它们之间的状态契约。
//!
//! 载荷种类（线 L4 扩展）：剪贴板只有一份、管理器只有一个，
//! 但载荷有三类——页面引用（§四的原形）、索引条目（#20.1.1 的
//! 条目级复制/剪切）、模块版本（§4.5 经用户 2026-12-06 01:21
//! 裁定：跨到 #20 的单位是（模块，版本））。Copy/Cut 与载荷种
//! 类正交：消费规则只看 op 与粘贴结果（§5.2），降级与否由粘
//! 贴方按目标工作区判定、结果以 `PasteOutcome` 回报。
//!
//! 与旧剪贴板域（`crate::clipboard`）的关系：旧域以「片段文件＋
//! 页面实体 ID＋槽位下标」为货币（App 的 `ppt_clip` / `pending_cut`
//! / `clip_copy_source`），服务宿主互通与旧模型页搬移；本模块以
//! 「引用 ID＋用户选择顺序」为货币，是新基座页面引用操作唯一的
//! 状态来源。旧状态字段自各页面接入本模块起不再被新操作读写
//! （旧域删除留第六阶段）。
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
    /// 剪切粘到 #20、按 §4.5 降级为复制并成功。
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

/// 剪贴板载荷（线 L4）：一份剪贴板只有一类载荷。Copy/Cut
/// （`ClipboardState::op`）与载荷类别正交，消费规则（§5.2）
/// 只看 op 与粘贴结果，不看载荷类别。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ClipPayload {
    /// 页面引用（§4.1 的原形）：（引用 ID, 实体 ID），选择顺序。
    PageRefs(Vec<ClipItem>),
    /// 索引条目（线 L4）：存储条目的提交行，选择顺序。
    Entries(Vec<ClipEntry>),
    /// 模块版本（线 L4，§4.5 裁定口径）：（模块，版本），选择顺序。
    Versions(Vec<ClipVersion>),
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

    /// 整体替换的唯一入口（§4.2）：任何新复制/新剪切——不论
    /// 载荷类别——都经这里成为唯一一份剪贴板。
    fn set(&mut self, op: ClipOp, payload: ClipPayload, source: ListId, verify_refs: Vec<String>) {
        self.state = Some(ClipboardState {
            op,
            payload,
            source,
            verify_refs,
        });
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
    /// #20 时按 §4.5 降级为复制（见 `PasteOutcome` 的消费表）。
    pub(crate) fn set_cut_versions(&mut self, versions: Vec<ClipVersion>, source: ListId) {
        let verify_refs = versions.iter().map(|v| v.version_id.clone()).collect();
        self.set(ClipOp::Cut, ClipPayload::Versions(versions), source, verify_refs);
    }

    /// Esc：清除当前待处理剪贴板（§4.2/§4.5——降级到 #20 的待
    /// 剪切状态也只由 Esc 取消）。只动剪贴板，不动激活目标。
    pub(crate) fn escape(&mut self) {
        self.state = None;
    }

    /// 清除剪贴板（与 `escape` 同效，语义入口分开：程序性清空
    /// 用此，用户的 Esc 手势用 `escape`）。
    pub(crate) fn clear(&mut self) {
        self.state = None;
    }

    /// 粘贴结果对剪贴板的消费（§4.2/§5.2）：只有真正移动成功
    /// 才消费剪切内容；复制成功保留（可重复粘贴，§4.3）；剪切
    /// 降级到 #20 成功不消费（§4.5）；失败一律保留（§7.3）。
    pub(crate) fn on_paste_outcome(&mut self, outcome: PasteOutcome) {
        if matches!(outcome, PasteOutcome::CutMoveSucceeded) {
            self.state = None;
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
}
