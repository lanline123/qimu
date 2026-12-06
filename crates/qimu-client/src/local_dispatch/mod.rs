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

use crate::unit_text::lang_code_of;
use crate::local_store::{values_of, LocalStore};
use crate::tr;
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store::{EditLockRec, FolderDeleteMode, Store, TrashRec, UserRec};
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
    build_deck_local, build_deck_local_asof, entries_deck_spec, entry_set_entries,
    entry_set_pages_of, payload_with_names, resolved_entries,
    spec_pages_for, unit_json, unit_pages_entries, unit_pages_specs_of, EntrySetPage,
    UnitPagesSpec,
};
