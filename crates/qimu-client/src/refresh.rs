//! 刷新域：脏标记（D_* 位与 DirtySet）、本地/REST 重读管线与 apply_dirty。

use super::*;


/// Phase-1 change events (design §2.2): a mutation point marks
/// the view slices it actually touched; `App::apply_dirty`
/// re-reads exactly those slices once, between the frame's
/// channel drains and its drawing. Daily mutation points may
/// only fire the smallest slice events — the composites
/// (LocalWork / OrgAll / All) exist for the login / connection
/// switch class of full-context changes and the migration
/// terminal points the design names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Change {
    Folders,
    Groups,
    Units,
    Indexes,
    IndexMeta,
    OrgTree,
    ShowroomLive,
    ShowroomPending,
    ReviewQueue,
    MySubmissions,
    Assemblies,
    Inbox,
    GroupSpaces,
    MyTeams,
    Library,
    SessionProfile,
    CacheIndex,
    Trash,
    LocalWork,
    OrgAll,
    All,
}

// DirtySet slice bits.
pub(super) const D_FOLDERS: u32 = 1 << 0;
pub(super) const D_GROUPS: u32 = 1 << 1;
pub(super) const D_UNITS: u32 = 1 << 2;
pub(super) const D_INDEXES: u32 = 1 << 3;
pub(super) const D_INDEX_META: u32 = 1 << 4;
pub(super) const D_ORG_TREE: u32 = 1 << 5;
pub(super) const D_SHOWROOM_LIVE: u32 = 1 << 6;
pub(super) const D_SHOWROOM_PENDING: u32 = 1 << 7;
pub(super) const D_REVIEW_QUEUE: u32 = 1 << 8;
pub(super) const D_MY_SUBMISSIONS: u32 = 1 << 9;
pub(super) const D_ASSEMBLIES: u32 = 1 << 10;
pub(super) const D_INBOX: u32 = 1 << 11;
pub(super) const D_GROUP_SPACES: u32 = 1 << 12;
pub(super) const D_MY_TEAMS: u32 = 1 << 13;
pub(super) const D_LIBRARY: u32 = 1 << 14;
pub(super) const D_SESSION_PROFILE: u32 = 1 << 15;
pub(super) const D_CACHE_INDEX: u32 = 1 << 16;
pub(super) const D_TRASH: u32 = 1 << 17;
pub(super) const D_LOCAL_BITS: u32 = D_FOLDERS | D_GROUPS | D_UNITS | D_INDEXES;
pub(super) const D_ORG_BITS: u32 = D_ORG_TREE
    | D_SHOWROOM_LIVE
    | D_SHOWROOM_PENDING
    | D_REVIEW_QUEUE
    | D_MY_SUBMISSIONS
    | D_ASSEMBLIES
    | D_INBOX
    | D_GROUP_SPACES
    | D_MY_TEAMS
    | D_LIBRARY
    | D_SESSION_PROFILE
    | D_CACHE_INDEX;

/// The dirty set (design §2.1): a UI-thread slice bitset plus
/// the fine-grained L5 index-id set. Marking is a bit set —
/// synchronous, no queue, no lock; consumption happens at the
/// single frame point in `apply_dirty`. Cross-thread producers
/// never touch this: they keep posting through their existing
/// channels, and the UI-thread drain marks on their behalf.
#[derive(Default)]
pub(super) struct DirtySet {
    pub(super) bits: u32,
    pub(super) index_ids: std::collections::HashSet<String>,
    /// A consistent four-table snapshot was explicitly asked
    /// for (LocalWork / All), not merely implied by ≥2 L bits.
    pub(super) local_consistent: bool,
}

impl DirtySet {
    pub(super) fn mark(&mut self, c: Change) {
        match c {
            Change::Folders => self.bits |= D_FOLDERS,
            Change::Groups => self.bits |= D_GROUPS,
            Change::Units => self.bits |= D_UNITS,
            Change::Indexes => self.bits |= D_INDEXES,
            Change::IndexMeta => self.bits |= D_INDEX_META,
            Change::OrgTree => self.bits |= D_ORG_TREE,
            Change::ShowroomLive => self.bits |= D_SHOWROOM_LIVE,
            Change::ShowroomPending => self.bits |= D_SHOWROOM_PENDING,
            Change::ReviewQueue => self.bits |= D_REVIEW_QUEUE,
            Change::MySubmissions => self.bits |= D_MY_SUBMISSIONS,
            Change::Assemblies => self.bits |= D_ASSEMBLIES,
            Change::Inbox => self.bits |= D_INBOX,
            Change::GroupSpaces => self.bits |= D_GROUP_SPACES,
            Change::MyTeams => self.bits |= D_MY_TEAMS,
            Change::Library => self.bits |= D_LIBRARY,
            Change::SessionProfile => self.bits |= D_SESSION_PROFILE,
            Change::CacheIndex => self.bits |= D_CACHE_INDEX,
            Change::Trash => self.bits |= D_TRASH,
            Change::LocalWork => {
                self.bits |= D_LOCAL_BITS;
                self.local_consistent = true;
            }
            Change::OrgAll => self.bits |= D_ORG_BITS,
            Change::All => {
                self.bits |= D_LOCAL_BITS | D_ORG_BITS | D_INDEX_META;
                self.local_consistent = true;
            }
        }
    }

    pub(super) fn mark_index(&mut self, id: &str) {
        self.bits |= D_INDEX_META;
        self.index_ids.insert(id.to_string());
    }

    pub(super) fn has(&self, bit: u32) -> bool {
        self.bits & bit != 0
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bits == 0 && self.index_ids.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.bits = 0;
        self.index_ids.clear();
        self.local_consistent = false;
    }
}
impl App {
    /// After an import settles, drop wall selection ids whose
    /// units no longer exist (grouping absorbed the one-page
    /// wrappers): the bottom bar must not count or act on dead
    /// ids (audit N1).
    pub(super) fn prune_wall_selection(&mut self) {
        let alive: Vec<String> = self
            .units
            .iter()
            .filter_map(|it| it.get("unit"))
            .map(|u| s(u, "id"))
            .collect();
        if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
            w.multi.retain(|id| alive.contains(id));
            if let Some(sel) = &w.selected {
                if !alive.contains(sel) {
                    w.selected = None;
                }
            }
        }
    }

    /// Refresh dispatcher (local-first P0/P4): working data
    /// (folders/groups/units/indexes) is fed by the in-process
    /// local library and only the organization surfaces go over
    /// REST. The all-REST refresh (refresh_all_rest below) remains
    /// verbatim as the fallback for a local library that failed
    /// to open.
    /// The import `Opened` beat's wall refresh: stage 1 has
    /// landed every page as a one-page unit and those cards
    /// should appear NOW, while the grouping stage may still be
    /// running on the worker thread. Unlike `refresh_all` this
    /// never blocks the frame: it takes the four working-data
    /// lists through the store's try-lock snapshot (skipping
    /// the per-index detail pass and the org sweep — the
    /// completion refresh covers both) and returns false when
    /// the lock is held, leaving `open_refresh_pending` set so
    /// the drain retries on the following frames. (The full
    /// `refresh_all` here parked the UI thread on the very lock
    /// the grouping stage holds, so the window froze until the
    /// whole import finished and only then showed every page
    /// at once.)
    pub(super) fn refresh_opened(&mut self) -> bool {
        let Some(local) = self.local.clone() else {
            return true;
        };
        match local.try_snapshot() {
            Some((folders, groups, units, indexes)) => {
                self.folders = folders;
                self.folders_gen += 1;
                self.groups = groups;
                self.units = units;
                self.units_gen += 1;
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.indexes = indexes;
                self.indexes_gen += 1;
                self.open_refresh_pending = false;
                true
            }
            None => {
                self.open_refresh_pending = true;
                // Phase-1 (design §2.5): the retry latch is now
                // shared with the dirty set — a failed snapshot
                // also marks LocalWork so the frame-point
                // apply_dirty owns the retry, not just this
                // function's callers.
                self.dirty.mark(Change::LocalWork);
                false
            }
        }
    }

    pub(super) fn refresh_all(&mut self) {
        // M3 summary line (kind=all); a no-op unless perf is on.
        let perf_t = std::time::Instant::now();
        let perf_before = perf_rest_snapshot();
        if self.local.is_some() {
            self.refresh_local();
            self.refresh_org();
        } else if self.conns.is_empty() {
            // No local library AND no server ever configured:
            // the fallback's REST would aim at the login form's
            // seed address (127.0.0.1:8730), which nobody ever
            // asked this client to patrol — a pure-local user
            // must not poll the built-in default forever
            // (dead-server freeze fix, 2026-12-02). A configured
            // server (conns non-empty) keeps the fallback
            // exactly as before — including a server genuinely
            // running on this machine at that address, which is
            // a patrol target precisely because it was
            // configured.
        } else {
            self.refresh_all_rest();
        }
        perf_refresh_summary("all", perf_t, perf_before, &[]);
    }

    /// Re-read a chosen subset of the working-data lists
    /// (folders / units / indexes) from whichever face serves
    /// them — the local library, or REST in fallback mode —
    /// carrying the same per-list side effects refresh_local /
    /// refresh_all_rest attach: overview-graph invalidation and
    /// the per-index cover/tag pass on an indexes re-read (the
    /// pass only touches indexes whose tags are not remembered
    /// yet, so its cost is bounded by genuinely new indexes, not
    /// by the library size), wall-selection pruning on a units
    /// re-read. Groups are never part of the subset: no delete
    /// path touches them. The post-delete refresh paths use this
    /// instead of refresh_all, whose org sweep (14 sequential
    /// REST GETs in local mode; 18+N round trips in fallback
    /// mode) cannot be affected by a local delete.
    pub(super) fn refresh_work_lists(&mut self, folders: bool, units: bool, indexes: bool) {
        if let Some(local) = self.local.clone() {
            if folders {
                self.folders = local.list_folders();
                self.folders_gen += 1;
            }
            if units {
                self.units = local.list_units();
                self.units_gen += 1;
            }
            if indexes {
                if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                    overview.graphs = None;
                }
                self.indexes = local.list_indexes();
                self.indexes_gen += 1;
                for x in self.indexes.clone() {
                    let xid = s(&x, "id");
                    if xid.is_empty() || self.index_search_tags.contains_key(&xid) {
                        continue;
                    }
                    if let Some(d) = local.index_detail(&xid, "main") {
                        if self
                            .index_covers
                            .get(&xid)
                            .map(|c| c.is_empty())
                            .unwrap_or(true)
                        {
                            if let Some(vid) = d
                                .get("resolved_entries")
                                .and_then(|r| r.as_array())
                                .and_then(|a| a.first())
                                .and_then(|e| e.get("resolved"))
                                .and_then(|r| r.get("id"))
                                .and_then(|v| v.as_str())
                            {
                                self.index_covers.insert(xid.clone(), vid.to_string());
                            }
                        }
                        self.remember_index_tags(&xid, &d);
                    }
                }
            }
        } else {
            if folders {
                if let Ok(v) = self.call("GET", "/v1/folders", None) {
                    self.folders = v
                        .get("folders")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.folders_gen += 1;
                }
            }
            if units {
                if let Ok(v) = self.call("GET", "/v1/units", None) {
                    self.units = v
                        .get("units")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.units_gen += 1;
                }
            }
            if indexes {
                if let Ok(v) = self.call("GET", "/v1/indexes", None) {
                    if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                        overview.graphs = None;
                    }
                    self.indexes = v
                        .get("indexes")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.indexes_gen += 1;
                }
                for x in self.indexes.clone() {
                    let xid = s(&x, "id");
                    if xid.is_empty() || self.index_search_tags.contains_key(&xid) {
                        continue;
                    }
                    if let Ok(d) = self.call("GET", &format!("/v1/indexes/{xid}"), None) {
                        if self
                            .index_covers
                            .get(&xid)
                            .map(|c| c.is_empty())
                            .unwrap_or(true)
                        {
                            if let Some(vid) = d
                                .get("resolved_entries")
                                .and_then(|r| r.as_array())
                                .and_then(|a| a.first())
                                .and_then(|e| e.get("resolved"))
                                .and_then(|r| r.get("id"))
                                .and_then(|v| v.as_str())
                            {
                                self.index_covers.insert(xid.clone(), vid.to_string());
                            }
                        }
                        self.remember_index_tags(&xid, &d);
                    }
                }
            }
        }
        if units {
            self.prune_wall_selection();
        }
    }

    /// Post-folder-delete refresh (delete-freeze round 2,
    /// 2026-11-25). The delete itself already runs on the
    /// folder_del worker thread, but the drain used to answer it
    /// with refresh_all: in local mode that is refresh_local's
    /// four-list sweep — list_units alone expands U×(1+2R) SQL
    /// statements for the WHOLE library — plus refresh_org's 14
    /// sequential REST GETs, all on the UI thread in one frame;
    /// in REST-fallback mode it is 18+N sequential round trips.
    /// That drain stall, growing with total library size rather
    /// than with the deleted subtree, is what users still felt
    /// as "delete freezes" on the build that already carried the
    /// worker-thread fix. A folder delete can only change the
    /// folder tree itself and the units / indexes homed in it
    /// (lifted one level up, or gone to the trash), plus the
    /// trash page's rows — so re-read exactly those lists, and
    /// mark the trash stale (its page and sidebar counts reload
    /// on entry; the trash page is not visible while a sidebar
    /// folder delete lands). Org surfaces cannot move.
    pub(super) fn refresh_after_folder_delete(&mut self, mode: &str) {
        self.refresh_work_lists(true, true, true);
        if mode == "trash" {
            self.trash.loaded = false;
        }
    }

    /// Working data from the local library: folders/groups/
    /// units/indexes reads (P0) plus the per-index detail pass
    /// (covers/tags) assembled locally (P1 — write paths go through
    /// the dispatch in `call_work`, not through here).
    pub(super) fn refresh_local(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        self.folders = local.list_folders();
        self.folders_gen += 1;
        self.groups = local.list_groups();
        self.units = local.list_units();
        self.units_gen += 1;
        if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
            overview.graphs = None;
        }
        self.indexes = local.list_indexes();
        self.indexes_gen += 1;
        self.local_showroom = local.list_local_showroom();
        // Message center: the local mirror list + real unread
        // badge ride the local refresh, so they are current
        // offline and at first paint.
        self.refresh_messages();
        // Per-index detail pass (P1): covers and search tags for
        // local indexes are assembled from the local store,
        // mirroring the REST loop in refresh_all_rest (which skips
        // indexes whose tags are already remembered).
        self.reread_index_meta_local(None);
        // The content-language list follows the library: its
        // local copy lives in this library's own settings, so a
        // library switch must re-read it here — the org sweep
        // that used to carry the load cannot be relied on (its
        // tail is starved on a standalone install; see
        // load_content_languages_local).
        self.load_content_languages_local();
    }

    /// The L5 slice (design §1.1): per-index cover + search-tag
    /// fill from the local store. `only` restricts the pass to
    /// the given index ids (the fine-grained dirty set); `None`
    /// is the full form — every not-yet-remembered index. The
    /// remembered-tags memo skips apply in both forms, so an
    /// already-filled id costs nothing.
    pub(super) fn reread_index_meta_local(
        &mut self,
        only: Option<&std::collections::HashSet<String>>,
    ) {
        let Some(local) = self.local.clone() else {
            return;
        };
        for x in self.indexes.clone() {
            let xid = s(&x, "id");
            if xid.is_empty() || self.index_search_tags.contains_key(&xid) {
                continue;
            }
            if let Some(ids) = only {
                if !ids.contains(&xid) {
                    continue;
                }
            }
            if let Some(d) = local.index_detail(&xid, "main") {
                if self
                    .index_covers
                    .get(&xid)
                    .map(|c| c.is_empty())
                    .unwrap_or(true)
                {
                    if let Some(vid) = d
                        .get("resolved_entries")
                        .and_then(|r| r.as_array())
                        .and_then(|a| a.first())
                        .and_then(|e| e.get("resolved"))
                        .and_then(|r| r.get("id"))
                        .and_then(|v| v.as_str())
                    {
                        self.index_covers.insert(xid.clone(), vid.to_string());
                    }
                }
                self.remember_index_tags(&xid, &d);
            }
        }
    }

    /// The showroom live-wall slice of refresh_org, factored out
    /// verbatim so a single-item change to the wall (a showroom
    /// item trashed or restored) can re-read just this slice —
    /// items, cache-staleness reconciliation, cover re-resolution,
    /// and the offline cache backfill when the fetch fails —
    /// instead of the whole org sweep.
    pub(super) fn refresh_showroom_live(&mut self) {
        // Phase-1 merge note: the verbatim block now lives in
        // the O2 slice (`reread_showroom_live`, byte-identical);
        // this name remains as the direct-call entry the
        // post-delete refresh paths use.
        self.reread_showroom_live();
    }

    /// Organization surfaces over REST: the org-facing half of the
    /// legacy refresh (same calls, same order) — org tree, showroom,
    /// assemblies, cache policy, inbox, group spaces, teams, library,
    /// profile/company/languages/AI status.
    ///
    /// Phase-1 (design §1.1/§2.3): the body is decomposed into
    /// one method per slice (`reread_*` below, verbatim blocks in
    /// the original order); this composite remains the full sweep
    /// for refresh_all, while `apply_dirty` calls only the slices
    /// a mutation actually dirtied.
    pub(super) fn refresh_org(&mut self) {
        // The content-language list loads FIRST, from the local
        // library, ahead of every gate below (language-load fix,
        // 2026-12-02): it used to ride the sweep's last slice,
        // which the no-connections early return just below and
        // the reachability breaker both starve — lang_options
        // then stayed empty, every language surface silently
        // fell back to the built-in zh/en/ja, and user-added
        // languages (e.g. a Chinese-Japanese bilingual entry)
        // vanished from #105 and the marking menus while their
        // stored record and bindings were intact. The local leg
        // is an in-process dispatch, never a network probe, so
        // neither gate's purpose is compromised; when a session
        // is attached and the sweep runs whole, the profile
        // tail still applies the server's copy over this one.
        self.load_content_languages_local();
        // Local-first gate (user ruling 2026-11-30: the client
        // is a local application with organization features, not
        // a server client — everything outside the organization
        // surfaces and the two enterprise features must work
        // with no server at all). With no server ever configured
        // there is nothing for the sweep to talk to: every slice
        // below would fire a full-timeout REST probe at the seed
        // address and fail, on the UI thread, after local
        // actions that call refresh_all. Standalone installs
        // skip the sweep and keep only its local fallbacks (the
        // cache floor under the showroom wall, the cache index,
        // the import-group default, the message mirror re-read).
        if self.conns.is_empty() {
            self.backfill_showroom_from_cache();
            self.reread_cache_index();
            self.default_import_group();
            self.refresh_messages();
            return;
        }
        // Dead-server backoff (2026-12-02 freeze fix): a
        // transport failure armed the cooldown, or a liveness
        // probe is in flight / was just fired on its worker
        // thread — hold the sweep's REST this cycle and run
        // only the local fallbacks, exactly as the
        // no-connections path above does. A frame then pays
        // nothing for a dead server beyond the single failure
        // that armed the backoff; when the probe lands
        // reachable, its drain re-marks the org slices and the
        // sweep runs whole again. (The local language leg at
        // the top of this function is ahead of this gate too
        // and keeps loading either way.)
        if self.org_patrol_blocked() {
            self.backfill_showroom_from_cache();
            self.reread_cache_index();
            self.default_import_group();
            self.refresh_messages();
            return;
        }
        // Reachability circuit break: once a slice's transport
        // failure latches the server unreachable (see `call`),
        // the remaining REST slices can only fail the same way —
        // stop the sweep instead of paying a connect timeout per
        // slice. The next refresh probes again from the first
        // slice, so a server that comes back is picked up
        // without any user action; an answered call (even a
        // business error) clears the latch and the sweep runs
        // whole again.
        let rest_slices: [fn(&mut App); 13] = [
            App::reread_org_tree,
            App::reread_showroom_live,
            App::reread_showroom_pending,
            App::reread_review_queue,
            App::reread_my_submissions,
            App::reread_assemblies,
            App::reread_cache_policy,
            App::reread_enterprise_status,
            App::reread_inbox,
            App::reread_group_spaces,
            App::reread_my_teams,
            App::reread_library,
            App::reread_profile_tail,
        ];
        for slice in rest_slices {
            slice(self);
            if self.org_unreachable.get() {
                break;
            }
        }
        self.reread_cache_index();
        self.default_import_group();
        // Message center: pull the notification stream into
        // the local mirror on the same sweep as the other org
        // faces, then re-read the mirror. While the server is
        // latched unreachable the pull would only fail — the
        // mirror re-read still runs.
        if self.org_unreachable.get() {
            self.refresh_messages();
        } else {
            self.pull_notifications();
        }
    }

    /// The O11 slice (design §1.1): cache policy + profile /
    /// company / languages / AI status — five GETs whose content
    /// barely ever changes inside a session. Physically split
    /// into the cache-policy block and the profile tail (their
    /// original positions in the sweep); together they are the
    /// slice `apply_dirty` re-reads.
    pub(super) fn reread_session_profile(&mut self) {
        self.reread_cache_policy();
        self.reread_enterprise_status();
        self.reread_profile_tail();
    }

    /// The O1 slice: the organization tree.
    pub(super) fn reread_org_tree(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/org", None) {
            self.org = v;
        }
    }

    /// The O2 slice: the public showroom wall, with its three
    /// §1.2 side effects (cache staleness reconciliation, empty
    /// cover eviction + cover resolution) and the offline cache
    /// backfill when the fetch itself fails.
    pub(super) fn reread_showroom_live(&mut self) {
        let live_fetched = if let Ok(v) = self.call("GET", "/v1/showroom?state=live", None) {
            self.showroom_live = self.org_unshadowed(
                v.get("items")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default(),
            );
            self.reconcile_cache_staleness();
            self.index_covers.retain(|_, v| !v.is_empty());
            self.resolve_showroom_covers();
            true
        } else {
            false
        };
        if !live_fetched {
            self.backfill_showroom_from_cache();
        }
    }

    /// The O3 slice: the pending-review showroom wall.
    pub(super) fn reread_showroom_pending(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/showroom?state=pending", None) {
            self.showroom_pending = v
                .get("items")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// The O4 slice: the submission approval queue (super only).
    pub(super) fn reread_review_queue(&mut self) {
        // P3 submission chain (design §6.3): the approval queue
        // also counts real-byte submissions, and the signed-in
        // user's own submissions feed the 「我的提交」 face.
        if self.role() == "super" {
            if let Ok(v) = self.call("GET", "/v1/submissions?state=pending", None) {
                self.submissions_pending = v.get("items").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            }
        }
    }

    /// The O5 slice: the signed-in user's own submissions.
    pub(super) fn reread_my_submissions(&mut self) {
        if self.user.is_some() {
            if let Ok(v) = self.call("GET", "/v1/submissions?mine=1", None) {
                self.my_submissions = v.get("items").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            }
        }
    }

    /// The O6 slice: my assemblies.
    pub(super) fn reread_assemblies(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/assemblies", None) {
            self.my_assemblies = v
                .get("assemblies")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// O11 part 1: the cache policy.
    pub(super) fn reread_cache_policy(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/settings/cache-policy", None) {
            self.cache_policy = v;
        }
    }

    /// 企业订阅信号（企业一期，DESIGN §2.3）：读失败按全关处理（fail-closed）。
    pub(super) fn reread_enterprise_status(&mut self) {
        match self.call("GET", "/v1/enterprise/status", None) {
            Ok(v) => self.enterprise_status = v,
            Err(_) => {
                self.enterprise_status = json!({ "subscribed": false, "features": {} });
            }
        }
    }

    /// The O7 slice: the share inbox.
    pub(super) fn reread_inbox(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/shares/inbox", None) {
            self.inbox = v
                .get("shares")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// The O8 slice: group spaces.
    pub(super) fn reread_group_spaces(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/group-space", None) {
            self.group_spaces = v
                .get("spaces")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// The O9 slice: my custom groups.
    pub(super) fn reread_my_teams(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/custom-groups", None) {
            self.my_teams = v
                .get("groups")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// The O10 slice: my library references.
    pub(super) fn reread_library(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/library", None) {
            self.library_refs = v
                .get("entries")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
    }

    /// The C1 slice: the on-disk cache-bundle index. (The
    /// staleness reconciliation against the live wall rides the
    /// O2 re-read, per design §1.2; this slice is the disk read
    /// itself.)
    pub(super) fn reread_cache_index(&mut self) {
        self.cache_entries = load_cache_index();
    }

    /// The local leg of the content-language load: the open
    /// library's own copy of the `languages` setting, read
    /// through `call_work` — the local dispatcher claims the
    /// route, so the read is served in-process and never
    /// becomes a network probe. Guarded on a library being
    /// open: with none, `call_work` would fall through to
    /// REST. A failed read leaves the current options (or the
    /// surfaces' built-in fallback) untouched and stays
    /// silent. Callers: `refresh_local` (the list follows the
    /// library) and `refresh_org` ahead of its gates (the
    /// list must survive the no-connections early return and
    /// the reachability breaker).
    pub(super) fn load_content_languages_local(&mut self) {
        if self.local.is_none() {
            return;
        }
        if let Ok(v) = self.call_work("GET", "/v1/settings/languages", None) {
            self.apply_languages_payload(&v);
        }
    }

    /// O11 part 2: /v1/me + company profile + languages + AI
    /// status (their original position at the sweep's tail).
    /// The content-language list (the `languages` setting):
    /// the organization server's copy while a session is
    /// attached; with no session, the local library's own copy
    /// (language module D1, user ruling 2026-12-01 — a purely
    /// local user reads and extends the very list #105's
    /// language modules are built from, through the local
    /// dispatcher's languages route).
    pub(super) fn load_content_languages(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/settings/languages", None) {
            self.apply_languages_payload(&v);
        } else if self.token.is_none() {
            if let Ok(v) = self.call_work("GET", "/v1/settings/languages", None) {
                self.apply_languages_payload(&v);
            }
        }
    }

    /// Fold one languages payload ({languages: [names],
    /// codes: [codes]}) into the settings text and the
    /// (code, name) options the bind surfaces consume. The
    /// pairs are built by deriving each name's code locally
    /// (`lang_code_of`, the same table the serving routes
    /// use): the payload's `codes` array is deduplicated
    /// while `names` is not, so zipping the two by index
    /// mislabels or drops entries whenever two stored names
    /// share one code (e.g. two Chinese name variants). A
    /// name whose code was already claimed by an earlier
    /// name is skipped — `lang_options` is keyed by code,
    /// so the alias could only duplicate its sibling's
    /// entry — while the settings text above still lists
    /// every stored name verbatim.
    pub(super) fn apply_languages_payload(&mut self, v: &Value) {
        if let Some(l) = v.get("languages").and_then(|p| p.as_array()) {
            let names: Vec<String> = l
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect();
            self.settings.languages_text = names.join(", ");
            if !names.is_empty() {
                let mut seen: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                self.lang_options = names
                    .iter()
                    .filter_map(|name| {
                        let code = lang_code_of(name);
                        if seen.insert(code.clone()) {
                            Some((code, name.clone()))
                        } else {
                            None
                        }
                    })
                    .collect();
            }
        }
    }

    pub(super) fn reread_profile_tail(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/me", None) {
            if let Some(u) = v.get("user") {
                self.my_id = s(u, "id");
            }
            if let Some(p) = v.get("profile").and_then(|p| p.as_object()) {
                self.settings.profile = p
                    .iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string()))
                    .collect();
            }
        }
        if let Ok(v) = self.call("GET", "/v1/company-profile", None) {
            if let Some(p) = v.get("fields").and_then(|p| p.as_object()) {
                self.settings.company = p
                    .iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string()))
                    .collect();
            }
        }
        self.load_content_languages();
        if let Ok(v) = self.call("GET", "/v1/ai/status", None) {
            self.ai_status = Some(v);
        }
    }

    pub(super) fn refresh_all_rest(&mut self) {
        self.refresh_tables_rest();
        self.refresh_org_rest_tail();
    }

    /// The REST-fallback four-table segment (design §5.1): the
    /// working lists fed over REST when no local library is
    /// open. `apply_dirty` upgrades L-slice dirt to exactly this
    /// segment — never the org sweep below.
    pub(super) fn refresh_tables_rest(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/folders", None) {
            self.folders = v
                .get("folders")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            self.folders_gen += 1;
        }
        if let Ok(v) = self.call("GET", "/v1/groups", None) {
            self.groups = v
                .get("groups")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(v) = self.call("GET", "/v1/units", None) {
            self.units = v
                .get("units")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            self.units_gen += 1;
        }
        if let Ok(v) = self.call("GET", "/v1/indexes", None) {
            if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                overview.graphs = None;
            }
            self.indexes = v
                .get("indexes")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            self.indexes_gen += 1;
        }
    }

    /// Everything in the all-REST refresh past the four tables:
    /// the org sweep in its REST form (verbatim blocks).
    pub(super) fn refresh_org_rest_tail(&mut self) {
        if let Ok(v) = self.call("GET", "/v1/org", None) {
            self.org = v;
        }
        let live_fetched = if let Ok(v) = self.call("GET", "/v1/showroom?state=live", None) {
            self.showroom_live = self.org_unshadowed(
                v.get("items")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default(),
            );
            self.reconcile_cache_staleness();
            // A guest pass earlier in this session may have parked
            // empty placeholders for covers it could not resolve;
            // a named session re-resolves instead of inheriting
            // the blanks.
            self.index_covers.retain(|_, v| !v.is_empty());
            self.resolve_showroom_covers();
            true
        } else {
            false
        };
        if !live_fetched {
            self.backfill_showroom_from_cache();
        }
        self.reread_index_meta_rest();
        if let Ok(v) = self.call("GET", "/v1/showroom?state=pending", None) {
            self.showroom_pending = v
                .get("items")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if self.role() == "super" {
            if let Ok(v) = self.call("GET", "/v1/submissions?state=pending", None) {
                self.submissions_pending = v.get("items").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            }
        }
        if self.user.is_some() {
            if let Ok(v) = self.call("GET", "/v1/submissions?mine=1", None) {
                self.my_submissions = v.get("items").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            }
        }
        if let Ok(v) = self.call("GET", "/v1/assemblies", None) {
            self.my_assemblies = v
                .get("assemblies")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(v) = self.call("GET", "/v1/settings/cache-policy", None) {
            self.cache_policy = v;
        }
        if let Ok(v) = self.call("GET", "/v1/shares/inbox", None) {
            self.inbox = v
                .get("shares")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(v) = self.call("GET", "/v1/group-space", None) {
            self.group_spaces = v
                .get("spaces")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(v) = self.call("GET", "/v1/custom-groups", None) {
            self.my_teams = v
                .get("groups")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(v) = self.call("GET", "/v1/library", None) {
            self.library_refs = v
                .get("entries")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
        }
        self.cache_entries = load_cache_index();
        if let Ok(v) = self.call("GET", "/v1/me", None) {
            if let Some(u) = v.get("user") {
                self.my_id = s(u, "id");
            }
            if let Some(p) = v.get("profile").and_then(|p| p.as_object()) {
                self.settings.profile = p
                    .iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string()))
                    .collect();
            }
        }
        if let Ok(v) = self.call("GET", "/v1/company-profile", None) {
            if let Some(p) = v.get("fields").and_then(|p| p.as_object()) {
                self.settings.company = p
                    .iter()
                    .map(|(k, val)| (k.clone(), val.as_str().unwrap_or("").to_string()))
                    .collect();
            }
        }
        self.load_content_languages();
        if let Ok(v) = self.call("GET", "/v1/ai/status", None) {
            self.ai_status = Some(v);
        }
        if self.content.import_group.is_empty() {
            if let Some(g) = self.groups.first() {
                self.content.import_group = g
                    .get("id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
    }

    /// The L5 slice in REST-fallback mode: per-index cover + tag
    /// fill over REST, skipping remembered indexes (the REST
    /// twin of `reread_index_meta_local`, full form only — the
    /// fallback's per-index GET loop is the unit the legacy code
    /// already had).
    pub(super) fn reread_index_meta_rest(&mut self) {
        for x in self.indexes.clone() {
            let xid = s(&x, "id");
            if xid.is_empty() || self.index_search_tags.contains_key(&xid) {
                continue;
            }
            if let Ok(d) = self.call("GET", &format!("/v1/indexes/{xid}"), None) {
                if self
                    .index_covers
                    .get(&xid)
                    .map(|c| c.is_empty())
                    .unwrap_or(true)
                {
                    if let Some(vid) = d
                        .get("resolved_entries")
                        .and_then(|r| r.as_array())
                        .and_then(|a| a.first())
                        .and_then(|e| e.get("resolved"))
                        .and_then(|r| r.get("id"))
                        .and_then(|v| v.as_str())
                    {
                        self.index_covers.insert(xid.clone(), vid.to_string());
                    }
                }
                self.remember_index_tags(&xid, &d);
            }
        }
    }

    // ---------- Phase 1: change events + sliced re-reads ----------
    // (design §2 — the refresh_all replacement machinery. The
    // gray switch QIMU_REFRESH_V2 lives at this one entry family:
    // with it off, every entry below falls back to the legacy
    // refresh_all() and the migration call sites stay single-form.)

    /// Mark slices dirty; consumed at the frame point
    /// (`apply_dirty` in `ui`, after the channel drains).
    pub(super) fn changed(&mut self, c: Change) {
        if refresh_v2_enabled() {
            self.dirty.mark(c);
        } else {
            self.refresh_all();
        }
    }

    /// Mark one index's L5 slice dirty (the fine-grained form).
    pub(super) fn changed_index_meta(&mut self, id: &str) {
        if refresh_v2_enabled() {
            self.dirty.mark_index(id);
        } else {
            self.refresh_all();
        }
    }

    /// Mark + consume immediately — for call points that read
    /// the refreshed fields later in the same function (design
    /// §2.3's read-after-write rule).
    pub(super) fn changed_now(&mut self, c: Change) {
        if refresh_v2_enabled() {
            self.dirty.mark(c);
            self.apply_dirty_inner(true);
        } else {
            self.refresh_all();
        }
    }

    /// Mark only (composition helper: multi-slice points mark
    /// each slice, then flush once through `flush_dirty_now`).
    pub(super) fn mark(&mut self, c: Change) {
        if refresh_v2_enabled() {
            self.dirty.mark(c);
        }
    }

    pub(super) fn mark_index_meta(&mut self, id: &str) {
        if refresh_v2_enabled() {
            self.dirty.mark_index(id);
        }
    }

    /// Consume everything marked so far, immediately (or, with
    /// the gray switch off, the legacy full refresh).
    pub(super) fn flush_dirty_now(&mut self) {
        if refresh_v2_enabled() {
            self.apply_dirty_inner(true);
        } else {
            self.refresh_all();
        }
    }

    /// The frame-point consumer (design §2.3): called once per
    /// frame from `ui`, after all channel drains, before drawing.
    pub(super) fn apply_dirty(&mut self) {
        self.apply_dirty_inner(false);
    }

    pub(super) fn apply_dirty_inner(&mut self, forced: bool) {
        if self.dirty.is_empty() {
            return;
        }
        let perf_t = std::time::Instant::now();
        let perf_before = perf_rest_snapshot();
        let mut slices: Vec<String> = Vec::new();
        let mut consumed_any = false;

        // ---- local group (or its REST-fallback upgrade) ----
        let local_bits = self.dirty.bits & D_LOCAL_BITS;
        let meta_dirty = self.dirty.has(D_INDEX_META);
        if self.local.is_none() {
            // REST fallback (design §5.1): the L slices are
            // REST-fed in this mode, so their dirt upgrades to
            // the four-table REST segment — never the org sweep.
            if local_bits != 0 || meta_dirty {
                let t = std::time::Instant::now();
                self.refresh_tables_rest();
                if meta_dirty {
                    self.reread_index_meta_rest();
                }
                self.dirty.bits &= !(D_LOCAL_BITS | D_INDEX_META);
                self.dirty.index_ids.clear();
                self.dirty.local_consistent = false;
                self.last_local_reread = Some(std::time::Instant::now());
                slices.push(format!("LRest:{}ms", t.elapsed().as_millis()));
                consumed_any = true;
            }
        } else {
            if local_bits != 0 {
                // Lazy-split throttle (design §3.1 point 1):
                // while a split is running, grouped beats arrive
                // every frame; without this the local group would
                // be re-read per frame instead of at most once
                // per 500ms. Forced consumption (completion
                // beats, read-after-write points) never throttles.
                let throttled = !forced
                    && !self.lazy_pendings.is_empty()
                    && self
                        .last_local_reread
                        .map(|t| t.elapsed() < std::time::Duration::from_millis(500))
                        .unwrap_or(false);
                if !throttled {
                    let t = std::time::Instant::now();
                    let touched_wall = local_bits & (D_UNITS | D_INDEXES) != 0;
                    let consumed = if local_bits.count_ones() >= 2
                        || self.dirty.local_consistent
                    {
                        // Consistent snapshot — refresh_opened's
                        // body (design §2.5). On lock contention
                        // it returns false and the bits (plus the
                        // open_refresh_pending retry latch) stay
                        // set: no lost update.
                        // Cross-process visibility (multi-open
                        // line 3): sample the library stamp
                        // BEFORE the snapshot's reads and adopt
                        // it as the poll baseline only once the
                        // snapshot lands. A sample taken before
                        // a full four-table read can hide no
                        // write — anything it covers, the read
                        // has just taken in — and a write that
                        // lands after the sample moves the
                        // stamp again, so the next poll fires.
                        // On lock contention nothing is adopted:
                        // the retry re-samples.
                        let pre_stamp = self.local.as_ref().map(|l| sample_lib_stamp(&l.root));
                        let ok = self.refresh_opened();
                        if ok {
                            if let Some(p) = pre_stamp {
                                self.ext_stamp = Some(p);
                            }
                        }
                        ok
                    } else {
                        if local_bits & D_FOLDERS != 0 {
                            self.reread_folders();
                        }
                        if local_bits & D_GROUPS != 0 {
                            self.reread_groups();
                        }
                        if local_bits & D_UNITS != 0 {
                            self.reread_units();
                        }
                        if local_bits & D_INDEXES != 0 {
                            self.reread_indexes();
                        }
                        true
                    };
                    if consumed {
                        self.dirty.bits &= !D_LOCAL_BITS;
                        self.dirty.local_consistent = false;
                        self.last_local_reread = Some(std::time::Instant::now());
                        if touched_wall {
                            // Design §3.3 point 4: a replaced
                            // units/indexes list must not leave
                            // the wall selection pointing at
                            // vanished ids.
                            self.prune_wall_selection();
                        }
                        slices.push(format!("L:{}ms", t.elapsed().as_millis()));
                        consumed_any = true;
                    }
                }
            }
            if self.dirty.has(D_INDEX_META) {
                let t = std::time::Instant::now();
                let ids = std::mem::take(&mut self.dirty.index_ids);
                if ids.is_empty() {
                    self.reread_index_meta_local(None);
                } else {
                    self.reread_index_meta_local(Some(&ids));
                }
                self.dirty.bits &= !D_INDEX_META;
                slices.push(format!("L5:{}ms", t.elapsed().as_millis()));
                consumed_any = true;
            }
        }

        // ---- org group: O2 first (the wall is the user's
        // focus), then enum order (design §2.3 step 4). A failed
        // GET keeps the old value and still clears the bit — the
        // legacy sweep's semantics; the next related event
        // re-reads.
        let org_order: [(u32, &str, fn(&mut App)); 12] = [
            (D_SHOWROOM_LIVE, "O2", App::reread_showroom_live),
            (D_ORG_TREE, "O1", App::reread_org_tree),
            (D_SHOWROOM_PENDING, "O3", App::reread_showroom_pending),
            (D_REVIEW_QUEUE, "O4", App::reread_review_queue),
            (D_MY_SUBMISSIONS, "O5", App::reread_my_submissions),
            (D_ASSEMBLIES, "O6", App::reread_assemblies),
            (D_INBOX, "O7", App::reread_inbox),
            (D_GROUP_SPACES, "O8", App::reread_group_spaces),
            (D_MY_TEAMS, "O9", App::reread_my_teams),
            (D_LIBRARY, "O10", App::reread_library),
            (D_SESSION_PROFILE, "O11", App::reread_session_profile),
            (D_CACHE_INDEX, "C1", App::reread_cache_index),
        ];
        // Dead-server backoff (2026-12-02 freeze fix): while
        // the cooldown runs (or a probe is in flight / just
        // fired), the REST slices hold their fire AND keep
        // their dirty bits — a reachable probe verdict
        // re-marks OrgAll, and an answered user call clears
        // the cooldown, after which the kept bits drain as
        // usual. The cache-index slice is a local disk read
        // and still runs. (Before this gate the org group
        // consulted neither the latch nor any backoff: every
        // marked slice paid a full dead-server knock inside
        // the frame, ~2s apiece against a dead loopback.)
        let org_blocked = self.org_patrol_blocked();
        for (bit, label, reread) in org_order {
            if org_blocked && bit != D_CACHE_INDEX {
                continue;
            }
            if self.dirty.has(bit) {
                let t = std::time::Instant::now();
                reread(self);
                self.dirty.bits &= !bit;
                slices.push(format!("{label}:{}ms", t.elapsed().as_millis()));
                consumed_any = true;
            }
        }

        // ---- trash (T1 keeps its on-demand shape, design §1.3):
        // reload at once when the trash page is up, else just
        // invalidate the loaded flag for the next entry.
        if self.dirty.has(D_TRASH) {
            self.dirty.bits &= !D_TRASH;
            if self.page == Page::Trash {
                self.trash_load();
            } else {
                self.trash.loaded = false;
            }
            slices.push("T1".to_string());
            consumed_any = true;
        }

        if consumed_any {
            self.default_import_group();
        }
        perf_refresh_summary("dirty", perf_t, perf_before, &slices);
    }

    /// Frame-point cross-process change poll (multi-open
    /// line 3): called once per frame from `ui`, immediately
    /// before `apply_dirty`, so a detected change is consumed
    /// by the same frame's drain. Throttled to
    /// EXT_POLL_INTERVAL by `ext_poll_due`; the first sample
    /// only establishes the baseline (everything written
    /// before this process started — including its own
    /// library-open seeding — is "before", never a change).
    ///
    /// Own writes need no attribution logic, because the
    /// baseline advances at exactly two places: here, and at
    /// the consistent-snapshot drain (apply_dirty_inner
    /// samples before its four-table read and adopts the
    /// sample once the read lands). A partial (single-slice)
    /// own write therefore leaves the stamp ahead of the
    /// baseline, and the next poll fires one LocalWork
    /// snapshot that re-reads all four tables and
    /// re-baselines — idempotent, at most once per poll
    /// interval per write episode, and the same snapshot is
    /// what catches any external write that landed in the
    /// same window. With no local library (open failed) there
    /// are no library files to watch: the poll is a no-op and
    /// the degraded face keeps its current behavior.
    pub(super) fn poll_external_changes(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let now = std::time::Instant::now();
        if let Some(due) = self.ext_poll_due {
            if now < due {
                return;
            }
        }
        self.ext_poll_due = Some(now + EXT_POLL_INTERVAL);
        let stamp = sample_lib_stamp(&local.root);
        match self.ext_stamp {
            None => self.ext_stamp = Some(stamp),
            Some(prev) if prev == stamp => {}
            Some(_) => {
                self.ext_stamp = Some(stamp);
                self.changed(Change::LocalWork);
            }
        }
    }

    /// Single-slice local re-reads (design §2.3 step 2): exactly
    /// one list call each — the saving over the four-table sweep
    /// is the point (a Units-only change pays the unit_json
    /// expansion and nothing else).
    pub(super) fn reread_folders(&mut self) {
        if let Some(local) = self.local.clone() {
            self.folders = local.list_folders();
            self.folders_gen += 1;
        }
    }

    pub(super) fn reread_groups(&mut self) {
        if let Some(local) = self.local.clone() {
            self.groups = local.list_groups();
        }
    }

    pub(super) fn reread_units(&mut self) {
        if let Some(local) = self.local.clone() {
            self.units = local.list_units();
            self.units_gen += 1;
        }
    }

    pub(super) fn reread_indexes(&mut self) {
        if let Some(local) = self.local.clone() {
            if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                overview.graphs = None;
            }
            self.indexes = local.list_indexes();
            self.indexes_gen += 1;
        }
    }

}

// ---------- Cross-process visibility (multi-open line 3) ----------
//
// The dirty set is process-local: when a SECOND client process
// edits the same library, nothing in this process marks the
// slices it touched, so the walls would keep showing the
// pre-edit lists until some unrelated local event re-read them.
// The store itself is multi-process by design (WAL + busy
// timeout, core store.rs's L5 note names a second Store as a
// legitimate opener); what was missing is a change signal. The
// signal is the library files' own metadata — no registry or
// heartbeat format is assumed, so this works against any
// writer of the same root (a second client, the CLI) without
// coordination.

/// How often the frame loop samples the library files while a
/// local library is open. 1.5s bounds the cross-process
/// visibility latency; the sample itself is two stat calls.
pub(super) const EXT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1500);

/// One observation of the library files' metadata. In WAL
/// mode every committed write appends frames to `qimu.db-wal`
/// — its mtime and length move on each commit — and
/// checkpoints (auto-checkpoint, or a peer's clean close)
/// move `qimu.db` itself, so the (mtime, len) pair of the two
/// files changes on EVERY committed library write; the
/// visibility line's REPORT carries the full argument. A
/// missing file reads as (None, 0): the WAL's appearance or
/// disappearance is itself a change. `qimu.db-shm` is
/// deliberately excluded — it is a memory-mapped index whose
/// on-disk bytes are not a reliable commit signal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct LibStamp {
    db_modified: Option<std::time::SystemTime>,
    db_len: u64,
    wal_modified: Option<std::time::SystemTime>,
    wal_len: u64,
}

pub(super) fn sample_lib_stamp(root: &std::path::Path) -> LibStamp {
    fn one(path: std::path::PathBuf) -> (Option<std::time::SystemTime>, u64) {
        match std::fs::metadata(path) {
            Ok(m) => (m.modified().ok(), m.len()),
            Err(_) => (None, 0),
        }
    }
    let (db_modified, db_len) = one(root.join("qimu.db"));
    let (wal_modified, wal_len) = one(root.join("qimu.db-wal"));
    LibStamp {
        db_modified,
        db_len,
        wal_modified,
        wal_len,
    }
}
