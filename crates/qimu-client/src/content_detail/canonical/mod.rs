use super::*;

use crate::page_history::{RefOpRecord, PAGE_REF_HISTORY};
// ----------------------------------------------------------------
use crate::page_ref_state::{
    ClipItem, ClipOp, ListId, PasteOutcome, PasteTargetPlan, WorkspaceKind,
};
use qimu_core::module_model::PageReferenceSnapshot;
use std::collections::HashMap;
// #31 canonical face (phase-4 line D): when the opened unit is
// a canonical module, the whole detail body renders from the
// CanonicalUnit snapshot below and EVERY read/write goes
// through the canonical local-dispatcher routes
// (/v1/modules, /v1/module-versions, /v1/module-pages). The
// old-model detail payload, rendition rows and page bindings
// are never loaded for such a frame — the old paths stay in
// the tree for the other faces until phase 6 removes them.
//
// Model recap (handover + rulings 2026-12-05/06): a version
// is one object (stable id; the number is a business label),
// each version owns one page group per language, languages
// are not bound to each other, pages are global shared
// entities reached through references (ordering and the
// reference count live on the reference side), drafts are
// independent and multiple, formalizing asks the three-tier
// increment, moving a formal renumbers through the same
// dialog while merging never asks, deletion goes to the
// recycle bin and restore may renumber on collision.
// ----------------------------------------------------------------


// Split into a directory module (converge batch 5, pure move,
// no behaviour change): types / helpers / load / act /
// ref_wiring / ref_ops / drill / body, plus the test body.
// Items keep their original visibility relative to this
// module and are re-exported to `content_detail` exactly as
// before.

mod types;
mod helpers;
mod load;
mod act;
mod ref_wiring;
mod ref_ops;
mod drill;
mod body;

pub(crate) use types::*;
pub(crate) use helpers::*;
pub(crate) use load::*;
pub(crate) use act::*;
pub(crate) use ref_wiring::*;
pub(crate) use ref_ops::*;
pub(crate) use drill::*;
pub(crate) use body::*;

#[cfg(test)]
mod tests;
