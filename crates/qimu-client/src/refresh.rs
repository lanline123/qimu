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
    IndexMeta,
    OrgTree,
    ShowroomLive,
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
pub(super) const D_INDEX_META: u32 = 1 << 4;
pub(super) const D_ORG_TREE: u32 = 1 << 5;
pub(super) const D_SHOWROOM_LIVE: u32 = 1 << 6;
pub(super) const D_REVIEW_QUEUE: u32 = 1 << 8;
pub(super) const D_MY_SUBMISSIONS: u32 = 1 << 9;
pub(super) const D_INBOX: u32 = 1 << 11;
pub(super) const D_GROUP_SPACES: u32 = 1 << 12;
pub(super) const D_MY_TEAMS: u32 = 1 << 13;
pub(super) const D_LIBRARY: u32 = 1 << 14;
pub(super) const D_SESSION_PROFILE: u32 = 1 << 15;
pub(super) const D_CACHE_INDEX: u32 = 1 << 16;
pub(super) const D_TRASH: u32 = 1 << 17;
pub(super) const D_LOCAL_BITS: u32 = D_FOLDERS | D_GROUPS;
pub(super) const D_ORG_BITS: u32 = D_ORG_TREE
    | D_SHOWROOM_LIVE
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
    /// A consistent folders/groups snapshot was explicitly asked
    /// for (LocalWork / All), not merely implied by ≥2 L bits.
    pub(super) local_consistent: bool,
}

impl DirtySet {
    pub(super) fn mark(&mut self, c: Change) {
        match c {
            Change::Folders => self.bits |= D_FOLDERS,
            Change::Groups => self.bits |= D_GROUPS,
            Change::IndexMeta => self.bits |= D_INDEX_META,
            Change::OrgTree => self.bits |= D_ORG_TREE,
            Change::ShowroomLive => self.bits |= D_SHOWROOM_LIVE,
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

#[derive(Clone)]
pub(super) struct SweepReq {
    kind: RemoteKind,
    path: String,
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
    /// After an import settles or a batch delete lands, drop
    /// wall selection ids whose modules no longer exist
    /// (grouping absorbed the one-page wrappers): the bottom
    /// bar must not count or act on dead ids (audit N1).
    /// The alive set is the canonical module list — the same
    /// read the wall itself presents (retire batch 2: the
    /// legacy units list this used to read is gone).
    pub(super) fn prune_wall_selection(&mut self) {
        let alive: Vec<String> = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .map(|m| s(m, "id"))
            .collect();
        self.content.module_multi.retain(|id| alive.contains(id));
        if let Some(sel) = &self.content.module_selected_id {
            if !alive.contains(sel) {
                self.content.module_selected_id = None;
            }
        }
        if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
            w.multi.retain(|id| alive.contains(id));
            if let Some(sel) = &w.selected {
                if !alive.contains(sel) {
                    w.selected = None;
                }
            }
        }
    }

    /// The import `Opened` beat's non-blocking refresh:
    /// folders/groups through the store's try-lock snapshot
    /// (the canonical walls re-read their own lists per
    /// frame; this beat keeps the sidebar lists current
    /// without parking the UI thread on the lock the
    /// grouping stage holds). Returns false when the lock
    /// is held, leaving `open_refresh_pending` set so the
    /// drain retries on the following frames.
    pub(super) fn refresh_opened(&mut self) -> bool {
        let Some(local) = self.local.clone() else {
            return true;
        };
        match local.try_snapshot() {
            Some((folders, groups)) => {
                self.folders = folders;
                self.folders_gen += 1;
                self.groups = groups;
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

    /// Refresh dispatcher (local-first P0/P4): working data
    /// is fed by the in-process local library's canonical
    /// reads (the walls read them per frame); folders/groups
    /// ride refresh_local, and only the organization
    /// surfaces go over REST. With no local library open
    /// (its open failed) there is no working-data feed at
    /// all — the REST fallback that used to stand in was
    /// abolished (user ruling 2026-12-12); the organization
    /// sweep still runs so org faces stay reachable, and
    /// the startup modal has already told the user the
    /// library is closed.
    pub(super) fn refresh_all(&mut self) {
        // M3 summary line (kind=all); a no-op unless perf is on.
        let perf_t = std::time::Instant::now();
        let perf_before = perf_rest_snapshot();
        if self.local.is_some() {
            self.refresh_local();
        }
        self.refresh_org();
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
    /// only a restart heals it. Covers are consumed only by
    /// legacy-anchored showroom items, so the sweep judges
    /// exactly the source indexes those items name: a cover
    /// whose version no longer exists in this library is
    /// dead and dropped here; the meta pass that follows
    /// re-resolves it from the live entries. Covers of
    /// indexes no standing item names are not ours to judge
    /// and stay. Local mode only. Returns how many covers
    /// were dropped. (Retire batch 2: the alive set used to
    /// be built from the legacy units/indexes lists; it now
    /// reads the items themselves plus a version-existence
    /// lookup.)
    pub(super) fn drop_dead_covers(&mut self) -> usize {
        let Some(local) = self.local.clone() else {
            return 0;
        };
        let source_ids: std::collections::HashSet<String> = self
            .showroom_live
            .iter()
            .chain(self.local_showroom.iter())
            .map(|item| s(item, "source_index_id"))
            .filter(|id| !id.is_empty())
            .collect();
        if source_ids.is_empty() {
            return 0;
        }
        let before = self.index_covers.len();
        self.index_covers.retain(|(xid, _lang), c| {
            !source_ids.contains(xid)
                || c.vid.is_empty()
                || local.version_exists(&c.vid)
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
        self.reread_index_meta_local(None);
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
        // The insert-pick session (user ruling
        // 2026-12-11) is a pick session over the old
        // display set in the same way: it retires with
        // the rebuild, picks discarded.
        self.insert_pick = None;
        // The change-version session (user rulings
        // 2026-12-04 23:20 / 2026-12-11) is a pick session
        // over the old display set in the same way: it
        // retires with the rebuild, the unconfirmed version
        // choice discarded.
        self.change_version = None;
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


    /// Post-folder-delete refresh (delete-freeze round 2,
    /// 2026-11-25): a folder delete can only change the
    /// folder tree itself and the modules / indexes homed
    /// in it (lifted one level up, or gone to the trash),
    /// plus the trash page's rows — so re-read the folders,
    /// prune the wall selection against the canonical
    /// module list, re-run the cover meta pass, and mark
    /// the trash stale (its page and sidebar counts reload
    /// on entry; the trash page is not visible while a
    /// sidebar folder delete lands). Org surfaces cannot
    /// move. (Retire batch 2: the units/indexes list
    /// re-reads this used to run are gone with those lists;
    /// the canonical walls re-read per frame.)
    pub(super) fn refresh_after_folder_delete(&mut self, mode: &str) {
        self.reread_folders();
        self.prune_wall_selection();
        self.reread_index_meta_local(None);
        if mode == "trash" {
            self.trash.loaded = false;
        }
    }

    /// Working data from the local library: folders/groups
    /// reads (P0) plus the per-index cover pass assembled
    /// locally (P1 — write paths go through the dispatch in
    /// `call_work`, not through here; the canonical walls
    /// read their own lists per frame).
    pub(super) fn refresh_local(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        self.folders = local.list_folders();
        self.folders_gen += 1;
        self.groups = local.list_groups();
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
        // Per-index cover pass (P1): covers for the
        // legacy-anchored showroom items are assembled from
        // the local store.
        self.reread_index_meta_local(None);
    }

    /// The L5 slice (design §1.1): per-index cover fill
    /// from the local store, for the legacy-anchored
    /// showroom items standing on the walls (the cover
    /// map's only consumers). `only` restricts the pass to
    /// the given index ids (the fine-grained dirty set);
    /// `None` is the full form. An index is skipped only
    /// when its cover is fresh under the current language
    /// preference (wall language-follow, 2026-12-04): a
    /// preference promotion must be able to re-resolve
    /// covers without waiting for a fresh sweep. (Retire
    /// batch 2: the enumeration used to walk the legacy
    /// indexes list; it now walks the source indexes the
    /// standing items actually name.)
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
        let mut seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let source_ids: Vec<String> = self
            .showroom_live
            .iter()
            .chain(self.local_showroom.iter())
            .map(|item| s(item, "source_index_id"))
            .filter(|id| !id.is_empty() && seen.insert(id.clone()))
            .collect();
        for xid in source_ids {
            if let Some(ids) = only {
                if !ids.contains(&xid) {
                    continue;
                }
            }
            if self.cover_fresh(&xid) {
                continue;
            }
            if let Some(d) = local.index_detail(&xid, "main") {
                if let Some((vid, fell_back)) = self.cover_from_detail(&d) {
                    self.put_cover(&xid, vid, fell_back);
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
        let rest_slices: [fn(&mut App); 11] = [
            App::reread_org_tree,
            App::reread_showroom_live,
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
            );
        }
    }

    /// O11 part 1: the cache policy.
    pub(super) fn reread_cache_policy(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepCachePolicy,
            "sweep:cache-policy",
            "/v1/settings/cache-policy".to_string(),
        );
    }

    /// 企业订阅信号（企业一期，DESIGN §2.3）：读失败按全关处理（fail-closed）——
    /// 失败形态在回填里落地（见 `on_sweep_event` 的 SweepEnterpriseStatus 臂）。
    pub(super) fn reread_enterprise_status(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepEnterpriseStatus,
            "sweep:enterprise-status",
            "/v1/enterprise/status".to_string(),
        );
    }

    /// The O7 slice: the share inbox.
    pub(super) fn reread_inbox(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepInbox,
            "sweep:inbox",
            "/v1/shares/inbox".to_string(),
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
        );
    }

    /// The O9 slice: my custom groups.
    pub(super) fn reread_my_teams(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepMyTeams,
            "sweep:my-teams",
            "/v1/custom-groups".to_string(),
        );
    }

    /// The O10 slice: my library references.
    pub(super) fn reread_library(&mut self) {
        self.submit_sweep_get(
            RemoteKind::SweepLibrary,
            "sweep:library",
            "/v1/library".to_string(),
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
        );
        self.submit_sweep_get(
            RemoteKind::SweepCompanyProfile,
            "sweep:company-profile",
            "/v1/company-profile".to_string(),
        );
        self.load_content_languages();
        self.submit_sweep_get(
            RemoteKind::SweepAiStatus,
            "sweep:ai-status",
            "/v1/ai/status".to_string(),
        );
    }


    // ---------- Async P1-A: TM submission & fill-in ----------
    // (DESIGN §2/§5-P1: the sweep's reads ride the TaskManager.
    // `remote.rs` routes every landed sweep event to
    // `on_sweep_event` below; the submission discipline —
    // one flight per slice, re-requests re-submitted on
    // landing — lives in this block.)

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
    ) {
        let req = SweepReq { kind, path };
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
            self.sweep_flights
                .again
                .insert(res_key.to_string(), req);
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
        // Close the flight's bookkeeping first: a re-request
        // filed while it was out re-submits last, so the
        // freshest read is the one still flying when this
        // handler returns.
        let mut again: Option<SweepReq> = None;
        if self.sweep_flights.inflight.remove(&res_key).is_some() {
            again = self.sweep_flights.again.remove(&res_key);
        }
        match kind {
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
        if let Some(req) = again {
            let SweepReq { kind, path } = req;
            self.submit_sweep_get(kind, &res_key, path);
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

        // ---- local group: folders/groups slices plus the
        // cover meta pass. Working data itself is canonical
        // and read per frame by its faces; there is no
        // units/indexes list left to refresh (retire batch
        // 2), and with no local library open there is no
        // local feed at all — the REST fallback was
        // abolished (user ruling 2026-12-12), so local dirt
        // simply clears.
        let local_bits = self.dirty.bits & D_LOCAL_BITS;
        if self.local.is_none() {
            self.dirty.bits &= !(D_LOCAL_BITS | D_INDEX_META);
            self.dirty.index_ids.clear();
            self.dirty.local_consistent = false;
        } else {
            if local_bits != 0 {
                let t = std::time::Instant::now();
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
                    // the read can hide no write — anything
                    // it covers, the read has just taken in —
                    // and a write that lands after the sample
                    // moves the stamp again, so the next poll
                    // fires. On lock contention nothing is
                    // adopted: the retry re-samples.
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
                    true
                };
                if consumed {
                    self.dirty.bits &= !D_LOCAL_BITS;
                    self.dirty.local_consistent = false;
                    self.last_local_reread = Some(std::time::Instant::now());
                    slices.push(format!("L:{}ms", t.elapsed().as_millis()));
                    consumed_any = true;
                }
            }
            if self.dirty.has(D_INDEX_META) {
                // Merge-cover fix (user ruling 2026-12-05):
                // every entry re-anchor event — a merge on
                // either route, a provisional settle, a
                // draft-gone unmark — marks IndexMeta, and no
                // other bit tells the cover map. The pass's
                // liveness sweep drops covers pointing at
                // dissolved versions and re-resolves them
                // from the live entries, instead of the wall
                // serving the dead cover until the next
                // restart.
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
        let org_order: [(u32, &str, fn(&mut App)); 10] = [
            (D_SHOWROOM_LIVE, "O2", App::reread_showroom_live),
            (D_ORG_TREE, "O1", App::reread_org_tree),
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
    /// samples before its snapshot read and adopts the
    /// sample once the read lands). A partial (single-slice)
    /// own write therefore leaves the stamp ahead of the
    /// baseline, and the next poll fires one LocalWork
    /// snapshot that re-reads both tables and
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

    /// Single-slice local re-reads (design §2.3 step 2):
    /// exactly one list call each.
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
