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
// ---------- Async P1-A: sweep flight bookkeeping ----------
//
// The refresh sweep's TM submissions (DESIGN §2.3's slot
// discipline, generalized from the messages pull's single
// slot): each sweep resource key has at most one flight
// outstanding in this bookkeeping. A re-request that arrives
// while its slice is in flight does NOT attach to the
// in-flight GET (the TM's dedup would answer it with the
// pre-change snapshot — a write that landed mid-flight would
// be painted over by the older read); it is filed under
// `again` and re-submitted when the flight lands, so the
// last word on every slice is always a read issued after
// the last change that asked for it. Flights whose events
// were voided by a session-generation change never land
// here — `clear_account_state` (the generation funnel)
// clears this bookkeeping with the rest of the TM slots,
// and a flight older than every bound the engine carries
// (150 s, the messages slot's overdue bound) is treated as
// abandoned and re-submitted over.

/// Chain-step flags a sweep request can carry: follow-up
/// steps the synchronous body ran inline after its read,
/// executed when the read lands (on either outcome — the
/// synchronous body ran them after failed reads too, over
/// whatever data was current).
pub(super) const SWEEP_CHAIN_INDEX_META: u8 = 1 << 0;
pub(super) const SWEEP_CHAIN_PRUNE_UNITS: u8 = 1 << 1;

#[derive(Clone)]
pub(super) struct SweepReq {
    kind: RemoteKind,
    path: String,
    chain: u8,
}

#[derive(Default)]
pub(super) struct SweepFlights {
    inflight:
        std::collections::HashMap<String, (SweepReq, std::time::Instant)>,
    again: std::collections::HashMap<String, SweepReq>,
}

impl SweepFlights {
    pub(super) fn clear(&mut self) {
        self.inflight.clear();
        self.again.clear();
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

    /// The language wall covers answer to (wall
    /// language-follow line, user ruling 2026-12-04): the
    /// global content-language preference — since line L1
    /// (language spec 2026-12-06 §二.2) a single-value
    /// setting of its own, mirrored in `content_lang_pref`;
    /// before the first pick is written, the content list's
    /// head stands in as its initial value. This is THE
    /// read every preference consumer shares (line L2's
    /// canonical faces read it too). Empty when nothing is
    /// known (covers then resolve on their own line and
    /// never carry a fallback mark).
    pub(super) fn pref_lang(&self) -> String {
        if let Some(code) = &self.content_lang_pref {
            return code.clone();
        }
        self.lang_priority_codes()
            .first()
            .cloned()
            .unwrap_or_default()
    }

    /// Is this index's cover resolved and fresh under the
    /// CURRENT preference? The cover map is keyed by
    /// (index, language), so a cover resolved under an
    /// older preference simply does not answer here — the
    /// fill passes re-resolve it instead of serving stale.
    pub(super) fn cover_fresh(&self, id: &str) -> bool {
        self.index_covers
            .get(&(id.to_string(), self.pref_lang()))
            .map(|c| !c.vid.is_empty())
            .unwrap_or(false)
    }

    /// The cover version this index presents under the
    /// current preference ("" when unresolved).
    pub(super) fn cover_vid(&self, id: &str) -> String {
        self.index_covers
            .get(&(id.to_string(), self.pref_lang()))
            .map(|c| c.vid.clone())
            .unwrap_or_default()
    }

    /// Whether this index's current-preference cover is a
    /// fallback presentation (the preference has no
    /// counterpart; the first language stands in) — the
    /// fact wall cards mark 缺译 with.
    pub(super) fn cover_fell_back(&self, id: &str) -> bool {
        self.index_covers
            .get(&(id.to_string(), self.pref_lang()))
            .map(|c| c.fell_back)
            .unwrap_or(false)
    }

    /// Record a resolved cover under the current
    /// preference.
    pub(super) fn put_cover(&mut self, id: &str, vid: String, fell_back: bool) {
        self.index_covers.insert(
            (id.to_string(), self.pref_lang()),
            IndexCover { vid, fell_back },
        );
    }

    /// Record the in-flight placeholder for a cover being
    /// fetched under the current preference (an empty vid:
    /// readers treat it as unresolved, the empty-eviction
    /// retains drop it if the fetch lands nothing).
    pub(super) fn put_cover_placeholder(&mut self, id: &str) {
        self.index_covers.insert(
            (id.to_string(), self.pref_lang()),
            IndexCover::default(),
        );
    }

    /// Liveness sweep for the cover map (merge-cover fix,
    /// user ruling 2026-12-05): a module merge (either
    /// route), a provisional settle, or a draft-gone unmark
    /// re-anchors index entries, but nothing invalidates
    /// the covers those entries produced — the cached vid
    /// stays non-empty, so `cover_fresh` serves a dissolved
    /// version's thumbnail (or an empty placeholder when it
    /// was never rendered) for the rest of the session, and
    /// only a restart heals it. The local units list is
    /// authoritative for which versions exist: a cover
    /// belonging to a LOCAL index whose vid is not among
    /// them is dead and dropped here; the meta pass that
    /// follows re-resolves it from the live entries.
    /// Covers of indexes outside the local list (server-held
    /// showroom sources) are not ours to judge and stay.
    /// Local mode only, and never on an empty units list —
    /// a pass running before the units land must not nuke
    /// the map. Returns how many covers were dropped.
    pub(super) fn drop_dead_covers(&mut self) -> usize {
        if self.local.is_none() || self.units.is_empty() {
            return 0;
        }
        let mut live: std::collections::HashSet<String> = std::collections::HashSet::new();
        for u in &self.units {
            if let Some(rends) = u.get("renditions").and_then(|r| r.as_array()) {
                for r in rends {
                    if let Some(vs) = r.get("versions").and_then(|v| v.as_array()) {
                        for v in vs {
                            let id = s(v, "id");
                            if !id.is_empty() {
                                live.insert(id);
                            }
                        }
                    }
                    if let Some(w) = r.get("working") {
                        let id = s(w, "id");
                        if !id.is_empty() {
                            live.insert(id);
                        }
                    }
                }
            }
        }
        let local_ids: std::collections::HashSet<String> =
            self.indexes.iter().map(|x| s(x, "id")).collect();
        let before = self.index_covers.len();
        self.index_covers.retain(|(xid, _lang), c| {
            !local_ids.contains(xid) || c.vid.is_empty() || live.contains(&c.vid)
        });
        before - self.index_covers.len()
    }

    /// Resolve one index detail payload's wall cover at
    /// the current preference: the FIRST resolved entry,
    /// run through the core counterpart machinery when the
    /// local library holds its anchor version (the exact
    /// resolution the detail face's switch performs), so
    /// the wall shows the preference language's own
    /// version. When the machinery cannot answer (the
    /// anchor is not in this library — a server-held
    /// index), the payload's own-line version stands, and
    /// the fallback flag derives from the row's own
    /// language against the preference. None when the
    /// payload resolves no entry at all.
    pub(super) fn cover_from_detail(&self, d: &Value) -> Option<(String, bool)> {
        let row = d
            .get("resolved_entries")?
            .as_array()?
            .first()?
            .clone();
        let own_vid = s(&row["resolved"], "id");
        if own_vid.is_empty() {
            return None;
        }
        let pref = self.pref_lang();
        if pref.is_empty() {
            return Some((own_vid, false));
        }
        if let Some(local) = self.local.clone() {
            let pages = row
                .get("entry")
                .and_then(|e| e.get("excerpt_slots"))
                .and_then(|x| x.as_array())
                .map(|slots| {
                    slots
                        .iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect::<Vec<String>>()
                })
                .filter(|v| !v.is_empty());
            // The row's entry policy names the caliber
            // (pin-by-number model, user ruling
            // 2026-12-05 13:51): a follow-latest entry's
            // cover presents the preference language's
            // own line head, exactly as its detail
            // switch does.
            let follow_latest = row
                .get("entry")
                .and_then(|e| e.get("policy"))
                .and_then(|p| p.as_str())
                == Some("follow_latest");
            if let Some(pair) =
                local.index_cover_at_lang(&own_vid, pages, &pref, follow_latest)
            {
                return Some(pair);
            }
        }
        let row_lang = s(&row, "lang");
        let fell_back = !row_lang.is_empty() && lang_code_of(&row_lang) != pref;
        Some((own_vid, fell_back))
    }

    /// The wall-presentation invalidation for a global
    /// content-language preference change (the toolbar
    /// Swap's global seat, index_controls.rs; line L1
    /// renamed it from the promotion era's
    /// on_content_language_promoted — the write it follows
    /// is now a single-value preference write and no list
    /// order moves): every cover was
    /// resolved under the old preference, so the whole
    /// cover map retires, and the wall lists re-read — the
    /// index list (whose per-index pass re-resolves covers
    /// at the new preference), the local showroom rows
    /// (their payloads re-assemble), and the live showroom
    /// wall (whose landing re-runs cover resolution). The
    /// walls then present the new preference immediately —
    /// no page change, no logout (user ruling 2026-12-04).
    /// The detail faces set the preference through their
    /// own seats and never come here: their presentations
    /// re-derive on their own rails, so nothing
    /// double-fires.
    pub(super) fn on_content_language_preference_changed(&mut self) {
        self.index_covers.clear();
        // Product wall covers follow the same rule:
        // the per-language cache retires and the wall
        // re-reads, so its cards present the new
        // preference in place.
        self.pd_covers.clear();
        self.products.stale = true;
        self.refresh_work_lists(false, false, true);
        if let Some(local) = self.local.clone() {
            // Assembled through the assembly line's
            // presentation layer at the NEW preference,
            // the same call refresh_local makes.
            let head = self.pref_lang();
            self.local_showroom =
                local.list_local_showroom((!head.is_empty()).then_some(head.as_str()));
        }
        self.refresh_showroom_live();
    }

    /// The display-context half of a content-language
    /// preference change (language spec 2026-12-06 §五,
    /// line L3): a preference change is a FULL rebuild of
    /// the display context, not a re-render of the old one.
    /// Fired from the one preference write
    /// (`set_content_language_preference`) whenever the
    /// effective preference actually moves — a same-value
    /// re-pick never reaches here. The wall-presentation
    /// half (covers retiring, wall lists re-reading) stays
    /// with `on_content_language_preference_changed` and
    /// its standing caller; this method owns the
    /// interaction state the old display set leaves behind:
    ///
    /// - The shared activation target (page-reference spec
    ///   §3.5): a seam belongs to the old display sequence
    ///   and its neighbours may not exist in the new one,
    ///   so seams AND card targets clear — no cross-language
    ///   seam migration. The app clipboard is NOT cleared:
    ///   it is application-level content, not display
    ///   context (§十一 keeps the two states independent,
    ///   and §五 does not list it).
    /// - The #20.1.1 canonical face's picker sessions end
    ///   (its head re-reads in the new preference every
    ///   frame, so no data reload is owed there).
    /// - The #30 wall drops its selection, its seam and
    ///   press candidates, and its in-place editors.
    /// - Every canonical #31 frame in the content stack —
    ///   standing or suspended — has its session cleared
    ///   in place (selections, the page editor with its
    ///   unsaved buffers, the add-page drafts) and is then
    ///   reloaded, so its pages re-resolve under the new
    ///   preference and the reload's own preservation
    ///   carries the CLEARED session over.
    ///
    /// Nothing here writes data: no entry, version,
    /// reference or page-group order changes, and neither
    /// the base-language order nor the language list is
    /// touched (line L1's byte-identity stands).
    ///
    /// Async inventory (§八): the canonical faces read and
    /// write synchronously through the local dispatch /
    /// the sync REST funnel — no TaskManager submission,
    /// no in-flight leg exists whose late landing could
    /// overwrite the rebuilt context (the hub's kinds all
    /// belong to the old faces, and its session generation
    /// already voids stale landings there). No preference
    /// generation counter is built for a channel that does
    /// not exist.
    pub(super) fn rebuild_display_context_for_language_change(&mut self) {
        self.page_ref.target.clear();
        self.index.clear_canonical_pick_session();
        // The build-an-index session (line XN-1) is a pick
        // session over the old display set like the ones
        // above: it retires with the rebuild, picks and
        // name draft discarded with it (§五: unsaved edits
        // die with the switch, unconfirmed).
        self.build_index = None;
        let mut unit_ids: Vec<String> = Vec::new();
        for frame in self.content.stack.iter_mut() {
            match frame {
                ContentFrame::Wall(w) => {
                    w.clear_interaction_for_language_rebuild();
                }
                ContentFrame::Unit(st) => {
                    if let Some(cu) = &mut st.canonical {
                        cu.clear_session_for_language_rebuild();
                        unit_ids.push(st.unit_id.clone());
                    }
                }
            }
        }
        for uid in unit_ids {
            self.reload_canonical_frame_by_id(&uid);
        }
    }

    /// Re-read a chosen subset of the working-data lists
    /// (folders / units / indexes) from whichever face serves
    /// them — the local library, or REST in fallback mode —
    /// carrying the same per-list side effects refresh_local /
    /// refresh_all_rest attach: overview-graph invalidation and
    /// the per-index cover/tag pass on an indexes re-read (the
    /// pass only touches indexes whose tags are not remembered
    /// yet or whose cover is stale under the current language
    /// preference, so its cost stays bounded), wall-selection pruning on a units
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
                self.indexes = local.list_indexes();
                self.indexes_gen += 1;
                // Merge-cover fix (2026-12-05): same
                // liveness sweep as the meta pass — the
                // post-delete paths that land here must not
                // serve covers of dissolved versions either.
                self.drop_dead_covers();
                for x in self.indexes.clone() {
                    let xid = s(&x, "id");
                    if xid.is_empty() {
                        continue;
                    }
                    // The pass runs for every index (wall
                    // language-follow: a promotion must be able
                    // to re-resolve covers without waiting for
                    // a fresh sweep).
                    if let Some(d) = local.index_detail(&xid, "main") {
                        if !self.cover_fresh(&xid) {
                            if let Some((vid, fell_back)) = self.cover_from_detail(&d) {
                                self.put_cover(&xid, vid, fell_back);
                            }
                        }
                    }
                }
            }
        } else {
            // Async P1-A (DESIGN §5-P1): the REST branch submits
            // through the TM instead of knocking inline; the
            // fill-ins (`on_sweep_event`) apply each list with
            // the same side effects the synchronous body ran,
            // the per-index detail pass chains off the indexes
            // landing (it iterates the landed list, as the
            // synchronous loop iterated the just-read one), and
            // the wall-selection prune below chains off the
            // units landing.
            if folders {
                self.submit_sweep_get(
                    RemoteKind::SweepFolders,
                    "sweep:folders",
                    "/v1/folders".to_string(),
                    0,
                );
            }
            if units {
                self.submit_sweep_get(
                    RemoteKind::SweepUnits,
                    "sweep:units",
                    "/v1/units".to_string(),
                    0,
                );
            }
            if indexes {
                self.submit_sweep_get(
                    RemoteKind::SweepIndexes,
                    "sweep:indexes",
                    "/v1/indexes".to_string(),
                    0,
                );
                self.sweep_chain("sweep:indexes", SWEEP_CHAIN_INDEX_META);
            }
        }
        if units {
            if self.local.is_some() {
                self.prune_wall_selection();
            } else {
                // REST mode: prune against the units list once
                // it lands, not against the stale one still on
                // screen (the synchronous body pruned after its
                // read; the chain is its landing-time form).
                self.sweep_chain("sweep:units", SWEEP_CHAIN_PRUNE_UNITS);
            }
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
        self.indexes = local.list_indexes();
        self.indexes_gen += 1;
        // The content-language list loads FIRST in this
        // function too (the refresh_org discipline, 2026-12-02,
        // extended here by the #20 cover fix, 2026-12-04):
        // every presentation resolution below reads the
        // preference — the showroom rows' head and the cover
        // pass's (index, language) keys. The pass used to run
        // BEFORE this load, when lang_options still stood at
        // its startup default and the preference read as the
        // built-in fallback head ("zh"): covers were resolved
        // and keyed under the fallback, the stored list then
        // landed and re-keyed every lookup to its own head,
        // and no later automatic pass re-resolved them — on
        // any install whose stored head is not the fallback,
        // every wall cover read empty for the whole session
        // while each code path looked healthy in isolation.
        // The list's local copy lives in this library's own
        // settings, so a library switch must re-read it here —
        // the org sweep that used to carry the load cannot be
        // relied on (its tail is starved on a standalone
        // install; see load_content_languages_local).
        self.load_content_languages_local();
        // The local wall's rows present in the global
        // content-language preference head (wall
        // language-follow fix point 3): the same list head
        // the detail faces read their priority from. An
        // installation with no language list configured
        // keeps the raw pinned rows.
        let head = self.pref_lang();
        self.local_showroom =
            local.list_local_showroom((!head.is_empty()).then_some(head.as_str()));
        // Message center: the local mirror list + real unread
        // badge ride the local refresh, so they are current
        // offline and at first paint.
        self.refresh_messages();
        // Per-index detail pass (P1): covers and search tags for
        // local indexes are assembled from the local store,
        // mirroring the REST loop in refresh_all_rest (which skips
        // indexes whose tags are already remembered).
        self.reread_index_meta_local(None);
    }

    /// The L5 slice (design §1.1): per-index cover + search-tag
    /// fill from the local store. `only` restricts the pass to
    /// the given index ids (the fine-grained dirty set); `None`
    /// is the full form. An index is skipped only when its
    /// tags are remembered AND its cover is fresh under the
    /// current language preference (wall language-follow,
    /// 2026-12-04): the tags memo alone no longer retires an
    /// index forever, or a preference promotion could never
    /// re-resolve its cover.
    pub(super) fn reread_index_meta_local(
        &mut self,
        only: Option<&std::collections::HashSet<String>>,
    ) {
        let Some(local) = self.local.clone() else {
            return;
        };
        // Merge-cover fix (2026-12-05): covers pointing at
        // versions a merge dissolved must fall before the
        // freshness skip below, or they read fresh forever.
        self.drop_dead_covers();
        for x in self.indexes.clone() {
            let xid = s(&x, "id");
            if xid.is_empty() {
                continue;
            }
            if let Some(ids) = only {
                if !ids.contains(&xid) {
                    continue;
                }
            }
            if let Some(d) = local.index_detail(&xid, "main") {
                if !self.cover_fresh(&xid) {
                    if let Some((vid, fell_back)) = self.cover_from_detail(&d) {
                        self.put_cover(&xid, vid, fell_back);
                    }
                }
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
    /// cache policy, inbox, group spaces, teams, library,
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
            self.backfill_org_lists_floor();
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
            self.backfill_org_lists_floor();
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
        let rest_slices: [fn(&mut App); 12] = [
            App::reread_org_tree,
            App::reread_showroom_live,
            App::reread_showroom_pending,
            App::reread_review_queue,
            App::reread_my_submissions,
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

    // Async P1-A (DESIGN §5-P1): every `reread_*` slice below
    // now SUBMITS its GET through the TaskManager instead of
    // knocking inline; the application of each payload — the
    // code that used to sit after the synchronous call — lives
    // in `on_sweep_event` and runs when the result lands. The
    // slice order, the submission guards and the failure
    // semantics (a failed GET keeps the old value) are
    // unchanged; only the waiting moved off the frame thread.

    /// The O1 slice: the organization tree.
    pub(super) fn reread_org_tree(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepOrgTree,
            "sweep:org",
            "/v1/org".to_string(),
            0,
        );
    }

    /// The O2 slice: the organization wall's feed, with its
    /// three §1.2 side effects (cache staleness
    /// reconciliation, empty cover eviction + cover
    /// resolution) and the offline cache backfill when a
    /// fetch itself fails — all of which run in the fill-in
    /// when a fetch lands (see `apply_canon_live`).
    ///
    /// Line VX: the feed is the P0 member-side channel
    /// (VP), no longer the showroom list — the org wall
    /// presents the caller's approved canonical
    /// presentations of the organization tiers, which the
    /// channel serves as two scope buckets (`org` =
    /// org-wide + parent-org, `dept` = my departments'
    /// tiers). Two GETs land independently; the fill-in
    /// keeps each bucket's rows apart and recomputes the
    /// wall's one list (`showroom_live`) from both. The
    /// public tier rides the `org` bucket (org_public is
    /// one of its scopes — the plaza source folded into
    /// the organization source, user ruling 2026-12-06
    /// 23:53), and group-scope publications have their own
    /// bucket and zone (see `reread_group_spaces`).
    pub(super) fn reread_showroom_live(&mut self) {
        let head = self.pref_lang();
        for bucket in ["org", "dept"] {
            let url = if head.is_empty() {
                format!("/v1/presentations?scope={bucket}")
            } else {
                format!(
                    "/v1/presentations?scope={bucket}&lang={}",
                    query_component(&head)
                )
            };
            self.submit_sweep_get(
                RemoteKind::SweepShowroomLive,
                &format!("sweep:showroom-live:{bucket}"),
                url,
                0,
            );
        }
    }

    /// Recompute the org wall's list from the two standing
    /// P0 buckets and run the O2 landing side effects over
    /// the result (the fill-in's per-bucket arm calls this;
    /// a bucket that has not landed yet contributes its
    /// previous rows, so a partial landing never blanks
    /// the wall).
    fn apply_canon_live(&mut self) {
        let mut merged = self.canon_org_rows.clone();
        for item in &self.canon_dept_rows {
            let id = s(item, "id");
            if !id.is_empty() && !merged.iter().any(|x| s(x, "id") == id) {
                merged.push(item.clone());
            }
        }
        self.showroom_live = self.org_unshadowed(merged);
        self.reconcile_cache_staleness();
        // A guest pass earlier in this session may have
        // parked empty placeholders for covers it could not
        // resolve; a named session re-resolves instead of
        // inheriting the blanks.
        self.index_covers.retain(|_, c| !c.vid.is_empty());
        self.submit_showroom_covers();
    }

    /// The O3 slice: the pending-review showroom wall.
    pub(super) fn reread_showroom_pending(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepShowroomPending,
            "sweep:showroom-pending",
            self.showroom_list_url("pending"),
            0,
        );
    }

    /// The showroom list doors' language presentation
    /// parameters (wall language-follow fix point 3): the
    /// global content-language preference head rides as
    /// both the presentation language (`lang`) and its
    /// fallback pick (`top`) — the same parameter pair the
    /// snapshot door takes, and the same list the detail
    /// faces read their priority from. No configured
    /// language list → no parameters → the raw pinned rows,
    /// exactly as before. A server that predates the
    /// parameters ignores them and answers raw rows.
    fn showroom_list_url(&self, state: &str) -> String {
        let head = self.pref_lang();
        if head.is_empty() {
            format!("/v1/showroom?state={state}")
        } else {
            format!(
                "/v1/showroom?state={state}&lang={}&top={}",
                query_component(&head),
                query_component(&head)
            )
        }
    }

    /// The O4 slice: the submission approval queue.
    pub(super) fn reread_review_queue(&mut self) {
        // P3 submission chain (design §6.3): the approval queue
        // also counts real-byte submissions, and the signed-in
        // user's own submissions feed the 「我的提交」 face.
        // Two-gate chain: the queue is role-split server-side
        // (a department head gets their department gate, a
        // super the admin gate), so both roles load it.
        if self.role() != "member" {
            self.submit_sweep_get(
                RemoteKind::SweepReviewQueue,
                "sweep:review-queue",
                "/v1/submissions?state=pending".to_string(),
                0,
            );
        }
    }

    /// The O5 slice: the signed-in user's own submissions.
    pub(super) fn reread_my_submissions(&mut self) {
        if self.user.is_some() {
            self.submit_sweep_get(
                RemoteKind::SweepMySubmissions,
                "sweep:my-submissions",
                "/v1/submissions?mine=1".to_string(),
                0,
            );
        }
    }

    /// O11 part 1: the cache policy.
    pub(super) fn reread_cache_policy(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepCachePolicy,
            "sweep:cache-policy",
            "/v1/settings/cache-policy".to_string(),
            0,
        );
    }

    /// 企业订阅信号（企业一期，DESIGN §2.3）：读失败按全关处理（fail-closed）——
    /// 失败形态在回填里落地（见 `on_sweep_event` 的 SweepEnterpriseStatus 臂）。
    pub(super) fn reread_enterprise_status(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepEnterpriseStatus,
            "sweep:enterprise-status",
            "/v1/enterprise/status".to_string(),
            0,
        );
    }

    /// The O7 slice: the share inbox.
    pub(super) fn reread_inbox(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepInbox,
            "sweep:inbox",
            "/v1/shares/inbox".to_string(),
            0,
        );
    }

    /// The O8 slice: the group zone's feed — the P0
    /// channel's `group` bucket (line VX; the retired
    /// group-space endpoint served group SHARES, which
    /// now land in the inbox). The landing keeps the raw
    /// rows in `canon_group_rows`; `group_spaces` is
    /// derived from them under my teams by
    /// `rebuild_group_spaces`.
    pub(super) fn reread_group_spaces(&mut self) {
        let head = self.pref_lang();
        let url = if head.is_empty() {
            "/v1/presentations?scope=group".to_string()
        } else {
            format!(
                "/v1/presentations?scope=group&lang={}",
                query_component(&head)
            )
        };
        self.submit_sweep_get(
            RemoteKind::SweepGroupSpaces,
            "sweep:group-spaces",
            url,
            0,
        );
    }

    /// The O9 slice: my custom groups.
    pub(super) fn reread_my_teams(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepMyTeams,
            "sweep:my-teams",
            "/v1/custom-groups".to_string(),
            0,
        );
    }

    /// The O10 slice: my library references.
    pub(super) fn reread_library(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepLibrary,
            "sweep:library",
            "/v1/library".to_string(),
            0,
        );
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
        // Async P1-A: the REST leg submits through the TM; the
        // no-token local fallback leg (the synchronous body's
        // `else if` arm) runs in the fill-in — see the
        // SweepLanguages arm of `on_sweep_event`.
        self.submit_sweep_get(
            RemoteKind::SweepLanguages,
            "sweep:languages",
            "/v1/settings/languages".to_string(),
            0,
        );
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
        // The priority in force before this payload lands:
        // compared against the outcome below for the cover
        // self-healing invalidation.
        let prev_priority = self.lang_priority_codes();
        let prev_pref = self.pref_lang();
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
        // The preference mirror rides the same payload
        // (line L1): every serving face reports the stored
        // `content_language` beside the list, so the mirror
        // follows whichever store the client is reading —
        // and a payload from a face that predates the field
        // leaves the mirror standing.
        if let Some(raw) = v.get("content_language") {
            self.content_lang_pref = raw
                .as_str()
                .map(str::to_string)
                .filter(|code| !code.is_empty());
        }
        // Cover self-healing (#20 cover fix, 2026-12-04):
        // wall covers are keyed by (index, preference head),
        // so a payload that actually MOVES the priority
        // or the preference retires every cover resolved
        // under the old head —
        // clear the map and re-mark the meta slice; the
        // frame-point pass re-resolves under the new head.
        // This is the invalidation
        // on_content_language_preference_changed performs
        // for the Swap seat, extended to the one
        // funnel every list load applies through (the local
        // load, a server list landing, the settings save,
        // #105's add/remove): a list that lands after a cover
        // pass already ran can no longer strand the old
        // head's covers for the rest of the session. A
        // payload that changes nothing costs nothing.
        if self.lang_priority_codes() != prev_priority || self.pref_lang() != prev_pref {
            self.index_covers.clear();
            self.mark(Change::IndexMeta);
        }
    }

    pub(super) fn reread_profile_tail(&mut self) {
        // Async P1-A: the tail's four GETs are independent of
        // one another (each fills its own field), so they
        // submit concurrently; their applications live in the
        // fill-ins. Their relative order in the synchronous
        // body carried no dependency.
        self.submit_sweep_get(
            RemoteKind::SweepProfileMe,
            "sweep:me",
            "/v1/me".to_string(),
            0,
        );
        self.submit_sweep_get(
            RemoteKind::SweepCompanyProfile,
            "sweep:company-profile",
            "/v1/company-profile".to_string(),
            0,
        );
        self.load_content_languages();
        self.submit_sweep_get(
            RemoteKind::SweepAiStatus,
            "sweep:ai-status",
            "/v1/ai/status".to_string(),
            0,
        );
    }

    pub(super) fn refresh_all_rest(&mut self) {
        self.refresh_tables_rest();
        self.refresh_org_rest_tail();
    }

    /// The REST-fallback four-table segment (design §5.1): the
    /// working lists fed over REST when no local library is
    /// open. `apply_dirty` upgrades L-slice dirt to exactly this
    /// segment — never the org sweep below.
    ///
    /// Async P1-A: the four GETs submit through the TM (they
    /// are independent of one another); the fill-ins apply
    /// them with the same generation bumps and overview-graph
    /// invalidation the synchronous body ran inline.
    pub(super) fn refresh_tables_rest(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepFolders,
            "sweep:folders",
            "/v1/folders".to_string(),
            0,
        );
        self.submit_sweep_get(
            RemoteKind::SweepGroups,
            "sweep:groups",
            "/v1/groups".to_string(),
            0,
        );
        self.submit_sweep_get(
            RemoteKind::SweepUnits,
            "sweep:units",
            "/v1/units".to_string(),
            0,
        );
        self.submit_sweep_get(
            RemoteKind::SweepIndexes,
            "sweep:indexes",
            "/v1/indexes".to_string(),
            0,
        );
    }

    /// Everything in the all-REST refresh past the four tables:
    /// the org sweep in its REST form.
    ///
    /// Async P1-A: the tail's blocks were verbatim copies of
    /// the `reread_*` slices, so the tail now simply submits
    /// the same slices (in the tail's original order) and lets
    /// the shared fill-ins apply them. Two positions differ
    /// from a plain slice sweep, as they did synchronously:
    /// the per-index meta pass sat here, right after the
    /// tables — it now chains off the indexes landing (see
    /// `sweep_chain`), so it still runs over the just-read
    /// list; and the cache-index read is a local disk read,
    /// which stays inline. The import-group default at the
    /// tail also stays inline (it reads the local state the
    /// groups fill-in maintains; the fill-in re-runs it once
    /// the fresh groups land).
    pub(super) fn refresh_org_rest_tail(&mut self) {
        self.reread_org_tree();
        self.reread_showroom_live();
        self.sweep_chain("sweep:indexes", SWEEP_CHAIN_INDEX_META);
        self.reread_showroom_pending();
        self.reread_review_queue();
        self.reread_my_submissions();
        self.reread_cache_policy();
        self.reread_inbox();
        self.reread_group_spaces();
        self.reread_my_teams();
        self.reread_library();
        self.reread_cache_index();
        self.reread_profile_tail();
        self.default_import_group();
    }

    /// The L5 slice in REST-fallback mode: per-index cover + tag
    /// fill over REST, skipping remembered indexes (the REST
    /// twin of `reread_index_meta_local`, full form only — the
    /// fallback's per-index GET loop is the unit the legacy code
    /// already had).
    ///
    /// Async P1-A: the pass submits one TM GET per index
    /// whose tags are not remembered yet or whose cover is
    /// stale under the current language preference (wall
    /// language-follow, 2026-12-04 — the tags memo alone no
    /// longer retires an index, or a promotion could never
    /// re-resolve its cover); each fill-in applies that
    /// index's cover + tags. The pass is chained off the
    /// indexes landing by its callers (the synchronous body
    /// always ran it over the just-read list), and runs
    /// directly only when no indexes flight is outstanding.
    pub(super) fn reread_index_meta_rest(&mut self) {
        for x in self.indexes.clone() {
            let xid = s(&x, "id");
            if xid.is_empty() {
                continue;
            }
            self.submit_sweep_get(
                RemoteKind::SweepIndexMeta,
                &format!("index-meta:{xid}"),
                format!("/v1/indexes/{xid}"),
                0,
            );
        }
    }

    // ---------- Async P1-A: TM submission & fill-in ----------
    // (DESIGN §2/§5-P1: the sweep's reads ride the TaskManager.
    // `remote.rs` routes every landed sweep event to
    // `on_sweep_event` below; the submission discipline —
    // one flight per slice, re-requests re-submitted on
    // landing, chain steps for the follow-ups the synchronous
    // body ran inline — lives in this block.)

    /// Submit one sweep GET through the TM. The submission
    /// point keeps the standing gates: `remote_submit_get`
    /// itself refuses with no active connection (the
    /// zero-access guard) and answers gated reads from the
    /// backoff gate without knocking — in both cases no flight
    /// is filed and the slice keeps its current value, exactly
    /// as the synchronous gated failure left it.
    pub(super) fn submit_sweep_get(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        path: String,
        chain: u8,
    ) {
        let req = SweepReq { kind, path, chain };
        let in_flight_fresh = self
            .sweep_flights
            .inflight
            .get(res_key)
            .map(|(_, started)| {
                started.elapsed() < std::time::Duration::from_secs(150)
            })
            .unwrap_or(false);
        if in_flight_fresh {
            // Already out: file the re-request; the landing
            // re-submits it (see SweepFlights). A re-request
            // filed over an earlier one merges its chain
            // steps in rather than overwriting — the earlier
            // filer's follow-ups (a chained meta pass, a
            // prune) are owed by whichever landing comes last.
            match self.sweep_flights.again.get_mut(res_key) {
                Some(existing) => existing.chain |= chain,
                None => {
                    self.sweep_flights
                        .again
                        .insert(res_key.to_string(), req);
                }
            }
            return;
        }
        // Not in flight — or in flight past every bound the
        // engine carries (150 s, the messages slot's overdue
        // bound): its event was lost with the context that
        // submitted it, so fall through and submit fresh; a
        // late event for the abandoned flight still lands
        // through the fill-in and applies idempotently.
        // A fresh submission satisfies any filed re-request.
        self.sweep_flights.again.remove(res_key);
        match self.remote_submit_get(kind, res_key, req.path.clone()) {
            SubmitResult::Flight(_) => {
                self.sweep_flights.inflight.insert(
                    res_key.to_string(),
                    (req, std::time::Instant::now()),
                );
            }
            SubmitResult::Gated(_) | SubmitResult::Refused(_) => {}
        }
    }

    /// Attach a chain step to a sweep request that is already
    /// outstanding (the re-request if one is filed, else the
    /// flight). When the request is not outstanding at all —
    /// already landed, or answered at its submission point —
    /// the step runs on the current data at once: the
    /// synchronous body's behavior when its read had already
    /// failed or finished before the follow-up's turn came.
    pub(super) fn sweep_chain(&mut self, res_key: &str, chain: u8) {
        if let Some(req) = self.sweep_flights.again.get_mut(res_key) {
            req.chain |= chain;
            return;
        }
        if let Some((req, _)) = self.sweep_flights.inflight.get_mut(res_key) {
            req.chain |= chain;
            return;
        }
        self.run_sweep_chain(chain);
    }

    /// The follow-up steps themselves, shared by the landing
    /// path and `sweep_chain`'s not-outstanding path.
    fn run_sweep_chain(&mut self, chain: u8) {
        if chain & SWEEP_CHAIN_INDEX_META != 0 {
            self.reread_index_meta_rest();
        }
        if chain & SWEEP_CHAIN_PRUNE_UNITS != 0 {
            self.prune_wall_selection();
        }
    }

    /// The O2 slice's cover-resolution pass, in TM form: one
    /// GET per live item whose source index has no cover yet.
    /// (The synchronous body knocked them inline through
    /// `resolve_showroom_covers`; that function remains in
    /// session.rs for the guest refresh, a different path.)
    /// The empty placeholder is parked before the submit,
    /// exactly as the synchronous pass parked it before its
    /// knock, so a failed cover is not retried within the
    /// same pass — the next live landing's empty-cover
    /// eviction re-arms it.
    fn submit_showroom_covers(&mut self) {
        for item in self.showroom_live.clone() {
            let src = s(&item, "source_index_id");
            if src.is_empty() || self.cover_fresh(&src) {
                continue;
            }
            self.put_cover_placeholder(&src);
            self.submit_sweep_get(
                RemoteKind::SweepIndexCover,
                &format!("index-cover:{src}"),
                format!("/v1/indexes/{src}"),
                0,
            );
        }
    }

    /// The sweep fill-in dispatcher: `remote.rs` routes every
    /// landed sweep event here (generation already validated,
    /// reachability latch already fed — both are the hub's
    /// seat, exactly as for the messages kinds). Each arm is
    /// the code that used to sit after the slice's synchronous
    /// call, verbatim in effect; a failed GET keeps the old
    /// value, as the synchronous `if let Ok` shape did.
    pub(super) fn on_sweep_event(
        &mut self,
        kind: RemoteKind,
        res_key: String,
        outcome: Result<Value, CallFail>,
    ) {
        // Close the flight's bookkeeping first: the landed
        // request's chain steps run after its own application,
        // and a re-request filed while it was out re-submits
        // last, so the freshest read is the one still flying
        // when this handler returns.
        let mut chain = 0u8;
        let mut again: Option<SweepReq> = None;
        if let Some((req, _)) = self.sweep_flights.inflight.remove(&res_key) {
            chain = req.chain;
            again = self.sweep_flights.again.remove(&res_key);
        }
        match kind {
            RemoteKind::SweepFolders => {
                if let Ok(v) = outcome {
                    self.folders = v
                        .get("folders")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    // The products scope rides its own
                    // owner-filtered face, not this one (the
                    // server's generic face serves no
                    // products rows): keep the slice the
                    // product face last landed, or the
                    // products tree would blank whenever a
                    // folders sweep lands in REST-fallback
                    // mode (left-sidebar convergence, user
                    // ruling 2026-12-05).
                    if !self.products.folders.is_empty() {
                        self.folders.retain(|f| s(f, "scope") != "products");
                        self.folders
                            .extend(self.products.folders.iter().cloned());
                    }
                    self.folders_gen += 1;
                }
            }
            RemoteKind::SweepGroups => {
                if let Ok(v) = outcome {
                    self.groups = v
                        .get("groups")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    // The REST tail's import-group default read
                    // the just-read groups list; its
                    // landing-time form runs here (a no-op once
                    // a group was ever chosen).
                    self.default_import_group();
                }
            }
            RemoteKind::SweepUnits => {
                if let Ok(v) = outcome {
                    self.units = v
                        .get("units")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.units_gen += 1;
                }
            }
            RemoteKind::SweepIndexes => {
                if let Ok(v) = outcome {
                    self.indexes = v
                        .get("indexes")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.indexes_gen += 1;
                }
            }
            RemoteKind::SweepOrgTree => {
                if let Ok(v) = outcome {
                    self.org = v;
                }
            }
            RemoteKind::SweepShowroomLive => match outcome {
                Ok(v) => {
                    // One P0 bucket landed (line VX): keep
                    // its rows in its own part and recompute
                    // the wall's list from both standing
                    // parts — the other bucket's previous
                    // rows stand in until its own landing.
                    let items = v
                        .get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if res_key.ends_with(":dept") {
                        self.canon_dept_rows = items;
                    } else {
                        self.canon_org_rows = items;
                    }
                    self.apply_canon_live();
                }
                Err(_) => {
                    self.backfill_showroom_from_cache();
                }
            },
            RemoteKind::SweepShowroomPending => {
                if let Ok(v) = outcome {
                    self.showroom_pending = v
                        .get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                }
            }
            RemoteKind::SweepReviewQueue => {
                if let Ok(v) = outcome {
                    self.submissions_pending = v
                        .get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                }
            }
            RemoteKind::SweepMySubmissions => {
                if let Ok(v) = outcome {
                    self.my_submissions = v
                        .get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                }
            }
            RemoteKind::SweepCachePolicy => {
                if let Ok(v) = outcome {
                    self.cache_policy = v;
                }
            }
            RemoteKind::SweepEnterpriseStatus => match outcome {
                Ok(v) => self.enterprise_status = v,
                Err(_) => {
                    self.enterprise_status =
                        json!({ "subscribed": false, "features": {} });
                }
            },
            RemoteKind::SweepInbox => match outcome {
                Ok(v) => {
                    self.inbox = v
                        .get("shares")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.persist_org_floor();
                }
                Err(_) => {
                    self.backfill_org_lists_floor();
                }
            },
            RemoteKind::SweepGroupSpaces => match outcome {
                Ok(v) => {
                    // The P0 group bucket's raw rows (line
                    // VX): the spaces the walls read are
                    // derived from them under my teams.
                    self.canon_group_rows = v
                        .get("items")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    self.rebuild_group_spaces();
                    self.persist_org_floor();
                }
                Err(_) => {
                    self.backfill_org_lists_floor();
                }
            },
            RemoteKind::SweepMyTeams => match outcome {
                Ok(v) => {
                    self.my_teams = v
                        .get("groups")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                    // The group spaces derive from the
                    // teams list (line VX): a teams landing
                    // re-derives them over the standing
                    // group-bucket rows.
                    self.rebuild_group_spaces();
                    self.persist_org_floor();
                }
                Err(_) => {
                    self.backfill_org_lists_floor();
                }
            },
            RemoteKind::SweepLibrary => {
                if let Ok(v) = outcome {
                    self.library_refs = v
                        .get("entries")
                        .and_then(|f| f.as_array())
                        .cloned()
                        .unwrap_or_default();
                }
            }
            RemoteKind::SweepProfileMe => {
                if let Ok(v) = outcome {
                    if let Some(u) = v.get("user") {
                        self.my_id = s(u, "id");
                    }
                    if let Some(p) = v.get("profile").and_then(|p| p.as_object()) {
                        self.settings.profile = p
                            .iter()
                            .map(|(k, val)| {
                                (k.clone(), val.as_str().unwrap_or("").to_string())
                            })
                            .collect();
                    }
                }
            }
            RemoteKind::SweepCompanyProfile => {
                if let Ok(v) = outcome {
                    if let Some(p) = v.get("fields").and_then(|p| p.as_object()) {
                        self.settings.company = p
                            .iter()
                            .map(|(k, val)| {
                                (k.clone(), val.as_str().unwrap_or("").to_string())
                            })
                            .collect();
                    }
                }
            }
            RemoteKind::SweepLanguages => match outcome {
                Ok(v) => self.apply_languages_payload(&v),
                Err(_) => {
                    // The synchronous body's fallback leg: with
                    // no session token, the local library's own
                    // copy of the list serves (its dispatcher
                    // claims the route in-process — never a
                    // network probe).
                    if self.token.is_none() {
                        self.load_content_languages_local();
                    }
                }
            },
            RemoteKind::SweepAiStatus => {
                if let Ok(v) = outcome {
                    self.ai_status = Some(v);
                }
            }
            RemoteKind::SweepIndexMeta => {
                if let Ok(d) = outcome {
                    if let Some(xid) = res_key.strip_prefix("index-meta:") {
                        let xid = xid.to_string();
                        if !self.cover_fresh(&xid) {
                            if let Some((vid, fell_back)) = self.cover_from_detail(&d) {
                                self.put_cover(&xid, vid, fell_back);
                            }
                        }
                    }
                }
            }
            RemoteKind::SweepIndexCover => {
                if let Ok(d) = outcome {
                    if let Some(src) = res_key.strip_prefix("index-cover:") {
                        if let Some((vid, fell_back)) = self.cover_from_detail(&d) {
                            self.put_cover(src, vid, fell_back);
                        }
                    }
                }
            }
            // Only sweep kinds are routed here (see remote.rs);
            // the messages kinds keep their own arms there.
            _ => {}
        }
        if chain != 0 {
            self.run_sweep_chain(chain);
        }
        if let Some(req) = again {
            let SweepReq { kind, path, chain } = req;
            self.submit_sweep_get(kind, &res_key, path, chain);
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
                    // Async P1-A: the meta pass chains off the
                    // indexes landing the tables submission just
                    // filed (the synchronous body ran it inline
                    // over the just-read list).
                    self.sweep_chain("sweep:indexes", SWEEP_CHAIN_INDEX_META);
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
                // The lazy-split throttle (design §3.1 point 1)
                // that used to space grouped-beat re-reads while
                // a split was running retired with the legacy
                // lazy import chain (phase 6 batch 1): nothing
                // produces per-frame grouped beats any more, so
                // consumption is never throttled.
                let throttled = false;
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
                        if local_bits & D_UNITS != 0 {
                            // Merge-cover fix (user ruling
                            // 2026-12-05): every entry
                            // re-anchor event — a merge on
                            // either route, a provisional
                            // settle, a draft-gone unmark —
                            // funnels through Change::Units,
                            // and no other bit tells the cover
                            // map. Run the meta pass in this
                            // same frame point: its liveness
                            // sweep drops covers pointing at
                            // dissolved versions and the pass
                            // re-resolves them from the live
                            // entries, instead of the wall
                            // serving the dead cover until
                            // the next restart.
                            self.reread_index_meta_local(None);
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
        let org_order: [(u32, &str, fn(&mut App)); 11] = [
            (D_SHOWROOM_LIVE, "O2", App::reread_showroom_live),
            (D_ORG_TREE, "O1", App::reread_org_tree),
            (D_SHOWROOM_PENDING, "O3", App::reread_showroom_pending),
            (D_REVIEW_QUEUE, "O4", App::reread_review_queue),
            (D_MY_SUBMISSIONS, "O5", App::reread_my_submissions),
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
