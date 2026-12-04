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

use crate::content_detail::lang_code_of;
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

pub(super) use dispatch::DispatchOutcome;
pub(super) use lease::{claimed_write, lazy_lease_id, EDIT_LOCK_TTL_MS, LAZY_LEASE_TTL_MS};
pub(crate) use deck::{
    build_deck_local, build_deck_local_asof, entries_deck_spec, entry_set_entries,
    entry_set_pages_of, payload_with_names, resolved_entries, resolved_entries_at,
    resolved_entries_at_lang, resolved_entries_pinned, resolved_entries_pinned_present,
    spec_pages_for, unit_json, unit_pages_entries, unit_pages_specs_of, EntrySetPage,
    UnitPagesSpec,
};

#[cfg(test)]
mod tests {
    use super::*;
    use qimu_core::model::{EntryPolicy, IndexEntry};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-local-{tag}-{}-{stamp}",
            std::process::id()
        ))
    }

    /// The merge dialog only ever calls the queue endpoints, so a local
    /// library must answer them itself. These arms used to be missing,
    /// which made every merge in local mode (no server) fail at the
    /// preview step: the dispatcher returned None and the caller fell
    /// through to REST.
    #[test]
    fn local_dispatch_answers_batch_merge_routes() {
        let root = temp_root("batchmerge");
        let local = LocalStore::open(&root).unwrap();
        let index_id = {
            let store = local.store.lock().unwrap();
            let unit = store
                .create_unit(
                    "封面",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "zh-CN",
                    "",
                )
                .unwrap();
            let rend = store
                .get_or_create_rendition(&unit.id, "standard", "zh-CN")
                .unwrap();
            let index = store
                .create_index(
                    "演示",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "company",
                    Vec::new(),
                )
                .unwrap();
            store
                .create_branch(&index.id, "b1", "main", &local.owner.display_name)
                .unwrap();
            store
                .create_commit(
                    &index.id,
                    "b1",
                    &local.owner.display_name,
                    "加封面",
                    vec![IndexEntry {
                        unit_id: qimu_core::model::Id(unit.id.clone()),
                        rendition_id: qimu_core::model::Id(rend.id.clone()),
                        lang: String::new(),
                        policy: EntryPolicy::FollowLatest,
                        locked_semver: None,
                        excerpt_slots: None,
                        provisional: None,
                    }],
                )
                .unwrap();
            index.id
        };

        let preview = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch/preview"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("the batch preview must be served locally, not fall through to REST")
            .expect("batch preview must succeed");
        assert_eq!(preview["steps"].as_array().map(Vec::len), Some(1));
        assert!(preview["clean"].as_bool().unwrap_or(false));
        assert_eq!(preview["blocked_at"], Value::Null);

        let done = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main", "resolutions": {} })),
            )
            .expect("the batch execute must be served locally")
            .expect("batch execute must succeed");
        assert_eq!(done["commits"].as_array().map(Vec::len), Some(1));

        // Queue order survives the round trip: re-running the same queue
        // is a no-op with a reason, not an error.
        let again = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("route stays served")
            .expect("a fully merged queue is a no-op, not a failure");
        assert!(again["commits"].as_array().is_some_and(Vec::is_empty));
        assert_eq!(again["skipped"].as_array().map(Vec::len), Some(1));

        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
