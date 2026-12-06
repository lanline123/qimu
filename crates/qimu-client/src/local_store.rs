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

use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store::{
    FolderDeleteMode, FolderDeleteSnapshot, FolderPosition, FolderRec, IndexPosition,
    LangSwitchItem, MergeRebinds, PageBindingRec, RenditionRec, SplitOutRecord, Store,
    TrashRec, UnitPosition, UnitSnapshot, UserRec, VerTagRec, VersionLineSnap,
    VersionRowSnap,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub use crate::library_discovery::{
    bootstrap_path, candidate_library_dirs, library_dir, library_resolution,
    probe_library, read_bootstrap, relocate_library, standard_library_dir,
    take_relocate_notice, write_bootstrap, Bootstrap, DeferredCandidate,
    LibraryCounts, LibraryOrigin, LibraryResolution, OldLibraryPolicy,
    PendingRelocate, RescueOffer,
};
use crate::local_dispatch::{
    build_deck_local, entries_deck_spec, entry_set_entries, payload_with_names, resolved_entries,
    resolved_entries_pinned, resolved_entries_pinned_present, spec_pages_for, unit_json,
    unit_pages_entries, EntrySetPage, UnitPagesSpec,
};
use crate::tr;

/// Whether a canonical entry policy is follow-latest: the
/// client's mirror of core's `entry_policy_is_latest` (a
/// bare `latest` or `{"mode":"latest"}`), read off the
/// stored policy_json the pin board and the commit entries
/// carry.
fn canon_policy_is_latest(policy_json: &str) -> bool {
    if policy_json.trim() == "latest" {
        return true;
    }
    serde_json::from_str::<Value>(policy_json)
        .ok()
        .and_then(|value| {
            value
                .get("mode")
                .and_then(|mode| mode.as_str())
                .map(|mode| mode.trim().eq_ignore_ascii_case("latest"))
        })
        .unwrap_or(false)
}

/// Serialize a record list into the `Vec<Value>` shape the UI consumes
/// (the REST list endpoints serialize the same core records).
pub(crate) fn values_of<T: serde::Serialize>(recs: Vec<T>) -> Vec<Value> {
    serde_json::to_value(recs)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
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
}

/// The pid-file reader and liveness probe live in
/// `qimu_core::proc` (shared with the CLI's local face; audit L2);
/// re-exported here so the existing `crate::local_store::…` call
/// sites keep working unchanged.
pub(crate) use qimu_core::proc::{pid_alive, read_lock_pid};
/// Register this process in the library root's instance
/// registry (multi-open §4.0) and prune registrations whose
/// holders are provably gone. The registry is information only —
/// "who has this library open" — and never gates the open: any
/// number of clients may hold the library at once (the user
/// ruling the multi-open work implements), and a registration
/// failure is logged and swallowed rather than failing an open
/// the data layer is perfectly able to serve. Returns this
/// process's own registry file (removed again on Drop); the
/// fallback name is returned when even that could not be
/// written, so Drop's cleanup simply finds nothing to remove.
///
/// The pre-multi-open advisory lock (`qimu-local.lock`, design
/// §9 R5) is retired in place: it is no longer created, read or
/// honoured. A file left behind by an older build is inert
/// residue — it is deliberately not deleted here, because a
/// still-running old-build client believes it owns it; that
/// client's own Drop removes it.
fn register_instance(root: &std::path::Path) -> PathBuf {
    let dir = root.join("qimu-instances");
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let own = dir.join(format!("{}-{started}.reg", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return own;
    }
    // A leftover file under our own name can only be a crashed
    // earlier incarnation of this pid in this same second; clear
    // it so the create_new below cannot fail on it.
    let _ = std::fs::remove_file(&own);
    // Prune dead holders' registrations (a crashed client never
    // runs its Drop). A live holder's entry stays; an entry
    // whose pid cannot be proven dead also stays (pid_alive is
    // conservative by contract).
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(pid) = read_lock_pid(&path) {
                if pid != std::process::id() && !pid_alive(pid) {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
    // Write our own entry: pid (line 1) + start time (line 2),
    // the payload shape the P0 lock file established, so
    // read_lock_pid keeps reading it unchanged.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&own)
    {
        Ok(mut f) => {
            use std::io::Write;
            let _ = writeln!(f, "{}\n{started}", std::process::id());
        }
        Err(e) => {
            eprintln!(
                "[qimu] 本地库实例登记失败（不影响打开）：{}：{e}",
                own.display()
            );
        }
    }
    own
}

/// The preferred live home of a page entity, projected
/// from core's `PageContainer` classification for the
/// duplicate-message jump (see `LocalStore::page_home`).
pub enum PageHome {
    Wall {
        unit_id: String,
        folder_id: Option<String>,
    },
    UnitVersion {
        unit_id: String,
        rendition_id: String,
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
/// 512 MB — the same order as the temporary deck cache's
/// budget (temp_cache), spent on the same kind of
/// re-derivable render output. The cache is content-keyed,
/// so nothing under it is precious: an evicted page simply
/// re-renders on its next view.
const THUMB_DISK_CAP_BYTES: u64 = 512 << 20;

/// Minimum interval between thumbnail-cache sweeps (see
/// `sweep_thumb_disk_cache`): the walk stats every cached
/// file, so it runs at most this often per process no
/// matter how many renders ask.
const THUMB_SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(300);

impl LocalStore {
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
                eprintln!("[qimu] 本地库打开失败（{}）：{e}", root.display());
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
    pub(crate) fn lock_timed(&self, what: &str) -> std::sync::MutexGuard<'_, Store> {
        let t = std::time::Instant::now();
        let guard = self.store.lock().unwrap();
        let waited = t.elapsed().as_millis();
        if waited > 5 {
            crate::perf_log(&format!("lock_wait {what} {waited}ms"));
        }
        guard
    }

    /// GET /v1/folders shape: bare folder records.
    pub fn list_folders(&self) -> Vec<Value> {
        let store = self.lock_timed("list_folders");
        store
            .list_folders()
            .map(|fs| {
                fs.iter()
                    .map(|f| {
                        payload_with_names(
                            &store,
                            "folder",
                            &f.id,
                            serde_json::to_value(f).unwrap_or(Value::Null),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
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

    /// GET /v1/indexes shape: bare index records.
    pub fn list_indexes(&self) -> Vec<Value> {
        let store = self.lock_timed("list_indexes");
        store
            .list_indexes(None)
            .map(|xs| {
                xs.iter()
                    .map(|x| {
                        payload_with_names(
                            &store,
                            "index",
                            &x.id,
                            serde_json::to_value(x).unwrap_or(Value::Null),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// GET /v1/showroom shape for THIS library's own showroom
    /// rows (the local showroom surface): rows the bundled-server
    /// era wrote into this library's showroom table (reference
    /// submissions and approval landings against what was then a
    /// server data root), invisible to every client list until
    /// now — `refresh_local` never read the table and the local
    /// dispatch owned no showroom route. The server handler's
    /// shaping is mirrored field for field: bare record,
    /// `submitted_by_id` alongside the display name, and
    /// `resolved_entries` resolved through the item's publish
    /// pins, so the deck face consumes these items exactly like
    /// organization items. All states are returned (this is the
    /// owner's own library; the state field drives the card's
    /// status label, and the trash overlay in `list_showroom`
    /// already hides trashed rows).
    ///
    /// `present` names the caller's global content-language
    /// preference head (wall language-follow fix point 3):
    /// when it names a language, each item's rows are
    /// assembled through the language presentation layer
    /// (`resolved_entries_pinned_present`, the mirror of
    /// the server list handler's `lang`/`top` parameters —
    /// on the wall the head is both the presentation
    /// language and its own fallback pick, the same list
    /// the detail face reads its priority from). `None`
    /// keeps the raw pinned rows, byte-identical to before.
    pub fn list_local_showroom(&self, present: Option<&str>) -> Vec<Value> {
        let store = self.store.lock().unwrap();
        let items = store.list_showroom(None).unwrap_or_default();
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        items
            .into_iter()
            .map(|item| {
                let commit = match &item.commit_id {
                    Some(cid) => store.get_commit(cid).ok(),
                    None => item
                        .source_index_id
                        .as_ref()
                        .and_then(|id| store.branch_head(id, "main").ok().flatten())
                        .and_then(|head| store.get_commit(&head).ok()),
                };
                let entries = match &commit {
                    Some(c) => {
                        let pins = store.showroom_pins(&item.id).unwrap_or_default();
                        match present {
                            Some(lang) => resolved_entries_pinned_present(
                                &store,
                                c,
                                &pins,
                                (lang, lang),
                                item.state == "live",
                            ),
                            None => resolved_entries_pinned(&store, c, &pins),
                        }
                    }
                    None => Vec::new(),
                };
                let mut value = serde_json::to_value(&item).unwrap_or(Value::Null);
                value = payload_with_names(&store, "showroom", &item.id, value);
                value["submitted_by_id"] = json!(item.submitted_by.clone());
                if let Some(name) = submitter_names.get(&item.submitted_by) {
                    value["submitted_by"] = json!(name);
                }
                value["resolved_entries"] = json!(entries);
                // Canonical anchor (line SR1-a/SR1-b): the
                // server list handler's mirror — a
                // canon-anchored row presents through the
                // index's pin board + unified resolution
                // chain under the same `canon_entries` key,
                // in the caller's presented language when one
                // was named. Legacy rows carry no such key.
                if let Some(canon_index_id) = &item.canon_index_id {
                    if let Ok(canon_entries) = store.read_showroom_canon_entries(
                        canon_index_id,
                        item.canon_commit_id.as_deref(),
                        present,
                    ) {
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
        if store.get_module_index(index_id).ok().flatten().is_none() {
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
    /// follows the read that will present it: on the
    /// unpinned commit read a follow-latest entry
    /// re-resolves per language across its module's
    /// active formal versions, so it offers every language
    /// they carry; a fixed entry, and EVERY entry on the
    /// pin board (the board's read resolves within the
    /// frozen version's own groups — a version is a
    /// multi-language bundle, and the freeze froze the
    /// identity), offers only its resolved version's own
    /// group languages. `None` when this library does not
    /// hold the index (the probe stays unanswered, as the
    /// legacy probe's did for organization decks).
    pub fn showroom_canon_languages(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
    ) -> Option<Vec<String>> {
        let store = self.store.lock().unwrap();
        if store.get_module_index(index_id).ok().flatten().is_none() {
            return None;
        }
        // (stored version id, follow-latest?) per anchored
        // entry position. A pin-board entry never scans
        // its module: the board froze the version identity
        // and its read presents that version's own groups,
        // so a frozen follow-latest entry contributes like
        // a fixed one.
        let mut slots: Vec<(String, bool)> = Vec::new();
        if let Ok(Some(board)) = store.list_module_index_pins(index_id) {
            for pin in &board.pins {
                slots.push((pin.version_id.clone(), false));
            }
        } else if let Some(cid) = commit_id {
            if let Ok(entries) = store.read_module_index_entries(cid) {
                for entry in &entries {
                    slots.push((
                        entry.version_id.clone(),
                        canon_policy_is_latest(&entry.policy_json),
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
                    v.kind == qimu_core::module_model::VersionKind::Formal
                        && v.trashed_ms.is_none()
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

    /// Unit-level twin of the probe above: does THIS
    /// library hold this content block? The #31 write
    /// funnels' locality gate (content_detail.rs) reads the
    /// store itself through here — the same fact the
    /// dispatcher's ownership arms decide on
    /// (Store::get_unit) — so the funnel and the dispatcher
    /// can never disagree about which side owns a block.
    pub fn has_local_unit(&self, id: &str) -> bool {
        let store = self.store.lock().unwrap();
        store.get_unit(id).is_ok()
    }

    /// Version-level twin: does THIS library hold this
    /// version row? (Store::get_version — the ownership
    /// fact of every version-keyed dispatch arm.)
    pub fn has_local_version(&self, id: &str) -> bool {
        let store = self.store.lock().unwrap();
        store.get_version(id).is_ok()
    }

    /// The unit a held version belongs to (version →
    /// rendition → unit, the store's own chain), for the
    /// org-copy id remap: a materialized copy's version
    /// names its local unit through here.
    pub fn local_unit_of_version(&self, version_id: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        let version = store.get_version(version_id).ok()?;
        let rendition = store.get_rendition(&version.rendition_id).ok()?;
        Some(rendition.unit_id)
    }

    /// Whole-sequence duplicate lookup for the paste
    /// channels (paste phase 2): the first existing index
    /// whose branch head — or a published tag — resolves
    /// to exactly this page-sequence fingerprint, if any.
    pub fn find_index_by_seq_fp(
        &self,
        seq_fp: &str,
    ) -> Option<qimu_core::store::IndexSeqMatch> {
        let store = self.store.lock().unwrap();
        store
            .find_indexes_by_seq_fp(seq_fp)
            .ok()?
            .into_iter()
            .next()
    }

    /// Page-level duplicate lookup for the paste channels
    /// (paste dedup, DESIGN §7 line 1): every live container
    /// of one page entity — core filters out units sitting
    /// in the recycle bin and non-active units (a page that
    /// only exists there does not count as a duplicate),
    /// and orders the rows by the §4 jump priority
    /// (single-page wrapper in its using version, then any
    /// using version, then the newest version), so the
    /// FIRST row is the preferred target and an empty vec
    /// means the page is not in this library at all.
    pub fn page_containers(
        &self,
        page_id: &str,
    ) -> Vec<qimu_core::store::PageContainer> {
        let store = self.store.lock().unwrap();
        store.page_containers(page_id).unwrap_or_default()
    }

    /// Atomic cross-version page move for the deferred-cut
    /// channels (stage 1): thin wrapper over core's
    /// `move_version_pages` — draft / working endpoints only,
    /// same-language lines, bindings follow page entities,
    /// one transaction, `MoveReport` for the caller's summary
    /// and undo registration.
    pub fn move_version_pages(
        &self,
        src_version_id: &str,
        dst_version_id: &str,
        page_ids: &[String],
        dst_pos: Option<usize>,
    ) -> Result<qimu_core::store_units::MoveReport, String> {
        let store = self.store.lock().unwrap();
        store.move_version_pages(src_version_id, dst_version_id, page_ids, dst_pos)
    }

    /// Duplicate classification for the message center
    /// (paste dedup, user rulings 2026-12-02): the preferred
    /// live home of one page entity — `Wall` when a block's
    /// in-use version holds it (the #30 wall activates that
    /// block), `UnitVersion` when only a not-in-use version
    /// or the working draft does (the #31 dive activates
    /// that version card). A page whose only containers are
    /// trashed classifies as no home at all: from the user's
    /// side it does not exist. MERGE ADAPTATION (batch15,
    /// main chat): line 3 pre-wrote this wrapper against a
    /// core `Store::page_home` that line 1 did not ship;
    /// the projection below derives the same answer from
    /// line 1's one shared classifier (`page_containers`,
    /// first row = preferred target), so the classification
    /// still exists exactly once, in core.
    pub fn page_home(&self, page_id: &str) -> Option<PageHome> {
        let first = self.page_containers(page_id).into_iter().next()?;
        match first.class {
            qimu_core::store::PageDupClass::A => Some(PageHome::Wall {
                unit_id: first.unit_id,
                folder_id: first.unit_folder_id,
            }),
            qimu_core::store::PageDupClass::B => Some(PageHome::UnitVersion {
                unit_id: first.unit_id,
                rendition_id: first.rendition_id,
                version_id: first.version_id,
                working: first.is_working,
            }),
        }
    }

    /// N4 personal reorder copy (user ruling 2026-11-25):
    /// save a reordered page sequence of an open deck as a NEW
    /// item of THIS library — the composition lives in core
    /// (`create_reordered_showroom_copy`: personal index +
    /// locked entries + pins + showroom row, one transaction);
    /// this wrapper supplies the library's owner/group and
    /// returns the created row in exactly the shape
    /// `list_local_showroom` feeds the wall, so the caller can
    /// offer a jump straight into the copy. A deck whose
    /// versions this library does not hold (an organization
    /// deck whose content lives only on its server) fails in
    /// core's read phase with the reason — the copy is a
    /// local-library object by design, and nothing is written.
    pub fn save_reordered_showroom_copy(
        &self,
        title: &str,
        intro: &str,
        pages: &[(String, usize)],
    ) -> Result<Value, String> {
        let item_id = {
            let store = self.store.lock().unwrap();
            store
                .create_reordered_showroom_copy(
                    title,
                    intro,
                    &self.owner.id,
                    &self.default_group_id,
                    &self.owner.display_name,
                    pages,
                )?
                .id
        };
        // The created row is read back unpresented: this
        // wrapper has no view state, and the wall's own
        // list (assembled with the standing preference)
        // carries the presented form.
        self.list_local_showroom(None)
            .into_iter()
            .find(|v| v.get("id").and_then(|x| x.as_str()) == Some(item_id.as_str()))
            .ok_or_else(|| "副本已保存，但在本地演示列表中未找到".to_string())
    }

    /// The canonical-born local copy (line SR3-a): a showroom
    /// item anchored on a canonical module index in THIS
    /// library — the org-copy materialization's auto-index —
    /// with the index's pin board frozen over its head commit
    /// (the SR1-a anchor shape, minted locally; no legacy
    /// index or pins are written). Returns the created row in
    /// exactly the shape `list_local_showroom` feeds the wall,
    /// like `save_reordered_showroom_copy` does.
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
    /// page) plus their references in a fresh module draft's
    /// single language group — the canonical counterpart of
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

    /// The page group one landed version language lives in
    /// (line G7): a fragment landing's unified-clipboard
    /// source list is keyed by this group, the same identity
    /// the canonical faces use for the group.
    pub fn paste_fragment_group_id(&self, version_id: &str, language: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        store.page_ref_group_id(version_id, language).ok().flatten()
    }

    /// The one-entry canonical index a paste product stands
    /// on (line SR1-d): a follow-latest entry anchored on the
    /// paste draft — the import auto-index's entry shape, so
    /// the draft presents through the pin board now and the
    /// entry follows the module's first formal version when
    /// one is promoted, exactly like an imported deck's index.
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
        let entries = store
            .read_showroom_canon_entries(index_id, commit_id, None)
            .ok()?;
        if entries.is_empty() {
            return None;
        }
        let mut fingerprints = Vec::new();
        for entry in &entries {
            let pages = store
                .list_module_pages(&entry.version_id, &entry.language)
                .ok()?;
            fingerprints.extend(pages.iter().map(|page| page.fingerprint.clone()));
        }
        Some(fingerprints)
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
            }
        }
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

    /// 提交到演示 (user ruling 2026-11-27): the LOCAL submit —
    /// pin an index's current resolution into THIS library's
    /// own showroom list （本地演示）. Purely local: no network,
    /// no login, no server. The pin set is the main branch
    /// head commit's entries resolved now (follow-latest
    /// resolves to the current latest, locked entries to their
    /// locked version), written through set_showroom_pins —
    /// the same pinning the organization landing uses.
    /// Re-submitting the same index UPDATES the standing row
    /// (re-pointed at the new head, pins rewritten, title
    /// follows the index) instead of adding a duplicate —
    /// the registered repeat-submission rule for this line.
    /// Returns the showroom row id.
    pub fn submit_index_to_local_showroom(&self, index_id: &str) -> Result<String, String> {
        let store = self.store.lock().unwrap();
        let index = store.get_index(index_id)?;
        let head = store
            .branch_head(index_id, "main")?
            .ok_or_else(|| "索引尚无提交，无法提交到演示".to_string())?;
        let commit = store.get_commit(&head)?;
        if commit.entries.is_empty() {
            return Err("索引没有条目，无法提交到演示".into());
        }
        let rows = resolved_entries_pinned(&store, &commit, &[]);
        let mut pins: Vec<String> = Vec::new();
        for row in &rows {
            let vid = row
                .get("resolved")
                .and_then(|r| r.get("id"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if vid.is_empty() {
                return Err("有条目暂无可用版本，无法提交到演示".into());
            }
            pins.push(vid.to_string());
        }
        let existing = store
            .list_showroom(None)?
            .into_iter()
            .find(|it| it.source_index_id.as_deref() == Some(index_id));
        match existing {
            Some(rec) => {
                store.update_showroom_commit(&rec.id, &index.name, &head)?;
                store.set_showroom_pins(&rec.id, &head, &pins)?;
                Ok(rec.id)
            }
            None => {
                let rec = store.insert_showroom(
                    &index.name,
                    "",
                    Some(index_id),
                    Some(&head),
                    &self.owner.display_name,
                    "live",
                    None,
                    qimu_core::store::SCOPE_ORG_PUBLIC,
                )?;
                store.set_showroom_pins(&rec.id, &head, &pins)?;
                Ok(rec.id)
            }
        }
    }

    /// 提交到演示，canonical 版 (line SR1-b): the LOCAL submit
    /// of a canonical module index through SR1-a's canonical
    /// entry — the standing row anchors on (module index,
    /// frozen commit), the publish freeze lands on the
    /// index's `module_index_pins` board, and NO legacy
    /// `showroom_pins` are written. The commit frozen is the
    /// caller's named commit (validated to belong to the
    /// index) or the index's main-branch head. Re-submitting
    /// the same index UPDATES the standing canon-anchored row
    /// (re-anchored at the new commit, title follows the
    /// index, board re-frozen) instead of adding a duplicate
    /// — the same registered repeat-submission rule the
    /// legacy local submit above follows, through
    /// `update_showroom_canon_anchor` rather than the
    /// legacy-anchor-only `update_showroom_commit`. The pin
    /// freeze runs before the row write, so a freeze failure
    /// leaves no row behind (the server handler inserts
    /// first; the local face keeps its own order — the final
    /// state is the same). Returns the row in exactly the
    /// shape `list_local_showroom` feeds the wall.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_module_index_to_local_showroom(
        &self,
        index_id: &str,
        title: Option<&str>,
        intro: Option<&str>,
        canon_commit_id: Option<&str>,
        folder_id: Option<&str>,
        folder_name: Option<&str>,
        scope: Option<&str>,
    ) -> Result<Value, String> {
        let item_id = {
            let mut store = self.store.lock().unwrap();
            let index = store
                .get_module_index(index_id)?
                .ok_or_else(|| "索引不存在".to_string())?;
            let commit_id = match canon_commit_id.filter(|s| !s.is_empty()) {
                Some(cid) => {
                    let commit = store
                        .get_module_index_commit(cid)?
                        .ok_or_else(|| "推送的提交不存在".to_string())?;
                    if commit.index_id != index.id {
                        return Err("推送的提交不属于该索引".into());
                    }
                    commit.id
                }
                None => store
                    .get_module_index_branch_head(index_id, "main")?
                    .ok_or_else(|| {
                        "请先在索引中提交内容，再推送到演示厅".to_string()
                    })?,
            };
            // Relay-model filing, mirrored from the server
            // handler: a pointed id wins; otherwise the
            // carried folder name resolves against this
            // library's showroom tree.
            let resolved_folder = match folder_name {
                Some(n) if !n.trim().is_empty() => {
                    store.folder_id_by_name("showroom", n)?
                }
                _ => None,
            };
            let folder = match folder_id {
                Some(f) if !f.is_empty() => {
                    if !store.showroom_folder_ok(f)? {
                        return Err("目标文件夹不存在（须为演示厅目录）".into());
                    }
                    Some(f)
                }
                _ => resolved_folder.as_deref(),
            };
            let scope = store.validate_showroom_scope(
                scope.unwrap_or(qimu_core::store::SCOPE_ORG_PUBLIC),
                &self.owner.id,
            )?;
            let title = title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(&index.name);
            // The canonical publish freeze: the index's pin
            // board now holds this commit's resolved versions.
            store.set_module_index_pins(index_id, &commit_id)?;
            let existing = store
                .list_showroom(None)?
                .into_iter()
                .find(|it| it.canon_index_id.as_deref() == Some(index_id));
            match existing {
                Some(rec) => {
                    store.update_showroom_canon_anchor(&rec.id, title, &commit_id)?;
                    rec.id
                }
                None => {
                    store
                        .insert_showroom_canonical(
                            title,
                            intro.unwrap_or(""),
                            index_id,
                            &commit_id,
                            &self.owner.display_name,
                            "live",
                            folder,
                            &scope,
                        )?
                        .id
                }
            }
        };
        self.list_local_showroom(None)
            .into_iter()
            .find(|v| v.get("id").and_then(|x| x.as_str()) == Some(item_id.as_str()))
            .ok_or_else(|| "已提交到演示，但在本地演示列表中未找到".to_string())
    }

    /// One-lock snapshot of the four working-data lists
    /// (folders / groups / units / indexes — the same shapes the
    /// individual list methods return), taken with `try_lock`:
    /// when the store is busy — an import worker holding it
    /// through a stage — this returns None instead of queueing
    /// behind the lock. The import `Opened` beat refreshes
    /// through here so the UI thread never parks on the import's
    /// lock (see `App::refresh_opened` in main.rs).
    pub fn try_snapshot(&self) -> Option<(Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>)> {
        let store = self.store.try_lock().ok()?;
        let folders = store.list_folders().map(values_of).unwrap_or_default();
        let groups = store.list_groups().map(values_of).unwrap_or_default();
        let units: Vec<Value> = store
            .list_units(None)
            .unwrap_or_default()
            .iter()
            .map(|u| unit_json(&store, u))
            .collect();
        let indexes = store.list_indexes(None).map(values_of).unwrap_or_default();
        Some((folders, groups, units, indexes))
    }

    /// GET /v1/units shape: the server's `unit_json` wrapper —
    /// `{unit, renditions: [{rendition, latest, versions}]}`.
    /// (The REST list endpoint leaves `versions` empty and only
    /// its detail endpoint fills it; the local face fills it in
    /// both — P1 — because the version strips read it from the
    /// list data.)
    pub fn list_units(&self) -> Vec<Value> {
        let store = self.lock_timed("list_units");
        let units = store.list_units(None).unwrap_or_default();
        units.iter().map(|u| unit_json(&store, u)).collect()
    }

    // ---------- undo snapshots & restores (client Ctrl+Z) ----------
    //
    // The typed faces of the core store's undo support (see
    // Store::snapshot_unit_positions and neighbours). The App's
    // session undo stack captures pre-operation snapshots
    // through the snapshot faces BEFORE an operation runs and
    // hands them to the restore faces when the user undoes it;
    // a restore's Err is the guard's refusal wording, shown to
    // the user verbatim.

    pub fn undo_snapshot_unit_positions(&self) -> Vec<UnitPosition> {
        let store = self.store.lock().unwrap();
        store.snapshot_unit_positions().unwrap_or_default()
    }

    /// Guarded position restore (multi-open §4.5): `expect` is
    /// the post-operation image the undo entry recorded; core
    /// compares the library's current positions against it and
    /// refuses — writing nothing — when another window has
    /// moved a unit since, instead of blindly overwriting the
    /// newer order. The refusal Err is shown to the user
    /// verbatim, like every other restore guard's.
    pub fn undo_restore_unit_positions_checked(
        &self,
        rows: &[UnitPosition],
        expect: &[UnitPosition],
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.restore_unit_positions_checked(rows, expect)
    }

    /// Every index's overview seat (the index drag reseat's
    /// undo capture — see Store::snapshot_index_positions).
    pub fn undo_snapshot_index_positions(&self) -> Vec<IndexPosition> {
        let store = self.store.lock().unwrap();
        store.snapshot_index_positions().unwrap_or_default()
    }

    /// Guarded seat restore (multi-open §4.5): `expect` is
    /// the post-reseat image the undo entry recorded; core
    /// refuses — writing nothing — when another window has
    /// reseated an index since. The refusal Err is shown to
    /// the user verbatim, like the unit positions guard's.
    pub fn undo_restore_index_positions_checked(
        &self,
        rows: &[IndexPosition],
        expect: &[IndexPosition],
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.restore_index_positions_checked(rows, expect)
    }

    pub fn undo_snapshot_unit(&self, unit_id: &str) -> Option<UnitSnapshot> {
        let store = self.store.lock().unwrap();
        store.snapshot_unit(unit_id).ok()
    }

    /// The receiving endpoint for a page move into this
    /// unit, ENSURED (core's ensure_receiving_version): a
    /// blank unit — create_unit's birth shape, no rendition
    /// and no version — grows its lead rendition and an
    /// empty unnumbered working draft on the spot, where
    /// the plain snapshot above answers None and the move
    /// landings used to die. The author is the library
    /// owner, the same hand the other local births sign.
    pub fn ensure_snapshot_working_version(&self, unit_id: &str) -> Option<VersionRowSnap> {
        let store = self.store.lock().unwrap();
        store
            .ensure_receiving_version(unit_id, &self.owner.display_name)
            .ok()
    }

    /// A version's effective language in code form — the
    /// core's binding_lang_of caliber mirrored on public
    /// reads: the version's own stamp first, its rendition's
    /// birth language while the stamp is empty, Chinese when
    /// nothing resolves. The page-move landings use it to
    /// birth the receiving block in the moved pages' own
    /// language line instead of the standing Chinese default.
    /// None only when the version itself cannot be read.
    pub fn version_lang(&self, version_id: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        let version = store.get_version(version_id).ok()?;
        let raw = if version.lang.is_empty() {
            store.get_rendition(&version.rendition_id).ok()?.lang
        } else {
            version.lang.clone()
        };
        let code = crate::content_detail::lang_code_of(&raw);
        Some(if code.is_empty() {
            "zh".to_string()
        } else {
            code
        })
    }

    pub fn undo_snapshot_version(&self, version_id: &str) -> Option<VersionRowSnap> {
        let store = self.store.lock().unwrap();
        store.snapshot_version_row(version_id).ok()
    }

    pub fn undo_merge(
        &self,
        source: &UnitSnapshot,
        pre: &VersionRowSnap,
        post: &VersionRowSnap,
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_merge(source, pre, post, rebinds)
    }

    /// 缝位新建版本 (user ruling 2026-12-02): the whole
    /// rendition line, verbatim with display positions — the
    /// insert's undo capture, taken before and after.
    pub fn undo_snapshot_version_line(
        &self,
        rendition_id: &str,
    ) -> Option<Vec<VersionLineSnap>> {
        let store = self.store.lock().unwrap();
        store.snapshot_version_line(rendition_id).ok()
    }

    pub fn undo_insert_version_at(
        &self,
        created_id: &str,
        pre: &[VersionLineSnap],
        post: &[VersionLineSnap],
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_insert_version_at(
            created_id,
            pre,
            post,
            &self.owner.display_name,
        )
    }

    pub fn redo_insert_version_at(
        &self,
        created_id: &str,
        pre: &[VersionLineSnap],
        post: &[VersionLineSnap],
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_insert_version_at(
            created_id,
            pre,
            post,
            &self.owner.display_name,
        )
    }

    /// Page-entity merge undo (fingerprint phase 2): the
    /// core alias rollback — no snapshot rides along because
    /// the store's variant row IS the loser's pre-image.
    pub fn page_merge_undo(&self, loser_id: &str) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_page_merge(loser_id).map(|_| ())
    }

    /// Page-entity merge redo: re-apply the merge under the
    /// store's own guards (same-page, live pin) with this
    /// library's owner as author.
    pub fn page_merge_redo(&self, winner_id: &str, loser_id: &str) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store
            .merge_pages(winner_id, loser_id, &self.owner.display_name)
            .map(|_| ())
    }

    pub fn undo_trash_find(&self, kind: &str, object_id: &str) -> Option<TrashRec> {
        let store = self.store.lock().unwrap();
        store.trash_find(kind, object_id).ok().flatten()
    }

    pub fn undo_trash_restore(&self, rows: &[TrashRec]) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_trash_restore(rows)
    }

    pub fn undo_snapshot_folder_positions(&self, scope: &str) -> Vec<FolderPosition> {
        let store = self.store.lock().unwrap();
        store.snapshot_folder_positions(scope).unwrap_or_default()
    }

    /// Guarded folder-position restore (multi-open §4.5): the
    /// folder-tree twin of `undo_restore_unit_positions_checked`.
    pub fn undo_restore_folder_positions_checked(
        &self,
        rows: &[FolderPosition],
        expect: &[FolderPosition],
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.restore_folder_positions_checked(rows, expect)
    }

    pub fn undo_snapshot_folder_delete(
        &self,
        id: &str,
        trash_mode: bool,
    ) -> Option<FolderDeleteSnapshot> {
        let store = self.store.lock().unwrap();
        let mode = if trash_mode {
            FolderDeleteMode::Trash
        } else {
            FolderDeleteMode::Lift
        };
        store.snapshot_folder_delete(id, mode).ok()
    }

    pub fn undo_restore_folder_delete(
        &self,
        snap: &FolderDeleteSnapshot,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.restore_folder_delete(snap)
    }

    pub fn undo_folder_has_contents(&self, id: &str) -> bool {
        let store = self.store.lock().unwrap();
        store.folder_has_contents(id).unwrap_or(true)
    }

    // ---------- redo captures & restores (client Ctrl+Y) ----------
    //
    // The symmetric faces of the undo support above: an undo
    // captures the CURRENT (post-operation) state through these
    // before it restores the pre-image, and a redo hands its
    // entry to the matching restore — which is direction-free,
    // so several undo faces serve both ways and only the
    // genuinely forward restores are new in core.

    pub fn redo_snapshot_folder_row(&self, id: &str) -> Option<FolderRec> {
        let store = self.store.lock().unwrap();
        store.snapshot_folder_row(id).ok().flatten()
    }

    pub fn redo_restore_folder_row(&self, f: &FolderRec) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.restore_folder_row(f)
    }

    pub fn redo_snapshot_version_page_ids(&self, version_id: &str) -> Option<Vec<String>> {
        let store = self.store.lock().unwrap();
        store.snapshot_version_page_ids(version_id).ok()
    }

    pub fn redo_merge(
        &self,
        source: &UnitSnapshot,
        pre: &VersionRowSnap,
        post: &VersionRowSnap,
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_merge(source, pre, post, rebinds)
    }

    /// Whole-card merge into new drafts (user ruling
    /// 2026-12-02; one draft per source language line
    /// since 2026-12-03): the undo deletes the born
    /// drafts and resurrects the source; the redo
    /// re-inserts the drafts verbatim and dissolves the
    /// source again.
    pub fn undo_merge_new_draft(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_merge_new_draft(source, created, rebinds)
    }

    pub fn redo_merge_new_draft(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_merge_new_draft(source, created, rebinds)
    }

    /// Whole-unit card merge (merge model of user
    /// ruling 2026-12-05): the undo moves every version
    /// the gesture moved back to the source, drops the
    /// renditions the merge created once they stand
    /// empty, and resurrects the source; the redo
    /// re-creates the renditions, returns the versions
    /// to their after-images and dissolves the source
    /// again.
    pub fn undo_merge_into_target(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_merge_into_target(source, created, created_renditions, rebinds)
    }

    pub fn redo_merge_into_target(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_merge_into_target(source, created, created_renditions, rebinds)
    }

    /// 「简单绑定」 combo undo/redo (user ruling
    /// 2026-12-05 16:19): one Ctrl+Z rolls the whole
    /// chain back — the formalize is unwound to the
    /// merge's draft after-image and the merge undo
    /// proper follows; the redo re-applies the merge
    /// and formalizes again onto the anchor's number.
    pub fn undo_simple_bind(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
        published_version_id: &str,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_simple_bind(
            source,
            created,
            created_renditions,
            rebinds,
            published_version_id,
        )
    }

    pub fn redo_simple_bind(
        &self,
        source: &UnitSnapshot,
        created: &[VersionRowSnap],
        created_renditions: &[RenditionRec],
        rebinds: &MergeRebinds,
        published_version_id: &str,
        anchor_version_id: &str,
        author: &str,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_simple_bind(
            source,
            created,
            created_renditions,
            rebinds,
            published_version_id,
            anchor_version_id,
            author,
        )
    }

    /// Language-line split-out (user ruling 2026-12-03):
    /// the undo dissolves the split-out module and returns
    /// every moved version, record and reference to the
    /// source module; the redo re-applies the recorded
    /// split. Both consume the split's own record under
    /// the core's snapshot-equality guards.
    pub fn undo_split_out_language_line(
        &self,
        record: &SplitOutRecord,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_split_out_language_line(record)
    }

    pub fn redo_split_out_language_line(
        &self,
        record: &SplitOutRecord,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_split_out_language_line(record)
    }

    /// One rendition row by id (the whole-unit merge's
    /// undo capture: the renditions the merge
    /// created, taken right after the merge landed).
    pub fn undo_snapshot_rendition(&self, rendition_id: &str) -> Option<RenditionRec> {
        let store = self.store.lock().unwrap();
        store.get_rendition(rendition_id).ok()
    }

    /// Version-card merge (user ruling 2026-12-03): the
    /// source version's full undo capture — row, tags and
    /// bindings — taken before the merge dissolves it.
    pub fn undo_snapshot_version_full(
        &self,
        version_id: &str,
    ) -> Option<(VersionRowSnap, Vec<VerTagRec>, Vec<PageBindingRec>)> {
        let store = self.store.lock().unwrap();
        store.snapshot_version_full(version_id).ok()
    }

    pub fn undo_merge_version(
        &self,
        src: &VersionRowSnap,
        tags: &[VerTagRec],
        bindings: &[PageBindingRec],
        dst_pre: &VersionRowSnap,
        dst_post: &VersionRowSnap,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.undo_merge_version(src, tags, bindings, dst_pre, dst_post)
    }

    pub fn redo_merge_version(
        &self,
        src: &VersionRowSnap,
        tags: &[VerTagRec],
        bindings: &[PageBindingRec],
        dst_pre: &VersionRowSnap,
        dst_post: &VersionRowSnap,
    ) -> Result<(), String> {
        let store = self.store.lock().unwrap();
        store.redo_merge_version(src, tags, bindings, dst_pre, dst_post)
    }

    pub fn redo_trash_apply(&self, rows: &[TrashRec]) -> Result<Vec<TrashRec>, String> {
        let store = self.store.lock().unwrap();
        store.redo_trash_apply(rows)
    }

    /// Re-run a folder delete the undo reversed; `deleted_by`
    /// follows the local dispatch's own delete arm (the library
    /// owner's display name).
    pub fn redo_folder_delete(
        &self,
        snap: &FolderDeleteSnapshot,
    ) -> Result<FolderDeleteSnapshot, String> {
        let store = self.store.lock().unwrap();
        store.redo_folder_delete(snap, &self.owner.display_name)
    }

    /// The version's fragment PPTX bytes from the local store
    /// (the same read the server's thumb and edit-preview handlers
    /// perform). None when the version is not in this library.
    pub fn version_fragment(&self, version_id: &str) -> Option<Vec<u8>> {
        let store = self.store.lock().unwrap();
        let ver = store.get_version(version_id).ok()?;
        store.version_fragment_bytes(&ver).ok()
    }

    /// An attachment's bytes from the local CAS (the read the
    /// server's download handler performs). None when the
    /// attachment is not in this library — the PDF preview's
    /// worker thread then falls back to the server download,
    /// exactly like thumbnails do (T0 pattern).
    pub fn attachment_bytes(&self, att_id: &str) -> Option<Vec<u8>> {
        let store = self.store.lock().unwrap();
        let rec = store.get_attachment(att_id).ok()?;
        store.file_get(&rec.hash).ok()
    }

    /// Assemble one showroom item's deck from this library,
    /// mirroring the server's export funnel step for step (handler
    /// `export_showroom_pdf` + `build_export`): the item's commit
    /// (pinned `commit_id`, else the source index's main head)
    /// supplies the entries, with the item's publish pins applied;
    /// each entry resolves to a version whose
    /// pages are taken from its page-reference sequence and
    /// excerpted; speaker scripts are written
    /// back into the notes pages when `include_notes`; personal
    /// placeholders resolve against the company profile + the
    /// library owner's profile (kind "personal", the only kind the
    /// client requests) and a missing value blocks the export with
    /// the server's message; the manifest is embedded exactly as
    /// the server embeds it. Returns the deck bytes and the deck's
    /// page count.
    ///
    /// A canon-anchored item (line SR1-a) assembles from its
    /// canonical anchor instead: the pin board's resolved
    /// entries, each entry's resolved version's page sequence
    /// in reference order, bytes from the canonical content
    /// channel — the same snapshot the server's canonical
    /// export funnel takes (line SR1-c), so a local assembly
    /// and a server assembly of the same item cannot disagree.
    ///
    /// `None` when the item (or its source index) is not in this
    /// library at all — the deck is not local and the caller keeps
    /// the server path. `Some(Err)` is a local verdict on local
    /// data; the caller still falls back to the server path, whose
    /// answer on the same data is the same.
    pub fn assemble_showroom_deck(
        &self,
        item_id: &str,
        include_notes: bool,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        let store = self.store.lock().unwrap();
        let item = match store.get_showroom(item_id) {
            Ok(Some(it)) => it,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        let idx_id = match (&item.source_index_id, &item.canon_index_id) {
            (Some(id), _) => id.clone(),
            (None, Some(id)) => id.clone(),
            (None, None) => return None,
        };
        let t0 = std::time::Instant::now();
        let run = || -> Result<(Vec<u8>, i64), String> {
            let mut pkgs: Vec<Package> = Vec::new();
            let mut bindings: Vec<Binding> = Vec::new();
            let mut binding_scripts: Vec<Vec<String>> = Vec::new();
            let commit_id = if let Some(canon_index_id) = &item.canon_index_id {
                let entries = store.read_showroom_canon_entries(
                    canon_index_id,
                    item.canon_commit_id.as_deref(),
                    None,
                )?;
                let (canon_pkgs, canon_bindings, canon_scripts) =
                    store.canon_export_material(&entries)?;
                pkgs = canon_pkgs;
                bindings = canon_bindings;
                binding_scripts = canon_scripts;
                item.canon_commit_id.clone().unwrap_or_default()
            } else {
                let commit = match &item.commit_id {
                    Some(cid) => store.get_commit(cid)?,
                    None => {
                        let head = store
                            .branch_head(&idx_id, "main")?
                            .ok_or_else(|| "来源索引尚无提交".to_string())?;
                        store.get_commit(&head)?
                    }
                };
                // Publish pins applied, mirroring the server's
                // export funnel: the item assembles its confirmed
                // formal version, not today's follow-latest drift.
                let entries = store.pinned_commit_entries(&item, &commit)?;
                for e in &entries {
                    let version = store
                        .resolve_entry_version(e)?
                        .ok_or_else(|| "有条目无法解析到版本（模块尚无已发布版本）".to_string())?;
                    let singles = store.version_page_packages(&version)?;
                    let chosen: Vec<usize> = match &e.excerpt_slots {
                        Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
                        None => (0..singles.len()).collect(),
                    };
                    let mut fps = Vec::new();
                    let mut scripts = Vec::new();
                    for i in &chosen {
                        if let Some(p) = version.pages.get(*i) {
                            fps.push(p.fp.clone());
                        }
                        scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
                        pkgs.push(singles[*i].clone());
                    }
                    binding_scripts.push(scripts);
                    bindings.push(Binding {
                        unit_id: e.unit_id.0.clone(),
                        rendition_id: e.rendition_id.0.clone(),
                        version_id: version.id.clone(),
                        version_semver: version.semver.clone(),
                        page_fps: fps,
                    });
                }
                commit.id.clone()
            };
            if pkgs.is_empty() {
                return Err(tr("没有可导出的页面").into());
            }
            let page_count = pkgs.len() as i64;
            let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
            // Media compression (derivative line): registered
            // derivatives replace their originals in the
            // assembled copy only; the library is untouched.
            store.apply_media_derivatives(&mut assembled)?;
            // Layout pruning (user ruling 2026-12-02): only the
            // slide layouts the exported slides actually use stay
            // in the file; the rest of the master family stays in
            // the library.
            qimu_core::assemble::prune_unused_layouts(&mut assembled);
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
            // Personal binding (§3.14), kind "personal" with the
            // library owner as the exporter (the server substitutes
            // the requesting user; in the local library that is the
            // owner). Company tokens are mapped exactly as the
            // server maps them; a placeholder with no value blocks
            // the export — never fill with someone else's data.
            let mut values: BTreeMap<String, String> = BTreeMap::new();
            for (k, v) in store.company_profile()? {
                let token = match k.as_str() {
                    "phone" => "company_phone",
                    "website" => "company_website",
                    "address" => "company_address",
                    "gongzhonghao" => "company_gongzhonghao",
                    _ => continue,
                };
                if !v.is_empty() {
                    values.insert(token.to_string(), v);
                }
            }
            values.insert("name".to_string(), self.owner.display_name.clone());
            for (k, v) in store.profile(&self.owner.id)? {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            let missing = qimu_core::personalize::substitute(&mut assembled, &values, &[]);
            if !missing.is_empty() {
                return Err(format!(
                    "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                    missing.join("、")
                ));
            }
            let deck = assembled.to_bytes()?;
            let manifest = Manifest {
                deck_id: qimu_core::auth::new_id("deck"),
                kind: "personal".to_string(),
                source: Some(SourceRef {
                    index_id: idx_id.clone(),
                    branch: "main".to_string(),
                    commit_id,
                    tag: None,
                }),
                exported_ms: qimu_core::auth::now_ms(),
                bindings,
            };
            let deck = qimu_core::manifest::embed_manifest(&deck, &manifest)?;
            Ok((deck, page_count))
        };
        let out = run();
        crate::perf_log(&format!(
            "show.byte assemble_showroom item={} ms={}",
            item_id,
            t0.elapsed().as_millis()
        ));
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
        let store = self.store.lock().unwrap();
        let held = match ref_kind {
            "module_index" => {
                matches!(store.get_module_index(ref_id), Ok(Some(_)))
            }
            "module_version" => {
                matches!(store.get_module_version(ref_id), Ok(Some(_)))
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
            sort: 0,
            created_ms: 0,
        };
        let run = || -> Result<(Vec<u8>, i64), String> {
            let (pkgs, _bindings, binding_scripts) =
                store.product_material_export(&material, None)?.ok_or_else(|| {
                    "该材料不是 canonical 引用".to_string()
                })?;
            if pkgs.is_empty() {
                return Err(tr("没有可导出的页面").into());
            }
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

    /// Assemble ONE content-block version's deck from this library
    /// (views unification, user ruling 2026-11-25): a version is a
    /// frozen page sequence — an index of one block — so opening it
    /// in the bottom-bar views resolves exactly the way
    /// `assemble_showroom_deck` resolves one entry: the version's
    /// page-reference sequence supplies the page packages in order
    /// and its speaker scripts are written back as notes (scripts
    /// live in the DB and are edited there; the stored fragment is
    /// never rewritten by a script save, so the notes must come
    /// from `version.scripts`, never from the fragment alone).
    ///
    /// Deliberately NOT an export: no manifest is embedded and no
    /// personalization runs — the views open the working-data block
    /// as it stands, placeholders and all, exactly what the page
    /// editor shows. `None` when the version is not in this
    /// library; the caller then takes the REST fragment path.
    pub fn assemble_version_deck(
        &self,
        version_id: &str,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        // 106 freeze fix (2026-12-02; diagnosis qimu-106hang2):
        // this read used to open with the store Mutex's
        // unbounded lock(). The wait was never this function's
        // own work — it was the lock HOLDER's step, and batch12
        // stretched a holder step's worst case (30s busy
        // timeout x the dispatch whole-call retry, with new
        // background writers) to minutes, freezing the UI
        // thread that opens the editor. A version's data is
        // frozen, so the read now runs on an independent
        // read-only connection under one SQLite read snapshot
        // (Store::version_snapshot) and never queues behind
        // in-process writers; WAL keeps the read itself
        // wait-free against other processes' writers too. If
        // the read-only open itself fails, the original locked
        // read runs instead (the fallback arm below), so the
        // outcome — including the not-in-this-library None —
        // surfaces identically. Two boundings ride along
        // (2026-12-02): the open's failure is logged verbatim
        // (it is the one piece of evidence that says WHY this
        // machine cannot open read-only), and the fallback's
        // lock wait is deadline-bounded instead of an
        // unbounded lock() — see ASSEMBLE_LOCK_FALLBACK_TIMEOUT.
        let t0 = std::time::Instant::now();
        let t_open = std::time::Instant::now();
        let snap = match Store::open_readonly(&self.root) {
            Ok(reader) => {
                let t_snap = std::time::Instant::now();
                let r = reader.version_snapshot(version_id);
                crate::perf_log(&format!(
                    "assemble.read version={} readonly_open_ms={} snapshot_ms={} outcome={}",
                    version_id,
                    t_open.elapsed().as_millis(),
                    t_snap.elapsed().as_millis(),
                    match &r {
                        Ok(Some(_)) => "hit",
                        Ok(None) => "miss",
                        Err(_) => "err",
                    }
                ));
                r
            }
            Err(open_err) => {
                crate::perf_log(&format!(
                    "assemble.read version={} readonly_open FAILED after {}ms: {}; locked-read fallback (bounded {}s)",
                    version_id,
                    t_open.elapsed().as_millis(),
                    open_err,
                    ASSEMBLE_LOCK_FALLBACK_TIMEOUT.as_secs()
                ));
                let t_wait = std::time::Instant::now();
                let locked = loop {
                    match self.store.try_lock() {
                        Ok(g) => break Ok(g),
                        Err(std::sync::TryLockError::Poisoned(_)) => {
                            break Err(format!(
                                "本地库读取失败：只读打开失败（{open_err}），回落读取时连接锁已损坏"
                            ));
                        }
                        Err(std::sync::TryLockError::WouldBlock) => {
                            if t_wait.elapsed() > ASSEMBLE_LOCK_FALLBACK_TIMEOUT {
                                break Err(format!(
                                    "本地库读取超时：只读打开失败（{open_err}），回落读取等待连接锁超过 {} 秒",
                                    ASSEMBLE_LOCK_FALLBACK_TIMEOUT.as_secs()
                                ));
                            }
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                    }
                };
                match locked {
                    Ok(store) => {
                        crate::perf_log(&format!(
                            "assemble.read version={} fallback lock acquired after {}ms",
                            version_id,
                            t_wait.elapsed().as_millis()
                        ));
                        match store.get_version(version_id) {
                            Ok(v) => store.version_page_packages(&v).map(|pkgs| Some((v, pkgs))),
                            Err(_) => Ok(None),
                        }
                    }
                    Err(msg) => Err(msg),
                }
            }
        };
        let (version, singles) = match snap {
            Ok(Some(pair)) => pair,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        let run = || -> Result<(Vec<u8>, i64), String> {
            if singles.is_empty() {
                return Err("没有可打开的页面".into());
            }
            let page_count = singles.len() as i64;
            let mut assembled = qimu_core::assemble::assemble(&singles)?;
            for (slot, script) in version.scripts.iter().enumerate() {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, slot, script);
                }
            }
            let deck = assembled.to_bytes()?;
            Ok((deck, page_count))
        };
        let t_run = std::time::Instant::now();
        let out = run();
        crate::perf_log(&format!(
            "assemble.run version={} ms={} outcome={}",
            version_id,
            t_run.elapsed().as_millis(),
            if out.is_ok() { "ok" } else { "err" }
        ));
        crate::perf_log(&format!(
            "show.byte assemble_version version={} ms={}",
            version_id,
            t0.elapsed().as_millis()
        ));
        Some(out)
    }

    /// Assemble one local index's deck for the bottom-bar views
    /// (views unification, user ruling 2026-11-25): the branch head
    /// commit's entries, resolved and assembled by the very same
    /// `build_deck_local` the index export dispatch arm runs —
    /// same follow/locked resolution, same personalization
    /// verdicts, kind "personal", notes included — but WITHOUT
    /// registering an export record: opening a view is not an
    /// export. `None` when the index is not in this library; the
    /// caller then takes the REST export path.
    pub fn assemble_index_deck(
        &self,
        index_id: &str,
        branch: &str,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        let store = self.store.lock().unwrap();
        if store.get_index(index_id).is_err() {
            return None;
        }
        let t0 = std::time::Instant::now();
        let run = || -> Result<(Vec<u8>, i64), String> {
            let head = store
                .branch_head(index_id, branch)?
                .ok_or_else(|| "分支尚无提交".to_string())?;
            let commit = store.get_commit(&head)?;
            let source = SourceRef {
                index_id: index_id.to_string(),
                branch: branch.to_string(),
                commit_id: commit.id.clone(),
                tag: None,
            };
            let (deck, _manifest, page_count) = build_deck_local(
                &store,
                &self.owner,
                &commit.entries,
                Some(source),
                "personal",
                true,
            )?;
            Ok((deck, page_count))
        };
        let out = run();
        crate::perf_log(&format!(
            "show.byte assemble_index index={} ms={}",
            index_id,
            t0.elapsed().as_millis()
        ));
        Some(out)
    }

    /// Assemble a deck from explicit version page selections
    /// (selection export, #30 / #31 / #105 — user ruling
    /// 2026-12-02): each spec's version pinned whole or
    /// excerpted to its slots, the specs concatenated in the
    /// given order, assembled by the very same
    /// `build_deck_local` the index export dispatch arm runs
    /// (unit_pages_entries' locked + excerpt entries, kind
    /// "personal", notes included) — media derivatives,
    /// layout pruning and the personalization verdicts all
    /// ride along, and the manifest is embedded exactly as
    /// an index export embeds it. `None` when the first
    /// spec's unit is not in this library; the caller then
    /// takes the export-pages route.
    pub fn assemble_unit_pages_deck(
        &self,
        specs: &[UnitPagesSpec],
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        let store = self.store.lock().unwrap();
        let first = specs.first()?;
        if store.get_unit(&first.unit_id).is_err() {
            return None;
        }
        let t0 = std::time::Instant::now();
        let run = || -> Result<(Vec<u8>, i64), String> {
            let entries = unit_pages_entries(&store, specs)?;
            let (deck, _manifest, page_count) =
                build_deck_local(&store, &self.owner, &entries, None, "personal", true)?;
            Ok((deck, page_count))
        };
        let out = run();
        crate::perf_log(&format!(
            "show.byte assemble_unit_pages specs={} ms={}",
            specs.len(),
            t0.elapsed().as_millis()
        ));
        Some(out)
    }

    /// Assemble a deck from an explicit resolved page set
    /// (switched-view export, langswitch follow-up — user
    /// ruling 2026-12-03): the display pages of an index or
    /// deck detail standing in a switched language view, in
    /// display order, assembled by the very same
    /// `build_deck_local` the index export dispatch arm runs
    /// (entry_set_entries' locked entries, kind "personal",
    /// the caller's notes choice) — media derivatives,
    /// layout pruning and the personalization verdicts all
    /// ride along. `None` when the set is empty or its first
    /// page's version is not in this library; the caller
    /// then takes the export-entries route.
    pub fn assemble_entry_set_deck(
        &self,
        pages: &[EntrySetPage],
        include_notes: bool,
    ) -> Option<Result<(Vec<u8>, i64), String>> {
        let store = self.store.lock().unwrap();
        let first = pages.first()?;
        if store.get_version(&first.version_id).is_err() {
            return None;
        }
        let t0 = std::time::Instant::now();
        let run = || -> Result<(Vec<u8>, i64), String> {
            let entries = entry_set_entries(&store, pages)?;
            let (deck, _manifest, page_count) = build_deck_local(
                &store,
                &self.owner,
                &entries,
                None,
                "personal",
                include_notes,
            )?;
            Ok((deck, page_count))
        };
        let out = run();
        crate::perf_log(&format!(
            "show.byte assemble_entry_set pages={} ms={}",
            pages.len(),
            t0.elapsed().as_millis()
        ));
        Some(out)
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

    /// The showroom item's deck as a direct spec: publish
    /// pins, excerpt positions and the personal binding,
    /// exactly as `assemble_showroom_deck` resolves them,
    /// minus the assembly, the notes writes and the manifest
    /// (a show is not an export). Per-page scripts ride only
    /// when `include_notes`, as there. `None` when the item
    /// or its source index is not local — and also when any
    /// chosen page cannot be resolved to its page entity:
    /// the byte road's legacy fragment fallback may still
    /// serve those, and the direct road never mixes.
    pub fn showroom_deck_spec(
        &self,
        item_id: &str,
        include_notes: bool,
    ) -> Option<Result<crate::direct_show::ShowDeckSpec, String>> {
        let store = self.store.lock().unwrap();
        let item = match store.get_showroom(item_id) {
            Ok(Some(it)) => it,
            Ok(None) => return None,
            Err(e) => return Some(Err(e)),
        };
        let idx_id = item.source_index_id.clone()?;
        let run = || -> Result<Option<crate::direct_show::ShowDeckSpec>, String> {
            let commit = match &item.commit_id {
                Some(cid) => store.get_commit(cid)?,
                None => {
                    let head = store
                        .branch_head(&idx_id, "main")?
                        .ok_or_else(|| "来源索引尚无提交".to_string())?;
                    store.get_commit(&head)?
                }
            };
            let entries = store.pinned_commit_entries(&item, &commit)?;
            let mut spec = entries_deck_spec(&store, &self.owner, &entries)?;
            if !include_notes {
                if let Some(spec) = &mut spec {
                    spec.scripts.iter_mut().for_each(|s| s.clear());
                }
            }
            Ok(spec)
        };
        match run() {
            Ok(spec) => spec.map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    /// One content-block version's deck as a direct spec:
    /// the version's page sequence with its DB scripts, no
    /// personalization — `assemble_version_deck`'s
    /// resolution, minus the assembly. `None` when the
    /// version is not in this library, has no page
    /// references at all, or any page cannot be resolved
    /// to its entity (the byte road's fragment fallback
    /// may still serve those).
    pub fn version_deck_spec(
        &self,
        version_id: &str,
    ) -> Option<Result<crate::direct_show::ShowDeckSpec, String>> {
        let store = self.store.lock().unwrap();
        let version = match store.get_version(version_id) {
            Ok(v) => v,
            Err(_) => return None,
        };
        if version.pages.is_empty() {
            return None;
        }
        let chosen: Vec<usize> = (0..version.pages.len()).collect();
        let resolved = spec_pages_for(&store, &version, &chosen)?;
        let mut pages = Vec::with_capacity(resolved.len());
        for (page, _pkg) in resolved {
            pages.push(page);
        }
        let scripts: Vec<String> = (0..pages.len())
            .map(|i| version.scripts.get(i).cloned().unwrap_or_default())
            .collect();
        Some(Ok(crate::direct_show::ShowDeckSpec {
            pages,
            scripts,
            personalize: None,
        }))
    }

    /// One local index's deck as a direct spec: the branch
    /// head commit's entries resolved exactly as
    /// `assemble_index_deck` resolves them through
    /// `build_deck_local` (kind "personal", notes
    /// included), minus the assembly and the manifest.
    /// `None` when the index is not in this library or any
    /// page cannot be resolved to its entity.
    pub fn index_deck_spec(
        &self,
        index_id: &str,
        branch: &str,
    ) -> Option<Result<crate::direct_show::ShowDeckSpec, String>> {
        let store = self.store.lock().unwrap();
        if store.get_index(index_id).is_err() {
            return None;
        }
        let run = || -> Result<Option<crate::direct_show::ShowDeckSpec>, String> {
            let head = store
                .branch_head(index_id, branch)?
                .ok_or_else(|| "分支尚无提交".to_string())?;
            let commit = store.get_commit(&head)?;
            entries_deck_spec(&store, &self.owner, &commit.entries)
        };
        match run() {
            Ok(spec) => spec.map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    /// One page of one version as a direct spec page (the
    /// multi-select temporary-index door composes these):
    /// the page entity at `slot`. The script is NOT taken
    /// from the version — the caller supplies the note it
    /// resolved for that page, exactly as
    /// `share_pages_bytes` writes the caller's note.
    /// `None` when the page cannot be resolved to its
    /// entity.
    pub fn page_spec_at(
        &self,
        version_id: &str,
        slot: usize,
    ) -> Option<crate::direct_show::SpecPage> {
        let store = self.store.lock().unwrap();
        let version = store.get_version(version_id).ok()?;
        let (page, _pkg) = spec_pages_for(&store, &version, &[slot])?
            .into_iter()
            .next()?;
        Some(page)
    }

    /// The name of the local folder this index lives under
    /// (relay-model filing, user ruling 2026-12-04): a
    /// submission carries it so the server can file the
    /// landed content under its own same-name folder.
    /// `None` when the index is unfiled locally or unknown.
    pub fn index_folder_name(&self, index_id: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        let index = store.get_index(index_id).ok()?;
        let folder_id = index.folder_id?;
        store
            .list_folders_in("index")
            .ok()?
            .into_iter()
            .find(|f| f.id == folder_id)
            .map(|f| f.name)
            .filter(|n| !n.trim().is_empty())
    }

    /// Build the P3 submission package for one local index at the
    /// exact published tag shown by the push preview. The preview's
    /// entry/version pins keep follow-latest entries from drifting to
    /// a newer version between preview and submission. `None` means
    /// the index is organization-side and uses the legacy reference
    /// submission path.
    ///
    /// The package itself is format 2 (line SR3-a manifest
    /// refactor): this seat resolves and checks the entries
    /// against the preview pins, and the shared core sequence
    /// (`Store::build_canon_submission_package` — the same one
    /// the CLI runs) assembles the canonical manifest and the
    /// per-page file set.
    pub fn build_submission_package(
        &self,
        index_id: &str,
        published_tag_id: &str,
        pinned_versions: &[(qimu_core::model::IndexEntry, String)],
    ) -> Option<Result<Value, String>> {
        let store = self.store.lock().unwrap();
        let index = match store.get_index(index_id) {
            Ok(i) => i,
            Err(_) => return None,
        };
        let run = || -> Result<Value, String> {
            let tag = store
                .list_tags(index_id)?
                .into_iter()
                .find(|tag| tag.id == published_tag_id)
                .ok_or_else(|| "发布版本不存在或不属于该索引".to_string())?;
            if tag.branch != "main" {
                return Err("只能推送主分支的发布版本".into());
            }
            let commit = store.get_commit(&tag.commit_id)?;
            let mut remaining = pinned_versions.to_vec();
            let mut resolutions: Vec<(
                qimu_core::model::IndexEntry,
                qimu_core::store::VersionRec,
            )> = Vec::new();
            for e in &commit.entries {
                let position = remaining
                    .iter()
                    .position(|(entry, _)| entry == e)
                    .ok_or_else(|| "推送摘要已过期，请重新读取后再提交".to_string())?;
                let (_, version_id) = remaining.remove(position);
                let version = store.get_version(&version_id)?;
                if version.rendition_id != e.rendition_id.0 {
                    return Err("推送摘要与发布版本不匹配，请重新读取后再提交".into());
                }
                if version.status != "normal" {
                    return Err("推送摘要中的模块版本已失效，请重新发布后再提交".into());
                }
                resolutions.push((e.clone(), version));
            }
            if !remaining.is_empty() {
                return Err("推送摘要与发布版本不匹配，请重新读取后再提交".into());
            }
            let (manifest, files) = store.build_canon_submission_package(
                &index.name,
                &commit.message,
                &resolutions,
            )?;
            let files = files
                .into_iter()
                .map(|(hash, bytes)| (hash, Value::String(crate::b64e(&bytes))))
                .collect::<serde_json::Map<_, _>>();
            Ok(json!({
                "manifest": serde_json::to_value(&manifest).unwrap_or_default(),
                "files": Value::Object(files),
            }))
        };
        Some(run())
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
    /// the temp_cache discipline (fill/hit-triggered,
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

    /// The page entity id of one page of a version in this
    /// library, or None when the version is not local or the page
    /// carries no entity id (a legacy version the migration could
    /// not split).
    pub fn version_page_id(&self, version_id: &str, page: usize) -> Option<String> {
        let store = self.store.lock().unwrap();
        let ver = store.get_version(version_id).ok()?;
        let info = ver.pages.get(page)?;
        if info.id.is_empty() {
            None
        } else {
            Some(info.id.clone())
        }
    }

    /// The version's fragment content hash (the stored
    /// fragment's CAS key): the content-version segment of
    /// the stage render cache key (render-fix 2026-12-03).
    /// It changes exactly when the version's content
    /// changes — an overwrite save keeps the version id but
    /// lands a new fragment under a new hash — so a stage
    /// key carrying it can never hit pre-change pixels.
    /// None when the version is not in this library.
    pub fn version_fragment_hash(&self, version_id: &str) -> Option<String> {
        let store = self.store.lock().unwrap();
        store.version_fragment_hash(version_id).ok().flatten()
    }

    /// The stored single-page package bytes of a page entity.
    pub fn page_package_bytes(&self, page_id: &str) -> Option<Vec<u8>> {
        let store = self.store.lock().unwrap();
        let rec = store.get_page(page_id).ok()??;
        store.file_get(&rec.hash).ok()
    }

    /// Raw file-store bytes by content hash (deck files among
    /// the callers).
    pub fn file_bytes(&self, hash: &str) -> Option<Vec<u8>> {
        let store = self.store.lock().unwrap();
        store.file_get(hash).ok()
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

    /// (units, folders, indexes) counts for the settings diagnostic.
    pub fn counts(&self) -> (usize, usize, usize) {
        let store = self.store.lock().unwrap();
        (
            store.list_units(None).map(|v| v.len()).unwrap_or(0),
            store.list_folders().map(|v| v.len()).unwrap_or(0),
            store.list_indexes(None).map(|v| v.len()).unwrap_or(0),
        )
    }

    /// Snapshot the local library database (`VACUUM INTO`) and all files
    /// under `files/` into `dest`.
    pub fn backup_to(&self, dest: &std::path::Path) -> Result<usize, String> {
        let store = self.lock_timed("backup_to");
        store.backup_to(dest)
    }

    /// The index detail the REST `GET /v1/indexes/{id}` returns for
    /// a named session — `{index, branches, tags, head,
    /// resolved_entries}` — assembled from the local store (the
    /// guest entry funnel does not exist locally: the library is
    /// the owner's own). None when the index is not in this
    /// library. Used by the refresh per-index pass and by the
    /// working-data dispatcher below.
    pub fn index_detail(&self, id: &str, branch: &str) -> Option<Value> {
        let store = self.lock_timed("index_detail");
        let index = store.get_index(id).ok()?;
        let branches = store.list_branches(id).unwrap_or_default();
        let tags = store.list_tags(id).unwrap_or_default();
        let head = store
            .branch_head(id, branch)
            .ok()
            .flatten()
            .and_then(|cid| store.get_commit(&cid).ok());
        let entries = head.as_ref().map(|c| resolved_entries(&store, c));
        Some(json!({
            "index": payload_with_names(
                &store,
                "index",
                &index.id,
                serde_json::to_value(&index).unwrap_or(Value::Null),
            ),
            "branches": branches,
            "tags": serde_json::to_value(&tags).unwrap_or(Value::Null),
            "head": serde_json::to_value(&head).unwrap_or(Value::Null),
            "resolved_entries": entries,
        }))
    }

    /// Resolve one entry anchor's wall-cover presentation
    /// at a target language, through the core counterpart
    /// machinery — the same `lang_switch_resolve` the
    /// index detail's language switch applies, so a wall
    /// cover and the detail face can never disagree about
    /// what a language shows (wall language-follow line,
    /// user ruling 2026-12-04). Returns the version to
    /// present and whether the presentation fell back:
    /// the counterpart version when the entry switches
    /// ("bound"), the anchor itself when the target IS
    /// its own language ("kept", no fallback), and the
    /// anchor itself marked fallen-back when it cannot
    /// switch ("missing" — the preference has no
    /// counterpart, the entry's own language stands in).
    /// None when the anchor version does not stand in
    /// this library at all (a server-held index whose
    /// pages are not local) or the machinery declines:
    /// the caller then falls back to the payload's
    /// own-line answer.
    pub fn index_cover_at_lang(
        &self,
        version_id: &str,
        pages: Option<Vec<String>>,
        target: &str,
        follow_latest: bool,
    ) -> Option<(String, bool)> {
        let store = self.lock_timed("index_cover_at_lang");
        if store.get_version(version_id).is_err() {
            return None;
        }
        // The caller names the entry's caliber
        // (pin-by-number model, user ruling 2026-12-05
        // 13:51): a follow-latest entry's cover presents
        // the target language's own line head, as the
        // detail face's switch does; a bare version
        // anchor (a product's cover ref, no entry behind
        // it) speaks as pinned.
        let item = LangSwitchItem {
            version_id: version_id.to_string(),
            pages,
            follow_latest,
        };
        let outcome = store.lang_switch_resolve(&[item], target);
        let result = outcome.entries.into_iter().next()?;
        match result.state.as_str() {
            "bound" => {
                let entry = result.entry.as_ref()?;
                match &entry.policy {
                    qimu_core::model::EntryPolicy::Locked { version_id: vid } => {
                        Some((vid.0.clone(), false))
                    }
                    _ => None,
                }
            }
            "kept" => Some((version_id.to_string(), false)),
            "missing" => match &result.home {
                // Base-version fallback (user ruling
                // 2026-12-05 01:37): the set holds no
                // member in the target language, so the
                // cover presents the set's base version,
                // still marked fallen-back.
                Some(home) if home.version_id != version_id => {
                    Some((home.version_id.clone(), true))
                }
                _ => Some((version_id.to_string(), true)),
            },
            _ => None,
        }
    }

    pub fn push_preview(&self, id: &str, branch: &str) -> Option<Result<Value, String>> {
        let store = self.store.lock().unwrap();
        store.get_index(id).ok()?;
        if branch != "main" {
            return Some(Err("只能推送主分支的发布版本".into()));
        }
        let run = || -> Result<Value, String> {
            let mut tags = store
                .list_tags(id)?
                .into_iter()
                .filter(|tag| tag.branch == branch)
                .collect::<Vec<_>>();
            tags.sort_by(|a, b| {
                qimu_core::semver::SemVer::parse(&b.name)
                    .ok()
                    .cmp(&qimu_core::semver::SemVer::parse(&a.name).ok())
            });
            let published = tags.into_iter().next();
            let current = published
                .as_ref()
                .and_then(|tag| store.get_commit(&tag.commit_id).ok());
            Ok(json!({
                "published_version": published.as_ref().map(|tag| tag.name.clone()),
                "published_tag_id": published.as_ref().map(|tag| tag.id.clone()),
                "current_entries": current
                    .as_ref()
                    .map(|commit| resolved_entries(&store, commit))
                    .unwrap_or_default(),
                "previous_entries": [],
            }))
        };
        Some(run())
    }

    /// sdBlockPublish's candidate search (P3 §8 step 3): the
    /// local indexes whose main-branch head commit carries an
    /// entry for `unit_id`, as (index_id, index_name) pairs in
    /// library order. The submission package is built from this
    /// same store, so the search runs here rather than over the
    /// wire-shaped detail endpoints.
    pub fn indexes_with_unit_on_main(&self, unit_id: &str) -> Vec<(String, String)> {
        let store = self.store.lock().unwrap();
        let mut out = Vec::new();
        for index in store.list_indexes(None).unwrap_or_default() {
            let head = store
                .branch_head(&index.id, "main")
                .ok()
                .flatten()
                .and_then(|cid| store.get_commit(&cid).ok());
            if let Some(commit) = head {
                if commit.entries.iter().any(|e| e.unit_id.0 == unit_id) {
                    out.push((index.id.clone(), index.name.clone()));
                }
            }
        }
        out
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
mod tests {
    use super::*;
    use qimu_core::model::{EntryPolicy, Id, IndexEntry};
    use qimu_core::semver::SemVer;

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(std::env::temp_dir().join(format!(
                "qimu-client-local-test-{}-{nonce}",
                std::process::id()
            )))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn fragment_bytes() -> Vec<u8> {
        let parts = [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
            ),
            (
                "ppt/presentation.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Preview pin</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
            ),
        ];
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, text) in parts {
            let data = text.as_bytes();
            let crc = crc32(data);
            let offset = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&central_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn submission_uses_the_exact_versions_pinned_by_the_preview() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let fragment = fragment_bytes();
        let (tag, first, index_id, rendition_id, entry) = {
            let store = local.store.lock().unwrap();
            let unit = store
                .create_unit(
                    "模块",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "zh",
                    "",
                )
                .unwrap();
            let rendition = store
                .get_or_create_rendition(&unit.id, "deck", "zh")
                .unwrap();
            let first = store
                .insert_version(
                    &rendition.id,
                    SemVer::parse("1.0.0").unwrap(),
                    1,
                    "tester",
                    "",
                    &fragment,
                    "normal",
                )
                .unwrap();
            let entry = IndexEntry {
                unit_id: Id(unit.id.clone()),
                rendition_id: Id(rendition.id.clone()),
                lang: String::new(),
                policy: EntryPolicy::FollowLatest,
                locked_semver: None,
                excerpt_slots: None,
                provisional: None,
            };
            let index = store
                .create_index(
                    "索引",
                    None,
                    &local.default_group_id,
                    "tester",
                    "private",
                    vec![entry.clone()],
                )
                .unwrap();
            let tag = store.create_tag(&index.id, "main", "1.0.0").unwrap();
            (tag, first, index.id.clone(), rendition.id.clone(), entry)
        };
        let preview = local.push_preview(&index_id, "main").unwrap().unwrap();
        assert_eq!(preview["published_tag_id"], tag.id);
        assert_eq!(preview["current_entries"][0]["resolved"]["id"], first.id);
        assert!(local.push_preview(&index_id, "dev").unwrap().is_err());
        let pins = preview["current_entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    serde_json::from_value::<IndexEntry>(row["entry"].clone()).unwrap(),
                    row["resolved"]["id"].as_str().unwrap().to_string(),
                )
            })
            .collect::<Vec<_>>();

        let store = local.store.lock().unwrap();
        let second = store
            .insert_version(
                &rendition_id,
                SemVer::parse("1.1.0").unwrap(),
                1,
                "tester",
                "",
                &fragment,
                "normal",
            )
            .unwrap();
        store
            .create_commit(&index_id, "main", "tester", "new head", vec![entry])
            .unwrap();
        assert_eq!(store.latest_version(&rendition_id).unwrap().unwrap().id, second.id);
        drop(store);

        let package = local
            .build_submission_package(&index_id, &tag.id, &pins)
            .unwrap()
            .unwrap();
        // Format 2 (line SR3-a manifest refactor): the
        // canonical manifest names the bundle by its first
        // member's id and formal number, and the file set
        // carries the page's single-page package under its
        // content hash — whose bytes parse back to exactly
        // the declared fingerprint.
        assert_eq!(package["manifest"]["format"], 2);
        assert_eq!(package["manifest"]["versions"][0]["id"], first.id);
        assert_eq!(package["manifest"]["versions"][0]["number"], "1.0.0");
        let group = &package["manifest"]["versions"][0]["groups"][0];
        assert_eq!(group["language"], "zh");
        assert_eq!(group["pages"].as_array().unwrap().len(), 1);
        let page = &group["pages"][0];
        let content_hash = page["content_hash"].as_str().unwrap();
        let shipped = crate::b64d(package["files"][content_hash].as_str().unwrap())
            .unwrap();
        let pkg = Package::load(&shipped).unwrap();
        let slides = pptx::slides(&pkg).unwrap();
        assert_eq!(slides.len(), 1);
        assert_eq!(slides[0].fingerprint, page["fingerprint"].as_str().unwrap());
        assert!(local
            .build_submission_package(&index_id, &tag.id, &[])
            .unwrap()
            .is_err());
    }

    /// The wall-cover data half (#20 cover fix, 2026-12-04):
    /// an import-shaped index — a Locked entry pinned to the
    /// version the import created — must surface that very
    /// version as its detail payload's first resolved entry,
    /// and the cover refinement must keep the anchor for the
    /// anchor's own language. The refresh pass and
    /// `App::cover_from_detail` build the wall's cover on
    /// exactly these two reads; if either ever answers
    /// empty, every card on the wall renders the plain
    /// placeholder even though the fill machinery is sound.
    #[test]
    fn imported_index_detail_yields_its_pinned_cover_anchor() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let fragment = fragment_bytes();
        let (index_id, version_id) = {
            let store = local.store.lock().unwrap();
            let unit = store
                .create_unit(
                    "模块",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "zh",
                    "",
                )
                .unwrap();
            let rendition = store
                .get_or_create_rendition(&unit.id, "deck", "zh")
                .unwrap();
            let version = store
                .insert_version(
                    &rendition.id,
                    SemVer::parse("1.0.0").unwrap(),
                    1,
                    "tester",
                    "",
                    &fragment,
                    "normal",
                )
                .unwrap();
            // The import's entry shape (core import.rs):
            // Locked to the created version, semver captured,
            // language stamped from the pinned version.
            let entry = IndexEntry {
                unit_id: Id(unit.id.clone()),
                rendition_id: Id(rendition.id.clone()),
                lang: "zh".to_string(),
                policy: EntryPolicy::Locked {
                    version_id: Id(version.id.clone()),
                },
                locked_semver: Some("1.0.0".to_string()),
                excerpt_slots: None,
                provisional: None,
            };
            let index = store
                .create_index(
                    "索引",
                    None,
                    &local.default_group_id,
                    "tester",
                    "private",
                    vec![entry],
                )
                .unwrap();
            (index.id.clone(), version.id.clone())
        };
        let detail = local.index_detail(&index_id, "main").unwrap();
        assert_eq!(
            detail["resolved_entries"][0]["resolved"]["id"],
            version_id.as_str()
        );
        let (cover_vid, fell_back) = local
            .index_cover_at_lang(&version_id, None, "zh", false)
            .unwrap();
        assert_eq!(cover_vid, version_id);
        assert!(!fell_back);
    }

    /// Line SR1-b acceptance: a canonical submit through the
    /// dispatcher's POST /v1/showroom arm lands a row whose
    /// ONLY anchor is the canonical pair, freezes the
    /// index's pin board, and writes zero legacy pins; a
    /// re-push re-anchors the standing row; legacy bodies and
    /// foreign indexes fall through unanswered.
    #[test]
    fn canon_showroom_submit_anchors_canonically_and_repush_reanchors() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let call = |method: &str, path: &str, body: Value| -> Value {
            local
                .dispatch(method, path, Some(&body))
                .expect("route answered")
                .expect("route ok")
        };
        let module = call(
            "POST",
            "/v1/modules",
            json!({"name":"M","description":"","group_id":local.default_group_id,"folder_id":""}),
        )["module"]
            .clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let draft = call(
            "POST",
            &format!("/v1/modules/{module_id}/versions"),
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        call(
            "POST",
            &format!("/v1/module-versions/{draft_id}/pages"),
            json!({"language":"zh","content_hash":"h-1","title":"页","description":""}),
        );
        let formal = call(
            "POST",
            &format!("/v1/module-versions/{draft_id}/formalize"),
            json!({"increment":"patch"}),
        )["version"]
            .clone();
        let version_id = formal["id"].as_str().unwrap().to_string();
        let index = call(
            "POST",
            "/v1/module-indexes",
            json!({"name":"演示索引","group_id":local.default_group_id,"folder_id":""}),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        let entry = |entry_id: &str, mode: &str| {
            json!({
                "version_id": version_id,
                "language": "zh",
                "policy_json": format!("{{\"mode\":\"{mode}\"}}"),
                "entry_json": serde_json::json!({
                    "entry_id": entry_id,
                    "module_id": module_id,
                    "version_id": version_id,
                })
                .to_string(),
            })
        };
        let commit1 = call(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/main/commits"),
            json!({"message":"c1","entries":[entry("e-latest", "latest"), entry("e-fixed", "fixed")]}),
        )["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        // The submit: no commit named — the entry's own
        // default freezes the main head.
        let row = call(
            "POST",
            "/v1/showroom",
            json!({"title":"演示","canon_index_id": index_id}),
        );
        let row_id = row["id"].as_str().unwrap().to_string();
        assert_eq!(row["canon_index_id"], index_id.as_str());
        assert_eq!(row["canon_commit_id"], commit1.as_str());
        assert!(row["source_index_id"].is_null());
        assert!(row["commit_id"].is_null());
        // The list shape the wall consumes carries the
        // canonical presentation, resolved onto the formal.
        let canon_entries = row["canon_entries"].as_array().unwrap();
        assert_eq!(canon_entries.len(), 2);
        assert!(canon_entries
            .iter()
            .all(|e| e["version_id"] == version_id.as_str()));

        // DB final state: only the canonical anchor and the
        // pin board; zero legacy pins anywhere.
        {
            let store = local.store.lock().unwrap();
            let rows = store.list_showroom(None).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].canon_index_id.as_deref(), Some(index_id.as_str()));
            assert_eq!(rows[0].canon_commit_id.as_deref(), Some(commit1.as_str()));
            assert!(rows[0].source_index_id.is_none());
            assert!(rows[0].commit_id.is_none());
            assert!(store.showroom_pins(&row_id).unwrap().is_empty());
            let board = store
                .list_module_index_pins(&index_id)
                .unwrap()
                .expect("the submit freezes the pin board");
            assert_eq!(board.commit_id, commit1);
            assert_eq!(board.pins.len(), 2);
        }

        // The local list mirror carries canon_entries too.
        let listed = local.list_local_showroom(None);
        let listed_row = listed
            .iter()
            .find(|v| v["id"] == row_id.as_str())
            .expect("the submitted row is listed");
        assert_eq!(listed_row["canon_entries"].as_array().unwrap().len(), 2);

        // Re-push at a newer commit: the standing row is
        // re-anchored in place and the board re-frozen — no
        // duplicate row, still zero legacy pins.
        let commit2 = call(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/main/commits"),
            json!({"message":"c2","entries":[entry("e-latest", "latest"), entry("e-fixed", "fixed")]}),
        )["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let repushed = call(
            "POST",
            "/v1/showroom",
            json!({"title":"演示","canon_index_id": index_id, "canon_commit_id": commit2}),
        );
        assert_eq!(repushed["id"], row_id.as_str());
        assert_eq!(repushed["canon_commit_id"], commit2.as_str());
        {
            let store = local.store.lock().unwrap();
            assert_eq!(store.list_showroom(None).unwrap().len(), 1);
            assert!(store.showroom_pins(&row_id).unwrap().is_empty());
            let board = store
                .list_module_index_pins(&index_id)
                .unwrap()
                .unwrap();
            assert_eq!(board.commit_id, commit2);
        }

        // Fall-through discipline: a legacy reference body
        // and a canonical body for an index this library
        // does not hold are NOT answered locally.
        assert!(local
            .dispatch(
                "POST",
                "/v1/showroom",
                Some(&json!({"title":"旧","source_index_id":"idx-legacy"})),
            )
            .is_none());
        assert!(local
            .dispatch(
                "POST",
                "/v1/showroom",
                Some(&json!({"title":"外","canon_index_id":"midx-missing"})),
            )
            .is_none());
    }

    /// Line SR1-e acceptance: the canonical language
    /// channel the deck face's switch runs on. A two-
    /// language module behind one latest entry and one
    /// fixed entry: the available languages are the union
    /// the entries can land in (the latest entry reaches
    /// both languages, the fixed entry only its own
    /// version's), and the per-language presentation is
    /// core's unified-chain read itself — after the pin
    /// board is frozen it is the #20.1.3 published face's
    /// read, value for value. An index this library does
    /// not hold answers None on both doors.
    #[test]
    fn canon_language_channel_reads_the_unified_chain() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let call = |method: &str, path: &str, body: Value| -> Value {
            local
                .dispatch(method, path, Some(&body))
                .expect("route answered")
                .expect("route ok")
        };
        let module = call(
            "POST",
            "/v1/modules",
            json!({"name":"M","description":"","group_id":local.default_group_id,"folder_id":""}),
        )["module"]
            .clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let formalize_with_page = |lang: &str, hash: &str| -> String {
            let draft = call(
                "POST",
                &format!("/v1/modules/{module_id}/versions"),
                json!({"kind":"draft"}),
            )["version"]
                .clone();
            let draft_id = draft["id"].as_str().unwrap().to_string();
            call(
                "POST",
                &format!("/v1/module-versions/{draft_id}/pages"),
                json!({"language":lang,"content_hash":hash,"title":"页","description":""}),
            );
            let formal = call(
                "POST",
                &format!("/v1/module-versions/{draft_id}/formalize"),
                json!({"increment":"patch"}),
            )["version"]
                .clone();
            formal["id"].as_str().unwrap().to_string()
        };
        let v_zh = formalize_with_page("zh", "h-zh");
        let v_en = formalize_with_page("en", "h-en");
        let index = call(
            "POST",
            "/v1/module-indexes",
            json!({"name":"双语索引","group_id":local.default_group_id,"folder_id":""}),
        )["index"]
            .clone();
        let index_id = index["id"].as_str().unwrap().to_string();
        let entry = |entry_id: &str, mode: &str| {
            json!({
                "version_id": v_zh,
                "language": "zh",
                "policy_json": format!("{{\"mode\":\"{mode}\"}}"),
                "entry_json": serde_json::json!({
                    "entry_id": entry_id,
                    "module_id": module_id,
                    "version_id": v_zh,
                })
                .to_string(),
            })
        };
        let commit = call(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/main/commits"),
            json!({"message":"c1","entries":[entry("e-latest", "latest"), entry("e-fixed", "fixed")]}),
        )["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Available languages: the latest entry reaches
        // every formal version's languages, the fixed
        // entry only its pinned version's — the union, in
        // discovery order.
        assert_eq!(
            local.showroom_canon_languages(&index_id, Some(&commit)),
            Some(vec!["zh".to_string(), "en".to_string()])
        );

        // The English presentation: the latest entry lands
        // on the English version in English; the fixed
        // entry stays on its pinned version and reports
        // the language it actually lands in.
        let at_en = local
            .showroom_canon_entries_at(&index_id, Some(&commit), "en")
            .expect("held index answers");
        assert_eq!(at_en.len(), 2);
        assert_eq!(at_en[0]["version_id"], v_en.as_str());
        assert_eq!(at_en[0]["language"], "en");
        assert_eq!(at_en[1]["version_id"], v_zh.as_str());
        assert_eq!(at_en[1]["language"], "zh");
        // The Chinese presentation lands both on the
        // Chinese version.
        let at_zh = local
            .showroom_canon_entries_at(&index_id, Some(&commit), "zh")
            .expect("held index answers");
        assert!(at_zh
            .iter()
            .all(|e| e["version_id"] == v_zh.as_str() && e["language"] == "zh"));

        // Sameness with the published face: freeze the
        // pin board, and the channel's read IS the pin
        // board's resolved read, value for value — the
        // same function SR1-a pinned the two faces to.
        // The freeze changes the presentation itself, and
        // the test pins that too: the board froze the
        // Chinese version (the latest entry's freeze-time
        // identity), and a version is a multi-language
        // bundle whose only group here is Chinese, so the
        // English request now lands on the frozen bundle
        // and reports Chinese — the unpinned read's
        // per-language latest resolution no longer runs.
        // The face read is computed inside the lock block
        // and the block CLOSES before the channel call:
        // `showroom_canon_entries_at` takes the same store
        // lock itself, and a std Mutex is not reentrant —
        // calling it while this guard stands would
        // deadlock the test thread outright (line CIDBG:
        // exactly that hang, introduced when the channel
        // call moved into this block).
        let face = {
            let mut store = local.store.lock().unwrap();
            store
                .set_module_index_pins(&index_id, &commit)
                .expect("freeze the board");
            store
                .read_module_index_pins_resolved_for_language(&index_id, Some("en"))
                .expect("published face read")
        };
        let pinned_at_en = local
            .showroom_canon_entries_at(&index_id, Some(&commit), "en")
            .expect("held index answers");
        assert_eq!(pinned_at_en, values_of(face));
        assert!(pinned_at_en
            .iter()
            .all(|e| e["version_id"] == v_zh.as_str() && e["language"] == "zh"));
        // On the board, the menu follows the frozen
        // identities: only the frozen bundle's own
        // language remains on offer.
        assert_eq!(
            local.showroom_canon_languages(&index_id, Some(&commit)),
            Some(vec!["zh".to_string()])
        );

        // An index this library does not hold: both
        // doors answer None (the probe stays unanswered
        // and the switch stays disabled).
        assert_eq!(local.showroom_canon_languages("midx-missing", None), None);
        assert_eq!(
            local.showroom_canon_entries_at("midx-missing", None, "en"),
            None
        );
    }

    /// A stored-zip single-page package with the full part
    /// family (the core export scaffold's shape), carrying
    /// `text` as its slide's one run — the bytes a canonical
    /// page entity stores.
    fn page_package(text: &str) -> Vec<u8> {
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        );
        let parts: Vec<(&str, &str)> = vec![
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
            ),
            (
                "ppt/presentation.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            ("ppt/slides/slide1.xml", &slide),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#,
            ),
            (
                // The minimal body-placeholder notes page
                // (the shape set_notes_text_or_create builds):
                // the export funnel's best-effort notes writer
                // fills an existing page like this one and
                // never creates one.
                "ppt/notesSlides/notesSlide1.xml",
                r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/></p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#,
            ),
            (
                "ppt/slideLayouts/slideLayout1.xml",
                r#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
            ),
            (
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slideMasters/slideMaster1.xml",
                r#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
            ),
            (
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
            ),
            (
                "ppt/theme/theme1.xml",
                r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#,
            ),
        ];
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, text) in &parts {
            let data = text.as_bytes();
            let crc = crc32(data);
            let offset = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&central_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// Line SR1-c: a canon-anchored item assembles locally
    /// from its canonical anchor — before this line the local
    /// funnel returned None for it (no legacy source index)
    /// and the server funnel refused it, so a canonical deck
    /// could not be exported at all.
    #[test]
    fn assemble_showroom_deck_builds_a_canonical_items_deck() {
        use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
        use qimu_core::semver::Increment;

        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let item_id = {
            let mut store = local.store.lock().unwrap();
            let module = store.create_module_record("模块甲", "").unwrap();
            let draft = store
                .create_module_version(&module.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("SR1C-A1"),
                    "fp-a1",
                    "SR1C-A1",
                    "",
                    "讲稿甲一",
                )
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("SR1C-A2"),
                    "fp-a2",
                    "SR1C-A2",
                    "",
                    "",
                )
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Patch)
                .unwrap();
            let index = store
                .create_module_index_in_group("导出索引", "g1", "")
                .unwrap();
            let entry = ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: "zh".to_string(),
                policy_json: "{\"mode\":\"fixed\"}".to_string(),
                entry_json: serde_json::json!({
                    "entry_id": "e-a",
                    "module_id": module.id,
                    "version_id": formal.id,
                })
                .to_string(),
            };
            let commit = store
                .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
                .unwrap();
            store.set_module_index_pins(&index.id, &commit).unwrap();
            store
                .insert_showroom_canonical(
                    "演示",
                    "",
                    &index.id,
                    &commit,
                    "tester",
                    "live",
                    None,
                    "org_public",
                )
                .unwrap()
                .id
        };

        let (bytes, page_count) = local
            .assemble_showroom_deck(&item_id, true)
            .expect("a canon-anchored item in this library is local")
            .unwrap();
        assert_eq!(page_count, 2);
        let deck = Package::load(&bytes).unwrap();
        let slides = qimu_core::pptx::slides(&deck).unwrap();
        assert_eq!(slides.len(), 2);
        let texts: Vec<String> = slides
            .iter()
            .map(|slide| deck.get_text(&slide.part).unwrap())
            .collect();
        assert!(texts[0].contains("SR1C-A1"), "texts: {texts:?}");
        assert!(texts[1].contains("SR1C-A2"), "texts: {texts:?}");
        // include_notes wrote the first page's speaker script
        // back into a notes part.
        assert!(
            deck.parts.iter().any(|(name, data)| {
                name.contains("notesSlide") && String::from_utf8_lossy(data).contains("讲稿甲一")
            }),
            "the exported deck must carry the page's speaker notes"
        );
    }

    // -----------------------------------------------------------------
    // Line SR1-d: the showroom paste's canonical landing, at
    // the LocalStore composition the wall calls.
    // -----------------------------------------------------------------

    /// A multi-slide fragment in the core scaffold's shape
    /// (text-only slides, no notes parts).
    fn paste_deck(texts: &[&str]) -> Vec<u8> {
        let slides: Vec<(&str, Option<Vec<&str>>)> = texts.iter().map(|t| (*t, None)).collect();
        deck_bytes_with_notes(&slides)
    }

    /// Line SR1-d: a wall paste becomes a canonical local
    /// deck — the fragment lands as shared entities +
    /// references, stands up over a canonical index with a
    /// canon anchor and zero legacy pins, and the duplicate
    /// guard sees the pasted sequence afterwards.
    #[test]
    fn pasted_fragment_becomes_a_canonical_local_deck() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let bytes = paste_deck(&["粘贴甲页", "粘贴乙页"]);
        let fragment_fps: Vec<String> = {
            let package = Package::load(&bytes).unwrap();
            qimu_core::pptx::slides(&package)
                .unwrap()
                .iter()
                .map(|slide| slide.fingerprint.clone())
                .collect()
        };
        let landing = local
            .land_paste_fragment("剪贴板演示", &bytes, Some("zh"))
            .unwrap();
        assert_eq!(landing.pages.len(), 2);
        let row = local
            .save_pasted_local_deck("剪贴板演示", &landing)
            .unwrap();
        assert!(
            !row["canon_index_id"].as_str().unwrap_or("").is_empty(),
            "the pasted deck anchors on a canonical index: {row}"
        );
        let listed = local.list_local_showroom(None);
        let listed_row = listed
            .iter()
            .find(|v| v["id"] == row["id"])
            .expect("the pasted deck is listed");
        assert_eq!(listed_row["canon_entries"].as_array().unwrap().len(), 1);
        // The presented page sequence is the fragment's, by
        // fingerprint, in order.
        let presented = local.canon_deck_page_fingerprints(&row).unwrap();
        assert_eq!(presented, fragment_fps);
        // No legacy pins anywhere; the canonical duplicate
        // guard names the pasted index for the same fragment.
        {
            let store = local.store.lock().unwrap();
            for rec in store.list_showroom(None).unwrap() {
                assert!(store.showroom_pins(&rec.id).unwrap().is_empty());
            }
        }
        assert_eq!(
            local
                .paste_duplicate_index_name(&bytes, Some("zh"))
                .as_deref(),
            Some("剪贴板演示")
        );
    }

    /// Line G7 acceptance: a host capture's product homes
    /// in the S4 unified clipboard and pastes into a
    /// canonical page group. The bridge/COM leg cannot run
    /// in CI (its standing stand-in is the QIMU_PASTE_FRAGMENT
    /// fixture in create.rs, untouched); everything after
    /// the capture — the canonical kernel landing, the
    /// payload the capture path itself builds
    /// (host_capture::captured_clip_items), and the paste
    /// through the very route the canonical face sends —
    /// runs for real here.
    #[test]
    fn captured_fragment_homes_in_the_unified_clipboard_and_pastes_into_a_canonical_group() {
        use crate::page_ref_state::{ClipboardManager, ListId, PasteOutcome, WorkspaceKind};
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let call = |method: &str, path: &str, body: Value| -> Value {
            local
                .dispatch(method, path, Some(&body))
                .expect("route answered")
                .expect("route ok")
        };

        // The capture product: fragment bytes land through
        // the canonical kernel (host language unattributed,
        // exactly as the capture path calls it).
        let bytes = paste_deck(&["捕获甲页", "捕获乙页"]);
        let landing = local
            .land_paste_fragment("剪贴板页面", &bytes, None)
            .unwrap();
        assert_eq!(landing.pages.len(), 2);
        let group_id = local
            .paste_fragment_group_id(&landing.version_id, &landing.language)
            .expect("the landing's page group");
        let (items, source) = crate::host_capture::captured_clip_items(&landing, &group_id);
        assert_eq!(
            source,
            ListId::new(WorkspaceKind::UnitDetail, format!("group:{group_id}"))
        );
        let landed_ids: Vec<String> = landing.pages.iter().map(|p| p.page_id.clone()).collect();
        assert_eq!(
            items.iter().map(|i| i.page_id.clone()).collect::<Vec<_>>(),
            landed_ids,
            "payload items are the landing's pages in group order"
        );

        // The S4 home: one Copy payload of page references.
        let mut clip = ClipboardManager::new();
        clip.set_copy(items.clone(), source);
        let state = clip.current().expect("payload stands");
        assert_eq!(state.page_items(), items.as_slice());

        // A canonical target group with one standing page.
        let module = call(
            "POST",
            "/v1/modules",
            json!({"name":"粘贴目标","description":"","group_id":local.default_group_id,"folder_id":""}),
        )["module"]
            .clone();
        let module_id = module["id"].as_str().unwrap().to_string();
        let draft = call(
            "POST",
            &format!("/v1/modules/{module_id}/versions"),
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        let standing = call(
            "POST",
            &format!("/v1/module-versions/{draft_id}/pages"),
            json!({"language":"zh","content_hash":"hash-target","title":"标靶页","description":""}),
        )["page"]
            .clone();
        let target_group = standing["group_id"].as_str().unwrap().to_string();
        let target_ref = standing["reference_id"].as_str().unwrap().to_string();

        // Paste through the unified service route — the same
        // call the canonical face's page_ref_paste sends —
        // anchored ahead of the standing page.
        let source_ids: Vec<Value> = items.iter().map(|i| json!(i.reference_id)).collect();
        let copied = call(
            "POST",
            "/v1/page-ref-ops/copy",
            json!({
                "source_reference_ids": source_ids,
                "anchor": {
                    "group_id": target_group,
                    "before_reference_id": null,
                    "after_reference_id": target_ref,
                }
            }),
        );
        let inserted = copied["inserted"].as_array().unwrap();
        assert_eq!(inserted.len(), 2);
        for (k, ins) in inserted.iter().enumerate() {
            assert_eq!(
                ins["page_id"].as_str().unwrap(),
                landed_ids[k],
                "pasted references point at the captured shared entities"
            );
            assert!(
                !items
                    .iter()
                    .any(|i| i.reference_id == ins["reference_id"].as_str().unwrap()),
                "each pasted row is a fresh reference"
            );
        }

        // The target group now presents the captured pages
        // ahead of its standing page, in capture order.
        let listed = call(
            "GET",
            &format!("/v1/module-versions/{draft_id}/pages?language=zh"),
            json!({}),
        );
        let pages = listed["pages"].as_array().unwrap();
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0]["id"].as_str().unwrap(), landed_ids[0]);
        assert_eq!(pages[1]["id"].as_str().unwrap(), landed_ids[1]);
        assert_eq!(pages[2]["reference_id"].as_str().unwrap(), target_ref);

        // A copy paste does not consume the clipboard (§5.2):
        // the capture can be pasted again.
        clip.on_paste_outcome(PasteOutcome::CopySucceeded);
        assert!(!clip.is_empty());
    }

    /// Line SR1-d: the canonical save-as materializes a
    /// working order as references to the SAME shared
    /// entities — a reordered subset presents in the new
    /// order and no new page entity is created.
    #[test]
    fn canonical_reordered_copy_materializes_the_working_order() {
        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let bytes = paste_deck(&["序甲", "序乙", "序丙"]);
        let landing = local
            .land_paste_fragment("剪贴板演示", &bytes, Some("zh"))
            .unwrap();
        let row = local
            .save_pasted_local_deck("剪贴板演示", &landing)
            .unwrap();
        let original = local.canon_deck_page_fingerprints(&row).unwrap();
        assert_eq!(original.len(), 3);
        let version = landing.version_id.clone();
        let copy = local
            .save_canonical_reordered_copy(
                "剪贴板演示（调序副本）",
                "",
                &[(version.clone(), 2), (version.clone(), 0)],
                &[(version.clone(), "zh".to_string())],
                "zh",
            )
            .unwrap();
        let copied = local.canon_deck_page_fingerprints(&copy).unwrap();
        assert_eq!(copied, vec![original[2].clone(), original[0].clone()]);
        // References only: the copy's pages ARE the original
        // shared entities, in the working order's sequence.
        let store = local.store.lock().unwrap();
        let copy_entries = store
            .read_showroom_canon_entries(
                copy["canon_index_id"].as_str().unwrap(),
                copy["canon_commit_id"].as_str(),
                None,
            )
            .unwrap();
        let copy_pages = store
            .list_module_pages(&copy_entries[0].version_id, "zh")
            .unwrap();
        let copy_ids: Vec<&str> = copy_pages.iter().map(|page| page.id.as_str()).collect();
        assert_eq!(
            copy_ids,
            vec![
                landing.pages[2].page_id.as_str(),
                landing.pages[0].page_id.as_str()
            ]
        );
    }

    fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            let name = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
        );
        for (id, ty, target) in rels {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
            ));
        }
        s.push_str("</Relationships>");
        s
    }

    /// One slide per entry: the slide's text plus, when present, its
    /// speaker-notes paragraphs (each becomes one notes paragraph).
    fn deck_bytes_with_notes(slides: &[(&str, Option<Vec<&str>>)]) -> Vec<u8> {
        let n = slides.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
            if slides[i - 1].1.is_some() {
                ct.push_str(&format!(
                    "<Override PartName=\"/ppt/notesSlides/notesSlide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
                ));
            }
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!(
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                255 + i,
                i + 1
            ));
            pres_rels.push((
                format!("rId{}", i + 1),
                "slide".into(),
                format!("slides/slide{i}.xml"),
            ));
        }
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
             <p:sldIdLst>{sld_ids}</p:sldIdLst>\
             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, (text, notes)) in slides.iter().enumerate() {
            let idx = i + 1;
            let slide = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:sld>"
            );
            parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
            let mut slide_rels_owned: Vec<(String, String, String)> = vec![(
                "rId1".to_string(),
                "slideLayout".to_string(),
                "../slideLayouts/slideLayout1.xml".to_string(),
            )];
            if notes.is_some() {
                slide_rels_owned.push((
                    "rId2".to_string(),
                    "notesSlide".to_string(),
                    format!("../notesSlides/notesSlide{idx}.xml"),
                ));
            }
            let slide_rels_refs: Vec<(&str, &str, &str)> = slide_rels_owned
                .iter()
                .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
                .collect();
            parts.push((
                format!("ppt/slides/_rels/slide{idx}.xml.rels"),
                rels_xml(&slide_rels_refs).into_bytes(),
            ));
            if let Some(paras) = notes {
                let mut body = String::new();
                for para in paras {
                    body.push_str(&format!("<a:p><a:r><a:t>{para}</a:t></a:r></a:p>"));
                }
                let notes_xml = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <p:notes xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                     <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder\"/><p:cNvSpPr/>\
                     <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
                     <p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>\
                     </p:spTree></p:cSld></p:notes>"
                );
                parts.push((
                    format!("ppt/notesSlides/notesSlide{idx}.xml"),
                    notes_xml.into_bytes(),
                ));
            }
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        build_zip(&parts)
    }
    #[test]
    fn assemble_product_material_deck_builds_a_canonical_materials_deck() {
        use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
        use qimu_core::semver::Increment;

        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let (index_id, version_id) = {
            let mut store = local.store.lock().unwrap();
            let module = store.create_module_record("模块甲", "").unwrap();
            let draft = store
                .create_module_version(&module.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("SR2B-A1"),
                    "fp-a1",
                    "SR2B-A1",
                    "",
                    "讲稿甲一",
                )
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("SR2B-A2"),
                    "fp-a2",
                    "SR2B-A2",
                    "",
                    "",
                )
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Patch)
                .unwrap();
            let index = store
                .create_module_index_in_group("产品索引", "g1", "")
                .unwrap();
            let entry = ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: "zh".to_string(),
                policy_json: "{\"mode\":\"latest\"}".to_string(),
                entry_json: serde_json::json!({
                    "entry_id": "e-a",
                    "module_id": module.id,
                    "version_id": formal.id,
                })
                .to_string(),
            };
            store
                .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
                .unwrap();
            (index.id, formal.id)
        };

        // The index form: both resolved pages, in order,
        // with the first page's script written back.
        let (bytes, page_count) = local
            .assemble_product_material_deck("module_index", &index_id)
            .expect("an index held by this library is local")
            .unwrap();
        assert_eq!(page_count, 2);
        let deck = Package::load(&bytes).unwrap();
        let slides = qimu_core::pptx::slides(&deck).unwrap();
        assert_eq!(slides.len(), 2);
        let texts: Vec<String> = slides
            .iter()
            .map(|slide| deck.get_text(&slide.part).unwrap())
            .collect();
        assert!(texts[0].contains("SR2B-A1"), "texts: {texts:?}");
        assert!(texts[1].contains("SR2B-A2"), "texts: {texts:?}");
        assert!(
            deck.parts.iter().any(|(name, data)| {
                name.contains("notesSlide") && String::from_utf8_lossy(data).contains("讲稿甲一")
            }),
            "the material deck must carry the page's speaker notes"
        );

        // The version form assembles the same pages.
        let (bytes, page_count) = local
            .assemble_product_material_deck("module_version", &version_id)
            .expect("a version held by this library is local")
            .unwrap();
        assert_eq!(page_count, 2);
        let deck = Package::load(&bytes).unwrap();
        assert_eq!(qimu_core::pptx::slides(&deck).unwrap().len(), 2);

        // Targets this library does not hold — and the
        // legacy forms — are not this assembly's business.
        assert!(local
            .assemble_product_material_deck("module_index", "idx-missing")
            .is_none());
        assert!(local
            .assemble_product_material_deck("module_version", "mv-missing")
            .is_none());
        assert!(local
            .assemble_product_material_deck("deck", "deck-1")
            .is_none());
    }

    // -----------------------------------------------------------------
    // Line SR3-d: the receiving end of a canonical share —
    // the local copy a received deck lands as.
    // -----------------------------------------------------------------

    /// A canonical index held by this library (the content
    /// a share receiver's copy stands on, built the way the
    /// canonical faces build it) anchors a local showroom
    /// copy through the standing canonical channel
    /// (`save_canonical_showroom_copy`, the org-copy
    /// landing): the copy is born canon-anchored, presents
    /// its entries through the canonical read, and writes
    /// no legacy pins and no legacy index rows.
    #[test]
    fn received_canonical_deck_lands_as_a_canon_anchored_local_copy() {
        use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
        use qimu_core::semver::Increment;

        let dir = TestDir::new();
        let local = LocalStore::open(&dir.0).unwrap();
        let index_id = {
            let mut store = local.store.lock().unwrap();
            let module = store.create_module_record("模块甲", "").unwrap();
            let draft = store
                .create_module_version(&module.id, VersionKind::Draft, None)
                .unwrap();
            store
                .append_module_page_content_with_notes(
                    &draft.id,
                    "zh",
                    &page_package("接收甲页"),
                    "fp-recv-a",
                    "接收甲页",
                    "",
                    "",
                )
                .unwrap();
            let formal = store
                .formalize_module_version(&draft.id, Increment::Patch)
                .unwrap();
            let index = store
                .create_module_index_in_group("接收索引", "g1", "")
                .unwrap();
            let entry = ModuleIndexEntry {
                version_id: formal.id.clone(),
                language: "zh".to_string(),
                policy_json: "{\"mode\":\"fixed\"}".to_string(),
                entry_json: serde_json::json!({
                    "entry_id": "e-recv",
                    "module_id": module.id,
                    "version_id": formal.id,
                })
                .to_string(),
            };
            store
                .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
                .unwrap();
            index.id
        };
        let copy = local
            .save_canonical_showroom_copy("收到的演示", "", &index_id)
            .unwrap();
        assert_eq!(
            copy["canon_index_id"].as_str().unwrap_or(""),
            index_id,
            "the copy anchors on the canonical index: {copy}"
        );
        assert!(
            copy["canon_entries"]
                .as_array()
                .is_some_and(|entries| !entries.is_empty()),
            "the copy presents through the canonical read: {copy}"
        );
        let copy_id = copy["id"].as_str().unwrap().to_string();
        let store = local.store.lock().unwrap();
        assert!(
            store.showroom_pins(&copy_id).unwrap().is_empty(),
            "the local copy must not write legacy pins"
        );
        assert!(
            store.list_indexes(None).unwrap().is_empty(),
            "the local copy must not create legacy indexes"
        );
        let rec = store.get_showroom(&copy_id).unwrap().unwrap();
        assert_eq!(rec.canon_index_id.as_deref(), Some(index_id.as_str()));
        assert!(rec.source_index_id.is_none());
    }

}
