//! Canonical module/version/page-group model.
//!
//! This is the replacement domain model. A module version is a first-class
//! object; language content is a member of that version, and each language
//! member owns exactly one ordered page group. No legacy unit/rendition/version compatibility model is maintained.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use crate::semver::{Increment, SemVer};
use std::path::PathBuf;


// Split into a directory module (converge batch 5, pure move,
// no behaviour change): types / schema / modules / versions /
// pages / merge / index / commits / branch_merge / pending /
// index_read / formalize / trash, plus the test body. The
// public surface is unchanged: everything public is
// re-exported here under its original name.

mod types;
mod schema;
mod modules;
mod versions;
mod pages;
mod organize;
mod merge;
mod paste_module;
pub use paste_module::{paste_cut_module, ModulePasteOutcome, ModulePasteRequest};
mod index;
mod commits;
mod branch_merge;
mod pending;
mod releases;
pub use releases::ReleaseTag;
mod index_read;
mod page_order;
pub use page_order::*;
mod formalize;
mod numbering;
pub use numbering::{NumberOrder, NumberEdit, plan_number_edit};
mod trash;
mod publish_strategy;
mod smart_confirm;
mod backrefs;
mod module_refs;
pub use module_refs::*;
mod translation_links;
mod revisions;
mod strategy_resolution;
mod update_stats;
mod store_impl;

pub use types::*;
pub(crate) use schema::*;
pub use modules::*;
pub use versions::*;
pub use pages::*;
pub use organize::*;
pub use merge::*;
pub use index::*;
pub use commits::*;
pub use branch_merge::*;
pub use pending::*;
pub use index_read::*;
pub use formalize::*;
pub use trash::*;
pub use publish_strategy::*;
pub use smart_confirm::*;
pub use backrefs::*;
pub use translation_links::*;
pub use revisions::*;
pub(crate) use revisions::{
    publish_pending_page_revisions_for_version_tx,
    publish_pending_page_revisions_for_versions_tx, seed_page_revision_baseline,
};
pub use strategy_resolution::*;
pub use update_stats::*;

#[cfg(test)]
mod tests;
