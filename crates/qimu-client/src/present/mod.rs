//! 放映域：DeckCraft 控制会话（DcMode/DcControl/dc_watch）、放映编排、普通/演示者视图打开路径与讲稿同步。
//!
//! 子模块划分（2026-12-03 拆分，纯搬移、零行为改动）：
//! - `dc` — DeckCraft 控制会话：`DcMode` / `DcControl` / `dc_watch` 与会话方法。
//! - `hosted` — 托管放映编排：待放映稿导出、各视图打开路径与直达放映。
//! - `notes` — 备注槽：各来源备注的构建、备注视图与恢复 / 同步。
//! - `showroom` — showroom 放映 UI：`showroom_present` 与放映槽 UI（`present_ui`）。
//! 新功能落点规矩：新放映入口进 hosted；DeckCraft 协议与会话进 dc；备注相关进 notes；放映槽 UI 进 showroom；不回填 mod.rs。

use super::*;

mod dc;
mod hosted;
mod notes;
mod showroom;
pub(crate) use dc::*;
pub(crate) use hosted::*;
pub(crate) use notes::*;
pub(crate) use showroom::*;

/// Built-in presenter state (prototype playDlg, A28). One deck,
/// flattened to (version_id, page) pairs like the showroom deck
/// view builds them; scripts align with the flattened pages.
pub(super) struct PresentState {
    pub(super) title: String,
    pub(super) pages: Vec<(String, usize)>,
    pub(super) scripts: Vec<String>,
    pub(super) cur: usize,
    pub(super) speaker: bool,
    pub(super) blackout: bool,
    /// Whether the show's right-click context menu stood
    /// open at the last render (recorded by present_ui
    /// from the menu call's return): the overlay stack's
    /// Esc routing reads it so a press with the menu open
    /// closes the menu only, and the show itself exits on
    /// a later Esc — the in-show layering the 2026-12-07
    /// exit ruling sets for both show views (the hosted
    /// guest layers its own Esc the same way).
    pub(super) menu_open: bool,
    pub(super) started: std::time::Instant,
}
