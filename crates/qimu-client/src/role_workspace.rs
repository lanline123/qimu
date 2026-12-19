//! 角色工作区（B/C 批 C 入口简化，我方新增，2026-12-19）：
//! 销售 / 内容维护 / 管理员三档的角色推导与手动切换。本线
//! 只做推导/切换 + 销售首页；高级入口显隐矩阵另线施工，
//! 本模块不含显隐判定。不删除、不禁用任何现有入口——
//! 工具栏、底栏、侧栏与各面内部入口三档原样保留。本地
//! 功能在任何档（含未登录的销售档）全可用：档位是呈现
//! 简化，不是权限闸；真正的权限仍由各面既有判定把守。
//!
//! 推导口径（按现有账号角色）：未登录 / 匿名 / member →
//! 销售；dept_admin → 内容维护；super → 管理员。手动切换
//! 可覆盖推导并记住（client-settings `role_workspace`），
//! 但手动档不得超过权限上限：未登录与 member 上限为内容
//! 维护（本地内容能力不依赖账号），dept_admin 与 super
//! 上限为管理员；超过上限的存档值读取时夹回上限，账号
//! 降权后不残留越权呈现。

/// 工作区档位，序为简化程度递减（销售最简）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum WorkspaceTier {
    /// 销售：搜索 + 产品中心/演示大厅/组装演示/我的收藏/
    /// 最近使用/资料更新提醒。
    Sales,
    /// 内容维护。
    Content,
    /// 管理员。
    Admin,
}

impl WorkspaceTier {
    pub(super) const ALL: [Self; 3] = [Self::Sales, Self::Content, Self::Admin];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Sales => "销售",
            Self::Content => "内容维护",
            Self::Admin => "管理员",
        }
    }

    /// client-settings 存档值。
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Sales => "sales",
            Self::Content => "content",
            Self::Admin => "admin",
        }
    }

    pub(super) fn from_str(value: &str) -> Option<Self> {
        match value {
            "sales" => Some(Self::Sales),
            "content" => Some(Self::Content),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// 按现有账号角色推导默认档。`signed_in` 为实名登录
/// （user.is_some()）；匿名连接与未登录同为销售档。
pub(super) fn derived_tier(signed_in: bool, role: &str) -> WorkspaceTier {
    if !signed_in {
        return WorkspaceTier::Sales;
    }
    match role {
        "super" => WorkspaceTier::Admin,
        "dept_admin" => WorkspaceTier::Content,
        _ => WorkspaceTier::Sales,
    }
}

/// 手动切换的权限上限：本地内容能力不依赖账号，未登录与
/// member 也可切到内容维护；管理员档是组织权限，只有
/// dept_admin / super 可切。
pub(super) fn tier_ceiling(signed_in: bool, role: &str) -> WorkspaceTier {
    if signed_in && matches!(role, "super" | "dept_admin") {
        WorkspaceTier::Admin
    } else {
        WorkspaceTier::Content
    }
}

/// 生效档：手动存档优先（夹回权限上限），无存档用推导档。
pub(super) fn effective_tier(
    signed_in: bool,
    role: &str,
    manual: Option<WorkspaceTier>,
) -> WorkspaceTier {
    match manual {
        Some(tier) => tier.min(tier_ceiling(signed_in, role)),
        None => derived_tier(signed_in, role),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivation_by_account_role() {
        // 未登录（含匿名）：销售档，role 残值不影响。
        assert_eq!(derived_tier(false, "member"), WorkspaceTier::Sales);
        assert_eq!(derived_tier(false, "super"), WorkspaceTier::Sales);
        assert_eq!(derived_tier(false, ""), WorkspaceTier::Sales);
        // 实名：member 销售、dept_admin 内容维护、super 管理员。
        assert_eq!(derived_tier(true, "member"), WorkspaceTier::Sales);
        assert_eq!(derived_tier(true, "dept_admin"), WorkspaceTier::Content);
        assert_eq!(derived_tier(true, "super"), WorkspaceTier::Admin);
        // 未知角色按最简档，不越权呈现。
        assert_eq!(derived_tier(true, "whatever"), WorkspaceTier::Sales);
    }

    #[test]
    fn manual_override_remembered_and_clamped() {
        // 无存档 = 推导档。
        assert_eq!(
            effective_tier(true, "super", None),
            WorkspaceTier::Admin
        );
        // 手动切简：管理员切销售档记住，不被推导覆盖。
        assert_eq!(
            effective_tier(true, "super", Some(WorkspaceTier::Sales)),
            WorkspaceTier::Sales
        );
        // 本地能力不依赖账号：未登录/member 可切内容维护。
        assert_eq!(
            effective_tier(false, "", Some(WorkspaceTier::Content)),
            WorkspaceTier::Content
        );
        assert_eq!(
            effective_tier(true, "member", Some(WorkspaceTier::Content)),
            WorkspaceTier::Content
        );
        // 超上限存档夹回：member/未登录的 admin 存档 → 内容
        // 维护；降权后（super 存档、现 member）同样夹回。
        assert_eq!(
            effective_tier(true, "member", Some(WorkspaceTier::Admin)),
            WorkspaceTier::Content
        );
        assert_eq!(
            effective_tier(false, "", Some(WorkspaceTier::Admin)),
            WorkspaceTier::Content
        );
        // dept_admin 可切管理员档。
        assert_eq!(
            effective_tier(true, "dept_admin", Some(WorkspaceTier::Admin)),
            WorkspaceTier::Admin
        );
    }

    #[test]
    fn tier_str_round_trip() {
        for tier in WorkspaceTier::ALL {
            assert_eq!(WorkspaceTier::from_str(tier.as_str()), Some(tier));
        }
        assert_eq!(WorkspaceTier::from_str(""), None);
        assert_eq!(WorkspaceTier::from_str("root"), None);
    }
}
