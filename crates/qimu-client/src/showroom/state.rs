//! Split from the parent file (converge batch 5, pure move).

use super::*;

/// sdInfo (bottom bar, T5 ruling 2026-11-24): a read-only
/// metadata snapshot of one showroom item, computed at click
/// time and rendered as an overlay. Display strings are
/// prebuilt; a field the item does not carry arrives as
/// "—", never invented.
pub(crate) struct DeckInfoState {
    pub(crate) title: String,
    pub(crate) pages: String,
    pub(crate) source_index: String,
    /// The canonical arm's rows (line XT-7, gap G11): the
    /// entry composition and landed languages of the item's
    /// presentation object, present only when the item
    /// resolved through the canonical channel (line VP).
    pub(crate) entries: Option<String>,
    pub(crate) languages: Option<String>,
    pub(crate) version: String,
    pub(crate) submitter: String,
    pub(crate) scope: String,
}

/// sdInfo's module sibling (line XT-7, gap G11): a read-only
/// metadata snapshot of one canonical module, computed at
/// click time from the module's canonical snapshot and
/// rendered as an overlay in the deck panel's form. The
/// bottom bar's info seat on the #30 wall and the #31 frame
/// had no target at all — a module is a local object, so its
/// facts come from the library's own canonical reads, and a
/// field the snapshot does not carry arrives as "—".
pub(crate) struct ModuleInfoState {
    pub(crate) name: String,
    pub(crate) folder: String,
    pub(crate) versions: String,
    pub(crate) latest: String,
    pub(crate) languages: String,
    pub(crate) pages: String,
}

/// Showroom page state (drill retrofit): zone + folder filter
/// are page-level; the deck is a frame. The live/pending lists
/// stay App-level data caches, like units/indexes.
/// One picked node of the org zone's structure tree
/// (user ruling 2026-12-07 00:15): a department of the
/// server org structure, or one of my custom groups.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum OrgTreeSel {
    Dept(String),
    Group(String),
}

pub(crate) struct ShowroomState {
    pub(crate) cover_picker: Option<(String,Vec<(String,String,String,usize)>)>,
    pub(crate) covers: std::collections::HashMap<String,Option<egui::TextureHandle>>,
    pub(crate) cover_pages: std::collections::HashMap<String,(String,usize,String)>,
    pub(crate) missing_release: Option<(String,Vec<(usize,String,String,bool)>)>,
    pub(crate) zone: String, // all | org | library | inbox | groups
    /// One-shot landing correction for the org zone (org
    /// slice convergence, 2026-12-04): the state is born on
    /// the org wall, but a client with no organisation
    /// presence at all (no saved connection, no session, no
    /// org list) lands on the library wall instead — the
    /// local layer is that client's whole product. Runs
    /// once, on the first wall render; an explicit pick of
    /// the org zone afterwards is never overridden.
    pub(crate) org_landing_done: bool,
    pub(crate) folder: Option<String>,
    /// The org zone tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): set by a double-click on a
    /// showroom-scope folder row, cleared by any plain
    /// click (and by the sidebar's scope / group picks,
    /// which clear `folder` the same way). While it is
    /// Some, the org wall shows the anchor's subtree in
    /// the folder presentation; `folder` above stays the
    /// plain selection in both states.
    pub(crate) folder_anchor: Option<String>,
    /// One-shot scroll intent for the org wall's grouped
    /// presentation (the unified landing, user ruling
    /// 2026-12-05): registered by a plain click on the org
    /// tree, from any depth. The shared slot shape —
    /// Some(None) = the wall's top, Some(Some(id)) = that
    /// folder's group. Spent by plaza_wall_body_face, the
    /// one render both org grouped presentations share.
    pub(crate) folder_scroll: Option<Option<String>>,
    /// One-shot scroll intent for the library wall (the
    /// unified landing, user ruling 2026-12-05): a plain
    /// click on the library tree lands on that folder's
    /// section of the local decks — the wall sections by
    /// library folder since 2026-12-13, so the slot takes
    /// the shared shape (Some(None) = the wall's top,
    /// Some(Some(id)) = that folder's section, "" = the
    /// folder-less 未分类 section). Spent by library_view
    /// on the section's header.
    pub(crate) library_scroll: Option<Option<String>>,
    /// Selected folder of the library scope's tree (rendered in
    /// the 我的 zone below its fixed view rows; folderfix
    /// 2026-11-30 — the tree is the scope's only listing
    /// surface). Mostly tree state: library entries carry no
    /// folder assignment the wall could filter by — the one
    /// exception is the local decks （本地演示）, which carry a
    /// client-side filing (App::library_folder_of) the wall
    /// honors under a selected folder (move-to-folder, user
    /// ruling 2026-12-02).
    pub(crate) library_folder: Option<String>,
    /// The library tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): while it is Some, the
    /// library wall's local-decks group narrows to the
    /// anchor's subtree; the plain selection above no
    /// longer narrows anything by itself.
    pub(crate) library_anchor: Option<String>,
    /// Same, for the inbox scope's tree in the 分享 zone.
    pub(crate) inbox_folder: Option<String>,
    /// The inbox tree's filter anchor (dual-state tree,
    /// user ruling 2026-12-04): while it is Some, the
    /// inbox wall narrows to the anchor's subtree.
    pub(crate) inbox_anchor: Option<String>,
    pub(crate) share_source: usize,
    /// The org zone's sidebar scope filter (org slice
    /// convergence, 2026-12-04; the field keeps its name —
    /// it is the same seat the retired 全部 zone's filter
    /// sat in): 0 = the whole derived visible set, 1 =
    /// 全组织面 only, 2 = 部门面 only. The sidebar rows
    /// that set it were deleted (user ruling 2026-12-06
    /// 23:54), so it stands at 0 — the field and its seats
    /// stay as the org wall's own filter seam. A pure
    /// presentation filter over the org wall — the zone
    /// itself stays "org".
    pub(crate) all_filter: usize,
    /// The org zone's sidebar search text (title match).
    pub(crate) all_search: String,
    /// The restored 全部 zone's sidebar source filter
    /// (user ruling 2026-12-04 restoring the zone the
    /// same day's convergence retired): 0 = the whole
    /// merged set, 1 = 组织 only (named 公共 until the
    /// 2026-12-06 23:53 rename), 2 = 我的 only, 3 = 分享
    /// only, 4 = 群组 only. The org zone
    /// took over all_filter / all_search at the
    /// convergence, so the 全部 zone carries its own
    /// pair rather than fight over the org seats. A pure
    /// presentation filter over the merged wall — the
    /// zone itself stays "all".
    pub(crate) uni_filter: usize,
    /// The 全部 zone's sidebar search text (title match).
    pub(crate) uni_search: String,
    /// The toolbar search's term on this page (line XW,
    /// user ruling 2026-12-07 09:21): the toolbar run on
    /// the showroom wall leaves its term here and every
    /// zone's wall narrows its items by title in place —
    /// the one search state all five zones share, beside
    /// the two sidebar searches above (which keep their
    /// own seats). An empty term is the full wall
    /// (clearing the term is the search's exit).
    pub(crate) wall_search: String,
    /// The 分享 (inbox) zone's 待保存 filter (user ruling
    /// 2026-11-30): when on, the inbox wall shows only the
    /// shares not yet saved into my library — the list the
    /// sidebar's 待保存 · N button counts. Toggled by that
    /// button; reset on every zone switch.
    pub(crate) inbox_unsaved_only: bool,
    /// In-progress long-press drag of an inbox wall card
    /// toward the sidebar folder tree (move-to-folder, user
    /// ruling 2026-12-02): created by the shared card fn in
    /// the inbox zone, run by showroom_wall's housekeeping;
    /// the inbox scope's folder tree consumes the drop and
    /// retires it. The filing it feeds is the client-side
    /// inbox assignment map (App::inbox_folder_of), which the
    /// inbox wall honors under a selected folder.
    pub(crate) inbox_press: Option<InboxPress>,
    pub(crate) group_id: Option<String>,
    /// The org zone's structure-tree filter (user ruling
    /// 2026-12-07 00:15): the org sidebar's organisation
    /// tree — departments by their parent hierarchy, the
    /// custom groups under their own branch, 全部 as the
    /// always-standing root — filters the org wall by the
    /// picked node. None is the root （全部， the whole
    /// merged set). Replaces the retired hardcoded scope
    /// rows at the same sidebar seat.
    pub(crate) org_tree_sel: Option<OrgTreeSel>,
    /// Collapsed nodes of the org structure tree, by node
    /// key (a department id, or "#groups" for the groups
    /// branch): the folder tree's collapse discipline —
    /// a collapsed node's subtree rows are not built.
    pub(crate) org_tree_closed: std::collections::HashSet<String>,
    pub(crate) selected_card: Option<String>,
    /// Ctrl/⌘-click multi-selection, in click order, over
    /// the same id space as `selected_card` (the shared
    /// selection model, user ruling 2026-11-30). The
    /// effective set is `multi` when non-empty, else the
    /// anchor as a one-card set (see `targets`).
    pub(crate) multi: Vec<String>,
    /// Full card rects of the current frame's wall render
    /// (every card the wall built, selectable or not),
    /// rebuilt by every showroom_wall render: the
    /// blank-click hit test reads them.
    pub(crate) frame_rects: Vec<egui::Rect>,
    /// In-progress long-press drag of a wall card toward the
    /// sidebar folder tree (move-to-folder, user ruling
    /// 2026-12-02): created by the plaza / local card fns,
    /// run by showroom_wall's housekeeping; the folder tree
    /// consumes the drop and retires it.
    pub(crate) deck_press: Option<DeckPress>,
    /// In-progress long-press drag of a card on the merged
    /// org wall (#10), toward an in-wall reorder (user
    /// ruling 2026-12-02: #30's complete drag, wired to #10
    /// as well): created by the org wall's card fns in the
    /// wall's merged mode, run by showroom_wall's
    /// housekeeping, and resolved against `order_rects`
    /// after the wall renders — the content wall's press
    /// discipline, one wall over.
    pub(crate) order_press: Option<DeckOrderPress>,
    /// (selection id, outer rect) of every card the merged
    /// org wall built this frame, in display order: the
    /// reorder resolve's geometry, the way the content
    /// wall's card_rects serve its own resolve. Rebuilt by
    /// every showroom_wall render beside `frame_rects`.
    pub(crate) order_rects: Vec<(String, egui::Rect)>,
    pub(crate) stack: NavStack<SrFrame>,
}

impl Default for ShowroomState {
    fn default() -> Self {
        Self {
            zone: std::env::var("QIMU_ZONE").unwrap_or_else(|_| "org".into()),
            org_landing_done: false,
            folder: None,
            folder_anchor: None,
            folder_scroll: None,
            library_scroll: None,
            library_folder: None,
            library_anchor: None,
            inbox_folder: None,
            inbox_anchor: None,
            share_source: 0,
            all_filter: 0,
            all_search: String::new(),
            uni_filter: 0,
            uni_search: String::new(),
            wall_search: String::new(),
            inbox_unsaved_only: false,
            inbox_press: None,
            group_id: None,
            org_tree_sel: None,
            org_tree_closed: std::collections::HashSet::new(),
            cover_picker:None,covers:Default::default(),cover_pages:Default::default(),
            missing_release:None,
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
    pub(crate) fn targets(&self) -> Vec<String> {
        match self.stack.top() {
            SrFrame::History(page) => page.selected.iter().cloned().collect(),
            SrFrame::Wall => effective_selection(&self.selected_card, &self.multi),
            SrFrame::Deck(_) => Vec::new(),
        }
    }

    pub(crate) fn active_card(&self) -> Option<&str> {
        match self.stack.top() {
            SrFrame::History(page) => page.selected.as_deref(),
            SrFrame::Wall => self.selected_card.as_deref(),
            SrFrame::Deck(_) => None,
        }
    }

    pub(crate) fn release_page(&self) -> Option<&ReleaseBrowser> {
        self.stack.frames.iter().rev().find_map(|frame| match frame {
            SrFrame::History(page) => Some(page),
            _ => None,
        })
    }

    /// One card click under the shared selection model.
    pub(crate) fn select_click(&mut self, order: &[String], id: &str, mods: egui::Modifiers) {
        apply_wall_select(&mut self.selected_card, &mut self.multi, order, id, mods);
    }
}

/// One frame of the showroom drill stack (design §4).
pub(crate) enum SrFrame {
    Wall,
    History(ReleaseBrowser),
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
pub(crate) struct PresentNoteTrack {
    pub(crate) mine: bool,
    pub(crate) my_note: Option<String>,
}

/// One canonical page's save base in the 备注视图 (line UB,
/// gap G-U2): a canonical row's note is its page ENTITY's
/// notes_text, written back per entity through the unified
/// page channel (PUT /v1/module-pages/{id}) — the write
/// carries the page's standing meta alongside the notes
/// (the #31 canonical editor's own save shape), and the
/// store's notes write runs the fingerprint-refresh chain
/// (line N1), so a notes edit never leaves a stale
/// fingerprint behind. Keyed in SrPresentState by page
/// identity (version id + slot), like the note tracks.
#[derive(Clone)]
pub(crate) struct CanonNoteRef {
    pub(crate) page_id: String,
    /// This position's page-reference id (retire batch 5):
    /// the handle reference-addressed operations spend —
    /// the toolbar's split-out seat builds the new module
    /// from the #105 current page's reference. Empty only
    /// where a construction source carried none.
    pub(crate) reference_id: String,
    pub(crate) content_hash: String,
    pub(crate) title: String,
    pub(crate) description: String,
}

/// What hosts one opening of the 备注视图 (view slots,
/// phase 2): the view itself — rows, note boxes, dual
/// tracks, the scripts save — is one implementation for
/// every host; the host only decides what a close folds
/// back into and whether the header's title carries the
/// deck rename channel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotesHost {
    /// A showroom deck: the item is the deck item (its
    /// header is the std_title, rename included), and a
    /// close folds the saved scripts and any row reorder
    /// back into the deck frame it covered
    /// (sync_present_notes, identity-checked).
    Deck,
    /// A temporary page sequence or a single version (a
    /// wall selection): saves go straight to the store
    /// through the scripts PUT; there is no host state to
    /// fold back into.
    Plain,
}

pub(crate) struct SrPresentState {
    pub(crate) item: Value,
    pub(crate) pages: Vec<ShowroomPage>,
    /// Per-page slide titles (captions under the rendered slide;
    /// empty when the resolving payload carried none).
    pub(crate) titles: Vec<String>,
    /// Full scripts arrays per resolved version id — the
    /// excerpted pages alone never reconstruct a partial
    /// array. A
    /// page whose version is absent here renders its script
    /// read-only: reconstructing a partial array could blank
    /// scripts at slots this view never loaded.
    pub(crate) scripts: std::collections::HashMap<String, Vec<String>>,
    /// Per-page edit buffers, seeded from the pages' scripts;
    /// a buffer commits on focus loss （就地保存， prototype
    /// presentCommit) through the same scripts path the unit
    /// detail uses — saving never bumps a version. Since the
    /// notes convergence (user ruling 2026-11-30) a buffer is
    /// live only while its row's editor is open (`editing`);
    /// opening an editor seeds the buffer from the row's shown
    /// text (its track's), exactly the #406 note box's
    /// discipline.
    pub(crate) edits: Vec<String>,
    /// The row whose note editor is open, if any (the #406 /
    /// #216 two-state discipline merged into #212, user
    /// ruling 2026-11-30): every other row renders its note
    /// as display text, and a double-click on its box opens
    /// the editor. Opening one row's editor first commits
    /// the row being edited, the #216 page-switch rule.
    pub(crate) editing: Option<usize>,
    /// One-shot focus request for the freshly opened editor
    /// (the #406 note_edit_focus pattern).
    pub(crate) edit_focus: bool,
    /// The row whose last official-track commit did not file
    /// (a failed save): its buffer in `edits` is unsaved text
    /// that re-opening the editor must keep, not re-seed —
    /// the failure-retention discipline, recorded explicitly
    /// so a track flip can never re-file one track's text
    /// into the other.
    pub(crate) edit_failed: Option<usize>,
    /// Dual-track note state per page identity (org mode):
    /// lazily loaded from the local KV on first render of a
    /// row, keyed by (version id, slot) — never by row
    /// position, so reorders cannot misfile a personal note.
    pub(crate) note_tracks:
        std::collections::HashMap<(String, usize), PresentNoteTrack>,
    /// Canonical rows' save base (line UB, gap G-U2): the
    /// page entity behind each canonical row of this
    /// opening. A row present here saves through the
    /// canonical notes channel (its page entity's
    /// notes_text); a row absent here saves through the
    /// legacy scripts array in `scripts` — the two channels
    /// never mix for one row, and legacy openings leave
    /// this map empty.
    pub(crate) canon_notes:
        std::collections::HashMap<(String, usize), CanonNoteRef>,
    /// Row drag reorder (user ruling 2026-11-30: the #211
    /// wall's long-press drag, merged into #212 alongside
    /// the 前移/后移 buttons): the candidate press on a row's
    /// slide (slot + the shared gate) and the row being
    /// dragged once the gate arms — SrNormalState's rail
    /// drag fields, same discipline.
    pub(crate) page_press: Option<PagePress>,
    pub(crate) page_drag: Option<usize>,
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
    pub(crate) order_locked: bool,
    /// 讲稿栏开关 (prototype 讲稿：开/关）: off hides the note
    /// column and the slides take the full row width.
    pub(crate) script_on: bool,
    /// The prototype toasts 已就地保存这一页。 exactly once per
    /// opening (presentState.edited); later saves stay silent.
    pub(crate) saved_once: bool,
    /// The page this opening belongs to (view slots, phase
    /// 2): the notes view is an App-level slot now, not a
    /// showroom stack frame — it renders only while its home
    /// page is current, and its badge and lit bar button
    /// scope to that page, the seq_thumbs home discipline.
    pub(crate) home: Page,
    /// What hosts this opening: the fold-back a close
    /// performs and the header's form follow it — see
    /// NotesHost.
    pub(crate) host: NotesHost,
    /// The opening's title for the header and the badge:
    /// the deck title for the deck host (whose header
    /// renders the item itself through std_title; this
    /// field mirrors it at build time), the index name,
    /// the sequence title or the block title for the other
    /// hosts, whose headers render this text in the
    /// std_title form.
    pub(crate) title: String,
    /// The opening's identity (deck / index / version /
    /// sequence key): re-opening the same object is a no-op
    /// that keeps the live view — and its open editor —
    /// exactly as it is, and the render's scroll identity
    /// salts on it.
    pub(crate) view_key: String,
    /// The host index's id / branch (Index host only; empty
    /// otherwise): the projection (view ruling 2026-12-04)
    /// matches the open detail frame on this pair.
    pub(crate) index_id: String,
    pub(crate) branch: String,
    /// A view-local working order (page identities) left by
    /// an in-view row reorder: a notes view's order folds
    /// into its host only at close (sync_present_notes /
    /// the index script fold), so until then the order
    /// rides here and re-applies over each fresh per-frame
    /// derivation.
    pub(crate) view_order: Option<Vec<(String, usize)>>,
    /// The canonical host behind a Plain opening, when
    /// one stands (see CanonViewHost): a language
    /// preference change re-derives the rows from it
    /// whole. None for a deck host (its projection
    /// re-derives per frame) and for a true temporary
    /// sequence.
    pub(crate) canon_host: Option<CanonViewHost>,
}

/// 演示 deck 帧状态：条目本体 + 已解析的来源索引（可空：个人
/// 组装或加载失败时逐页列表不可用，与旧 sr_deck=None 同义）。
pub(crate) struct DeckState {
    pub(crate) item: Value,
    pub(crate) pages: Vec<ShowroomPage>,
    /// The page titles riding beside `pages` (line WK):
    /// backfilled wherever the frame's pages land — the
    /// item's own titles on the legacy road, the canonical
    /// presentation rows' titles on the canon road — so a
    /// page press's drag ghost can wear its page's title
    /// without re-reading the legacy `resolved_entries`
    /// (canon decks carry none, and their ghosts used to
    /// ride empty).
    pub(crate) titles: Vec<String>,
    pub(crate) selected_page: Option<usize>,
    /// A view-page switch chosen in the title-row segctl
    /// （普通视图 / 讲稿）: the dispatcher opens that page over
    /// this frame once the render is done (the preview_request
    /// pattern — the frame is taken out of the stack while it
    /// renders, so the push must wait). Since the 2026-11-30
    /// ruling (a page number belongs to the view) the switches
    /// are page changes; the deck frame itself is only the
    /// thumbnails page (#211) and stores no view mode.
    pub(crate) page_request: Option<DeckView>,
    /// The 普通视图 page's rail width as last left on this
    /// deck (the prototype's dnRailW memory, scoped to the
    /// deck's opening): the normal page seeds from it and
    /// folds its final width back on close.
    pub(crate) normal_rail_w: f32,
    /// The 普通视图 page's notes-box height as last left on
    /// this deck: the same memory discipline as normal_rail_w
    /// (seeded at open, folded back on close, scoped to the
    /// deck's opening — never persisted to disk).
    pub(crate) normal_notes_h: f32,
    /// A single-page preview open chosen on the page wall
    /// (a card double-click): the dispatcher opens the #406
    /// light at this sequence position once the render is
    /// done (the page_request pattern — the frame is taken
    /// out of the stack while it renders, so the open must
    /// wait). Since the 2026-12-01 convergence the target
    /// is the content-side light, not a frame of this stack.
    pub(crate) preview_request: Option<usize>,
    /// A paste chosen from a page card's menu / seam menu
    /// (old-tail T1): the landing anchor (activated card /
    /// located seam) is already registered on the target
    /// manager; the dispatcher runs the internal paste
    /// dispatch once this frame is back on the stack (the
    /// preview_request pattern — during render the frame
    /// is taken out, so the paste execution, which reads
    /// the deck frame off the stack, must wait).
    pub(crate) paste_request: bool,
    /// Set by the detail breadcrumb; the dispatcher pops the frame.
    pub(crate) closed: bool,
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
    pub(crate) reorder: Option<Vec<ShowroomPage>>,
    /// The copy saved by the last successful save-as on this
    /// frame (list_local_showroom shape), kept so the top toolbar
    /// can offer a jump into it; a fresh adjustment clears
    /// it (the note belongs to the previous arrangement).
    pub(crate) saved_copy: Option<Value>,
    /// Page-card drag state on the thumbnails wall: the
    /// candidate press (display index + long-press gate) and,
    /// in `page_drag`, the index being dragged once the gate
    /// arms. Managed from raw pointer input like the sidebar
    /// folder drag, and — since the 2026-11-30 convergence
    /// ruling — through the SAME LongPressGate: a page card
    /// arms its drag on the shared rest, not on movement. (The
    /// prototype arms on movement; the trigger rhythm is a
    /// declared difference — the drop semantics are unchanged.)
    pub(crate) page_press: Option<PagePress>,
    /// The display index being dragged once the press arms.
    pub(crate) page_drag: Option<usize>,
    /// 「查看我的副本」: the saved copy whose deck opens OVER
    /// this frame (S7, user ruling 2026-11-30: push, not
    /// replace — back pops one step to this frame, with its
    /// state intact). Set by the reorder bar; consumed by the
    /// showroom dispatcher after this frame's render (the frame
    /// is taken out of the stack while it renders, so opening
    /// the copy's deck must wait until it is put back).
    pub(crate) jump_to: Option<Value>,
    /// A version-number click on the detail title row:
    /// the show whose release history opens once this
    /// frame is back on the stack (the page_request
    /// pattern — during render the frame is taken out, so
    /// opening the history, which pops to the wall, must
    /// wait). The dispatcher checks the unsaved reorder
    /// at that point: dirty asks the discard prompt
    /// first, clean opens directly.
    pub(crate) history_request: Option<String>,
    /// 整份语言切换 (lang-switch line C, user rulings
    /// 2026-12-03 14:19 / 14:32 / 14:41): this deck viewed in
    /// a counterpart language. A VIEW state only — the item
    /// payload, its publish pins and the store are never
    /// written; closing the frame forgets the switch (no
    /// memory across openings). While `view_lang` is set the
    /// detail page is read-only (its write actions grey out)
    /// and `pages` holds the switched sequence;
    /// `canon_entries_orig` keeps the pre-switch
    /// entries verbatim for the switch back.
    pub(crate) view_lang: Option<String>,
    pub(crate) lang_spans: Vec<(usize, usize)>,
    /// The open-time probe's available languages (codes in
    /// discovery order; the toolbar sorts them by the global
    /// priority list). None = the probe itself went
    /// unanswered (the deck's pages are not in this library —
    /// an organization deck): the Swap slot renders disabled.
    pub(crate) lang_avail: Option<Vec<String>>,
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
    /// not-in-this-library wording.
    pub(crate) lang_canon: bool,
    /// A canon deck's own language, captured by the probe
    /// from the pre-switch presentation: once a switch
    /// replaces the frame's `canon_entries`, the item no
    /// longer reports it, but the toolbar's way-back row
    /// still names it.
    pub(crate) lang_own: Option<String>,
    /// A canon deck's pre-switch `canon_entries`, kept
    /// verbatim for the switch back: clearing the switch
    /// restores exactly what the open presented, never a
    /// re-resolution.
    pub(crate) canon_entries_orig: Option<Vec<Value>>,
    /// Preference auto-presentation (user ruling
    /// 2026-12-04): the open-time default has fired for
    /// this deck frame — the probe landing applies the
    /// global preference language at most once per open.
    /// A manual switch back promotes the deck's own
    /// language in the same pick, so it never re-fires
    /// against the user.
    pub(crate) lang_auto_pref: bool,
    /// Per-entry kept-original flags under the current
    /// switch (parallel to lang_spans): true where the entry
    /// stayed in its original language because no usable
    /// counterpart exists (missing) — the wall marks those
    /// pages 缺译. `lang_scattered` is the
    /// subset whose pages DO have counterparts, just not
    /// co-located in one version （对偶散居）.
    pub(crate) lang_kept: Vec<bool>,
    pub(crate) lang_scattered: Vec<bool>,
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
pub(crate) enum NormalSrc {
    Deck,
    Pages,
}

pub(crate) struct SrNormalState {
    pub(crate) item: Value,
    /// The host this opening projects from (see NormalSrc).
    pub(crate) src: NormalSrc,
    /// The host index's id / branch (Index source only;
    /// empty otherwise): the projection matches the open
    /// detail frame on this pair.
    pub(crate) index_id: String,
    pub(crate) branch: String,
    /// A view-local working order (page identities) left by
    /// a rail reorder on an Index / Pages source: the host
    /// never absorbs a normal view's order for those hosts
    /// (the close-out folds order only into a deck frame),
    /// so the order rides here and re-applies over each
    /// fresh derivation until the view closes. A deck
    /// source never sets this — its moves write through to
    /// the deck frame's own working order at drop time.
    pub(crate) view_order: Option<Vec<(String, usize)>>,
    /// The page this view was opened from (view slots
    /// phase 4): the slot renders only while this page is
    /// the current page — the seq_thumbs home discipline.
    /// Showroom for a deck's own view, Index for an index's,
    /// the opening page for a temporary sequence's.
    pub(crate) home: Page,
    pub(crate) pages: Vec<ShowroomPage>,
    pub(crate) selected_page: usize,
    pub(crate) rail_w: f32,
    /// The notes box's height on this page (its top edge is a
    /// drag divider); seeded from / folded back to the deck
    /// frame's normal_notes_h, the rail width's discipline.
    pub(crate) notes_h: f32,
    /// The note save base (full per-version scripts arrays),
    /// built exactly like the 讲稿视图's (build_deck_notes):
    /// a page is editable only when its version is covered
    /// here — PUTting a partial array would blank scripts at
    /// slots this page never loaded.
    pub(crate) scripts: std::collections::HashMap<String, Vec<String>>,
    /// Canonical rows' save base (line VY): the page entity
    /// behind each canonical row of this opening, read off
    /// the deck's presentation object — SrPresentState's
    /// `canon_notes` twin. A row present here saves through
    /// the canonical notes channel (its page entity's
    /// notes_text); a row absent here saves through the
    /// legacy scripts array in `scripts` — the two channels
    /// never mix for one row, and legacy openings leave
    /// this map empty.
    pub(crate) canon_notes:
        std::collections::HashMap<(String, usize), CanonNoteRef>,
    /// The open note editor's buffer (the #406 note box's
    /// shape): Some while the box is in edit mode, committed
    /// on focus loss / page switch / close, dropped on Esc.
    pub(crate) note_edit: Option<String>,
    /// The display index `note_edit` belongs to (the buffer is
    /// positional: a rail reorder commits it before moving).
    pub(crate) note_edit_page: usize,
    pub(crate) note_edit_focus: bool,
    pub(crate) saved_once: bool,
    /// Rail page drag state: the candidate press (display
    /// index + long-press gate) and the index being dragged
    /// once the gate arms — DeckState's wall fields, same
    /// shapes, same gate (drag.rs).
    pub(crate) page_press: Option<PagePress>,
    pub(crate) page_drag: Option<usize>,
    /// Dispatcher close-fold flag (the in-page segctl that
    /// used to set this was removed 2026-11-30 — view switches
    /// ride the bottom bar; the bottom-bar back path pops this
    /// frame directly and folds through the same sync).
    pub(crate) closed: bool,
    /// A view-page switch chosen inside this page:
    /// the dispatcher pops this frame first, then opens the
    /// target page over the deck frame it restores.
    pub(crate) switch_to: Option<DeckView>,
    /// Whether the rail drag has moved the working order
    /// away from the order this view opened with (set by
    /// normal_move_page). The close-out folds a changed
    /// order into the host deck frame when that frame is
    /// still there; when it is gone, this flag is what the
    /// close prompt reads (user ruling 2026-12-01 00:31:
    /// prompt at close — no silent drop, no new save
    /// channel).
    pub(crate) order_changed: bool,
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
    pub(crate) order_locked: bool,
    /// The deck host's language switch target while this
    /// view stands switched (Deck source only): the rail
    /// tiles of an unlanded demo paint through the
    /// presentation channel at this language. None = the
    /// preference language.
    pub(crate) view_lang: Option<String>,
    /// The canonical host behind a Pages opening, when
    /// one stands (see CanonViewHost): a language
    /// preference change re-derives the sequence from
    /// it whole. None for a deck source and for a true
    /// temporary sequence.
    pub(crate) canon_host: Option<CanonViewHost>,
}

/// The deck's view pages (user ruling 2026-11-30: a page
/// number belongs to the view, not to the object — every
/// place that opens the same view lands on the same page
/// number). Thumbnails is the deck frame itself (#211),
/// Normal its own page (#216, the normal view slot since
/// phase 4), Notes the 讲稿视图 page (#212, the notes view
/// slot since the view-slots phase 2). The enum names
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeckView {
    Thumbnails,
    Normal,
    Notes,
}

/// The canonical host behind a Pages target / view
/// payload, when one stands (language-switch re-derive,
/// user ruling 2026-12-13, 甲方案）: a module seat list
/// (#31's active version, or the #30 wall's seated
/// modules — one entry per module, (module id, version
/// id)), an index, or a trashed version preview. The
/// payload carries it so a content-language preference
/// change can re-derive the whole page sequence from
/// the host at the new preference instead of standing
/// on the open-time snapshot — page count, titles,
/// scripts and the canonical save base all re-read as
/// one group. `None` is the true temporary sequence
/// (multi-select / share record): no host stands behind
/// it, its pages ARE the payload, and it keeps the
/// standing exemption.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum CanonViewHost {
    Modules(Vec<(String, String)>),
    Index(String),
    TrashVersion { version_id: String, title: String },
    /// Showroom deck items by selection id (the hall's
    /// multi-select and a share record, lang-residual
    /// line 2026-12-14): each deck's canonical
    /// presentation re-reads at the new preference, the
    /// decks concatenated in selection order — the
    /// multi-module seat list's deck twin. These two
    /// entrances used to ride host=None, so a language
    /// switch left their page table on the old group
    /// while pixels resolved at the new preference:
    /// out-of-range slots blank, the new group's extra
    /// pages never shown.
    Decks(Vec<String>),
}

#[derive(Clone)]
pub(crate) enum BarViewTarget {
    Showroom {
        item: Value,
        pages: Vec<ShowroomPage>,
        from: usize,
    },
    /// A temporary page sequence (multi-select play, user
    /// ruling 2026-11-30): pages drawn from several versions,
    /// played as one ad-hoc index. Nothing is registered or
    /// persisted; the sequence is assembled on open, the way
    /// the share dialog assembles its Pages subject.
    Pages {
        title: String,
        pages: Vec<ShowroomPage>,
        /// The canonical host this sequence projects
        /// from, when it has one (see CanonViewHost);
        /// None for a true temporary sequence.
        host: Option<CanonViewHost>,
    },
}

#[derive(Clone)]
pub(crate) struct ShowroomPage {
    pub(crate) version_id: String,
    pub(crate) slot: usize,
    pub(crate) note: String,
    /// The language group this slot was resolved in
    /// (lang-residual line 2026-12-14): a slot is only
    /// an address inside one group, so the page table
    /// carries its group and every pixel read for the
    /// page (thumb / stage) resolves in THAT group —
    /// never the global preference or the local store's
    /// language at paint time, which could name a
    /// different group than the table (a deck switched
    /// off-preference, a logged-in preference the local
    /// store had not caught up with) and paint blank or
    /// wrong-language pages. Empty = the construction
    /// named no group (legacy rows, covers); pixel reads
    /// then follow the preference, the standing rule.
    pub(crate) lang: String,
}
