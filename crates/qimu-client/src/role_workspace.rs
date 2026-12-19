//! 角色工作区档位（B/C 批 C 入口简化，我方新增，2026-12-19；
//! 2026-12-20 按身份模型收敛）：销售 / 内容维护 / 管理员
//! 三档只是首页呈现简化，不是第二套角色判读。身份判读
//! 单源在 role_visibility：纯本地身份永远存在、本地库
//! 操作恒显、管理入口只在管理员身份下出现。
//!
//! 收敛口径：
//! - 销售 / 内容维护是本地身份下的两种呈现（销售首页
//!   简化 vs 内容卡片齐全），任何账号（含未登录）可切，
//!   不影响任何入口显隐——本地功能两档全可用。
//! - 管理员档即管理员身份：只有管理员账号有此档位座位
//!   （非管理员界面不出现），切入/切出与身份切换是同一
//!   个显式动作（home 切换器同时写 identity_mode）。
//!   未切入管理员身份时，管理员档存档夹回内容维护，
//!   不残留越权呈现；档位本身不喂显隐矩阵，显隐只读
//!   身份（缺陷 2 的两套判读由此合一）。
//! - 不删除、不禁用任何现有入口：工具栏、底栏、侧栏与
//!   各面内部入口三档原样保留。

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

/// 推导默认档：管理员身份 → 管理员档；本地身份下
/// 管理员账号默认内容维护（本地内容卡片齐全），其余
/// （未登录/普通成员）默认销售。推导只决定首页
/// 呈现，不决定显隐。
pub(super) fn derived_tier(
    signed_in: bool,
    role: &str,
    admin_identity: bool,
) -> WorkspaceTier {
    if admin_identity {
        return WorkspaceTier::Admin;
    }
    if signed_in && matches!(role, "super" | "dept_admin") {
        WorkspaceTier::Content
    } else {
        WorkspaceTier::Sales
    }
}

/// 手动切换的上限：管理员档即管理员身份，未切入时
/// 上限为内容维护（本地呈现人人可切）；切入管理员
/// 身份后上限为管理员档。非管理员永远到不了管理员
/// 档——其切换座位根本不渲染（home 切换器），此处
/// 夹回是存档残留的兜底。
pub(super) fn tier_ceiling(admin_identity: bool) -> WorkspaceTier {
    if admin_identity {
        WorkspaceTier::Admin
    } else {
        WorkspaceTier::Content
    }
}

/// 生效档：手动存档优先（夹回上限），无存档用推导档。
/// 管理员身份下恒为管理员档（身份明示优先于呈现
/// 存档：切入管理员身份即以管理员面貌呈现，切回本地
/// 身份恢复存档的销售/内容维护呈现）。
pub(super) fn effective_tier(
    signed_in: bool,
    role: &str,
    manual: Option<WorkspaceTier>,
    admin_identity: bool,
) -> WorkspaceTier {
    if admin_identity {
        return WorkspaceTier::Admin;
    }
    match manual {
        Some(tier) => tier.min(tier_ceiling(admin_identity)),
        None => derived_tier(signed_in, role, admin_identity),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivation_follows_identity_not_role_alone() {
        // 本地身份：未登录/member 销售档；管理员账号未
        // 切入管理员身份默认内容维护（不再自动管理员
        // 档——管理员面貌必须显式切换）。
        assert_eq!(
            derived_tier(false, "member", false),
            WorkspaceTier::Sales
        );
        assert_eq!(
            derived_tier(false, "super", false),
            WorkspaceTier::Sales
        );
        assert_eq!(derived_tier(true, "member", false), WorkspaceTier::Sales);
        assert_eq!(
            derived_tier(true, "dept_admin", false),
            WorkspaceTier::Content
        );
        assert_eq!(
            derived_tier(true, "super", false),
            WorkspaceTier::Content
        );
        assert_eq!(
            derived_tier(true, "whatever", false),
            WorkspaceTier::Sales
        );
        // 管理员身份：恒管理员档，与层级无关。
        assert_eq!(
            derived_tier(true, "dept_admin", true),
            WorkspaceTier::Admin
        );
        assert_eq!(derived_tier(true, "super", true), WorkspaceTier::Admin);
    }

    #[test]
    fn manual_override_remembered_and_clamped() {
        // 无存档 = 推导档；管理员身份下恒管理员档，
        // 呈现存档不盖过身份明示。
        assert_eq!(
            effective_tier(true, "super", None, false),
            WorkspaceTier::Content
        );
        assert_eq!(
            effective_tier(true, "super", Some(WorkspaceTier::Sales), true),
            WorkspaceTier::Admin
        );
        // 手动切简记住，不被推导覆盖（本地身份呈现）。
        assert_eq!(
            effective_tier(true, "super", Some(WorkspaceTier::Sales), false),
            WorkspaceTier::Sales
        );
        // 本地能力不依赖账号：未登录/member 可切内容维护。
        assert_eq!(
            effective_tier(false, "", Some(WorkspaceTier::Content), false),
            WorkspaceTier::Content
        );
        assert_eq!(
            effective_tier(true, "member", Some(WorkspaceTier::Content), false),
            WorkspaceTier::Content
        );
        // 管理员档存档在本地身份一律夹回内容维护：
        // member/未登录无此座位，管理员账号未切身份
        // 也不残留管理员呈现（缺陷 2 回归：档位不再
        // 独立于身份判读）。
        for (signed_in, role) in
            [(true, "member"), (false, ""), (true, "dept_admin"), (true, "super")]
        {
            assert_eq!(
                effective_tier(
                    signed_in,
                    role,
                    Some(WorkspaceTier::Admin),
                    false
                ),
                WorkspaceTier::Content,
                "{signed_in} {role}"
            );
        }
        // 切回本地身份恢复存档呈现。
        assert_eq!(
            effective_tier(true, "super", Some(WorkspaceTier::Content), false),
            WorkspaceTier::Content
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
