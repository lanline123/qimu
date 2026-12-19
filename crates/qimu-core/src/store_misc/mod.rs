//! Storage domains that belong to no single `store_*` sibling:
//! split out of `store.rs` along its section banners (structure
//! audit 2026-12-01) and out of the old flat `store_misc.rs`
//! into per-domain submodules (long-file split 2026-12-03).
//! Every item is an `impl Store` block; no call site changes.
//!
//! Submodules:
//! - `groups`: custom groups and department reachability.
//! - `products`: products, product folders and materials.
//! - `sharing`: shares, link shares, library and access checks.
//! - `share_recipient_counts`: distinct share-recipient
//!   counts per item and per canonical page (line C1b).
//! - `profile`: profiles, company profile, settings and backup.
//!
//! Landing rule for new storage domains: give the domain its
//! own submodule here (or its own `store_*` sibling) — never
//! pile it into whichever file is nearest. This module stays a
//! thin index; the old misc-bin habit is what filled it up.

mod groups;
mod products;
mod profile;
mod share_recipient_counts;
mod sharing;
pub use share_recipient_counts::{PageShareRecipientCount, ShareRecipientCounts};
pub use products::{
    confined_legacy_material_path, product_cover_image_hash,
    product_material_blob_path,
    product_material_blob_ref, product_material_display_path,
    product_material_is_file_kind, product_photo_cover_ref,
    ProductMaterialIssue,
};
