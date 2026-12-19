//! The working-data dispatch face of `LocalStore`: the
//! router that serves the working-data REST paths from the
//! local library in-process, plus its route helpers (split
//! from `local_store.rs`; the methods below are the same
//! `impl LocalStore` block, continued).
//!
//! Split into a directory module (long-file split S5a): the
//! lease/edit-lock machinery lives in `lease`, the route
//! dispatcher in `dispatch`, the JSON payload helpers in
//! `payload`, and the deck/entry-set builders in `deck`.
//! New code lands in the submodule of its domain, not here.
//! (`deck` now holds only payload helpers and the personal-
//! binding seat; its legacy deck builders retired in batch 5.)

use crate::unit_text::lang_code_of;
use crate::local_store::{values_of, LocalStore};
use crate::tr;
use qimu_core::pptx::Package;
use qimu_core::store::{EditLockRec, FolderDeleteMode, Store, UserRec};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod deck;
mod dispatch;
mod lease;
mod payload;
mod module_model;

pub(super) use dispatch::DispatchOutcome;
pub(super) use lease::{claimed_write, lazy_lease_id, EDIT_LOCK_TTL_MS};
pub(crate) use deck::{
    missing_placeholders, payload_with_name_map, payload_with_names, personal_values,
};
