//! 演示厅域：演示状态与五区墙、演示详情/普通视图、封面与离线缓存。

use super::*;


/// sdInfo (bottom bar, T5 ruling 2026-11-24): a read-only
/// metadata snapshot of one showroom item, computed at click
/// time and rendered as an overlay. Display strings are
/// prebuilt; a field the item does not carry arrives as
/// "—", never invented.
pub(super) struct DeckInfoState {
    pub(super) title: String,
    pub(super) pages: String,
    pub(super) source_index: String,
    pub(super) version: String,
    pub(super) submitter: String,
    pub(super) scope: String,
}

/// Showroom page state (drill retrofit): zone + folder filter
/// are page-level; the deck is a frame. The live/pending lists
/// stay App-level data caches, like units/indexes.
pub(super) struct ShowroomState {
    pub(super) zone: String, // org | library | inbox
    /// One-shot landing correction for the org zone (org
    /// slice convergence, 2026-12-04): the state is born on
    /// the org wall, but a client with no organisation
    /// presence at all (no saved connection, no session, no
    /// org list) lands on the library wall instead — the
    /// local layer is that client's whole product. Runs
    /// once, on the first wall render; an explicit pick of
    /// the org zone afterwards is never overridden.
    pub(super) org_landing_done: bool,
    pub(super) folder: Option<String>,
    /// The org zone tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): set by a double-click on a
    /// showroom-scope folder row, cleared by any plain
    /// click (and by the sidebar's scope / group picks,
    /// which clear `folder` the same way). While it is
    /// Some, the org wall shows the anchor's subtree in
    /// the folder presentation; `folder` above stays the
    /// plain selection in both states.
    pub(super) folder_anchor: Option<String>,
    /// One-shot scroll intent for the org wall's grouped
    /// presentation (the unified landing, user ruling
    /// 2026-12-05): registered by a plain click on the org
    /// tree, from any depth. The shared slot shape —
    /// Some(None) = the wall's top, Some(Some(id)) = that
    /// folder's group. Spent by plaza_wall_body_face, the
    /// one render both org grouped presentations share.
    pub(super) folder_scroll: Option<Option<String>>,
    /// One-shot scroll intent for the library wall (the
    /// unified landing, user ruling 2026-12-05): a plain
    /// click on the library tree lands on the 本地演示
    /// group — the one group that holds folder-filed
    /// decks — so a bare flag is the whole slot. Spent by
    /// library_view on that group's header.
    pub(super) library_scroll: bool,
    /// Selected folder of the library scope's tree (rendered in
    /// the 我的 zone below its fixed view rows; folderfix
    /// 2026-11-30 — the tree is the scope's only listing
    /// surface). Mostly tree state: library entries carry no
    /// folder assignment the wall could filter by — the one
    /// exception is the local decks （本地演示）, which carry a
    /// client-side filing (App::library_folder_of) the wall
    /// honors under a selected folder (move-to-folder, user
    /// ruling 2026-12-02).
    pub(super) library_folder: Option<String>,
    /// The library tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): while it is Some, the
    /// library wall's local-decks group narrows to the
    /// anchor's subtree; the plain selection above no
    /// longer narrows anything by itself.
    pub(super) library_anchor: Option<String>,
    /// Same, for the inbox scope's tree in the 分享 zone.
    pub(super) inbox_folder: Option<String>,
    /// The inbox tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): while it is Some, the
    /// inbox wall narrows to the anchor's subtree.
    pub(super) inbox_anchor: Option<String>,
    pub(super) share_source: usize,
    /// The org zone's sidebar scope filter (org slice
    /// convergence, 2026-12-04; the field keeps its name —
    /// it is the same seat the retired 全部 zone's filter
    /// sat in): 0 = the whole derived visible set, 1 =
    /// 全组织面 only, 2 = 部门面 only, 3 = group spaces
    /// only. A pure presentation filter over the org wall —
    /// the zone itself stays "org".
    pub(super) all_filter: usize,
    /// The org zone's sidebar search text (title match).
    pub(super) all_search: String,
    /// The restored 全部 zone's sidebar source filter
    /// (user ruling 2026-12-04 restoring the zone the
    /// same day's convergence retired): 0 = the whole
    /// four-source merged set, 1 = 公共 only, 2 = 我的
    /// only, 3 = 分享 only, 4 = 群组 only. The org zone
    /// took over all_filter / all_search at the
    /// convergence, so the 全部 zone carries its own
    /// pair rather than fight over the org seats. A pure
    /// presentation filter over the merged wall — the
    /// zone itself stays "all".
    pub(super) uni_filter: usize,
    /// The 全部 zone's sidebar search text (title match).
    pub(super) uni_search: String,
    /// The 分享 (inbox) zone's 待保存 filter (user ruling
    /// 2026-11-30): when on, the inbox wall shows only the
    /// shares not yet saved into my library — the list the
    /// sidebar's 待保存 · N button counts. Toggled by that
    /// button; reset on every zone switch.
    pub(super) inbox_unsaved_only: bool,
    /// In-progress long-press drag of an inbox wall card
    /// toward the sidebar folder tree (move-to-folder, user
    /// ruling 2026-12-02): created by the shared card fn in
    /// the inbox zone, run by showroom_wall's housekeeping;
    /// the inbox scope's folder tree consumes the drop and
    /// retires it. The filing it feeds is the client-side
    /// inbox assignment map (App::inbox_folder_of), which the
    /// inbox wall honors under a selected folder.
    pub(super) inbox_press: Option<InboxPress>,
    pub(super) group_id: Option<String>,
    pub(super) selected_card: Option<String>,
    /// Ctrl/⌘-click multi-selection, in click order, over
    /// the same id space as `selected_card` (the shared
    /// selection model, user ruling 2026-11-30). The
    /// effective set is `multi` when non-empty, else the
    /// anchor as a one-card set (see `targets`).
    pub(super) multi: Vec<String>,
    /// Full card rects of the current frame's wall render
    /// (every card the wall built, selectable or not),
    /// rebuilt by every showroom_wall render: the
    /// blank-click hit test reads them.
    pub(super) frame_rects: Vec<egui::Rect>,
    /// In-progress long-press drag of a wall card toward the
    /// sidebar folder tree (move-to-folder, user ruling
    /// 2026-12-02): created by the plaza / local card fns,
    /// run by showroom_wall's housekeeping; the folder tree
    /// consumes the drop and retires it.
    pub(super) deck_press: Option<DeckPress>,
    /// In-progress long-press drag of a card on the merged
    /// org wall (#10), toward an in-wall reorder (user
    /// ruling 2026-12-02: #30's complete drag, wired to #10
    /// as well): created by the org wall's card fns in the
    /// wall's merged mode, run by showroom_wall's
    /// housekeeping, and resolved against `order_rects`
    /// after the wall renders — the content wall's press
    /// discipline, one wall over.
    pub(super) order_press: Option<DeckOrderPress>,
    /// (selection id, outer rect) of every card the merged
    /// org wall built this frame, in display order: the
    /// reorder resolve's geometry, the way the content
    /// wall's card_rects serve its own resolve. Rebuilt by
    /// every showroom_wall render beside `frame_rects`.
    pub(super) order_rects: Vec<(String, egui::Rect)>,
    pub(super) stack: NavStack<SrFrame>,
}

impl Default for ShowroomState {
    fn default() -> Self {
        Self {
            zone: std::env::var("QIMU_ZONE").unwrap_or_else(|_| "org".into()),
            org_landing_done: false,
            folder: None,
            folder_anchor: None,
            folder_scroll: None,
            library_scroll: false,
            library_folder: None,
            library_anchor: None,
            inbox_folder: None,
            inbox_anchor: None,
            share_source: 0,
            all_filter: 0,
            all_search: String::new(),
            uni_filter: 0,
            uni_search: String::new(),
            inbox_unsaved_only: false,
            inbox_press: None,
            group_id: None,
            selected_card: None,
            multi: Vec::new(),
            frame_rects: Vec::new(),
            deck_press: None,
            order_press: None,
            order_rects: Vec::new(),
            stack: NavStack::new(SrFrame::Wall),
        }
    }
}

impl ShowroomState {
    /// The effective selection the deck bar acts on: the
    /// multi set when non-empty, else the anchor as a
    /// one-element set.
    pub(super) fn targets(&self) -> Vec<String> {
        if !self.multi.is_empty() {
            self.multi.clone()
        } else if let Some(id) = &self.selected_card {
            vec![id.clone()]
        } else {
            Vec::new()
        }
    }

    /// One card click under the shared selection model.
    pub(super) fn select_click(&mut self, order: &[String], id: &str, mods: egui::Modifiers) {
        apply_wall_select(&mut self.selected_card, &mut self.multi, order, id, mods);
    }
}

/// One frame of the showroom drill stack (design §4).
pub(super) enum SrFrame {
    Wall,
    Deck(DeckState),
}

/// 讲稿视图（原型 presentDlg，整页 sheetpage）：一整页页面流——
/// 每页一行，左稿面（真实渲染图）、右讲稿栏。自视图槽位二期
/// （2026-12-01）起它不再是压在 deck 详情帧之上的栈帧，而是
/// App 级备注槽（view_slots.notes）的载荷：宿主可以是演示稿、
/// 索引或临时页序（见 NotesHost），渲染认 home 页作用域，关闭
/// 时按宿主把保存过的讲稿回写宿主状态（演示稿见
/// sync_present_notes）。
/// 每行带前移/后移调序钮（退役的帧内讲稿列表原有、视图拆页时
/// 随模式摘除，用户 2026-11-30 令补回）：调序在本视图内交换相
/// 邻行，演示稿宿主下关闭时经同一回写落为详情帧的工作序
/// （DeckState.reorder，与墙面拖拽同一机制），不即时改钉版页序。
/// One page's dual-track note state in the 讲稿视图 (org
/// mode, user ruling 2026-11-30 — the #406 discipline merged
/// into #212): which track the page's note box shows, and the
/// personal note loaded for it from the local client-settings
/// KV (None = none stored on this machine; the mine track
/// then displays the official script as its base). Keyed in
/// SrPresentState by page identity (version id + slot), so a
/// row reorder never scrambles tracks.
pub(super) struct PresentNoteTrack {
    pub(super) mine: bool,
    pub(super) my_note: Option<String>,
}

/// What hosts one opening of the 备注视图 (view slots,
/// phase 2): the view itself — rows, note boxes, dual
/// tracks, the scripts save — is one implementation for
/// every host; the host only decides what a close folds
/// back into and whether the header's title carries the
/// deck rename channel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NotesHost {
    /// A showroom deck: the item is the deck item (its
    /// header is the std_title, rename included), and a
    /// close folds the saved scripts and any row reorder
    /// back into the deck frame it covered
    /// (sync_present_notes, identity-checked).
    Deck,
    /// An index (the #7 overview's selection or the #7c
    /// detail): the item is the index detail payload, and
    /// a close folds the saved scripts back into the open
    /// detail frame's payload, so the detail the user
    /// returns to reads them without a reload.
    Index,
    /// A temporary page sequence or a single version (a
    /// wall selection): saves go straight to the store
    /// through the scripts PUT; there is no host state to
    /// fold back into.
    Plain,
}

pub(super) struct SrPresentState {
    pub(super) item: Value,
    pub(super) pages: Vec<ShowroomPage>,
    /// Per-page slide titles (captions under the rendered slide;
    /// empty when the resolving payload carried none).
    pub(super) titles: Vec<String>,
    /// Full scripts arrays per resolved version id — the save
    /// payload base: PUT /v1/versions/:id/scripts takes the whole
    /// array, so a save must start from the version's complete
    /// scripts, never from this view's excerpted pages alone. A
    /// page whose version is absent here renders its script
    /// read-only: reconstructing a partial array could blank
    /// scripts at slots this view never loaded.
    pub(super) scripts: std::collections::HashMap<String, Vec<String>>,
    /// Per-page edit buffers, seeded from the pages' scripts;
    /// a buffer commits on focus loss （就地保存， prototype
    /// presentCommit) through the same scripts path the unit
    /// detail uses — saving never bumps a version. Since the
    /// notes convergence (user ruling 2026-11-30) a buffer is
    /// live only while its row's editor is open (`editing`);
    /// opening an editor seeds the buffer from the row's shown
    /// text (its track's), exactly the #406 note box's
    /// discipline.
    pub(super) edits: Vec<String>,
    /// The row whose note editor is open, if any (the #406 /
    /// #216 two-state discipline merged into #212, user
    /// ruling 2026-11-30): every other row renders its note
    /// as display text, and a double-click on its box opens
    /// the editor. Opening one row's editor first commits
    /// the row being edited, the #216 page-switch rule.
    pub(super) editing: Option<usize>,
    /// One-shot focus request for the freshly opened editor
    /// (the #406 note_edit_focus pattern).
    pub(super) edit_focus: bool,
    /// The row whose last official-track commit did not file
    /// (a failed save): its buffer in `edits` is unsaved text
    /// that re-opening the editor must keep, not re-seed —
    /// the failure-retention discipline, recorded explicitly
    /// so a track flip can never re-file one track's text
    /// into the other.
    pub(super) edit_failed: Option<usize>,
    /// Dual-track note state per page identity (org mode):
    /// lazily loaded from the local KV on first render of a
    /// row, keyed by (version id, slot) — never by row
    /// position, so reorders cannot misfile a personal note.
    pub(super) note_tracks:
        std::collections::HashMap<(String, usize), PresentNoteTrack>,
    /// Row drag reorder (user ruling 2026-11-30: the #211
    /// wall's long-press drag, merged into #212 alongside
    /// the 前移/后移 buttons): the candidate press on a row's
    /// slide (slot + the shared gate) and the row being
    /// dragged once the gate arms — SrNormalState's rail
    /// drag fields, same discipline.
    pub(super) page_press: Option<PagePress>,
    pub(super) page_drag: Option<usize>,
    /// Page-order lock (langviews line, user ruling
    /// 2026-12-03): a notes view built from a
    /// language-switched host (a switched deck frame or
    /// index detail) shows the switched sequence — the
    /// 前移/后移 buttons and the row drag stand down, so
    /// no order collected here can fold into the host
    /// frame's working order when the view closes (the
    /// switched view is read-only, the detail's own gate).
    /// Note editing is unaffected: a script belongs to
    /// the version on screen, switched or not (the line-C
    /// caliber the deck builders already follow).
    pub(super) order_locked: bool,
    /// 讲稿栏开关 (prototype 讲稿：开/关）: off hides the note
    /// column and the slides take the full row width.
    pub(super) script_on: bool,
    /// The prototype toasts 已就地保存这一页。 exactly once per
    /// opening (presentState.edited); later saves stay silent.
    pub(super) saved_once: bool,
    /// The page this opening belongs to (view slots, phase
    /// 2): the notes view is an App-level slot now, not a
    /// showroom stack frame — it renders only while its home
    /// page is current, and its badge and lit bar button
    /// scope to that page, the seq_thumbs home discipline.
    pub(super) home: Page,
    /// What hosts this opening: the fold-back a close
    /// performs and the header's form follow it — see
    /// NotesHost.
    pub(super) host: NotesHost,
    /// The opening's title for the header and the badge:
    /// the deck title for the deck host (whose header
    /// renders the item itself through std_title; this
    /// field mirrors it at build time), the index name,
    /// the sequence title or the block title for the other
    /// hosts, whose headers render this text in the
    /// std_title form.
    pub(super) title: String,
    /// The opening's identity (deck / index / version /
    /// sequence key): re-opening the same object is a no-op
    /// that keeps the live view — and its open editor —
    /// exactly as it is, and the render's scroll identity
    /// salts on it.
    pub(super) view_key: String,
    /// The host index's id / branch (Index host only; empty
    /// otherwise): the projection (view ruling 2026-12-04)
    /// matches the open detail frame on this pair.
    pub(super) index_id: String,
    pub(super) branch: String,
    /// A view-local working order (page identities) left by
    /// an in-view row reorder: a notes view's order folds
    /// into its host only at close (sync_present_notes /
    /// the index script fold), so until then the order
    /// rides here and re-applies over each fresh per-frame
    /// derivation.
    pub(super) view_order: Option<Vec<(String, usize)>>,
}

/// 演示 deck 帧状态：条目本体 + 已解析的来源索引（可空：个人
/// 组装或加载失败时逐页列表不可用，与旧 sr_deck=None 同义）。
pub(super) struct DeckState {
    pub(super) item: Value,
    pub(super) pages: Vec<ShowroomPage>,
    pub(super) selected_page: Option<usize>,
    /// A view-page switch chosen in the title-row segctl
    /// （普通视图 / 讲稿）: the dispatcher opens that page over
    /// this frame once the render is done (the preview_request
    /// pattern — the frame is taken out of the stack while it
    /// renders, so the push must wait). Since the 2026-11-30
    /// ruling (a page number belongs to the view) the switches
    /// are page changes; the deck frame itself is only the
    /// thumbnails page (#211) and stores no view mode.
    pub(super) page_request: Option<DeckView>,
    /// The 普通视图 page's rail width as last left on this
    /// deck (the prototype's dnRailW memory, scoped to the
    /// deck's opening): the normal page seeds from it and
    /// folds its final width back on close.
    pub(super) normal_rail_w: f32,
    /// The 普通视图 page's notes-box height as last left on
    /// this deck: the same memory discipline as normal_rail_w
    /// (seeded at open, folded back on close, scoped to the
    /// deck's opening — never persisted to disk).
    pub(super) normal_notes_h: f32,
    /// A single-page preview open chosen on the page wall
    /// (a card double-click): the dispatcher opens the #406
    /// light at this sequence position once the render is
    /// done (the page_request pattern — the frame is taken
    /// out of the stack while it renders, so the open must
    /// wait). Since the 2026-12-01 convergence the target
    /// is the content-side light, not a frame of this stack.
    pub(super) preview_request: Option<usize>,
    /// Set by the detail breadcrumb; the dispatcher pops the frame.
    pub(super) closed: bool,
    /// N4 personal reorder (user ruling 2026-11-25): the working
    /// page order while the user rearranges this deck's pages
    /// for a personal save-as. `pages` always keeps the item's
    /// pinned order and is never mutated by reordering — the
    /// formal faces (presentation engines, exports, the 讲稿视图
    /// whose saves write into the original versions' scripts)
    /// keep resolving it. `Some(order)` is a permutation of the
    /// same pages; the page wall and the single-page preview
    /// render it, and saving materializes it as a NEW local
    /// showroom item, after which this returns to None and the
    /// wall shows the pinned order again.
    pub(super) reorder: Option<Vec<ShowroomPage>>,
    /// The copy saved by the last successful save-as on this
    /// frame (list_local_showroom shape), kept so the top toolbar
    /// can offer a jump into it; a fresh adjustment clears
    /// it (the note belongs to the previous arrangement).
    pub(super) saved_copy: Option<Value>,
    /// Page-card drag state on the thumbnails wall: the
    /// candidate press (display index + long-press gate) and,
    /// in `page_drag`, the index being dragged once the gate
    /// arms. Managed from raw pointer input like the sidebar
    /// folder drag, and — since the 2026-11-30 convergence
    /// ruling — through the SAME LongPressGate: a page card
    /// arms its drag on the shared rest, not on movement. (The
    /// prototype arms on movement; the trigger rhythm is a
    /// declared difference — the drop semantics are unchanged.)
    pub(super) page_press: Option<PagePress>,
    /// The display index being dragged once the press arms.
    pub(super) page_drag: Option<usize>,
    /// 「查看我的副本」: the saved copy whose deck opens OVER
    /// this frame (S7, user ruling 2026-11-30: push, not
    /// replace — back pops one step to this frame, with its
    /// state intact). Set by the reorder bar; consumed by the
    /// showroom dispatcher after this frame's render (the frame
    /// is taken out of the stack while it renders, so opening
    /// the copy's deck must wait until it is put back).
    pub(super) jump_to: Option<Value>,
    /// 整份语言切换 (lang-switch line C, user rulings
    /// 2026-12-03 14:19 / 14:32 / 14:41): this deck viewed in
    /// a counterpart language. A VIEW state only — the item
    /// payload, its publish pins and the store are never
    /// written; closing the frame forgets the switch (no
    /// memory across openings). While `view_lang` is set the
    /// detail page is read-only (its write actions grey out)
    /// and `pages` holds the switched sequence; `pages_orig`
    /// keeps the pre-switch sequence verbatim for the switch
    /// back.
    pub(super) view_lang: Option<String>,
    pub(super) pages_orig: Option<Vec<ShowroomPage>>,
    /// The per-entry resolve inputs for the switch (the
    /// lang-resolve route's `items`, built from the item
    /// payload's resolved entries at open) with `lang_spans`
    /// giving each entry's (start, len) segment of the page
    /// sequence. None when the deck's pages did not come
    /// from the item payload itself (source-index / cache
    /// fallback decks) — those decks cannot be switched
    /// entry-wise and their Swap slot renders disabled.
    pub(super) lang_src: Option<Vec<Value>>,
    pub(super) lang_spans: Vec<(usize, usize)>,
    /// The open-time probe's available languages (codes in
    /// discovery order; the toolbar sorts them by the global
    /// priority list). None = the probe itself went
    /// unanswered (the deck's pages are not in this library —
    /// an organization deck): the Swap slot renders disabled.
    pub(super) lang_avail: Option<Vec<String>>,
    /// Canonical language switch (line SR1-e): this deck
    /// is anchored on a canonical module index, so its
    /// probe and its switch run the canonical channel —
    /// the anchored index's presentation re-read through
    /// the unified resolution chain
    /// (`LocalStore::showroom_canon_entries_at`, core's
    /// `read_showroom_canon_entries`, the #20.1.3 published
    /// face's own read) — and never the legacy lang-resolve
    /// chain. Set by the probe for every canon-anchored
    /// deck, answered or not: an unanswered probe (the
    /// index is not in this library) keeps `lang_avail`
    /// None and the Swap seat renders its standing
    /// not-in-this-library wording. `lang_src` stays None
    /// for such decks — it names the LEGACY resolve inputs
    /// and a canon deck has none.
    pub(super) lang_canon: bool,
    /// A canon deck's own language, captured by the probe
    /// from the pre-switch presentation: once a switch
    /// replaces the frame's `canon_entries`, the item no
    /// longer reports it, but the toolbar's way-back row
    /// still names it (the legacy deck reads its own
    /// language off its never-rewritten resolved rows;
    /// this is the canon deck's equivalent record).
    pub(super) lang_own: Option<String>,
    /// A canon deck's pre-switch `canon_entries`, kept
    /// verbatim for the switch back — the canon twin of
    /// `pages_orig`: clearing the switch restores exactly
    /// what the open presented, never a re-resolution.
    pub(super) canon_entries_orig: Option<Vec<Value>>,
    /// Preference auto-presentation (user ruling
    /// 2026-12-04): the open-time default has fired for
    /// this deck frame — the probe landing applies the
    /// global preference language at most once per open.
    /// A manual switch back promotes the deck's own
    /// language in the same pick, so it never re-fires
    /// against the user.
    pub(super) lang_auto_pref: bool,
    /// Async P1-B: the source-index GET backing this deck's
    /// pages is still in flight (the item payload carried no
    /// pages); the fill-in settles the pages (server payload,
    /// then the offline cache) and only then runs the
    /// language probe, as the synchronous open sequenced it.
    pub(super) pages_pending: bool,
    /// Async P1-B: the language probe's inputs, stashed at
    /// submission — the fill-in sets lang_src / lang_spans /
    /// lang_avail together, as the synchronous probe did.
    pub(super) lang_probe_stash: Option<(Vec<Value>, Vec<(usize, usize)>)>,
    /// Async P3: the language-switch APPLICATION in flight
    /// for this deck (the resolve + home-unit GETs pipeline)
    /// as (TM token, target language); the landing checks
    /// the token and `lang_apply_seq` before it may rebuild
    /// the pages (DESIGN §5.2: a superseded application's
    /// late result never lands).
    pub(super) lang_apply_flight: Option<(u64, String)>,
    /// Async P3: bumped by every application submit and by
    /// every switch back to the original — a landing whose
    /// captured sequence no longer matches is void.
    pub(super) lang_apply_seq: u64,
    /// Per-entry kept-original flags under the current
    /// switch (parallel to lang_src): true where the entry
    /// stayed in its original language because no usable
    /// counterpart exists (missing) — the wall marks those
    /// pages 缺译. `lang_scattered` is the
    /// subset whose pages DO have counterparts, just not
    /// co-located in one version （对偶散居）.
    pub(super) lang_kept: Vec<bool>,
    pub(super) lang_scattered: Vec<bool>,
    /// The unavailable subset of the kept-original entries
    /// (parallel to lang_src): the entry's own resolved
    /// version does not stand in this library, so the
    /// resolve never looked for a counterpart — the wall
    /// marks those pages with the grey 不在本地库 chip and
    /// NO orange frame (split out of the 缺译 mark,
    /// unified with the index side 2026-12-03).
    pub(super) lang_unavail: Vec<bool>,
    /// Counterpart versions' full scripts arrays, fetched at
    /// switch time: the note base the deck's views merge
    /// over the item payload's own map (which only covers
    /// the original versions).
    pub(super) lang_scripts: std::collections::HashMap<String, Vec<String>>,
    /// Per-page titles under the switch, parallel to
    /// `pages` while switched (the item payload's titles
    /// belong to the original pages).
    pub(super) lang_titles: Vec<String>,
}

/// 普通视图状态（用户裁定 2026-11-30「页码按视图定」：普通视图是
/// 演示稿自己的一个页 #216，不是 #211 页内的一档）：左缩略图栏
/// （宽可拖）+ 单页大图 + 该页讲稿（原型 deckNormalHtml 的
/// 形态）。视图槽位四期（2026-12-01 存活定义）起住普通槽
/// （ViewSlots.normal），不再是压在 deck 详情帧之上的栈帧：
/// 槽位跨页存活、只在 home 页出画，关闭时读到的页与栏宽
/// 回写宿主详情帧（sync_normal_back，与 #212 关闭时回写
/// 讲稿同理）——宿主帧还在时。
///
/// 可编辑口径（用户真机报告 2026-11-30：本页原为只读，用户
/// 指出左侧应可编辑）：左栏瓦片走 #211 页墙同一套长按拖序，
/// 拖出的顺序是本帧的工作序、关页时折回详情帧的
/// DeckState.reorder；讲稿在台下备注框里双击可改（#406 备注
/// 框形态），失焦经全量 scripts 数组就地保存不升版。
/// What hosts a 普通视图 opening (view projection, user
/// ruling 2026-12-04): the view re-reads its host's current
/// payload every frame — a deck frame's display pages, an
/// index detail frame's view rows, or, for a temporary
/// sequence, the sequence itself (it has no host behind it;
/// the pages ARE the payload and stay in the state).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NormalSrc {
    Deck,
    Index,
    Pages,
}

pub(super) struct SrNormalState {
    pub(super) item: Value,
    /// The host this opening projects from (see NormalSrc).
    pub(super) src: NormalSrc,
    /// The host index's id / branch (Index source only;
    /// empty otherwise): the projection matches the open
    /// detail frame on this pair, the build_index_normal
    /// discipline.
    pub(super) index_id: String,
    pub(super) branch: String,
    /// A view-local working order (page identities) left by
    /// a rail reorder on an Index / Pages source: the host
    /// never absorbs a normal view's order for those hosts
    /// (the close-out folds order only into a deck frame),
    /// so the order rides here and re-applies over each
    /// fresh derivation until the view closes. A deck
    /// source never sets this — its moves write through to
    /// the deck frame's own working order at drop time.
    pub(super) view_order: Option<Vec<(String, usize)>>,
    /// The page this view was opened from (view slots
    /// phase 4): the slot renders only while this page is
    /// the current page — the seq_thumbs home discipline.
    /// Showroom for a deck's own view, Index for an index's,
    /// the opening page for a temporary sequence's.
    pub(super) home: Page,
    pub(super) pages: Vec<ShowroomPage>,
    pub(super) selected_page: usize,
    pub(super) rail_w: f32,
    /// The notes box's height on this page (its top edge is a
    /// drag divider); seeded from / folded back to the deck
    /// frame's normal_notes_h, the rail width's discipline.
    pub(super) notes_h: f32,
    /// The note save base (full per-version scripts arrays),
    /// built exactly like the 讲稿视图's (build_deck_notes):
    /// a page is editable only when its version is covered
    /// here — PUTting a partial array would blank scripts at
    /// slots this page never loaded.
    pub(super) scripts: std::collections::HashMap<String, Vec<String>>,
    /// The open note editor's buffer (the #406 note box's
    /// shape): Some while the box is in edit mode, committed
    /// on focus loss / page switch / close, dropped on Esc.
    pub(super) note_edit: Option<String>,
    /// The display index `note_edit` belongs to (the buffer is
    /// positional: a rail reorder commits it before moving).
    pub(super) note_edit_page: usize,
    pub(super) note_edit_focus: bool,
    pub(super) saved_once: bool,
    /// Rail page drag state: the candidate press (display
    /// index + long-press gate) and the index being dragged
    /// once the gate arms — DeckState's wall fields, same
    /// shapes, same gate (drag.rs).
    pub(super) page_press: Option<PagePress>,
    pub(super) page_drag: Option<usize>,
    /// Dispatcher close-fold flag (the in-page segctl that
    /// used to set this was removed 2026-11-30 — view switches
    /// ride the bottom bar; the bottom-bar back path pops this
    /// frame directly and folds through the same sync).
    pub(super) closed: bool,
    /// A view-page switch chosen inside this page:
    /// the dispatcher pops this frame first, then opens the
    /// target page over the deck frame it restores.
    pub(super) switch_to: Option<DeckView>,
    /// Whether the rail drag has moved the working order
    /// away from the order this view opened with (set by
    /// normal_move_page). The close-out folds a changed
    /// order into the host deck frame when that frame is
    /// still there; when it is gone, this flag is what the
    /// close prompt reads (user ruling 2026-12-01 00:31:
    /// prompt at close — no silent drop, no new save
    /// channel).
    pub(super) order_changed: bool,
    /// Page-order lock (langviews line, user ruling
    /// 2026-12-03): a normal view built from a
    /// language-switched host (a switched deck frame or
    /// index detail) shows the switched sequence — the
    /// rail drag stands down, so the order can never move
    /// and nothing folds into the host's working order
    /// on close (the switched view is read-only, the
    /// detail's own gate). Note editing is unaffected: a
    /// note belongs to the version on screen, switched
    /// or not (the line-C caliber).
    pub(super) order_locked: bool,
}

/// The deck's view pages (user ruling 2026-11-30: a page
/// number belongs to the view, not to the object — every
/// place that opens the same view lands on the same page
/// number). Thumbnails is the deck frame itself (#211),
/// Normal its own page (#216, the normal view slot since
/// phase 4), Notes the 讲稿视图 page (#212, the notes view
/// slot since the view-slots phase 2). The enum names
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DeckView {
    Thumbnails,
    Normal,
    Notes,
}

pub(super) struct IndexMaintenanceReturn {
    pub(super) index_id: String,
    pub(super) branch: String,
    pub(super) entry_pos: usize,
}

#[derive(Clone)]
pub(super) enum BarViewTarget {
    Showroom {
        item: Value,
        pages: Vec<ShowroomPage>,
        from: usize,
    },
    Index {
        index_id: String,
        branch: String,
        name: String,
        from: usize,
    },
    Unit {
        unit_id: String,
        title: String,
        version: Value,
        from: usize,
        single_page: bool,
    },
    /// A temporary page sequence (multi-select play, user
    /// ruling 2026-11-30): pages drawn from several versions,
    /// played as one ad-hoc index. Nothing is registered or
    /// persisted; the sequence is assembled on open, the way
    /// the share dialog assembles its Pages subject.
    Pages {
        title: String,
        pages: Vec<ShowroomPage>,
    },
}

#[derive(Clone)]
pub(super) struct ShowroomPage {
    pub(super) version_id: String,
    pub(super) slot: usize,
    pub(super) note: String,
}

/// Resolve excerpt tokens to page positions in a version's JSON:
/// page entity ids match the version's page references, legacy
/// numeric tokens match positionally — the client's mirror of
/// qimu_core::store::excerpt_positions (the one compat read).
pub(super) fn excerpt_positions_json(version: &Value, tokens: &[Value]) -> Vec<usize> {
    let total = i(version, "page_count").max(0) as usize;
    let pages = version.get("pages").and_then(|p| p.as_array());
    let mut out: Vec<usize> = Vec::new();
    for slot in tokens {
        let Some(tok) = slot.as_str() else { continue };
        if tok.starts_with("pg_") {
            if let Some(pages) = pages {
                for (pos, p) in pages.iter().enumerate() {
                    if p.get("id").and_then(|x| x.as_str()) == Some(tok)
                        && pos < total
                        && !out.contains(&pos)
                    {
                        out.push(pos);
                    }
                }
            }
        } else if let Ok(n) = tok.parse::<usize>() {
            if n < total && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

pub(super) fn showroom_pages(deck: &Value) -> Vec<ShowroomPage> {
    showroom_pages_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// The canonical entries a canon-anchored item carries
/// (line SR1-a): the showroom list — the server handler and
/// its local mirror alike — attaches `canon_entries` to an
/// item anchored on a module index: the index's pin board
/// read through the unified resolution chain, entry for
/// entry the #20.1.3 published face's read. Legacy items
/// carry no such key.
pub(super) fn showroom_canon_entries(item: &Value) -> Vec<Value> {
    item["canon_entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Whether the item is anchored on a canonical module
/// index (line SR1-a): such an item presents through
/// `canon_entries` and its canonical anchor pair, never
/// through the legacy source/commit fields (both empty by
/// construction).
pub(super) fn showroom_is_canon(item: &Value) -> bool {
    !s(item, "canon_index_id").is_empty()
}

/// The page count a wall card presents for an item. Legacy
/// items flatten their pinned rows into the page sequence
/// and present its length, exactly as before. A
/// canon-anchored item's list payload carries entries, not
/// pages — its page sequence is assembled from the
/// canonical page store (line SR1-c) — so the card presents
/// no count rather than a fabricated zero.
pub(super) fn showroom_card_pages(item: &Value) -> Option<i64> {
    if showroom_is_canon(item) {
        return None;
    }
    Some(showroom_pages(item).len() as i64)
}

/// The flattened page sequence over one resolved-entries
/// row set — showroom_pages' core, addressed at the row
/// slice directly so a switched index frame's synthetic
/// rows flatten without cloning the whole detail payload
/// (the view-projection refresh, user ruling 2026-12-04:
/// views re-read the host's current payload per frame).
pub(super) fn showroom_pages_of_rows(entries: &[Value]) -> Vec<ShowroomPage> {
    let mut pages = Vec::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        pages.extend(slots.into_iter().map(|slot| {
            ShowroomPage {
                version_id: version_id.clone(),
                slot,
                note: version["scripts"]
                    .get(slot)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }
        }));
    }
    pages
}

/// The deck's own language (lang-switch line C): the first
/// resolved entry's language — its row stamp first, the
/// resolved version's stamp behind it — normalized to a
/// code. A deck's entries ride one source index, so the
/// first entry names the deck; the zh fallback only covers
/// payloads that carry no language at all.
pub(super) fn deck_own_lang(item: &Value) -> String {
    for entry in item["resolved_entries"].as_array().into_iter().flatten() {
        let code = lang_code_of(&s(entry, "lang"));
        if !code.is_empty() {
            return code;
        }
        let code = lang_code_of(&s(&entry["resolved"], "lang"));
        if !code.is_empty() {
            return code;
        }
    }
    // Canon-anchored items (line SR1-b) carry no legacy
    // rows: their own language is the first canonical
    // entry's reported language — the language its
    // resolution actually landed in.
    for entry in item["canon_entries"].as_array().into_iter().flatten() {
        let code = lang_code_of(&s(entry, "language"));
        if !code.is_empty() {
            return code;
        }
    }
    "zh".to_string()
}

/// Build the language-switch resolve inputs from a deck
/// payload (line C, the lang-resolve contract's C-side
/// assembly): one item per resolved entry — its pinned
/// version id and the entry's page entity ids in view
/// order — plus the (start, len) segment each entry's
/// pages occupy in the flattened sequence. Returns None
/// when the items cannot address the pages exactly: an
/// entry whose page entity ids the payload does not carry,
/// or a flattened sequence that does not reproduce
/// `pages` — the pages then came from a fallback payload,
/// not this item, and the deck is not switchable.
pub(super) fn deck_lang_src(
    item: &Value,
    pages: &[ShowroomPage],
) -> Option<(Vec<Value>, Vec<(usize, usize)>)> {
    let mut items = Vec::new();
    let mut spans = Vec::new();
    let mut flat: Vec<(String, usize)> = Vec::new();
    for entry in item["resolved_entries"].as_array().into_iter().flatten() {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        let start = flat.len();
        let mut ids = Vec::new();
        for &slot in &slots {
            let pid = version["pages"].get(slot).map(|p| s(p, "id")).unwrap_or_default();
            if pid.is_empty() {
                return None;
            }
            ids.push(pid);
            flat.push((version_id.clone(), slot));
        }
        spans.push((start, slots.len()));
        let mut item = json!({ "version_id": version_id, "pages": ids });
        // A follow-latest entry flags itself, as the
        // index face's items do (pin-by-number model,
        // user ruling 2026-12-05 13:51): its presentation
        // in any language is that language's own line
        // head of the module, not a bound counterpart.
        if entry["entry"]["policy"].as_str() == Some("follow_latest") {
            item["follow_latest"] = json!(true);
        }
        items.push(item);
    }
    if flat.len() != pages.len()
        || flat
            .iter()
            .zip(pages.iter())
            .any(|((v, slot), p)| v != &p.version_id || slot != &p.slot)
    {
        return None;
    }
    Some((items, spans))
}

/// Whether the page at `index` stayed in the deck's
/// original language under the current switch (line C):
/// Some(scattered) for a missing entry's page — the wall
/// marks it 缺译， or 对偶散居 when `scattered` — and None
/// for switched pages, for unavailable pages (see
/// `deck_page_unavailable`) and for the unswitched deck.
pub(super) fn deck_page_missing(st: &DeckState, index: usize) -> Option<bool> {
    if st.view_lang.is_none() {
        return None;
    }
    let entry = st
        .lang_spans
        .iter()
        .position(|(start, len)| index >= *start && index < start + len)?;
    if st.lang_kept.get(entry).copied().unwrap_or(false) {
        Some(st.lang_scattered.get(entry).copied().unwrap_or(false))
    } else {
        None
    }
}

/// Whether the page at `index` belongs to an entry whose
/// own resolved version does not stand in this library
/// under the current switch: the resolve returned
/// `unavailable` for it, so it stayed in its original
/// language without a counterpart ever being looked up —
/// the wall marks it 不在本地库 (grey, no orange frame),
/// the deck twin of the index side's Unavailable mark.
/// Same spans derivation as `deck_page_missing`, split
/// from the same per-entry flags `deck_lang_switch` fills.
pub(super) fn deck_page_unavailable(st: &DeckState, index: usize) -> bool {
    if st.view_lang.is_none() {
        return false;
    }
    let Some(entry) = st
        .lang_spans
        .iter()
        .position(|(start, len)| index >= *start && index < start + len)
    else {
        return false;
    };
    st.lang_unavail.get(entry).copied().unwrap_or(false)
}

/// The flattened page sequence of SELECTED resolved
/// entries of an index detail payload (the #7c share
/// resolution, user ruling 2026-11-30): showroom_pages'
/// per-entry flattening — excerpt slots applied — over
/// only the given entry positions, in the order given
/// (callers pass entry_targets(), already ascending).
pub(super) fn detail_entry_pages(detail: &Value, positions: &[usize]) -> Vec<ShowroomPage> {
    let mut pages = Vec::new();
    let Some(entries) = detail["resolved_entries"].as_array() else {
        return pages;
    };
    for &pos in positions {
        let Some(entry) = entries.get(pos) else {
            continue;
        };
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        pages.extend(slots.into_iter().map(|slot| ShowroomPage {
            version_id: version_id.clone(),
            slot,
            note: version["scripts"]
                .get(slot)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }));
    }
    pages
}

/// One version's full page sequence as ShowroomPages
/// (the content wall's share resolution, user ruling
/// 2026-11-30): every slot in order, the version's own
/// scripts riding as the pages' notes — the same
/// flattening showroom_pages applies per resolved entry.
pub(super) fn version_pages(version: &Value) -> Vec<ShowroomPage> {
    let version_id = s(version, "id");
    let total = i(version, "page_count").max(0) as usize;
    (0..total)
        .map(|slot| ShowroomPage {
            version_id: version_id.clone(),
            slot,
            note: version["scripts"]
                .get(slot)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect()
}

/// Move one page of the 普通视图 frame's working order (the
/// rail drag's drop): deck_move_page's semantics — the seam
/// is an insertion index in the pre-move sequence, the
/// dragged page's landing slot becomes the selection. The
/// frame's `pages` is already a working copy (seeded from
/// the deck's display pages); whether it still matches the
/// deck's pinned order is judged at close, in
/// sync_normal_back.
pub(super) fn normal_move_page(st: &mut SrNormalState, from: usize, target_insert: usize) {
    if from >= st.pages.len() {
        return;
    }
    let page = st.pages.remove(from);
    let mut at = target_insert;
    if at > from {
        at -= 1;
    }
    at = at.min(st.pages.len());
    if at != from {
        st.order_changed = true;
    }
    st.pages.insert(at, page);
    st.selected_page = at;
}

/// A page's identity for view-projection anchoring (user
/// ruling 2026-12-04: views are a presentation switch over
/// the host's one payload, never an open-time snapshot):
/// (version id, slot) — the same pair every fold in this
/// file already keys on.
pub(super) fn page_identity(page: &ShowroomPage) -> (String, usize) {
    (page.version_id.clone(), page.slot)
}

/// Whether two page sequences are the same pages in the
/// same order, by identity (notes ride along unchecked —
/// a note-only change is not a sequence change).
pub(super) fn same_page_identities(a: &[ShowroomPage], b: &[ShowroomPage]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.version_id == y.version_id && x.slot == y.slot)
}

/// Apply a view-local working order (a sequence of page
/// identities collected by an in-view reorder) over a
/// freshly derived host sequence: pages the order names
/// come first in its sequence; pages it does not name
/// (new since the order was collected) follow in host
/// order; identities the host no longer has drop out.
pub(super) fn permute_pages_by_order(
    pages: Vec<ShowroomPage>,
    order: &[(String, usize)],
) -> Vec<ShowroomPage> {
    let mut rest = pages;
    let mut out: Vec<ShowroomPage> = Vec::with_capacity(rest.len());
    for id in order {
        if let Some(pos) = rest
            .iter()
            .position(|p| p.version_id == id.0 && p.slot == id.1)
        {
            out.push(rest.remove(pos));
        }
    }
    out.extend(rest);
    out
}

/// Write one page's saved note into a detail-shaped
/// payload's resolved entries (the note write-through the
/// projection needs: a note saved inside a view must land
/// in the host document the view re-reads every frame, or
/// the next frame's derivation would revert the display).
/// Returns whether a matching entry was found.
pub(super) fn set_note_in_rows(rows: &mut [Value], vid: &str, slot: usize, text: &str) -> bool {
    let mut hit = false;
    for entry in rows.iter_mut() {
        let version = &mut entry["resolved"];
        if s(version, "id") != vid {
            continue;
        }
        if let Some(arr) = version.get_mut("scripts").and_then(Value::as_array_mut) {
            if let Some(cell) = arr.get_mut(slot) {
                *cell = json!(text);
                hit = true;
            }
        }
    }
    hit
}

/// Page titles in the same flattened order showroom_pages
/// produces (the 讲稿视图's per-row captions): each resolved
/// version's own page titles at the excerpted slots.
pub(super) fn showroom_page_titles(deck: &Value) -> Vec<String> {
    showroom_page_titles_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// showroom_page_titles over a resolved-entries row slice
/// directly (the projection refresh's switched-rows path —
/// see showroom_pages_of_rows).
pub(super) fn showroom_page_titles_of_rows(entries: &[Value]) -> Vec<String> {
    let mut titles = Vec::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let slots = match entry["entry"]["excerpt_slots"].as_array() {
            Some(slots) => excerpt_positions_json(version, slots),
            None => (0..total).collect(),
        };
        titles.extend(slots.into_iter().map(|slot| {
            version["pages"]
                .get(slot)
                .map(|p| s(p, "title"))
                .unwrap_or_default()
        }));
    }
    titles
}

/// Full scripts arrays per resolved version id, padded to the
/// version's page count — the base a 讲稿视图 save writes back
/// (see SrPresentState.scripts).
pub(super) fn version_scripts_map(deck: &Value) -> std::collections::HashMap<String, Vec<String>> {
    version_scripts_map_of_rows(
        deck["resolved_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    )
}

/// version_scripts_map over a resolved-entries row slice
/// directly (the projection refresh's switched-rows path —
/// see showroom_pages_of_rows).
pub(super) fn version_scripts_map_of_rows(
    entries: &[Value],
) -> std::collections::HashMap<String, Vec<String>> {
    let mut map = std::collections::HashMap::new();
    for entry in entries {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() || map.contains_key(&version_id) {
            continue;
        }
        let total = i(version, "page_count").max(0) as usize;
        let mut scripts: Vec<String> = version["scripts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        scripts.resize(total, String::new());
        map.insert(version_id, scripts);
    }
    map
}

/// Full version payloads per resolved version id — the
/// scripts map's sibling: the #406 convergence's deck light
/// needs the whole version (page_count, pages, scripts),
/// not just its scripts.
pub(super) fn version_value_map(detail: &Value) -> std::collections::HashMap<String, Value> {
    let mut map = std::collections::HashMap::new();
    for entry in detail["resolved_entries"].as_array().into_iter().flatten() {
        let version = &entry["resolved"];
        let version_id = s(version, "id");
        if version_id.is_empty() || map.contains_key(&version_id) {
            continue;
        }
        map.insert(version_id, version.clone());
    }
    map
}
impl App {

    /// Can this share / library reference be opened from a wall
    /// right now (share extension, user ruling 2026-11-30):
    /// showroom decks open online or from a complete local
    /// bundle; unit / index references resolve through the
    /// server, so they need the org connection. A canonical
    /// index reference (line SR3-d) lands on the canonical
    /// face, whose reads run over the same connection.
    pub(super) fn share_ref_openable(&self, item: &Value, item_id: &str) -> bool {
        match item["item_kind"].as_str() {
            Some("showroom") => self.org_online() || self.sr_bundle_cached(item_id),
            Some("unit") | Some("index") | Some("module_index") => self.org_online(),
            _ => false,
        }
    }

    /// Open a library / inbox / group reference of any shareable
    /// kind: a unit reference lands on its #101 detail and an
    /// index reference on its #7c detail — through the same
    /// loaders the walls themselves use — while a canonical
    /// index reference lands on the canonical index face and
    /// a showroom reference keeps the deck path below.
    pub(super) fn open_shared_ref(&mut self, item_kind: &str, item_id: &str, title: &str) {
        match item_kind {
            "unit" => {
                self.page = Page::Content;
                self.open_unit_detail(item_id);
            }
            "index" => {
                self.page = Page::Index;
                self.open_index_detail_as(item_id, "main".to_string());
            }
            "module_index" => {
                self.pd_open_canonical_index(item_id);
            }
            _ => self.open_deck_for_ref(item_kind, item_id, title),
        }
    }

    /// Open the deck view for a library/inbox/group reference to a
    /// showroom entry: resolve the live entry when this account can see
    /// it, otherwise open with the reference's own fields (the deck view
    /// then states honestly that pages can't be loaded).
    pub(super) fn open_deck_for_ref(&mut self, item_kind: &str, item_id: &str, title: &str) {
        if item_kind != "showroom" {
            self.msg = "该条目暂不支持逐页查看".into();
            return;
        }
        // A shadowed server item (org-copy line) is deleted
        // on this machine — a stale reference (a message, a
        // stale frame) must not resurrect it.
        if self.org_shadowed.contains(item_id) {
            self.msg = tr("该演示已在本机删除（原件在服务器上未动）").to_string();
            return;
        }
        if let Some(it) = self
            .showroom_live
            .iter()
            .find(|x| s(x, "id") == item_id)
            .cloned()
        {
            self.open_showroom_deck(&it);
        } else {
            self.showroom.stack.pop_to(0);
            // Not in the live list (e.g. offline after a restart):
            // the offline cache bundle still knows this deck's
            // source index and its pages (T1 cache payload).
            let entry = self
                .cache_entries
                .iter()
                .find(|e| s(e, "key") == format!("sr_{item_id}"));
            let src = entry.map(|e| s(e, "source_index_id")).unwrap_or_default();
            if entry
                .map(|e| e.get("stale").and_then(|v| v.as_bool()) == Some(true))
                .unwrap_or(false)
            {
                // A stale bundle still opens — offline access is
                // the cache's point — but it must not present
                // itself as the item's current formal version.
                self.msg =
                    "本地缓存已过期（正式版已更新或条目已下架），打开的是旧版缓存"
                        .into();
            }
            let pages = self
                .cached_index_detail(item_id)
                .map(|v| showroom_pages(&v))
                .unwrap_or_default();
            self.showroom.stack.push(SrFrame::Deck(DeckState {
                item: json!({
                    "id": item_id, "title": title,
                    "source_index_id": src, "submitted_by": "",
                }),
                pages,
                selected_page: None,
                page_request: None,
                normal_rail_w: 150.0,
                normal_notes_h: 132.0,
                preview_request: None,
                closed: false,
                reorder: None,
                saved_copy: None,
                page_press: None,
                page_drag: None,
                jump_to: None,
                view_lang: None,
                pages_orig: None,
                lang_src: None,
                lang_spans: Vec::new(),
                lang_avail: None,
                lang_canon: false,
                lang_own: None,
                canon_entries_orig: None,
                lang_auto_pref: false,
                pages_pending: false,
                lang_probe_stash: None,
                lang_apply_flight: None,
                lang_apply_seq: 0,
                lang_kept: Vec::new(),
                lang_scattered: Vec::new(),
                lang_unavail: Vec::new(),
                lang_scripts: std::collections::HashMap::new(),
                lang_titles: Vec::new(),
            }));
            // The cache bundle's pages are not this synthetic
            // item's resolved entries, so the probe's own
            // validation leaves the deck unswitchable — it
            // runs anyway so every deck frame's lang state is
            // built by the one path.
            self.probe_deck_lang();
        }
    }

    /// Open a showroom entry's whole-deck view (H): page through
    /// the item's resolved entries. The item's own payload is the
    /// primary source — the showroom list resolves it with the
    /// item's publish pins, so the deck view shows the formal
    /// version the push confirmed; the source index detail (the
    /// index layer's own face, following latest) is only a
    /// fallback for item payloads that carry no resolved rows.
    pub(super) fn open_showroom_deck(&mut self, item: &Value) {
        // A shadowed server item (org-copy line) is deleted
        // on this machine — its local copy lives in the
        // trash; the wall never hands this item out, and a
        // stale caller gets the honest word instead.
        if self.org_shadowed.contains(&s(item, "id")) {
            self.msg = tr("该演示已在本机删除（原件在服务器上未动）").to_string();
            return;
        }
        self.showroom.stack.pop_to(0);
        self.push_showroom_deck(item);
    }

    /// Push a showroom entry's deck frame over the current
    /// stack WITHOUT resetting it, then resolve its pages
    /// exactly as `open_showroom_deck` does (the item payload's
    /// pinned rows first, the source index as fallback, the
    /// offline cache last — one construction, one page-order
    /// semantics). `open_showroom_deck` is this after a reset
    /// to the wall; the 「查看我的副本」 jump (S7) is this on
    /// its own, so the source deck stays underneath and back
    /// returns to it in one step.
    pub(super) fn push_showroom_deck(&mut self, item: &Value) {
        self.note_recent("showroom", &s(item, "id"), &s(item, "title"), "");
        self.showroom.stack.push(SrFrame::Deck(DeckState {
            item: item.clone(),
            pages: Vec::new(),
            selected_page: None,
            page_request: None,
            normal_rail_w: 150.0,
            normal_notes_h: 132.0,
            preview_request: None,
            closed: false,
            reorder: None,
            saved_copy: None,
            page_press: None,
            page_drag: None,
            jump_to: None,
            view_lang: None,
            pages_orig: None,
            lang_src: None,
            lang_spans: Vec::new(),
            lang_avail: None,
            lang_canon: false,
            lang_own: None,
            canon_entries_orig: None,
            lang_auto_pref: false,
            pages_pending: false,
            lang_probe_stash: None,
            lang_apply_flight: None,
            lang_apply_seq: 0,
            lang_kept: Vec::new(),
            lang_scattered: Vec::new(),
            lang_unavail: Vec::new(),
            lang_scripts: std::collections::HashMap::new(),
            lang_titles: Vec::new(),
        }));
        let item_pages = showroom_pages(item);
        if !item_pages.is_empty() {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.pages = item_pages;
            }
            self.settle_deck_pages();
            return;
        }
        let src = s(item, "source_index_id");
        if src.is_empty() {
            self.settle_deck_pages();
            return;
        }
        // Async P1-B (DESIGN §1.4 A class): the source index
        // read rides the TaskManager; the deck stands open
        // with its page wall empty (its own loading face)
        // until `on_deck_read_landed` settles the pages and
        // runs the tail below. A submission-point refusal is
        // the read's failure verdict and lands at once.
        //
        // V2 (server-dependence audit 2026-12-04): the read
        // rides the WORK channel, not the pure-REST seat it
        // used before — the local dispatcher answers first,
        // so a local deck's source index is read out of the
        // local library and never touches the server (the
        // indexes-never-touch-the-server red line), and a
        // cold local deck no longer opens onto an empty page
        // wall just because the server is down. An org deck
        // whose source index this library does not hold
        // falls through to REST — the org face's lawful
        // dependence. This is the same seat the index open
        // itself rides; holding is decided by the local
        // dispatcher, so no second origin bookkeeping is
        // needed here.
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            d.pages_pending = true;
        }
        match self.remote_submit_work_get(
            RemoteKind::DeckPages,
            &s(item, "id"),
            format!("/v1/indexes/{src}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_deck_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::DeckPages,
                    res_key: s(item, "id"),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// The deck open's tail (async P1-B): the offline cache
    /// fallback for pages still unsettled, then the language
    /// probe. Runs synchronously when the item payload
    /// settled the pages itself, and from the DeckPages
    /// fill-in otherwise — the synchronous open's order
    /// (server payload, cache last, probe after the pages
    /// settle) is preserved either way.
    fn settle_deck_pages(&mut self) {
        // Offline: the deck's cache bundle carries the index, so
        // its pages (and their speaker scripts) still resolve.
        // The cache lookup borrows `self`, so it runs before the
        // mutable borrow of the deck frame; it stays gated on the
        // same condition, read through the immutable `top()`: the
        // top frame is a deck whose pages are still empty.
        let item = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.item.clone(),
            _ => return,
        };
        let pages_empty = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.pages.is_empty(),
            _ => false,
        };
        let cached_pages = if pages_empty {
            self.cached_index_detail(&s(&item, "id"))
                .map(|v| showroom_pages(&v))
        } else {
            None
        };
        if let Some(pages) = cached_pages {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.pages = pages;
            }
        }
        // 整份语言切换 (line C): with the pages settled, probe
        // the deck's switchable languages once, here at open —
        // the toolbar's Swap slot reads the stored outcome
        // and never calls from a render.
        self.probe_deck_lang();
    }

    /// The showroom read fill-ins (async P1-B): the deck
    /// pages leg settles the open deck and runs its tail;
    /// the language probe leg completes the frame's probe
    /// trio from its stash. Both re-check the standing deck
    /// is the one the read was submitted for.
    pub(super) fn on_deck_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::DeckPages => {
                let item_id = ev.res_key.clone();
                let standing = matches!(self.showroom.stack.top(), SrFrame::Deck(d) if s(&d.item, "id") == item_id && d.pages_pending);
                if !standing {
                    return;
                }
                if let Ok(v) = ev.outcome {
                    if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                        d.pages = showroom_pages(&v);
                    }
                }
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    d.pages_pending = false;
                }
                self.settle_deck_pages();
            }
            RemoteKind::DeckLangProbe => {
                let item_id = ev.res_key.clone();
                let stash = match self.showroom.stack.top_mut() {
                    SrFrame::Deck(d) if s(&d.item, "id") == item_id => {
                        d.lang_probe_stash.take()
                    }
                    _ => None,
                };
                let Some((items, spans)) = stash else {
                    return;
                };
                let avail = ev.outcome.ok().map(|out| {
                    let mut codes: Vec<String> = Vec::new();
                    for c in out["available_langs"].as_array().into_iter().flatten() {
                        let code = lang_code_of(c.as_str().unwrap_or_default());
                        if !code.is_empty() && !codes.contains(&code) {
                            codes.push(code);
                        }
                    }
                    codes
                });
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if s(&d.item, "id") == item_id {
                        d.lang_src = Some(items);
                        d.lang_spans = spans;
                        d.lang_avail = avail;
                    }
                }
                // Preference-driven first presentation
                // (user ruling 2026-12-04): a freshly
                // opened deck whose own language is not the
                // global preference opens IN the preference
                // language when the probe found it among
                // the deck's available languages — the same
                // application a manual Swap pick submits,
                // fired once per open (the flag rides the
                // frame; the probe lands once per open).
                let pref = self.lang_priority_codes().into_iter().next();
                let own = match self.showroom.stack.top() {
                    SrFrame::Deck(d) => deck_own_lang(&d.item),
                    _ => String::new(),
                };
                let mut pref_pick: Option<String> = None;
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if s(&d.item, "id") == item_id && !d.lang_auto_pref {
                        d.lang_auto_pref = true;
                        if let (Some(p), Some(avail)) = (&pref, &d.lang_avail) {
                            if *p != own && avail.iter().any(|c| c == p) {
                                pref_pick = Some(p.clone());
                            }
                        }
                    }
                }
                if let Some(p) = pref_pick {
                    self.deck_lang_switch(Some(p));
                }
            }
            _ => {}
        }
    }

    /// Probe the top deck frame's switchable languages
    /// (lang-switch line C): build the resolve inputs from
    /// the item payload, then one lang-resolve call with no
    /// target language — the contract's harvest call. The
    /// outcome rides the frame (lang_src / lang_spans /
    /// lang_avail); a deck whose pages did not come from its
    /// item payload keeps lang_src None, and a probe the
    /// local route does not answer (the deck's pages are not
    /// in this library — an organization deck) keeps
    /// lang_avail None. The toolbar renders the two states
    /// as their own disabled wordings.
    pub(super) fn probe_deck_lang(&mut self) {
        let (item, pages) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (d.item.clone(), d.pages.clone()),
            _ => return,
        };
        // Canonical decks (line SR1-e): the probe runs the
        // canonical channel, never the lang-resolve
        // harvest below — a canon item has no legacy
        // resolved rows to build resolve items from, and
        // the language spec retires that chain as a
        // resolution basis.
        if showroom_is_canon(&item) {
            self.probe_deck_lang_canon(&item);
            return;
        }
        let Some((items, spans)) = deck_lang_src(&item, &pages) else {
            return;
        };
        if items.is_empty() {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.lang_src = Some(items);
                d.lang_spans = spans;
                d.lang_avail = Some(Vec::new());
            }
            return;
        }
        // Async P1-B: the harvest rides the TM as a read-only
        // work query; the inputs ride the frame's stash and
        // the fill-in (`on_deck_read_landed`) sets the trio
        // together when the answer lands — an unanswered
        // probe still ends with lang_avail None, exactly the
        // synchronous outcome.
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            d.lang_probe_stash = Some((items.clone(), spans));
        }
        let item_id = s(&item, "id");
        match self.remote_submit_work_query(
            RemoteKind::DeckLangProbe,
            &item_id,
            "/v1/lang-resolve".to_string(),
            json!({ "items": items }),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_deck_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::DeckLangProbe,
                    res_key: item_id,
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// The canonical deck's language probe (line SR1-e):
    /// the frame is marked as a canonical-channel deck and
    /// its own language is captured from the presentation
    /// it opened with; the available languages come from
    /// the local library's canonical read of the anchored
    /// index (`LocalStore::showroom_canon_languages`) — no
    /// lang-resolve harvest is submitted, in either
    /// direction. A deck whose index this library does not
    /// hold (an organization deck) keeps `lang_avail`
    /// None: the Swap seat renders its standing
    /// not-in-this-library wording, exactly the gate the
    /// legacy probe applied to organization decks. The
    /// read is local and synchronous, so the probe settles
    /// here at open; the preference auto-presentation then
    /// fires under the same once-per-open discipline as
    /// the legacy probe's landing.
    fn probe_deck_lang_canon(&mut self, item: &Value) {
        let index_id = s(item, "canon_index_id");
        let commit_id = s(item, "canon_commit_id");
        let avail = self.local.as_ref().and_then(|local| {
            local.showroom_canon_languages(
                &index_id,
                (!commit_id.is_empty()).then_some(commit_id.as_str()),
            )
        });
        let own = deck_own_lang(item);
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == s(item, "id") {
                d.lang_canon = true;
                d.lang_own = Some(own.clone());
                d.lang_avail = avail.clone();
            }
        }
        // Preference auto-presentation (user ruling
        // 2026-12-04), the legacy probe landing's rule
        // verbatim: a freshly opened deck whose own
        // language is not the priority head opens IN that
        // language when the probe found it among the
        // available languages — at most once per open (the
        // flag rides the frame; this probe settles once).
        let pref = self.lang_priority_codes().into_iter().next();
        let mut pref_pick: Option<String> = None;
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == s(item, "id") && !d.lang_auto_pref {
                d.lang_auto_pref = true;
                if let (Some(p), Some(avail)) = (&pref, &avail) {
                    if *p != own && avail.iter().any(|c| c == p) {
                        pref_pick = Some(p.clone());
                    }
                }
            }
        }
        if let Some(p) = pref_pick {
            self.deck_lang_switch(Some(p));
        }
    }

    /// Apply (or, with None, clear) the top deck's whole-deck
    /// language switch (lang-switch line C): the pages are
    /// rebuilt per the lang-resolve outcome — a bound entry
    /// lands on its counterpart's home version, a kept entry
    /// stays verbatim — always over the ORIGINAL sequence
    /// (lang_src / lang_spans address the pre-switch pages,
    /// so switching between two foreign languages resolves
    /// from the same source). Nothing is written: the item,
    /// its pins and the store are untouched, and clearing
    /// restores pages_orig exactly.
    pub(super) fn deck_lang_switch(&mut self, target: Option<String>) {
        let deck_id = match self.showroom.stack.top() {
            SrFrame::Deck(d) => s(&d.item, "id"),
            _ => return,
        };
        // Canonical decks (line SR1-e): the switch re-reads
        // the anchored index's presentation at the target
        // language through the canonical channel; the
        // legacy application below (lang-resolve
        // counterparts over the deck's pages) never runs
        // for them.
        let is_canon = match self.showroom.stack.top() {
            SrFrame::Deck(d) => showroom_is_canon(&d.item),
            _ => false,
        };
        if is_canon {
            self.deck_lang_switch_canon(target);
            return;
        }
        // Published-face mode (user model 2026-12-04
        // 01:01/01:04): a LIVE showroom item is a
        // publication — its switch re-presents the publish
        // set through the target language's own line
        // (anchor number, else closest, else the
        // priority-first language as a marked substitute).
        // A local row that is not live (a submission still
        // in review, a rejected one) is a working object
        // and keeps the standing working resolution with
        // its binding-driven counterparts, untouched. The
        // priority language is the global list's first
        // code — the same list the toolbar's pick promotes
        // into — read fresh at every switch.
        let (published, priority_lang) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (
                s(&d.item, "state") == "live",
                self.lang_priority_codes()
                    .into_iter()
                    .next()
                    .unwrap_or_default(),
            ),
            _ => (false, String::new()),
        };
        // An open notes view over this deck is NOT retired
        // by the switch (view projection, user ruling
        // 2026-12-04: views follow their host — the designed
        // close-on-switch is abolished). The notes slot
        // re-derives its pages from this frame on its next
        // body frame; an in-flight note edit reconciles by
        // page identity there (commits first when its page
        // leaves the switched sequence, the refresh's
        // discipline), so nothing it wrote is lost.
        let Some(target) = target else {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                // Async P3: switching back voids any
                // application still in flight for this deck.
                d.lang_apply_seq += 1;
                d.lang_apply_flight = None;
                if let Some(orig) = d.pages_orig.take() {
                    d.pages = orig;
                }
                d.view_lang = None;
                d.lang_kept = Vec::new();
                d.lang_scattered = Vec::new();
                d.lang_unavail = Vec::new();
                d.lang_scripts = std::collections::HashMap::new();
                d.lang_titles = Vec::new();
                d.reorder = None;
                d.page_press = None;
                d.page_drag = None;
                if let Some(sel) = d.selected_page {
                    d.selected_page = Some(sel.min(d.pages.len().saturating_sub(1)));
                }
            }
            self.say("已切回原文");
            return;
        };
        let items = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.lang_src.clone(),
            _ => return,
        };
        let Some(items) = items else { return };
        // Async P3: the resolve + the bound segments' home
        // unit GETs run as ONE TM pipeline; the pages rebuild
        // atomically when it lands, in
        // `on_lang_apply_deck_landed`. The submission bumps
        // the deck's apply sequence and parks the flight
        // token on the deck state; a superseded landing
        // (another switch, a switch back) recognizes itself
        // by the token and never lands (DESIGN §5.2).
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            d.lang_apply_seq += 1;
        }
        match self.remote_submit_chain(
            RemoteKind::LangApplyDeck,
            &deck_id,
            CallReq::LangApply {
                target: target.clone(),
                items: Value::Array(items),
                published,
                priority_lang,
            },
        ) {
            SubmitResult::Flight(token) => {
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if s(&d.item, "id") == deck_id {
                        d.lang_apply_flight = Some((token, target));
                    }
                }
            }
            SubmitResult::Refused(e) | SubmitResult::Gated(e) => {
                self.msg = format!("语言切换失败：{}", e.into_string());
            }
        }
    }

    /// Apply (or, with None, clear) a canonical deck's
    /// language switch (line SR1-e): the frame's
    /// `canon_entries` are replaced by the anchored
    /// index's presentation re-read at the target language
    /// through the unified resolution chain
    /// (`LocalStore::showroom_canon_entries_at` — core's
    /// `read_showroom_canon_entries`, the #20.1.3
    /// published face's own read, so the switched deck
    /// presents exactly what the published face presents
    /// in that language). There is no published/working
    /// split to reproduce: the canonical chain is the one
    /// chain both faces share (ruling 2026-12-06 00:16).
    /// A VIEW state only, like the legacy switch: nothing
    /// is written, and clearing restores the pre-switch
    /// entries verbatim from `canon_entries_orig`. A deck
    /// whose index this library does not hold cannot
    /// switch — its probe never answered, so the seat
    /// never offers a pick; a stale call lands here and
    /// gets the honest failure instead.
    fn deck_lang_switch_canon(&mut self, target: Option<String>) {
        let Some(target) = target else {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                if let Some(orig) = d.canon_entries_orig.take() {
                    d.item["canon_entries"] = json!(orig);
                }
                d.view_lang = None;
            }
            self.say("已切回原文");
            return;
        };
        let (index_id, commit_id) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (
                s(&d.item, "canon_index_id"),
                s(&d.item, "canon_commit_id"),
            ),
            _ => return,
        };
        let Some(local) = self.local.clone() else {
            self.msg = "语言切换失败：本地库不可用".into();
            return;
        };
        match local.showroom_canon_entries_at(
            &index_id,
            (!commit_id.is_empty()).then_some(commit_id.as_str()),
            &target,
        ) {
            Some(entries) => {
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if d.canon_entries_orig.is_none() {
                        d.canon_entries_orig = Some(showroom_canon_entries(&d.item));
                    }
                    d.item["canon_entries"] = json!(entries);
                    d.view_lang = Some(target.clone());
                }
                self.say(format!(
                    "已切换为{}视图（只读）",
                    self.lang_list_name(&target)
                ));
            }
            None => {
                self.msg = "语言切换失败：该演示的索引不在本地库".into();
            }
        }
    }

    /// The deck language-switch application's landing
    /// (async P3): the synchronous seat's post-resolve
    /// rebuild, verbatim — the pages, titles and marks are
    /// rebuilt over the deck's standing spans and applied in
    /// one write, exactly as the blocking chain applied them
    /// after its last GET.
    pub(super) fn on_lang_apply_deck_landed(&mut self, ev: RemoteEvent) {
        let target = match self.showroom.stack.top() {
            SrFrame::Deck(d) => match &d.lang_apply_flight {
                Some((token, target)) if *token == ev.token => target.clone(),
                _ => return,
            },
            _ => return,
        };
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") != ev.res_key {
                return;
            }
            d.lang_apply_flight = None;
        }
        let (out, units) = match ev.outcome {
            Ok(report) => (
                report.get("resolve").cloned().unwrap_or(Value::Null),
                report.get("units").cloned().unwrap_or(Value::Null),
            ),
            Err(e) => {
                self.msg = format!("语言切换失败：{}", e.into_string());
                return;
            }
        };
        let (item, items, spans, base) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (
                d.item.clone(),
                d.lang_src.clone(),
                d.lang_spans.clone(),
                d.pages_orig.clone().unwrap_or_else(|| d.pages.clone()),
            ),
            _ => return,
        };
        let Some(items) = items else { return };
        let results = out["entries"].as_array().cloned().unwrap_or_default();
        if results.len() != spans.len() {
            self.msg = "语言切换失败：解析结果不完整".into();
            return;
        }
        // The counterpart versions' scripts and page titles —
        // the note base and the captions the deck's views
        // read — fetched per home unit through the unit
        // detail the rest of the client reads. A home that
        // cannot be fetched leaves its pages' notes empty
        // rather than blocking the switch.
        let mut wanted: Vec<String> = Vec::new();
        let mut home_units: Vec<String> = Vec::new();
        for res in &results {
            if res["state"].as_str() == Some("bound") {
                let hv = s(&res["home"], "version_id");
                if !hv.is_empty() && !wanted.contains(&hv) {
                    wanted.push(hv);
                }
                let hu = s(&res["home"], "unit_id");
                if !hu.is_empty() && !home_units.contains(&hu) {
                    home_units.push(hu);
                }
            }
        }
        let mut scripts: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut home_titles: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for uid in &home_units {
            // The pipeline fetched each distinct bound home
            // unit once; an absent entry is a failed GET,
            // which the synchronous seat skipped the same way.
            let Some(detail) = units.get(uid.as_str()) else {
                continue;
            };
            for row in rendition_rows(detail) {
                let versions = row
                    .working
                    .iter()
                    .chain(row.latest.iter())
                    .chain(row.versions.iter());
                for v in versions {
                    let vid = s(v, "id");
                    if !wanted.contains(&vid) || scripts.contains_key(&vid) {
                        continue;
                    }
                    let total = i(v, "page_count").max(0) as usize;
                    let mut arr: Vec<String> = v["scripts"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|x| x.as_str().unwrap_or_default().to_owned())
                                .collect()
                        })
                        .unwrap_or_default();
                    arr.resize(total, String::new());
                    scripts.insert(vid.clone(), arr);
                    let mut titles: Vec<String> = (0..total)
                        .map(|slot| {
                            v["pages"]
                                .get(slot)
                                .map(|p| s(p, "title"))
                                .unwrap_or_default()
                        })
                        .collect();
                    titles.resize(total, String::new());
                    home_titles.insert(vid, titles);
                }
            }
        }
        let orig_titles = showroom_page_titles(&item);
        let mut new_pages: Vec<ShowroomPage> = Vec::with_capacity(base.len());
        let mut new_titles: Vec<String> = Vec::with_capacity(base.len());
        let mut kept: Vec<bool> = Vec::new();
        let mut scattered: Vec<bool> = Vec::new();
        let mut unavail: Vec<bool> = Vec::new();
        for (idx, (start, len)) in spans.iter().enumerate() {
            let seg = &base[*start..start + len];
            let res = &results[idx];
            let state = res["state"].as_str().unwrap_or_default();
            if state == "bound" {
                let hv = s(&res["home"], "version_id");
                let hscripts = scripts.get(&hv);
                let htitles = home_titles.get(&hv);
                for (j, page) in seg.iter().enumerate() {
                    let src_id = items[idx]["pages"][j].as_str().unwrap_or_default();
                    let pair = res["pairs"]
                        .as_array()
                        .and_then(|ps| ps.iter().find(|p| s(p, "from_page_id") == src_id));
                    let to_slot = pair.map(|p| i(p, "to_slot")).unwrap_or(-1);
                    if hv.is_empty() || to_slot < 0 {
                        // The contract gives a bound entry a
                        // pair per page; a gap keeps the
                        // original page rather than inventing
                        // a landing.
                        new_pages.push(page.clone());
                        new_titles
                            .push(orig_titles.get(start + j).cloned().unwrap_or_default());
                    } else {
                        let to_slot = to_slot as usize;
                        new_pages.push(ShowroomPage {
                            version_id: hv.clone(),
                            slot: to_slot,
                            note: hscripts
                                .and_then(|a| a.get(to_slot))
                                .cloned()
                                .unwrap_or_default(),
                        });
                        new_titles.push(
                            htitles
                                .and_then(|a| a.get(to_slot))
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                }
                // A bound entry whose landed version wears
                // a language OTHER than the target is the
                // published face's substitute presentation
                // (user ruling 2026-12-04 01:09): the
                // published resolution fell back to the
                // priority-first language because the block
                // holds no published version in the target
                // language, and the substitute is marked
                // 缺译 exactly like a kept entry — the pages
                // still rebuild onto the landed version
                // above, only the mark differs. Working-face
                // bound results always wear the target
                // language itself, so nothing changes there.
                let landed_lang = s(&res["entry"], "lang");
                kept.push(!landed_lang.is_empty() && landed_lang != target);
                scattered.push(false);
                unavail.push(false);
            } else {
                new_pages.extend(seg.iter().cloned());
                for j in 0..*len {
                    new_titles.push(orig_titles.get(start + j).cloned().unwrap_or_default());
                }
                // kept = the entry already wears the target
                // language (no chip); missing stays in a
                // foreign-to-target language and takes the
                // 缺译 mark. unavailable never got as far as
                // looking for a counterpart — its own version
                // is not in this library — and splits out to
                // the grey 不在本地库 mark instead (unified
                // with the index side 2026-12-03).
                kept.push(state != "kept" && state != "unavailable");
                scattered.push(res["scattered"].as_bool().unwrap_or(false));
                unavail.push(state == "unavailable");
            }
        }
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if d.pages_orig.is_none() {
                d.pages_orig = Some(base);
            }
            d.pages = new_pages;
            d.view_lang = Some(target.clone());
            d.lang_kept = kept;
            d.lang_scattered = scattered;
            d.lang_unavail = unavail;
            d.lang_scripts = scripts;
            d.lang_titles = new_titles;
            d.reorder = None;
            d.page_press = None;
            d.page_drag = None;
            if let Some(sel) = d.selected_page {
                d.selected_page = Some(sel.min(d.pages.len().saturating_sub(1)));
            }
        }
        self.say(format!("已切换为{}视图（只读）", self.lang_list_name(&target)));
    }

    /// The switched view's display pages as an explicit
    /// entry set (langswitch follow-up, user ruling
    /// 2026-12-03): what an export of the open deck must
    /// assemble while a switched view stands — the frame's
    /// `pages` IS the switched sequence (bound segments
    /// rebuilt onto the counterparts' home versions, kept
    /// / missing segments in place), so the set is the
    /// pages themselves, in wall order, duplicates and
    /// all. None when the top frame is not a switched
    /// deck. The unit id rides each segment's SOURCE entry
    /// (lang_spans' alignment over the item's resolved
    /// entries, deck_lang_src's skip of version-less rows
    /// mirrored) as the client's best knowledge — the
    /// export channel derives the owning unit from each
    /// version record, so a bound segment's home unit is
    /// authoritative where it is assembled, not here.
    pub(super) fn deck_switched_export_pages(
        &self,
    ) -> Option<Vec<crate::local_dispatch::EntrySetPage>> {
        let st = match self.showroom.stack.top() {
            SrFrame::Deck(d) if d.view_lang.is_some() => d,
            _ => return None,
        };
        // Canonical decks (line SR1-e): there is no
        // switched page sequence to name — a canon deck's
        // pages never stood in this frame (its presentation
        // is the anchored index's resolved entries), and
        // its export assembles through the canonical
        // channel (line SR1-c) at the publish freeze's own
        // landing, switched view or not. Returning the
        // frame's (empty) page list here would export an
        // empty deck under the switched seat, so the
        // switched set declines and the caller takes the
        // standing assembly.
        if showroom_is_canon(&st.item) {
            return None;
        }
        let mut seg_units: Vec<String> = Vec::new();
        if let Some(entries) = st.item.get("resolved_entries").and_then(|r| r.as_array()) {
            for row in entries {
                let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
                if s(&ver, "id").is_empty() {
                    continue;
                }
                seg_units.push(
                    row.get("entry")
                        .map(|e| s(e, "unit_id"))
                        .unwrap_or_default(),
                );
            }
        }
        let pages = st
            .pages
            .iter()
            .enumerate()
            .map(|(at, page)| {
                let seg = st
                    .lang_spans
                    .iter()
                    .position(|(start, len)| at >= *start && at < start + len);
                crate::local_dispatch::EntrySetPage {
                    unit_id: seg
                        .and_then(|k| seg_units.get(k))
                        .cloned()
                        .unwrap_or_default(),
                    version_id: page.version_id.clone(),
                    page_idx: page.slot,
                }
            })
            .collect();
        Some(pages)
    }

    /// Open the 普通视图 page (#216) for the deck frame on
    /// top of the showroom stack: the prototype's normal
    /// view (left thumbnail rail + one large page + its
    /// script). Since view-slots phase 4 the view lives in
    /// the normal slot, not in a frame over the deck — the
    /// deck frame stays beneath untouched, and closing the
    /// slot restores it exactly, with the reading position
    /// folded back (sync_normal_back). The pages are the
    /// deck's display pages, the same snapshot the single-
    /// page preview opens from, so the page the user was
    /// looking at on the wall is the page this opens on.
    /// Chain-internal callers (the deck page's own switch,
    /// the parked pending switch) land here; the bar's
    /// entry is open_view (view_slots.rs).
    pub(super) fn open_showroom_normal(&mut self) {
        if let Some(st) = self.build_deck_normal() {
            self.install_normal_slot(st);
        }
    }

    /// Build the #216 payload from the deck frame on top
    /// of the showroom stack, WITHOUT touching the normal
    /// slot (the slot discipline: prepare the new view
    /// fully before the old one closes — a failed build
    /// leaves the open view exactly as it was).
    pub(super) fn build_deck_normal(&mut self) -> Option<SrNormalState> {
        let (item, pages, selected, rail_w, notes_h, lang_scripts, order_locked) =
            match self.showroom.stack.top() {
                SrFrame::Deck(d) => (
                    d.item.clone(),
                    deck_display_pages(d),
                    d.selected_page.unwrap_or(0),
                    d.normal_rail_w,
                    d.normal_notes_h,
                    if d.view_lang.is_some() {
                        d.lang_scripts.clone()
                    } else {
                        std::collections::HashMap::new()
                    },
                    d.view_lang.is_some(),
                ),
                _ => return None,
            };
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".into();
            return None;
        }
        // The note save base, built with the 讲稿视图's own
        // fallback chain (build_deck_notes): the item
        // itself, the offline cache bundle, then the source
        // index detail — a version left uncovered stays
        // read-only in the notes box.
        let mut scripts = version_scripts_map(&item);
        let uncovered = |scripts: &std::collections::HashMap<String, Vec<String>>| {
            pages.iter().any(|p| !scripts.contains_key(&p.version_id))
        };
        if uncovered(&scripts) {
            if let Some(v) = self.cached_index_detail(&s(&item, "id")) {
                for (k, arr) in version_scripts_map(&v) {
                    scripts.entry(k).or_insert(arr);
                }
            }
        }
        if uncovered(&scripts) {
            let src = s(&item, "source_index_id");
            if !src.is_empty() {
                // P4 sync-registered: constructor supplementary
                // read — the cache is tried first, this GET only
                // fills uncovered scripts and its failure is
                // tolerated; the state is built inline below.
                if let Ok(v) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    for (k, arr) in version_scripts_map(&v) {
                        scripts.entry(k).or_insert(arr);
                    }
                }
            }
        }
        // 整份语言切换 (line C): a switched deck's pages
        // include counterpart versions the item payload's
        // map cannot cover — the scripts fetched at switch
        // time ride the frame for exactly this merge, so the
        // counterpart pages' notes box reads (and saves
        // against) their own versions' scripts.
        for (k, arr) in lang_scripts {
            scripts.entry(k).or_insert(arr);
        }
        let selected_page = selected.min(pages.len() - 1);
        Some(SrNormalState {
            item,
            src: NormalSrc::Deck,
            index_id: String::new(),
            branch: String::new(),
            view_order: None,
            home: Page::Showroom,
            pages,
            selected_page,
            rail_w,
            notes_h,
            scripts,
            note_edit: None,
            note_edit_page: 0,
            note_edit_focus: false,
            saved_once: false,
            page_press: None,
            page_drag: None,
            closed: false,
            switch_to: None,
            order_changed: false,
            order_locked,
        })
    }

    /// Build the #216 payload for an index target (view
    /// slots phase 4: the index chain's normal view is this
    /// same page, opened on the index's flattened page
    /// sequence — the hosted shell's refusal / external
    /// jump it used to land on is retired). The detail
    /// payload is the open detail frame's own when it
    /// already shows this index on this branch, else the
    /// detail's own GET (build_index_thumbs' resolution,
    /// verbatim). Builds WITHOUT touching the slot.
    pub(super) fn build_index_normal(
        &mut self,
        index_id: &str,
        branch: &str,
        name: &str,
        from: usize,
    ) -> Option<SrNormalState> {
        let branch = if branch.is_empty() {
            "main".to_string()
        } else {
            branch.to_string()
        };
        // A switched frame's views follow the switch
        // (langviews line): the open frame hands over its
        // view payload — its synthetic switched rows in
        // place of the original resolution — and the view
        // locks its page order with the switch.
        let (detail, view_switched) = match self.index.stack.top() {
            IndexFrame::Detail(d)
                if d.index_id == index_id
                    && (if d.branch.is_empty() {
                        "main".to_string()
                    } else {
                        d.branch.clone()
                    }) == branch =>
            {
                d.view_payload()
            }
            _ => {
                // Async P3: the supplementary detail read
                // rides a TM flight; the construction runs
                // in `on_ctor_read_landed` with the sync
                // seat's wording.
                match self.remote_submit_work_get(
                    RemoteKind::IndexNormalBuild,
                    &format!("idx-normal:{index_id}"),
                    format!(
                        "/v1/indexes/{index_id}?branch={}",
                        query_component(&branch)
                    ),
                ) {
                    SubmitResult::Flight(tok) => {
                        self.ctor_ctx.insert(
                            tok,
                            CtorCtx::IndexNormal {
                                index_id: index_id.to_string(),
                                branch: branch.clone(),
                                name: name.to_string(),
                                from,
                            },
                        );
                    }
                    SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                        self.msg =
                            format!("打开索引失败：{}", f.into_string());
                    }
                }
                return None;
            }
        };
        self.finish_index_normal(detail, view_switched, index_id, &branch, name, from)
    }

    /// build_index_normal's construction tail (the sync
    /// body after its detail read, verbatim).
    fn finish_index_normal(
        &mut self,
        detail: Value,
        view_switched: bool,
        index_id: &str,
        branch: &str,
        name: &str,
        from: usize,
    ) -> Option<SrNormalState> {
        let pages = showroom_pages(&detail);
        if pages.is_empty() {
            self.msg = "该索引暂无可查看的页面".into();
            return None;
        }
        let mut title = s(&detail["index"], "name");
        if title.is_empty() {
            title = name.to_string();
        }
        if title.is_empty() {
            title = "索引".to_string();
        }
        // The note save base: the detail payload's resolved
        // entries carry every pinned version's full scripts
        // array (version_scripts_map eats this shape — the
        // #212 constructor's base). A version left uncovered
        // stays read-only in the notes box, the state's own
        // discipline.
        let scripts = version_scripts_map(&detail);
        let selected_page = from.min(pages.len() - 1);
        Some(SrNormalState {
            item: json!({ "id": index_id, "title": title }),
            src: NormalSrc::Index,
            index_id: index_id.to_string(),
            branch: branch.to_string(),
            view_order: None,
            home: Page::Index,
            pages,
            selected_page,
            rail_w: 150.0,
            notes_h: 132.0,
            scripts,
            note_edit: None,
            note_edit_page: 0,
            note_edit_focus: false,
            saved_once: false,
            page_press: None,
            page_drag: None,
            closed: false,
            switch_to: None,
            order_changed: false,
            order_locked: view_switched,
        })
    }

    /// Build the #216 payload for a multi-select temporary
    /// sequence (a Pages target): the flattened pages ARE
    /// the selection, taken over as the target resolution
    /// built them. The note save base can only cover what
    /// an open index detail carries (the #7c multi-entry
    /// case); a wall sequence's pages stay read-only in
    /// the notes box — a temporary sequence has no single
    /// save base, and inventing one is not this phase's
    /// call. Builds WITHOUT touching the slot.
    pub(super) fn build_pages_normal(
        &mut self,
        title: &str,
        pages: &[ShowroomPage],
        from: usize,
    ) -> Option<SrNormalState> {
        if pages.is_empty() {
            self.msg = "所选内容暂无可查看的页面".into();
            return None;
        }
        let scripts = match self.index.stack.top() {
            // The save base follows the frame's view
            // payload (langviews wiring fix): in a switched
            // language view the sequence's pages are
            // counterpart pages, and their notes read and
            // save against the counterpart versions' own
            // scripts — the whole-object constructor's
            // base (finish_index_normal eats the payload
            // the same way) and the switched deck's
            // lang_scripts merge already work like this.
            // Unswitched, the payload is the detail itself.
            IndexFrame::Detail(d) => version_scripts_map(&d.view_payload().0),
            _ => std::collections::HashMap::new(),
        };
        let selected_page = from.min(pages.len() - 1);
        Some(SrNormalState {
            item: json!({ "id": "", "title": title }),
            src: NormalSrc::Pages,
            index_id: String::new(),
            branch: String::new(),
            view_order: None,
            home: self.page,
            pages: pages.to_vec(),
            selected_page,
            rail_w: 150.0,
            notes_h: 132.0,
            scripts,
            note_edit: None,
            note_edit_page: 0,
            note_edit_focus: false,
            saved_once: false,
            page_press: None,
            page_drag: None,
            closed: false,
            switch_to: None,
            order_changed: false,
            order_locked: false,
        })
    }

    /// Install a fully built normal payload into the slot:
    /// the old view, if any, closes first with its full
    /// close-out (install_normal_slot is the one replace
    /// point — open-new-closes-old, user ruling
    /// 2026-12-01). The replace path settles the old
    /// view's open note editor before the close-out: a
    /// save that does not file no longer loses the draft
    /// or blocks the new view — the draft is stashed into
    /// the view-recovery area and the new view opens
    /// (ruling 2026-12-01 13:17); only a stash that
    /// itself cannot be written keeps the old view. A
    /// stashed draft for the incoming object lands back
    /// on the fresh payload before it installs
    /// (restore_normal_recovery).
    pub(super) fn install_normal_slot(&mut self, st: SrNormalState) {
        if let Some(mut old) = self.view_slots.normal.take() {
            let mut stashed = false;
            if old.note_edit.is_some() {
                self.commit_normal_note(&mut old);
                if old.note_edit.is_some() {
                    if self.stash_normal_recovery(&old) {
                        stashed = true;
                        old.note_edit = None;
                    } else {
                        self.view_slots.normal = Some(old);
                        return;
                    }
                }
            }
            self.close_out_normal(old);
            if stashed {
                self.msg = "上一视图的草稿保存失败，已另存待恢复".into();
            }
        }
        // Group-A exclusivity (user ruling 2026-12-01
        // 14:12: 缩略 / 备注 / 普通 mutually switch): a
        // same-home sibling slot view would keep covering
        // this page after the install — the workspace
        // arbitration draws thumbnails, then notes, ahead
        // of the normal view — so the click would not
        // switch anything the user can see. Close the
        // covering siblings first, each by its standing
        // close discipline: the notes slot through its
        // settle-and-fold body (drop_notes_slot, the same
        // body the bar's other view switches use), the
        // thumbnails slot by plain drop (it is a read-only
        // projection with nothing to settle — the mirror
        // of install_notes_slot clearing a same-home
        // thumbnails slot). Slots homed on other pages are
        // not this page's to close and stay alive.
        if self
            .view_slots
            .notes
            .as_ref()
            .is_some_and(|n| n.home == st.home)
        {
            self.drop_notes_slot();
        }
        if self
            .view_slots
            .thumbnails
            .as_ref()
            .is_some_and(|t| t.home == st.home)
        {
            self.view_slots.thumbnails = None;
        }
        let mut st = st;
        self.restore_normal_recovery(&mut st);
        self.view_slots.normal = Some(st);
    }

    /// The normal opening's recovery identity (the
    /// view-recovery key, view_slots.rs): the deck id
    /// for a deck's view, the index id for an index's,
    /// the sequence title for a temporary sequence
    /// (whose item carries no id).
    fn normal_recovery_key(st: &SrNormalState) -> String {
        let id = s(&st.item, "id");
        if id.is_empty() {
            format!("pages:{}", s(&st.item, "title"))
        } else if st.home == Page::Index {
            format!("index:{id}")
        } else {
            format!("deck:{id}")
        }
    }

    /// Stash a normal opening's unfiled note draft into
    /// the view-recovery area: the buffer text plus the
    /// page it belongs to, keyed by page identity
    /// (version id + slot), so a restore lands it on the
    /// same page of a fresh payload, never by position.
    /// False when there is no unfiled draft or the file
    /// could not be written.
    fn stash_normal_recovery(&self, st: &SrNormalState) -> bool {
        let Some(text) = &st.note_edit else {
            return false;
        };
        let Some(page) = st.pages.get(st.note_edit_page) else {
            return false;
        };
        if *text == page.note {
            return false;
        }
        stash_view_recovery(
            "normal",
            &json!({
                "kind": "normal",
                "key": Self::normal_recovery_key(st),
                "title": s(&st.item, "title"),
                "saved_at": view_recovery_now(),
                "note": {
                    "version_id": page.version_id,
                    "slot": page.slot,
                    "text": text,
                },
            }),
        )
    }

    /// Land a stashed normal-view draft on a freshly
    /// built opening of the same object
    /// (install_normal_slot): the page finds itself by
    /// identity, becomes the reading page, and its note
    /// editor reopens with the recovered text — the next
    /// focus loss files it through the standing commit.
    /// A page gone from the new payload cannot land: the
    /// file then stays where it is, unrestored and
    /// undeleted.
    fn restore_normal_recovery(&mut self, st: &mut SrNormalState) {
        let key = Self::normal_recovery_key(st);
        let Some((path, body)) = find_view_recovery("normal", &key) else {
            return;
        };
        let Some(note) = body.get("note") else {
            return;
        };
        let vid = s(note, "version_id");
        let slot = note.get("slot").and_then(Value::as_u64).unwrap_or(0) as usize;
        let Some(idx) = st
            .pages
            .iter()
            .position(|p| p.version_id == vid && p.slot == slot)
        else {
            return;
        };
        st.selected_page = idx;
        st.note_edit_page = idx;
        st.note_edit = Some(s(note, "text"));
        st.note_edit_focus = true;
        let _ = std::fs::remove_file(&path);
        self.msg = "已恢复上次未保存的草稿".into();
    }

    /// Close out a normal view state (explicit close and
    /// open-new-closes-old share this one body): an open
    /// note editor commits first through the standing
    /// scripts path (a failed commit keeps its words in
    /// the message line, exactly as the frame close did);
    /// the reading position, the rail / notes geometry,
    /// the saved notes and a changed working order fold
    /// back into the host deck frame when that frame is
    /// still on the showroom stack under its own identity.
    /// When the host is gone, a changed working order has
    /// nowhere to fold — the close prompts instead of
    /// dropping it silently (user ruling 2026-12-01
    /// 00:31: prompt at close, no new save channel).
    pub(super) fn close_out_normal(&mut self, mut st: SrNormalState) {
        let note_failed = if st.note_edit.is_some() {
            self.commit_normal_note(&mut st);
            st.note_edit.is_some()
        } else {
            false
        };
        let host_here = st.home == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id"));
        if host_here {
            let (sel, rail_w, notes_h, pages) = (
                st.selected_page,
                st.rail_w,
                st.notes_h,
                std::mem::take(&mut st.pages),
            );
            self.sync_normal_back(sel, rail_w, notes_h, &pages);
        } else if st.order_changed && !note_failed {
            self.msg = format!(
                "「{}」在普通视图中调整过的页序未保存（宿主稿件已关闭）",
                s(&st.item, "title")
            );
        }
    }

    /// Explicitly close the normal slot (the bottom bar's
    /// back / Esc on its home page): the close-out above,
    /// nothing else.
    pub(super) fn close_normal_slot(&mut self) {
        if let Some(st) = self.view_slots.normal.take() {
            self.close_out_normal(st);
        }
    }

    /// Write one page's saved note into the deck frame it
    /// belongs to (the note write-through, view projection
    /// 2026-12-04): a note saved inside a view lands in the
    /// host frame's own pages by identity, so the frame —
    /// and every view projecting from it — reads the saved
    /// text without a reload. Identity-checked: a frame
    /// that is not this deck keeps nothing.
    pub(super) fn write_note_to_deck_frame(
        &mut self,
        item_id: &str,
        vid: &str,
        slot: usize,
        text: &str,
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if s(&d.item, "id") == item_id {
                for p in d.pages.iter_mut() {
                    if p.version_id == vid && p.slot == slot {
                        p.note = text.to_string();
                    }
                }
            }
        }
    }

    /// The index-frame sibling of write_note_to_deck_frame:
    /// the note lands in the detail payload's resolved
    /// entries AND in the switched rows when the frame
    /// stands switched (the projection reads whichever of
    /// the two is current).
    pub(super) fn write_note_to_index_frame(
        &mut self,
        index_id: &str,
        vid: &str,
        slot: usize,
        text: &str,
    ) {
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            if d.index_id == index_id {
                if let Some(rows) = d
                    .detail
                    .get_mut("resolved_entries")
                    .and_then(Value::as_array_mut)
                {
                    set_note_in_rows(rows, vid, slot, text);
                }
                if let Some(rows) = d.switched_rows.as_mut() {
                    set_note_in_rows(rows, vid, slot, text);
                }
            }
        }
    }

    /// Re-derive the open 普通视图's page sequence from its
    /// host's CURRENT payload (view projection, user ruling
    /// 2026-12-04: a view is a presentation switch over the
    /// host's one content, never an open-time snapshot).
    /// Runs at the top of every normal_slot_body frame —
    /// the same per-frame read the view's title already
    /// does for the host's name. A language switch landing,
    /// a rename-driven reload, a reorder or a page change
    /// on the host is visible in the view on the very next
    /// frame, with no hook in any landing path. The
    /// derivation is a pure flatten of payloads the host
    /// already holds (deck_display_pages / the detail
    /// frame's view rows) — no re-parse, no store read.
    ///
    /// Anchoring: the reading position and an open note
    /// editor follow their page by identity; a page that
    /// left the host falls back to the nearest valid
    /// position, never silently to page one. An open note
    /// editor whose page is leaving commits first through
    /// the standing path; text that still cannot file is
    /// stashed into the view-recovery area (the 2026-12-01
    /// discipline), never dropped. When no matching host
    /// frame stands (the view outlived its host), the last
    /// derived sequence stands as it is.
    pub(super) fn refresh_normal_projection(&mut self) {
        let Some(mut st) = self.view_slots.normal.take() else {
            return;
        };
        let derived: Option<(Vec<ShowroomPage>, bool)> = match st.src {
            NormalSrc::Deck => match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id") => {
                    if d.view_lang.is_some() {
                        for (k, arr) in d.lang_scripts.clone() {
                            st.scripts.entry(k).or_insert(arr);
                        }
                    }
                    Some((deck_display_pages(d), d.view_lang.is_some()))
                }
                _ => None,
            },
            NormalSrc::Index => match self.index.stack.top() {
                IndexFrame::Detail(d)
                    if d.index_id == st.index_id
                        && (if d.branch.is_empty() {
                            "main".to_string()
                        } else {
                            d.branch.clone()
                        }) == st.branch =>
                {
                    let (rows, switched) = d.view_rows();
                    for (k, arr) in version_scripts_map_of_rows(rows) {
                        st.scripts.entry(k).or_insert(arr);
                    }
                    Some((showroom_pages_of_rows(rows), switched))
                }
                _ => None,
            },
            NormalSrc::Pages => None,
        };
        if let Some((mut pages, locked)) = derived {
            st.order_locked = locked;
            if let Some(order) = &st.view_order {
                pages = permute_pages_by_order(pages, order);
            }
            if same_page_identities(&pages, &st.pages) {
                // Same pages, fresh notes (host-side folds
                // land here): take the derivation as it is.
                st.pages = pages;
            } else {
                if st.note_edit.is_some() {
                    let edit_id = st.pages.get(st.note_edit_page).map(page_identity);
                    let survives = edit_id.as_ref().is_some_and(|id| {
                        pages
                            .iter()
                            .any(|p| p.version_id == id.0 && p.slot == id.1)
                    });
                    if !survives {
                        self.commit_normal_note(&mut st);
                        if st.note_edit.is_some() {
                            let _ = self.stash_normal_recovery(&st);
                            st.note_edit = None;
                            self.msg = tr("上一视图的草稿保存失败，已另存待恢复").to_string();
                        }
                    }
                }
                let sel_id = st.pages.get(st.selected_page).map(page_identity);
                let edit_id = if st.note_edit.is_some() {
                    st.pages.get(st.note_edit_page).map(page_identity)
                } else {
                    None
                };
                let old_sel = st.selected_page;
                st.pages = pages;
                if st.pages.is_empty() {
                    st.selected_page = 0;
                } else {
                    st.selected_page = match &sel_id {
                        Some(id) => st
                            .pages
                            .iter()
                            .position(|p| p.version_id == id.0 && p.slot == id.1)
                            .unwrap_or_else(|| old_sel.min(st.pages.len() - 1)),
                        None => old_sel.min(st.pages.len() - 1),
                    };
                }
                if let Some(id) = &edit_id {
                    if let Some(pos) = st
                        .pages
                        .iter()
                        .position(|p| p.version_id == id.0 && p.slot == id.1)
                    {
                        st.note_edit_page = pos;
                    }
                }
                // A press / drag in flight addresses the old
                // sequence positionally: it does not survive
                // a sequence change.
                st.page_press = None;
                st.page_drag = None;
            }
        }
        self.view_slots.normal = Some(st);
    }

    /// One rail-drag move inside the 普通视图 (the
    /// renderer's drop): the view's own sequence moves as
    /// it always did, and the move lands in the host at the
    /// same moment — a deck host takes it into the deck
    /// frame's working order through deck_move_page (the
    /// wall drag's one mechanism, net-zero normalization
    /// included), so the close-out fold finds nothing left
    /// to fold; an Index / Pages host never absorbs a
    /// view's order, so the order is recorded as the
    /// view-local identity sequence the projection
    /// re-applies over each fresh derivation.
    pub(super) fn normal_view_move(
        &mut self,
        st: &mut SrNormalState,
        from: usize,
        target: usize,
    ) {
        let before: Vec<(String, usize)> = st.pages.iter().map(page_identity).collect();
        normal_move_page(st, from, target);
        let after: Vec<(String, usize)> = st.pages.iter().map(page_identity).collect();
        if before == after {
            return;
        }
        match st.src {
            NormalSrc::Deck => {
                if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                    if s(&d.item, "id") == s(&st.item, "id") {
                        deck_move_page(d, from, target);
                    }
                }
            }
            NormalSrc::Index | NormalSrc::Pages => {
                st.view_order = Some(after);
            }
        }
    }

    /// The normal slot's body: covers its home page's body
    /// while open (the workspace dispatch checks
    /// normal_here first, the seq_thumbs pattern). A Light
    /// above it renders instead of the view, the
    /// seq_thumbs_body hosting verbatim. The state rides
    /// out of the slot for the render and back in after;
    /// a close or a view switch chosen inside the render
    /// lands through the same close-out the frame close
    /// used, and a switch to the notes page opens it over
    /// the deck frame the close-out just restored.
    pub(super) fn normal_slot_body(&mut self, ui: &mut egui::Ui) {
        // View projection (user ruling 2026-12-04): the
        // view's pages re-derive from the host's current
        // payload before anything renders — a Light above
        // the view included, so closing it lands on a view
        // that is already current.
        self.refresh_normal_projection();
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut st) = self.view_slots.normal.take() else {
            return;
        };
        // Page margins follow the deck detail page (the
        // standing body frame: top 20 / sides 22 / bottom
        // 14, user ruling 2026-12-01) — showroom_normal's
        // title already assumes the shared body top
        // margin; this mount used to ride the raw panel
        // with none of it, flush on all four sides.
        body_frame().show(ui, |ui| self.showroom_normal(ui, &mut st));
        let switch = st.switch_to.take();
        if st.closed || switch.is_some() {
            // The notes switch lands on the notes slot
            // (view slots phase 2): the target is read off
            // the state before its close-out consumes it.
            let notes_target = (switch == Some(DeckView::Notes)).then(|| {
                BarViewTarget::Showroom {
                    item: st.item.clone(),
                    pages: st.pages.clone(),
                    from: st.selected_page,
                }
            });
            self.close_out_normal(st);
            if let Some(target) = notes_target {
                self.open_notes_view(ui, &target);
            }
        } else {
            self.view_slots.normal = Some(st);
        }
    }

    /// Commit the 普通视图 page's open note editor （就地保存）:
    /// write the buffer's page slot into its version's full
    /// scripts array and PUT it through the exact path
    /// save_present_script uses — saving never bumps a
    /// version. A failed save restores the buffer, so the
    /// words stay in the editor (on its own page) instead of
    /// being eaten; the next commit point retries.
    pub(super) fn commit_normal_note(&mut self, st: &mut SrNormalState) {
        let Some(text) = st.note_edit.take() else {
            return;
        };
        let idx = st.note_edit_page;
        let Some(page) = st.pages.get(idx) else {
            return;
        };
        if text == page.note {
            return;
        }
        let (vid, slot) = (page.version_id.clone(), page.slot);
        // Phase 2 merged save (content_light's
        // put_scripts_merged): the view's array is the merge
        // base — only this call's slot is laid over the
        // library's live array, and the merged array becomes
        // the view's new base. On failure the buffer restore
        // below keeps its discipline (and the edited array
        // stays in the view, as the pre-merge code left it).
        let Some(base) = st.scripts.get(&vid).cloned() else {
            st.note_edit = Some(text);
            return;
        };
        let mut edited = base.clone();
        if edited.len() <= slot {
            edited.resize(slot + 1, String::new());
        }
        edited[slot] = text.clone();
        // Async P3: the materialize-first step and the
        // merged save run as the notes driver's stages;
        // parked on a build, the buffer restores exactly
        // like a failure (the landing applies the outcome
        // through `apply_deck_note_save`).
        let item_id = s(&st.item, "id");
        let cont = NotesCont {
            vid: vid.clone(),
            base: base.clone(),
            edited: edited.clone(),
            deck_item: Some(item_id.clone()),
            deck_done: false,
            version_done: false,
            surface: NotesSurface::DeckNormal {
                item_id,
                slot,
                idx,
                text: text.clone(),
            },
        };
        match self.drive_notes_inline(cont) {
            Some(Ok(merged)) => {
                st.scripts.insert(vid.clone(), merged);
                st.pages[idx].note = text.clone();
                // Projection write-through: the saved note
                // lands in the host document too, so the
                // next frame's derivation keeps it.
                match st.src {
                    NormalSrc::Deck => {
                        let item_id = s(&st.item, "id");
                        self.write_note_to_deck_frame(&item_id, &vid, slot, &text);
                    }
                    NormalSrc::Index => {
                        let index_id = st.index_id.clone();
                        self.write_note_to_index_frame(&index_id, &vid, slot, &text);
                    }
                    NormalSrc::Pages => {}
                }
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Some(Err(e)) => {
                st.scripts.insert(vid, edited);
                st.note_edit = Some(text);
                self.msg = format!("讲稿保存失败：{e}");
            }
            None => {
                st.scripts.insert(vid, edited);
                st.note_edit = Some(text);
            }
        }
    }

    /// A parked normal-view note save's landing (async P3):
    /// replay commit_normal_note's arms against the normal
    /// view slot (matched by item id). On success the
    /// restored buffer is released when it still holds this
    /// save's text; on failure it stays for the retry.
    pub(super) fn apply_deck_note_save(
        &mut self,
        item_id: &str,
        vid: &str,
        slot: usize,
        idx: usize,
        text: &str,
        edited: &[String],
        result: Result<Vec<String>, String>,
    ) {
        let Some(st) = self.view_slots.normal.as_mut() else {
            if let Err(e) = result {
                self.msg = format!("讲稿保存失败：{e}");
            }
            return;
        };
        if s(&st.item, "id") != item_id {
            if let Err(e) = result {
                self.msg = format!("讲稿保存失败：{e}");
            }
            return;
        }
        // The slot-side application runs under the slot's
        // borrow; the projection write-through (a &mut self
        // call into the host frames) is collected here and
        // applied after the borrow ends.
        let mut through: Option<(NormalSrc, String)> = None;
        match result {
            Ok(merged) => {
                st.scripts.insert(vid.to_string(), merged);
                // The page is addressed by identity, not by
                // the commit-time index: the projection may
                // have re-derived the sequence while the
                // save was parked (view ruling 2026-12-04).
                if let Some(page) = st
                    .pages
                    .iter_mut()
                    .find(|p| p.version_id == vid && p.slot == slot)
                {
                    page.note = text.to_string();
                }
                let _ = idx;
                through = Some((st.src, st.index_id.clone()));
                if st.note_edit.as_deref() == Some(text) {
                    st.note_edit = None;
                }
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Err(e) => {
                st.scripts.insert(vid.to_string(), edited.to_vec());
                if st.note_edit.is_none() {
                    st.note_edit = Some(text.to_string());
                }
                self.msg = format!("讲稿保存失败：{e}");
            }
        }
        // Projection write-through, commit_normal_note's
        // discipline: the host document takes the note too,
        // so the next derivation keeps it.
        if let Some((src, index_id)) = through {
            match src {
                NormalSrc::Deck => {
                    self.write_note_to_deck_frame(item_id, vid, slot, text);
                }
                NormalSrc::Index => {
                    self.write_note_to_index_frame(&index_id, vid, slot, text);
                }
                NormalSrc::Pages => {}
            }
        }
    }

    /// Fold the 普通视图 page's state back into the deck
    /// frame it covered: the page it stopped on becomes the
    /// deck's selected page (the #212 close folds its saved
    /// scripts back the same way), the rail width and the
    /// notes-box height are remembered on the deck for the
    /// next opening, saved notes fold back by page identity,
    /// and a rail reorder lands as the deck frame's working
    /// order (DeckState.reorder — the wall drag's one
    /// mechanism, compared against the pinned pages exactly
    /// like sync_present_notes compares).
    pub(super) fn sync_normal_back(
        &mut self,
        selected_page: usize,
        rail_w: f32,
        notes_h: f32,
        pages: &[ShowroomPage],
    ) {
        if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
            if selected_page < deck_display_pages(d).len() {
                d.selected_page = Some(selected_page);
            }
            d.normal_rail_w = rail_w;
            d.normal_notes_h = notes_h;
            for page in pages {
                if let Some(dp) = d
                    .pages
                    .iter_mut()
                    .find(|p| p.version_id == page.version_id && p.slot == page.slot)
                {
                    dp.note = page.note.clone();
                }
            }
            let changed = pages.len() != d.pages.len()
                || pages
                    .iter()
                    .zip(d.pages.iter())
                    .any(|(a, b)| a.version_id != b.version_id || a.slot != b.slot);
            if changed {
                d.reorder = Some(pages.to_vec());
                d.saved_copy = None;
            }
        }
    }

    /// PPTX export for the showroom deck on screen: assembled
    /// in-process when the deck lives in the local library,
    /// otherwise the server assembles it; lands through a save
    /// dialog either way. This is also the current phase's
    /// export-style share path — the exported file is the share
    /// artifact (standalone ruling: sharing is export-only for
    /// now) — so the deck header's 导出 and the bottom bar's 分享
    /// call this same handler. Local assembly includes
    /// the speaker notes (include_notes = true): the
    /// exported file is the notes-carrying artifact, the
    /// same discipline as the external-open group (user
    /// ruling 2026-11-30).
    pub(super) fn export_showroom_pptx(&mut self, item: &Value) {
        // Local-first P4: a deck that lives in the local library
        // is assembled in-process (the same LocalStore assembly
        // the PDF path uses since T1) — standalone sharing depends
        // on it, there being no server to assemble for us. A local
        // assembly failure falls back to the server path below,
        // unchanged (T1 discipline).
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(&s(&item, "id"), true) {
                Some(Ok((bytes, _page_count))) => {
                    // Export gate, taken at the write point: the
                    // local assembly funnel is shared with the PDF
                    // path, whose renderer tolerates what PowerPoint
                    // rejects, so the structural verdict belongs
                    // here, on the exact bytes about to be saved. A
                    // refusal is final — no server fallback, the
                    // server would assemble the same package from
                    // the same pages.
                    if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
                        self.msg = format!("导出失败：{e}");
                        return;
                    }
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("{}.pptx", s(&item, "title")))
                        .save_file()
                    {
                        // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                        self.msg = match std::fs::write(path, bytes) {
                            Ok(()) => "已保存".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                    }
                    return;
                }
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        // Async P3: the server arm rides a TM production
        // flight; its landing runs the same gate + dialog +
        // write seats (produce.rs, ShowroomExport).
        match self.submit_produce(
            RemoteKind::ProduceShowroomPptx,
            &format!("showroom-pptx:{}", s(item, "id")),
            ProduceJob::ShowroomExport {
                item_id: s(item, "id"),
            },
            ProduceCtx::ShowroomExport {
                title: s(item, "title"),
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("导出失败：{}", f.into_string()),
        }
    }

    /// PDF export for the showroom deck on screen (Q21): asks the
    /// server for the DeckCraft PDF (the whole deck in the chosen
    /// form, or one deck-global page) and saves it through the same
    /// file dialog flow as the PPTX export. Works in every session
    /// state the PPTX export works in, standalone included.
    ///
    /// Async P3: both roads ride TM production flights — the
    /// local road assembles at the entrance (try_pdf_local's
    /// head, verbatim: the page-range verdict is settled here)
    /// and its render lands in produce.rs's ShowroomPdfRender
    /// finish; the server road's export-pdf leg lands in the
    /// ShowroomPdfServer finish with the same dialog + write
    /// seats.
    pub(super) fn export_showroom_pdf(&mut self, item: &Value, form: &str, page: Option<usize>) {
        let title = s(item, "title");
        let stem = match (form, page) {
            ("handout", _) => format!("{title}-讲义"),
            ("notes", _) => format!("{title}-备注页"),
            (_, Some(p)) => format!("{title}-第{}页", p + 1),
            _ => title.clone(),
        };
        // Transplant T1: when this deck lives in the local
        // library, assemble and export it in-process instead;
        // anything else keeps the server path.
        let outcome = match &self.local {
            Some(local) => local.assemble_showroom_deck(&s(item, "id"), form == "notes"),
            None => None,
        };
        match outcome {
            Some(Ok((deck, page_count))) => {
                if let Some(p) = page {
                    if (p as i64) >= page_count {
                        self.msg = "导出 PDF 失败：页码超出演示稿页数".into();
                        return;
                    }
                }
                if let Err(f) = self.submit_produce(
                    RemoteKind::ProduceShowroomPdf,
                    &format!("showroom-pdf:{}", s(item, "id")),
                    ProduceJob::ShowroomPdfRender {
                        deck,
                        form: form.to_string(),
                        page,
                        text_layer: true,
                    },
                    ProduceCtx::ShowroomPdfRender {
                        stem,
                        text_layer: true,
                        form: form.to_string(),
                        page,
                    },
                ) {
                    self.msg = format!("导出 PDF 失败：{}", f.into_string());
                }
            }
            other => {
                if let Some(Err(e)) = other {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                if let Err(f) = self.submit_produce(
                    RemoteKind::ProduceShowroomPdf,
                    &format!("showroom-pdf:{}", s(item, "id")),
                    ProduceJob::ShowroomPdfServer {
                        item_id: s(item, "id"),
                        form: form.to_string(),
                        page,
                    },
                    ProduceCtx::ShowroomPdfServer { stem },
                ) {
                    self.msg = format!("导出 PDF 失败：{}", f.into_string());
                }
            }
        }
    }

    pub(super) fn showroom_detail_toolbar(&mut self, ui: &mut egui::Ui) {
        // The normal slot covers the deck frame beneath it
        // (view slots phase 4): while #216 is up, the detail
        // toolbar belongs to the view, not to the deck.
        if self.normal_here() {
            return;
        }
        let (item, reorder_changed, saved_copy, view_lang) =
            match self.showroom.stack.top() {
                SrFrame::Deck(st) => (
                    st.item.clone(),
                    deck_reorder_changed(st),
                    st.saved_copy.clone(),
                    st.view_lang.clone(),
                ),
                SrFrame::Wall => return,
            };
        let switched = view_lang.is_some();
        let item_id = s(&item, "id");
        let in_library = self
            .library_refs
            .iter()
            .any(|e| s(e, "item_kind") == "showroom" && s(e, "item_id") == item_id);
        let from_org = self.org_online()
            && !item_id.is_empty()
            && !self
                .local_showroom
                .iter()
                .any(|item| s(item, "id") == item_id);
        // 整份语言切换：本页的语言座位是顶部工具栏的
        // 标准 Swap 座位（详情模式，用户 2026-12-04 乙案）——
        // 此处原自有槽位已撤除，切换与晋升都由座位接管
        // （index_controls 的 index_toolbar）。
        if self.tool_slot(
            ui,
            from_org && !in_library && !switched,
            false,
            "保存到我的库",
            ChromeIcon::Download,
        ) {
            self.save_showroom_to_library(&item);
        }
        if reorder_changed {
            if self.tool_slot(
                ui,
                !switched,
                false,
                "另存为我的演示",
                ChromeIcon::CopyPpt,
            ) {
                if let SrFrame::Deck(mut deck) =
                    self.showroom.stack.replace_top(SrFrame::Wall)
                {
                    self.save_reordered_copy(&mut deck);
                    self.showroom.stack.replace_top(SrFrame::Deck(deck));
                }
            }
            if self.tool_slot(ui, true, false, "恢复排序", ChromeIcon::History) {
                if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                    st.reorder = None;
                    st.selected_page = None;
                    st.page_press = None;
                    st.page_drag = None;
                }
            }
        }
        if saved_copy.is_some()
            && self.tool_slot(ui, true, false, "查看我的副本", ChromeIcon::FolderOpen)
        {
            if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                st.jump_to = saved_copy;
            }
        }
    }

    /// Whole-deck page view inside the showroom: every page of the deck
    /// in entry order; clicking a page opens the large preview.
    pub(super) fn showroom_deck(&mut self, ui: &mut egui::Ui, st: &mut DeckState) {
        let item = st.item.clone();
        // No crumb row on this page (prototype parity +
        // top-height unification, user ruling 2026-11-28): the
        // prototype deck detail starts at the title. Return
        // rides the bottom bar's back button and Esc, which
        // route through back_from_showroom_detail — the same
        // two actions the crumb's first segment performed
        // (close the page preview, else pop the frame).
        let mut act: Option<&'static str> = None;
        let cache_key = format!("sr_{}", s(&item, "id"));
        // A stale entry (the formal version moved on or the item
        // was taken down after caching) does not count as cached:
        // the control below offers a fresh 缓存 instead of
        // claiming the current formal version is already held.
        let already_cached = self.cache_entries.iter().any(|e| {
            s(e, "key") == cache_key
                && e.get("stale").and_then(|v| v.as_bool()) != Some(true)
        });
        // The save-to-library action lives in the top toolbar. This
        // header keeps only the cache state for decks already saved.
        let in_library = self
            .library_refs
            .iter()
            .any(|e| s(e, "item_kind") == "showroom" && s(e, "item_id") == s(&item, "id"));
        // No extra space above the title row (user ruling
        // 2026-11-30): the A segment is the body frame's top
        // margin alone — 20, the prototype's value. The former
        // unconditional add_space(12) here composed to 37 with
        // its dragged-along item_spacing.
        // The title row is the std_title (cards.rs, user
        // ruling 2026-12-01): the cache cluster below is this
        // page's own right-side element, filled through the
        // component's right closure.
        // 整份语言切换: the cache buttons grey out in the
        // switched view (a cache written now would file
        // the counterpart pages under this deck's own
        // key), but the title's rename stays open
        // (names-by-language, user ruling 2026-12-04): a
        // rename made while switched writes only the
        // switched language's name slot, carried through
        // the std_title channel as the edit's lang stamp.
        let rename = StdTitleRename::Deck;
        let switched = st.view_lang.is_some();
        self.std_title_chan(ui, &mut st.item, rename, st.view_lang.clone(), |_app, ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(!switched, |ui| {
                if in_library && already_cached {
                    if btn_primary(ui, "已缓存（点击更新缓存）").clicked() {
                        act = Some("cache");
                    }
                } else if in_library && btn_default(ui, "缓存").clicked() {
                    act = Some("cache");
                }
            });
            // No view-page switch or page count on this
            // title row (user order 2026-11-30): the
            // segmented control （逐页缩略图 / 普通视图 /
            // 讲稿） and the N 页 label that rode the
            // right end are removed — view switching is
            // the bottom bar's five views alone, the same
            // removal the #216 title row already took.
            // This page stays the thumbnails page (#211);
            // the dispatcher still opens #216 / #212 over
            // this frame from the page_request the bottom
            // bar records on it.
            // No view/export icon cluster here (user order
            // 2026-11-27, #211 prototype parity): the prototype
            // detail body carries no action buttons — play /
            // reading / presenter / export live in the bottom
            // deck bar, which resolves this frame as its target.
        });
        // No meta line under the title (user ruling
        // 2026-11-28, superseding the 2026-11-25 in-page
        // display of the back-reference line): the prototype
        // deck detail goes from the title straight to the page
        // wall. The source-index data itself is untouched —
        // it still drives the bottom bar's deck info (sdInfo)
        // and the follow/pin state; only this in-body line is
        // gone.
        // No in-body open/export rows (user order 2026-11-27,
        // #211 prototype parity): opening with an external app
        // follows the present-engine setting through the
        // bottom bar's unified open; whole-deck PDF export is
        // the bottom bar's 导出 PDF. (The handout / notes
        // whole-deck PDF forms lost their only entry with this
        // row — see this line's REPORT.)
        match act {
            Some("cache") => self.cache_showroom_deck(&item),
            _ => {}
        }
        self.showroom_deck_pages(ui, st, &item);
    }

    pub(super) fn showroom_deck_pages(&mut self, ui: &mut egui::Ui, st: &mut DeckState, item: &Value) {
        if st.pages.is_empty() {
            ui.label(egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)));
            return;
        }
        // The wall renders the working order while a reorder is
        // in progress (deck_display_pages); the pinned order in
        // `st.pages` is never mutated.
        let pages = deck_display_pages(st);
        // No view-switch row above the wall (user ruling
        // 2026-11-28) and none on the title row either
        // (user order 2026-11-30): the view-page segctl and
        // the page count are gone from showroom_deck's
        // title row too — switching is the bottom bar's
        // alone. (The 预览所选页 button and the drag hint
        // label were already removed from this row on
        // 2026-11-27: the preview opens by double-clicking a
        // page card, and the prototype wall carries no hint
        // row.) This body is the thumbnails page alone now
        // (user ruling 2026-11-30): the notes list that used
        // to render here as a second mode is the #212 page.
        // B segment (title row -> first thumbnail row) = 20
        // (user ruling 2026-11-30): the title row and this
        // wall are both direct allocations of the body ui, so
        // the gap composes as item_spacing 5 + this
        // add_space(15), with the trailing item_spacing
        // zeroed below — the user restructured the same 20
        // as 5 + 15 rather than 5 + 10 + 5. This is a
        // deliberate deviation from the prototype's 12 —
        // the user unified both segments around the #211
        // title at 20. (The space was originally added behind
        // a thumbnails-only guard while the notes mode still
        // lived in this body; with the notes list gone to
        // #212 the guard has nothing left to exclude.)
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt(item["id"].as_str())
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                let mut open = false;
                // Thumbnails wall + the N4 page drag: card
                // rects are collected while rendering, then
                // the press/drag resolves against them from
                // raw pointer input (the sidebar folder
                // drag's pattern, long-press gate included
                // since the 2026-11-30 convergence ruling).
                // While a drag is armed, card clicks are
                // suppressed: the release belongs to the drop.
                // Thumbnail size (user real-device feedback
                // 2026-11-30: the pages read too small) — the
                // minimum column width goes 212 -> 280, so the
                // wall fits fewer, larger thumbnails per row.
                // The drag ghost uses the wall's computed width
                // and follows automatically.
                let (columns, width) = showroom_columns(ui, 280.0);
                let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                for (row_index, row) in pages.chunks(columns).enumerate() {
                    ui.horizontal_top(|ui| {
                        for (column, page) in row.iter().enumerate() {
                            let index = row_index * columns + column;
                            ui.vertical(|ui| {
                                // 整份语言切换 (line C): one
                                // kept-entry derivation drives
                                // both the tile's orange alert
                                // frame (user order 2026-12-03:
                                // Some(false) — no usable
                                // counterpart — frames the card
                                // itself, the deck twin of the
                                // #20.1.1 entry rule) and the
                                // 缺译 / 对偶散居 chip under it;
                                // scattered pages have
                                // counterparts and keep the
                                // plain frame. Unavailable pages
                                // split out of this derivation
                                // (2026-12-03): their own version
                                // is not in this library, so they
                                // take the grey 不在本地库 chip
                                // below and keep the plain frame.
                                let missing = deck_page_missing(st, index);
                                let response = self.page_tile_captioned(
                                    ui,
                                    page,
                                    width,
                                    st.selected_page == Some(index),
                                    missing == Some(false),
                                    index + 1,
                                );
                                rects.push((index, response.rect));
                                if response.clicked() && st.page_drag.is_none() {
                                    st.selected_page = Some(index);
                                    open = response.double_clicked();
                                }
                                // 整份语言切换 (line C): a
                                // page whose entry kept its
                                // original language under
                                // the switch says so on its
                                // card — 缺译 where no usable
                                // counterpart exists, 对偶散居
                                // where counterparts exist but
                                // share no single version.
                                if let Some(scattered) = missing {
                                    chip(
                                        ui,
                                        if scattered { "对偶散居" } else { "缺译" },
                                        CHIP_ORANGE_FG,
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                if deck_page_unavailable(st, index) {
                                    chip(ui, "不在本地库", CHIP_GRAY_FG, CHIP_GRAY_BG);
                                }
                                // Review mark (user ruling
                                // 2026-12-04 22:38): the
                                // mark is the VERSION's, not
                                // the page's, so it rides
                                // once per version — under
                                // the first tile of the
                                // version's segment of the
                                // wall. The pages here are
                                // the presented ones (a
                                // switched view's pages ARE
                                // the counterparts), so the
                                // chip follows the version
                                // actually on screen.
                                let seg_head = index == 0
                                    || pages[index - 1].version_id != page.version_id;
                                if seg_head {
                                    self.paint_review_chip_for(ui, &page.version_id);
                                }
                            });
                        }
                    });
                }
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let primary_down = ui.input(|i| i.pointer.primary_down());
                let primary_released = ui.input(|i| i.pointer.primary_released());
                let now = ui.input(|i| i.time);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    st.page_press = None;
                    st.page_drag = None;
                }
                if let Some(pos) = pointer {
                    if primary_down && st.page_drag.is_none() {
                        // 整份语言切换 (line C): the switched
                        // view is read-only — its pages never
                        // arm the reorder drag (the working
                        // order addresses the original pages).
                        if st.page_press.is_none()
                            && st.view_lang.is_none()
                            && ui.input(|i| i.pointer.primary_pressed())
                        {
                            if let Some(origin) =
                                ui.input(|i| i.pointer.press_origin())
                            {
                                if let Some((idx, rect)) =
                                    rects.iter().find(|(_, r)| r.contains(origin))
                                {
                                    st.page_press = Some(PagePress {
                                        slot: *idx,
                                        title: showroom_page_titles(item)
                                            .get(*idx)
                                            .cloned()
                                            .unwrap_or_default(),
                                        gate: LongPressGate::start(now, origin),
                                        grab: origin - rect.min,
                                        size: rect.size(),
                                    });
                                }
                            }
                        }
                        let mut cancel = false;
                        let mut arm = None;
                        if let Some(press) = &mut st.page_press {
                            match press.gate.update(ui.ctx()) {
                                LongPressStep::Keep => {}
                                LongPressStep::Cancel => cancel = true,
                                LongPressStep::Arm => arm = Some(press.slot),
                            }
                        }
                        if cancel {
                            st.page_press = None;
                        }
                        if let Some(slot) = arm {
                            st.page_drag = Some(slot);
                        }
                    }
                    if let Some(from) = st.page_drag {
                        let target = deck_drag_target(&rects, pos);
                        let painter = ui.painter();
                        // Insertion seam at the target card's
                        // left edge (or the last card's right).
                        if let Some((_, r)) = rects.get(target) {
                            let x = r.left() - 6.0;
                            painter.line_segment(
                                [
                                    egui::pos2(x, r.top()),
                                    egui::pos2(x, r.bottom()),
                                ],
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        } else if let Some((_, r)) = rects.last() {
                            let x = r.right() + 6.0;
                            painter.line_segment(
                                [
                                    egui::pos2(x, r.top()),
                                    egui::pos2(x, r.bottom()),
                                ],
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        }
                        // The dragged card floats with the
                        // pointer.
                        if let Some(page) = pages.get(from) {
                            let ghost = egui::Rect::from_min_size(
                                pos - egui::vec2(width / 2.0, 10.0),
                                egui::vec2(width, width * 9.0 / 16.0),
                            );
                            if let Some(tex) = self.thumb(&page.version_id, page.slot) {
                                painter.image(
                                    tex.id(),
                                    ghost,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::from_rgba_unmultiplied(
                                        255, 255, 255, 205,
                                    ),
                                );
                            } else {
                                painter.rect_filled(
                                    ghost,
                                    0.0,
                                    palette_color(HOVER_BG),
                                );
                            }
                            painter.rect_stroke(
                                ghost,
                                0.0,
                                egui::Stroke::new(1.5, ACCENT),
                                egui::StrokeKind::Middle,
                            );
                        }
                    }
                    if primary_released {
                        if let Some(from) = st.page_drag.take() {
                            let target = deck_drag_target(&rects, pos);
                            deck_move_page(st, from, target);
                        }
                        st.page_press = None;
                    }
                } else if !primary_down {
                    st.page_press = None;
                    st.page_drag = None;
                }
                if open {
                    st.preview_request = Some(st.selected_page.unwrap_or(0));
                }
            });
    }

    /// The 普通视图 page (#216; prototype deckNormalHtml):
    /// a left rail of page thumbnails (150 wide by default,
    /// its splitter drags between 110 and the stage's
    /// reserve), one large page, and below it that page's
    /// script in the standard notes box. The rail tiles are
    /// the wall's own tile renderer, so the page draws
    /// exactly like the rest of the deck chain — one
    /// deliberate exception: the stage image is the
    /// full-resolution stage render (stage_ui, the #406
    /// rule), not the rail's thumbnail cache (user report
    /// 2026-11-30: the large image was the thumbnail,
    /// upscaled).
    ///
    /// Editable (user real-device reports 2026-11-30, the
    /// page used to be read-only): the rail tiles carry the
    /// #211 wall's long-press drag, reordering this frame's
    /// working order (folded into the deck on close); the
    /// notes box is the #406 form — no title, double-click
    /// to edit, focus loss saves in place — and its top edge
    /// is a drag divider setting its height. The header is
    /// the title alone: the page count and the in-page view
    /// segctl that used to ride its right end duplicated the
    /// bottom bar's five views and were removed (user ruling
    /// 2026-11-30); view switches ride the bottom bar.
    pub(super) fn showroom_normal(&mut self, ui: &mut egui::Ui, st: &mut SrNormalState) {
        if st.pages.is_empty() {
            ui.label(
                egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        st.selected_page = st.selected_page.min(st.pages.len() - 1);
        // Paging keys are inert while a widget wants the
        // keyboard (the notes editor below — the single-page
        // preview's gate), so typing arrows never flips the
        // page under an edit. A flip that does happen first
        // commits an open note editor, the same commit its
        // focus loss performs.
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|input| input.key_pressed(egui::Key::ArrowLeft)) {
                if st.note_edit.is_some() {
                    self.commit_normal_note(st);
                }
                st.selected_page = st.selected_page.saturating_sub(1);
            }
            if ui.input(|input| input.key_pressed(egui::Key::ArrowRight)) {
                if st.note_edit.is_some() {
                    self.commit_normal_note(st);
                }
                st.selected_page = (st.selected_page + 1).min(st.pages.len() - 1);
            }
        }
        // Title row only (user ruling 2026-11-30: the page
        // count and the three view-switch segments that rode
        // its right end are removed — view switching is the
        // bottom bar's five views, this set was a duplicate
        // entry). No extra top space of this page's own: the
        // title sits at the shared body top margin like every
        // other page (user ruling 2026-11-30). The row is the
        // std_title (cards.rs, user ruling 2026-12-01); this
        // page has no right-side element of its own.
        if st.home == Page::Showroom {
            // The host deck frame's switched language is
            // this view's name context (names-by-language):
            // the frame under this slot whose item this is.
            let deck_lang = match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id") => {
                    d.view_lang.clone()
                }
                _ => None,
            };
            self.std_title(ui, &mut st.item, deck_lang, |_app, _ui| {});
        } else if st.home == Page::Index && !s(&st.item, "id").is_empty() {
            // Index host (user ruling 2026-12-01 08:46):
            // the same std_title row, its double-click
            // editor riding the index rename channel — the
            // name is the index's, committed through
            // POST /v1/indexes/{id}/rename (the #7c backbar
            // editor's endpoint), never the deck's. The
            // host reads off the constructors' item shapes:
            // build_index_normal stamps the index's id
            // into the item; build_pages_normal stamps an
            // empty id (the sequence case below).
            // The index host's name context: the index
            // detail frame's switched language when the
            // frame on top is this index's own, else none.
            let idx_lang = match self.index.stack.top() {
                IndexFrame::Detail(d) if d.index_id == s(&st.item, "id") => {
                    d.view_lang.clone()
                }
                _ => None,
            };
            self.std_title_chan(
                ui,
                &mut st.item,
                StdTitleRename::Index,
                idx_lang,
                |_app, _ui| {},
            );
        } else {
            // Temporary sequence host (a multi-select Pages
            // opening): the same std_title row in its
            // display form — a sequence has no single
            // renamable object behind its title, so the
            // editor never opens and a double-click is
            // inert (the conservative line).
            self.std_title_chan(
                ui,
                &mut st.item,
                StdTitleRename::None,
                None,
                |_app, _ui| {},
            );
        }
        // B segment (title row -> body row) = 20, composed
        // the #211 way (user ruling 2026-11-30): item_spacing
        // 5 + this add_space(15), trailing item_spacing zeroed.
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let sel = st.selected_page;
        let body_h = ui.available_height();
        let total_w = ui.available_width();
        let max_rail = (total_w - 360.0).max(140.0);
        let mut goto: Option<usize> = None;
        let mut dbl: Option<usize> = None;
        ui.horizontal_top(|ui| {
            // Rail: the deck's page tiles in a column. The
            // tiles carry the #211 wall's drag (the block
            // after the tiles): a long press arms a page drag
            // through the shared gate, the drop reorders this
            // frame's working order, and closing the page
            // folds it into the deck frame's working order —
            // the wall's semantics in one column (user
            // report 2026-11-30: the rail could not be
            // edited at all).
            let rail_w = st.rail_w.clamp(110.0, max_rail);
            ui.allocate_ui_with_layout(
                egui::vec2(rail_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("showroom-normal-rail")
                        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let tile_w = rail_w - 14.0;
                            let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                            for (index, page) in st.pages.iter().enumerate() {
                                let response = self.page_tile_captioned(
                                    ui,
                                    page,
                                    tile_w,
                                    index == sel,
                                    false,
                                    index + 1,
                                );
                                rects.push((index, response.rect));
                                if response.clicked() && st.page_drag.is_none() {
                                    goto = Some(index);
                                    if response.double_clicked() {
                                        dbl = Some(index);
                                    }
                                }
                                ui.add_space(8.0);
                            }
                            // The wall's press/drag resolution
                            // against the collected tile rects,
                            // from raw pointer input (the
                            // sidebar folder drag's pattern):
                            // while a drag is armed, tile clicks
                            // are suppressed — the release
                            // belongs to the drop. A
                            // language-switched view's order is
                            // locked (langviews line): the whole
                            // resolution stands down, the press
                            // never arms.
                            let pointer = ui.input(|i| i.pointer.interact_pos());
                            let primary_down = ui.input(|i| i.pointer.primary_down());
                            let primary_released =
                                ui.input(|i| i.pointer.primary_released());
                            let now = ui.input(|i| i.time);
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                            if let Some(pos) = pointer.filter(|_| !st.order_locked) {
                                if primary_down && st.page_drag.is_none() {
                                    if st.page_press.is_none()
                                        && ui.input(|i| i.pointer.primary_pressed())
                                    {
                                        if let Some(origin) =
                                            ui.input(|i| i.pointer.press_origin())
                                        {
                                            if let Some((idx, rect)) = rects
                                                .iter()
                                                .find(|(_, r)| r.contains(origin))
                                            {
                                                st.page_press = Some(PagePress {
                                                    slot: *idx,
                                                    title: showroom_page_titles(&st.item)
                                                        .get(*idx)
                                                        .cloned()
                                                        .unwrap_or_default(),
                                                    gate: LongPressGate::start(now, origin),
                                                    grab: origin - rect.min,
                                                    size: rect.size(),
                                                });
                                            }
                                        }
                                    }
                                    let mut cancel = false;
                                    let mut arm = None;
                                    if let Some(press) = &mut st.page_press {
                                        match press.gate.update(ui.ctx()) {
                                            LongPressStep::Keep => {}
                                            LongPressStep::Cancel => cancel = true,
                                            LongPressStep::Arm => arm = Some(press.slot),
                                        }
                                    }
                                    if cancel {
                                        st.page_press = None;
                                    }
                                    if let Some(slot) = arm {
                                        // An open note editor
                                        // commits before the
                                        // order moves under it
                                        // (its page index is
                                        // positional).
                                        if st.note_edit.is_some() {
                                            self.commit_normal_note(st);
                                        }
                                        st.page_drag = Some(slot);
                                    }
                                }
                                if let Some(from) = st.page_drag {
                                    let target = deck_drag_target(&rects, pos);
                                    let painter = ui.painter();
                                    // Insertion seam across the
                                    // rail at the target tile's
                                    // top (or the last tile's
                                    // bottom) — the wall's seam,
                                    // horizontal for the column.
                                    if let Some((_, r)) = rects.get(target) {
                                        painter.hline(
                                            r.x_range(),
                                            r.top() - 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    } else if let Some((_, r)) = rects.last() {
                                        painter.hline(
                                            r.x_range(),
                                            r.bottom() + 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    }
                                    // The dragged tile floats
                                    // with the pointer (the
                                    // wall's ghost).
                                    if let Some(page) = st.pages.get(from) {
                                        let ghost = egui::Rect::from_min_size(
                                            pos - egui::vec2(tile_w / 2.0, 10.0),
                                            egui::vec2(tile_w, tile_w * 9.0 / 16.0),
                                        );
                                        if let Some(tex) =
                                            self.thumb(&page.version_id, page.slot)
                                        {
                                            painter.image(
                                                tex.id(),
                                                ghost,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                egui::Color32::from_rgba_unmultiplied(
                                                    255, 255, 255, 205,
                                                ),
                                            );
                                        } else {
                                            painter.rect_filled(
                                                ghost,
                                                0.0,
                                                palette_color(HOVER_BG),
                                            );
                                        }
                                        painter.rect_stroke(
                                            ghost,
                                            0.0,
                                            egui::Stroke::new(1.5, ACCENT),
                                            egui::StrokeKind::Middle,
                                        );
                                    }
                                }
                                if primary_released {
                                    if let Some(from) = st.page_drag.take() {
                                        let target = deck_drag_target(&rects, pos);
                                        self.normal_view_move(st, from, target);
                                    }
                                    st.page_press = None;
                                }
                            } else if !primary_down {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                        });
                },
            );
            // Splitter: drag to resize the rail (the
            // prototype's dn-split; the width folds back to
            // the deck on close).
            let (split_rect, split_resp) = ui.allocate_exact_size(
                egui::vec2(7.0, body_h),
                egui::Sense::click_and_drag(),
            );
            ui.painter().vline(
                split_rect.center().x,
                split_rect.y_range(),
                egui::Stroke::new(1.0, palette_color(SEPARATOR)),
            );
            if split_resp.dragged() {
                st.rail_w = (st.rail_w + split_resp.drag_delta().x).clamp(110.0, max_rail);
            }
            if split_resp.hovered() || split_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Stage: the current page large; below it a drag
            // divider and the page's notes box (the page-count
            // label that used to sit under the image is
            // removed — user ruling 2026-11-30).
            ui.vertical(|ui| {
                let (vid, slot, note) = {
                    let page = &st.pages[sel];
                    (page.version_id.clone(), page.slot, page.note.clone())
                };
                let stage_w = ui.available_width();
                let notes_max = (body_h - 200.0).max(72.0);
                // The floor is 0, not 72 (user ruling
                // 2026-11-30, pull the line down to hide): a
                // stored 0 is the hidden state and must stay
                // hidden, not resurrect at 72.
                let notes_h = st.notes_h.clamp(0.0, notes_max);
                let img_h = (body_h - notes_h - 7.0).max(120.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(stage_w, img_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("showroom-normal-stage")
                            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                // The stage is a large view: the
                                // full-resolution stage render
                                // (stage_ui), not the thumbnail
                                // cache. The size is the shared
                                // height-driven fit (stage_fit):
                                // the page fills the stage
                                // height; only a stage too
                                // narrow for that falls back to
                                // width-driven, and the leftover
                                // height is split evenly above
                                // and below the page.
                                let size = stage_fit(stage_w, img_h, STAGE_ASPECT);
                                if size.y < img_h {
                                    ui.add_space((img_h - size.y) / 2.0);
                                }
                                self.stage_ui(ui, &vid, slot, size);
                            });
                    },
                );
                // Notes divider: drag to resize the notes box
                // — the rail splitter's gesture turned
                // horizontal; the height is remembered on the
                // deck frame like the rail width.
                let (nrect, nresp) = ui.allocate_exact_size(
                    egui::vec2(stage_w, 7.0),
                    egui::Sense::click_and_drag(),
                );
                ui.painter().hline(
                    nrect.x_range(),
                    nrect.center().y,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                if nresp.dragged() {
                    let was_hidden = st.notes_h == 0.0;
                    st.notes_h =
                        (st.notes_h - nresp.drag_delta().y).clamp(0.0, notes_max);
                    if !was_hidden && st.notes_h == 0.0 && st.note_edit.is_some() {
                        // The drag just hid the box under its
                        // open editor: resolve the edit first,
                        // by the focus-loss discipline — commit
                        // in place; on failure the buffer stays
                        // in state and reopens with the box.
                        // Uncommitted text is never swallowed.
                        self.commit_normal_note(st);
                    }
                }
                if nresp.drag_stopped() && st.notes_h > 0.0 && st.notes_h < 36.0 {
                    // Snap shut (same ruling): a pull that ends
                    // under 36 folds the box away instead of
                    // stranding a sliver of it. From 0 the drag
                    // above accumulates from the stored value,
                    // so pulling the strip up reopens the box
                    // live — never a dead gesture.
                    if st.note_edit.is_some() {
                        self.commit_normal_note(st);
                    }
                    st.notes_h = 0.0;
                }
                if nresp.hovered() || nresp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                // The notes box: the site-standard note box
                // (the #406 form — HOVER_BG fill, radius 6,
                // 14/12 margins, NO title; radius pulled back
                // from 12 into the site scale 0/2/4/6, user
                // ruling 2026-11-30; form ruling same day for
                // this page): the note as weak
                // text, a double-click anywhere in the box
                // opens the editor, focus loss commits in
                // place through the full scripts array (never
                // a version bump), Esc cancels. A page whose
                // version the save base does not cover stays
                // read-only, and the hover says why.
                let editable = st.scripts.contains_key(&vid);
                let editing = st.note_edit.is_some() && st.note_edit_page == sel;
                let mut commit = false;
                let mut cancel = false;
                let mut open_editor = false;
                // Hidden (notes_h == 0): the box is not drawn
                // at all — only the divider strip above stays,
                // as the handle that pulls it back open.
                if notes_h > 0.0 {
                    ui.allocate_ui_with_layout(
                        egui::vec2(stage_w, notes_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            let frame = egui::Frame::NONE
                                .fill(palette_color(HOVER_BG))
                                .corner_radius(6)
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 14,
                                    top: 12,
                                    bottom: 12,
                                })
                                .show(ui, |ui| {
                                    ui.set_min_width((stage_w - 28.0).max(120.0));
                                    ui.set_min_height((notes_h - 24.0).max(0.0));
                                    if editing {
                                        let resp = ui.add(
                                            egui::TextEdit::multiline(
                                                st.note_edit
                                                    .as_mut()
                                                    .expect("note editor open"),
                                            )
                                            .desired_width((stage_w - 28.0).max(120.0))
                                            .desired_rows(
                                                (((notes_h - 32.0) / 18.0).floor() as usize)
                                                    .clamp(2, 12),
                                            ),
                                        );
                                        if st.note_edit_focus {
                                            resp.request_focus();
                                            st.note_edit_focus = false;
                                        }
                                        // Esc cancels the edit (the
                                        // site-wide edit-surface
                                        // rule, #406 / #212): the
                                        // buffer drops, the focus
                                        // surrender below must not
                                        // turn into a save.
                                        if resp.has_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                        {
                                            cancel = true;
                                            resp.surrender_focus();
                                        }
                                        if resp.lost_focus() && !cancel {
                                            commit = true;
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(if note.is_empty() {
                                                    "这一页暂无备注。"
                                                } else {
                                                    &note
                                                })
                                                .size(13.5)
                                                .color(palette_color(TEXT_WEAK)),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                            if !editing {
                                // Whole-box hit layer (the #406
                                // discipline): padding and blank
                                // space are live too, not just the
                                // text's layout rect.
                                let box_resp = ui.interact(
                                    frame.response.rect,
                                    ui.scope_id().with(("note_box_216", &vid, slot)),
                                    if editable {
                                        egui::Sense::click()
                                    } else {
                                        egui::Sense::hover()
                                    },
                                );
                                if editable {
                                    if box_resp.double_clicked() {
                                        open_editor = true;
                                    }
                                    let _ = box_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text("双击编辑备注");
                                } else {
                                    let _ = box_resp
                                        .on_hover_text("此版本讲稿数据不完整，备注只读。");
                                }
                            }
                        },
                    );
                }
                if cancel {
                    st.note_edit = None;
                } else if commit {
                    self.commit_normal_note(st);
                } else if open_editor {
                    st.note_edit = Some(note.clone());
                    st.note_edit_page = sel;
                    st.note_edit_focus = true;
                }
            });
        });
        if let Some(index) = goto {
            if st.note_edit.is_some() && st.note_edit_page != index {
                self.commit_normal_note(st);
            }
            st.selected_page = index;
        }
        if let Some(index) = dbl {
            self.open_normal_light(st, index);
        }
    }

    pub(super) fn showroom_page_thumbnail(
        &mut self,
        ui: &mut egui::Ui,
        page: &ShowroomPage,
        width: f32,
        selected: bool,
        alert: bool,
    ) -> egui::Response {
        self.thumb_response_alert(ui, &page.version_id, page.slot, width, selected, alert)
            .on_hover_text("单击选定，双击预览")
    }

    /// The standard page tile, captioned (user ruling
    /// 2026-12-04: the deck detail page wall's form is THE
    /// standard every thumbnails face converges on): the
    /// bare showroom_page_thumbnail at the given width —
    /// full column width, full 16:9 height, the selection
    /// outline in the tile's own outer band — over the
    /// 第 N 页 caption in this wall's form (11px,
    /// TEXT_FAINT). The deck page wall and its normal-view
    /// rail, the native 100 slot wall (seq_thumbs) and the
    /// in-unit thumbnails view (31.2) all draw their tiles
    /// through this one function; the hosts differ only in
    /// the pages they feed it (their SeqSrc-style data
    /// adapters), never in the tile. Returns the tile's
    /// response (the caption is not part of it).
    pub(super) fn page_tile_captioned(
        &mut self,
        ui: &mut egui::Ui,
        page: &ShowroomPage,
        width: f32,
        selected: bool,
        alert: bool,
        no: usize,
    ) -> egui::Response {
        let response = self.showroom_page_thumbnail(ui, page, width, selected, alert);
        ui.label(
            egui::RichText::new(craft_i18n::fmt(
                tr("第 {n} 页"),
                &[("n", &no.to_string())],
            ))
            .size(11.0)
            .color(palette_color(TEXT_FAINT)),
        );
        response
    }

    /// Open the deck's single-page preview as the ONE #406
    /// (user ruling 2026-12-01: the content-side light is
    /// the only #406; the showroom Preview frame retired).
    /// The deck's display pages (the working order while a
    /// reorder is in flight) become the light's sequence,
    /// and each page's full version payload is resolved with
    /// the same three-level discipline the show-opening
    /// path uses: the item's own resolved rows first, the
    /// cached source index next, a live fetch of the source
    /// index last. A page no level resolves keeps a minimal
    /// placeholder payload — the stage still renders it by
    /// (version id, slot) and its note shows the flattened
    /// text read-only: the #212 uncovered rule, not a gap.
    pub(super) fn open_deck_light(&mut self, index: usize) {
        let SrFrame::Deck(deck) = self.showroom.stack.top() else {
            return;
        };
        let item = deck.item.clone();
        let pages = deck_display_pages(deck);
        if pages.is_empty() {
            self.msg = "该稿件暂无可查看的页面".to_string();
            return;
        }
        let mut values = version_value_map(&item);
        let uncovered = |values: &std::collections::HashMap<String, Value>| {
            pages.iter().any(|p| !values.contains_key(&p.version_id))
        };
        if uncovered(&values) {
            if let Some(cached) = self.cached_index_detail(&s(&item, "id")) {
                for (vid, v) in version_value_map(&cached) {
                    values.entry(vid).or_insert(v);
                }
            }
        }
        if uncovered(&values) {
            let src = s(&item, "source_index_id");
            if !src.is_empty() {
                // Async P3: the supplementary read rides a
                // TM flight; the light builds in
                // `on_ctor_read_landed` (a failed read keeps
                // the sync `if let Ok` posture: build with
                // what is held).
                match self.remote_submit_get(
                    RemoteKind::DeckLightOpen,
                    &format!("deck-light:{src}"),
                    format!("/v1/indexes/{src}"),
                ) {
                    SubmitResult::Flight(tok) => {
                        self.ctor_ctx.insert(
                            tok,
                            CtorCtx::DeckLight {
                                item,
                                pages,
                                values,
                                index,
                            },
                        );
                    }
                    _ => self.finish_deck_light(item, pages, values, index),
                }
                return;
            }
        }
        self.finish_deck_light(item, pages, values, index);
    }

    /// open_deck_light's construction tail (the sync body
    /// after its supplementary read, verbatim).
    fn finish_deck_light(
        &mut self,
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    ) {
        let light_pages: Vec<LightPage> = pages
            .iter()
            .map(|p| LightPage {
                version: values
                    .get(&p.version_id)
                    .cloned()
                    .unwrap_or_else(|| json!({ "id": p.version_id })),
                slot: p.slot,
                note: p.note.clone(),
            })
            .collect();
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        let mut light = LightState {
            unit_id: String::new(),
            version: Value::Null,
            slot: 0,
            pages: light_pages,
            index: 0,
            ctx: LightCtx::Deck { item },
            bindings: Vec::new(),
            targets: Vec::new(),
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
            main_lang: None,
            cur_lang: String::new(),
            rail_press: None,
            module_sel: None,
            plus_pending: None,
            bind_cut: None,
            lang_menu_open: false,
            lang_input: String::new(),
        };
        light.sync_to(index);
        self.overlays.push(Overlay::Light(light));
    }

    /// The 104 rail's double-click door (user report
    /// 2026-12-01: the tiles carry the hover promise
    /// 「单击选定，双击预览」 and the deck wall honors it,
    /// but the rail only ever read the click — the
    /// double-click went nowhere). The construction
    /// follows the host's own paradigm, over the slot's
    /// page sequence as it stands — a rail reorder not
    /// yet folded back into the host is the order the
    /// user is looking at, and the landing page is the
    /// tile that was double-clicked:
    /// - a deck host builds the Deck light the wall's
    ///   open_deck_light builds: the whole sequence as
    ///   LightPages, each page's payload resolved with
    ///   the same three-level discipline, LightCtx::Deck
    ///   (paging writes the deck frame's selected page
    ///   back live, as from the wall);
    /// - an index / temporary-sequence host builds the
    ///   Plain light the sequence thumbnails (100) and
    ///   the 20.1 entry cards build: the clicked page's
    ///   version whole, from the held context, landing
    ///   on the page's own slot; a version the held
    ///   context does not cover reports instead of
    ///   opening a hollow light (the seq_thumbs rule).
    /// The light is an overlay, not a slot: while it
    /// stands, the normal slot body hosts it in the
    /// view's place, and closing it lands back on this
    /// view exactly as it was left.
    pub(super) fn open_normal_light(&mut self, st: &SrNormalState, index: usize) {
        let Some(page) = st.pages.get(index) else {
            return;
        };
        if st.home == Page::Showroom {
            let item = st.item.clone();
            let pages = &st.pages;
            let mut values = version_value_map(&item);
            let uncovered = |values: &std::collections::HashMap<String, Value>| {
                pages.iter().any(|p| !values.contains_key(&p.version_id))
            };
            if uncovered(&values) {
                if let Some(cached) = self.cached_index_detail(&s(&item, "id")) {
                    for (vid, v) in version_value_map(&cached) {
                        values.entry(vid).or_insert(v);
                    }
                }
            }
            if uncovered(&values) {
                let src = s(&item, "source_index_id");
                if !src.is_empty() {
                    // Async P3: the supplementary read rides
                    // a TM flight; the light builds in
                    // `on_ctor_read_landed` (a failed read
                    // keeps the sync `if let Ok` posture).
                    match self.remote_submit_get(
                        RemoteKind::NormalLightOpen,
                        &format!("normal-light:{src}"),
                        format!("/v1/indexes/{src}"),
                    ) {
                        SubmitResult::Flight(tok) => {
                            self.ctor_ctx.insert(
                                tok,
                                CtorCtx::NormalLight {
                                    item: item.clone(),
                                    pages: pages.clone(),
                                    values,
                                    index,
                                },
                            );
                        }
                        _ => self.finish_normal_deck_light(
                            item.clone(),
                            pages.clone(),
                            values,
                            index,
                        ),
                    }
                    return;
                }
            }
            self.finish_normal_deck_light(item, pages.clone(), values, index);
        } else {
            let ctx = self.held_ctx(&st.pages);
            let Some((unit_id, version)) = ctx.get(&page.version_id) else {
                self.msg = "该页的版本信息未就绪，无法打开预览".into();
                return;
            };
            let (unit_id, version) = (unit_id.clone(), version.clone());
            let slot = page.slot;
            let pages = light_pages_of(&version);
            // Plain lights carry their bind data from the
            // start (language module phase 1, PLAN §2.6): the
            // sidebar's language modules read it, and an empty
            // ride is what used to claim 暂无其他语言版本 here.
            let (bindings, targets, cur_lang) =
                self.light_bind_data(&unit_id, &s(&version, "id"));
            self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
            self.overlays.push(Overlay::Light(LightState {
                unit_id,
                version,
                slot,
                pages,
                index: slot,
                ctx: LightCtx::Plain,
                bindings,
                targets,
                target_index: 0,
                note_edit: None,
                note_edit_focus: false,
                note_mine: false,
                my_note: None,
                my_note_key: None,
                variants: None,
                variants_for: None,
                main_lang: None,
                cur_lang,
                rail_press: None,
                module_sel: None,
                plus_pending: None,
                bind_cut: None,
                lang_menu_open: false,
                lang_input: String::new(),
            }));
        }
    }

    /// open_normal_light's showroom-arm construction tail
    /// (the sync body after its supplementary read,
    /// verbatim).
    fn finish_normal_deck_light(
        &mut self,
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    ) {
            let light_pages: Vec<LightPage> = pages
                .iter()
                .map(|p| LightPage {
                    version: values
                        .get(&p.version_id)
                        .cloned()
                        .unwrap_or_else(|| json!({ "id": p.version_id })),
                    slot: p.slot,
                    note: p.note.clone(),
                })
                .collect();
            self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
            let mut light = LightState {
                unit_id: String::new(),
                version: Value::Null,
                slot: 0,
                pages: light_pages,
                index: 0,
                ctx: LightCtx::Deck { item },
                bindings: Vec::new(),
                targets: Vec::new(),
                target_index: 0,
                note_edit: None,
                note_edit_focus: false,
                note_mine: false,
                my_note: None,
                my_note_key: None,
                variants: None,
                variants_for: None,
                main_lang: None,
                cur_lang: String::new(),
                rail_press: None,
                module_sel: None,
                plus_pending: None,
                bind_cut: None,
                lang_menu_open: false,
                lang_input: String::new(),
            };
            light.sync_to(index);
            self.overlays.push(Overlay::Light(light));
    }

    /// Drill-align S6 (user ruling 2026-11-30): leaving the
    /// deck frame with an unsaved working reorder asks first —
    /// the PageEdit dirty-guard's shape (Overlay::Confirm,
    /// DiscardDeckReorder pops the frame). Never stacks a
    /// second prompt over one already open.
    pub(super) fn confirm_discard_deck_reorder(&mut self) {
        if self
            .overlays
            .iter()
            .any(|o| matches!(o, Overlay::Confirm(_)))
        {
            return;
        }
        self.overlays.push(Overlay::Confirm(ConfirmState {
            title: "放弃未保存的调序？".into(),
            body: "页面顺序已调整，但尚未另存为我的演示，离开将丢弃这次调序（稿件本身不受影响）。".into(),
            confirm_label: "放弃调序".into(),
            danger: true,
            action: ConfirmAction::DiscardDeckReorder,
        }));
    }

    pub(super) fn back_from_showroom_detail(&mut self) {
        if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
            self.showroom.stack.pop();
        }
    }


    /// The page-entity ids of a deck's display pages, in
    /// order — the duplicate guard's view of the working
    /// order. Version payloads resolve the way the deck
    /// light resolves them (the item's own rows first, the
    /// cached source index next); a page whose version
    /// payload cannot be had contributes "" and can never
    /// be part of a verified duplicate run.
    pub(crate) fn deck_pages_entity_ids(
        &mut self,
        item: &Value,
        pages: &[ShowroomPage],
    ) -> Vec<String> {
        let mut values = version_value_map(item);
        if pages.iter().any(|p| !values.contains_key(&p.version_id)) {
            if let Some(cached) = self.cached_index_detail(&s(item, "id")) {
                for (vid, v) in version_value_map(&cached) {
                    values.entry(vid).or_insert(v);
                }
            }
        }
        pages
            .iter()
            .map(|p| {
                values
                    .get(&p.version_id)
                    .and_then(|v| v.get("pages"))
                    .and_then(|a| a.as_array())
                    .and_then(|arr| arr.get(p.slot))
                    .map(|pg| s(pg, "id"))
                    .unwrap_or_default()
            })
            .collect()
    }

    /// N4 save-as (user ruling 2026-11-25): materialize the
    /// deck frame's working page order as a NEW item of the
    /// local library （本地演示） — "调整只动自己": the source
    /// item is never written, and the moment the working order
    /// clears, this frame's wall is back on the item's pinned
    /// order. The composition (personal index + locked entries
    /// + pins + showroom row, one transaction) lives in the
    /// local store; a deck whose content the local library does
    /// not hold (an organization deck whose versions live only
    /// on its server) fails there with the reason, and the
    /// working order survives the failure — the arrangement is
    /// not lost with the error message.
    pub(super) fn save_reordered_copy(&mut self, st: &mut DeckState) {
        let Some(order) = st.reorder.clone() else {
            return;
        };
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法另存为我的演示".into();
            return;
        };
        let title = s(&st.item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        // Canon-anchored deck (line SR1-d): the working
        // order is already in canonical addresses (canonical
        // version, group slot) — it materializes through the
        // canonical composition, never through the legacy
        // version map or the materialization gate below (the
        // gate's business is legacy byte materialization;
        // the canonical composition reads this library's own
        // entities and fails honestly when it does not hold
        // the deck's content).
        if showroom_is_canon(&st.item) {
            self.finish_canonical_reordered_copy(st, &local, &title, &order);
            return;
        }
        // Async P3: the materialization drives through the
        // TM pipeline; parked, the working order survives in
        // the frame (untouched) and the landing finishes
        // through `finish_reordered_copy_for`.
        let item_id = s(&st.item, "id");
        match self.org_mat_gate(&item_id) {
            MatGate::Ready(_) => {}
            MatGate::Failed(e) => {
                self.msg = format!("另存失败：{e}");
                return;
            }
            MatGate::Needed(it) => {
                match self.org_mat_submit(
                    &it,
                    MatCont::ReorderCopy { item_id: it.clone() },
                ) {
                    Ok(()) => return,
                    Err((_, e)) => {
                        self.msg = format!("另存失败：{e}");
                        return;
                    }
                }
            }
        }
        self.finish_reordered_copy(st, &local, &title, &order);
    }

    /// The reorder copy's finish (the sync seat's post-gate
    /// body, verbatim): the working order resolves through
    /// the version map onto the copy's versions and the
    /// generator builds the new local deck.
    fn finish_reordered_copy(
        &mut self,
        st: &mut DeckState,
        local: &std::sync::Arc<crate::local_store::LocalStore>,
        title: &str,
        order: &[ShowroomPage],
    ) {
        let pages: Vec<(String, usize)> = order
            .iter()
            .map(|p| {
                (
                    self.org_local_version(&p.version_id)
                        .unwrap_or_else(|| p.version_id.clone()),
                    p.slot,
                )
            })
            .collect();
        match local.save_reordered_showroom_copy(
            &format!("{title}（调序副本）"),
            &s(&st.item, "intro"),
            &pages,
        ) {
            Ok(copy) => {
                st.reorder = None;
                st.selected_page = None;
                st.page_press = None;
                st.page_drag = None;
                st.saved_copy = Some(copy);
                // The copy's faces — the 本地演示 rows and the
                // new index's cover/tags — are fed by
                // refresh_local, the only reader of
                // local_showroom; organization faces are not
                // touched (no refresh_all).
                self.refresh_local();
                self.msg = "已另存为我的演示，在演示厅「我的」· 本地演示".into();
            }
            Err(e) => self.msg = format!("另存失败：{e}"),
        }
    }

    /// The canonical reorder copy's finish (line SR1-d):
    /// the working order's (canonical version, slot)
    /// addresses resolve to their shared entities in the
    /// local library and the sequence becomes a new
    /// canonical local deck — references only, no entity is
    /// copied and no legacy row is written. The success
    /// mutations are the legacy finish's, verbatim.
    fn finish_canonical_reordered_copy(
        &mut self,
        st: &mut DeckState,
        local: &std::sync::Arc<crate::local_store::LocalStore>,
        title: &str,
        order: &[ShowroomPage],
    ) {
        // Per-version presented-language hints from the
        // item's canonical entries (the same payload the
        // wall presents); the composition falls back to a
        // version's single language group behind them.
        let hints: Vec<(String, String)> = showroom_canon_entries(&st.item)
            .iter()
            .filter_map(|e| {
                let version_id = s(e, "version_id");
                let language = s(e, "language");
                if version_id.is_empty() || language.is_empty() {
                    None
                } else {
                    Some((version_id, language))
                }
            })
            .collect();
        let pages: Vec<(String, usize)> = order
            .iter()
            .map(|p| (p.version_id.clone(), p.slot))
            .collect();
        match local.save_canonical_reordered_copy(
            &format!("{title}（调序副本）"),
            &s(&st.item, "intro"),
            &pages,
            &hints,
            &deck_own_lang(&st.item),
        ) {
            Ok(copy) => {
                st.reorder = None;
                st.selected_page = None;
                st.page_press = None;
                st.page_drag = None;
                st.saved_copy = Some(copy);
                self.refresh_local();
                self.msg = "已另存为我的演示，在演示厅「我的」· 本地演示".into();
            }
            Err(e) => self.msg = format!("另存失败：{e}"),
        }
    }

    /// A parked reorder copy's landing (async P3): finish
    /// against the deck frame that still holds the working
    /// order (re-found by item id). A frame that closed or
    /// discarded its order meanwhile supersedes the save.
    pub(super) fn finish_reordered_copy_for(&mut self, item_id: &str) {
        let Some(local) = self.local.clone() else {
            return;
        };
        // Extract first, mutate last: the finish needs
        // &mut self throughout, so the frame is re-found for
        // its success mutations after the save (the same
        // body finish_reordered_copy runs for a held frame).
        let found = self.showroom.stack.iter_mut().rev().find_map(|f| match f {
            SrFrame::Deck(d) if s(&d.item, "id") == item_id => {
                d.reorder.clone().map(|order| (d.item.clone(), order))
            }
            _ => None,
        });
        let Some((item, order)) = found else { return };
        let title = s(&item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        let pages: Vec<(String, usize)> = order
            .iter()
            .map(|p| {
                (
                    self.org_local_version(&p.version_id)
                        .unwrap_or_else(|| p.version_id.clone()),
                    p.slot,
                )
            })
            .collect();
        match local.save_reordered_showroom_copy(
            &format!("{title}（调序副本）"),
            &s(&item, "intro"),
            &pages,
        ) {
            Ok(copy) => {
                if let Some(st) =
                    self.showroom.stack.iter_mut().rev().find_map(|f| match f {
                        SrFrame::Deck(d) if s(&d.item, "id") == item_id => Some(d),
                        _ => None,
                    })
                {
                    st.reorder = None;
                    st.selected_page = None;
                    st.page_press = None;
                    st.page_drag = None;
                    st.saved_copy = Some(copy);
                }
                self.refresh_local();
                self.msg = "已另存为我的演示，在演示厅「我的」· 本地演示".into();
            }
            Err(e) => self.msg = format!("另存失败：{e}"),
        }
    }

    /// 保存到我的库 for the deck in the top toolbar (T1): the
    /// action is saving someone else's shared content into my
    /// library. When the deck reached me as an inbox share, the
    /// save IS accepting that share — the very op the inbox
    /// card's 保存到我的库 button calls. Otherwise (plaza, group
    /// space) the library endpoint creates the same entry under
    /// the showroom access gate. Either way the result is the
    /// library entry the header's saved state reads.
    pub(super) fn save_showroom_to_library(&mut self, item: &Value) {
        if !self.require_org_online("保存到我的库") {
            return;
        }
        let item_id = s(item, "id");
        if let Some(share) = self
            .inbox
            .iter()
            .find(|sh| s(sh, "item_kind") == "showroom" && s(sh, "item_id") == item_id)
            .cloned()
        {
            let sid = s(&share, "id");
            self.org_write_submit(
                OrgChannel::Rest,
                "POST",
                format!("/v1/shares/{sid}/accept"),
                Some(json!({})),
                OrgWriteCtx::new("library:save")
                    .plain("已保存到我的库")
                    .refresh(OrgRefresh::All)
                    .err_prefix("保存失败："),
            );
            return;
        }
        self.org_write_submit(
            OrgChannel::Rest,
            "POST",
            "/v1/library".to_string(),
            Some(json!({ "item_kind": "showroom", "item_id": item_id })),
            OrgWriteCtx::new("library:save")
                .plain("已保存到我的库")
                .refresh(OrgRefresh::All)
                .err_prefix("保存失败："),
        );
    }

    pub(super) fn showroom_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out, same pattern as content/index.
        // The deck view carries its own header (title + icon
        // actions); no "演示厅" heading above it (James 2026-11-15).
        // A deck switch parked by a rename that landed on a
        // materialized local copy (org-copy line, user ruling
        // 2026-12-02): the deck frame on top still shows the
        // server item — swap it for the copy's frame, so the
        // user is looking at the deck that now carries their
        // change. The server original stays untouched. A
        // request whose deck frame is gone dies here.
        if let Some(copy) = self.deck_switch_pending.take() {
            if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
                self.showroom.stack.pop();
                self.push_showroom_deck(&copy);
            }
        }
        // A view-page switch the deck bar parked while a view
        // frame was closing (deck_page_pending): it lands once
        // the deck frame is back on top — the closing frame's
        // own arm below folds its state back first, so this
        // runs at most a frame after the click. A request
        // whose deck is gone (or no longer on top) dies here.
        if let Some((item_id, page)) = &self.deck_page_pending {
            match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == *item_id => {
                    let page = *page;
                    self.deck_page_pending = None;
                    match page {
                        DeckView::Normal => self.open_showroom_normal(),
                        DeckView::Notes => self.open_deck_notes(),
                        DeckView::Thumbnails => {}
                    }
                }
                SrFrame::Deck(_) | SrFrame::Wall => {
                    self.deck_page_pending = None;
                }
                _ => {}
            }
        }
        if matches!(self.showroom.stack.top(), SrFrame::Wall) {
            self.showroom_wall(ui);
            return;
        }
        // #406 (user ruling 2026-12-01): the deck's
        // single-page preview is the content-side light,
        // hosted here the way the content / index bodies
        // host theirs. The deck frame stays on the stack
        // beneath the whole time, so closing the light lands
        // on the deck exactly as it was left — its selected
        // page kept live by the light's paging write-back,
        // no close-time fold.
        if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
            let light_pos = self.overlays.iter().rposition(|o| {
                matches!(o, Overlay::Light(l) if self.deck_light_matches(l))
            });
            if let Some(light_pos) = light_pos {
                let modal_above = light_pos + 1 < self.overlays.len();
                if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                    let next = ui
                        .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                        .inner;
                    if let Some(back) = next {
                        let at = light_pos.min(self.overlays.len());
                        self.overlays.insert(at, back);
                    }
                }
                return;
            }
        }
        // (The 普通视图 is the normal slot now, not a frame
        // over the deck — view slots phase 4. The workspace
        // dispatch renders the slot over this page, so this
        // body never runs under it.)
        // The 讲稿视图 is not a frame any more (view slots,
        // phase 2): the notes slot renders in workspace_ui
        // over whatever frame is current, and the deck frame
        // beneath stays exactly as it is while it is open.
        if let SrFrame::Deck(mut deck) = self.showroom.stack.replace_top(SrFrame::Wall) {
            self.showroom_deck(ui, &mut deck);
            if let Some(index) = deck.preview_request.take() {
                // #406 convergence (user ruling 2026-12-01):
                // the deck frame goes back first, then the
                // content-side light opens over it at the
                // requested page.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.open_deck_light(index);
            } else if let Some(page) = deck.page_request.take() {
                // A view-page switch from the title-row segctl:
                // the deck frame goes back first, then the
                // chosen page opens over it.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                match page {
                    DeckView::Normal => self.open_showroom_normal(),
                    DeckView::Notes => self.open_deck_notes(),
                    DeckView::Thumbnails => {}
                }
            } else if let Some(copy) = deck.jump_to.take() {
                // N4 「查看我的副本」 (S7, user ruling
                // 2026-11-30): the saved reorder copy's deck is
                // PUSHED over this frame, not swapped in — this
                // frame goes back first with its state intact,
                // and back / Esc pops the copy's deck to land
                // here again in one step.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.push_showroom_deck(&copy);
            } else if deck.closed && deck_reorder_changed(&deck) {
                // S6: this pop asks first too — no page sets the
                // closed flag today (drill-align D7), but the
                // guard belongs on every pop of a deck carrying
                // an unsaved reorder, not only the live one in
                // deckbar_back.
                deck.closed = false;
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.confirm_discard_deck_reorder();
            } else if deck.closed {
                self.showroom.stack.pop();
            } else {
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
            }
        }
    }

    /// sdInfo panel (T5): the four metadata fields of the
    /// user's definition — page count, version, submitter,
    /// visible scope — as a read-only overlay in the
    /// Confirm form (centered Window; closes
    /// via its X, the close button, or Esc, like its siblings).
    pub(super) fn deck_info_ui(&mut self, ui: &mut egui::Ui, st: DeckInfoState) -> Option<Overlay> {
        let mut open = true;
        let mut close = false;
        egui::Window::new(tr("演示稿信息"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui.label(
                    egui::RichText::new(&st.title)
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                egui::Grid::new("deck_info_grid")
                    .num_columns(2)
                    .spacing(egui::vec2(14.0, 5.0))
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("页数", &st.pages),
                            ("来源索引", &st.source_index),
                            ("发布版本", &st.version),
                            ("提交人", &st.submitter),
                            ("可见范围", &st.scope),
                        ] {
                            ui.label(
                                egui::RichText::new(tr(label))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.label(
                                egui::RichText::new(value.as_str())
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.end_row();
                        }
                    });
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default(ui, tr("关闭")).clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            return None;
        }
        Some(Overlay::DeckInfo(st))
    }

    /// Back-reference to the source index of a showroom item
    /// (unified content model, user ruling 2026-11-25): the
    /// showroom holds a published index, not a standalone
    /// product, and its surfaces name the index it came from.
    /// The index's name when the local index list knows it,
    /// else the id's short form; "—" for source-less items
    /// (hand-made assemblies).
    pub(super) fn deck_source_label(&self, item: &Value) -> String {
        let legacy_sid = s(item, "source_index_id");
        // Canon-anchored items (line SR1-b) name their
        // module index under the canonical anchor key; the
        // name lookup below covers the legacy list, so a
        // module index lands on the short-id form.
        let sid = if legacy_sid.is_empty() {
            s(item, "canon_index_id")
        } else {
            legacy_sid
        };
        if sid.is_empty() {
            return "—".to_string();
        }
        self.indexes
            .iter()
            .find(|x| s(x, "id") == sid)
            .map(|x| s(x, "name"))
            .unwrap_or_else(|| sid.chars().take(8).collect())
    }

    /// The published-commit label of a showroom item: the
    /// pinned commit's message when the open index detail
    /// holds the commit list (commits are labelled by message
    /// in this client), else the commit's short id. An item
    /// with no pinned commit follows its source index's
    /// current head, and the label says so.
    pub(super) fn deck_commit_label(&self, item: &Value) -> String {
        let legacy_cid = s(item, "commit_id");
        // Canon-anchored items (line SR1-b) freeze their
        // commit under the canonical anchor key.
        let cid = if legacy_cid.is_empty() {
            s(item, "canon_commit_id")
        } else {
            legacy_cid
        };
        if cid.is_empty() {
            return tr("跟随索引最新").to_string();
        }
        if let IndexFrame::Detail(d) = self.index.stack.top() {
            if d.index_id == s(item, "source_index_id") {
                if let Some(list) = d.commits.as_ref().and_then(|c| c["commits"].as_array()) {
                    if let Some(c) = list.iter().find(|c| s(c, "id") == cid) {
                        let msg = s(c, "message");
                        if !msg.is_empty() {
                            return msg;
                        }
                    }
                }
            }
        }
        let short: String = cid.chars().take(8).collect();
        craft_i18n::fmt(tr("提交 {id}"), &[("id", &short)])
    }

    /// sdInfo click: snapshot the target item's metadata and
    /// open the panel. Page count is the open deck's loaded
    /// page list — a plaza-selected deck has not been loaded
    /// and the item record carries no page count, so the field
    /// stays "—" rather than guessing. The panel also carries
    /// the back-reference to the published index (source index
    /// name + published commit, via the helpers above).
    pub(super) fn open_deck_info(&mut self, item: &Value, pages: Option<usize>) {
        let version = self.deck_commit_label(item);
        let submitter = s(item, "submitted_by");
        self.overlays.push(Overlay::DeckInfo(DeckInfoState {
            title: s(item, "title"),
            pages: pages.map(|n| n.to_string()).unwrap_or_else(|| "—".into()),
            source_index: self.deck_source_label(item),
            version,
            submitter: if submitter.is_empty() {
                "—".into()
            } else {
                submitter
            },
            scope: scope_label(&s(item, "scope")),
        }));
    }
}

/// Async P3: what a view-constructor supplementary-read
/// flight carries home — the construction inputs the sync
/// seats held on their stack while they read.
pub(super) enum CtorCtx {
    IndexNormal {
        index_id: String,
        branch: String,
        name: String,
        from: usize,
    },
    DeckLight {
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    },
    NormalLight {
        item: Value,
        pages: Vec<ShowroomPage>,
        values: std::collections::HashMap<String, Value>,
        index: usize,
    },
}

impl App {
    /// The view constructors' supplementary-read landing
    /// (async P3): run each constructor's construction with
    /// the landed payload. The light constructors keep the
    /// sync `if let Ok` posture — a failed read builds with
    /// what is held.
    pub(super) fn on_ctor_read_landed(
        &mut self,
        ev: RemoteEvent,
        ctx: Option<CtorCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        match ctx {
            CtorCtx::IndexNormal {
                index_id,
                branch,
                name,
                from,
            } => match ev.outcome {
                Ok(detail) => {
                    if let Some(st) = self.finish_index_normal(
                        detail,
                        false,
                        &index_id,
                        &branch,
                        &name,
                        from,
                    ) {
                        self.install_normal_slot(st);
                    }
                }
                Err(f) => {
                    self.msg = format!("打开索引失败：{}", f.into_string());
                }
            },
            CtorCtx::DeckLight {
                item,
                pages,
                mut values,
                index,
            } => {
                if let Ok(fresh) = ev.outcome {
                    for (vid, v) in version_value_map(&fresh) {
                        values.entry(vid).or_insert(v);
                    }
                }
                self.finish_deck_light(item, pages, values, index);
            }
            CtorCtx::NormalLight {
                item,
                pages,
                mut values,
                index,
            } => {
                if let Ok(fresh) = ev.outcome {
                    for (vid, v) in version_value_map(&fresh) {
                        values.entry(vid).or_insert(v);
                    }
                }
                self.finish_normal_deck_light(item, pages, values, index);
            }
        }
    }
}

#[cfg(test)]
mod canon_presentation_tests {
    use super::*;

    fn canon_item() -> Value {
        json!({
            "id": "shr-1",
            "title": "演示",
            "canon_index_id": "midx-1",
            "canon_commit_id": "mc-1",
            "canon_entries": [
                {"version_id": "mv-1", "language": "en", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}"},
                {"version_id": "mv-2", "language": "en", "policy_json": "{\"mode\":\"locked\"}", "entry_json": "{}"}
            ]
        })
    }

    #[test]
    fn canon_items_present_through_canon_entries() {
        let item = canon_item();
        assert!(showroom_is_canon(&item));
        assert_eq!(showroom_canon_entries(&item).len(), 2);
        // The list payload carries entries, not pages: no
        // page count is presented rather than a fabricated
        // zero.
        assert_eq!(showroom_card_pages(&item), None);
        // The deck's own language is the first canonical
        // entry's landed language.
        assert_eq!(deck_own_lang(&item), "en");
    }

    #[test]
    fn canon_items_build_no_legacy_resolve_items() {
        let item = canon_item();
        // The legacy switch's input builder reads
        // resolved_entries only: a canon item yields no
        // resolve items at all, so a fall-through to the
        // legacy probe could only ever report an empty
        // language set. The canon branch in
        // probe_deck_lang (line SR1-e) is what gives the
        // deck its real languages — this pins the
        // structural fact the branch stands on.
        let (items, spans) = deck_lang_src(&item, &[]).expect("empty pages reproduce");
        assert!(items.is_empty());
        assert!(spans.is_empty());
    }

    #[test]
    fn legacy_items_present_exactly_as_before() {
        let legacy = json!({
            "id": "shr-2",
            "resolved_entries": [
                {"entry": {}, "resolved": {"id": "v-1", "page_count": 3, "pages": [{}, {}, {}], "scripts": []}}
            ]
        });
        assert!(!showroom_is_canon(&legacy));
        assert!(showroom_canon_entries(&legacy).is_empty());
        assert_eq!(showroom_card_pages(&legacy), Some(3));
        assert_eq!(showroom_pages(&legacy).len(), 3);
    }
}
