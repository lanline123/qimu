//! #105 大图预览（Light）域：模块详情的大图预览与语言绑定面。
//!
//! 子模块落点（新功能按域落位，不许把新域塞回任一文件尾部）：
//! - `state`：LightState 家族类型、打开入口、绑定数据与语言模块派生；
//! - `views`：整块 Deck 视图壳（缩略/备注分发）与开关生命周期；
//! - `notes`：备注视图本体与讲稿保存/提交；
//! - `stage`：大图舞台的全分辨率页渲染；
//! - `light_ui`：#105 主渲染本体与编辑器入口。
//! 跨域共享的类型与函数放其产生域，经本文件再导出，路径保持 `crate::content_light::*`。

use super::*;

// ----------------------------------------------------------------
// #101 模块详情 — Light 大图预览簇 (#406 / 105). Split from
// content_detail.rs (structure audit §4): LightPage / LightCtx /
// LightState, the light open/save methods, the light stage UI,
// and the in-page deck views (31.2 缩略 / 31.3 备注 forms) that
// render a unit version inside the detail page.
// ----------------------------------------------------------------

mod state;
mod notes;
mod views;
mod stage;
mod light_ui;

pub(super) use state::{LightPage, LightCtx, light_pages_of, LightState, LangModule, PlusPending, BindCut, BindCardHit};
pub(crate) use state::obj_name_resolved;
