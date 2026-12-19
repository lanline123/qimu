//! 身份模型与入口显隐单源（用户模型 2026-12-20，我方新增）。
//!
//! 一个账号两个身份：
//! - 纯本地身份永远存在，管本地自有库，永不被角色显隐
//!   隐藏；未登录即此身份。本地身份下组织内容按普通
//!   成员口径（未登录看不到组织内容，零服务器访问）。
//! - 管理员身份仅当账号是组织某层级管理员（dept_admin /
//!   super）时可显式切换进入，只能管理对应层级及以下
//!   内容；非管理员无此入口。管理入口只在管理员身份下
//!   出现。界面明示当前身份（工具栏身份签 + 首页切换器）。
//!
//! 本模块是身份判读的唯一源：各面只读 `App::identity` /
//! `App::shows_advanced`，不再各写角色串比较。销售/内容
//! 维护档位（role_workspace）只是本地身份下的呈现简化，
//! 不参与显隐判读；其管理员档与本模块的管理员身份是
//! 同一个切换动作（见 home 切换器）。
//!
//! 铁律：
//! - 不删任何入口：隐藏只是按身份不渲染，入口代码与
//!   动作全保留，切回对应身份即恢复。
//! - 底栏与工具栏按钮全集不动：显隐只针对管理类入口
//!   （审核/治理分区、演示厅审核面板）；工具栏「发起
//!   合并」是本地库操作，恒显。
//! - 本地库操作（版本转正/改号/语言组/保持最新/各类
//!   合并）恒显：它们作用于本地自有库，任何身份、任何
//!   角色、未登录都不隐藏。组织内容改动先落本地副本
//!   （既有模型），不存在直接改组织原件的本地面入口，
//!   故这两类不设组织面变体。
//! - 判读 fail-closed：已登录但角色串未知按普通成员读，
//!   无管理员身份入口；存档的管理员身份在降权/登出后
//!   自动夹回本地身份，不残留越权呈现。

use super::*;

/// 当前身份。管理员身份的层级由账号角色决定
/// （dept_admin 管本部门及以下，super 管全组织），
/// 身份本身不另存层级。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Identity {
    /// 纯本地身份：永远存在，未登录即此身份。
    Local,
    /// 管理员身份：显式切换进入，管理入口在此出现。
    Admin,
}

impl Identity {
    pub(crate) fn is_admin(self) -> bool {
        matches!(self, Identity::Admin)
    }

    /// 界面明示文案（工具栏身份签与首页切换器共用，
    /// 一处措辞）。管理员身份带层级，让用户看清自己
    /// 在以哪一层管理员的身份操作。
    pub(crate) fn label(self, role: &str) -> &'static str {
        match self {
            Identity::Local => "本地身份",
            Identity::Admin => match role {
                "super" => "管理员身份 · 超级管理员",
                "dept_admin" => "管理员身份 · 部门管理员",
                // 有效管理员身份只可能来自管理员账号，
                // 此分支不可达；仍给明示文案不留空。
                _ => "管理员身份",
            },
        }
    }
}

/// 账号是否有资格进入管理员身份：实名登录且角色为
/// 某层级管理员。非管理员（含未登录、未登录、普通成员、
/// 未知角色串）无切换入口。
pub(crate) fn admin_capable(signed_in: bool, role: &str) -> bool {
    signed_in && matches!(role, "super" | "dept_admin")
}

/// 生效身份（纯判读，可测）：存档的显式切换只在账号
/// 仍有管理员资格时成立；降权、登出、换账号后自动
/// 夹回本地身份。无存档（从未切换）恒为本地身份——
/// 管理员账号登录也不自动进入管理员身份，必须显式
/// 切换。
pub(crate) fn effective_identity(
    signed_in: bool,
    role: &str,
    stored_admin: bool,
) -> Identity {
    if stored_admin && admin_capable(signed_in, role) {
        Identity::Admin
    } else {
        Identity::Local
    }
}

/// 入口类别：本地库操作两类恒显；管理入口三类只在
/// 管理员身份下按层级显（治理分部门级与超级级两档，
/// 与设置分区既有权限边界一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdvancedEntry {
    /// 本地模块版本管理：转正、移动改号、保持最新、
    /// 语言组增删。作用于本地自有库，恒显。
    ModuleVersion,
    /// 本地合并发起：分支/模块/版本/页面合并（取消已
    /// 武装的合并是逃生口，同样恒显）。恒显，与工具栏
    /// 「发起合并」同一口径。
    BranchMerge,
    /// 管理入口：审核（审批队列及其动作）。
    Review,
    /// 管理入口：部门级治理（组织管理、内容组与授权）。
    Governance,
    /// 管理入口：超级级治理（高级功能与备份、企业订阅、
    /// 对象存储、公司公共资料）。
    GovernanceSuper,
}

impl AdvancedEntry {
    /// 是否管理类入口（显隐只针对这类；其余恒显）。
    pub(crate) fn is_management(self) -> bool {
        matches!(
            self,
            AdvancedEntry::Review
                | AdvancedEntry::Governance
                | AdvancedEntry::GovernanceSuper
        )
    }
}

/// 显隐矩阵本体（纯判读，可测）：身份 + 账号角色 →
/// 某类入口是否渲染。本地库操作不看身份与角色；
/// 管理入口先看身份（本地身份一律不显，管理员账号
/// 未切换也一样），再看层级（部门管理员不显超级级）。
pub(crate) fn entry_visible(
    identity: Identity,
    role: &str,
    entry: AdvancedEntry,
) -> bool {
    if !entry.is_management() {
        return true;
    }
    if !identity.is_admin() {
        return false;
    }
    match entry {
        AdvancedEntry::Review | AdvancedEntry::Governance => {
            matches!(role, "super" | "dept_admin")
        }
        AdvancedEntry::GovernanceSuper => role == "super",
        AdvancedEntry::ModuleVersion | AdvancedEntry::BranchMerge => true,
    }
}

/// 会话事实 → 入口是否渲染（设置分区等无 App 上下文
/// 的调用方用）：先由存档切换算生效身份，再走矩阵。
pub(crate) fn advanced_entry_visible(
    signed_in: bool,
    role: &str,
    stored_admin: bool,
    entry: AdvancedEntry,
) -> bool {
    entry_visible(
        effective_identity(signed_in, role, stored_admin),
        role,
        entry,
    )
}

/// client-settings 中显式切换的存档键。
pub(crate) const IDENTITY_MODE_KEY: &str = "identity_mode";

impl App {
    /// 存档的显式切换是否为管理员身份。
    pub(crate) fn stored_admin_identity(&self) -> bool {
        client_settings()[IDENTITY_MODE_KEY].as_str() == Some("admin")
    }

    /// 当前生效身份（全站唯一判读点）。
    pub(crate) fn identity(&self) -> Identity {
        effective_identity(
            self.user.is_some(),
            &self.role(),
            self.stored_admin_identity(),
        )
    }

    pub(crate) fn in_admin_identity(&self) -> bool {
        self.identity().is_admin()
    }

    /// 是否显示身份切换入口：仅管理员账号。非管理员
    /// 界面不出现任何切换座位（不是置灰，是没有）。
    pub(crate) fn can_switch_identity(&self) -> bool {
        admin_capable(self.user.is_some(), &self.role())
    }

    /// 显式切换身份并记住。切到管理员身份只对管理员
    /// 账号生效（无资格时存档也会被 effective_identity
    /// 夹回，此处直接不写，免留假存档）。
    pub(crate) fn set_identity(&mut self, admin: bool) {
        if admin && !self.can_switch_identity() {
            return;
        }
        save_client_settings(json!({
            IDENTITY_MODE_KEY: if admin { "admin" } else { "local" }
        }));
    }

    /// 当前身份下某类入口是否渲染。各面接线只读这一处。
    pub(crate) fn shows_advanced(&self, entry: AdvancedEntry) -> bool {
        entry_visible(self.identity(), &self.role(), entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL_OPS: [AdvancedEntry; 2] = [
        AdvancedEntry::ModuleVersion,
        AdvancedEntry::BranchMerge,
    ];
    const MANAGEMENT: [AdvancedEntry; 3] = [
        AdvancedEntry::Review,
        AdvancedEntry::Governance,
        AdvancedEntry::GovernanceSuper,
    ];
    const ALL: [AdvancedEntry; 5] = [
        AdvancedEntry::ModuleVersion,
        AdvancedEntry::BranchMerge,
        AdvancedEntry::Review,
        AdvancedEntry::Governance,
        AdvancedEntry::GovernanceSuper,
    ];

    #[test]
    fn local_library_ops_never_hidden() {
        // 本地自有库操作恒显：未登录、普通成员、管理员
        // 账号的本地身份、管理员身份、未知角色、假存档，
        // 任何组合都不隐藏（缺陷 1 回归：成员本地版本
        // 转正/改号/语言组/合并曾被角色矩阵误隐）。
        for signed_in in [false, true] {
            for role in ["", "member", "dept_admin", "super", "bogus"] {
                for stored_admin in [false, true] {
                    for entry in LOCAL_OPS {
                        assert!(
                            advanced_entry_visible(
                                signed_in, role, stored_admin, entry
                            ),
                            "{signed_in} {role} {stored_admin} {entry:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn management_entries_only_in_admin_identity() {
        // 管理员账号未显式切换（本地身份）：管理入口
        // 不显，组织内容按普通成员口径。
        for role in ["dept_admin", "super"] {
            for entry in MANAGEMENT {
                assert!(
                    !advanced_entry_visible(true, role, false, entry),
                    "{role} {entry:?}"
                );
            }
        }
        // 显式切入管理员身份后按层级显：部门管理员不显
        // 超级级治理，超级管理员全显。
        for entry in MANAGEMENT {
            let dept_want = entry != AdvancedEntry::GovernanceSuper;
            assert_eq!(
                advanced_entry_visible(true, "dept_admin", true, entry),
                dept_want,
                "dept_admin {entry:?}"
            );
            assert!(
                advanced_entry_visible(true, "super", true, entry),
                "super {entry:?}"
            );
        }
        // 切回本地身份管理入口再隐，入口从未被删。
        for entry in MANAGEMENT {
            assert!(!advanced_entry_visible(true, "super", false, entry));
        }
    }

    #[test]
    fn non_admin_has_no_admin_identity() {
        // 非管理员无切换入口资格；即便存档残留 admin
        // （降权/换账号/手改设置），生效身份夹回本地，
        // 管理入口不显。
        for (signed_in, role) in [
            (false, ""),
            (false, "super"),
            (true, "member"),
            (true, ""),
            (true, "bogus"),
            (true, "SUPER"),
            (true, "admin"),
            (true, "sales"),
        ] {
            assert!(!admin_capable(signed_in, role), "{signed_in} {role}");
            assert_eq!(
                effective_identity(signed_in, role, true),
                Identity::Local,
                "{signed_in} {role}"
            );
            for entry in MANAGEMENT {
                assert!(
                    !advanced_entry_visible(signed_in, role, true, entry),
                    "{signed_in} {role} {entry:?}"
                );
            }
        }
        // 管理员账号有资格；未登录的角色残值不算。
        assert!(admin_capable(true, "dept_admin"));
        assert!(admin_capable(true, "super"));
    }

    #[test]
    fn admin_identity_requires_explicit_switch() {
        // 登录不自动进管理员身份：无存档恒本地身份，
        // 管理员账号也一样；显式切换后才生效。
        for role in ["dept_admin", "super"] {
            assert_eq!(
                effective_identity(true, role, false),
                Identity::Local,
                "{role}"
            );
            assert_eq!(
                effective_identity(true, role, true),
                Identity::Admin,
                "{role}"
            );
        }
        // 未登录即纯本地身份，存档不改变。
        assert_eq!(effective_identity(false, "", true), Identity::Local);
        assert_eq!(effective_identity(false, "", false), Identity::Local);
    }

    #[test]
    fn current_identity_is_always_labelled() {
        // 界面明示：两种身份都有非空文案，管理员身份
        // 带层级，本地身份文案不随角色变（普通成员与
        // 未切换的管理员看到的都是本地身份）。
        assert_eq!(Identity::Local.label(""), "本地身份");
        assert_eq!(Identity::Local.label("member"), "本地身份");
        assert_eq!(Identity::Local.label("super"), "本地身份");
        assert_eq!(
            Identity::Admin.label("dept_admin"),
            "管理员身份 · 部门管理员"
        );
        assert_eq!(
            Identity::Admin.label("super"),
            "管理员身份 · 超级管理员"
        );
        for identity in [Identity::Local, Identity::Admin] {
            for role in ["", "member", "dept_admin", "super"] {
                assert!(!identity.label(role).is_empty());
            }
        }
    }

    #[test]
    fn visibility_matrix_is_single_source_over_all_entries() {
        // 全矩阵抽查：本地身份下只有本地操作显；超级
        // 管理员身份下全显；部门管理员身份下除超级级
        // 治理外全显。
        for entry in ALL {
            assert_eq!(
                advanced_entry_visible(true, "super", false, entry),
                !entry.is_management(),
                "local identity {entry:?}"
            );
            assert!(advanced_entry_visible(true, "super", true, entry));
            assert_eq!(
                advanced_entry_visible(true, "dept_admin", true, entry),
                entry != AdvancedEntry::GovernanceSuper,
                "dept admin identity {entry:?}"
            );
        }
    }
}
