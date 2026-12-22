//! qimu-core — the shared core library of the 启幕 PPT manager.
//!
//! All product logic lives here exactly once (spec §2/§4.4): the desktop
//! GUI, the CLI and the server are frontends over this library, which is
//! what makes full CLI/API parity — and therefore full AI takeover —
//! possible.

pub mod assemble;
pub mod auth;
pub mod blob;
pub mod blob_s3;
pub mod canon_presentation;
pub mod control;
pub mod frozen_manifest;
pub mod governance;
pub mod health;
pub mod import;
pub mod langdetect;
pub mod manifest;
pub mod module_model;
pub mod numcheck;
pub mod page_ref_ops;
pub mod param_impact;
pub mod personalize;
pub mod pptx;
pub mod proc;
pub mod propose;
pub mod section_link;
pub mod semver;
pub mod store;
pub mod store_backup;
pub mod store_files;
pub mod store_gc;
pub mod store_media;
pub mod store_misc;
pub mod store_names;
pub mod store_notify;
pub mod store_org;
pub mod store_org_source;
pub mod store_org_follow;
pub mod store_org_cache;
pub mod store_params;
pub mod store_show;
pub mod store_stats;
pub mod store_update_stats;
pub mod store_units;
#[cfg(test)]
mod test_fixtures;
pub mod text;
pub mod transfer;
pub mod translate;
pub mod visit_check;

pub use semver::{Increment, SemVer};

/// Deployment override for client diagnostics, public update checks and
/// server usage reports. Organization-local operations remain available.
pub fn intranet_only() -> bool {
    matches!(std::env::var("QIMU_INTRANET_ONLY").as_deref(), Ok("1" | "true"))
}
