//! 企业内容中心与按类型治理策略（C 组织治理线，2026-12-19）。
//! 来源标注：我方新增（原版无企业内容中心五区与治理策略面）。
//!
//! 落点纪律：不另起炉灶——五区全部派生自现有组织/部门模型与
//! 既有内容表（folders 的 dept_id/origin 戳、products 的
//! origin、showroom 的 live 态、canonical modules/indexes），
//! 不新增内容实体、不改 canonical schema 版本。治理策略存
//! 本线自己的 `governance_policies` 表（懒建，CREATE IF NOT
//! EXISTS），与 B2 发布策略的打通点是
//! [`Store::governance_policy_for`]：B2 落地后发布/跟随判定
//! 应统一经此读口取策略（或把本表并入 B2 策略表后保持此
//! 读口签名），在此之前本表是治理策略的唯一事实源。
//! B3 企业模块身份落地后，标准/部门归属判定应优先读其身份
//! 字段，folders 戳判定降为兜底（见 `zone_of_folder`）。

use crate::auth::now_ms;
use crate::store::{db_err, SResult, Store};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 内容类型（与企业内容中心五区一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GovernanceKind {
    /// 企业标准库：组织级标准模块/索引。
    Standard,
    /// 部门库：部门自有模块/索引。
    Department,
    /// 产品库：产品与产品资料。
    Product,
    /// 官方演示厅：已发布的官方演示。
    OfficialShowroom,
    /// 个人区：个人本地内容。
    Personal,
}

impl GovernanceKind {
    pub const ALL: [GovernanceKind; 5] = [
        GovernanceKind::Standard,
        GovernanceKind::Department,
        GovernanceKind::Product,
        GovernanceKind::OfficialShowroom,
        GovernanceKind::Personal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GovernanceKind::Standard => "standard",
            GovernanceKind::Department => "department",
            GovernanceKind::Product => "product",
            GovernanceKind::OfficialShowroom => "official_showroom",
            GovernanceKind::Personal => "personal",
        }
    }

    pub fn parse(s: &str) -> Option<GovernanceKind> {
        GovernanceKind::ALL
            .into_iter()
            .find(|k| k.as_str() == s.trim())
    }

    /// 五区区名（企业内容中心视图的区标题）。
    pub fn zone_label(self) -> &'static str {
        match self {
            GovernanceKind::Standard => "标准库",
            GovernanceKind::Department => "部门库",
            GovernanceKind::Product => "产品库",
            GovernanceKind::OfficialShowroom => "官方演示厅",
            GovernanceKind::Personal => "个人区",
        }
    }

    /// 区说明：一句话说清本区装什么、从哪派生。
    pub fn zone_note(self) -> &'static str {
        match self {
            GovernanceKind::Standard => "组织级标准模块与索引（服务器下发、无部门戳）",
            GovernanceKind::Department => "各部门自有模块与索引（按部门分组）",
            GovernanceKind::Product => "产品与产品资料（管理员下发与个人产品）",
            GovernanceKind::OfficialShowroom => "已发布上架的官方演示",
            GovernanceKind::Personal => "本机个人模块与索引，未发布到组织",
        }
    }

    /// 默认治理策略，沿现行为（2026-12-19 盘点）：
    /// - 标准库：现行为是发布归管理员、员工缓存副本不被强制
    ///   覆盖 → 可选跟随（管理员可上调为强制跟随）。
    /// - 部门库：现行为是部门负责人审本部门申请 → 跟随审核。
    /// - 产品库：现行为是管理员下架不影响已缓存副本 → 可选跟随。
    /// - 官方演示厅：现行为是已发布面随解析链漂移、始终呈现
    ///   发布方当前版 → 强制跟随。
    /// - 个人区：现行为是个人本地自治 → 个人维护。
    pub fn default_policy(self) -> FollowPolicy {
        match self {
            GovernanceKind::Standard => FollowPolicy::Optional,
            GovernanceKind::Department => FollowPolicy::Reviewed,
            GovernanceKind::Product => FollowPolicy::Optional,
            GovernanceKind::OfficialShowroom => FollowPolicy::Mandatory,
            GovernanceKind::Personal => FollowPolicy::Personal,
        }
    }
}

/// 跟随/治理策略五档。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowPolicy {
    /// 强制跟随：下级副本必须跟随上级新版，不可停留在旧版。
    Mandatory,
    /// 跟随审核：跟随新版前须经负责人审核。
    Reviewed,
    /// 可选跟随：下级可自行决定是否跟随新版。
    Optional,
    /// 个人维护：由个人自行维护，不受组织跟随约束。
    Personal,
    /// 完全冻结：内容冻结，不再接受新版跟随与修改。
    Frozen,
}

impl FollowPolicy {
    pub const ALL: [FollowPolicy; 5] = [
        FollowPolicy::Mandatory,
        FollowPolicy::Reviewed,
        FollowPolicy::Optional,
        FollowPolicy::Personal,
        FollowPolicy::Frozen,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FollowPolicy::Mandatory => "mandatory",
            FollowPolicy::Reviewed => "reviewed",
            FollowPolicy::Optional => "optional",
            FollowPolicy::Personal => "personal",
            FollowPolicy::Frozen => "frozen",
        }
    }

    pub fn parse(s: &str) -> Option<FollowPolicy> {
        FollowPolicy::ALL
            .into_iter()
            .find(|p| p.as_str() == s.trim())
    }

    pub fn label(self) -> &'static str {
        match self {
            FollowPolicy::Mandatory => "强制跟随",
            FollowPolicy::Reviewed => "跟随审核",
            FollowPolicy::Optional => "可选跟随",
            FollowPolicy::Personal => "个人维护",
            FollowPolicy::Frozen => "完全冻结",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            FollowPolicy::Mandatory => "副本必须跟随新版，不可停留在旧版",
            FollowPolicy::Reviewed => "跟随新版前须经负责人审核",
            FollowPolicy::Optional => "可自行决定是否跟随新版",
            FollowPolicy::Personal => "个人自行维护，不受组织跟随约束",
            FollowPolicy::Frozen => "内容冻结，不再跟随新版、不可修改",
        }
    }
}

/// 一类内容的生效治理策略（配置值或默认值）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernancePolicy {
    pub kind: GovernanceKind,
    pub policy: FollowPolicy,
    /// true = 管理员已显式配置；false = 沿默认（现行为）。
    pub configured: bool,
    pub updated_ms: i64,
    pub updated_by: String,
}

/// 谁可改哪类策略：超级管理员全部；其余只读。未登录的
/// 本机库由调用方按本机主人处理（客户端以 super 身份
/// 传入，与内容语言本地卡同一口径）。
///
/// 身份模型（2026-12-20）：管理员只管本层级及以下。
/// 治理策略现为全组织单值（每类一行、无部门维度），
/// 部门管理员改「部门库」策略会同时改掉平级与上级
/// 部门的策略——越级。故在策略带上部门维度之前，
/// 部门管理员对全部五类只读；待按部门存策略后，
/// 再按本部门及以下放行。`kind` 参数保留，届时
/// 判定按类与部门一并收敛，调用方签名不变。
pub fn can_configure_policy(role: &str, _kind: GovernanceKind) -> bool {
    role == "super"
}

/// 企业内容中心一区里的一个条目（卡面 + 跳转定位）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceItem {
    /// module | index | product | showroom
    pub item_kind: String,
    pub id: String,
    pub title: String,
    /// 副标题：来源/部门/状态等一句话。
    pub subtitle: String,
    /// 部门库条目的部门名（其余区为空）。
    pub dept_name: String,
    pub updated_ms: i64,
}

/// 企业内容中心一区：区名 + 生效策略 + 条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceZone {
    pub kind: GovernanceKind,
    pub policy: FollowPolicy,
    pub policy_configured: bool,
    pub items: Vec<GovernanceItem>,
}

/// 文件夹的区归属：部门戳优先（部门库），其次服务器来源
/// （标准库），其余个人区。B3 企业模块身份落地后，模块级
/// 身份字段应排在本判定之前，本判定作兜底。
fn zone_of_folder(dept_id: Option<&str>, origin: &str) -> GovernanceKind {
    if dept_id.map(|d| !d.trim().is_empty()).unwrap_or(false) {
        GovernanceKind::Department
    } else if origin == "server" {
        GovernanceKind::Standard
    } else {
        GovernanceKind::Personal
    }
}

impl Store {
    fn ensure_governance_tables(&self) -> SResult<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS governance_policies(
                    kind TEXT PRIMARY KEY,
                    policy TEXT NOT NULL,
                    updated_ms INTEGER NOT NULL DEFAULT 0,
                    updated_by TEXT NOT NULL DEFAULT ''
                 );",
            )
            .map_err(db_err)
    }

    /// 全部五类生效策略（未配置的补默认值），顺序同五区。
    /// 普通用户只读可见走的就是这个读口。
    pub fn governance_policies(&self) -> SResult<Vec<GovernancePolicy>> {
        self.ensure_governance_tables()?;
        let mut stored: HashMap<String, (String, i64, String)> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT kind, policy, updated_ms, updated_by FROM governance_policies")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (kind, policy, updated_ms, updated_by) = row.map_err(db_err)?;
                stored.insert(kind, (policy, updated_ms, updated_by));
            }
        }
        Ok(GovernanceKind::ALL
            .into_iter()
            .map(|kind| match stored.get(kind.as_str()) {
                Some((policy, updated_ms, updated_by)) => GovernancePolicy {
                    kind,
                    // 存量坏值不冒充配置：回落默认且不标已配置。
                    policy: FollowPolicy::parse(policy).unwrap_or_else(|| kind.default_policy()),
                    configured: FollowPolicy::parse(policy).is_some(),
                    updated_ms: *updated_ms,
                    updated_by: updated_by.clone(),
                },
                None => GovernancePolicy {
                    kind,
                    policy: kind.default_policy(),
                    configured: false,
                    updated_ms: 0,
                    updated_by: String::new(),
                },
            })
            .collect())
    }

    /// 单类生效策略——与 B2 发布策略的打通读口（见模块头）。
    pub fn governance_policy_for(&self, kind: GovernanceKind) -> SResult<FollowPolicy> {
        Ok(self
            .governance_policies()?
            .into_iter()
            .find(|p| p.kind == kind)
            .map(|p| p.policy)
            .unwrap_or_else(|| kind.default_policy()))
    }

    /// 配置一类策略。权限在 core 再验一遍（不只靠界面藏按钮）：
    /// super 全部、dept_admin 与 member 只读（策略为全组织
    /// 单值，部门管理员改之即越级，见 can_configure_policy）。
    pub fn set_governance_policy(
        &self,
        actor_role: &str,
        actor_name: &str,
        kind: GovernanceKind,
        policy: FollowPolicy,
    ) -> SResult<GovernancePolicy> {
        if !can_configure_policy(actor_role, kind) {
            return Err(format!(
                "无权配置{}的治理策略（当前角色只读）",
                kind.zone_label()
            ));
        }
        self.ensure_governance_tables()?;
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO governance_policies(kind, policy, updated_ms, updated_by)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(kind) DO UPDATE SET
                   policy=excluded.policy,
                   updated_ms=excluded.updated_ms,
                   updated_by=excluded.updated_by",
                params![kind.as_str(), policy.as_str(), now, actor_name],
            )
            .map_err(db_err)?;
        Ok(GovernancePolicy {
            kind,
            policy,
            configured: true,
            updated_ms: now,
            updated_by: actor_name.to_string(),
        })
    }

    /// 恢复一类策略为默认（删配置行，回到沿现行为）。
    pub fn reset_governance_policy(
        &self,
        actor_role: &str,
        kind: GovernanceKind,
    ) -> SResult<GovernancePolicy> {
        if !can_configure_policy(actor_role, kind) {
            return Err(format!(
                "无权配置{}的治理策略（当前角色只读）",
                kind.zone_label()
            ));
        }
        self.ensure_governance_tables()?;
        self.conn
            .execute(
                "DELETE FROM governance_policies WHERE kind=?1",
                params![kind.as_str()],
            )
            .map_err(db_err)?;
        Ok(GovernancePolicy {
            kind,
            policy: kind.default_policy(),
            configured: false,
            updated_ms: 0,
            updated_by: String::new(),
        })
    }

    /// 企业内容中心五区视图：全部派生自现有模型，只读。
    /// - 标准库/部门库/个人区：canonical 模块+索引，按其
    ///   文件夹的部门戳/服务器来源分区分组（无文件夹=个人区；
    ///   回收站中的模块不进任何区）。
    /// - 产品库：products 全量（下架的标明状态，回收站隐藏
    ///   沿 list_products 口径）。
    /// - 官方演示厅：showroom 中 state='live' 的已发布演示
    ///   （与演示厅组织区同一事实源，不另造官方标记）。
    pub fn governance_zones(&self) -> SResult<Vec<GovernanceZone>> {
        let policies = self.governance_policies()?;
        let mut by_kind: HashMap<&'static str, Vec<GovernanceItem>> = HashMap::new();
        for kind in GovernanceKind::ALL {
            by_kind.insert(kind.as_str(), Vec::new());
        }

        // 文件夹 → (区, 部门名)。部门名查 departments，查不到
        // 用部门 id 兜底显示，不丢条目。
        let dept_names: HashMap<String, String> = self
            .list_departments()
            .unwrap_or_default()
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect();
        let mut folder_zone: HashMap<String, (GovernanceKind, String)> = HashMap::new();
        for f in self.list_folders().unwrap_or_default() {
            let zone = zone_of_folder(f.dept_id.as_deref(), &f.origin);
            let dept_name = f
                .dept_id
                .as_deref()
                .map(|d| dept_names.get(d).cloned().unwrap_or_else(|| d.to_string()))
                .unwrap_or_default();
            folder_zone.insert(f.id, (zone, dept_name));
        }
        let locate = |folder_id: &str| -> (GovernanceKind, String) {
            folder_zone
                .get(folder_id)
                .cloned()
                .unwrap_or((GovernanceKind::Personal, String::new()))
        };

        // 模块（回收站中的整模块不进区）。
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT m.id, m.name, m.folder_id, m.created_ms,
                            COALESCE((SELECT MAX(v.created_ms) FROM module_versions v
                                      WHERE v.module_id=m.id), m.created_ms)
                     FROM modules m
                     WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=m.id)
                     ORDER BY m.created_ms",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (id, name, folder_id, updated_ms) = row.map_err(db_err)?;
                let (zone, dept_name) = locate(&folder_id);
                by_kind
                    .get_mut(zone.as_str())
                    .expect("zone bucket")
                    .push(GovernanceItem {
                        item_kind: "module".into(),
                        id,
                        title: name,
                        subtitle: "模块".into(),
                        dept_name,
                        updated_ms,
                    });
            }
        }

        // 索引（演示稿）。
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT i.id, i.name, i.folder_id,
                            COALESCE((SELECT MAX(c.created_ms) FROM module_index_commits c
                                      WHERE c.index_id=i.id), i.created_ms)
                     FROM module_indexes i
                     WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                                       WHERE t.index_id=i.id)
                     ORDER BY i.created_ms",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (id, name, folder_id, updated_ms) = row.map_err(db_err)?;
                let (zone, dept_name) = locate(&folder_id);
                by_kind
                    .get_mut(zone.as_str())
                    .expect("zone bucket")
                    .push(GovernanceItem {
                        item_kind: "index".into(),
                        id,
                        title: name,
                        subtitle: "索引".into(),
                        dept_name,
                        updated_ms,
                    });
            }
        }

        // 产品库。
        for p in self.list_products().unwrap_or_default() {
            let origin = if p.origin == "admin" {
                "管理员下发"
            } else {
                "个人产品"
            };
            let status = if p.status == "off" { " · 已下架" } else { "" };
            by_kind
                .get_mut(GovernanceKind::Product.as_str())
                .expect("zone bucket")
                .push(GovernanceItem {
                    item_kind: "product".into(),
                    id: p.id,
                    title: p.name,
                    subtitle: format!("{origin}{status}"),
                    dept_name: String::new(),
                    updated_ms: p.updated_ms.max(p.created_ms),
                });
        }

        // 官方演示厅：已发布上架（live）。
        for s in self.list_showroom(Some("live")).unwrap_or_default() {
            by_kind
                .get_mut(GovernanceKind::OfficialShowroom.as_str())
                .expect("zone bucket")
                .push(GovernanceItem {
                    item_kind: "showroom".into(),
                    id: s.id,
                    title: s.title,
                    subtitle: "官方演示".into(),
                    dept_name: String::new(),
                    updated_ms: s.created_ms,
                });
        }

        Ok(GovernanceKind::ALL
            .into_iter()
            .map(|kind| {
                let pol = policies
                    .iter()
                    .find(|p| p.kind == kind)
                    .expect("policy for every kind");
                let mut items = by_kind.remove(kind.as_str()).unwrap_or_default();
                // 部门库按部门名分组呈现：部门名序 + 更新时间倒序；
                // 其余区更新时间倒序。
                items.sort_by(|a, b| {
                    a.dept_name
                        .cmp(&b.dept_name)
                        .then(b.updated_ms.cmp(&a.updated_ms))
                        .then(a.title.cmp(&b.title))
                });
                GovernanceZone {
                    kind,
                    policy: pol.policy,
                    policy_configured: pol.configured,
                    items,
                }
            })
            .collect())
    }

    /// 某文件夹当前归哪一区（供 B2/B3 打通与界面标注复用）。
    pub fn governance_zone_of_folder(&self, folder_id: &str) -> SResult<GovernanceKind> {
        let row: Option<(Option<String>, String)> = self
            .conn
            .query_row(
                "SELECT dept_id, origin FROM folders WHERE id=?1",
                params![folder_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        Ok(match row {
            Some((dept_id, origin)) => zone_of_folder(dept_id.as_deref(), &origin),
            None => GovernanceKind::Personal,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-governance-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        (Store::open(&root).unwrap(), root)
    }

    #[test]
    fn policy_defaults_follow_current_behaviour() {
        assert_eq!(
            GovernanceKind::Standard.default_policy(),
            FollowPolicy::Optional
        );
        assert_eq!(
            GovernanceKind::Department.default_policy(),
            FollowPolicy::Reviewed
        );
        assert_eq!(
            GovernanceKind::Product.default_policy(),
            FollowPolicy::Optional
        );
        assert_eq!(
            GovernanceKind::OfficialShowroom.default_policy(),
            FollowPolicy::Mandatory
        );
        assert_eq!(
            GovernanceKind::Personal.default_policy(),
            FollowPolicy::Personal
        );
        // 五档与五类字符串往返不丢。
        for p in FollowPolicy::ALL {
            assert_eq!(FollowPolicy::parse(p.as_str()), Some(p));
        }
        for k in GovernanceKind::ALL {
            assert_eq!(GovernanceKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(FollowPolicy::parse("bogus"), None);
    }

    #[test]
    fn configure_permission_matrix() {
        for kind in GovernanceKind::ALL {
            assert!(can_configure_policy("super", kind));
            assert!(!can_configure_policy("member", kind));
            assert!(!can_configure_policy("", kind));
        }
        // 身份模型：策略为全组织单值，部门管理员改任何
        // 一类都会越级影响平级/上级部门——全部只读。
        for kind in GovernanceKind::ALL {
            assert!(!can_configure_policy("dept_admin", kind));
        }
    }

    #[test]
    fn policies_default_then_configure_and_reset() {
        let (store, root) = store();
        let all = store.governance_policies().unwrap();
        assert_eq!(all.len(), 5);
        assert!(all.iter().all(|p| !p.configured));
        assert_eq!(
            store
                .governance_policy_for(GovernanceKind::Standard)
                .unwrap(),
            FollowPolicy::Optional
        );

        // member 只读：写被 core 拒绝。
        assert!(store
            .set_governance_policy(
                "member",
                "小王",
                GovernanceKind::Standard,
                FollowPolicy::Mandatory
            )
            .is_err());
        // dept_admin 只读：策略为全组织单值，连部门库
        // 一类改之也会越级（身份模型 2026-12-20）。
        assert!(store
            .set_governance_policy(
                "dept_admin",
                "部门长",
                GovernanceKind::Standard,
                FollowPolicy::Mandatory
            )
            .is_err());
        assert!(store
            .set_governance_policy(
                "dept_admin",
                "部门长",
                GovernanceKind::Department,
                FollowPolicy::Frozen
            )
            .is_err());
        assert!(store
            .reset_governance_policy("dept_admin", GovernanceKind::Department)
            .is_err());
        // super 可配部门库。
        store
            .set_governance_policy(
                "super",
                "管理员",
                GovernanceKind::Department,
                FollowPolicy::Frozen,
            )
            .unwrap();
        // super 可配标准库为强制跟随。
        let set = store
            .set_governance_policy(
                "super",
                "管理员",
                GovernanceKind::Standard,
                FollowPolicy::Mandatory,
            )
            .unwrap();
        assert!(set.configured);
        assert_eq!(
            store
                .governance_policy_for(GovernanceKind::Standard)
                .unwrap(),
            FollowPolicy::Mandatory
        );
        assert_eq!(
            store
                .governance_policy_for(GovernanceKind::Department)
                .unwrap(),
            FollowPolicy::Frozen
        );
        // 恢复默认。
        store
            .reset_governance_policy("super", GovernanceKind::Standard)
            .unwrap();
        assert_eq!(
            store
                .governance_policy_for(GovernanceKind::Standard)
                .unwrap(),
            FollowPolicy::Optional
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn zones_derive_from_existing_model() {
        let (store, root) = store();
        // 部门 + 三种文件夹戳。
        let dept = store.create_department("销售部", None).unwrap();
        let mk_folder = |id: &str, dept_id: Option<&str>, origin: &str| {
            store
                .conn
                .execute(
                    "INSERT INTO folders(id, name, scope, origin, dept_id)
                     VALUES(?1, ?1, 'content', ?2, ?3)",
                    params![id, origin, dept_id],
                )
                .unwrap();
        };
        mk_folder("f-std", None, "server");
        mk_folder("f-dept", Some(&dept.id), "server");
        mk_folder("f-mine", None, "");
        let mk_module = |id: &str, name: &str, folder: &str| {
            store
                .conn
                .execute(
                    "INSERT INTO modules(id, name, folder_id, created_ms)
                     VALUES(?1, ?2, ?3, 1000)",
                    params![id, name, folder],
                )
                .unwrap();
        };
        mk_module("m-std", "标准开场", "f-std");
        mk_module("m-dept", "销售话术", "f-dept");
        mk_module("m-mine", "我的草稿模块", "f-mine");
        mk_module("m-loose", "无文件夹模块", "");
        store
            .conn
            .execute(
                "INSERT INTO module_indexes(id, name, folder_id, created_ms)
                 VALUES('i-std', '标准演示稿', 'f-std', 1000)",
                [],
            )
            .unwrap();
        // 产品（管理员下发 + 个人）与官方演示（live 才进区）。
        store
            .create_product("下发产品", "", "admin", "", None)
            .unwrap();
        store
            .create_product("个人产品", "", "personal", "", None)
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO showroom(id, title, submitted_by, state, created_ms)
                 VALUES('s-live', '官方演示A', 'admin', 'live', 1000),
                        ('s-pend', '待审演示', 'admin', 'pending', 1000)",
                [],
            )
            .unwrap();

        let zones = store.governance_zones().unwrap();
        assert_eq!(zones.len(), 5);
        let titles = |kind: GovernanceKind| -> Vec<String> {
            zones
                .iter()
                .find(|z| z.kind == kind)
                .unwrap()
                .items
                .iter()
                .map(|i| i.title.clone())
                .collect()
        };
        assert_eq!(titles(GovernanceKind::Standard), ["标准开场", "标准演示稿"]);
        let dept_zone = zones
            .iter()
            .find(|z| z.kind == GovernanceKind::Department)
            .unwrap();
        assert_eq!(dept_zone.items.len(), 1);
        assert_eq!(dept_zone.items[0].dept_name, "销售部");
        assert_eq!(titles(GovernanceKind::Product).len(), 2);
        assert_eq!(titles(GovernanceKind::OfficialShowroom), ["官方演示A"]);
        let personal = titles(GovernanceKind::Personal);
        assert!(personal.contains(&"我的草稿模块".to_string()));
        assert!(personal.contains(&"无文件夹模块".to_string()));
        // 区策略随视图带出（默认沿现行为）。
        assert_eq!(
            zones
                .iter()
                .find(|z| z.kind == GovernanceKind::OfficialShowroom)
                .unwrap()
                .policy,
            FollowPolicy::Mandatory
        );
        std::fs::remove_dir_all(root).ok();
    }
}
