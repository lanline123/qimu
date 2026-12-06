//! Content-library storage, split out of `store.rs` along its
//! section banners (structure audit 2026-12-01): units and
//! versions, publish governance, version tags, page bindings
//! and search. Every item is an `impl Store` block; the move
//! is byte-equivalent and no call site changes.
//!
//! Split into a directory module (long-file split S5a): one
//! submodule per domain below, each holding its own
//! `impl Store` block. New domains get their own submodule
//! (or a `store_*` sibling), never a new heap in `mod.rs`.

use crate::auth::{new_id, now_ms};
use crate::pptx::Package;
use crate::semver::SemVer;
use crate::store::*;
use crate::text::{slide_desc, slide_full_text, slide_title};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

// ==================== content library ====================

mod bindings;
mod draft_pages;
mod lang;
mod lang_settings;
mod lifecycle;
mod pages;
mod publish;
mod review;
mod search;
mod units;
mod versions;
mod visibility;

/// The result of `Store::move_pages_to_language`: the target
/// rendition line and the working draft that now holds the
/// pages, whether the source kept its pages (a copy off a
/// published version) or gave them up (a move off a draft /
/// working version), and how many pages landed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LangMoveOutcome {
    pub rendition_id: String,
    pub version_id: String,
    pub copied: bool,
    pub moved: usize,
}

/// The result of `Store::move_version_pages` (deferred cut,
/// stage 1): how many pages moved, and the two version rows
/// between which they moved (the same id twice for a
/// within-version move). The client registers its undo and
/// its summary off this report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MoveReport {
    pub moved: usize,
    pub src_version: String,
    pub dst_version: String,
}
