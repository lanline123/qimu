//! 演示厅域：演示状态与五区墙、演示详情/普通视图、封面与离线缓存。

use super::*;

// Split into a directory module (converge batch 5, pure move,
// no behaviour change): state / helpers / open / normal /
// detail / normal_ui / tiles / body, plus the test body.
// Items that were pub(super) (crate scope from the crate
// root) spell it pub(crate) from one level deeper; the
// public surface is unchanged.

mod state;
mod helpers;
mod open;
mod normal;
mod detail;
mod normal_ui;
mod tiles;
mod body;
mod history;
pub(crate) use history::ReleaseBrowser;

pub(super) use state::*;
pub(super) use helpers::*;

#[cfg(test)]
mod canon_presentation_tests;
