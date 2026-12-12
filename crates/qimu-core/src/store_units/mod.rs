//! Content-library storage domains that survive the old
//! model's retirement (retire batch 5): the page edit-lock
//! lease, the language settings, the review marks and the
//! module visibility derivation. The old unit / rendition /
//! version / page-binding faces that used to live here are
//! gone with their tables; canonical module storage lives
//! in `module_model.rs`. Every item is an `impl Store`
//! block; new domains get their own submodule, never a new
//! heap in `mod.rs`.

use crate::auth::now_ms;
use crate::store::*;
use rusqlite::{params, OptionalExtension};

mod edit_locks;
mod lang_settings;
mod review;
mod visibility;
