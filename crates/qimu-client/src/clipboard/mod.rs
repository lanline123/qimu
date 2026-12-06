//! 剪贴板域：片段存储与缓存加密（cache_key/encrypt_bytes）、复制/粘贴/合并编排。
//!
//! 子模块落点（新功能按域落位，不许把新域塞回任一文件尾部）：
//! - `store`：片段文件与元数据的存取、cache key 与加解密、徽标/清空；内部通道的 take（clip_take）也在此——它读的正是本域的片段存档；
//! - `plan`：粘贴落点、去重计划与分发；
//! - `moves`：页搬移的执行调用（移页/拆分/落墙）；
//! - `source`：复制/剪切源记录、待剪切记录与源侧结算。
//! 外部宿主捕获已迁出本域、安家于 `crate::host_capture`（线 G7）：
//! 它是入口能力而非旧模型本体，产物落 S4 统一剪贴板；本域删除时
//! 不得连带。paste_log（粘贴链诊断日志）随捕获一并迁出，本域经
//! 下方再导出继续共用。
//! 跨域共享的类型与函数放其产生域，经本文件再导出，路径保持 `crate::clipboard::*`。

use super::*;

mod store;
mod plan;
mod source;
mod moves;

pub(super) use store::{clip_fragment_path, clip_meta_path, clip_page_name, load_clip_meta, read_key_file, key_hex, cache_key, encrypt_bytes, decrypt_bytes};
pub(super) use crate::host_capture::{ClipTake, ClipResume, CaptureGate, CLIP_CAPTURE_TIMEOUT, ClipMiss, probe_has_host_slides, paste_log};
pub(super) use plan::{PasteLanding, PasteRoute, fragment_page_fps, fragment_page_ids, DupHit, single_page_fp, paste_page_dup_say, paste_group_dup_say, paste_group_lang, GroupPastePlan, seq_has_run, version_page_ids};
pub(super) use source::{CutSource, PendingCut, ClipCopySource};
