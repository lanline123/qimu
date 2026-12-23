//! The local library owned by the client process itself
//! (local-first P0–P4, design §6.2/§7).
//!
//! The client's working data lives in a `qimu_core::store::Store`
//! opened in-process at the local library root — the same Store
//! implementation and the same on-disk format as a server's data
//! root (`qimu.db` + `files/`), so a library previously served by
//! the bundled standalone server is taken over with zero
//! migration. Standalone use needs no server process at all
//! (P4): the client never spawns one, and organization servers
//! are an added layer reached over REST when the user connects
//! one — never the foundation the local library stands on.
//!
//! Scope: the store handle, the library-root resolution, the
//! seeded machine owner + default group, and the JSON adapter
//! layer that feeds the UI the same `Value` shapes the REST list
//! endpoints return. The `dispatch` router below serves the
//! working-data REST paths (import / units / indexes / folders /
//! trash / search / page editing / attachments / exports / index
//! graphs) from this library, so working data is written here,
//! in-process; organization surfaces fall through to REST.

use qimu_core::manifest::{Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store::{FolderRec, Store, UserRec};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Mutex;

pub use crate::library_discovery::{
    LibraryOrigin, PendingRelocate, bootstrap_path,
    library_dir, library_resolution, probe_library, read_bootstrap,
    standard_library_dir, take_relocate_notice, update_bootstrap, write_bootstrap,
};
use crate::local_dispatch::{payload_with_name_map, personal_values};
use crate::tr;
use qimu_core::module_model::entry_policy_is_latest;

/// Serialize a record list into the `Vec<Value>` shape the UI consumes
/// (the REST list endpoints serialize the same core records).
pub(crate) fn values_of<T: serde::Serialize>(recs: Vec<T>) -> Vec<Value> {
    serde_json::to_value(recs)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// The folder listing payload with per-language names
/// attached (perf line P7): one batched `object_names_maps`
/// query for the whole tree instead of one query per folder
/// under the store lock — the shape both `list_folders` and
/// the frame thread's `try_snapshot` serve.
fn folders_payload(store: &Store) -> Vec<Value> {
    let Ok(fs) = store.list_folders() else {
        return Vec::new();
    };
    let ids: Vec<String> = fs.iter().map(|f| f.id.clone()).collect();
    let names = store.object_names_maps("folder", &ids).unwrap_or_default();
    fs.iter()
        .map(|f| {
            payload_with_name_map(
                names.get(&f.id),
                serde_json::to_value(f).unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// Where captured PPTX bytes came from, for image-quality
/// routing. Organization/server bytes must never be planned
/// against this library's lineage or derivative registry:
/// showroom decks route to the server quality leg, and
/// captured canonical bytes use a no-register plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportBytesOrigin {
    Local,
    Organization,
}

/// The only export tiers (user ruling 2026-12-20): original,
/// 220 PPI and 150 PPI. A persisted or wire 96/custom value is
/// rejected explicitly, never silently mapped to a nearby tier.
#[allow(unreachable_patterns)]
pub(crate) fn ensure_export_quality_allowed(
    quality: qimu_core::store_media::ExportImageQuality,
) -> Result<(), String> {
    use qimu_core::store_media::ExportImageQuality::*;
    match quality {
        Original | Ppi220 | Ppi150 => Ok(()),
        _ => Err(
            qimu_core::store_media::IMAGE_QUALITY_REJECTED_MESSAGE.to_string(),
        ),
    }
}

/// The in-process local library: one core Store, its seeded machine
/// owner and the default group local content belongs to.
pub struct LocalStore {
    pub(crate) store: Mutex<Store>,
    /// The machine owner seeded into the library (core's standalone
    /// owner). Data preparation only — no account UI is involved.
    pub owner: UserRec,
    /// The 「本机」 default group created on first open.
    pub default_group_id: String,
    /// The library root this store was opened at.
    pub root: PathBuf,
    /// This process's own file in the root's instance registry
    /// (`qimu-instances/`, multi-open §4.0): a pure "who has this
    /// library open" listing, removed on Drop. It gates nothing —
    /// any number of clients may register and open the library.
    registry_path: PathBuf,
    /// Review-mark read cache (perf batch 2026-12-12):
    /// (change stamp, version marks, container marks) as
    /// last read by the card faces. Every wall card paints
    /// its 人工复核 chip from a mark lookup, so the
    /// uncached form paid a store lock + primary-key query
    /// per card per frame. Keyed on the change stamp, the
    /// cache cannot outlive a mark write (the toggle is a
    /// committed write like any other and moves the
    /// stamp), so a flip still shows the same frame the
    /// wall next paints.
    mark_cache: Mutex<Option<(
        (u64, i64),
        std::collections::HashMap<String, Option<String>>,
        std::collections::HashMap<(String, String), Option<String>>,
    )>>,
}

/// The pid-file reader and liveness probe live in
/// `qimu_core::proc` (shared with the CLI's local face; audit L2);
/// re-exported here so the existing `crate::local_store::…` call
/// sites keep working unchanged.
pub(crate) use qimu_core::proc::{pid_alive, read_lock_pid};
/// Register this process in the library root's instance
/// registry (multi-open §4.0) and prune registrations whose
/// holders are provably gone. The implementation lives in
/// `qimu_core::proc` (line I-6: one registration implementation
/// shared by every local face — the CLI local face registers
/// through the same function since its exclusive
/// `qimu-local.lock` was retired); see there for the full
/// contract (information only, never gates the open; a leftover
/// lock file from an older build is inert residue and is
/// deliberately not deleted).
fn register_instance(root: &std::path::Path) -> PathBuf {
    qimu_core::proc::register_instance(root)
}

/// The preferred live home of a page entity, projected
/// from the canonical reference graph for the
/// duplicate-message jump (see `LocalStore::page_home`).
pub enum PageHome {
    Wall {
        module_id: String,
        folder_id: Option<String>,
    },
    ModuleVersion {
        module_id: String,
        version_id: String,
        working: bool,
    },
}

/// How long `assemble_version_deck`'s locked-read fallback
/// waits for the connection Mutex before giving up (106 open
/// bounding, 2026-12-02): the fallback used to wait on
/// `lock()` with no deadline, so a wedged holder pinned the
/// editor-open worker — and the «正在打开» face — forever.
/// The wait is now try_lock polling against this deadline;
/// expiry returns an error naming the read-only open's own
/// failure, so the rescue path survives (a machine whose
/// read-only open deterministically fails can still open
/// the editor) while the wait itself is capped well under
/// the frame loop's 15s editor-open timeout, letting this
/// specific error reach the user first.
const ASSEMBLE_LOCK_FALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Disk budget for the rendered-thumbnail cache under
/// `<root>/thumbs/deckcraft-v2` (render-fix 2026-12-03):
/// 512 MB — the same order as the retired temporary
/// deck cache's budget, spent on the same kind of
/// re-derivable render output. The cache is content-keyed,
/// so nothing under it is precious: an evicted page simply
/// re-renders on its next view.
const THUMB_DISK_CAP_BYTES: u64 = 512 << 20;

/// Minimum interval between thumbnail-cache sweeps (see
/// `sweep_thumb_disk_cache`): the walk stats every cached
/// file, so it runs at most this often per process no
/// matter how many renders ask.
const THUMB_SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(300);

/// The store Mutex guard `lock_timed` hands out (perf line
/// P7): derefs to the `Store` exactly like the raw
/// `MutexGuard`, and on drop logs the hold duration when it
/// crosses 50ms and the perf log is on — the evidence seat
/// for "who held the local library lock through heavy work".
/// Dropping it early (the assemble paths' snapshot segment)
/// is the release point the log measures.
pub(crate) struct TimedStoreGuard<'a> {
    guard: std::sync::MutexGuard<'a, Store>,
    what: Option<String>,
    acquired: std::time::Instant,
}

impl std::ops::Deref for TimedStoreGuard<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.guard
    }
}

impl std::ops::DerefMut for TimedStoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.guard
    }
}

impl Drop for TimedStoreGuard<'_> {
    fn drop(&mut self) {
        if let Some(what) = &self.what {
            let held = self.acquired.elapsed().as_millis();
            if held > 50 {
                crate::perf_log(&format!("lock_hold {what} {held}ms"));
            }
        }
    }
}

impl LocalStore {
    /// The store's change stamp for wall read caches (perf
    /// batch 2026-12-12), or None while another thread holds
    /// the store lock (a background import mid-write): the
    /// frame thread never queues behind that lock for a
    /// cache check — a contended stamp reads as "unknown",
    /// and the caller serves its standing cache (or the
    /// uncached read, when it holds none) for that frame.
    pub fn change_stamp(&self) -> Option<(u64, i64)> {
        self.store.try_lock().ok().map(|store| store.change_stamp())
    }

    /// Open the local library (P4: unconditional — the local face
    /// is the client's own capability, not a gray rollout). The
    /// failure reason rides along so the settings page can show
    /// it instead of only logging to stderr (P0 fix: a lock-held
    /// failure used to surface only as "see the console log").
    /// On failure the client keeps running — organization
    /// connections still work — with the local face unavailable
    /// and the reason on display.
    pub fn open_library() -> (Option<LocalStore>, Option<String>) {
        let root = library_dir();
        match Self::open(&root) {
            Ok(s) => (Some(s), None),
            Err(e) => {
                // Q8：GUI 无控制台，原文进常开日志；用户面
                // 由启动弹窗 + 设置页说明（main.rs）。
                crate::startup_log(&format!(
                    "本地库打开失败（{}）：{e}",
                    root.display()
                ));
                (None, Some(e))
            }
        }
    }

    pub fn open(root: &std::path::Path) -> Result<LocalStore, String> {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        // Instance registry (multi-open §4.0): the P0 advisory
        // lock that let only one client process own a library
        // root is retired — several clients may open and edit
        // one library at once (user ruling 2026-12-02; the data
        // layer was always built for it, see Store::open's
        // concurrency posture). What remains is a registry of
        // who has the library open, kept for diagnosis and for
        // the coordination built on top of it (the edit-lock
        // leases); it never refuses an open.
        let registry_path = register_instance(root);
        let opened = (|| -> Result<LocalStore, String> {
            let store = Store::open(root)?;
            if store.user_count()? == 0 {
                // First run on a fresh library: seed exactly like a
                // fresh standalone server would. The seed password is
                // a random token that is never displayed or used by
                // any sign-in flow — this is in-process data
                // preparation, not a login (design §3.3).
                store.ensure_seed(&qimu_core::auth::new_token())?;
            }
            let owner = store.seed_owner()?;
            // Default group 「本机」 with the owner holding every
            // capability on it; idempotent across restarts — and
            // across simultaneous first opens (multi-open §4.4):
            // the ensure_* faces check-and-create inside BEGIN
            // IMMEDIATE, so two clients racing a fresh library
            // land on ONE group with one grant set.
            let default_group = store.ensure_group_by_name("本机")?;
            for cap in ["view", "use", "publish", "manage"] {
                store.ensure_grant(&default_group.id, "user", &owner.id, cap)?;
            }
            Ok(LocalStore {
                store: Mutex::new(store),
                owner,
                default_group_id: default_group.id,
                root: root.to_path_buf(),
                registry_path: registry_path.clone(),
                mark_cache: Mutex::new(None),
            })
        })();
        if opened.is_err() {
            let _ = std::fs::remove_file(&registry_path);
        }
        opened
    }

    /// Phase-1 measurement M1 (design §4.1): the store Mutex is
    /// the client's single serialization point — time the wait
    /// at the measured acquisition sites (the four list methods,
    /// index_detail, and the dispatch heavy arms) and log waits
    /// over 5ms to the perf log. Zero cost when QIMU_PERF_LOG is
    /// off beyond the Instant read itself.
    ///
    /// Perf line P7 adds the HOLD side: the returned guard
    /// times how long the lock is actually held and logs
    /// `lock_hold <what> <ms>ms` over 50ms on drop, so a
    /// real-device perf log names the holder, not only the
    /// waiter it stalled. The label is only allocated when
    /// the perf log is on.
    pub(crate) fn lock_timed(&self, what: &str) -> TimedStoreGuard<'_> {
        let t = std::time::Instant::now();
        let guard = self.store.lock().unwrap();
        let waited = t.elapsed().as_millis();
        if waited > 5 {
            crate::perf_log(&format!("lock_wait {what} {waited}ms"));
        }
        TimedStoreGuard {
            guard,
            what: if crate::perf_enabled() {
                Some(what.to_string())
            } else {
                None
            },
            acquired: std::time::Instant::now(),
        }
    }

    /// GET /v1/folders shape: bare folder records.
    pub fn list_folders(&self) -> Vec<Value> {
        let store = self.lock_timed("list_folders");
        folders_payload(&store)
    }

    /// Folder sync (user ruling 2026-11-25): copy the server
    /// folders the user picked in the sync dialog into the local
    /// library. Id-based reconciliation lives in the core store
    /// (existing ids are skipped, never overwritten); returns how
    /// many folders were newly inserted.
    pub fn sync_server_folders(&self, folders: &[FolderRec]) -> usize {
        let store = self.lock_timed("sync_server_folders");
        store.sync_server_folders(folders).unwrap_or(0)
    }

    /// GET /v1/groups shape: bare group records (the local owner is
    /// the seeded super user, so no visibility filtering applies).
    pub fn list_groups(&self) -> Vec<Value> {
        let store = self.lock_timed("list_groups");
        store.list_groups().map(values_of).unwrap_or_default()
    }


    /// GET /v1/showroom shape for THIS library's own showroom
    /// rows (the local showroom surface): rows the bundled-server
    /// era wrote into this library's showroom table (reference
    /// submissions and approval landings against what was then a
    /// server data root), invisible to every client list until
    /// now — `refresh_local` never read the table and the local
    /// dispatch owned no showroom route. The server handler's
    /// shaping is mirrored field for field: bare record and
    /// `submitted_by_id` alongside the display name, so the
    /// deck face consumes these items exactly like
    /// organization items. All states are returned (this is the
    /// owner's own library; the state field drives the card's
    /// status label, and the trash overlay in `list_showroom`
    /// already hides trashed rows).
    ///
    /// `present` names the caller's global content-language
    /// preference head (wall language-follow fix point 3):
    /// it steers the canonical entries' presentation below,
    /// the same read the server list handler's `lang`
    /// parameter drives.
    pub fn list_local_showroom(&self, present: Option<&str>) -> Vec<Value> {
        let store = self.store.lock().unwrap();
        let items = store.list_showroom(None).unwrap_or_default();
        // Resolve against the visible originals so trash and restore apply
        // to all shortcuts without creating any additional showroom rows.
        let originals: std::collections::HashMap<_, _> =
            items.iter().map(|item| (item.id.as_str(), item)).collect();
        let shortcuts: Vec<_> = store.release_shortcuts().unwrap_or_default().into_iter()
            .filter_map(|(show, release, commit)| {
                let mut item = (*originals.get(show.as_str())?).clone();
                item.id = format!("{show}@{release}");
                item.canon_index_id = Some(release);
                item.canon_commit_id = Some(commit);
                Some(item)
            }).collect();
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        // Perf line P7: per-language names for the whole list
        // in one batched query, not one per item.
        let releases = store.local_release_labels().unwrap_or_default();
        let item_ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let name_maps = store
            .object_names_maps("showroom", &item_ids)
            .unwrap_or_default();
        items
            .into_iter()
            .chain(shortcuts)
            .map(|item| {
                let mut value = serde_json::to_value(&item).unwrap_or(Value::Null);
                let source = if let Some((show, release)) = item.id.split_once('@') {
                    value["showroom_id"] = json!(show);
                    value["release_id"] = json!(release);
                    value["release_shortcut"] = json!(true);
                    show
                } else {
                    &item.id
                };
                value = payload_with_name_map(name_maps.get(source), value);
                value["submitted_by_id"] = json!(item.submitted_by.clone());
                if let Some(name) = submitter_names.get(&item.submitted_by) {
                    value["submitted_by"] = json!(name);
                }
                // Canonical anchor (line SR1-a/SR1-b): the
                // server list handler's mirror — a
                // canon-anchored row presents through the
                // index's pin board + unified resolution
                // chain under the same `canon_entries` key,
                // in the caller's presented language when one
                // was named. Legacy rows carry no such key.
                if let Some(canon_index_id) = &item.canon_index_id {
                    if let Some((number, label)) = releases.get(canon_index_id) {
                        value["release_number"] = json!(number);
                        value["release_tag"] = json!(label);
                    }
                    if let Ok(canon_entries) = store.read_showroom_canon_entries(
                        canon_index_id,
                        item.canon_commit_id.as_deref(),
                        present,
                    ) {
                        // The wall card's cover slot, validated
                        // against the first entry's resolved
                        // page count here where the store is in
                        // hand; the wall reads it through the
                        // precomputed id map, never a row scan.
                        value["cover_page"] = json!(canon_entries.first()
                            .filter(|entry| entry.entry_json.contains("page_order") || entry.entry_json.contains("single_page"))
                            .map(|entry| qimu_core::module_model::entry_cover_slot(
                                &entry.entry_json,
                                store.list_module_pages(&entry.version_id, &entry.language)
                                    .map(|pages| pages.len()).unwrap_or(0)))
                            .unwrap_or(0));
                        value["canon_entries"] = json!(canon_entries);
                    }
                }
                value
            })
            .collect()
    }

    /// The canonical presentation of one canon-anchored
    /// showroom item at ONE requested language (line SR1-e):
    /// core's `read_showroom_canon_entries` — the pin board
    /// through the unified resolution chain, literally the
    /// read the #20.1.3 published face serves — serialized
    /// into the `canon_entries` shape the list payload
    /// carries. This is the deck face's language-switch
    /// channel for canonical items: a switch re-reads the
    /// presentation at the target language here instead of
    /// asking the legacy lang-resolve chain for counterpart
    /// versions (the language spec retires that chain as a
    /// resolution basis). `None` when this library does not
    /// hold the index at all — the caller keeps the switch
    /// disabled, the same honest gate the legacy probe
    /// applied to organization decks.
    pub fn showroom_canon_entries_at(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        lang: &str,
    ) -> Option<Vec<Value>> {
        let store = self.store.lock().unwrap();
        if store.get_module_index(index_id).ok().flatten().is_none()
            && store.local_release_title(index_id, commit_id).ok().flatten().is_none()
        {
            return None;
        }
        let entries = store
            .read_showroom_canon_entries(index_id, commit_id, Some(lang))
            .ok()?;
        Some(values_of(entries))
    }

    /// The languages a canon-anchored showroom item's
    /// presentation can actually land in (line SR1-e): the
    /// canonical counterpart of the legacy probe's
    /// `available_langs` harvest. The union runs over the
    /// anchored entry set — the pin board when one stands,
    /// else the anchored commit's stored entries,
    /// mirroring the presentation read's own preference —
    /// in discovery order. What one entry contributes
    /// follows the read that will present it: a
    /// follow-latest entry re-resolves per language
    /// across its module's active formal versions, so it
    /// offers every language they carry — on the
    /// unpinned commit read, and on the pin board too
    /// while the publish strategy is the default
    /// 始终最新 tier, whose surface read follows the
    /// latest formal version per language (the board row
    /// itself is never rewritten). A fixed entry, and
    /// every pin under 跟随审核版 / 完全冻结 (those tiers
    /// stand on the board's frozen identities — a version
    /// is a multi-language bundle), offers only its
    /// resolved version's own group languages. `None`
    /// when this library does not hold the index (the
    /// probe stays unanswered, as the legacy probe's did
    /// for organization decks).
    pub fn showroom_canon_languages(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
    ) -> Option<Vec<String>> {
        let store = self.store.lock().unwrap();
        if store.get_module_index(index_id).ok().flatten().is_none()
            && store.local_release_title(index_id, commit_id).ok().flatten().is_none()
        {
            return None;
        }
        // (stored version id, follow-latest?) per anchored
        // entry position. A follow-latest pin scans its
        // module only under the default 始终最新 tier —
        // the same condition under which the surface read
        // re-resolves it per language; under 跟随审核版 /
        // 完全冻结 the board's frozen identity stands and
        // the pin contributes like a fixed one.
        let mut slots: Vec<(String, bool)> = Vec::new();
        if let Ok(Some(board)) = store.list_module_index_pins(index_id) {
            let follow_latest = store
                .get_module_index_publish_strategy(index_id)
                .unwrap_or_default()
                == qimu_core::module_model::PublishStrategy::Latest;
            for pin in &board.pins {
                slots.push((
                    pin.version_id.clone(),
                    follow_latest && entry_policy_is_latest(&pin.policy_json),
                ));
            }
        } else if let Some(cid) = commit_id {
            if let Ok(entries) = store.read_module_index_entries(cid) {
                for entry in &entries {
                    slots.push((
                        entry.version_id.clone(),
                        entry_policy_is_latest(&entry.policy_json),
                    ));
                }
            }
        }
        let mut langs: Vec<String> = Vec::new();
        let mut push_lang = |raw: &str| {
            let code = raw.trim().to_ascii_lowercase();
            if !code.is_empty() && !langs.contains(&code) {
                langs.push(code);
            }
        };
        for (version_id, latest) in &slots {
            if *latest {
                let module_id = store
                    .get_module_version(version_id)
                    .ok()
                    .flatten()
                    .map(|v| v.module_id);
                let Some(module_id) = module_id else { continue };
                let Ok(versions) = store.list_module_versions(&module_id) else {
                    continue;
                };
                for version in versions.iter().filter(|v| {
                    v.kind == qimu_core::module_model::VersionKind::Formal && v.trashed_ms.is_none()
                }) {
                    if let Ok(contents) = store.list_module_languages(&version.id) {
                        for content in &contents {
                            push_lang(&content.language);
                        }
                    }
                }
            } else if let Ok(Some(version)) = store.get_resolved_module_version(version_id) {
                if let Ok(contents) = store.list_module_languages(&version.id) {
                    for content in &contents {
                        push_lang(&content.language);
                    }
                }
            }
        }
        Some(langs)
    }

    /// Single-row locality probe: does THIS library's
    /// showroom table hold this id? The same fact the local
    /// dispatcher's ownership arms decide on (Store::
    /// get_showroom, itself a find over the same
    /// list_showroom), exposed so the client's locality
    /// criterion (org_copy.rs's `showroom_is_local`) can read
    /// the store itself instead of trusting the in-memory
    /// list alone — the list is a cache of this answer, never
    /// the only witness.
    pub fn has_local_showroom(&self, id: &str) -> bool {
        let store = self.store.lock().unwrap();
        matches!(store.get_showroom(id), Ok(Some(_)))
    }

    /// Duplicate classification for the message center
    /// (paste dedup, user rulings 2026-12-02; canonical
    /// rebuild retire batch 5): the preferred live home of
    /// one page entity — `Wall` when a module's in-use
    /// version holds it (the #30 wall activates that
    /// module), `ModuleVersion` when only a not-in-use
    /// version or a draft does (the #31 dive activates that
    /// version card). A page whose only containers are
    /// trashed versions classifies as no home at all: from
    /// the user's side it does not exist. Preference order:
    /// an in-use-version home first, then the newest formal
    /// version, then a draft.
    pub fn page_home(&self, page_id: &str) -> Option<PageHome> {
        let store = self.store.lock().unwrap();
        let mut versions: Vec<_> = store
            .get_module_versions_for_page(page_id)
            .ok()?
            .into_iter()
            .filter(|v| v.trashed_ms.is_none())
            .collect();
        if versions.is_empty() {
            return None;
        }
        // In-use homes first.
        for v in &versions {
            if let Ok(Some(in_use)) = store.latest_active_formal_module_version(&v.module_id) {
                if in_use.id == v.id {
                    let folder_id = store
                        .get_module_record(&v.module_id)
                        .ok()
                        .flatten()
                        .map(|m| m.folder_id)
                        .filter(|f| !f.is_empty());
                    return Some(PageHome::Wall {
                        module_id: v.module_id.clone(),
                        folder_id,
                    });
                }
            }
        }
        versions.sort_by_key(|v| {
            (
                v.kind == qimu_core::module_model::VersionKind::Draft,
                std::cmp::Reverse(v.created_ms),
            )
        });
        let v = versions.into_iter().next()?;
        Some(PageHome::ModuleVersion {
            module_id: v.module_id,
            working: v.kind == qimu_core::module_model::VersionKind::Draft,
            version_id: v.id,
        })
    }

    /// The canonical-born local copy (line SR3-a): a showroom
    /// item anchored on a canonical module index in THIS
    /// library — the org-copy materialization's auto-index —
    /// with the index's pin board frozen over its head commit
    /// (the SR1-a anchor shape, minted locally; no legacy
    /// index or pins are written). Returns the created row in
    /// exactly the shape `list_local_showroom` feeds the wall.
    pub fn save_canonical_showroom_copy(
        &self,
        title: &str,
        intro: &str,
        index_id: &str,
    ) -> Result<Value, String> {
        let item_id = {
            let mut store = self.store.lock().unwrap();
            let head = store
                .get_module_index_branch_head(index_id, "main")?
                .ok_or_else(|| "副本索引缺少提交".to_string())?;
            let rec = store.insert_showroom_canonical(
                title,
                intro,
                index_id,
                &head,
                &self.owner.id,
                "live",
                None,
                qimu_core::store::SCOPE_ORG_PUBLIC,
            )?;
            store.set_module_index_pins(index_id, &head)?;
            rec.id
        };
        self.list_local_showroom(None)
            .into_iter()
            .find(|v| v.get("id").and_then(|x| x.as_str()) == Some(item_id.as_str()))
            .ok_or_else(|| "副本已保存，但在本地演示列表中未找到".to_string())
    }

    /// Land a clipboard fragment's pages in THIS library as
    /// canonical content (line SR1-d): shared page entities
    /// (fingerprint-reused where the library already holds a
    /// page) plus their references in a fresh module formal
    /// version's single language group (born formal since
    /// line XS, ruling 2026-12-07) — the canonical
    /// counterpart of
    /// the legacy paste's per-page block publish. The landing
    /// itself is core's (`Store::land_paste_fragment`, one
    /// transaction); this wrapper names the library's default
    /// group as the host module's group.
    pub fn land_paste_fragment(
        &self,
        name: &str,
        bytes: &[u8],
        language: Option<&str>,
    ) -> Result<qimu_core::import::PasteFragmentLanding, String> {
        let mut store = self.store.lock().unwrap();
        store.land_paste_fragment(&self.default_group_id, name, bytes, language)
    }

    /// The fetch bundle of a presentation THIS library
    /// holds (line VP): the format-2 manifest + page bytes
    /// a landing consumes — the local counterpart of the
    /// server channel's fetch door, in the same shape.
    pub fn canon_fetch_of_item(
        &self,
        item_id: &str,
        language: Option<&str>,
    ) -> Result<
        (
            qimu_core::store::CanonSubmissionManifest,
            Vec<(String, Vec<u8>)>,
        ),
        String,
    > {
        let store = self.store.lock().unwrap();
        let item = store
            .get_showroom(item_id)?
            .ok_or_else(|| "本地库中没有这份演示".to_string())?;
        let index_id = item
            .canon_index_id
            .clone()
            .ok_or_else(|| "该演示不是新版索引发布，没有新版演示对象".to_string())?;
        store.build_canon_presentation_fetch(
            &index_id,
            item.canon_commit_id.as_deref(),
            language,
        )
    }

    /// The submission package of a module index THIS library
    /// holds (line XM1, core builder line XM0): the format-2
    /// manifest + page bytes — every language group of every
    /// resolved version — assembled from the index and its
    /// frozen commit (the pin board first — a named commit
    /// never overrides a standing board, user ruling
    /// 2026-12-21 — else the caller's commit, else the
    /// main-branch head: core's standing freeze choice).
    /// The client sends the package to the
    /// server's submission door; building it writes nothing,
    /// here or anywhere.
    pub fn build_module_index_submission_package(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
    ) -> Result<
        (
            qimu_core::store::CanonSubmissionManifest,
            Vec<(String, Vec<u8>)>,
        ),
        String,
    > {
        let store = self.store.lock().unwrap();
        store.build_module_index_submission_package(index_id, commit_id)
    }

    /// The submission package of ONE module THIS library
    /// holds (line YH, core builder in canon_presentation):
    /// the format-2 manifest + page bytes of one formal
    /// version carried whole — the module's standing
    /// resolution when `version_id` is None (the #30 wall's
    /// seat), else exactly the named version (the #31
    /// face's seat) — as a one-entry package whose entry is
    /// frozen on the carried version. Building writes
    /// nothing, here or anywhere; the client sends the
    /// package to the server's submission door.
    pub fn build_module_submission_package(
        &self,
        module_id: &str,
        version_id: Option<&str>,
    ) -> Result<
        (
            qimu_core::store::CanonSubmissionManifest,
            Vec<(String, Vec<u8>)>,
        ),
        String,
    > {
        let store = self.store.lock().unwrap();
        store.build_module_submission_package(module_id, version_id)
    }

    /// The single page-set form of the module package
    /// (line C): only the named language group travels.
    /// The submission dialog's page-set selector is the
    /// intended caller; core refuses a group the version
    /// does not carry.
    pub fn build_module_submission_package_language(
        &self,
        module_id: &str,
        version_id: Option<&str>,
        language: Option<&str>,
    ) -> Result<
        (
            qimu_core::store::CanonSubmissionManifest,
            Vec<(String, Vec<u8>)>,
        ),
        String,
    > {
        let store = self.store.lock().unwrap();
        store.build_module_submission_package_language(module_id, version_id, language)
    }

    /// Language groups for the dialog's single page-set
    /// selector (user model 2026-12-20).
    pub fn submission_page_set_languages(
        &self,
        module_id: &str,
        version_id: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let store = self.store.lock().unwrap();
        store.submission_page_set_languages(module_id, version_id)
    }

    /// Record the pending cache conversion of a just-sent
    /// submission (line C): approval converts the local
    /// versions the package carried into read-only cache
    /// of the landed server versions. Best-effort at the
    /// send seat — a recording failure must not un-send a
    /// submission the server already holds.
    pub fn record_org_cache_pending(
        &self,
        submission_id: &str,
        manifest: &qimu_core::store::CanonSubmissionManifest,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.record_org_cache_pending(submission_id, manifest)
    }

    /// Apply one of my submissions' verdict to the pending
    /// conversions (line C): landed converts, rejected /
    /// expired drops. Other states change nothing.
    pub fn apply_org_cache_verdict(
        &self,
        submission_id: &str,
        state: &str,
        landed_index_id: &str,
        landed_showroom_id: &str,
    ) -> Result<qimu_core::store_org_cache::OrgCacheConversion, String> {
        let store = self.store.lock().unwrap();
        match state {
            "landed" => store.convert_org_cache_submission(
                submission_id,
                landed_index_id,
                landed_showroom_id,
            ),
            "rejected" | "expired" => {
                store.drop_org_cache_pending(submission_id)?;
                Ok(Default::default())
            }
            _ => Ok(Default::default()),
        }
    }

    /// Whether a local version is server-version cache
    /// (read-only; editing starts from a draft).
    pub fn is_org_cache_version(&self, version_id: &str) -> bool {
        self.store
            .lock()
            .map(|store| store.is_org_cache_version(version_id).unwrap_or(false))
            .unwrap_or(false)
    }

    /// Create the editable draft of a cache version (same
    /// module, independent pages — line C).
    pub fn create_draft_from_org_cache(
        &self,
        version_id: &str,
    ) -> Result<qimu_core::module_model::ModuleVersion, String> {
        let mut store = self.store.lock().unwrap();
        store.create_draft_from_org_cache(version_id)
    }

    /// Publish the selected commit by reference. Each branch retains a
    /// single local showroom item and a history of shared releases.
    pub fn fix_index_as_local_presentation(
        &self, index_id: &str, branch: &str, history: Option<&str>, published: bool,
    ) -> Result<Value, String> {
        let (item_id, published_tag, presenting_tag) = {
            let mut store = self.store.lock().unwrap();
            // Attribution follows the branch the user is
            // standing on, not the branch that created the
            // commit: a forked branch whose head is still
            // the shared commit publishes into ITS OWN
            // local showroom (publish_local_release allows
            // head == commit across branches), instead of
            // silently landing in the source branch's.
            let selected = if published {
                let pins = store.list_module_index_pins(index_id)?.ok_or_else(|| tr("尚未发布").to_string())?;
                store.get_module_index_commit(&pins.commit_id)?.ok_or("发布提交不存在")?;
                pins.commit_id
            } else if let Some(commit_id) = history {
                store.get_module_index_commit(commit_id)?.ok_or("历史提交不存在")?;
                commit_id.to_string()
            } else {
                store.get_module_index_branch_head(index_id, branch)?
                    .ok_or_else(|| tr("当前分支还没有已保存的版本").to_string())?
            };
            let (playable,missing)=store.playable_entries(store.read_module_index_entries_resolved(&selected)?)?;
            if playable.is_empty(){return Err(tr("没有可发布的模块").into())}
            let confirmed=if missing.is_empty(){false}else{
                drop(store);
                let result=rfd::MessageDialog::new().set_title(tr("发布到本机演示"))
                    .set_description(craft_i18n::fmt(tr("以下模块不可用，将保留占位，放映时跳过：{names}。继续发布？"),&[("names",&missing.join("、"))]))
                    .set_buttons(rfd::MessageButtons::OkCancel).show();
                if result!=rfd::MessageDialogResult::Ok{return Err(tr("已取消发布").into())}
                store=self.store.lock().unwrap();
                let (_,now)=store.playable_entries(store.read_module_index_entries_resolved(&selected)?)?;
                if now!=missing{return Err(tr("缺失模块已变化，请重新发布").into())}
                true
            };
            let item_id=store.publish_local_release_checked(index_id,branch,&selected,&self.owner.id,confirmed)?;
            // The showroom anchor presents the default
            // release when one is set, else the numerically
            // greatest; re-publishing an old version does
            // not move what the show presents either way.
            // The receipt must name both tags or the
            // success message implies the old version just
            // became the presentation — and the presenting
            // tag is the anchor's, not the history head's,
            // which differ once a default version stands.
            let published_tag = store
                .release_tag_for(index_id, branch, &selected)?
                .map(|t| t.tag)
                .unwrap_or_default();
            let anchor = store
                .get_showroom(&item_id)?
                .and_then(|item| item.canon_index_id);
            let presenting_tag = store
                .showroom_release_history(&item_id)?
                .into_iter()
                .find(|t| Some(&t.id) == anchor.as_ref())
                .map(|t| t.tag)
                .unwrap_or_default();
            (item_id, published_tag, presenting_tag)
        };
        let mut row = self.list_local_showroom(None).into_iter()
            .find(|v| v["id"].as_str() == Some(item_id.as_str()))
            .ok_or_else(|| "本地演示列表未找到已发布的演示".to_string())?;
        row["published_tag"] = json!(published_tag);
        row["presenting_tag"] = json!(presenting_tag);
        Ok(row)
    }

    /// Whether THIS library holds the named canonical index
    /// (line YH): the toolbar's presentation 投稿 seat reads
    /// it to tell a locally held deck (whose anchored index
    /// can be packaged in-process) from an organization deck
    /// this machine does not hold.
    pub fn holds_module_index(&self, index_id: &str) -> bool {
        if index_id.is_empty() {
            return false;
        }
        let store = self.store.lock().unwrap();
        matches!(store.get_module_index(index_id), Ok(Some(_)))
            || store.has_local_release(index_id).unwrap_or(false)
    }

    /// Land a fetched presentation bundle into THIS
    /// library (line VP): the relay model's landing for
    /// received presentations — core mints fresh local
    /// canonical stock (modules, formal versions carrying
    /// the resolved numbers, an index committing the
    /// entries as carried) in the library's default group,
    /// authored by the library's owner. The landed copy is
    /// local stock from birth: it is edited and re-published
    /// from here, never written back to its source.
    pub fn land_canon_presentation(
        &self,
        manifest: &qimu_core::store::CanonSubmissionManifest,
        files: &std::collections::HashMap<String, Vec<u8>>,
    ) -> Result<qimu_core::canon_presentation::CanonLanding, String> {
        let store = self.store.lock().unwrap();
        store.land_canon_presentation(
            manifest,
            files,
            &self.default_group_id,
            &self.owner.display_name,
        )
    }

    /// Copy a canonical presentation THIS library holds into
    /// a new local deck (line VZ, VG item 11): core clones
    /// the item's anchored entry sequence by reference into
    /// a fresh index (same modules / versions / page
    /// entities, fresh entry IDs, policies carried), and the
    /// copy stands up as a local showroom item through the
    /// same composition every local copy uses
    /// (`save_canonical_showroom_copy`, pin board frozen over
    /// the new index's head). The copy is named after the
    /// source item with the standing 副本 suffix — the
    /// index carries the same name, so the two stay
    /// traceable to each other. Returns the created row in
    /// exactly the shape `list_local_showroom` feeds the
    /// wall.
    pub fn copy_canonical_presentation(
        &self,
        item_id: &str,
    ) -> Result<Value, String> {
        let (new_index_id, title) = {
            let mut store = self.store.lock().unwrap();
            let item = store
                .get_showroom(item_id)?
                .ok_or_else(|| "本地库中没有这份演示".to_string())?;
            let index_id = item.canon_index_id.clone().ok_or_else(|| {
                "该演示不是新版演示，没有可复制的条目序列".to_string()
            })?;
            let title = format!("{} 副本", item.title);
            let (new_index_id, _commit_id) = store.copy_canon_presentation(
                &index_id,
                item.canon_commit_id.as_deref(),
                &title,
                &self.default_group_id,
                &self.owner.display_name,
            )?;
            (new_index_id, title)
        };
        self.save_canonical_showroom_copy(&title, "", &new_index_id)
    }

    /// The page group one landed version language lives in
    /// (line G7): a fragment landing's unified-clipboard
    /// source list is keyed by this group, the same identity
    /// the canonical faces use for the group.
    pub fn paste_fragment_group_id(&self, version_id: &str, language: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        store.page_ref_group_id(version_id, language).ok().flatten()
    }

    /// The one-entry canonical index a paste product stands
    /// on (line SR1-d): a follow-latest entry anchored on
    /// the paste version — the import auto-index's entry
    /// shape. The paste version is born formal (line XS,
    /// ruling 2026-12-07), so the entry resolves to it
    /// directly, exactly like an imported deck's index.
    fn paste_index_id(
        &self,
        module_id: &str,
        version_id: &str,
        language: &str,
        name: &str,
    ) -> Result<String, String> {
        let mut store = self.store.lock().unwrap();
        let index = store.create_module_index_in_group(name, &self.default_group_id, "")?;
        let entry = qimu_core::module_model::ModuleIndexEntry {
            version_id: version_id.to_string(),
            language: language.to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "origin": "paste",
                "module_id": module_id,
                "version_id": version_id,
            })
            .to_string(),
        };
        store.commit_module_index_entries(
            &index.id,
            "main",
            &self.owner.display_name,
            "粘贴新建",
            &[entry],
        )?;
        Ok(index.id)
    }

    /// A wall paste becomes a new local deck (line SR1-d;
    /// paste phase 2 item 2, user ruling 2026-12-01): the
    /// landed fragment's index, presented as a canonical local
    /// showroom item through the same composition the org copy
    /// materializes through (`save_canonical_showroom_copy`) —
    /// the local deck channel's canonical form. No legacy
    /// index, unit or pin is written. Returns the created row
    /// in exactly the shape `list_local_showroom` feeds the
    /// wall.
    pub fn save_pasted_local_deck(
        &self,
        name: &str,
        landing: &qimu_core::import::PasteFragmentLanding,
    ) -> Result<Value, String> {
        let index_id = self.paste_index_id(
            &landing.module_id,
            &landing.version_id,
            &landing.language,
            name,
        )?;
        self.save_canonical_showroom_copy(name, "", &index_id)
    }

    /// The whole-sequence duplicate guard for a wall paste
    /// (line SR1-d): the name of a canonical index in THIS
    /// library whose resolved page sequence is exactly the
    /// fragment's, or None. The deck side of the comparison
    /// is computed in the paste's own terms — every page in
    /// the fragment's single landing language, one block —
    /// through the same pure query the import's duplicate
    /// prompt uses (design V2 §3). Best-effort by data
    /// availability, like the legacy guard it stands beside:
    /// an unreadable fragment has no opinion.
    pub fn paste_duplicate_index_name(
        &self,
        bytes: &[u8],
        language: Option<&str>,
    ) -> Option<String> {
        let package = Package::load(bytes).ok()?;
        let slides = qimu_core::pptx::slides(&package).ok()?;
        if slides.is_empty() {
            return None;
        }
        let language = language
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("zh")
            .to_string();
        let deck_pages: Vec<qimu_core::module_model::DeckSequencePage> = slides
            .iter()
            .map(|slide| qimu_core::module_model::DeckSequencePage {
                fingerprint: slide.fingerprint.clone(),
                language: language.clone(),
                block: 0,
            })
            .collect();
        let store = self.store.lock().unwrap();
        store
            .find_duplicate_index_for_deck(&deck_pages)
            .ok()?
            .matched
            .map(|matched| matched.index_name)
    }

    /// The presented page fingerprints of a canon-anchored
    /// item, in presentation order (line SR1-d): the deck
    /// duplicate guard's view of a canonical deck's working
    /// order, read through the same chain the wall presents.
    /// None when this library does not hold the item's index
    /// at all (an organization deck whose content lives only
    /// on its server) — the guard then has no opinion and the
    /// paste proceeds, the legacy guard's best-effort rule.
    pub fn canon_deck_page_fingerprints(&self, item: &Value) -> Option<Vec<String>> {
        let index_id = item
            .get("canon_index_id")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())?;
        let commit_id = item
            .get("canon_commit_id")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty());
        let store = self.store.lock().unwrap();
        let pres = store.read_canon_presentation(index_id, commit_id, None).ok()?;
        if pres.entries.is_empty() { return None; }
        Some(pres.entries.into_iter().flat_map(|entry| entry.pages)
            .map(|page| page.fingerprint).collect())
    }

    /// The (version, language group, slot) address one page
    /// reference stands at in this library; None when the
    /// reference is not held here (old-tail T1: a
    /// page-reference payload pasting into a deck working
    /// order resolves back to page addresses through this).
    pub fn page_reference_address(
        &self,
        reference_id: &str,
    ) -> Option<(String, String, usize)> {
        let store = self.store.lock().unwrap();
        let (version_id, language, position) =
            store.page_reference_address(reference_id).ok()??;
        usize::try_from(position)
            .ok()
            .map(|slot| (version_id, language, slot))
    }

    /// The canonical save-as of a deck working order (line
    /// SR1-d): materialize an arbitrary page sequence — the
    /// deck wall's working order, addressed as (canonical
    /// version, slot) pairs — as a NEW canonical local deck.
    /// Each address resolves to its page entity in this
    /// library (the version's presented language group: the
    /// caller's hint from the item's canonical entries first,
    /// a version with exactly one language group behind it);
    /// the sequence then becomes references to those SAME
    /// shared entities in a fresh module draft, stood up as a
    /// local deck through the paste index + canonical copy
    /// composition. A deck whose content this library does
    /// not hold fails in the read phase with the reason — the
    /// copy is a local-library object by design, the legacy
    /// composition's rule carried over verbatim.
    pub fn save_canonical_reordered_copy(
        &self,
        title: &str,
        intro: &str,
        pages: &[(String, usize)],
        lang_hints: &[(String, String)],
        group_language: &str,
    ) -> Result<Value, String> {
        if pages.is_empty() {
            return Err("没有可另存的页面".into());
        }
        // Resolve + read (reads only): any failure here
        // leaves the store untouched.
        let mut entity_ids: Vec<String> = Vec::new();
        let mut blocks = Vec::new();
        let mut cursor = 0;
        {
            let store = self.store.lock().unwrap();
            for (version_id, slot) in pages {
                let language = lang_hints
                    .iter()
                    .find(|(v, _)| v == version_id)
                    .map(|(_, l)| l.clone())
                    .or_else(|| {
                        let languages = store.list_module_languages(version_id).ok()?;
                        if languages.len() == 1 {
                            Some(languages[0].language.clone())
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| "页序与内容不一致，请重新打开演示后再试".to_string())?;
                let group = store.list_module_pages(version_id, &language)?;
                let page = group
                    .get(*slot)
                    .ok_or_else(|| "页序与内容不一致，请重新打开演示后再试".to_string())?;
                entity_ids.push(page.id.clone());
                if entity_ids.len() == cursor + 1 {
                    let end = cursor + group.len();
                    if let Some(slice) = pages.get(cursor..end) {
                        let order: Vec<_> = slice.iter().map(|(_, slot)| *slot).collect();
                        if slice.iter().all(|(id, _)| id == version_id)
                            && qimu_core::module_model::valid_page_order(&order, group.len())
                        {
                            let v = store.get_module_version(version_id)?.ok_or("版本不存在")?;
                            blocks.push(qimu_core::module_model::ImportAutoIndexBlock {
                                module_id: v.module_id, version_id: version_id.clone(), language,
                                reused: v.kind == qimu_core::module_model::VersionKind::Formal,
                                page_order: order,
                                single_page: None,
                            });
                            cursor = end;
                        }
                    }
                }
            }
        }
        if cursor == pages.len() {
            let index_id = self.lock_timed("save_reordered_index").create_ordered_copy_index(
                title, &self.owner.display_name, &self.default_group_id, &blocks,
            )?;
            return self.save_canonical_showroom_copy(title, intro, &index_id);
        }
        // Partial selections or pages interleaved across modules cannot
        // be represented as a permutation of whole groups.
        let (module_id, version_id) = {
            let mut store = self.store.lock().unwrap();
            let module = store.create_module_in_group(title, "", &self.default_group_id, "")?;
            let version = store.create_module_version(
                &module.id,
                qimu_core::module_model::VersionKind::Draft,
                None,
            )?;
            for page_id in &entity_ids {
                // `reference_module_page` stamps the
                // reference `manual` itself: the placement
                // was decided by the user's arrangement.
                store.reference_module_page(&version.id, group_language, page_id)?;
            }
            (module.id.clone(), version.id.clone())
        };
        let index_id = self.paste_index_id(&module_id, &version_id, group_language, title)?;
        self.save_canonical_showroom_copy(title, intro, &index_id)
    }

    /// One-lock snapshot of the folders/groups lists (the
    /// same shapes the individual list methods return),
    /// taken with `try_lock`: when the store is busy — an
    /// import worker holding it through a stage — this
    /// returns None instead of queueing behind the lock.
    /// The import `Opened` beat refreshes through here so
    /// the UI thread never parks on the import's lock (see
    /// `App::refresh_opened` in refresh.rs). (Retire batch
    /// 2: the legacy units/indexes lists this snapshot
    /// used to carry are gone; the canonical walls read
    /// their own lists per frame.)
    pub fn try_snapshot(&self) -> Option<(Vec<Value>, Vec<Value>)> {
        let store = self.store.try_lock().ok()?;
        let folders = folders_payload(&store);
        let groups = store.list_groups().map(values_of).unwrap_or_default();
        Some((folders, groups))
    }

    /// One version's review mark source ("machine" /
    /// "manual") straight from core's mark table — the
    /// read the card faces paint the 人工复核 chip from.
    /// One primary-key lookup.
    pub fn review_mark_source(&self, version_id: &str) -> Option<String> {
        // A contended stamp (background writer) falls back
        // to the direct read below, never to a missing chip.
        let stamp = self.change_stamp();
        if let Some(stamp) = stamp {
            if let Ok(cache) = self.mark_cache.lock() {
                if let Some((cached_stamp, versions, _)) = &*cache {
                    if *cached_stamp == stamp {
                        if let Some(hit) = versions.get(version_id) {
                            return hit.clone();
                        }
                    }
                }
            }
        }
        let source = {
            let store = self.store.lock().unwrap();
            store
                .get_review_mark(version_id)
                .ok()
                .flatten()
                .map(|mark| mark.source)
        };
        if let Some(stamp) = stamp {
            if let Ok(mut cache) = self.mark_cache.lock() {
                match &mut *cache {
                    Some((cached_stamp, versions, _)) if *cached_stamp == stamp => {
                        versions.insert(version_id.to_string(), source.clone());
                    }
                    _ => {
                        let mut versions = std::collections::HashMap::new();
                        versions.insert(version_id.to_string(), source.clone());
                        *cache = Some((stamp, versions, std::collections::HashMap::new()));
                    }
                }
            }
        }
        source
    }

    /// One container's own review mark source (index /
    /// deck / product, user ruling 2026-12-12) straight
    /// from core's container mark table — the read the
    /// propagated chip paints from. One primary-key lookup.
    pub fn object_review_mark_source(&self, kind: &str, object_id: &str) -> Option<String> {
        if object_id.is_empty() {
            return None;
        }
        let stamp = self.change_stamp();
        let key = (kind.to_string(), object_id.to_string());
        if let Some(stamp) = stamp {
            if let Ok(cache) = self.mark_cache.lock() {
                if let Some((cached_stamp, _, objects)) = &*cache {
                    if *cached_stamp == stamp {
                        if let Some(hit) = objects.get(&key) {
                            return hit.clone();
                        }
                    }
                }
            }
        }
        let source = {
            let store = self.store.lock().unwrap();
            store
                .get_object_review_mark(kind, object_id)
                .ok()
                .flatten()
                .map(|mark| mark.source)
        };
        if let Some(stamp) = stamp {
            if let Ok(mut cache) = self.mark_cache.lock() {
                match &mut *cache {
                    Some((cached_stamp, _, objects)) if *cached_stamp == stamp => {
                        objects.insert(key, source.clone());
                    }
                    _ => {
                        let mut objects = std::collections::HashMap::new();
                        objects.insert(key, source.clone());
                        *cache = Some((stamp, std::collections::HashMap::new(), objects));
                    }
                }
            }
        }
        source
    }

    /// An attachment's bytes from the local CAS (the read the
    /// server's download handler performs). None when the
    /// attachment is not in this library — the PDF preview's
    /// worker thread then falls back to the server download,
    /// exactly like thumbnails do (T0 pattern).
    pub fn attachment_bytes(&self, att_id: &str) -> Option<Vec<u8>> {
        // Perf line P7: resolve the hash under the lock, read
        // the (content-addressed, immutable) bytes after
        // releasing it.
        let reader = {
            let store = self.store.lock().unwrap();
            let rec = store.get_attachment(att_id).ok()?;
            store.file_reader(&rec.hash).ok()?
        };
        reader.read().ok()
    }

    /// Whether this library may register export derivatives.
    /// A read-only database file (read-only media / a library
    /// opened without write access) forces every quality plan
    /// to reuse-or-encode without registering: a true export
    /// must never open a second read-write connection behind a
    /// read-only store's back.
    pub fn export_registration_allowed(&self) -> bool {
        std::fs::metadata(self.root.join("qimu.db"))
            .map(|meta| !meta.permissions().readonly())
            .unwrap_or(false)
    }

    /// Assemble one showroom item's deck from this library:
    /// a canon-anchored item assembles from its canonical
    /// anchor — the pin board's resolved entries, each
    /// entry's resolved version's page sequence in
    /// reference order, bytes from the canonical content
    /// channel — the same snapshot the server's canonical
    /// export funnel takes, so a local assembly and a
    /// server assembly of the same item cannot disagree.
    /// Speaker scripts are written back into the notes
    /// pages when `include_notes`; personal placeholders
    /// resolve against the company profile + the library
    /// owner's profile (kind "personal", the only kind the
    /// client requests) and a missing value blocks the
    /// export with the server's message; the manifest is
    /// embedded exactly as the server embeds it. Returns
    /// the deck bytes and the deck's page count.
    ///
    /// `None` when the item is not in this library at all
    /// or has no published index.
    pub fn assemble_showroom_deck(
        &self,
        item_id: &str,
        include_notes: bool,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        self.assemble_showroom_in_language(item_id, include_notes, "")
    }

    pub fn assemble_showroom_in_language(
        &self, item_id: &str, include_notes: bool, language: &str,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        self.assemble_showroom_deck_inner(item_id, include_notes, None, false, language, false)
            .map(|result| result.map(|(bytes, pages, _, _, _, _, _)| (bytes, pages)))
    }

    pub fn assemble_showroom_deck_with_quality(
        &self,
        item_id: &str,
        language: &str,
        include_notes: bool,
        image_quality: qimu_core::store_media::ExportImageQuality,
        keep_layouts: bool,
    ) -> Option<Result<(Vec<u8>, i64, usize, Vec<(String, usize)>), String>> {
        if let Err(error) = ensure_export_quality_allowed(image_quality) {
            return Some(Err(error));
        }
        self.assemble_showroom_deck_inner(item_id, include_notes, Some(image_quality), false, language, keep_layouts)
            .map(|result| {
                result.map(|(bytes, pages, degraded, _, _, _, safety)| {
                    (bytes, pages, degraded, safety)
                })
            })
    }

    /// Run the same read/assembly pipeline against a single snapshot,
    /// manifest included, without registering compressed images or
    /// writing a file or ledger row.
    pub fn estimate_showroom_deck(
        &self,
        item_id: &str,
        include_notes: bool,
        image_quality: qimu_core::store_media::ExportImageQuality,
    ) -> Option<Result<qimu_core::store_media::PptxSizeEstimate, String>> {
        self.estimate_showroom_deck_with_bytes(item_id, include_notes, image_quality)
            .map(|result| result.map(|(estimate, _, _, _)| estimate))
    }

    /// The estimate plus the exact final deck bytes it measured and
    /// the library change stamp of the snapshot, so an immediately
    /// following export of the unchanged item can reuse the encoded
    /// bytes instead of encoding every image a second time.
    pub fn estimate_showroom_deck_with_bytes(
        &self,
        item_id: &str,
        include_notes: bool,
        image_quality: qimu_core::store_media::ExportImageQuality,
    ) -> Option<
        Result<
            (
                qimu_core::store_media::PptxSizeEstimate,
                Vec<u8>,
                i64,
                (u64, i64),
            ),
            String,
        >,
    > {
        self.estimate_showroom_in_language(item_id, include_notes, "", image_quality, false)
    }

    pub fn estimate_showroom_in_language(
        &self,
        item_id: &str,
        include_notes: bool,
        language: &str,
        image_quality: qimu_core::store_media::ExportImageQuality,
        keep_layouts: bool,
    ) -> Option<
        Result<
            (
                qimu_core::store_media::PptxSizeEstimate,
                Vec<u8>,
                i64,
                (u64, i64),
            ),
            String,
        >,
    > {
        if let Err(error) = ensure_export_quality_allowed(image_quality) {
            return Some(Err(error));
        }
        self.assemble_showroom_deck_inner(item_id, include_notes, Some(image_quality), true, language, keep_layouts)
            .map(|result| {
                result.and_then(|(_, pages, _, estimate, bytes, stamp, _)| {
                    match (estimate, bytes, stamp) {
                        (Some(estimate), Some(bytes), Some(stamp)) => {
                            Ok((estimate, bytes, pages, stamp))
                        }
                        _ => Err(tr("未能估算导出大小").to_string()),
                    }
                })
            })
    }

    fn assemble_showroom_deck_inner(
        &self,
        item_id: &str,
        include_notes: bool,
        image_quality: Option<qimu_core::store_media::ExportImageQuality>,
        estimate_only: bool,
        language: &str,
        keep_layouts: bool,
    ) -> Option<
        Result<
            (
                Vec<u8>,
                i64,
                usize,
                Option<qimu_core::store_media::PptxSizeEstimate>,
                Option<Vec<u8>>,
                Option<(u64, i64)>,
                Vec<(String, usize)>,
            ),
            String,
        >,
    > {
        let store = self.lock_timed("assemble_showroom_deck");
        let item = match store.get_showroom(item_id) {
            Ok(Some(it)) => it,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        let idx_id = item.canon_index_id.clone()?;
        let t0 = std::time::Instant::now();
        // Perf line P7 (lock segmentation, mirroring the
        // server export funnel's snapshot/finish split): the
        // store lock covers only the snapshot — resolved
        // entries, page packages, the media-derivative plan
        // and the personal-binding values. Assembly, layout
        // pruning, notes, personalization, zip writing and
        // manifest embedding below run lock-free, so an export
        // no longer stalls every other local read/write (the
        // frame thread's snapshot seat included) for its whole
        // CPU/IO duration.
        let snapshot = (|| -> Result<_, String> {
            let canon_index_id = item
                .canon_index_id
                .as_deref()
                .expect("canon anchor checked above");
            // No empty-entry sentinel for frozen decks: the
            // frozen read itself returns the manifest entries,
            // so `entries` is always the real snapshot this
            // lock resolved, and strategy materialization
            // below runs under the same lock (fix-forward
            // 310cc53b A-D4).
            let entries = store.read_showroom_canon_entries(
                canon_index_id, item.canon_commit_id.as_deref(),
                Some(language).filter(|s| !s.is_empty()),
            )?;
            let (pkgs, bindings, binding_scripts) =
                store.strategy_export_material(canon_index_id, &entries)?;
            if pkgs.is_empty() {
                return Err(tr("没有可导出的页面").into());
            }
            // Organization bytes (org-cache versions behind a
            // locally held index) take the server quality leg,
            // exactly like a remote index: planning them here
            // would read this library's lineage (missing the
            // server's already-compressed images, so they could
            // be compressed a second time) and register
            // organization derivatives into the local library.
            // Returning None is the caller's server-leg signal.
            // Original stays local: it is byte-preserving and
            // scans nothing.
            let org_bytes = bindings.iter().any(|binding| {
                store
                    .is_org_cache_version(&binding.version_id)
                    .unwrap_or(false)
            });
            if org_bytes
                && matches!(image_quality, Some(quality)
                    if quality != qimu_core::store_media::ExportImageQuality::Original)
            {
                return Ok(None);
            }
            let derivative_plan = match image_quality {
                // No tier chosen (PDF/share assembly) or
                // organization bytes at Original: no local
                // lineage is consulted at all.
                None => qimu_core::store_media::MediaDerivativePlan::default(),
                Some(_) if org_bytes => {
                    qimu_core::store_media::MediaDerivativePlan::default()
                }
                // Original: core counts degraded from the
                // package's own image hashes against lineage
                // rows only; nothing is encoded or registered.
                Some(quality) if estimate_only => {
                    store.media_derivative_plan_for_estimate(&pkgs, quality)?
                }
                Some(quality) if !self.export_registration_allowed() => store
                    .media_derivative_plan_with_options(
                        &pkgs,
                        quality,
                        qimu_core::store_media::MediaPlanOptions { write_back: false },
                    )?,
                Some(quality) => store.media_derivative_plan(&pkgs, quality)?,
            };
            // Personal binding (§3.14), kind "personal" with
            // the library owner as the exporter (the server
            // substitutes the requesting user; in the local
            // library that is the owner). Its error is carried
            // and raised at the standing point below, after
            // assembly, exactly as the locked form raised it.
            let values = personal_values(&store, &self.owner);
            Ok(Some((
                pkgs,
                bindings,
                binding_scripts,
                item.canon_commit_id.clone().unwrap_or_default(),
                derivative_plan,
                values,
                store.change_stamp(),
            )))
        })();
        let (pkgs, bindings, binding_scripts, source_commit_id, derivative_plan, values, stamp) =
            match snapshot {
                Ok(Some(s)) => s,
                Ok(None) => return None,
                Err(e) => return Some(Err(e)),
            };
        drop(store);
        let run = || -> Result<_, String> {
            let page_count = pkgs.len() as i64;
            let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
            // Media compression (derivative line): registered
            // derivatives replace their originals in the
            // assembled copy only; the library is untouched.
            // The plan was resolved against the snapshot under
            // the lock (perf line P7).
            if !estimate_only {
                qimu_core::store_media::apply_media_derivative_plan(
                    &mut assembled,
                    &derivative_plan,
                );
            }
            // Layout pruning (user ruling 2026-12-02): only the
            // slide layouts the exported slides actually use stay
            // in the file; the rest of the master family stays in
            // the library.
            if !keep_layouts {
                qimu_core::assemble::prune_unused_layouts(&mut assembled);
            }
            if include_notes {
                let mut cursor = 0usize;
                for scripts in &binding_scripts {
                    for script in scripts {
                        if !script.is_empty() {
                            qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                        }
                        cursor += 1;
                    }
                }
            }
            // Personal binding values were snapshotted under
            // the lock above; a placeholder with no value
            // blocks the export — never fill with someone
            // else's data.
            let values = values?;
            let missing = qimu_core::personalize::substitute(&mut assembled, &values, &[]);
            if !missing.is_empty() {
                return Err(format!(
                    "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                    missing.join("、")
                ));
            }
            // The managed-file manifest rides inside the deck
            // (line ZD rebuilt the family on the canonical
            // model), anchored at the item's source index/commit.
            // It is embedded before measuring an estimate too:
            // the estimate is the size of the file the export
            // would actually write, manifest included (wall
            // batches sum these per-item estimates). The
            // manifest records the applied tier, and its
            // exported fingerprints are refreshed after quality
            // replacement, notes and personalization, so the
            // delivered file never reads as user-modified.
            let quality_key = match image_quality {
                Some(qimu_core::store_media::ExportImageQuality::Ppi150) => "150",
                Some(qimu_core::store_media::ExportImageQuality::Ppi220) => "220",
                _ => "original",
            };
            let mut manifest = Manifest {
                deck_id: qimu_core::auth::new_id("deck"),
                kind: "personal".to_string(),
                source: Some(SourceRef {
                    index_id: idx_id.clone(),
                    branch: "main".to_string(),
                    commit_id: source_commit_id,
                    tag: None,
                }),
                exported_ms: qimu_core::auth::now_ms(),
                image_quality: quality_key.to_string(),
                exported_page_fps: Vec::new(),
                bindings,
            };
            if estimate_only
                && !matches!(
                    image_quality,
                    Some(qimu_core::store_media::ExportImageQuality::Original)
                )
            {
                // Original size: the same deck exported at
                // Original, manifest and all.
                let mut original_manifest = manifest.clone();
                original_manifest.image_quality = "original".to_string();
                qimu_core::manifest::refresh_exported_page_fps(
                    &assembled,
                    &mut original_manifest,
                )?;
                let mut original_package = assembled.clone();
                qimu_core::manifest::embed_manifest_into_package(
                    &mut original_package,
                    &original_manifest,
                )?;
                let original_bytes = original_package.to_delivery_bytes()?.len() as u64;
                drop(original_package);
                qimu_core::store_media::apply_media_derivative_plan(
                    &mut assembled,
                    &derivative_plan,
                );
                qimu_core::manifest::refresh_exported_page_fps(&assembled, &mut manifest)?;
                qimu_core::manifest::embed_manifest_into_package(&mut assembled, &manifest)?;
                let deck = assembled.to_delivery_bytes()?;
                qimu_core::pptx::check_exportable(&deck)?;
                let estimate = qimu_core::store_media::PptxSizeEstimate {
                    original_bytes,
                    estimated_bytes: deck.len() as u64,
                    image_quality_degraded: derivative_plan.degraded_images(),
                    safety_kept_reasons: derivative_plan.safety_kept_reasons(),
                };
                return Ok((
                    Vec::new(),
                    page_count,
                    estimate.image_quality_degraded,
                    Some(estimate),
                    Some(deck),
                    Some(stamp),
                    derivative_plan.safety_kept_reasons(),
                ));
            }
            qimu_core::manifest::refresh_exported_page_fps(&assembled, &mut manifest)?;
            qimu_core::manifest::embed_manifest_into_package(&mut assembled, &manifest)?;
            let deck = assembled.to_delivery_bytes()?;
            if estimate_only {
                let estimate = qimu_core::store_media::PptxSizeEstimate {
                    original_bytes: deck.len() as u64,
                    estimated_bytes: deck.len() as u64,
                    image_quality_degraded: derivative_plan.degraded_images(),
                    safety_kept_reasons: derivative_plan.safety_kept_reasons(),
                };
                return Ok((
                    Vec::new(),
                    page_count,
                    estimate.image_quality_degraded,
                    Some(estimate),
                    Some(deck),
                    Some(stamp),
                    derivative_plan.safety_kept_reasons(),
                ));
            }
            Ok((
                deck,
                page_count,
                derivative_plan.degraded_images(),
                None,
                None,
                Some(stamp),
                derivative_plan.safety_kept_reasons(),
            ))
        };
        let out = run();
        if !estimate_only {
            crate::perf_log(&format!(
                "show.byte assemble_showroom item={} ms={}",
                item_id,
                t0.elapsed().as_millis()
            ));
        }
        Some(out)
    }

    /// Assemble ONE canonical product material's deck from
    /// this library (line SR2-b): the product share
    /// family's material deck for the canonical ref forms
    /// (module_index / module_version) — the resolved
    /// entries' page packages out of core's
    /// `product_material_export`, the very snapshot the
    /// canonical showroom export assembles from, with the
    /// entries' speaker scripts written back as notes.
    /// An intermediate deck, like the seats' other
    /// material decks: no manifest is embedded and no
    /// personalization runs (the callers split it into
    /// singles and re-assemble the product deck).
    ///
    /// `None` when the material's target is not in this
    /// library at all — the caller keeps the server path.
    /// `Some(Err)` is a local verdict on local data.
    pub fn assemble_product_material_deck(
        &self,
        ref_kind: &str,
        ref_id: &str,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        self.assemble_product_material_deck_lang(ref_kind, ref_id, None)
    }

    /// The same assembly at one requested presentation
    /// language (verify 5619ac56): direct playback and the
    /// offline check present the language the product face
    /// stands in, so their verdicts judge the deck that
    /// will actually play — the standing seat above keeps
    /// the language-neutral resolution its share/export
    /// callers have always taken.
    pub fn assemble_product_material_deck_lang(
        &self,
        ref_kind: &str,
        ref_id: &str,
        language: Option<&str>,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        let store = self.lock_timed("assemble_product_material_deck");
        let held = match ref_kind {
            "module_index" => {
                matches!(store.get_module_index(ref_id), Ok(Some(_)))
            }
            "module_version" => {
                matches!(store.get_module_version(ref_id), Ok(Some(_)))
            }
            // Line C-demo: a published-demo reference
            // held locally assembles through the same
            // canonical export (an invalid reference
            // exports no pages and refuses in its words).
            "showroom" => {
                matches!(store.get_showroom(ref_id), Ok(Some(_)))
            }
            _ => return None,
        };
        if !held {
            return None;
        }
        let material = qimu_core::store::ProductMaterialRec {
            id: String::new(),
            product_id: String::new(),
            kind: "ppt".to_string(),
            title: String::new(),
            ref_kind: ref_kind.to_string(),
            ref_id: ref_id.to_string(),
            path: String::new(),
            url: String::new(),
            body: String::new(),
            folder_id: String::new(),
            sort: 0,
            created_ms: 0,
        };
        // Perf line P7: snapshot under the lock, assemble
        // lock-free (see assemble_showroom_deck).
        let snapshot = (|| -> Result<_, String> {
            let (pkgs, _bindings, binding_scripts) = store
                .product_material_export(&material, language)?
                .ok_or_else(|| "该材料不是 canonical 引用".to_string())?;
            if pkgs.is_empty() {
                return Err(tr("没有可导出的页面").into());
            }
            Ok((pkgs, binding_scripts))
        })();
        let (pkgs, binding_scripts) = match snapshot {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        };
        drop(store);
        let run = || -> Result<(Vec<u8>, i64), String> {
            let page_count = pkgs.len() as i64;
            let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
            let mut cursor = 0usize;
            for scripts in &binding_scripts {
                for script in scripts {
                    if !script.is_empty() {
                        qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                    }
                    cursor += 1;
                }
            }
            let bytes = assembled.to_bytes()?;
            Ok((bytes, page_count))
        };
        Some(run())
    }

    /// Apply export quality to the exact assembled page set. The Original
    /// choice is byte-preserving and scans nothing; the export can cache
    /// reusable derivatives but never writes back changes to page content
    /// or its references.
    pub fn prepare_export_pptx(
        &self,
        bytes: Vec<u8>,
        quality: qimu_core::store_media::ExportImageQuality,
    ) -> Result<(Vec<u8>, usize, Vec<(String, usize)>), String> {
        self.prepare_export_pptx_with_origin(bytes, quality, ExportBytesOrigin::Local)
    }

    /// The same preparation with byte provenance. Organization bytes
    /// are encoded/reused through a no-register plan only, and their
    /// degraded count is reported as unknown (0): this library's
    /// lineage says nothing about the server's images, so claiming a
    /// count from it would be a fabrication. Callers with a server
    /// quality leg (showroom, remote index, product material) route
    /// there instead and never reach this seat.
    pub fn prepare_export_pptx_with_origin(
        &self,
        bytes: Vec<u8>,
        quality: qimu_core::store_media::ExportImageQuality,
        origin: ExportBytesOrigin,
    ) -> Result<(Vec<u8>, usize, Vec<(String, usize)>), String> {
        ensure_export_quality_allowed(quality)?;
        if quality == qimu_core::store_media::ExportImageQuality::Original {
            return Ok((bytes, 0, Vec::new()));
        }
        let no_register = origin == ExportBytesOrigin::Organization;
        let (prepared, degraded, safety) =
            self.render_export_pptx_quality(&bytes, quality, no_register)?;
        Ok((
            prepared.unwrap_or(bytes),
            if no_register { 0 } else { degraded },
            // Organization bytes: this library's lineage cannot
            // judge what the server kept, so report no safety rows
            // rather than fabricating a count (same as degraded).
            if no_register { Vec::new() } else { safety },
        ))
    }

    pub fn estimate_export_pptx(
        &self,
        bytes: &[u8],
        quality: qimu_core::store_media::ExportImageQuality,
    ) -> Result<qimu_core::store_media::PptxSizeEstimate, String> {
        self.estimate_export_pptx_with_bytes(bytes, quality, ExportBytesOrigin::Local)
            .map(|(estimate, _)| estimate)
    }

    /// The estimate plus the exact final bytes it measured, for
    /// reuse by an immediately following export of the same
    /// captured snapshot at the same tier. Read-only: the plan
    /// never registers, and its budget covers the classification
    /// decode of cache hits as well as pending encodes.
    pub fn estimate_export_pptx_with_bytes(
        &self,
        bytes: &[u8],
        quality: qimu_core::store_media::ExportImageQuality,
        origin: ExportBytesOrigin,
    ) -> Result<(qimu_core::store_media::PptxSizeEstimate, Vec<u8>), String> {
        ensure_export_quality_allowed(quality)?;
        if quality == qimu_core::store_media::ExportImageQuality::Original {
            let estimate = qimu_core::store_media::PptxSizeEstimate {
                original_bytes: bytes.len() as u64,
                estimated_bytes: bytes.len() as u64,
                image_quality_degraded: 0,
                safety_kept_reasons: Vec::new(),
            };
            return Ok((estimate, bytes.to_vec()));
        }
        let mut package = qimu_core::pptx::Package::load(bytes)?;
        let plan = self
            .lock_timed("estimate_export_pptx")
            .media_derivative_plan_for_estimate(std::slice::from_ref(&package), quality)?;
        let degraded = if origin == ExportBytesOrigin::Organization {
            0
        } else {
            plan.degraded_images()
        };
        let swapped = qimu_core::manifest::transform_delivery(&mut package, |pkg| {
            qimu_core::store_media::apply_media_derivative_plan(pkg, &plan)
        })?;
        let final_bytes = if swapped == 0 {
            bytes.to_vec()
        } else {
            let prepared = package.to_delivery_bytes()?;
            qimu_core::pptx::check_exportable(&prepared)?;
            prepared
        };
        let estimate = qimu_core::store_media::PptxSizeEstimate {
            original_bytes: bytes.len() as u64,
            estimated_bytes: final_bytes.len() as u64,
            image_quality_degraded: degraded,
            safety_kept_reasons: if origin == ExportBytesOrigin::Organization {
                Vec::new()
            } else {
                plan.safety_kept_reasons()
            },
        };
        Ok((estimate, final_bytes))
    }

    /// Keep the optional rewritten payload for a merge; in
    /// no-register mode the derivative planner cannot write to
    /// disk or the DB (estimates, organization bytes, and
    /// read-only libraries all ride it).
    pub fn render_export_pptx_quality(
        &self,
        bytes: &[u8],
        quality: qimu_core::store_media::ExportImageQuality,
        no_register: bool,
    ) -> Result<(Option<Vec<u8>>, usize, Vec<(String, usize)>), String> {
        use qimu_core::store_media::apply_media_derivative_plan;
        ensure_export_quality_allowed(quality)?;
        if quality == qimu_core::store_media::ExportImageQuality::Original {
            return Ok((None, 0, Vec::new()));
        }
        let mut package = qimu_core::pptx::Package::load(bytes)?;
        let plan = {
            let store = self.lock_timed("prepare_export_pptx");
            if no_register || !self.export_registration_allowed() {
                store.media_derivative_plan_with_options(
                    std::slice::from_ref(&package),
                    quality,
                    qimu_core::store_media::MediaPlanOptions { write_back: false },
                )?
            } else {
                store.media_derivative_plan(std::slice::from_ref(&package), quality)?
            }
        };
        if qimu_core::manifest::transform_delivery(&mut package, |pkg| {
            apply_media_derivative_plan(pkg, &plan)
        })? == 0 {
            return Ok((None, plan.degraded_images(), plan.safety_kept_reasons()));
        }
        let prepared = package.to_delivery_bytes()?;
        qimu_core::pptx::check_exportable(&prepared)?;
        Ok((
            Some(prepared),
            plan.degraded_images(),
            plan.safety_kept_reasons(),
        ))
    }

    /// One lightweight assembly as deck bytes (line ZC):
    /// the seat the assembly panel's export spends. Core
    /// assembles the assembly's references in their saved
    /// order; `None` when this library holds no such
    /// assembly, so the caller can say so in local words.
    pub fn module_assembly_deck(&self, assembly_id: &str) -> Option<Result<Vec<u8>, String>> {
        // Perf line P7: core's module_assembly_deck_bytes
        // loads, assembles and zips inside the call, so
        // spending it here held the store lock through all
        // three. Snapshot the page package bytes under the
        // lock instead (same reads, same error words as the
        // core seat), then load/assemble/zip lock-free.
        let store = self.lock_timed("module_assembly_deck");
        let detail = match store.get_module_assembly(assembly_id) {
            Ok(Some(detail)) => detail,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        if detail.pages.is_empty() {
            return Some(Err("拼装里没有页面".to_string()));
        }
        let mut page_bytes: Vec<Vec<u8>> = Vec::with_capacity(detail.pages.len());
        for page in &detail.pages {
            match store.get_module_page_content(&page.page_id) {
                Ok(Some(bytes)) => page_bytes.push(bytes),
                Ok(None) => {
                    return Some(Err(format!("页面内容不存在：{}", page.page_id)));
                }
                Err(e) => return Some(Err(e)),
            }
        }
        drop(store);
        Some((|| -> Result<Vec<u8>, String> {
            let mut pkgs = Vec::with_capacity(page_bytes.len());
            for bytes in &page_bytes {
                pkgs.push(Package::load(bytes).map_err(|e| e.to_string())?);
            }
            let assembled = qimu_core::assemble::assemble(&pkgs)?;
            assembled.to_bytes().map_err(|e| e.to_string())
        })())
    }

    // -------------------------------------------------------------
    // Direct-construction specs (direct_show.rs): the same
    // resolutions as the assemble_* methods above, stopped one
    // step earlier — page entities instead of an assembled
    // deck. A door that resolves a spec can open the show
    // without ever building PPTX bytes; a door that resolves
    // None (or whose spec build fails) runs the assemble path
    // above, byte for byte as before. Resolution failures the
    // two roads share (a missing commit, an unresolvable
    // entry, the personalize verdict) carry the same Err
    // strings here, so a refused show refuses identically on
    // either road.
    // -------------------------------------------------------------

    /// The showroom item's deck as a direct spec
    /// (canonical, retire batch 5): the item's canonical
    /// anchor resolved through core's unified presentation
    /// read (`read_canon_presentation` — pin board first,
    /// anchored commit behind it, the same chain
    /// `assemble_showroom_deck` assembles from), stopped at
    /// page entities instead of assembled bytes. Per-page
    /// scripts ride only when `include_notes`. The personal
    /// binding's refusal runs in check_show, sharing its single
    /// decompression pass and cached field names.
    /// `None` when the item is not local or carries no
    /// canonical anchor (a legacy-anchored row presents
    /// nothing — the byte road refuses it in its own words),
    /// and when any presented page's package bytes cannot be
    /// read: the direct road steps aside whole-deck rather
    /// than mix roads.
    pub fn showroom_deck_spec(
        &self,
        item_id: &str,
        language: &str,
        include_notes: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Result<crate::direct_show::ShowDeckSpec, String>> {
        let store = self.lock_timed("showroom_deck_spec");
        let item = match store.get_showroom(item_id) {
            Ok(Some(it)) => it,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        let index_id = item.canon_index_id.clone()?;
        // Perf line P7: snapshot the presentation, the
        // personal-binding values and the blob backend handle
        // under the lock; the per-page file reads and package
        // loads below run lock-free (content-addressed bytes
        // cannot change under the reader).
        let snapshot = (|| -> Result<_, String> {
            let presentation = store.read_canon_presentation(
                &index_id,
                item.canon_commit_id.as_deref(),
                Some(language).filter(|s| !s.is_empty()),
            )?;
            // The values' own error is carried, not raised
            // here: the standing order raises it only after
            // the page reads have had their say.
            let values = personal_values(&store, &self.owner);
            // A page whose reader cannot even be captured
            // (damaged recipe row, database error) steps
            // the whole deck aside to the byte road below,
            // exactly like an unreadable page package —
            // never a hard error out of the direct road.
            // Byte-source caliber (fix-forward audit): a
            // standing presentation's pages are captured by
            // their canonical content-record hash, the same
            // source the byte road's export material reads —
            // not the entity row's `content_hash` the
            // presentation carries. A frozen presentation
            // keeps the manifest's captured hash verbatim
            // (that is the freeze), mirroring
            // `read_canon_presentation`'s own frozen gate.
            // A page with no content record resolves to an
            // empty hash and steps aside below, so the byte
            // road reports it whole-deck as before.
            let frozen = store.get_module_index_publish_strategy(&index_id)?
                == qimu_core::module_model::PublishStrategy::Frozen
                && store.read_module_index_frozen_manifest(&index_id)?.is_some();
            let readers = presentation.page_sequence().into_iter()
                .map(|(_, page)| {
                    let hash = if frozen {
                        page.content_hash.clone()
                    } else {
                        store.module_page_content_hash(&page.page_id)
                            .ok().flatten().unwrap_or_default()
                    };
                    let reader = store.file_reader(&hash).ok()?;
                    Some((hash, reader))
                })
                .collect::<Vec<_>>();
            Ok((presentation, values, readers))
        })();
        let (presentation, values, readers) = match snapshot {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        };
        drop(store);
        let run = || -> Result<Option<crate::direct_show::ShowDeckSpec>, String> {
            let mut pages: Vec<crate::direct_show::SpecPage> = Vec::new();
            let mut scripts: Vec<String> = Vec::new();
            for ((_pos, page), captured) in presentation.page_sequence().into_iter().zip(readers) {
                if cancelled() || page.page_id.is_empty() {
                    return Ok(None);
                }
                let Some((hash, reader)) = captured else {
                    return Ok(None);
                };
                if hash.is_empty() {
                    return Ok(None);
                }
                // Lazy: bytes load only on a cache miss
                // downstream (see SpecPage). An unreadable
                // package now surfaces there and the caller
                // falls back whole-deck, as before.
                pages.push(crate::direct_show::SpecPage::new(
                    page.page_id.clone(),
                    hash,
                    reader,
                ));
                scripts.push(if include_notes {
                    page.notes_text.clone()
                } else {
                    String::new()
                });
            }
            if pages.is_empty() {
                return Err(tr("没有可导出的页面").into());
            }
            let values = values?;
            Ok(Some(crate::direct_show::ShowDeckSpec {
                pages,
                scripts,
                personalize: Some(values),
            }))
        };
        match run() {
            Ok(spec) => spec.map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    /// Resolve each distinct version/language once. Snapshot readers
    /// together so edits cannot change the deck halfway through a show.
    pub(crate) fn module_show_spec(
        &self,
        versions: &[(String, String)],
        selected: Option<&[crate::ShowroomPage]>,
        speculative: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::direct_show::ShowDeckSpec, String> {
        use std::collections::hash_map::Entry;
        let store = self.lock_timed("module_show_spec");
        let mut tables = std::collections::HashMap::new();
        let mut readers = Vec::new();
        let mut scripts = Vec::new();
        for (i, (id, language)) in versions.iter().enumerate() {
            if cancelled() { return Err(crate::tr("放映已取消").into()); }
            let table = match tables.entry((id, language)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let version = store.get_resolved_module_version(id)?.ok_or(crate::tr("找不到模块版本"))?;
                    let group = store.resolve_module_language_with_fallback(&version.id, language, None)?
                        .ok_or(crate::tr("找不到模块语言组"))?;
                    entry.insert(store.list_module_pages(&version.id, &group.language)?)
                }
            };
            let (pages, note) = if let Some(selection) = selected {
                let pick = selection.get(i).ok_or(crate::tr("缺少放映选择"))?;
                (std::slice::from_ref(table.get(pick.slot).ok_or(crate::tr("缺少所选页面"))?), Some(&pick.note))
            } else {
                (table.as_slice(), None)
            };
            if pages.is_empty() { return Err(tr("没有可演示的页面").into()); }
            // 160, not 32 (2026-12-23): a typical module deck
            // runs past 32 pages, so the old cap made preload
            // fail for exactly the decks it exists for and the
            // click paid a speculative error plus a full
            // rebuild. The byte/media budgets below still
            // bound what a speculative build may hold.
            if speculative && readers.len() + pages.len() > 160 {
                return Err("show preload page budget".into());
            }
            for page in pages {
                if cancelled() { return Err(crate::tr("放映已取消").into()); }
                // Byte-source caliber (fix-forward audit):
                // capture by the canonical content-record
                // hash, as every export seat does — never
                // the entity row's `content_hash`. A page
                // with no content record fails the whole
                // spec, the standing export caliber (the
                // caller falls back to the byte road, which
                // reports the same page).
                let hash = store.module_page_content_hash(&page.id)?
                    .filter(|h| !h.is_empty())
                    .ok_or("页面内容不存在")?;
                let reader = store.file_reader(&hash)?;
                readers.push((page.id.clone(), hash, reader));
                scripts.push(note.unwrap_or(&page.notes_text).clone());
            }
        }
        drop(store);
        let mut pages = Vec::with_capacity(readers.len());
        let mut bytes = 0u64;
        for (page_id, fp, reader) in readers {
            if cancelled() { return Err(crate::tr("放映已取消").into()); }
            // Lazy pages: the speculative budget reads stored
            // sizes, never the packages themselves. An unknown
            // size (missing part) fails the speculative build;
            // the explicit launch then reports the real read
            // error through its fallback, unchanged.
            let page = crate::direct_show::SpecPage::new(page_id, fp, reader);
            if speculative {
                bytes = bytes.saturating_add(page.stored_size().ok_or("show preload byte budget")?);
                if bytes > 64 << 20 {
                    return Err("show preload byte budget".into());
                }
            }
            pages.push(page);
        }
        Ok(crate::direct_show::ShowDeckSpec { pages, scripts, personalize: None })
    }

    pub(crate) fn selected_show_spec(
        &self, pages: &[crate::ShowroomPage], cancelled: &dyn Fn() -> bool,
    ) -> Option<crate::direct_show::ShowDeckSpec> {
        let versions = pages.iter().map(|p| (p.version_id.clone(), p.lang.clone())).collect::<Vec<_>>();
        self.module_show_spec(&versions, Some(pages), false, cancelled).ok()
    }

    /// Thumbnail cache directory for one cache key, in the
    /// shared layout (`<root>/thumbs/deckcraft-v2/<key>`). Since
    /// the staged-import line (⑤, analysis point on thumbnail
    /// keying) the key is the PAGE ENTITY id: one page renders
    /// once per library and is reused by every version, block and
    /// re-import that references it. Directories keyed by version
    /// id from before the change are simply never found again —
    /// the page re-renders once under its entity key and the old
    /// directory is orphaned (no migration, by design). Only
    /// legacy versions whose pages carry no entity id still key
    /// by version id, through `local_render`'s fallback.
    pub fn thumb_cache_dir(&self, key: &str) -> PathBuf {
        self.root.join("thumbs").join("deckcraft-v2").join(key)
    }

    /// Bound the thumbnail disk cache to THUMB_DISK_CAP_BYTES,
    /// evicting whole key directories (one page entity, or
    /// one legacy version) least-recently-rendered first —
    /// the retired temp cache's discipline (fill/hit-triggered,
    /// whole-entry, best-effort) adapted to a cache with no
    /// manifest: a key's recency is the newest file mtime
    /// under it, i.e. when it last rendered. Hits do not
    /// refresh recency (a stat+touch per card view would
    /// cost more than the occasional re-render of a hot but
    /// old page). Called from the thumbnail render paths
    /// (worker threads, never the UI thread) after a publish;
    /// `except_key` — the key whose render just landed — is
    /// never evicted by its own sweep, and neither is any
    /// key touched within the last minute (a render may be
    /// publishing into it from another thread right now).
    /// A file that will not delete is left for the next
    /// sweep; an evicted page re-renders on next view.
    pub fn sweep_thumb_disk_cache(&self, except_key: &str) {
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        {
            let mut last = LAST.lock().unwrap();
            if let Some(t) = *last {
                if t.elapsed() < THUMB_SWEEP_INTERVAL {
                    return;
                }
            }
            *last = Some(std::time::Instant::now());
        }
        let root = self.root.join("thumbs").join("deckcraft-v2");
        // (dir, key, total bytes, newest file mtime)
        let mut dirs: Vec<(PathBuf, String, u64, std::time::SystemTime)> = Vec::new();
        let mut total: u64 = 0;
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                let dir = e.path();
                if !dir.is_dir() {
                    continue;
                }
                let key = e.file_name().to_string_lossy().into_owned();
                let (mut bytes, mut newest) = (0u64, std::time::SystemTime::UNIX_EPOCH);
                // Two levels: <key>/<epoch>/<page>.png (plus
                // any temp files a live render has in flight).
                if let Ok(rd2) = std::fs::read_dir(&dir) {
                    for e2 in rd2.flatten() {
                        let p2 = e2.path();
                        if p2.is_dir() {
                            if let Ok(rd3) = std::fs::read_dir(&p2) {
                                for e3 in rd3.flatten() {
                                    if let Ok(md) = e3.metadata() {
                                        bytes += md.len();
                                        if let Ok(m) = md.modified() {
                                            newest = newest.max(m);
                                        }
                                    }
                                }
                            }
                        } else if let Ok(md) = e2.metadata() {
                            bytes += md.len();
                            if let Ok(m) = md.modified() {
                                newest = newest.max(m);
                            }
                        }
                    }
                }
                total += bytes;
                dirs.push((dir, key, bytes, newest));
            }
        }
        if total <= THUMB_DISK_CAP_BYTES {
            return;
        }
        dirs.sort_by_key(|(_, _, _, newest)| *newest);
        for (dir, key, bytes, newest) in dirs {
            if total <= THUMB_DISK_CAP_BYTES {
                break;
            }
            if key == except_key {
                continue;
            }
            if newest.elapsed().map(|d| d.as_secs() < 60).unwrap_or(false) {
                continue;
            }
            if std::fs::remove_dir_all(&dir).is_ok() {
                total = total.saturating_sub(bytes);
            }
        }
    }

    /// The content hash of one page of a canonical module
    /// version (the entity row's content pointer, which
    /// every content edit moves): the content-version
    /// segment of the stage render cache key (render-fix
    /// 2026-12-03). It changes exactly when the page's
    /// content changes, so a stage key carrying it can
    /// never hit pre-change pixels. None when the version
    /// or page is not in this library. (The legacy
    /// fragment-hash read retired with the old version
    /// tables in retire batch 5.)
    pub fn version_fragment_hash(
        &self,
        version_id: &str,
        page: usize,
        language: Option<&str>,
    ) -> Option<String> {
        self.module_version_page(version_id, page, language)
            .map(|(_, _, hash)| hash)
            .filter(|h| !h.is_empty())
    }

    /// One page of a canonical module version, resolved for
    /// presentation (line UA, the canonical thumbnail channel's
    /// resolution half): the version's language group is picked
    /// by the unified resolution — the caller's language when
    /// given, else this library's effective content-language
    /// preference, with the persisted base-language order walked
    /// on a miss (core's `resolve_module_language_with_fallback`,
    /// the same entry the module-version pages route reads) —
    /// and the page at index `page` in that group comes back as
    /// (page entity id, resolved language, content hash). The
    /// hash is the entity row's content pointer, which every
    /// content edit moves together with the canonical content
    /// record (core's replace_page_content_full), so it versions
    /// the page's bytes exactly. None when the id is not an
    /// active canonical module version in this library, when no
    /// language group resolves, or when the group holds no page
    /// at that index — never an answer borrowed from the legacy
    /// version tables for a canonical id.
    pub fn module_version_page(
        &self,
        version_id: &str,
        page: usize,
        language: Option<&str>,
    ) -> Option<(String, String, String)> {
        let store = self.store.lock().unwrap();
        store.get_module_version(version_id).ok()??;
        let requested = match language {
            Some(code) if !code.trim().is_empty() => code.trim().to_string(),
            _ => store.content_language(),
        };
        let resolved = store
            .resolve_module_language_with_fallback(version_id, &requested, None)
            .ok()??;
        let pages = store
            .list_module_pages(version_id, &resolved.language)
            .ok()?;
        let rec = pages.get(page)?;
        Some((
            rec.id.clone(),
            resolved.language.clone(),
            rec.content_hash.clone(),
        ))
    }

    /// The canonical content package bytes of a module page
    /// entity (core's module_page_contents record): None when
    /// the entity owns no canonical content record — the
    /// record-less stock the canonical read entry has never
    /// served (line C / R13).
    pub fn module_page_package_bytes(&self, page_id: &str) -> Option<Vec<u8>> {
        let store = self.store.lock().unwrap();
        store.get_module_page_content(page_id).ok().flatten()
    }

    /// Assemble one canonical module version's language group
    /// into an editable whole deck for the #106 full editor
    /// (line VN, the canonical trio's load leg): the group's
    /// page packages in reference order, assembled by the
    /// standing assembler — deliberately NOT an export (no
    /// manifest, no personalization, no media derivatives, no
    /// layout pruning; the editor opens the working data as
    /// it stands, the `assemble_version_deck` posture).
    ///
    /// The recorded speaker notes are the display truth, so a
    /// slide whose package notes disagree with the recorded
    /// notes (the pending-recompute stock a notes edit could
    /// not rebuild) has the recorded notes written into the
    /// assembled deck — in either direction, cleared notes
    /// included — before the bytes cross to the editor.
    ///
    /// Returns the deck bytes, the page count, the RESOLVED
    /// language (the requested one walked through the unified
    /// fallback chain, exactly as the pages route resolves)
    /// and the opening stamp the save gate checks: the
    /// group's (reference_id, page_id, content_hash) sequence.
    /// `None` when the id is not an active canonical module
    /// version in this library — never an answer borrowed
    /// from the legacy version tables.
    pub fn assemble_module_version_editor_deck(
        &self,
        version_id: &str,
        language: &str,
    ) -> Option<
        Result<
            (
                Vec<u8>,
                i64,
                String,
                Vec<(String, String, String)>,
            ),
            String,
        >,
    > {
        // Perf line P6 (editor-open freeze): this assembly
        // used to run entirely under the store Mutex — the
        // per-page package unzip, the whole-deck assemble,
        // the notes alignment and the final zip deflate all
        // held the client's single serialization point, so
        // every UI-thread dispatch seat (blocking
        // store.lock()) and the edit-lock heartbeat queued
        // behind a seconds-scale assembly on a large module
        // and the frame loop read as frozen behind the
        // «正在打开» face. The lock now covers only the
        // snapshot fetch (resolve + page list + raw package
        // bytes) — the atomicity the opening stamp needs —
        // and everything computed from those owned bytes
        // runs after the guard drops. Cross-process
        // consistency never came from this Mutex (each
        // window holds its own); the save's stamp gate
        // remains the guard, unchanged. One visible
        // ordering change: a missing page content is now
        // reported before a corrupt earlier package, since
        // all fetches precede all package loads.
        let t_fetch = std::time::Instant::now();
        let fetched = {
            let store = self.store.lock().unwrap();
            store.get_module_version(version_id).ok()??;
            let requested = if language.trim().is_empty() {
                store.content_language()
            } else {
                language.trim().to_string()
            };
            let fetch = || -> Result<
                (Vec<qimu_core::module_model::Page>, Vec<Vec<u8>>, String),
                String,
            > {
                let resolved = store
                    .resolve_module_language_with_fallback(version_id, &requested, None)?
                    .ok_or_else(|| "当前版本没有可编辑的语言组".to_string())?;
                let pages = store.list_module_pages(version_id, &resolved.language)?;
                if pages.is_empty() {
                    return Err("这个版本在该语言下没有页面，无法打开全屏编辑器".to_string());
                }
                let mut raw_pkgs: Vec<Vec<u8>> = Vec::with_capacity(pages.len());
                for page in &pages {
                    let bytes = store
                        .get_module_page_content(&page.id)?
                        .ok_or_else(|| format!("页面内容不存在：{}", page.id))?;
                    raw_pkgs.push(bytes);
                }
                Ok((pages, raw_pkgs, resolved.language))
            };
            fetch()
        };
        let fetch_ms = t_fetch.elapsed().as_millis();
        let (pages, raw_pkgs, resolved_language) = match fetched {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let src_bytes: usize = raw_pkgs.iter().map(|b| b.len()).sum();
        let run = || -> Result<(Vec<u8>, i64, String, Vec<(String, String, String)>), String> {
            let t_assemble = std::time::Instant::now();
            let mut pkgs: Vec<Package> = Vec::with_capacity(raw_pkgs.len());
            for bytes in &raw_pkgs {
                pkgs.push(Package::load(bytes)?);
            }
            let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
            let assemble_ms = t_assemble.elapsed().as_millis();
            // Notes alignment (see above): the recorded
            // notes win over a stale package in both
            // directions.
            let t_notes = std::time::Instant::now();
            let slide_refs = qimu_core::pptx::slides(&assembled).map_err(|e| e.to_string())?;
            let mut notes_written = 0usize;
            for (idx, page) in pages.iter().enumerate() {
                let current = slide_refs
                    .get(idx)
                    .map(|r| qimu_core::text::notes_text(&assembled, &r.part))
                    .unwrap_or_default();
                if current != page.notes_text {
                    notes_written += 1;
                    qimu_core::pptx::set_notes_text_or_create(
                        &mut assembled,
                        idx,
                        &page.notes_text,
                    );
                }
            }
            let notes_ms = t_notes.elapsed().as_millis();
            let base: Vec<(String, String, String)> = pages
                .iter()
                .map(|p| {
                    (
                        p.reference_id.clone(),
                        p.id.clone(),
                        p.content_hash.clone(),
                    )
                })
                .collect();
            let t_zip = std::time::Instant::now();
            let bytes = assembled.to_bytes()?;
            crate::perf_log(&format!(
                "editor.assemble version={} pages={} src_bytes={} fetch_ms={} assemble_ms={} notes_ms={} notes_written={} zip_ms={} out_bytes={}",
                version_id,
                pages.len(),
                src_bytes,
                fetch_ms,
                assemble_ms,
                notes_ms,
                notes_written,
                t_zip.elapsed().as_millis(),
                bytes.len()
            ));
            Ok((bytes, pages.len() as i64, resolved_language, base))
        };
        Some(run())
    }

    /// The on-disk path a content hash lives at in this library's
    /// file store (migration receive side: existence checks for the
    /// want-diff and staged-blob ingest by rename, neither of which
    /// should pull whole blobs through memory).
    pub fn file_path_for(&self, hash: &str) -> PathBuf {
        let store = self.store.lock().unwrap();
        store.file_path(hash)
    }

    /// Store bytes in this library's file store, returning their
    /// content hash (migration receive side, small blobs).
    pub fn file_put(&self, bytes: &[u8]) -> Result<String, String> {
        let store = self.store.lock().unwrap();
        store.file_put(bytes)
    }

    /// Read one blob's bytes by content hash (the product
    /// cover image channel: cover_ref `img:<hash>`).
    pub fn file_get(&self, hash: &str) -> Result<Vec<u8>, String> {
        // Perf line P7: the lock only clones the backend
        // handle; the byte read runs lock-free.
        let reader = self.store.lock().unwrap().file_reader(hash)?;
        reader.read()
    }

    /// Land a claimed product snapshot manifest as this
    /// library's own personal product (product snapshot
    /// line): every material kind travels — file blobs
    /// hash-verified into the store, links and intros
    /// verbatim, PPT references rebuilt onto local
    /// objects when they name the source library's ids
    /// (cross-library snapshot line). Returns the new
    /// product id and how many materials still do not
    /// open here (the integrity check's count), so the
    /// claim seat can tell a whole landing from one
    /// that needs the merged deck kept as salvage.
    pub fn land_product_snapshot(
        &self,
        manifest: &serde_json::Value,
        blobs: &[(String, Vec<u8>)],
    ) -> Result<(String, usize), String> {
        let mut store = self.store.lock().unwrap();
        let p = store.land_product_snapshot_manifest(
            manifest,
            blobs,
            &self.owner.id,
        )?;
        let issues = store
            .product_material_issues(&p.id)
            .map(|v| v.len())
            .unwrap_or(0);
        Ok((p.id, issues))
    }

    /// (modules, folders, module indexes) counts for the
    /// settings diagnostic (canonical tables, retire batch
    /// 5 — the legacy units/indexes counts retired with
    /// their walls; the diagnostic line already labels the
    /// three 模块 / 目录 / 索引）.
    pub fn counts(&self) -> (usize, usize, usize) {
        let store = self.store.lock().unwrap();
        (
            store.list_module_records().map(|v| v.len()).unwrap_or(0),
            store.list_folders().map(|v| v.len()).unwrap_or(0),
            store.list_module_indexes().map(|v| v.len()).unwrap_or(0),
        )
    }

    /// Snapshot the local library database (`VACUUM INTO`) and all files
    /// under `files/` into `dest`.
    pub fn backup_to(&self, dest: &std::path::Path) -> Result<usize, String> {
        self.prepare_backup(dest)?.finish(|_| Ok(()))
    }

    pub fn prepare_backup(&self, dest: &std::path::Path) -> Result<qimu_core::store_backup::LibraryBackup, String> {
        self.lock_timed("backup_to").prepare_backup(dest)
    }

}

impl Drop for LocalStore {
    fn drop(&mut self) {
        // Remove ONLY this process's registry entry (multi-open
        // §4.0): other live clients keep theirs.
        let _ = std::fs::remove_file(&self.registry_path);
    }
}

#[cfg(test)]
mod tests;
