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
    pub(super) zone: String, // all | plaza | library | inbox | groups
    pub(super) folder: Option<String>,
    /// Selected folder of the library scope's tree (rendered in
    /// the 我的 zone below its fixed view rows; folderfix
    /// 2026-11-30 — the tree is the scope's only listing
    /// surface). Tree state only: library entries carry no
    /// folder assignment the wall could filter by.
    pub(super) library_folder: Option<String>,
    /// Same, for the inbox scope's tree in the 分享 zone.
    pub(super) inbox_folder: Option<String>,
    pub(super) library_view: usize,
    pub(super) share_source: usize,
    /// The 全部 zone's sidebar filter (user ruling
    /// 2026-11-30): 0 = every zone, 1..=4 = plaza / library /
    /// inbox / groups only. A pure presentation filter over
    /// the merged wall — the zone itself stays "all".
    pub(super) all_filter: usize,
    /// The 全部 zone's sidebar search text (title match).
    pub(super) all_search: String,
    /// The 分享 (inbox) zone's 待保存 filter (user ruling
    /// 2026-11-30): when on, the inbox wall shows only the
    /// shares not yet saved into my library — the list the
    /// sidebar's 待保存 · N button counts. Toggled by that
    /// button; reset on every zone switch.
    pub(super) inbox_unsaved_only: bool,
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
    pub(super) stack: NavStack<SrFrame>,
}

impl Default for ShowroomState {
    fn default() -> Self {
        Self {
            zone: std::env::var("QIMU_ZONE").unwrap_or_else(|_| "all".into()),
            folder: None,
            library_folder: None,
            inbox_folder: None,
            library_view: 0,
            share_source: 0,
            all_filter: 0,
            all_search: String::new(),
            inbox_unsaved_only: false,
            group_id: None,
            selected_card: None,
            multi: Vec::new(),
            frame_rects: Vec::new(),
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
pub(super) struct SrNormalState {
    pub(super) item: Value,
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
    let mut pages = Vec::new();
    for entry in deck["resolved_entries"].as_array().into_iter().flatten() {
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

/// Page titles in the same flattened order showroom_pages
/// produces (the 讲稿视图's per-row captions): each resolved
/// version's own page titles at the excerpted slots.
pub(super) fn showroom_page_titles(deck: &Value) -> Vec<String> {
    let mut titles = Vec::new();
    for entry in deck["resolved_entries"].as_array().into_iter().flatten() {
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
    let mut map = std::collections::HashMap::new();
    for entry in deck["resolved_entries"].as_array().into_iter().flatten() {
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
    /// Sidebar zone header (user ruling 2026-11-24): the zone's
    /// label on the left, its create button at the row's right
    /// end. Returns true when the button was clicked.
    pub(super) fn sr_header_row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        icon: ChromeIcon,
        tip: &str,
    ) -> bool {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, icon, tip) {
                    clicked = true;
                }
            });
        });
        clicked
    }

    /// The folder-tree sidebars' 目录 header: label on the left,
    /// and at the right end the sync button beside the create
    /// button (user ruling 2026-11-25: server folders are pulled
    /// down by hand through the sync dialog — the button opens
    /// it; it never pulls anything by itself). The create half
    /// behaves exactly like sr_header_row's button.
    pub(super) fn sr_folder_header(&mut self, ui: &mut egui::Ui, scope: &str) {
        let mut create = false;
        let mut sync = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("目录")
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    create = true;
                }
                if self.small_icon_button(ui, ChromeIcon::Download, tr("同步服务器目录")) {
                    sync = true;
                }
            });
        });
        if create {
            self.sr_new_folder(scope);
        }
        if sync {
            self.open_folder_sync();
        }
    }

    /// Open the shared inline editor for a new root folder (the
    /// editor itself renders under the tree's 全部 row, or under
    /// the zone header where the zone has no folder tree).
    pub(super) fn sr_new_folder(&mut self, scope: &str) {
        self.folder_edit = Some(FolderEdit {
            target: None,
            parent: None,
            text: "新文件夹".into(),
            scope: scope.into(),
        });
        self.folder_edit_focus = true;
    }

    pub(super) fn sr_nav_body(&mut self, ui: &mut egui::Ui) {
        let zones = ["all", "plaza", "library", "inbox", "groups"];
        let active = zones
            .iter()
            .position(|id| *id == self.showroom.zone)
            .unwrap_or(0);
        let labels = ["全部", "公共", "我的", "分享", "群组"];
        ui.horizontal(|ui| {
            if let Some(next) = segmented(ui, &labels, active, SegStyle::Soft) {
                self.showroom.zone = zones[next].to_string();
                self.showroom.inbox_unsaved_only = false;
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                self.showroom.stack.pop_to(0);
                // Entering a zone lands on its 全部 selection
                // (user ruling 2026-11-24); the groups zone has
                // no 全部 row and keeps its current group.
                match zones[next] {
                    // Entering 全部 lands on its unfiltered
                    // wall over the four zones' lists as they
                    // stand — no re-read on entry (fix
                    // 2026-11-30: the entry re-read froze the
                    // switch frame on a full local reload plus
                    // four serial blocking requests). The
                    // lists are kept current by the same
                    // refresh paths the other zones rely on,
                    // exactly like entering any other zone.
                    "all" => self.showroom.all_filter = 0,
                    "plaza" => self.showroom.folder = None,
                    "library" => self.showroom.library_view = 0,
                    "inbox" => self.showroom.share_source = 0,
                    _ => {}
                }
            }
        });
        ui.add_space(8.0);
        match self.showroom.zone.as_str() {
            "all" => {
                // The 全部 sidebar (user ruling 2026-11-30):
                // a create header, a search box, and the zone
                // filter rows — NO folder tree (the zone owns
                // no folders; a folder created here is created
                // with the library scope and lands in the
                // library tree). The filter rows are a pure
                // presentation filter over the merged wall;
                // the zone itself stays "all".
                if self.sr_header_row(ui, "全部", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                if matches!(&self.folder_edit, Some(e) if e.target.is_none() && e.parent.is_none())
                {
                    self.folder_edit_row(
                        ui,
                        0.0,
                        ChromeIcon::Folder,
                        palette_color(ICON_TINT),
                    );
                    ui.add_space(2.0);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.showroom.all_search)
                        .hint_text(tr("搜索"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                let counts = self.all_zone_counts();
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("公共", ChromeIcon::Showroom),
                    ("我的", ChromeIcon::Folder),
                    ("分享", ChromeIcon::Share),
                    ("群组", ChromeIcon::Directory),
                ]
                .into_iter()
                .enumerate()
                {
                    if tree_row(
                        ui,
                        self.showroom.all_filter == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {}", counts[idx]),
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.all_filter = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            "library" => {
                if self.sr_header_row(ui, "目录", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                // (No standalone new-folder editor row here:
                // the library folder tree below renders it, the
                // way every other folder-tree sidebar does.)
                // Sidebar tree rows lead with an icon (prototype
                // .tree blanket rule); the 全部 row reuses the
                // all-applications glyph folder_tree uses for it.
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("收藏", ChromeIcon::Folder),
                    ("本地缓存", ChromeIcon::Cache),
                    ("我的组装", ChromeIcon::Folder),
                    ("本地演示", ChromeIcon::Showroom),
                ]
                .into_iter()
                .enumerate()
                {
                    if tree_row(
                        ui,
                        self.showroom.library_view == idx,
                        0.0,
                        Some(icon),
                        label,
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.library_view = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
                // The library scope's folder tree (folderfix
                // 2026-11-30): folders created by this zone's
                // header button — and by the 全部 zone's, which
                // shares this scope — land in the local library,
                // but until now NO surface listed the library
                // scope, so every created folder was invisible
                // and creation read as broken. This tree is
                // their listing/management surface (create via
                // the header button or the tree's own menus,
                // rename / delete / color / drag included).
                let mut lib_sel = self.showroom.library_folder.clone();
                self.folder_tree(ui, &mut lib_sel, false, "library");
                self.showroom.library_folder = lib_sel;
            }
            "inbox" => {
                if self.sr_header_row(ui, "分享来源", ChromeIcon::FolderPlus, tr("新建文件夹"))
                {
                    self.sr_new_folder("inbox");
                }
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("个人分享", ChromeIcon::Share),
                    ("部门分享", ChromeIcon::Directory),
                ]
                .into_iter()
                .enumerate()
                {
                    let count = self
                        .inbox
                        .iter()
                        .filter(|item| Self::share_matches_source(item, idx))
                        .count();
                    // The new-folder button lives on the 分享来源
                    // header row above (user ruling 2026-11-24);
                    // the rows here are plain source filters.
                    let clicked = tree_row(
                        ui,
                        self.showroom.share_source == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {count}"),
                        12.5,
                    )
                    .clicked();
                    if clicked {
                        self.showroom.share_source = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
                // The inbox scope's folder tree (folderfix
                // 2026-11-30): same defect as the library scope
                // — the 分享来源 header's create button wrote
                // inbox-scope folders no surface ever listed.
                // The tree below is their home; it renders the
                // new-folder editor itself.
                let mut inbox_sel = self.showroom.inbox_folder.clone();
                self.folder_tree(ui, &mut inbox_sel, false, "inbox");
                self.showroom.inbox_folder = inbox_sel;
            }
            "groups" => {
                // The header row's button creates a GROUP (user
                // ruling 2026-11-24), not a folder; it toggles an
                // inline name editor under the header that submits
                // through the same path as the groups view's form.
                if self.sr_header_row(ui, "群组", ChromeIcon::Directory, tr("新建群组")) {
                    self.team_create_open = !self.team_create_open;
                }
                if self.team_create_open {
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_team_name);
                        if ui
                            .add_enabled(
                                !self.new_team_name.trim().is_empty(),
                                egui::Button::new("建组"),
                            )
                            .clicked()
                            && self.require_org_online("新建群组")
                        {
                            let name = self.new_team_name.clone();
                            match self.call(
                                "POST",
                                "/v1/custom-groups",
                                Some(json!({ "name": name })),
                            ) {
                                Ok(_) => {
                                    self.new_team_name.clear();
                                    self.team_create_open = false;
                                    self.msg = "群组已创建".into();
                                    self.refresh_all();
                                }
                                Err(e) => self.msg = format!("建组失败：{e}"),
                            }
                        }
                        if ui.button("取消").clicked() {
                            self.team_create_open = false;
                            self.new_team_name.clear();
                        }
                    });
                    ui.add_space(2.0);
                }
                let active = self
                    .active_showroom_group()
                    .map(|space| s(&space["group"], "id"));
                for space in &self.group_spaces {
                    let group = &space["group"];
                    let id = s(group, "id");
                    let label = format!(
                        "{} · {} 人",
                        s(group, "name"),
                        group["members"].as_array().map_or(0, Vec::len),
                    );
                    if tree_row(
                        ui,
                        active.as_ref() == Some(&id),
                        0.0,
                        Some(ChromeIcon::Folder),
                        &label,
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.group_id = Some(id);
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            _ => {
                self.sr_folder_header(ui, "showroom");
                let mut selected = self.showroom.folder.clone();
                self.folder_tree(ui, &mut selected, false, "showroom");
                if selected != self.showroom.folder {
                    self.showroom.stack.pop_to(0);
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                    self.showroom.folder = selected;
                }
            }
        }
    }

    pub(super) fn active_showroom_group(&self) -> Option<&Value> {
        self.group_spaces
            .iter()
            .find(|space| space["group"]["id"].as_str() == self.showroom.group_id.as_deref())
            .or_else(|| self.group_spaces.first())
    }

    pub(super) fn share_matches_source(item: &Value, source: usize) -> bool {
        match source {
            1 => item["target_kind"] == "user",
            2 => item["target_kind"] == "dept",
            _ => true,
        }
    }

    /// Write an adopted snapshot into the local offline cache (§3.17).
    /// Administrator policy wins: caching can be disabled server-side and
    /// is capacity-capped; snapshots are stored AES-256-GCM encrypted.
    pub(super) fn cache_deck(&mut self, key: &str, title: &str, bytes: &[u8], page_count: i64) {
        if self.cache_policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
            self.msg = "管理员已关闭离线缓存".into();
            return;
        }
        let max_mb = self
            .cache_policy
            .get("max_mb")
            .and_then(|v| v.as_i64())
            .unwrap_or(500);
        let used: i64 = self
            .cache_entries
            .iter()
            .filter(|e| s(e, "key") != key)
            .map(|e| i(e, "bytes"))
            .sum();
        if used + bytes.len() as i64 > max_mb * 1024 * 1024 {
            self.msg = format!("超过管理员设定的缓存容量上限（{max_mb} MB）");
            return;
        }
        let Some(ck) = cache_key() else {
            self.msg = "无法创建本地缓存密钥".into();
            return;
        };
        let Some(enc) = encrypt_bytes(&ck, bytes) else {
            self.msg = "缓存加密失败".into();
            return;
        };
        let dir = cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let file = format!("{safe}.pptx.enc");
        match craft_atomic::atomic_write(&dir.join(&file), &enc) {
            Ok(_) => {
                self.cache_entries.retain(|e| s(e, "key") != key);
                self.cache_entries.push(json!({
                    "key": key,
                    "title": title,
                    "page_count": page_count,
                    "file": file,
                    "bytes": bytes.len() as i64,
                    "enc": true,
                    "cached_ms": qimu_core::auth::now_ms(),
                }));
                if save_cache_index(&self.cache_entries) {
                    self.msg = format!("已缓存到本地（加密）：{title}");
                } else {
                    // Audit2 E-M4: the index did not persist — the
                    // entry would vanish on restart, so do not
                    // claim the cache; drop the in-memory entry
                    // again (the encrypted file stays behind as an
                    // unindexed orphan, like a failed first cache).
                    self.cache_entries.retain(|e| s(e, "key") != key);
                    self.msg = "缓存失败：缓存索引保存失败".into();
                }
            }
            Err(e) => self.msg = format!("缓存失败：{e}"),
        }
    }

    /// The full offline cache bundle for one showroom deck (T1
    /// ruling: 缓存 = 索引 + 内容块（页面）): the assembled deck
    /// file, the source index's detail JSON, and every resolved
    /// block's fragment — each AES-256-GCM encrypted exactly like
    /// the deck-only snapshot, and all of it counted against the
    /// same administrator capacity policy. The entry records every
    /// file it owns, so removal and the cache manager's totals
    /// stay truthful. It also records the pin fingerprint of the
    /// formal version it captured (`pin_fp`): a later re-pin or
    /// takedown marks the entry stale (see
    /// `reconcile_cache_staleness`) instead of letting the bundle
    /// pose as the current formal version forever.
    pub(super) fn cache_deck_bundle(
        &mut self,
        key: &str,
        title: &str,
        deck: &[u8],
        page_count: i64,
        source_index_id: &str,
        index_json: &[u8],
        blocks: &[(String, String, Vec<u8>, i64)],
        pin_fp: &str,
    ) {
        if self.cache_policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
            self.msg = "管理员已关闭离线缓存".into();
            return;
        }
        let total: i64 = deck.len() as i64
            + index_json.len() as i64
            + blocks.iter().map(|b| b.2.len() as i64).sum::<i64>();
        let max_mb = self
            .cache_policy
            .get("max_mb")
            .and_then(|v| v.as_i64())
            .unwrap_or(500);
        let used: i64 = self
            .cache_entries
            .iter()
            .filter(|e| s(e, "key") != key)
            .map(|e| i(e, "bytes"))
            .sum();
        if used + total > max_mb * 1024 * 1024 {
            self.msg = format!("超过管理员设定的缓存容量上限（{max_mb} MB）");
            return;
        }
        let Some(ck) = cache_key() else {
            self.msg = "无法创建本地缓存密钥".into();
            return;
        };
        let dir = cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let safe = |name: &str| -> String {
            name.chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        };
        let safe_key = safe(key);
        // Two-phase publish (N5): every file is first written
        // (encrypted) under a `.part` name; only when ALL writes
        // succeed are the parts renamed over the live names and
        // the cache entry swapped (below). A mid-bundle failure
        // — disk full, IO error — therefore leaves the previous
        // bundle, files and entry alike, exactly as it was,
        // instead of the old shape: new deck/index files under
        // an old entry whose block list still names the previous
        // versions, silently read as one consistent bundle.
        let nonce = format!("{}-{}", qimu_core::auth::now_ms(), std::process::id());
        let write_part = |name: &str, plain: &[u8]| -> Result<std::path::PathBuf, String> {
            let enc = encrypt_bytes(&ck, plain).ok_or_else(|| "缓存加密失败".to_string())?;
            let part = dir.join(format!("{name}.part-{nonce}"));
            craft_atomic::atomic_write(&part, &enc).map_err(|e| e.to_string())?;
            Ok(part)
        };
        let deck_file = format!("{safe_key}.pptx.enc");
        let index_file = format!("{safe_key}.index.enc");
        let mut block_entries: Vec<Value> = Vec::new();
        let mut staged: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        let mut result: Result<(), String> = Ok(());
        match write_part(&deck_file, deck) {
            Ok(p) => staged.push((p, dir.join(&deck_file))),
            Err(e) => result = Err(e),
        }
        if result.is_ok() {
            match write_part(&index_file, index_json) {
                Ok(p) => staged.push((p, dir.join(&index_file))),
                Err(e) => result = Err(e),
            }
        }
        if result.is_ok() {
            for (vid, unit_id, frag, pages) in blocks {
                let file = format!("{safe_key}--{}.frag.enc", safe(vid));
                match write_part(&file, frag) {
                    Ok(p) => {
                        staged.push((p, dir.join(&file)));
                        block_entries.push(json!({
                            "version_id": vid,
                            "unit_id": unit_id,
                            "file": file,
                            "bytes": frag.len() as i64,
                            "page_count": pages,
                        }));
                    }
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
        }
        if result.is_ok() {
            // Publish: rename every staged part over its live
            // name. Same-directory renames replace atomically;
            // a failure here is the one residual window (some
            // files new, entry not yet swapped) — it needs a
            // failing rename after every write succeeded.
            for (part, fin) in &staged {
                if let Err(e) = std::fs::rename(part, fin) {
                    result = Err(e.to_string());
                    break;
                }
            }
        }
        if result.is_err() {
            for (part, _) in &staged {
                let _ = std::fs::remove_file(part);
            }
        }
        match result {
            Ok(_) => {
                self.cache_entries.retain(|e| s(e, "key") != key);
                self.cache_entries.push(json!({
                    "key": key,
                    "title": title,
                    "page_count": page_count,
                    "file": deck_file,
                    "bytes": total,
                    "enc": true,
                    "cached_ms": qimu_core::auth::now_ms(),
                    "source_index_id": source_index_id,
                    "index_file": index_file,
                    "blocks": block_entries,
                    "pin_fp": pin_fp,
                }));
                // Audit2 E-M4: an index that failed to save must
                // not report success — roll the in-memory entry
                // back out so the cache does not claim a bundle
                // the next launch will never find.
                if save_cache_index(&self.cache_entries) {
                    self.msg = format!(
                        "已缓存到本地（加密）：{title}（含索引与 {} 个内容块）",
                        blocks.len()
                    );
                } else {
                    self.cache_entries.retain(|e| s(e, "key") != key);
                    self.msg = "缓存失败：缓存索引保存失败".into();
                }
            }
            Err(e) => self.msg = format!("缓存失败：{e}"),
        }
    }

    /// True when the item's offline cache is the complete bundle
    /// (T1 cache payload: index + blocks): the entry carries its
    /// source index file, the same marker `cached_index_detail`
    /// keys on, and its `blocks` array rides along in the same
    /// entry. A deck-only entry (an older snapshot, an assembly
    /// export) does not count — offline it cannot open its
    /// detail or drill into blocks. A stale entry (the item was
    /// re-pinned or taken down after the bundle was captured —
    /// see `reconcile_cache_staleness`) does not count either:
    /// offline it must not present itself as the item's current
    /// formal version. The entry's `bytes` is the whole bundle's
    /// total, so capacity and the cache manager already account
    /// for the bundle as one unit.
    pub(super) fn sr_bundle_cached(&self, item_id: &str) -> bool {
        let key = format!("sr_{item_id}");
        let dir = cache_dir();
        self.cache_entries.iter().any(|e| {
            s(e, "key") == key
                && !s(e, "index_file").is_empty()
                && e.get("stale").and_then(|v| v.as_bool()) != Some(true)
                // Audit2 E-M7: the entry record alone is not proof
                // enough — verify the files it names are really on
                // disk, so a bundle whose files were lost or moved
                // reads as "not cached" (and can simply be
                // re-cached) instead of failing only when opened
                // offline.
                && dir.join(s(e, "file")).is_file()
                && dir.join(s(e, "index_file")).is_file()
        })
    }

    /// Cache-versus-formal-version reconciliation (pin audit
    /// N3), run whenever a fresh live showroom list lands. Each
    /// showroom bundle recorded the pin fingerprint of the
    /// formal version it captured; the entry goes stale when the
    /// item's current fingerprint differs (a re-push or a
    /// re-landing re-pinned it) or when the item no longer
    /// appears in the live list at all (rejected, recalled or
    /// deleted — takedown reaches the offline face here, at the
    /// next successful refresh; a client that never reconnects
    /// never learns, which is the protocol's limit). A matching
    /// fingerprint clears the mark again. Entries recorded
    /// before fingerprints existed carry none and are left alone
    /// — unverifiable, declared as such.
    pub(super) fn reconcile_cache_staleness(&mut self) {
        let mut changed = false;
        for e in self.cache_entries.iter_mut() {
            let key = s(e, "key");
            let Some(item_id) = key.strip_prefix("sr_") else {
                continue;
            };
            let recorded = s(e, "pin_fp");
            if recorded.is_empty() {
                continue;
            }
            let stale = match self
                .showroom_live
                .iter()
                .find(|it| s(it, "id") == item_id)
            {
                Some(it) => {
                    let now = item_pin_fingerprint(it);
                    !now.is_empty() && now != recorded
                }
                None => true,
            };
            let was = e.get("stale").and_then(|v| v.as_bool()).unwrap_or(false);
            if stale != was {
                e["stale"] = json!(stale);
                changed = true;
            }
        }
        if changed {
            save_cache_index(&self.cache_entries);
        }
    }

    /// Plaza wall backfill (2026-11-25): the wall list comes
    /// from the live showroom list only, so a cold start with
    /// no reachable server rendered an empty wall even when
    /// the machine holds complete offline cache bundles. When
    /// no live list has been fetched this session (the list is
    /// still empty), seed it from the cache index's showroom
    /// bundles (`sr_*` entries): the wall gets a floor of what
    /// this machine actually holds, and each card keeps the
    /// existing offline semantics — a complete bundle opens
    /// offline through the cached detail cascade in
    /// `open_showroom_deck`, an incomplete or stale one reads
    /// through `sr_bundle_cached` and the persisted stale flag
    /// exactly as a card in an in-session list does. A
    /// successful live fetch replaces the list wholesale (the
    /// refresh paths own that assignment), so backfilled rows
    /// never mix into or duplicate live rows; card selection
    /// is keyed by item id, so it survives the swap.
    pub(super) fn backfill_showroom_from_cache(&mut self) {
        if !self.showroom_live.is_empty() {
            return;
        }
        // The on-disk index is the floor's source: reload it
        // so a backfill after a failed refresh also sees
        // bundles cached earlier in this session. Every cache
        // mutation persists the index, so this never rolls
        // the in-memory state back.
        self.cache_entries = load_cache_index();
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for e in &self.cache_entries {
            let key = s(e, "key");
            let Some(item_id) = key.strip_prefix("sr_") else {
                continue;
            };
            if item_id.is_empty() || !seen.insert(item_id.to_string()) {
                continue;
            }
            items.push(json!({
                "id": item_id,
                "title": s(e, "title"),
                "source_index_id": s(e, "source_index_id"),
                "created_ms": i(e, "cached_ms"),
            }));
        }
        if items.is_empty() {
            return;
        }
        self.showroom_live = items;
        // Seed covers from the bundles' cached index details —
        // the same first-resolved-version extraction the live
        // cover pass performs — so a complete bundle's card
        // shows its cover offline instead of a blank.
        for item in self.showroom_live.clone() {
            let src = s(&item, "source_index_id");
            if src.is_empty() || self.index_covers.contains_key(&src) {
                continue;
            }
            if let Some(d) = self.cached_index_detail(&s(&item, "id")) {
                if let Some(vid) = d
                    .get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .and_then(|a| a.first())
                    .and_then(|e| e.get("resolved"))
                    .and_then(|r| r.get("id"))
                    .and_then(|x| x.as_str())
                {
                    self.index_covers.insert(src, vid.to_string());
                }
            }
        }
    }

    /// The cached index detail for a showroom item, when its
    /// offline bundle carries one (T1 cache payload): this is
    /// what lets a cached deck's detail — its page list and
    /// speaker scripts — resolve with no server at all.
    pub(super) fn cached_index_detail(&self, item_id: &str) -> Option<Value> {
        let key = format!("sr_{item_id}");
        let e = self.cache_entries.iter().find(|e| s(e, "key") == key)?;
        let file = s(e, "index_file");
        if file.is_empty() {
            return None;
        }
        let ck = cache_key()?;
        let data = std::fs::read(cache_dir().join(file)).ok()?;
        let plain = decrypt_bytes(&ck, &data)?;
        serde_json::from_slice(&plain).ok()
    }

    /// A block version's fragment inside an offline cache bundle:
    /// (encrypted fragment path, thumbnail directory), resolved by
    /// the background thumbnail thread when neither the local
    /// library nor the server can serve the version.
    pub(super) fn cache_bundle_block(
        &self,
        version_id: &str,
    ) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        for e in &self.cache_entries {
            if let Some(blocks) = e.get("blocks").and_then(|b| b.as_array()) {
                for b in blocks {
                    if s(b, "version_id") == version_id {
                        let file = s(b, "file");
                        if file.is_empty() {
                            continue;
                        }
                        let dir = cache_dir();
                        return Some((dir.join(file), dir.join("thumbs").join(version_id)));
                    }
                }
            }
        }
        None
    }

    pub(super) fn remove_cache(&mut self, key: &str) {
        if let Some(e) = self
            .cache_entries
            .iter()
            .find(|e| s(e, "key") == key)
            .cloned()
        {
            let _ = std::fs::remove_file(cache_dir().join(s(&e, "file")));
            // Bundle pieces (T1 cache payload) go with the deck.
            let index_file = s(&e, "index_file");
            if !index_file.is_empty() {
                let _ = std::fs::remove_file(cache_dir().join(index_file));
            }
            if let Some(blocks) = e.get("blocks").and_then(|b| b.as_array()) {
                for b in blocks {
                    let f = s(b, "file");
                    if !f.is_empty() {
                        let _ = std::fs::remove_file(cache_dir().join(f));
                    }
                    // Audit2 E-L7: the bundle's rendered thumbnails
                    // for this block version go with it — they were
                    // never counted in the entry's bytes and used to
                    // outlive every removal, unaccounted forever.
                    let vid = s(b, "version_id");
                    if !vid.is_empty() {
                        let _ = std::fs::remove_dir_all(
                            cache_dir().join("thumbs").join(vid),
                        );
                    }
                }
            }
            // Audit2 E-M6: this entry's decrypted scratch copy in
            // open/ (named by key since the M11 fix) goes too.
            let open_dir = cache_dir().join("open");
            if let Ok(rd) = std::fs::read_dir(&open_dir) {
                let prefix = format!("{}-", key);
                for ent in rd.flatten() {
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&prefix) && name.ends_with(".pptx") {
                        let _ = std::fs::remove_file(ent.path());
                    }
                }
            }
        }
        self.cache_entries.retain(|e| s(e, "key") != key);
        save_cache_index(&self.cache_entries);
        self.msg = "已移除缓存".into();
    }

    pub(super) fn open_cache(&mut self, key: &str) {
        let Some(e) = self
            .cache_entries
            .iter()
            .find(|e| s(e, "key") == key)
            .cloned()
        else {
            return;
        };
        let stored = cache_dir().join(s(&e, "file"));
        // encrypted entries are decrypted to a scratch copy for opening
        let path = if e.get("enc").and_then(|v| v.as_bool()) == Some(true) {
            let Some(ck) = cache_key() else {
                self.msg = "缺少本地缓存密钥，无法打开".into();
                return;
            };
            let data = match std::fs::read(&stored)
                .ok()
                .and_then(|d| decrypt_bytes(&ck, &d))
            {
                Some(d) => d,
                None => {
                    self.msg = "缓存解密失败".into();
                    return;
                }
            };
            let open_dir = cache_dir().join("open");
            let _ = std::fs::create_dir_all(&open_dir);
            // Audit2 E-M11: the title is peer-controlled text and
            // used to be the file name verbatim — a title with `/`
            // or `../` wrote the decrypted copy outside open/, and
            // same-title decks overwrote each other. The name is
            // the entry key plus a sanitized title suffix (both
            // reduced to filesystem-safe characters).
            let sanitize = |t: &str| -> String {
                t.chars()
                    .map(|c| {
                        if c.is_alphanumeric() || c == '-' || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect()
            };
            let p = open_dir.join(format!(
                "{}-{}.pptx",
                sanitize(key),
                sanitize(&s(&e, "title"))
            ));
            if std::fs::write(&p, data).is_err() {
                self.msg = "写出临时副本失败".into();
                return;
            }
            // Audit2 E-M6: these plaintext copies are scratch, not
            // an archive — sweep the directory's other decks (the
            // same discipline export_for_present applies to
            // present/) instead of accumulating decrypted copies
            // forever. A copy still open in another app simply
            // fails to delete on Windows and is retried next time.
            if let Ok(rd) = std::fs::read_dir(&open_dir) {
                for ent in rd.flatten() {
                    let other = ent.path();
                    if other != p
                        && other.extension().map(|x| x == "pptx").unwrap_or(false)
                    {
                        let _ = std::fs::remove_file(other);
                    }
                }
            }
            p
        } else {
            stored
        };
        // Local decks present in-process first (T2 hosted
        // show), then via the external DeckCraft jump; the system
        // app stays as the final fallback.
        if self.present_local_via_deckcraft(&path, &s(&e, "title")) {
            return;
        }
        let r = if cfg!(target_os = "windows") {
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(&path)
                .spawn()
        } else if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(&path).spawn()
        } else {
            std::process::Command::new("xdg-open").arg(&path).spawn()
        };
        self.msg = match r {
            Ok(_) => format!("已打开本地副本：{}", path.display()),
            Err(e) => format!("打开失败：{e}（文件在 {}）", path.display()),
        };
    }

    /// Can this share / library reference be opened from a wall
    /// right now (share extension, user ruling 2026-11-30):
    /// showroom decks open online or from a complete local
    /// bundle; unit / index references resolve through the
    /// server, so they need the org connection.
    pub(super) fn share_ref_openable(&self, item: &Value, item_id: &str) -> bool {
        match item["item_kind"].as_str() {
            Some("showroom") => self.org_online() || self.sr_bundle_cached(item_id),
            Some("unit") | Some("index") => self.org_online(),
            _ => false,
        }
    }

    /// Open a library / inbox / group reference of any shareable
    /// kind: a unit reference lands on its #101 detail and an
    /// index reference on its #7c detail — through the same
    /// loaders the walls themselves use — while a showroom
    /// reference keeps the deck path below.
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
            }));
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
        }));
        let item_pages = showroom_pages(item);
        if !item_pages.is_empty() {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.pages = item_pages;
            }
        } else {
            let src = s(item, "source_index_id");
            if !src.is_empty() {
                if let Ok(v) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                        d.pages = showroom_pages(&v);
                    }
                }
            }
        }
        // Offline: the deck's cache bundle carries the index, so
        // its pages (and their speaker scripts) still resolve.
        // The cache lookup borrows `self`, so it runs before the
        // mutable borrow of the deck frame; it stays gated on the
        // same condition, read through the immutable `top()`: the
        // top frame is a deck whose pages are still empty.
        let pages_empty = match self.showroom.stack.top() {
            SrFrame::Deck(d) => d.pages.is_empty(),
            _ => false,
        };
        let cached_pages = if pages_empty {
            self.cached_index_detail(&s(item, "id"))
                .map(|v| showroom_pages(&v))
        } else {
            None
        };
        if let Some(pages) = cached_pages {
            if let SrFrame::Deck(d) = self.showroom.stack.top_mut() {
                d.pages = pages;
            }
        }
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
        let (item, pages, selected, rail_w, notes_h) = match self.showroom.stack.top() {
            SrFrame::Deck(d) => (
                d.item.clone(),
                deck_display_pages(d),
                d.selected_page.unwrap_or(0),
                d.normal_rail_w,
                d.normal_notes_h,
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
                if let Ok(v) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    for (k, arr) in version_scripts_map(&v) {
                        scripts.entry(k).or_insert(arr);
                    }
                }
            }
        }
        let selected_page = selected.min(pages.len() - 1);
        Some(SrNormalState {
            item,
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
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d)
                if d.index_id == index_id
                    && (if d.branch.is_empty() {
                        "main".to_string()
                    } else {
                        d.branch.clone()
                    }) == branch =>
            {
                d.detail.clone()
            }
            _ => match self.call_work(
                "GET",
                &format!(
                    "/v1/indexes/{index_id}?branch={}",
                    query_component(&branch)
                ),
                None,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.msg = format!("打开索引失败：{e}");
                    return None;
                }
            },
        };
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
            IndexFrame::Detail(d) => version_scripts_map(&d.detail),
            _ => std::collections::HashMap::new(),
        };
        let selected_page = from.min(pages.len() - 1);
        Some(SrNormalState {
            item: json!({ "id": "", "title": title }),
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
        let Some(scripts) = st.scripts.get_mut(&vid) else {
            st.note_edit = Some(text);
            return;
        };
        if scripts.len() <= slot {
            scripts.resize(slot + 1, String::new());
        }
        scripts[slot] = text.clone();
        let payload = scripts.clone();
        match self.call_work(
            "PUT",
            &format!("/v1/versions/{vid}/scripts"),
            Some(json!({ "scripts": payload })),
        ) {
            Ok(_) => {
                st.pages[idx].note = text;
                if !st.saved_once {
                    st.saved_once = true;
                    self.msg = "已就地保存这一页。".into();
                }
            }
            Err(e) => {
                st.note_edit = Some(text);
                self.msg = format!("讲稿保存失败：{e}");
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
        match self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(&item, "id")),
            Some(json!({ "kind": "personal" })),
        ) {
            Ok(v) => {
                if let Some(data) = v.get("data_base64").and_then(|x| x.as_str()) {
                    if let (Ok(bytes), Some(path)) = (
                        b64d(data),
                        rfd::FileDialog::new()
                            .set_file_name(format!("{}.pptx", s(&item, "title")))
                            .save_file(),
                    ) {
                        // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                        self.msg = match std::fs::write(path, bytes) {
                            Ok(()) => "已保存".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                    }
                }
            }
            Err(e) => self.msg = format!("导出失败：{e}"),
        }
    }

    /// PDF export for the showroom deck on screen (Q21): asks the
    /// server for the DeckCraft PDF (the whole deck in the chosen
    /// form, or one deck-global page) and saves it through the same
    /// file dialog flow as the PPTX export. Works in every session
    /// state the PPTX export works in, standalone included.
    pub(super) fn export_showroom_pdf(&mut self, item: &Value, form: &str, page: Option<usize>) {
        let title = s(item, "title");
        let stem = match (form, page) {
            ("handout", _) => format!("{title}-讲义"),
            ("notes", _) => format!("{title}-备注页"),
            (_, Some(p)) => format!("{title}-第{}页", p + 1),
            _ => title.clone(),
        };
        // Transplant T1: when this deck lives in the local
        // library, assemble and export it in-process instead
        // (try_pdf_local); anything else keeps the server path
        // below, unchanged.
        if self.try_pdf_local(item, form, page, &stem, true) {
            return;
        }
        let mut body = json!({ "kind": "personal", "form": form });
        if let Some(p) = page {
            body["page"] = json!(p);
        }
        match self.call(
            "POST",
            &format!("/v1/showroom/{}/export-pdf", s(item, "id")),
            Some(body),
        ) {
            Ok(v) => {
                if let Some(data) = v.get("data_base64").and_then(|x| x.as_str()) {
                    if let (Ok(bytes), Some(path)) = (
                        b64d(data),
                        rfd::FileDialog::new()
                            .set_file_name(format!("{stem}.pdf"))
                            .save_file(),
                    ) {
                        // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                        self.msg = match std::fs::write(path, bytes) {
                            Ok(()) => "已保存".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                    }
                }
            }
            Err(e) => self.msg = format!("导出 PDF 失败：{e}"),
        }
    }

    /// Transplant T1 (DESIGN §2.2/§6): the local half of
    /// export_showroom_pdf. When the item lives in the local
    /// library, its deck is assembled in-process (LocalStore
    /// mirrors the server's build_export) and the PDF is rendered
    /// by deckcraft-pdf in this process — no server round-trip, no
    /// deckcraft-cli subprocess. Runs synchronously like the server
    /// call it replaces (the user waits for the save dialog either
    /// way). Returns true when the local path settled the request —
    /// saved, a raster-fallback Confirm queued, or a definitive
    /// local verdict (page out of range, TextLoss with the raster
    /// escape already spent, a non-TextLoss export error); false
    /// when the deck is not local or local assembly failed, in
    /// which case the caller falls back to the server path,
    /// unchanged.
    pub(super) fn try_pdf_local(
        &mut self,
        item: &Value,
        form: &str,
        page: Option<usize>,
        stem: &str,
        text_layer: bool,
    ) -> bool {
        let outcome = match &self.local {
            Some(local) => local.assemble_showroom_deck(&s(item, "id"), form == "notes"),
            None => None,
        };
        let (deck, page_count) = match outcome {
            None => return false,
            Some(Err(e)) => {
                eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                return false;
            }
            Some(Ok(pair)) => pair,
        };
        if let Some(p) = page {
            if (p as i64) >= page_count {
                self.msg = "导出 PDF 失败：页码超出演示稿页数".into();
                return true;
            }
        }
        match local_render::export_pdf(&deck, form, page, text_layer) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    // Audit2 E-M10: the write result decides the message — a failed write no longer reports success.
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => {
                            if text_layer {
                                "已保存".into()
                            } else {
                                "已保存（纯图片版：文字不可搜索、复制）".into()
                            }
                        }
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
                true
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                if text_layer {
                    // Never emit a PDF whose text layer silently
                    // lost glyphs: report the loss with its count
                    // and first lost characters, and offer the
                    // raster-only escape as an explicit choice.
                    self.overlays.push(Overlay::Confirm(ConfirmState {
                        title: "导出 PDF".into(),
                        body: format!(
                            "这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"
                        ),
                        confirm_label: "纯图片导出".into(),
                        danger: false,
                        action: ConfirmAction::PdfRasterFallback {
                            deck: deck.clone(),
                            form: form.to_string(),
                            page,
                            stem: stem.to_string(),
                        },
                    }));
                } else {
                    self.msg = format!(
                        "导出 PDF 失败：{count} 个字没有覆盖字体（首个：{sample}），纯图片导出也保留不了这些文字，已取消导出"
                    );
                }
                true
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
                true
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
        let (item, reorder_changed, saved_copy) = match self.showroom.stack.top() {
            SrFrame::Deck(st) => (st.item.clone(), deck_reorder_changed(st), st.saved_copy.clone()),
            SrFrame::Wall => return,
        };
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
        if self.tool_slot(
            ui,
            from_org && !in_library,
            false,
            "保存到我的库",
            ChromeIcon::Download,
        ) {
            self.save_showroom_to_library(&item);
        }
        if reorder_changed {
            if self.tool_slot(
                ui,
                true,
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
        self.std_title(ui, &mut st.item, |_app, ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if in_library && already_cached {
                if btn_primary(ui, "已缓存（点击更新缓存）").clicked() {
                    act = Some("cache");
                }
            } else if in_library && btn_default(ui, "缓存").clicked() {
                act = Some("cache");
            }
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
                                let response = self.showroom_page_thumbnail(
                                    ui,
                                    page,
                                    width,
                                    st.selected_page == Some(index),
                                );
                                rects.push((index, response.rect));
                                if response.clicked() && st.page_drag.is_none() {
                                    st.selected_page = Some(index);
                                    open = response.double_clicked();
                                }
                                ui.label(
                                    egui::RichText::new(format!("第 {} 页", index + 1))
                                        .size(11.0)
                                        .color(palette_color(TEXT_FAINT)),
                                );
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
                        if st.page_press.is_none()
                            && ui.input(|i| i.pointer.primary_pressed())
                        {
                            if let Some(origin) =
                                ui.input(|i| i.pointer.press_origin())
                            {
                                if let Some((idx, _)) =
                                    rects.iter().find(|(_, r)| r.contains(origin))
                                {
                                    st.page_press = Some(PagePress {
                                        slot: *idx,
                                        gate: LongPressGate::start(now, origin),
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
            self.std_title(ui, &mut st.item, |_app, _ui| {});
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
            self.std_title_chan(
                ui,
                &mut st.item,
                StdTitleRename::Index,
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
                        .show(ui, |ui| {
                            let tile_w = rail_w - 14.0;
                            let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                            for (index, page) in st.pages.iter().enumerate() {
                                let response = self.showroom_page_thumbnail(
                                    ui,
                                    page,
                                    tile_w,
                                    index == sel,
                                );
                                rects.push((index, response.rect));
                                if response.clicked() && st.page_drag.is_none() {
                                    goto = Some(index);
                                    if response.double_clicked() {
                                        dbl = Some(index);
                                    }
                                }
                                ui.label(
                                    egui::RichText::new(format!("第 {} 页", index + 1))
                                        .size(11.0)
                                        .color(palette_color(TEXT_FAINT)),
                                );
                                ui.add_space(8.0);
                            }
                            // The wall's press/drag resolution
                            // against the collected tile rects,
                            // from raw pointer input (the
                            // sidebar folder drag's pattern):
                            // while a drag is armed, tile clicks
                            // are suppressed — the release
                            // belongs to the drop.
                            let pointer = ui.input(|i| i.pointer.interact_pos());
                            let primary_down = ui.input(|i| i.pointer.primary_down());
                            let primary_released =
                                ui.input(|i| i.pointer.primary_released());
                            let now = ui.input(|i| i.time);
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                            if let Some(pos) = pointer {
                                if primary_down && st.page_drag.is_none() {
                                    if st.page_press.is_none()
                                        && ui.input(|i| i.pointer.primary_pressed())
                                    {
                                        if let Some(origin) =
                                            ui.input(|i| i.pointer.press_origin())
                                        {
                                            if let Some((idx, _)) = rects
                                                .iter()
                                                .find(|(_, r)| r.contains(origin))
                                            {
                                                st.page_press = Some(PagePress {
                                                    slot: *idx,
                                                    gate: LongPressGate::start(now, origin),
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
                                        normal_move_page(st, from, target);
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
    ) -> egui::Response {
        self.thumb_response(ui, &page.version_id, page.slot, width, selected)
            .on_hover_text("单击选定，双击预览")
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
                if let Ok(fresh) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                    for (vid, v) in version_value_map(&fresh) {
                        values.entry(vid).or_insert(v);
                    }
                }
            }
        }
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
                    if let Ok(fresh) = self.call("GET", &format!("/v1/indexes/{src}"), None) {
                        for (vid, v) in version_value_map(&fresh) {
                            values.entry(vid).or_insert(v);
                        }
                    }
                }
            }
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
            };
            light.sync_to(index);
            self.overlays.push(Overlay::Light(light));
        } else {
            let ctx = self.held_ctx(&st.pages);
            let Some((unit_id, version)) = ctx.get(&page.version_id) else {
                self.msg = "该页的版本信息未就绪，无法打开预览".into();
                return;
            };
            let (unit_id, version) = (unit_id.clone(), version.clone());
            let slot = page.slot;
            let pages = light_pages_of(&version);
            self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
            self.overlays.push(Overlay::Light(LightState {
                unit_id,
                version,
                slot,
                pages,
                index: slot,
                ctx: LightCtx::Plain,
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
            }));
        }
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

    /// Ctrl+V landing on an open deck's page wall (paste
    /// phase 2, plan §3 #211): the fragment's pages join
    /// the deck's WORKING order after the selected page
    /// (the end when nothing is selected) — the same
    /// working order the drag seam rearranges, saved
    /// through the same 另存为我的演示 channel, so the
    /// pinned deck itself is never written. Each pasted
    /// page first becomes its own block （未分类） and
    /// enters the order as a reference to that block's
    /// current version.
    pub(super) fn paste_into_deck_wall(&mut self, bytes: &[u8]) {
        let Some((seat, item, display)) = (|| {
            let SrFrame::Deck(st) = self.showroom.stack.top() else {
                return None;
            };
            let display = deck_display_pages(st);
            let seat = st
                .selected_page
                .map(|sel| (sel + 1).min(display.len()))
                .unwrap_or(display.len());
            Some((seat, st.item.clone(), display))
        })() else {
            return;
        };
        // Duplicate guard (phase 2 item 3): the whole
        // segment already sits in the working order, in
        // order — inserting it again would double it in
        // silence. Checked before anything is published,
        // so a refused paste leaves no orphan blocks.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = self.deck_pages_entity_ids(&item, &display);
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该演示中（同序），未重复插入",
                        frag.len()
                    );
                    return;
                }
            }
        }
        let (refs, total, failed) = self.paste_pages_as_refs(bytes);
        if refs.is_empty() {
            if total > 0 {
                self.say("粘贴失败：页面未能成块");
            }
            return;
        }
        let n = refs.len();
        if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
            let mut order = deck_display_pages(st);
            let at = seat.min(order.len());
            for (k, (version_id, slot)) in refs.into_iter().enumerate() {
                order.insert(
                    at + k,
                    ShowroomPage {
                        version_id,
                        slot,
                        note: String::new(),
                    },
                );
            }
            st.reorder = Some(order);
            st.selected_page = Some(at + n - 1);
            // A fresh change retires the previous save's
            // note (deck_move_page's discipline).
            st.saved_copy = None;
        }
        if failed > 0 {
            self.say(format!(
                "已插入 {n} 页到工作序（另有 {failed} 页失败）；点「另存为我的演示」生成新稿，原稿不变"
            ));
        } else {
            self.say(format!(
                "已插入 {n} 页到工作序；点「另存为我的演示」生成新稿，原稿不变"
            ));
        }
    }

    /// Ctrl+V landing on the 我的 wall — and, by the plan's
    /// §3 ruling, on the 全部 wall too (paste phase 2 item
    /// 2, user ruling 2026-12-01): a paste on a deck wall
    /// has no sequence to land in, so the fragment BECOMES
    /// a new local deck — pages to blocks, blocks to a
    /// locked page sequence, the sequence into the local
    /// library through the same composition
    /// save_reordered_copy saves through. On the 全部 wall
    /// the product still lands in 我的 (that wall mixes
    /// every zone's sources; a deck created there would
    /// have no clear home), and the completion line names
    /// the destination either way — the 明示 the plan asks
    /// for. On the 我的 wall the view switches to 本地演示
    /// so the new deck is on screen when the paste lands.
    pub(super) fn paste_create_local_deck(&mut self, bytes: &[u8], from_all: bool) {
        // Whole-sequence duplicate guard (phase 2 item 3):
        // a fragment whose page sequence exactly matches an
        // existing index's must not silently become a
        // second deck of the same pages.
        if let Some(name) = self.seq_fp_duplicate_name(bytes) {
            self.msg = format!("同样的页序已存在索引「{name}」，未重复新建");
            return;
        }
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法新建本地演示".into();
            return;
        };
        let (refs, total, failed) = self.paste_pages_as_refs(bytes);
        if refs.is_empty() {
            if total > 0 {
                self.say("粘贴失败：页面未能成块");
            }
            return;
        }
        // The name takes the clipboard's source label (the
        // #7 fragment-index naming, one object kind over):
        // a named source reads 「{source} 剪贴板演示」, an
        // unnamed one just 「剪贴板演示」.
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        let name = if source.is_empty() || source.contains("剪贴板") {
            "剪贴板演示".to_string()
        } else {
            format!("{source} 剪贴板演示")
        };
        match local.save_reordered_showroom_copy(&name, "", &refs) {
            Ok(_) => {
                if !from_all {
                    self.showroom.library_view = 4;
                }
                self.refresh_local();
                if failed > 0 {
                    self.say(format!(
                        "已新建本地演示「{name}」（{} 页，另有 {failed} 页失败），在演示厅「我的」· 本地演示",
                        refs.len()
                    ));
                } else {
                    self.say(format!(
                        "已新建本地演示「{name}」（{} 页），在演示厅「我的」· 本地演示",
                        refs.len()
                    ));
                }
            }
            Err(e) => self.msg = format!("新建本地演示失败：{e}"),
        }
    }

    /// The page-entity ids of a deck's display pages, in
    /// order — the duplicate guard's view of the working
    /// order. Version payloads resolve the way the deck
    /// light resolves them (the item's own rows first, the
    /// cached source index next); a page whose version
    /// payload cannot be had contributes "" and can never
    /// be part of a verified duplicate run.
    fn deck_pages_entity_ids(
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
        let pages: Vec<(String, usize)> = order
            .iter()
            .map(|p| (p.version_id.clone(), p.slot))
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
            match self.call("POST", &format!("/v1/shares/{sid}/accept"), Some(json!({}))) {
                Ok(_) => {
                    self.msg = "已保存到我的库".into();
                    self.refresh_all();
                }
                Err(e) => self.msg = format!("保存失败：{e}"),
            }
            return;
        }
        match self.call(
            "POST",
            "/v1/library",
            Some(json!({ "item_kind": "showroom", "item_id": item_id })),
        ) {
            Ok(_) => {
                self.msg = "已保存到我的库".into();
                self.refresh_all();
            }
            Err(e) => self.msg = format!("保存失败：{e}"),
        }
    }

    /// The index half of a showroom cache bundle: the source
    /// index's detail JSON (its resolved rows replaced by the
    /// item's pinned resolution) plus each distinct pinned block
    /// version's fragment bytes (version id, unit id, bytes, page
    /// count). None when any fetch fails — the caller then caches
    /// the assembled deck only, rather than failing the cache.
    pub(super) fn fetch_cache_bundle(
        &mut self,
        source_index_id: &str,
        item: &Value,
    ) -> Option<(Vec<u8>, Vec<(String, String, Vec<u8>, i64)>)> {
        let mut detail = self
            .call("GET", &format!("/v1/indexes/{source_index_id}"), None)
            .ok()?;
        // The bundle's blocks are the item's pinned resolution
        // (the showroom list payload carries it as the item's
        // resolved_entries), not the source index head's: the
        // cached drill-down holds the formal version. The stored
        // detail is stamped with the same rows, so offline page
        // resolution reads the pinned set too.
        //
        // Single source (N4): the rows ALWAYS come from the
        // item's own pinned resolution. When the caller's payload
        // carries no resolved rows, they are fetched from the
        // item's own face — the showroom list stamps every item
        // with its pinned rows — never from the source index
        // detail, whose rows follow the index head and can name
        // different versions than the pinned deck being cached
        // (the old fallback mixed the two into one bundle). If
        // the item's rows cannot be had either, the bundle is
        // not built (the caller caches the deck alone).
        let pinned_rows = item
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .filter(|rows| !rows.is_empty())
            .cloned()
            .or_else(|| {
                let list = self.call("GET", "/v1/showroom", None).ok()?;
                let items = list.get("items")?.as_array()?;
                let mine = items.iter().find(|it| s(it, "id") == s(item, "id"))?;
                mine.get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .filter(|rows| !rows.is_empty())
                    .cloned()
            });
        let rows = pinned_rows.clone()?;
        if let Some(rows) = &pinned_rows {
            detail["resolved_entries"] = Value::Array(rows.clone());
        }
        let mut seen: Vec<String> = Vec::new();
        let mut blocks = Vec::new();
        for entry in rows.iter() {
            let version = &entry["resolved"];
            let vid = s(version, "id");
            if vid.is_empty() || seen.contains(&vid) {
                continue;
            }
            seen.push(vid.clone());
            let frag = self
                .call("GET", &format!("/v1/versions/{vid}/fragment"), None)
                .ok()?;
            let bytes = b64d(&s(&frag, "data_base64")).ok()?;
            blocks.push((
                vid,
                s(&entry["entry"], "unit_id"),
                bytes,
                i(version, "page_count"),
            ));
        }
        if blocks.is_empty() {
            return None;
        }
        let detail_bytes = serde_json::to_vec(&detail).ok()?;
        Some((detail_bytes, blocks))
    }

    pub(super) fn cache_showroom_deck(&mut self, item: &Value) {
        if !self.require_org_online("缓存到本地") {
            return;
        }
        let source = s(item, "source_index_id");
        if source.is_empty() {
            self.msg = "该条目暂不支持缓存到本地".into();
            return;
        }
        // The cached deck is the showroom item's own export —
        // its pinned commit with publish pins applied — not the
        // source index's current main head: the cache holds the
        // formal version, so it must not drift with the index.
        let data = match self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(item, "id")),
            Some(json!({ "kind": "personal" })),
        ) {
            Ok(d) => d,
            Err(e) => {
                self.msg = format!("缓存失败：{e}");
                return;
            }
        };
        let Ok(bytes) = b64d(&s(&data, "data_base64")) else {
            self.msg = "缓存失败：导出数据损坏".into();
            return;
        };
        // 缓存 = 索引 + 内容块（页面）(the user's definition, T1):
        // the assembled deck alone is not the cache — the bundle
        // also carries the source index and its blocks, so the
        // cached deck opens and drills down offline.
        match self.fetch_cache_bundle(&source, item) {
            Some((index_json, blocks)) => self.cache_deck_bundle(
                &format!("sr_{}", s(item, "id")),
                &s(item, "title"),
                &bytes,
                i(&data, "page_count"),
                &source,
                &index_json,
                &blocks,
                &item_pin_fingerprint(item),
            ),
            None => self.cache_deck(
                &format!("sr_{}", s(item, "id")),
                &s(item, "title"),
                &bytes,
                i(&data, "page_count"),
            ),
        }
    }

    pub(super) fn library_view(&mut self, ui: &mut egui::Ui) {
        let section = self.showroom.library_view;
        // Group emptiness, read up front (user feedback
        // 2026-11-30): in the all-groups view (section 0) the
        // 18px separator between two groups is added only when
        // BOTH neighbouring groups render cards. An empty group
        // draws nothing, so the old unconditional separators
        // stacked up and pushed the first visible card 18/36/
        // 54px below the page top (e.g. with an empty 收藏
        // group). Single-group views never added separators
        // and are unchanged.
        let fav_nonempty = !self.library_refs.is_empty();
        let cache_nonempty = !self.cache_entries.is_empty();
        let asm_nonempty = !self.my_assemblies.is_empty();
        let local_nonempty = !self.local_showroom.is_empty();
        egui::ScrollArea::vertical()
            .id_salt("showroom-library")
            .show(ui, |ui| {
                if section == 0 || section == 1 {
                    self.showroom_cards(
                        ui,
                        &self.library_refs.clone(),
                        |app, ui, e, width| {
                            let item_id = s(e, "item_id");
                            let cover = app.library_cover(&item_id);
                            let selected = app.showroom.selected_card.as_deref()
                                == Some(item_id.as_str())
                                || app.showroom.multi.contains(&item_id);
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &s(e, "title"),
                                &cover,
                                selected,
                                CardVariant::Normal,
                                |app, ui| {
                                    let pages = app
                                        .showroom_live
                                        .iter()
                                        .find(|it| s(it, "id") == item_id)
                                        .map(|it| showroom_pages(it).len() as i64)
                                        .filter(|n| *n > 0);
                                    card_tag_row(ui, pages, |ui| {
                                        if s(&e, "item_kind") == "showroom"
                                            && !app.org_online()
                                            && !app.sr_bundle_cached(&item_id)
                                        {
                                            // Offline with no complete
                                            // local bundle (T3 ruling):
                                            // a status chip, not an
                                            // action — opening would
                                            // land on an empty deck.
                                            chip(
                                                ui,
                                                "离线不可用",
                                                palette_color(CHIP_ORANGE_FG),
                                                CHIP_ORANGE_BG,
                                            );
                                        }
                                        let folder = s(&e, "folder");
                                        if !folder.is_empty() {
                                            ui.label(
                                                egui::RichText::new(folder).small().weak(),
                                            );
                                        }
                                    });
                                },
                            );
                            // Prototype #3 card form: no visible
                            // buttons on the card — single click
                            // selects, double click opens the deck
                            // (the plaza card's interaction, reused).
                            // The meta the prototype folds into the
                            // card tooltip (folder · added time)
                            // rides the cover hover text.
                            let folder = s(&e, "folder");
                            let hover = if folder.is_empty() {
                                fmt_time(i(&e, "added_ms"))
                            } else {
                                format!("{} · {}", folder, fmt_time(i(&e, "added_ms")))
                            };
                            let response = ui
                                .interact(
                                    cover_rect,
                                    ui.scope_id().with(("library", &item_id)),
                                    egui::Sense::click(),
                                )
                                .on_hover_text(hover);
                            if response.double_clicked()
                                && app.share_ref_openable(e, &item_id)
                            {
                                let kind = s(&e, "item_kind");
                                let title = s(&e, "title");
                                app.open_shared_ref(&kind, &item_id, &title);
                            } else if response.clicked() {
                                // The shared selection
                                // model over this group's
                                // own order (the refs list).
                                let mods = ui.input(|i| i.modifiers);
                                let order: Vec<String> = app
                                    .library_refs
                                    .iter()
                                    .map(|x| s(x, "item_id"))
                                    .collect();
                                app.showroom.select_click(&order, &item_id, mods);
                            }
                        },
                    );
                }
                if section == 0 || section == 2 {
                    if section == 0 && fav_nonempty && cache_nonempty {
                        ui.add_space(18.0);
                    }
                    self.showroom_cards(
                        ui,
                        &self.cache_entries.clone(),
                        |app, ui, e, width| {
                            let key = s(&e, "key");
                            let cover = app.cache_cover(e);
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &s(e, "title"),
                                &cover,
                                false,
                                CardVariant::Normal,
                                |app, ui| {
                                    card_tag_row(ui, Some(i(&e, "page_count")), |ui| {
                                        if e.get("stale").and_then(|v| v.as_bool())
                                            == Some(true)
                                        {
                                            chip(
                                                ui,
                                                "已过期",
                                                palette_color(ROSE),
                                                ROSE_SOFT_BG,
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    "正式版已更新或条目已下架",
                                                )
                                                .small()
                                                .weak(),
                                            );
                                        }
                                        ui.label(
                                            egui::RichText::new(fmt_time(i(
                                                &e, "cached_ms",
                                            )))
                                            .small()
                                            .weak(),
                                        );
                                    });
                                },
                            );
                            // Prototype #3 card form: no visible
                            // buttons — double click opens the
                            // cached deck (the card's primary
                            // action). Cache removal lives in the
                            // content cache list, not on this card.
                            let response = ui.interact(
                                cover_rect,
                                ui.scope_id().with(("library-cache", &key)),
                                egui::Sense::click(),
                            );
                            if response.double_clicked() {
                                if let Some(item_id) = key.strip_prefix("sr_") {
                                    app.open_deck_for_ref(
                                        "showroom",
                                        item_id,
                                        &s(&e, "title"),
                                    );
                                } else {
                                    app.open_cache(&key);
                                }
                            }
                        },
                    );
                }
                if section == 0 || section == 3 {
                    if section == 0 && cache_nonempty && asm_nonempty {
                        ui.add_space(18.0);
                    }
                    self.showroom_cards(
                        ui,
                        &self.my_assemblies.clone(),
                        |app, ui, a, width| {
                            let aid = s(&a, "id");
                            let cover = s(&a, "cover");
                            let variant = if app.user.is_some() {
                                CardVariant::Mine
                            } else {
                                CardVariant::Normal
                            };
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &s(a, "name"),
                                &cover,
                                false,
                                variant,
                                |app, ui| {
                                    card_tag_row(ui, None, |ui| {
                                        chip(
                                            ui,
                                            &format!("{} 个条目", i(&a, "entry_count")),
                                            palette_color(CHIP_GRAY_FG),
                                            CHIP_GRAY_BG,
                                        );
                                        ui.label(
                                            egui::RichText::new(fmt_time(i(
                                                &a, "created_ms",
                                            )))
                                            .small()
                                            .weak(),
                                        );
                                    });
                                },
                            );
                            // Prototype #3 card form: no visible
                            // buttons — double click runs the
                            // card's only action, caching the
                            // assembly deck locally (it then
                            // opens from the 本地缓存 group).
                            let response = ui.interact(
                                cover_rect,
                                ui.scope_id().with(("library-assembly", &aid)),
                                egui::Sense::click(),
                            );
                            if response.double_clicked() {
                                let name = s(&a, "name");
                                match app.call(
                                    "POST",
                                    &format!("/v1/assemblies/{aid}/export"),
                                    Some(json!({ "kind": "personal" })),
                                ) {
                                    Ok(v) => {
                                        if let Some(data) =
                                            v.get("data_base64").and_then(|x| x.as_str())
                                        {
                                            if let Ok(bytes) = b64d(data) {
                                                let pages = i(&v, "page_count");
                                                app.cache_deck(&aid, &name, &bytes, pages);
                                            }
                                        }
                                    }
                                    Err(e) => app.msg = format!("缓存失败：{e}"),
                                }
                            }
                        },
                    );
                }
                if section == 0 || section == 4 {
                    if section == 0 && asm_nonempty && local_nonempty {
                        ui.add_space(18.0);
                    }
                    // 本地演示: this library's own showroom rows
                    // (local_showroom, fed by refresh_local).
                    self.showroom_cards(
                        ui,
                        &self.local_showroom.clone(),
                        Self::showroom_local_card,
                    );
                }
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    /// One 本地演示 card — the library zone's own showroom
    /// rows. Extracted verbatim from library_view's inline
    /// closure so the 全部 wall dispatches library-owned
    /// entries to the very same card (user ruling
    /// 2026-11-30); behaviour is the closure's, unchanged.
    pub(super) fn showroom_local_card(&mut self, ui: &mut egui::Ui, e: &Value, width: f32) {
        // Cover: the item's pinned first
        // resolved version; the plaza helper
        // reads showroom_live only, so local
        // rows fall back to the source index's
        // cover here.
        let cover = e["resolved_entries"]
            .as_array()
            .and_then(|a| a.first())
            .map(|en| s(&en["resolved"], "id"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                self.index_covers
                    .get(&s(e, "source_index_id"))
                    .cloned()
                    .unwrap_or_default()
            });
        let lid = s(e, "id");
        let selected = self.showroom.selected_card.as_deref() == Some(lid.as_str())
            || self.showroom.multi.contains(&lid);
        let cover_rect = self.showroom_card(
            ui,
            width,
            &s(e, "title"),
            &cover,
            selected,
            self.card_mine(&s(e, "submitted_by")),
            |app, ui| {
                let pages = showroom_pages(e).len() as i64;
                card_tag_row(ui, (pages > 0).then_some(pages), |ui| {
                    src_zone_chip(ui, e);
                    match s(e, "state").as_str() {
                        "pending" => chip(
                            ui,
                            "待审",
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        ),
                        "rejected" => chip(
                            ui,
                            "已驳回",
                            palette_color(ROSE),
                            ROSE_SOFT_BG,
                        ),
                        _ => chip(
                            ui,
                            "正式版",
                            palette_color(CHIP_GREEN_FG),
                            CHIP_GREEN_BG,
                        ),
                    }
                    // The 全部 wall (#10) drops this line
                    // (user ruling 2026-12-01): the card
                    // there already carries its source
                    // chip, so the 「演示厅 ·」 prefix is
                    // noise. The library wall (zone
                    // "library") keeps the line as-is.
                    // Skipping the label leaves no gap:
                    // the tag row's remaining items flow
                    // together in the same horizontal.
                    if app.showroom.zone != "all" {
                        ui.label(
                            egui::RichText::new(format!("演示厅 · {}", s(e, "submitted_by")))
                                .size(10.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
            },
        );
        // Selection takes the real value
        // (the unified card's selected
        // state): a click on the cover marks
        // the card, and the bottom bar's
        // delete resolves it through the
        // same showroom target its own 删除
        // action uses.
        let response = ui.interact(
            cover_rect,
            ui.scope_id().with(("library-local", &lid)),
            egui::Sense::click(),
        );
        response.context_menu(|ui| {
            if ui.button("打开详情").clicked() {
                self.open_showroom_deck(e);
            }
            if ui.button("开始演示").clicked() {
                self.open_showroom_deck(e);
                if !self.present_via_deckcraft(
                    &s(e, "id"),
                    &s(e, "title"),
                    DcMode::Play,
                    0,
                ) {
                    self.start_present_from_deck(ui);
                }
            }
            let src = s(e, "source_index_id");
            if !src.is_empty() && ui.button("申请公开").clicked() {
                let title = s(e, "title");
                self.open_push_dialog(&src, &title);
            }
            if ui.button("删除").clicked() {
                self.trash_add("showroom", &s(e, "id"));
            }
        });
        if response.double_clicked() {
            self.open_showroom_deck(e);
        } else if response.clicked() {
            // The shared selection model: in the 全部
            // zone the range reads the merged wall order;
            // in the library zone this group's own order.
            let mods = ui.input(|i| i.modifiers);
            let order = if self.showroom.zone == "all" {
                self.sr_wall_order()
            } else {
                self.local_showroom.iter().map(|x| s(x, "id")).collect()
            };
            self.showroom.select_click(&order, &lid, mods);
        }
    }

    pub(super) fn inbox_view(&mut self, ui: &mut egui::Ui) {
        let items = self.inbox_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-inbox")
            .show(ui, |ui| {
                // Pending LAN shares （待保存） sit above the
                // server-share wall (lan_share.rs).
                self.lan_pending_section(ui);
                self.showroom_cards(
                    ui,
                    &items,
                    Self::showroom_shared_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    pub(super) fn showroom_shared_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let title = s(item, "title");
        let id = s(item, "item_id");
        let cover = self.showroom_cover(&id);
        let saved = self.share_in_library(item);
        let cover_response = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            self.showroom.selected_card.as_deref() == Some(id.as_str())
                || self.showroom.multi.contains(&id),
            CardVariant::Normal,
            |app, ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {}",
                        s(item, "from_name"),
                        fmt_time(i(item, "created_ms"))
                    ))
                    .small()
                    .weak(),
                );
                let note = s(item, "note");
                if !note.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("{}：{note}", tr("分享说明")))
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                let offline = item["item_kind"] == "showroom"
                    && !app.org_online()
                    && !app.sr_bundle_cached(&id);
                let pages = showroom_pages(item).len() as i64;
                card_tag_row(ui, (pages > 0).then_some(pages), |ui| {
                    src_zone_chip(ui, item);
                    if offline {
                        // Offline with no complete local bundle
                        // (T3 ruling): a status chip instead of
                        // the action row. Non-showroom shares
                        // keep their save action — the bundle
                        // test only speaks for showroom decks.
                        chip(
                            ui,
                            "离线不可用",
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    } else if saved {
                        chip(
                            ui,
                            "已在我的库",
                            palette_color(CHIP_GRAY_FG),
                            CHIP_GRAY_BG,
                        );
                    }
                });
                if !offline {
                    ui.horizontal_wrapped(|ui| {
                        let kind = s(item, "item_kind");
                        if (kind == "showroom"
                            || ((kind == "unit" || kind == "index") && app.org_online()))
                            && ui.small_button("打开详情").clicked()
                        {
                            app.open_shared_ref(&kind, &id, &title);
                        }
                        if item["item_kind"] == "product"
                            && app.org_online()
                            && ui.small_button("打开详情").clicked()
                        {
                            app.open_shared_product(&id);
                        }
                        if !saved
                            && app.org_online()
                            && ui.small_button("保存到我的库").clicked()
                        {
                            let sid = s(item, "id");
                            app.open_pull_dialog(item, Some(sid));
                        }
                    });
                }
            },
        );
        let response = ui.interact(
            cover_response,
            ui.scope_id().with(("share", s(item, "id"))),
            egui::Sense::click(),
        );
        if response.double_clicked() && self.share_ref_openable(item, &id) {
            let kind = s(item, "item_kind");
            self.open_shared_ref(&kind, &id, &title);
        } else if response.double_clicked()
            && item["item_kind"] == "product"
            && self.org_online()
        {
            self.open_shared_product(&id);
        } else if response.clicked() {
            // The shared selection model: this card had no
            // click selection at all — a plain click now
            // selects like every other wall (the deck bar's
            // count and views read the same fields).
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }

    pub(super) fn groups_view(&mut self, ui: &mut egui::Ui) {
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let Some(space) = self.active_showroom_group().cloned() else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("showroom-groups")
            .show(ui, |ui| {
                let head_top = ui.cursor().min.y;
                let g = space.get("group").cloned().unwrap_or(json!({}));
                let gid = s(&g, "id");
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 组长 {}",
                        s(&g, "name"),
                        s(&g, "owner_name")
                    ))
                    .strong(),
                );
                let members = g
                    .get("members")
                    .and_then(|m| m.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|m| s(m, "name"))
                            .collect::<Vec<_>>()
                            .join("、")
                    })
                    .unwrap_or_default();
                ui.label(
                    egui::RichText::new(format!("成员：{members}"))
                        .small()
                        .weak(),
                );
                // owner can add members
                if s(&g, "owner_id") == self.my_id {
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(format!("tm_{gid}"))
                            .selected_text(
                                users
                                    .iter()
                                    .find(|u| s(u, "id") == self.team_member_pick)
                                    .map(|u| s(u, "display_name"))
                                    .unwrap_or_else(|| "选择同事".into()),
                            )
                            .show_ui(ui, |ui| {
                                for u in &users {
                                    ui.selectable_value(
                                        &mut self.team_member_pick,
                                        s(u, "id"),
                                        s(u, "display_name"),
                                    );
                                }
                            });
                        if ui
                            .add_enabled(
                                !self.team_member_pick.is_empty(),
                                egui::Button::new("加成员").small(),
                            )
                            .clicked()
                            && self.require_org_online("添加成员")
                        {
                            let pick = self.team_member_pick.clone();
                            match self.call(
                                "POST",
                                &format!("/v1/custom-groups/{gid}/members"),
                                Some(json!({ "user_id": pick })),
                            ) {
                                Ok(_) => {
                                    self.msg = "成员已加入".into();
                                    self.refresh_all();
                                }
                                Err(e) => self.msg = format!("加成员失败：{e}"),
                            }
                        }
                    });
                }
                // The group header above the cards is
                // content for the blank-click test, never
                // background (its member picker must not
                // read as a wall click).
                let clip = ui.clip_rect();
                self.showroom.frame_rects.push(egui::Rect::from_min_max(
                    egui::pos2(clip.min.x, head_top),
                    egui::pos2(clip.max.x, ui.cursor().min.y),
                ));
                ui.add_space(12.0);
                let items = space["items"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                self.showroom_cards(
                    ui,
                    items,
                    Self::showroom_shared_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    /// Showroom content slot, including the optional review queue.
    pub(super) fn sr_main_body(&mut self, ui: &mut egui::Ui) {
        if self.showroom.zone == "plaza"
            && matches!(self.showroom.stack.top(), SrFrame::Wall)
            && self.role() == "super"
            && (!self.showroom_pending.is_empty() || !self.submissions_pending.is_empty())
        {
            let review_height = ui.available_height() * 0.28;
            egui::Panel::bottom("showroom_review")
                .exact_size(review_height)
                .show(ui, |ui| self.sr_review_body(ui));
        }
        body_frame().show(ui, |ui| self.showroom_body(ui));
    }

    /// Review queue below the showroom wall for super admins.
    pub(super) fn sr_review_body(&mut self, ui: &mut egui::Ui) {
        egui::Frame::NONE
            .fill(palette_color(APP_BG))
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 20,
                bottom: 16,
            })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("待审队列"))
                            .size(15.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(10.0);
                    for sub in self.submissions_pending.clone() {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&sub, "title")).strong());
                            ui.label(format!("提交人 {}", s(&sub, "submitter_name")));
                            ui.label(tr("提交包"));
                            if ui.button(tr("查看内容")).clicked() {
                                // F1: the package preview lives in
                                // the approval queue as a detail
                                // frame — jump there with the frame
                                // already pushed.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.review.stack.push(ReviewFrame::Submission(
                                    SubmissionDetailState {
                                        sub_id: s(&sub, "id"),
                                        manifest: None,
                                        loaded: false,
                                        load_error: String::new(),
                                        reject_open: false,
                                        reject_text: String::new(),
                                    },
                                ));
                            }
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿") {
                                self.review_submission_act(&s(&sub, "id"), "live", "");
                            }
                            if ui.button("驳回").clicked() {
                                // Rejection needs a reason — continue
                                // in the approval queue, whose
                                // submission cards carry the form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.sub_reject = Some((s(&sub, "id"), String::new()));
                            }
                        });
                    }
                    for item in self.showroom_pending.clone() {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&item, "title")).strong());
                            ui.label(format!("提交人 {}", s(&item, "submitted_by")));
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿")
                            {
                                let _ = self.call(
                                    "POST",
                                    &format!("/v1/showroom/{}/review", s(&item, "id")),
                                    Some(json!({ "state": "live" })),
                                );
                                self.refresh_all();
                            }
                            if ui.button("驳回").clicked() {
                                // A rejection now requires a reason
                                // (server-enforced) — continue in the
                                // approval queue's detail frame, which
                                // carries the reason form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) = sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review
                                    .stack
                                    .push(ReviewFrame::Detail(ReviewDetailState {
                                        item_id: s(&item, "id"),
                                        reject_open: true,
                                        reject_text: String::new(),
                                        deck: None,
                                        deck_loaded: false,
                                    }));
                            }
                        });
                    }
                });
            });
    }

    pub(super) fn find_showroom_item(&self, id: &str) -> Option<Value> {
        self.showroom_pending
            .iter()
            .chain(self.review.records.iter())
            .chain(self.showroom_live.iter())
            .chain(self.local_showroom.iter())
            .find(|x| s(x, "id") == id)
            .cloned()
    }

    /// The selection id a merged （全部-zone) entry answers
    /// to: share-shaped entries key on the shared item,
    /// everything else on its own row id — the id space
    /// `selected_card` / `multi` live in.
    pub(super) fn sr_entry_sel_id(item: &Value) -> String {
        match s(item, "_zone").as_str() {
            "inbox" | "groups" => s(item, "item_id"),
            _ => s(item, "id"),
        }
    }

    /// The plaza wall's items (showroom_wall's own folder
    /// filter), shared by the wall render and the
    /// selection display order.
    pub(super) fn plaza_wall_items(&self) -> Vec<Value> {
        self.showroom_live
            .iter()
            .filter(|item| {
                self.folder_filter_ok(
                    &self.showroom.folder,
                    &self.plaza_folder_of(&s(item, "id")),
                )
            })
            .cloned()
            .collect()
    }

    /// Whether an inbox share already sits in my library:
    /// the server's own in_library flag, or a library entry
    /// pointing at the same item — the one predicate behind
    /// the inbox card's 已在我的库 chip and the sidebar's
    /// 待保存 count (user ruling 2026-11-30).
    pub(super) fn share_in_library(&self, item: &Value) -> bool {
        item["in_library"] == true
            || self
                .library_refs
                .iter()
                .any(|entry| entry["item_id"] == item["item_id"])
    }

    /// Inbox shares not yet saved into my library — the
    /// prototype's unsavedInbox count behind 待保存 · N.
    pub(super) fn inbox_unsaved_count(&self) -> usize {
        self.inbox
            .iter()
            .filter(|item| !self.share_in_library(item))
            .count()
    }

    /// The inbox wall's items (inbox_view's own source
    /// filter, plus the 待保存 unsaved-only filter when the
    /// sidebar toggle is on), shared by the wall render and
    /// the selection display order.
    pub(super) fn inbox_wall_items(&self) -> Vec<Value> {
        self.inbox
            .iter()
            .filter(|item| Self::share_matches_source(item, self.showroom.share_source))
            .filter(|item| !self.showroom.inbox_unsaved_only || !self.share_in_library(item))
            .cloned()
            .collect()
    }

    /// The 全部 wall's items under the sidebar zone filter
    /// and search (all_wall's own filter), shared by the
    /// wall render and the selection display order.
    pub(super) fn all_wall_items(&self) -> Vec<Value> {
        let filter = self.showroom.all_filter;
        let query = self.showroom.all_search.trim().to_lowercase();
        self.all_zone_entries_cached()
            .iter()
            .filter(|e| match filter {
                1 => s(e, "_zone") == "plaza",
                2 => s(e, "_zone") == "library",
                3 => s(e, "_zone") == "inbox",
                4 => s(e, "_zone") == "groups",
                _ => true,
            })
            .filter(|e| query.is_empty() || s(e, "title").to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// Display-order selection ids of the merged showroom
    /// walls (plaza / 全部 / inbox / groups, by zone): the
    /// Shift+click range reads it. The library zone's
    /// groups keep their own orders (the refs list, the
    /// local rows) at their click sites.
    pub(super) fn sr_wall_order(&self) -> Vec<String> {
        match self.showroom.zone.as_str() {
            "all" => self
                .all_wall_items()
                .iter()
                .map(Self::sr_entry_sel_id)
                .collect(),
            "inbox" => self
                .inbox_wall_items()
                .iter()
                .map(|x| s(x, "item_id"))
                .collect(),
            "groups" => self
                .active_showroom_group()
                .and_then(|space| space["items"].as_array())
                .map(|items| items.iter().map(|x| s(x, "item_id")).collect())
                .unwrap_or_default(),
            _ => self
                .plaza_wall_items()
                .iter()
                .map(|x| s(x, "id"))
                .collect(),
        }
    }

    /// Resolve a wall selection id to the deck the deck
    /// bar's views play: the live / local / pending item
    /// of that id, else the inbox or group share record
    /// carrying it as its item_id (a share record carries
    /// its own resolved page list — showroom_pages reads
    /// it, the same call the shared card's page count
    /// uses).
    pub(super) fn sr_resolve_item(&self, id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(id) {
            return Some(item);
        }
        self.inbox
            .iter()
            .find(|x| s(x, "item_id") == id)
            .cloned()
            .or_else(|| {
                self.group_spaces.iter().find_map(|space| {
                    space["items"]
                        .as_array()?
                        .iter()
                        .find(|x| s(x, "item_id") == id)
                        .cloned()
                })
            })
    }

    pub(super) fn showroom_body(&mut self, ui: &mut egui::Ui) {
        // Frame-state take-out, same pattern as content/index.
        // The deck view carries its own header (title + icon
        // actions); no "演示厅" heading above it (James 2026-11-15).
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

    /// The 全部 wall's merged entries, through the
    /// shared cache (`all_zone_cache`): while the four
    /// source lists stand, every caller — the sidebar
    /// counts, the wall list, the selection order, the
    /// deck-bar delete resolution — reads the one merge
    /// computed by `compute_all_zone_entries`; any source
    /// change (a refresh replacing a list, an in-place
    /// edit) changes the fingerprint and the next read
    /// recomputes. This owned-Vec form serves the
    /// on-demand callers; the per-frame callers read the
    /// cache through `all_zone_entries_cached` directly,
    /// without cloning the list.
    pub(super) fn all_zone_entries(&self) -> Vec<Value> {
        self.all_zone_entries_cached().as_ref().clone()
    }

    /// The cached merge itself, shared by Rc: see
    /// `all_zone_entries`.
    pub(super) fn all_zone_entries_cached(&self) -> std::rc::Rc<Vec<Value>> {
        let fingerprint = self.all_zone_sources_fingerprint();
        if let Some((cached_fingerprint, entries)) = &*self.all_zone_cache.borrow() {
            if *cached_fingerprint == fingerprint {
                return entries.clone();
            }
        }
        let entries = std::rc::Rc::new(self.compute_all_zone_entries());
        *self.all_zone_cache.borrow_mut() = Some((fingerprint, entries.clone()));
        entries
    }

    /// Content fingerprint of the four 全部 source
    /// lists: a structural FNV-1a walk over every record
    /// (the group spaces' nested items included), so any
    /// change to any source changes the fingerprint. The
    /// walk allocates nothing apart from number
    /// formatting and is far cheaper than the merge it
    /// guards (four lists cloned, stamped, deduped and
    /// sorted).
    pub(super) fn all_zone_sources_fingerprint(&self) -> u64 {
        fn byte(hash: &mut u64, b: u8) {
            *hash ^= u64::from(b);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        fn bytes(hash: &mut u64, bs: &[u8]) {
            for &b in bs {
                byte(hash, b);
            }
        }
        fn num(hash: &mut u64, n: u64) {
            bytes(hash, &n.to_le_bytes());
        }
        fn value(hash: &mut u64, v: &Value) {
            match v {
                Value::Null => byte(hash, 0),
                Value::Bool(b) => {
                    byte(hash, 1);
                    byte(hash, u8::from(*b));
                }
                Value::Number(n) => {
                    byte(hash, 2);
                    bytes(hash, n.to_string().as_bytes());
                    byte(hash, 0xff);
                }
                Value::String(t) => {
                    byte(hash, 3);
                    num(hash, t.len() as u64);
                    bytes(hash, t.as_bytes());
                }
                Value::Array(items) => {
                    byte(hash, 4);
                    num(hash, items.len() as u64);
                    for item in items {
                        value(hash, item);
                    }
                }
                Value::Object(map) => {
                    byte(hash, 5);
                    num(hash, map.len() as u64);
                    for (k, item) in map {
                        num(hash, k.len() as u64);
                        bytes(hash, k.as_bytes());
                        value(hash, item);
                    }
                }
            }
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for list in [
            &self.local_showroom,
            &self.group_spaces,
            &self.inbox,
            &self.showroom_live,
        ] {
            num(&mut hash, list.len() as u64);
            for item in list {
                value(&mut hash, item);
            }
            num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        }
        hash
    }

    /// The 全部 wall's merged entries (user ruling
    /// 2026-11-30): the four zones' loaded showroom entries
    /// in one list, deduped by entry id — a share record's
    /// entry id is its `item_id`, the other lists carry it
    /// in `id`. Ownership priority 我的 > 群组 > 分享 >
    /// 公共: the highest-priority zone's record wins, and
    /// the winner is stamped with `_zone` / `_src` so the
    /// wall renders it with its owning zone's card and the
    /// tag row carries the source chip. Sorted newest first
    /// (updated_ms when a record carries one, else
    /// created_ms — no list's records carry an updated
    /// stamp today). The library zone contributes its own
    /// showroom rows (local_showroom): its 收藏 are
    /// references into the other zones' entries (already
    /// represented by the owning records), and its 缓存 /
    /// 组装 are a local cache list and assembly records,
    /// not showroom entries.
    pub(super) fn compute_all_zone_entries(&self) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = Vec::new();
        let mut push = |item: &Value, id: String, zone: &str, label: &str| {
            if id.is_empty() || !seen.insert(id) {
                return;
            }
            let mut entry = item.clone();
            entry["_zone"] = json!(zone);
            entry["_src"] = json!(label);
            out.push(entry);
        };
        for item in &self.local_showroom {
            let id = s(item, "id");
            push(item, id, "library", "我的");
        }
        for space in &self.group_spaces {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    let id = s(item, "item_id");
                    push(item, id, "groups", "群组");
                }
            }
        }
        for item in &self.inbox {
            let id = s(item, "item_id");
            push(item, id, "inbox", "分享");
        }
        for item in &self.showroom_live {
            let id = s(item, "id");
            push(item, id, "plaza", "公共");
        }
        out.sort_by(|a, b| {
            let key = |e: &Value| {
                let updated = i(e, "updated_ms");
                if updated > 0 {
                    updated
                } else {
                    i(e, "created_ms")
                }
            };
            key(b).cmp(&key(a))
        });
        out
    }

    /// Per-filter entry counts for the 全部 sidebar rows,
    /// after the wall's dedupe: [全部, 公共, 我的, 分享,
    /// 群组].
    pub(super) fn all_zone_counts(&self) -> [usize; 5] {
        let entries = self.all_zone_entries_cached();
        let mut counts = [0usize; 5];
        counts[0] = entries.len();
        for e in entries.iter() {
            match s(e, "_zone").as_str() {
                "plaza" => counts[1] += 1,
                "library" => counts[2] += 1,
                "inbox" => counts[3] += 1,
                "groups" => counts[4] += 1,
                _ => {}
            }
        }
        counts
    }

    /// The 全部 wall: the merged entries under the sidebar's
    /// zone filter and search text. No zone heading — the
    /// content area never names zones (user ruling
    /// 2026-11-24); each card's source chip carries its
    /// zone instead.
    pub(super) fn all_wall(&mut self, ui: &mut egui::Ui) {
        let items = self.all_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-all")
            .show(ui, |ui| {
                self.showroom_cards(ui, &items, Self::showroom_all_card);
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    /// One card on the 全部 wall: dispatched to the owning
    /// zone's own card, so the entry keeps its zone's action
    /// set and delete semantics (user ruling 2026-11-30).
    pub(super) fn showroom_all_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        match s(item, "_zone").as_str() {
            "library" => self.showroom_local_card(ui, item, width),
            "inbox" | "groups" => self.showroom_shared_card(ui, item, width),
            _ => self.showroom_plaza_card(ui, item, width),
        }
    }

    /// The zone wall (root frame body): the plaza card grid,
    /// the 全部 merged wall, or the library / inbox / groups
    /// sub-view for the zone.
    pub(super) fn showroom_wall(&mut self, ui: &mut egui::Ui) {
        // Per-frame content rects for the blank-click hit
        // test: showroom_card pushes every card it builds.
        self.showroom.frame_rects.clear();
        // No zone-name heading here: content areas never display
        // board/zone names (user ruling 2026-11-24); the sidebar
        // segmented control already says which zone this is.
        if self.deep_source == Some(Page::Home) {
            ui.horizontal(|ui| {
                if text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0) {
                    self.deep_source = None;
                    self.page = Page::Home;
                }
            });
            ui.add_space(4.0);
        }
        if self.anon_active() && self.showroom.zone == "plaza" {
            ui.label(
                egui::RichText::new(tr("匿名连接：仅显示公开内容，发布与审批需实名登录"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(4.0);
        }
        if self.showroom.zone == "all" {
            self.all_wall(ui);
            return;
        }
        if self.showroom.zone == "library" {
            self.library_view(ui);
            return;
        }
        if self.showroom.zone == "inbox" {
            self.inbox_view(ui);
            return;
        }
        if self.showroom.zone == "groups" {
            self.groups_view(ui);
            return;
        }
        // Plaza folder filtering is by the item's OWN folder
        // assignment (option (a), 2026-11-25): the sidebar's
        // "showroom"-scope folders are the plaza's own tree, so
        // filtering by the source index's folder — a disjoint
        // id space since sidebar isolation — could only ever
        // empty the wall. 全部 (None) passes everything;
        // unassigned items pass only there.
        let items = self.plaza_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-plaza")
            .show(ui, |ui| {
                self.showroom_cards(
                    ui,
                    &items,
                    Self::showroom_plaza_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    pub(super) fn showroom_plaza_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let id = s(item, "id");
        let title = s(item, "title");
        let cover = self.showroom_cover(&id);
        let selected = self.showroom.selected_card.as_deref() == Some(id.as_str())
            || self.showroom.multi.contains(&id);
        let cover_rect = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            selected,
            self.card_mine(&s(item, "submitted_by")),
            |app, ui| {
                let intro = s(item, "intro");
                if !intro.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(intro).small().weak()).truncate(),
                    );
                }
                let pages = showroom_pages(item).len() as i64;
                if !app.org_online() && !app.sr_bundle_cached(&id) {
                    // Offline with no complete local bundle (T3
                    // ruling): the tag row carries the status
                    // instead of the action row — every action
                    // here would land on an empty deck or a
                    // failed request. The cover and title stay
                    // as they are.
                    card_tag_row(ui, Some(pages), |ui| {
                        src_zone_chip(ui, item);
                        chip(
                            ui,
                            "离线不可用",
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    });
                    return;
                }
                card_tag_row(ui, Some(pages), |ui| {
                    src_zone_chip(ui, item);
                });
                ui.horizontal_wrapped(|ui| {
                if ui.small_button("打开详情").clicked() {
                    app.open_showroom_deck(item);
                }
                if ui.small_button("开始演示").clicked() {
                    // The deck frame stays as the return context;
                    // presenting tries the hosted show, then
                    // DeckCraft, and the built-in presenter is the
                    // fallback when neither engine could start it.
                    app.open_showroom_deck(item);
                    if !app.present_via_deckcraft(&id, &title, DcMode::Play, 0) {
                        app.start_present_from_deck(ui);
                    }
                }
                if app.org_online()
                    && !app
                        .library_refs
                        .iter()
                        .any(|entry| entry["item_id"] == item["id"])
                    && ui.small_button("保存到我的库").clicked()
                {
                    app.open_pull_dialog(item, None);
                }
                if app.org_online() && !s(item, "source_index_id").is_empty() {
                    let key = format!("sr_{id}");
                    let cached = app.cache_entries.iter().any(|entry| entry["key"] == key);
                    let label = if cached {
                        "已缓存（点击更新缓存）"
                    } else {
                        "缓存到本地"
                    };
                    if app.tool_slot(ui, true, cached, label, ChromeIcon::Download) {
                        app.cache_showroom_deck(item);
                    }
                }
                if app.org_online()
                    && (app.role() == "super"
                        || app
                            .user
                            .as_ref()
                            .is_some_and(|u| s(u, "id") == s(item, "submitted_by_id")))
                {
                    if text_action(ui, "删除", palette_color(BADGE_BAD_FG), 12.0) {
                        app.trash_add("showroom", &id);
                    }
                }
            });
        });
        let response = ui
            .interact(
                cover_rect,
                ui.scope_id().with(("plaza", &id)),
                egui::Sense::click(),
            )
            .on_hover_text(format!(
                "{} · {}",
                s(item, "submitted_by"),
                fmt_time(i(item, "created_ms"))
            ));
        // Move-to-folder (option (a) intake): a right-click menu
        // on the cover — the same response that takes the card's
        // click/double-click, and the same context-menu form the
        // sidebar folder rows use. The assignment is local state,
        // so the menu is offered offline and on cache-backfilled
        // cards too. The pick is captured and applied after the
        // menu closes (the folder_tree discipline).
        let mut move_pick: Option<String> = None;
        response.context_menu(|ui| {
            ui.menu_button("移动到文件夹", |ui| {
                let cur = self.plaza_folder_of(&id);
                let mut pick = |ui: &mut egui::Ui, target: &str, label: String| {
                    let text = if cur == target {
                        format!("✓ {label}")
                    } else {
                        label
                    };
                    if ui.button(text).clicked() {
                        move_pick = Some(target.to_string());
                        ui.close();
                    }
                };
                pick(ui, "", "无文件夹（仅在「全部」显示）".to_string());
                let options = self.plaza_folder_options();
                if !options.is_empty() {
                    ui.separator();
                    for (fid, name, depth) in options {
                        pick(
                            ui,
                            &fid,
                            format!("{}{name}", "　".repeat(depth)),
                        );
                    }
                }
            });
        });
        if let Some(target) = move_pick {
            self.set_plaza_item_folder(&id, &target);
        }
        if response.double_clicked()
            && (self.org_online() || self.sr_bundle_cached(&id))
        {
            self.open_showroom_deck(item);
        } else if response.clicked() {
            // The shared selection model (the content
            // wall's semantics): plain = fresh single,
            // Ctrl/⌘ toggles, Shift ranges.
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }

    pub(super) fn showroom_cover(&self, item_id: &str) -> String {
        let Some(item) = self.showroom_live.iter().find(|item| item["id"] == item_id) else {
            return String::new();
        };
        self.index_covers
            .get(&s(item, "source_index_id"))
            .cloned()
            .unwrap_or_default()
    }

    /// Cover for a library （收藏） row whose item is no longer
    /// in `showroom_live` (delisted items stay in the library):
    /// the live lookup first, then the item's own cached bundle
    /// (its first block's version renders through the ordinary
    /// thumb machinery, offline included), then a local
    /// showroom row of the same id (locally submitted items
    /// never enter `showroom_live`). Empty only when no source
    /// exists at all.
    pub(super) fn library_cover(&self, item_id: &str) -> String {
        let cover = self.showroom_cover(item_id);
        if !cover.is_empty() {
            return cover;
        }
        let key = format!("sr_{item_id}");
        if let Some(e) = self.cache_entries.iter().find(|e| s(e, "key") == key) {
            if let Some(vid) = e
                .get("blocks")
                .and_then(|b| b.as_array())
                .and_then(|a| a.first())
                .map(|b| s(b, "version_id"))
                .filter(|v| !v.is_empty())
            {
                return vid;
            }
            let cover = self
                .index_covers
                .get(&s(e, "source_index_id"))
                .cloned()
                .unwrap_or_default();
            if !cover.is_empty() {
                return cover;
            }
        }
        if let Some(e) = self.local_showroom.iter().find(|e| s(e, "id") == item_id) {
            let cover = e["resolved_entries"]
                .as_array()
                .and_then(|a| a.first())
                .map(|en| s(&en["resolved"], "id"))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| {
                    self.index_covers
                        .get(&s(e, "source_index_id"))
                        .cloned()
                        .unwrap_or_default()
                });
            if !cover.is_empty() {
                return cover;
            }
        }
        String::new()
    }

    /// Cover for one offline-cache row, by the row's own keys:
    /// a bundle row leads with its first block's version (the
    /// thumb machinery renders cached fragments in-process);
    /// then the source index's cover; a plain showroom snapshot
    /// falls back to the live item's cover; a plain assembly
    /// snapshot falls back to the assembly's own cover (the
    /// `cover` field of the assemblies list).
    pub(super) fn cache_cover(&self, e: &Value) -> String {
        if let Some(vid) = e
            .get("blocks")
            .and_then(|b| b.as_array())
            .and_then(|a| a.first())
            .map(|b| s(b, "version_id"))
            .filter(|v| !v.is_empty())
        {
            return vid;
        }
        let cover = self
            .index_covers
            .get(&s(e, "source_index_id"))
            .cloned()
            .unwrap_or_default();
        if !cover.is_empty() {
            return cover;
        }
        let key = s(e, "key");
        if let Some(item_id) = key.strip_prefix("sr_") {
            let cover = self.showroom_cover(item_id);
            if !cover.is_empty() {
                return cover;
            }
        }
        if let Some(a) = self.my_assemblies.iter().find(|a| s(a, "id") == key) {
            return s(a, "cover");
        }
        String::new()
    }

    pub(super) fn showroom_cards(
        &mut self,
        ui: &mut egui::Ui,
        items: &[Value],
        mut card: impl FnMut(&mut Self, &mut egui::Ui, &Value, f32),
    ) {
        // Empty walls render blank: no placeholder text
        // (user ruling 2026-11-24).
        if items.is_empty() {
            return;
        }
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
        // Width standard (user ruling 2026-11-30): the
        // showroom walls take the #6 standard — the 280
        // minimum — replacing this helper's own 216.
        let (columns, width) = showroom_columns(ui, 280.0);
        for row in items.chunks(columns) {
            ui.horizontal_top(|ui| {
                for item in row {
                    card(self, ui, item, (width - 2.0).max(1.0));
                }
            });
        }
    }

    pub(super) fn showroom_card(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        title: &str,
        cover: &str,
        selected: bool,
        variant: CardVariant,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> egui::Rect {
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                // The unified card height (user ruling
                // 2026-11-28): cover + the one body height,
                // shared with the content wall and the index
                // overview. This forwarder used to pin the
                // height to 0 and swallow the variant; both
                // now carry the caller's real values.
                min_height: width * 9.0 / 16.0 + CARD_BODY_H,
                title,
                cover,
                selected,
                scope: None,
                variant,
            },
            body,
        );
        // The blank-click hit test's content set: every
        // card the wall built this frame, selectable or
        // not (showroom_wall clears the list per frame).
        self.showroom.frame_rects.push(resp.response.rect);
        resp.inner
    }

    /// The unified card's Mine test, the same one the content
    /// wall and the index overview apply: the card is maintained
    /// by the signed-in user (display-name match).
    pub(super) fn card_mine(&self, maintainer: &str) -> CardVariant {
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        if !my_name.is_empty() && maintainer == my_name {
            CardVariant::Mine
        } else {
            CardVariant::Normal
        }
    }

    /// sdInfo panel (T5): the four metadata fields of the
    /// user's definition — page count, version, submitter,
    /// visible scope — as a read-only overlay in the
    /// Confirm / AllVersions form (centered Window; closes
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
        let sid = s(item, "source_index_id");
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
        let cid = s(item, "commit_id");
        if cid.is_empty() {
            return "跟随索引最新".to_string();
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
        format!("提交 {}", cid.chars().take(8).collect::<String>())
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

    pub(super) fn index_folder_of(&self, index_id: &str) -> String {
        self.indexes
            .iter()
            .find(|x| s(x, "id") == index_id)
            .map(|x| s(x, "folder_id"))
            .unwrap_or_default()
    }

    /// A showroom item's own plaza folder home (client-side
    /// assignment; empty = unassigned, shows only under 全部).
    pub(super) fn plaza_folder_of(&self, item_id: &str) -> String {
        self.plaza_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) a showroom
    /// item's plaza folder assignment and persist the mapping.
    pub(super) fn set_plaza_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        let changed = if folder_id.is_empty() {
            self.plaza_item_folders.remove(item_id).is_some()
        } else {
            self.plaza_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// The plaza sidebar's folders ("showroom" scope) in tree
    /// order, as (id, name, depth) — the move menu's targets.
    pub(super) fn plaza_folder_options(&self) -> Vec<(String, String, usize)> {
        let mut folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        fn depth_of(folders: &[Value], f: &Value) -> usize {
            let mut d = 0;
            let mut cur = s(f, "parent_id");
            while !cur.is_empty() && d < 8 {
                d += 1;
                match folders.iter().find(|x| s(x, "id") == cur) {
                    Some(p) => cur = s(p, "parent_id"),
                    None => break,
                }
            }
            d
        }
        let mut ordered: Vec<Value> = Vec::new();
        fn walk(folders: &[Value], parent: &str, out: &mut Vec<Value>) {
            for f in folders {
                if s(f, "parent_id") == parent {
                    out.push(f.clone());
                    let id = s(f, "id");
                    walk(folders, &id, out);
                }
            }
        }
        walk(&folders, "", &mut ordered);
        for f in &folders {
            if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
                ordered.push(f.clone());
            }
        }
        ordered
            .iter()
            .map(|f| (s(f, "id"), s(f, "name"), depth_of(&folders, f)))
            .collect()
    }

    /// Folder-delete bookkeeping for plaza assignments, run on
    /// the delete drain BEFORE the refresh reloads the folder
    /// list (the deleted record is still readable here). Mirrors
    /// the core's own semantics: "lift" promotes the deleted
    /// folder's items to its parent (subfolder items keep their
    /// folders — the subfolders themselves are promoted, not
    /// deleted); "trash" removes the whole subtree, so items
    /// homed anywhere inside it become unassigned.
    pub(super) fn apply_plaza_folder_delete(&mut self, id: &str, mode: &str) {
        if self.plaza_item_folders.is_empty() {
            return;
        }
        let showroom_folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        let parent = showroom_folders
            .iter()
            .find(|f| s(f, "id") == id)
            .map(|f| s(f, "parent_id"))
            .unwrap_or_default();
        // subtree of `id` within the showroom scope (id included)
        let mut subtree: Vec<String> = vec![id.to_string()];
        let mut grew = true;
        while grew {
            grew = false;
            for f in &showroom_folders {
                let fid = s(f, "id");
                if !subtree.contains(&fid) && subtree.contains(&s(f, "parent_id")) {
                    subtree.push(fid);
                    grew = true;
                }
            }
        }
        let mut changed = false;
        if mode == "trash" {
            let before = self.plaza_item_folders.len();
            self.plaza_item_folders
                .retain(|_, fid| !subtree.contains(fid));
            changed = self.plaza_item_folders.len() != before;
        } else {
            for fid in self.plaza_item_folders.values_mut() {
                if *fid == id {
                    *fid = parent.clone();
                    changed = true;
                }
            }
            // A root folder's parent is "": promoted items
            // become unassigned (the empty value is not a home).
            if parent.is_empty() {
                let before = self.plaza_item_folders.len();
                self.plaza_item_folders.retain(|_, fid| !fid.is_empty());
                changed = changed || self.plaza_item_folders.len() != before;
            }
        }
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// Does an item whose home is `folder_id` pass the folder filter?
    /// The filter Some("") is the index page's 未分类 node: it
    /// matches exactly the items whose folder_id is empty (NULL).
    pub(super) fn folder_filter_ok(&self, filter: &Option<String>, folder_id: &str) -> bool {
        match filter {
            None => true,
            Some(f) => f == folder_id,
        }
    }

}
