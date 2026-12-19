//! 高级入口按角色显隐（B/C 细拆线 C，我方新增）。
//!
//! 兄线（角色推导＋销售首页）未落地时，本模块是显隐判读的
//! 独立单源：只读会话既有事实（是否实名登录＋组织角色串），
//! 不新造角色、不改数据。兄线落地后，其推导结果只需喂给
//! `EntryRole::from_session` 这一处，矩阵与各入口接线不动。
//!
//! 铁律（本线口径）：
//! - 不删任何入口：隐藏只是按角色不渲染，入口代码与动作
//!   全保留，切回管理员（或未登录的本地主人）即全显。
//! - 底栏与工具栏全集不动：本模块的判读永不用于底栏/
//!   工具栏座位（工具栏「发起合并」等照常全显）。
//! - 未登录＝本地主人：单机免登录完整使用，本地库是自己的，
//!   高级入口全显；匿名连接同理（组织面入口另有登录门）。
//! - 判读 fail-closed：已登录但角色串未知按普通成员读，
//!   绝不误显管理员入口（与 core `OrgRole::parse` 同口径）。

use super::*;

/// 四类高级入口（治理分部门级与超级级两档，与设置分区
/// 既有权限边界一致：部门管理员管本部门、公司级全局
/// 配置只归超级管理员）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdvancedEntry {
    /// 模块版本管理操作：转正、移动改号、保持最新、
    /// 语言组增删（版本卡本身与「使用/在用」是基本
    /// 使用，不在此列，成员照常可见可点）。
    ModuleVersion,
    /// 分支/模块/版本/页面合并的发起入口（取消已武装
    /// 的合并是逃生口，不在此列，恒显）。
    BranchMerge,
    /// 审核：审批队列及其动作。
    Review,
    /// 部门级治理：组织管理、内容组与授权。
    Governance,
    /// 超级级治理：高级功能与备份、企业订阅、对象
    /// 存储、公司公共资料。
    GovernanceSuper,
}

/// 显隐判读用的角色档。不是新角色体系：只是把会话
/// 事实（未登录/超级管理员/部门管理员/普通成员）
/// 收敛成一个判读点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryRole {
    /// 未实名登录：本地库的主人，全显。
    LocalOwner,
    Super,
    DeptAdmin,
    /// 普通成员（销售档）：高级入口全隐，基本使用不动。
    Member,
}

impl EntryRole {
    pub(crate) fn from_session(signed_in: bool, role: &str) -> EntryRole {
        if !signed_in {
            return EntryRole::LocalOwner;
        }
        match role {
            "super" => EntryRole::Super,
            "dept_admin" => EntryRole::DeptAdmin,
            _ => EntryRole::Member,
        }
    }

    /// 显隐矩阵本体：一处判读，全站入口共用。
    pub(crate) fn shows(&self, entry: AdvancedEntry) -> bool {
        match self {
            // 本地主人与超级管理员：全显（切回管理员全显）。
            EntryRole::LocalOwner | EntryRole::Super => true,
            // 部门管理员：版本/合并/审核/部门治理显，
            // 公司级治理隐（既有边界，不扩权）。
            EntryRole::DeptAdmin => entry != AdvancedEntry::GovernanceSuper,
            // 普通成员：四类高级入口全隐。
            EntryRole::Member => false,
        }
    }
}

/// 纯判读（可测）：会话事实 → 某类高级入口是否渲染。
pub(crate) fn advanced_entry_visible(
    signed_in: bool,
    role: &str,
    entry: AdvancedEntry,
) -> bool {
    EntryRole::from_session(signed_in, role).shows(entry)
}

impl App {
    /// 当前会话下某类高级入口是否渲染。各面接线只读
    /// 这一处，不再各写角色串比较。
    pub(crate) fn shows_advanced(&self, entry: AdvancedEntry) -> bool {
        advanced_entry_visible(self.user.is_some(), &self.role(), entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [AdvancedEntry; 5] = [
        AdvancedEntry::ModuleVersion,
        AdvancedEntry::BranchMerge,
        AdvancedEntry::Review,
        AdvancedEntry::Governance,
        AdvancedEntry::GovernanceSuper,
    ];

    #[test]
    fn local_owner_and_super_see_everything() {
        // 未登录（本地主人，含匿名连接的本地面）全显，
        // 角色串此时无意义、不得误隐。
        for role in ["", "member", "dept_admin", "super", "bogus"] {
            for entry in ALL {
                assert!(advanced_entry_visible(false, role, entry), "{role} {entry:?}");
            }
        }
        // 切回管理员全显。
        for entry in ALL {
            assert!(advanced_entry_visible(true, "super", entry), "{entry:?}");
        }
    }

    #[test]
    fn dept_admin_sees_all_but_super_governance() {
        for entry in ALL {
            let want = entry != AdvancedEntry::GovernanceSuper;
            assert_eq!(
                advanced_entry_visible(true, "dept_admin", entry),
                want,
                "{entry:?}"
            );
        }
    }

    #[test]
    fn member_hides_all_advanced_entries() {
        for entry in ALL {
            assert!(!advanced_entry_visible(true, "member", entry), "{entry:?}");
        }
    }

    #[test]
    fn unknown_signed_in_role_fails_closed_to_member() {
        for role in ["", "bogus", "SUPER", "admin", "sales"] {
            for entry in ALL {
                assert!(!advanced_entry_visible(true, role, entry), "{role} {entry:?}");
            }
        }
    }

    #[test]
    fn role_switch_restores_full_visibility() {
        // 同一入口随角色切换即时显隐：成员隐 → 管理员显
        // → 成员再隐，入口从未被删。
        for entry in ALL {
            assert!(!advanced_entry_visible(true, "member", entry));
            assert!(advanced_entry_visible(true, "super", entry));
            assert!(advanced_entry_visible(false, "member", entry));
            assert!(!advanced_entry_visible(true, "member", entry));
        }
    }
}
