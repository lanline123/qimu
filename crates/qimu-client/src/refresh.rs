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
    OrgTree,
    ShowroomLive,
    ReviewQueue,
    MySubmissions,
    Inbox,
    GroupSpaces,
    MyTeams,
    Library,
    SessionProfile,
    Trash,
    LocalWork,
    OrgAll,
    All,
}

// DirtySet slice bits.
pub(super) const D_FOLDERS: u32 = 1 << 0;
pub(super) const D_GROUPS: u32 = 1 << 1;
pub(super) const D_ORG_TREE: u32 = 1 << 5;
pub(super) const D_SHOWROOM_LIVE: u32 = 1 << 6;
pub(super) const D_REVIEW_QUEUE: u32 = 1 << 8;
pub(super) const D_MY_SUBMISSIONS: u32 = 1 << 9;
pub(super) const D_INBOX: u32 = 1 << 11;
pub(super) const D_GROUP_SPACES: u32 = 1 << 12;
pub(super) const D_MY_TEAMS: u32 = 1 << 13;
pub(super) const D_LIBRARY: u32 = 1 << 14;
pub(super) const D_SESSION_PROFILE: u32 = 1 << 15;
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
    | D_SESSION_PROFILE;

/// The dirty set (design §2.1): a UI-thread slice bitset plus
/// the fine-grained L5 index-id set. Marking is a bit set —
/// synchronous, no queue, no lock; consumption happens at the
/// single frame point in `apply_dirty`. Cross-thread producers
/// never touch this: they keep posting through their existing
/// channels, and the UI-thread drain marks on their behalf.
#[derive(Default)]
pub(super) struct DirtySet {
    pub(super) bits: u32,
    /// A consistent folders/groups snapshot was explicitly asked
    /// for (LocalWork / All), not merely implied by ≥2 L bits.
    pub(super) local_consistent: bool,
}

impl DirtySet {
    pub(super) fn mark(&mut self, c: Change) {
        match c {
            Change::Folders => self.bits |= D_FOLDERS,
            Change::Groups => self.bits |= D_GROUPS,
            Change::OrgTree => self.bits |= D_ORG_TREE,
            Change::ShowroomLive => self.bits |= D_SHOWROOM_LIVE,
            Change::ReviewQueue => self.bits |= D_REVIEW_QUEUE,
            Change::MySubmissions => self.bits |= D_MY_SUBMISSIONS,
            Change::Inbox => self.bits |= D_INBOX,
            Change::GroupSpaces => self.bits |= D_GROUP_SPACES,
            Change::MyTeams => self.bits |= D_MY_TEAMS,
            Change::Library => self.bits |= D_LIBRARY,
            Change::SessionProfile => self.bits |= D_SESSION_PROFILE,
            Change::Trash => self.bits |= D_TRASH,
            Change::LocalWork => {
                self.bits |= D_LOCAL_BITS;
                self.local_consistent = true;
            }
            Change::OrgAll => self.bits |= D_ORG_BITS,
            Change::All => {
                self.bits |= D_LOCAL_BITS | D_ORG_BITS;
                self.local_consistent = true;
            }
        }
    }


    pub(super) fn has(&self, bit: u32) -> bool {
        self.bits & bit != 0
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bits == 0
    }

    pub(super) fn clear(&mut self) {
        self.bits = 0;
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

/// Accumulate one bucket in stable server order. A cursor is preferred;
/// older servers understand the accompanying offset and return a total.
#[derive(Default)]
struct PresentationPages {
    rows: Vec<Value>,
    seen: std::collections::HashSet<String>,
    offset: usize,
    after: Option<(i64, String)>,
}

impl PresentationPages {
    fn url(&self, base: &str) -> String {
        let mut url = format!("{base}&paging=cursor&limit=64&offset={}", self.offset);
        if let Some((time, id)) = &self.after {
            url.push_str(&format!("&after_ms={time}&after_id={}", query_component(id)));
        }
        url
    }

    /// None means a malformed or non-advancing page. Never replace a
    /// previously complete wall with a truncated reply.
    fn append(&mut self, mut response: Value) -> Option<bool> {
        let Value::Array(items) = response.get_mut("items")?.take() else { return None };
        let count = items.len();
        let previous = self.rows.len();
        self.offset = self.offset.checked_add(count)?;
        let more = response.get("has_more").and_then(Value::as_bool).unwrap_or_else(||
            response.get("total").and_then(Value::as_u64).is_some_and(|n| n > self.offset as u64));
        if more && response.get("has_more").is_some() {
            let last = items.last()?;
            let cursor = (last.get("created_ms")?.as_i64()?, last.get("id")?.as_str()?.to_owned());
            if self.after.as_ref() == Some(&cursor) {
                return None;
            }
            self.after = Some(cursor);
        }
        for item in items {
            let id = item.get("id")?.as_str()?;
            if !id.is_empty() && self.seen.insert(id.to_owned()) {
                self.rows.push(item);
            }
        }
        if more && self.rows.len() == previous {
            return None;
        }
        Some(more)
    }
}

struct SweepFlight {
    req: SweepReq,
    token: u64,
    started: std::time::Instant,
    pages: Option<PresentationPages>,
}

#[derive(Default)]
pub(super) struct SweepFlights {
    inflight:
        std::collections::HashMap<String, SweepFlight>,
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
        self.invalidate_refs_cache();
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
    /// The local library's change stamp (perf batch
    /// 2026-12-12): the invalidation key the #20/#30 wall
    /// list caches stand on. None with no library open or
    /// while the store lock is contended — both read as
    /// "cannot prove unchanged", never as "unchanged".
    pub(super) fn local_change_stamp(&self) -> Option<(u64, i64)> {
        self.local.as_ref().and_then(|local| local.change_stamp())
    }

    pub(super) fn pref_lang(&self) -> String {
        if let Some(code) = &self.content_lang_pref {
            return code.clone();
        }
        self.lang_priority_codes()
            .first()
            .cloned()
            .unwrap_or_default()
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
        // Product wall covers follow the same rule:
        // the per-language cache retires and the wall
        // re-reads, so its cards present the new
        // preference in place.
        self.pd_covers.clear();
        self.products.stale = true;
        // Assembled through the assembly line's
        // presentation layer at the NEW preference,
        // the same call refresh_local makes.
        self.reread_local_showroom();
        self.reload_release_browser();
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
        // The group-A view slots (#100 / #101 / #104)
        // whose opening projects from a canonical host
        // re-derive whole at the new preference (user
        // ruling 2026-12-13, 甲方案）: their page
        // sequence was an open-time snapshot of the old
        // language group, so a group with a different
        // page count never showed. A true temporary
        // sequence (no host) stands as built.
        self.rederive_canon_view_slots();
    }

    /// The construction parts over one canonical view
    /// host at the CURRENT content-language preference:
    /// title, the presented group's pages as view pages,
    /// page titles, and the canonical note references —
    /// the same parts the opening constructions spend
    /// (canonical_notes_parts per module seat,
    /// canonical_index_view_parts for an index, the bin
    /// preview's version-pages read with an empty save
    /// base). `None` when the host presents no page.
    pub(crate) fn canon_view_parts(
        &mut self,
        host: &CanonViewHost,
    ) -> Option<(
        String,
        Vec<ShowroomPage>,
        Vec<String>,
        std::collections::HashMap<(String, usize), CanonNoteRef>,
    )> {
        match host {
            CanonViewHost::Modules(seats) => {
                let mut pages: Vec<ShowroomPage> = Vec::new();
                let mut titles: Vec<String> = Vec::new();
                let mut canon_notes: std::collections::HashMap<
                    (String, usize),
                    CanonNoteRef,
                > = std::collections::HashMap::new();
                let mut single_title = String::new();
                for (module_id, version_id) in seats {
                    let Some(cu) =
                        self.canonical_snapshot_for_seat(module_id, version_id)
                    else {
                        continue;
                    };
                    let Some((title, ps, ts, ns)) =
                        crate::content_detail::canonical_notes_parts(&cu)
                    else {
                        continue;
                    };
                    if seats.len() == 1 {
                        single_title = title;
                    }
                    pages.extend(ps);
                    titles.extend(ts);
                    canon_notes.extend(ns);
                }
                if pages.is_empty() {
                    return None;
                }
                let title = if seats.len() == 1 {
                    single_title
                } else {
                    format!("所选 {} 个模块", seats.len())
                };
                Some((title, pages, titles, canon_notes))
            }
            CanonViewHost::Index(index_id) => {
                self.canonical_index_view_parts(index_id)
            }
            CanonViewHost::TrashVersion { version_id, title } => {
                let requested = self.pref_lang();
                let resp = self
                    .call_work(
                        "GET",
                        &format!(
                            "/v1/module-versions/{version_id}/pages?language={requested}"
                        ),
                        None,
                    )
                    .ok()?;
                let (resolved, _fallback, rows) =
                    crate::content_detail::canonical_pages_from(&resp);
                if rows.is_empty() {
                    return None;
                }
                let titles: Vec<String> =
                    rows.iter().map(|p| p.title.clone()).collect();
                let pages: Vec<ShowroomPage> = rows
                    .iter()
                    .enumerate()
                    .map(|(slot, p)| ShowroomPage {
                        version_id: version_id.clone(),
                        slot,
                        note: p.notes_text.clone(),
                        lang: resolved.clone(),
                    })
                    .collect();
                Some((
                    title.clone(),
                    pages,
                    titles,
                    std::collections::HashMap::new(),
                ))
            }
            CanonViewHost::Decks(ids) => {
                // The hall multi-select / share record
                // (lang-residual line 2026-12-14): each
                // deck's presentation re-read at the
                // CURRENT preference explicitly — never
                // an open deck frame's switch target,
                // which is that frame's view state, not
                // this sequence's. A deck that no longer
                // resolves drops out, the opening
                // construction's own rule.
                let pref = self.pref_lang();
                let mut pages: Vec<ShowroomPage> = Vec::new();
                let mut titles: Vec<String> = Vec::new();
                let mut canon_notes: std::collections::HashMap<
                    (String, usize),
                    CanonNoteRef,
                > = std::collections::HashMap::new();
                let mut decks = 0usize;
                let mut only_title = String::new();
                for id in ids {
                    let Some(item) = self.sr_resolve_item(id) else {
                        continue;
                    };
                    let Some(pres) =
                        self.canon_item_presentation_at(&item, &pref)
                    else {
                        continue;
                    };
                    let (ps, ts, ns) = canon_presentation_rows(&pres);
                    if ps.is_empty() {
                        continue;
                    }
                    decks += 1;
                    only_title = s(&item, "title");
                    pages.extend(ps);
                    titles.extend(ts);
                    canon_notes.extend(ns);
                }
                if pages.is_empty() {
                    return None;
                }
                let title = if decks == 1 {
                    only_title
                } else {
                    format!("所选 {decks} 份演示")
                };
                Some((title, pages, titles, canon_notes))
            }
        }
    }

    /// Re-derive the group-A view slots that project
    /// from a canonical host, whole, at the current
    /// preference (the language rebuild's view half).
    /// Page count, titles, scripts and the canonical
    /// save base re-read as one group — never reconciled
    /// by (version, slot) identity, which names the same
    /// slot in every language group and would carry the
    /// old group's buffers into the new one. Unsaved
    /// note buffers die with the switch (§五: unsaved
    /// edits are discarded, unconfirmed); the reading
    /// position clamps by slot. A host that presents no
    /// page at the new preference closes its slot —
    /// there is no sequence left to stand on.
    fn rederive_canon_view_slots(&mut self) {
        if let Some(mut st) = self.view_slots.thumbnails.take() {
            match st.canon_host.clone() {
                Some(host) => match self.canon_view_parts(&host) {
                    Some((title, pages, _, _)) => {
                        st.title = title;
                        st.pages = pages;
                        st.selected = st.selected.map(|i| {
                            i.min(st.pages.len().saturating_sub(1))
                        });
                        self.view_slots.thumbnails = Some(st);
                    }
                    None => {}
                },
                None => self.view_slots.thumbnails = Some(st),
            }
        }
        if let Some(mut st) = self.view_slots.notes.take() {
            match st.canon_host.clone() {
                Some(host) => match self.canon_view_parts(&host) {
                    Some((title, pages, titles, canon_notes)) => {
                        st.title = title;
                        st.item = json!({ "title": st.title.clone() });
                        st.edits =
                            pages.iter().map(|p| p.note.clone()).collect();
                        st.pages = pages;
                        st.titles = titles;
                        st.canon_notes = canon_notes;
                        // Attached state keyed by the old
                        // group's (version, slot) identities
                        // dies with the group (lang-residual
                        // line): dual-track personal-note
                        // marks would otherwise land on the
                        // new group's same-slot pages, and
                        // a legacy scripts array is the old
                        // group's save base — the canonical
                        // base above replaces it whole.
                        st.note_tracks.clear();
                        st.scripts.clear();
                        st.editing = None;
                        st.edit_focus = false;
                        st.edit_failed = None;
                        st.page_press = None;
                        st.page_drag = None;
                        st.view_order = None;
                        self.view_slots.notes = Some(st);
                    }
                    None => {}
                },
                None => self.view_slots.notes = Some(st),
            }
        }
        if let Some(mut st) = self.view_slots.normal.take() {
            match st.canon_host.clone() {
                Some(host) => match self.canon_view_parts(&host) {
                    Some((title, pages, _, canon_notes)) => {
                        st.item = json!({ "id": "", "title": title });
                        st.pages = pages;
                        st.canon_notes = canon_notes;
                        st.selected_page = st
                            .selected_page
                            .min(st.pages.len().saturating_sub(1));
                        st.note_edit = None;
                        st.note_edit_page = st.selected_page;
                        st.note_edit_focus = false;
                        st.scripts.clear();
                        st.view_lang = None;
                        st.order_locked = false;
                        st.page_press = None;
                        st.page_drag = None;
                        st.view_order = None;
                        st.order_changed = false;
                        self.view_slots.normal = Some(st);
                    }
                    None => {}
                },
                None => self.view_slots.normal = Some(st),
            }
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
        if mode == "trash" {
            self.trash.loaded = false;
        }
    }

    /// Working data from the local library: folders/groups
    /// reads (P0) and the local showroom rows (write paths
    /// go through the dispatch in `call_work`, not through
    /// here; the canonical walls read their own lists per
    /// frame).
    pub(super) fn refresh_local(&mut self) {
        self.showroom.cover_pages.clear();
        self.showroom.covers.clear();
        self.showroom.missing_release=None;
        // A local re-read sweep follows writes the changed()
        // seats may not have named (background import/translate
        // completions drain through here): the reference
        // snapshot re-queries after it.
        self.invalidate_refs_cache();
        let Some(local) = self.local.clone() else {
            return;
        };
        self.folders = local.list_folders();
        self.folders_gen += 1;
        self.groups = local.list_groups();
        // The content-language list loads FIRST in this
        // function too (the refresh_org discipline): the
        // showroom rows below present in its preference
        // head. The list's local copy lives in this
        // library's own settings, so a library switch must
        // re-read it here — the org sweep that used to
        // carry the load cannot be relied on (its tail is
        // starved on a standalone install; see
        // load_content_languages_local).
        self.load_content_languages_local();
        self.reread_local_showroom();
        // Message center: the local mirror list + real unread
        // badge ride the local refresh, so they are current
        // offline and at first paint.
        self.refresh_messages();
    }

    /// The local showroom rows alone, re-read in place:
    /// the #12 「我的」 wall and the #10 merged wall render
    /// from this cached list, so a local deck trashed
    /// through trash_add / the bottom-bar batch must
    /// re-read it or the card stays on the wall until the
    /// next refresh_local (user report 2026-12-13; the
    /// delete itself already landed in the trash). The
    /// rows present in the global content-language
    /// preference head (wall language-follow fix point
    /// 3): the same list head the detail faces read their
    /// priority from. An installation with no language
    /// list configured keeps the raw pinned rows. A pure
    /// local read — safe offline, like reread_library's
    /// seat on the favorites delete.
    pub(super) fn reread_local_showroom(&mut self) {
        if let Some(local) = self.local.clone() {
            let head = self.pref_lang();
            self.local_showroom =
                local.list_local_showroom((!head.is_empty()).then_some(head.as_str()));
            // The wall cards' cover slots, precomputed with
            // the rows (each row stamps its validated
            // cover_page) so a card frame never linear-scans
            // local_showroom to find its own row.
            self.local_showroom_cover = self.local_showroom.iter()
                .filter_map(|row| row["cover_page"].as_u64()
                    .map(|page| (s(row, "id"), page as usize)))
                .collect();
        }
    }


    /// The showroom live-wall slice of refresh_org, factored out
    /// verbatim so a single-item change to the wall (a showroom
    /// item trashed or restored) can re-read just this slice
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
            self.backfill_org_lists_floor();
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
            self.backfill_org_lists_floor();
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

    /// The O2 slice: the organization wall's feed; the
    /// fill-in applies a landed fetch (see
    /// `apply_canon_live`).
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
        let mut seen: std::collections::HashSet<_> = merged.iter().map(|v| s(v, "id")).collect();
        for item in &self.canon_dept_rows {
            let id = s(item, "id");
            if !id.is_empty() && seen.insert(id) {
                merged.push(item.clone());
            }
        }
        self.showroom_live = self.org_unshadowed(merged);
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
        if let Some(l) = v.get("languages").and_then(|p| p.as_array()) {
            let names: Vec<String> = l
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect();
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
            .map(|flight| {
                flight.req.path == req.path
                    && flight.started.elapsed() < std::time::Duration::from_secs(150)
            })
            .unwrap_or(false);
        if in_flight_fresh {
            // Already out: file the re-request; the landing
            // re-submits it after the final page (see SweepFlights).
            self.sweep_flights
                .again
                .insert(res_key.to_string(), req);
            return;
        }
        // Changing language or abandoning a timed-out page starts a new
        // sequence. The event token rejects replies from the previous one.
        self.sweep_flights.again.remove(res_key);
        let pages = matches!(kind, RemoteKind::SweepShowroomLive | RemoteKind::SweepGroupSpaces)
            .then(PresentationPages::default);
        self.sweep_flights.inflight.remove(res_key);
        self.start_sweep_page(res_key, req, pages);
    }

    fn start_sweep_page(&mut self, key: &str, req: SweepReq, pages: Option<PresentationPages>) -> bool {
        let path = match &pages {
            Some(p) => p.url(&req.path),
            None => req.path.clone(),
        };
        let SubmitResult::Flight(token) = self.remote_submit_get(req.kind, key, path) else {
            return false;
        };
        self.sweep_flights.inflight.insert(key.to_owned(), SweepFlight {
            req, token, pages, started: std::time::Instant::now(),
        });
        true
    }

    /// Land one bucket's rows. Only a completed pagination
    /// sequence reaches here (audit fix): a partial page
    /// set never replaces the standing rows, so a failure
    /// mid-sequence leaves the previous complete wall —
    /// or the floor under it — exactly as it was, instead
    /// of presenting the pages that happened to arrive as
    /// the whole bucket. The cost is cold-start latency:
    /// a multi-page bucket appears when its last page
    /// lands, not its first.
    fn land_presentation_rows(&mut self, key: &str, rows: Vec<Value>) {
        if key == "sweep:group-spaces" {
            self.canon_group_rows = rows;
            self.org_floor_complete.group_bucket = true;
            self.rebuild_group_spaces();
            self.persist_org_floor();
        } else if key.ends_with(":dept") {
            self.canon_dept_rows = rows;
            self.apply_canon_live();
        } else {
            self.canon_org_rows = rows;
            self.apply_canon_live();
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
        token: u64,
        kind: RemoteKind,
        res_key: String,
        outcome: Result<Value, CallFail>,
    ) {
        // A late reply from a timed-out flight must not advance a newer cursor.
        let Some(active) = self.sweep_flights.inflight.get(&res_key) else { return };
        if active.token != token {
            return;
        }
        let Some(flight) = self.sweep_flights.inflight.remove(&res_key) else { return };
        if let Some(mut pages) = flight.pages {
            let first = pages.offset == 0;
            let next = outcome.ok().and_then(|v| pages.append(v));
            match next {
                Some(true) => {
                    // More pages follow: accumulate only.
                    // Nothing lands until the sequence
                    // completes (see land_presentation_rows),
                    // so a failure or a gated next page
                    // discards the partial set whole.
                    if self.start_sweep_page(&res_key, flight.req, Some(pages)) {
                        return;
                    }
                }
                Some(false) => self.land_presentation_rows(&res_key, pages.rows),
                None if kind == RemoteKind::SweepGroupSpaces && first => self.backfill_org_lists_floor(),
                None => {}
            }
            if let Some(req) = self.sweep_flights.again.remove(&res_key) {
                self.submit_sweep_get(req.kind, &res_key, req.path);
            }
            return;
        }
        let again = self.sweep_flights.again.remove(&res_key);
        match kind {
            RemoteKind::SweepOrgTree => {
                if let Ok(v) = outcome {
                    self.org = v;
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
                    // Cache identity conversion (line C):
                    // a landed verdict converts the local
                    // versions that submission carried into
                    // read-only cache of the server versions
                    // (the pending rows recorded at send
                    // time name them); rejected / expired
                    // drops the pending rows and the local
                    // copy stays editable. Idempotent — a
                    // converted submission has no pending
                    // rows left for the next sweep.
                    if let Some(local) = self.local.clone() {
                        let mut converted = 0usize;
                        let mut diverged = 0usize;
                        for item in &self.my_submissions {
                            if let Ok(outcome) = local.apply_org_cache_verdict(
                                &s(item, "id"),
                                &s(item, "state"),
                                &s(item, "landed_index_id"),
                                &s(item, "landed_showroom_id"),
                            ) {
                                converted += outcome.converted;
                                diverged += outcome.diverged;
                            }
                        }
                        if converted > 0 {
                            self.msg = format!(
                                "投稿已通过：本地 {converted} 个版本已转为服务器版本缓存（只读，修改请创建草稿）"
                            );
                            self.refresh_local();
                        } else if diverged > 0 {
                            self.msg = format!(
                                "投稿已通过，但本地 {diverged} 个版本在投稿后已被修改，未转为缓存，仍可编辑"
                            );
                        }
                    }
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
                    self.org_floor_complete.inbox = true;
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
                    self.org_floor_complete.my_teams = true;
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
        self.invalidate_refs_cache();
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
        self.invalidate_refs_cache();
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
        self.invalidate_refs_cache();
        if refresh_v2_enabled() {
            self.dirty.mark(c);
        }
    }

    /// Consume everything marked so far, immediately (or, with
    /// the gray switch off, the legacy full refresh).
    pub(super) fn flush_dirty_now(&mut self) {
        self.invalidate_refs_cache();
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
            self.dirty.bits &= !D_LOCAL_BITS;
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
        }

        // ---- org group: O2 first (the wall is the user's
        // focus), then enum order (design §2.3 step 4). A failed
        // GET keeps the old value and still clears the bit — the
        // legacy sweep's semantics; the next related event
        // re-reads.
        let org_order: [(u32, &str, fn(&mut App)); 9] = [
            (D_SHOWROOM_LIVE, "O2", App::reread_showroom_live),
            (D_ORG_TREE, "O1", App::reread_org_tree),
            (D_REVIEW_QUEUE, "O4", App::reread_review_queue),
            (D_MY_SUBMISSIONS, "O5", App::reread_my_submissions),
            (D_INBOX, "O7", App::reread_inbox),
            (D_GROUP_SPACES, "O8", App::reread_group_spaces),
            (D_MY_TEAMS, "O9", App::reread_my_teams),
            (D_LIBRARY, "O10", App::reread_library),
            (D_SESSION_PROFILE, "O11", App::reread_session_profile),
        ];
        // Dead-server backoff (2026-12-02 freeze fix): while
        // the cooldown runs (or a probe is in flight / just
        // fired), the REST slices hold their fire AND keep
        // their dirty bits — a reachable probe verdict
        // re-marks OrgAll, and an answered user call clears
        // the cooldown, after which the kept bits drain as
        // usual. (Before this gate the org group
        // consulted neither the latch nor any backoff: every
        // marked slice paid a full dead-server knock inside
        // the frame, ~2s apiece against a dead loopback.)
        let org_blocked = self.org_patrol_blocked();
        for (bit, label, reread) in org_order {
            if org_blocked {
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
        // Orphaned-page sweep (line C): module pages left
        // without any reference for 30s are deleted by
        // core; opening the library ran it once, and this
        // frame poll seat re-runs it at most every 10s
        // while the app stands open, so a page orphaned
        // mid-session is collected without a restart.
        // This is purely local GC over the local library —
        // it never touches the server, so it keeps running
        // signed out: the "未登录后台巡查全停" ruling stops
        // SERVER patrols, not local housekeeping. The store
        // lock is only try-locked — a busy store (an import
        // or edit holding it) skips this cycle and the
        // next poll retries; a failed sweep is silent for
        // the same reason. Neither path blocks the UI.
        if self.orphan_sweep_due.is_none_or(|due| now >= due) {
            self.orphan_sweep_due =
                Some(now + std::time::Duration::from_secs(10));
            // Byte GC on the same seat (ruling
            // 2026-12-21 21:20: orphaned bytes take the
            // same 30-second grace as orphaned pages).
            // Discovery — the full mark-and-sweep that
            // stamps new candidates — runs when the
            // library stamp moved since the last
            // discovery (a deletion orphaned bytes), when
            // the page sweep just deleted entities (their
            // blobs orphan in the same pass), or on a
            // 60-second long-stop; between discoveries the
            // core gate only reads the candidate ledger
            // and sweeps when a candidate has expired.
            // Deletions are capped per pass in core;
            // remaining expired candidates pull the next
            // patrol forward instead of waiting 10s.
            let stamp_now = sample_lib_stamp(&local.root);
            let discovery_due = self.file_gc_discovery_stamp != Some(stamp_now)
                || self.file_gc_last_discovery.is_none_or(|last| {
                    now.duration_since(last)
                        >= std::time::Duration::from_secs(60)
                });
            if let Ok(mut store) = local.store.try_lock() {
                let now_ms = qimu_core::auth::now_ms();
                let pages_deleted = store
                    .sweep_orphaned_module_pages_at(now_ms)
                    .map(|report| report.deleted)
                    .unwrap_or(0);
                let report = store.sweep_orphan_files_patrol_at(
                    now_ms,
                    discovery_due || pages_deleted > 0,
                );
                if discovery_due || pages_deleted > 0 {
                    self.file_gc_last_discovery = Some(now);
                    // Absorb our own sweeps' writes so they
                    // do not retrigger discovery next tick.
                    self.file_gc_discovery_stamp =
                        Some(sample_lib_stamp(&local.root));
                }
                if let Ok(Some(report)) = report {
                    if report.remaining_expired > 0 {
                        self.orphan_sweep_due = Some(now);
                    }
                }
            }
        }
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

#[cfg(test)]
mod presentation_page_tests {
    use super::PresentationPages;
    use serde_json::json;

    #[test]
    fn cursors_are_encoded_and_repeated_pages_stop() {
        let mut pages = PresentationPages::default();
        let first = json!({"items":[{"id":"a&b","created_ms":42}],"has_more":true});
        assert_eq!(pages.append(first.clone()), Some(true));
        let url = pages.url("/v1/presentations?scope=org");
        assert!(url.contains("after_ms=42"));
        assert!(url.contains("after_id=a%26b"));
        assert_eq!(pages.append(first), None);
    }

    #[test]
    fn legacy_offsets_count_raw_rows_but_merge_distinct_ids() {
        let mut pages = PresentationPages::default();
        assert_eq!(pages.append(json!({"items":[{"id":"a"},{"id":"b"}],"total":4})), Some(true));
        assert!(pages.url("/v1/presentations?scope=dept").contains("offset=2"));
        assert_eq!(pages.append(json!({"items":[{"id":"b"},{"id":"c"}],"total":4})), Some(false));
        assert_eq!(pages.rows.len(), 3);
        assert_eq!(pages.rows[2]["id"], "c");
    }
}
