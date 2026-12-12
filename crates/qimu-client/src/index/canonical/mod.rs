//! #20.1.1 索引面的 canonical 数据面（线 E，四阶段客户端迁移）。
//!
//! 读走 canonical resolved 读口（带 language 参数，线 A2），写走
//! canonical commit 口（条目 ID 携带规则见线 O：调用方原样回传
//! 读到的 entry_id）。策略标读存储条目的原 policy（解析读从不
//! 改写 policy）；呈现语言＝全局内容语言偏好（线 L2：本面无私有
//! 呈现语言，工具栏是唯一切换口），切换只换呈现、永不写提交。
//!
//! 交互状态按《页面索引、页面引用操作与剪贴板机制设计规范》
//! （2026-12-06）§三/§五：激活目标与锚点用共享状态层
//! `crate::page_ref_state`（线 S4）的 Target Manager /
//! SeamAnchor / 粘贴计划类型——互斥枚举、逻辑锚点（列表身份
//! ＋前后条目 ID）、§3.5 生命周期方法都在该模块，本面不自建
//! 第二套目标状态。目标与剪贴板的唯一持有者是 App 级
//! `App::page_ref`（线 L4 挂载）：本面从那里取同一份状态。
//! 复制/剪切/粘贴的执行实现在本文件末尾一节（线 L4 接通，
//! 含 §4.5 的（模块，版本）粘贴——用户裁定 2026-12-06
//! 01:21），UI 调用点全部汇入那三个函数（规范 §8.3）。

use super::*;

use qimu_core::module_model::entry_policy_is_latest;

// Split into a directory module (converge batch 5, pure move,
// no behaviour change): helpers / sections / surface / ops /
// workspace / panels / work_face / faces / lineage_merge /
// seats / actions / pasteboard, plus the test body. Items keep
// their original visibility relative to this module and are
// re-exported to `index` exactly as before (originally-pub(super)
// items spell it pub(in crate::index) from one level deeper).

mod helpers;
mod sections;
mod surface;
mod ops;
mod workspace;
mod panels;
mod work_face;
mod faces;
mod lineage_merge;
mod seats;
mod actions;
mod pasteboard;

pub(super) use helpers::*;
pub(super) use sections::*;
pub(super) use surface::*;
pub(super) use ops::*;
pub(super) use workspace::*;
pub(super) use panels::*;
pub(super) use work_face::*;
pub(super) use faces::*;
pub(super) use lineage_merge::*;
pub(super) use seats::*;
pub(super) use actions::*;
pub(super) use pasteboard::*;

#[cfg(test)]
mod tests;
