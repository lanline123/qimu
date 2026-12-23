//! 键盘镜像：返回 / 删除 / 撤销 / 重做 / 粘贴 / 剪切 / 复制 / Esc。

use crate::*;
use super::*;

/// Q7 键盘与无障碍全扫 (2026-12-19): the chord gate is
/// TEXT-INPUT focus, not any-widget focus. The old gate
/// (`memory.focused().is_some()`) swallowed every chord
/// — Ctrl+C/X/V, Delete, Ctrl+Z/Y, Esc — whenever any
/// widget held keyboard focus, so Tabbing onto a card or
/// a button (the keyboard user's only way to reach a
/// selection) killed the very chords that act on it.
/// `egui_wants_keyboard_input` is true only while a text
/// editor owns the keyboard (the #406 / normal-view
/// paging keys already gate on it), which is exactly the
/// protection the gate exists for: a focused TextEdit
/// keeps its own copy / cut / paste / delete / undo and
/// its Escape-cancel, and every other focus lets the
/// app chords through.
pub(crate) fn text_input_focused(ctx: &egui::Context) -> bool {
    ctx.egui_wants_keyboard_input()
}

/// An open egui popup (context menu / menu button /
/// combo box) owns the keyboard while it stands (Q7):
/// Escape closes it, and no chord reaches the face
/// behind it. The old any-focus gate covered part of
/// this by accident (a clicked menu button holds
/// focus); with the gate narrowed to text input, the
/// popup stands as its own explicit gate.
pub(crate) fn popup_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx)
}

/// The home recent row that holds keyboard focus, as
/// (widget id, kind, item id, title) — written by the
/// recent list each frame it renders the focused row
/// (home.rs), read by the copy / cut / Delete chords
/// (Q7): recent rows open on click and carry no standing
/// selection, so keyboard focus is their selection, and
/// the chords spend the same seats the row's context
/// menu spends. The widget id is checked against the
/// live focus at read time, so a stale registration can
/// never act after focus has moved on.
pub(crate) type RecentFocus = (egui::Id, String, String, String);

pub(crate) fn recent_focus_id() -> egui::Id {
    egui::Id::new("q7-recent-focus")
}

/// The focused recent row, when focus still stands on it.
pub(crate) fn focused_recent(ctx: &egui::Context) -> Option<(String, String, String)> {
    let (widget, kind, id, title) =
        ctx.data(|d| d.get_temp::<RecentFocus>(recent_focus_id()))?;
    (ctx.memory(|m| m.focused()) == Some(widget)).then_some((kind, id, title))
}

/// One message's system-clipboard text (the message
/// card menu's copy form, shared with Ctrl+C by Q7):
/// title alone, or title over body.
pub(crate) fn message_clip_text(title: &str, body: &str) -> String {
    if body.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n{body}")
    }
}

impl App {
    pub(crate) fn content_light_open(&self) -> bool {
        self.page == Page::Content
            && self
                .overlays
                .iter()
                .any(|overlay| matches!(overlay, Overlay::Light(_)))
    }

    /// sdClose's label for the current state (prototype
    /// updateBarAvail): None at a first-level page — the home
    /// page and every module's root frame (user ruling
    /// 2026-12-01: the back chain stops at a first-level
    /// page) — where the button greys out entirely and
    /// Escape is a silent no-op.
    pub(crate) fn deckbar_back_label(&self) -> Option<&'static str> {
        // The native sequence thumbnails view (#211) folds
        // back one level, exactly where deckbar_back closes
        // it; a Light above it takes the whole-page wording,
        // as on the content page.
        if self.seq_thumbs_here() {
            return Some(
                if self
                    .overlays
                    .iter()
                    .any(|o| matches!(o, Overlay::Light(_)))
                {
                    "关闭当前整页视图"
                } else {
                    "返回上一层"
                },
            );
        }
        // The notes view (#212) folds back one level exactly
        // where deckbar_back closes it; a Light above it —
        // and the deck host, whose frame-era wording this
        // keeps — takes the whole-page wording, the other
        // hosts the level wording of the thumbnails view.
        if self.notes_here() {
            let light_above = self
                .overlays
                .iter()
                .any(|o| matches!(o, Overlay::Light(_)));
            let deck_host = self
                .view_slots
                .notes
                .as_ref()
                .is_some_and(|st| st.host == NotesHost::Deck);
            return Some(if light_above || deck_host {
                "关闭当前整页视图"
            } else {
                "返回上一层"
            });
        }
        // The normal view (#216) is a slot now (phase 4):
        // while it covers its home page, back closes the
        // view one level — to the deck detail on the
        // showroom page (the retired Normal frame arm's
        // wording), one level up elsewhere; a Light above
        // it takes the whole-page wording, as above.
        if self.normal_here() {
            return Some(
                if self
                    .overlays
                    .iter()
                    .any(|o| matches!(o, Overlay::Light(_)))
                {
                    "关闭当前整页视图"
                } else if self.page == Page::Showroom {
                    "返回稿件详情"
                } else {
                    "返回上一层"
                },
            );
        }
        match self.page {
            Page::Home => None,
            Page::Showroom => match self.showroom.stack.top() {
                // While the deck's #406 light is open, sdClose
                // closes the light, not the frame (deckbar_back
                // is Light-first on this page too) — the label
                // says so, exactly as the Index arm words it.
                SrFrame::Deck(_)
                    if self.overlays.iter().any(|o| {
                        matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Deck { .. }))
                    }) =>
                {
                    Some("关闭当前整页视图")
                }
                SrFrame::Deck(_) => Some(
                    if matches!(
                        self.showroom.stack.frames.get(
                            self.showroom.stack.frames.len().saturating_sub(2)
                        ),
                        Some(SrFrame::History(_))
                    ) {
                        tr("返回历史版本")
                    } else {
                        "关闭条目详情"
                    },
                ),
                SrFrame::History(_) => Some(
                    if matches!(
                        self.showroom.stack.frames.get(
                            self.showroom.stack.frames.len().saturating_sub(2)
                        ),
                        Some(SrFrame::Deck(_))
                    ) {
                        tr("返回详情")
                    } else {
                        "返回演示厅"
                    },
                ),
                SrFrame::Wall => {
                    // The home deep-jump's return, as on the
                    // content wall (the back convergence,
                    // user ruling 2026-12-06 17:50).
                    if self.deep_source == Some(Page::Home) {
                        Some("返回主页")
                    } else {
                        None
                    }
                }
            },
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(_) => Some(if self.content_light_open() {
                    // Prototype updateBarAvail: while a full-page
                    // view (#406) tops the stack, sdClose reads
                    // 关闭当前整页视图 — the close still lands
                    // back on the detail frame (T4).
                    "关闭当前整页视图"
                } else if self.content.stack.depth() > 2 {
                    "返回上一层"
                } else {
                    "退回内容长卷"
                }),
                ContentFrame::Wall(_) => {
                    // The home deep-jump's return (the wall's
                    // own ‹ 返回主页 link until the back
                    // convergence, user ruling 2026-12-06
                    // 17:50): at the wall root with the jump
                    // marker standing, the bar's back takes
                    // the jump's landing home. The cache
                    // face replaces the wall in its frame —
                    // the link never stood there, and its
                    // exit stays the sidebar toggle.
                    if self.deep_source == Some(Page::Home) && !self.content.cache_open {
                        Some("返回主页")
                    } else {
                        None
                    }
                }
            },
            Page::Index => {
                // The canonical face's own ladder (the back
                // convergence, user ruling 2026-12-06 17:50 —
                // the face's two back links, ‹ 返回历史列表
                // and ‹ 返回索引墙, retired into this one
                // button): a history detail folds to its
                // list first, an open index folds to the
                // wall, and the wall itself takes the home
                // deep-jump's return when its marker stands,
                // as on the other two walls.
                if self.index.canonical_compare.is_some()
                    || self.index.viewing_pins()
                    || self.index.history().is_some_and(|id| !id.is_empty()) {
                    Some("返回历史列表")
                } else if self.index.canonical_selected_id.is_some() {
                    Some("返回索引墙")
                } else if self.deep_source == Some(Page::Home) {
                    Some("返回主页")
                } else {
                    None
                }
            }
            Page::Trash => None,
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Submission(_)
                    )
                {
                    Some("返回上一层")
                } else if self.settings_sections().get(self.settings.section).copied()
                    == Some("审批队列")
                    && self.review.jump_source.is_some()
                {
                    // The cross-page deep jump's return (the
                    // queue root's own ‹ 返回演示厅 link
                    // until the back convergence, user
                    // ruling 2026-12-06 17:50): the queue
                    // was entered from the showroom review
                    // bar, and at its root the bar's back
                    // takes the jump's landing.
                    Some("返回演示厅")
                } else {
                    None
                }
            }
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(_) => Some("返回上一层"),
                ProductsFrame::Wall => None,
            },
            // A top-level page with no drill stack of its
            // own, in the same family as the other first-
            // level pages: the chain stops here too.
            Page::Messages => None,
            // The media tool page is a drill-in from the
            // settings page (its only entry): back returns
            // there, worded by its destination like the
            // other drill returns.
            Page::Media => Some("返回设置"),
            // 产品参数库的唯一入口在产品页左栏：返回产品。
            Page::Params => Some("返回产品"),
            // The search results page (user ruling
            // 2026-12-07, line WF): a drill-in from the page
            // the toolbar search was run on — back returns
            // there, worded by its destination like the
            // other drill returns. With no recorded origin
            // the chain stops here, as at a first-level page.
            Page::Search => match self.workspace_controls.search_from {
                Some(Page::Home) => Some("返回主页"),
                Some(Page::Showroom) => Some("返回演示厅"),
                Some(Page::Products) => Some("返回产品"),
                Some(Page::Content) => Some("返回模块"),
                Some(Page::Index) => Some("返回索引"),
                Some(Page::Trash) => Some("返回回收站"),
                Some(Page::Settings) => Some("返回设置"),
                Some(Page::Messages) => Some("返回消息中心"),
                Some(Page::Media) => Some("返回媒体压缩"),
                Some(Page::Params) => Some("返回参数库"),
                Some(Page::Search) | None => None,
            },
        }
    }

    /// sdClose's action: each page's own existing back path —
    /// never a second mechanism. Drill frames close through the
    /// same flags/pops their in-page back controls use; at a
    /// first-level page's root frame the action stops (user
    /// ruling 2026-12-01): no cross-module jump home and
    /// nothing pops — the chain ends there, exactly the
    /// label's None above.
    pub(crate) fn deckbar_back(&mut self) {
        match self.page {
            Page::Home => {}
            Page::Showroom => {
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    // A Light above a wall-homed sequence
                    // thumbnails view (#211): first level,
                    // the Content/Index arms' order. The
                    // deck's #406 light lands here too: the
                    // light goes, the deck frame beneath
                    // stays — its selected page was kept
                    // live by the light's paging, so no
                    // close-time fold remains.
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // The sequence thumbnails view folds
                    // back to the wall it covered.
                } else if self.close_notes_view() {
                    // The notes view (#212) folds back to the
                    // deck page it covered: closing settles
                    // its open editor and folds the saved
                    // scripts (and any row reorder, as the
                    // working order) into the deck frame
                    // beneath — the retired Present frame
                    // pop's contract, kept by the slot.
                } else if self.normal_here() {
                    // Close the 普通视图 page (#216, the
                    // normal slot): its close-out folds the
                    // reading position, the rail / notes
                    // geometry, the saved notes and any rail
                    // reorder back into the deck frame beneath
                    // — and an editor still open on the page
                    // commits first inside it, so closing
                    // never eats an unsaved script.
                    self.close_normal_slot();
                } else if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
                    // S6 (drill-align §5): an unsaved working
                    // reorder asks before the frame drops —
                    // the PageEdit dirty-guard's shape; the
                    // prompt's affirmative answer pops it.
                    let dirty_reorder = match self.showroom.stack.top() {
                        SrFrame::Deck(st) => deck_reorder_changed(st),
                        _ => false,
                    };
                    if dirty_reorder {
                        self.confirm_discard_deck_reorder();
                    } else {
                        self.back_from_showroom_detail();
                    }
                } else if matches!(self.showroom.stack.top(), SrFrame::History(_)) {
                    self.close_release_browser();
                } else if self.deep_source == Some(Page::Home) {
                    // The wall root with the home deep-jump
                    // marker standing: the jump's return
                    // (the wall's own ‹ 返回主页 link until
                    // the back convergence, user ruling
                    // 2026-12-06 17:50) — the link's landing
                    // verbatim, marker cleared, page home.
                    self.deep_source = None;
                    self.page = Page::Home;
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Content => {
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // A sequence thumbnails view (#211) over
                    // the wall folds back to the wall.
                } else if self.close_notes_view() {
                    // The notes view (#212) over the wall
                    // folds back to the wall it covered.
                } else if self.normal_here() {
                    // The normal view (#216) over this page
                    // — a Pages target homed here (the #31
                    // canonical seat, a wall sequence): back
                    // closes the slot with its close-out, one
                    // level, before the frame beneath moves —
                    // the Showroom / Index arms' order. This
                    // arm carried no normal close, so back
                    // fell through to the frame pop below and
                    // left the view standing over whatever
                    // the pop revealed (line WN, user ruling
                    // 2026-12-07: back from a view returns
                    // to the page it was entered from).
                    self.close_normal_slot();
                } else if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    // Pop only — the breadcrumb return in
                    // unit_detail does the same. Mutations made
                    // inside the detail mark their slices dirty
                    // (phase 1), so the wall is already current;
                    // the refresh_all that used to run here was
                    // the #101 return lag (2026-11-25). This is
                    // the §3.4 deckbar_back re-evaluation the
                    // phase-1 design scheduled, settled by the
                    // real-machine report: the full sweep goes,
                    // the dirty-set consumption stays.
                    st.closed = true;
                } else if self.deep_source == Some(Page::Home) && !self.content.cache_open {
                    // The wall root with the home deep-jump
                    // marker standing: the jump's return
                    // (the wall's own ‹ 返回主页 link until
                    // the back convergence, user ruling
                    // 2026-12-06 17:50) — the link's landing
                    // verbatim, marker cleared, page home.
                    // The cache face in this frame is gated
                    // out, as in the label above.
                    self.deep_source = None;
                    self.page = Page::Home;
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Index => {
                // #406 first (user report 2026-11-30): a Light
                // pushed by a #7c thumbnail renders INSTEAD of
                // the detail body (ix_main_body returns early
                // while one is up), so a closed flag set on the
                // frame here would never be consumed — the back
                // key read as dead, and the stale flag fired
                // late once the light closed, dropping the
                // detail too. Same Light-first order as the
                // Content arm above: close the light, touch
                // nothing under it.
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // The sequence thumbnails view (#211)
                    // folds back to the index face it covered
                    // (the overview, or the #7c detail) — one
                    // level, before the frame itself moves.
                } else if self.close_notes_view() {
                    // The notes view (#212) folds back the
                    // same way — one level, before the frame
                    // itself moves; its saved scripts fold
                    // into the open detail payload on the way
                    // out.
                } else if self.normal_here() {
                    // #216 opened on the index (phase 4):
                    // back closes the slot with its close-out,
                    // one level, before the frame itself moves.
                    self.close_normal_slot();
                } else if self.index.canonical_compare.is_some()
                    || self.index.viewing_pins()
                    || self.index.history().is_some_and(|id| !id.is_empty()) {
                    // A history detail folds to its list —
                    // the landing its own ‹ 返回历史列表
                    // link spent until the back convergence
                    // (user ruling 2026-12-06 17:50).
                    self.index.route_to(crate::index::IndexPage::History);
                } else if self.index.canonical_selected_id.is_some() {
                    // The whole-page drill folds to the wall:
                    // the selection clears with the same
                    // session clearing SelectIndex's landing
                    // applies (line UG's back seat, converged
                    // into this button by the same ruling) —
                    // no half-open history, pick or pins.
                    self.index.canonical_selected_id = None;
                    // The branch session ends with the drill
                    // (line YT): the wall's card facts derive
                    // from the standing branch, and the wall
                    // stands on main — a branch is entered
                    // again from the next drill's header.
                    self.index.canonical_branch = "main".to_string();
                    self.index.canonical_branch_create = None;
                    self.page_ref.target.leave_workspace();
                    self.index.route_to(crate::index::IndexPage::Details);
                    self.index.canonical_pick_open = false;
                    self.change_version = None;
                } else if self.deep_source == Some(Page::Home) {
                    // The wall root with the home deep-jump
                    // marker standing: the jump's return, as
                    // on the other two walls.
                    self.deep_source = None;
                    self.page = Page::Home;
                }
            }
            Page::Trash => {
                // The bin is a first-level page — the
                // chain stops here.
            }
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Submission(_)
                    )
                {
                    self.review.stack.pop();
                } else if self.settings_sections().get(self.settings.section).copied()
                    == Some("审批队列")
                    && self.review.jump_source.is_some()
                {
                    // The queue root with the cross-page jump
                    // marker standing: the jump's return —
                    // the landing its own ‹ 返回演示厅 link
                    // spent until the back convergence (user
                    // ruling 2026-12-06 17:50).
                    self.page = self.review.jump_source.take().unwrap_or(Page::Showroom);
                } else {
                    // The settings page itself: a first-level
                    // page — the chain stops here.
                }
            }
            Page::Products => {
                if matches!(self.products.stack.top(), ProductsFrame::Detail(_)) {
                    self.products.stack.pop();
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            // A top-level page with no drill stack: the
            // chain stops here, as on the other first-level
            // pages.
            Page::Messages => {}
            // The media tool page's one back path: return
            // to the settings page it was entered from (the
            // settings state keeps its section, so the user
            // lands back on 高级功能与备份).
            Page::Media => {
                self.navigate_to(Page::Settings);
            }
            // 产品参数库的唯一返回路径：回产品页（底栏最右）。
            Page::Params => {
                self.navigate_to(Page::Products);
            }
            // The search page's one back path: return to
            // the page the search was run from, restored
            // exactly as left — the deep-jump returns' form
            // (the page assignment verbatim, no navigate_to
            // reset; the search never touched the origin
            // page's own state).
            Page::Search => {
                if let Some(from) = self.workspace_controls.search_from.take() {
                    self.page = from;
                }
            }
        }
    }

    /// Delete the canonical #31 face's selected page
    /// references (line WC, factored out of the Delete
    /// key's arm): the unified service removes them and
    /// the deletion is recorded for undo (§9); the frame
    /// reloads. Returns false when no canonical page-ref
    /// selection stands, so the caller falls through to
    /// the target batch. The bar's delete button spends
    /// this verbatim — key and button, one semantics.
    pub(crate) fn deckbar_delete_canonical_refs(&mut self) -> bool {
        // The #105 rail selection tops the stack (#105
        // above #31): its references delete through the
        // same service, and the light re-reads its groups
        // instead of the frame beneath reloading.
        if let Some((pages, ids)) = self.light_rail_delete_ctx() {
            match self.page_ref_delete(&pages, &ids) {
                Ok(count) => {
                    self.say(format!("已删除 {count} 条页面引用"));
                    if let Some(pos) = self.overlays.iter().rposition(|o| {
                        matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Canon))
                    }) {
                        if let Overlay::Light(mut light) =
                            self.overlays.remove(pos)
                        {
                            self.refresh_canonical_light(&mut light);
                            self.overlays.insert(pos, Overlay::Light(light));
                        }
                    }
                }
                Err(e) => self.say(format!("操作失败：{e}")),
            }
            return true;
        }
        // A Canon light on top with no rail selection:
        // the face beneath is not the delete target.
        if self.canon_light_topmost().is_some() {
            return false;
        }
        let Some((unit_id, pages, ids)) = self.canonical_delete_ctx() else {
            return false;
        };
        match self.page_ref_delete(&pages, &ids) {
            Ok(count) => {
                self.say(format!("已删除 {count} 条页面引用"));
                self.reload_canonical_frame(&unit_id);
            }
            Err(e) => self.say(format!("操作失败：{e}")),
        }
        true
    }

    /// The page-reference delete count the bottom bar
    /// reads: the #105 rail selection when the light
    /// tops the stack, else the #31 face's — the same
    /// resolution the Delete key and the bar's click
    /// spend (deckbar_delete_canonical_refs).
    pub(crate) fn deckbar_page_ref_delete_count(&self) -> Option<usize> {
        if let Some((_, ids)) = self.light_rail_delete_ctx() {
            return Some(ids.len());
        }
        if self.canon_light_topmost().is_some() {
            return None;
        }
        self.canonical_delete_ctx().map(|(_, _, ids)| ids.len())
    }

    /// Keyboard Delete (user report 2026-11-25: with cards
    /// selected the key did nothing — it was never wired
    /// anywhere in the client). Runs the deckbar sdDel path
    /// verbatim — same `deckbar_delete_targets`, same
    /// `deckbar_delete_selection` — so the key inherits the
    /// button's whole semantics: the target kinds (a library
    /// bookmark un-bookmarks instead of trashing), trash
    /// categorisation, the pin-guarded version refusal, the
    /// spoken result line. Three gates, all must pass:
    /// - a plain Delete press, first press only (key repeats
    ///   are ignored: holding the key down must not chain from
    ///   a selected history version into its owning block),
    ///   and no Ctrl/Alt/Cmd chord;
    /// - no widget holds focus — the page editor undo/redo
    ///   idiom (`memory.focused()`): a focused TextEdit keeps
    ///   Delete for its own text, so renaming a folder or
    ///   typing in a search box can never delete a card;
    /// - no overlay or dialog is open
    ///   (`delete_key_dialog_open`): Delete must never reach
    ///   through a confirm, the login window or a share
    ///   dialog at the wall behind it.
    /// The slot's two selection precedences ride along: an
    /// index detail's entry selection and a block detail's
    /// page selection claim the key before the target list is
    /// even read, exactly as they claim the button.
    /// With no selection the targets list is empty and the
    /// key is a silent no-op — exactly the button's grey
    /// state. Backspace is deliberately not mapped: on
    /// Windows Delete is the delete key, and Backspace stays
    /// unclaimed.
    pub(crate) fn deckbar_delete_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Delete
                        && *pressed
                        && !*repeat
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.command
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if text_input_focused(ctx) {
            return;
        }
        if self.modal_dialog_open() {
            return;
        }
        if popup_open(ctx) {
            return;
        }
        // Canonical #31 face (line W): Delete removes the
        // face's selected page references through the
        // unified service, and the deletion is recorded
        // for undo (§9). Checked before the old #31 page
        // arm below, which a canonical frame must never
        // reach (its selection belongs to the old model).
        if self.deckbar_page_ref_delete_count().is_some() {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
            });
            self.deckbar_delete_canonical_refs();
            return;
        }
        // A light on top owns the key: with no rail
        // selection (Canon) or no rail at all (Deck), the
        // face beneath must not receive the delete.
        if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            return;
        }
        // Selection sessions are pure selection (user
        // ruling 2026-12-15): Delete stands down while a
        // pick is in flight, exactly as copy / cut / paste
        // already do through clip_session_active — the
        // wall under the session is never mutated by a
        // chord aimed at the pick.
        if self.clip_session_active() {
            return;
        }
        // The home recent list (Q7): the focused row is
        // the selection, and Delete spends the row menu's
        // seat — remove the recent record, never the
        // object it names.
        if self.page == Page::Home {
            if let Some((kind, id, _title)) = focused_recent(ctx) {
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                });
                let mut items = recent_items();
                items.retain(|x| !(s(x, "kind") == kind && s(x, "id") == id));
                save_client_settings(json!({ "recent_items": items }));
                self.say("已从最近使用移除");
                return;
            }
        }
        // (The legacy #31 page arm below the canonical one —
        // clip_delete_working_pages over the shown version —
        // retired with the legacy clipboard domain, line R4:
        // its target set read the old rendition payload,
        // which the canonical detail payload no longer
        // carries, so the arm had been inert on every live
        // frame; canonical page deletion is the arm above.)
        let targets = self.deckbar_delete_targets();
        if targets.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        self.deckbar_delete_selection(targets);
    }

    /// Keyboard Ctrl+Z → the page-reference history on
    /// canonical faces (the old session undo stack retired
    /// with line R5F under ruling D4). Same three gates as
    /// the Delete key, for the
    /// same reasons:
    /// - a plain Ctrl+Z press, first press only (key repeats
    ///   are ignored: holding the chord down must not burn
    ///   through the whole stack in one press), no Shift (that
    ///   chord is redo's spelling — `redo_key` below claims it,
    ///   and this handler must never fire for it), no Alt;
    ///   `command` is deliberately NOT excluded, here and in
    ///   every chord handler below: on Windows egui sets
    ///   `command` whenever Ctrl is held (it is the primary
    ///   modifier), so excluding it made these chords
    ///   unsatisfiable on Windows and the handlers dead;
    /// - no widget holds focus — a focused TextEdit keeps
    ///   Ctrl+Z for its own text buffer, and the page editor's
    ///   own undo keeps working the same way (its overlay also
    ///   trips the dialog gate below);
    /// - no overlay or dialog is open (`delete_key_dialog_open`,
    ///   shared verbatim): undo must never reach through a
    ///   confirm or the login window at the wall behind it.
    /// An empty stack is a silent no-op. On a hit the key is
    /// consumed so nothing downstream re-reads the press.
    /// Off the canonical faces the chord is inert.
    pub(crate) fn undo_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Z
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if text_input_focused(ctx) {
            return;
        }
        if self.modal_dialog_open() {
            return;
        }
        if popup_open(ctx) {
            return;
        }
        // Canonical page-reference faces (line W): the chord
        // belongs to the app-level page-reference history
        // (spec §9.5) — an empty page-reference history here
        // is a silent no-op.
        if self.page_ref_face_active() {
            if crate::page_history::PAGE_REF_HISTORY
                .lock()
                .unwrap()
                .can_undo()
            {
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::CTRL, egui::Key::Z)
                });
                self.page_ref_history_key(true);
            }
            return;
        }
    }

    /// Keyboard Ctrl+Y (and its alias Ctrl+Shift+Z) → the
    /// page-reference history's redo on canonical faces (the
    /// old session redo stack retired with line R5F under
    /// ruling D4). The gates
    /// are `undo_key`'s three, verbatim and for the same
    /// reasons: first press only with repeats ignored, no
    /// widget focus (a focused TextEdit keeps both chords for
    /// its own text buffer — egui's TextEdit handles Ctrl+Y /
    /// Ctrl+Shift+Z as text redo itself), and no overlay or
    /// dialog open. The chord set is disjoint from undo's:
    /// Ctrl+Y differs by key, Ctrl+Shift+Z by the Shift that
    /// `undo_key` excludes, so neither handler can fire for
    /// the other's press (regression-checked: plain Ctrl+Z
    /// still undoes, Ctrl+Shift+Z never undoes). An empty
    /// redo stack is a silent no-op; on a hit the press is
    /// consumed with the exact modifiers it arrived with.
    pub(crate) fn redo_key(&mut self, ctx: &egui::Context) {
        let chord: Option<(egui::Modifiers, egui::Key)> = ctx.input(|i| {
            let mut hit = None;
            for e in &i.events {
                let egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } = e
                else {
                    continue;
                };
                if !*pressed || *repeat || modifiers.alt {
                    continue;
                }
                if *key == egui::Key::Y && modifiers.ctrl && !modifiers.shift {
                    hit = Some((egui::Modifiers::CTRL, egui::Key::Y));
                    break;
                }
                if *key == egui::Key::Z && modifiers.ctrl && modifiers.shift {
                    hit = Some((
                        egui::Modifiers {
                            ctrl: true,
                            shift: true,
                            ..Default::default()
                        },
                        egui::Key::Z,
                    ));
                    break;
                }
            }
            hit
        });
        let Some((mods, key)) = chord else {
            return;
        };
        if text_input_focused(ctx) {
            return;
        }
        if self.modal_dialog_open() {
            return;
        }
        if popup_open(ctx) {
            return;
        }
        // Canonical page-reference faces (line W): see
        // undo_key — Ctrl+Y / Ctrl+Shift+Z belong to the
        // page-reference history there.
        if self.page_ref_face_active() {
            if crate::page_history::PAGE_REF_HISTORY
                .lock()
                .unwrap()
                .can_redo()
            {
                ctx.input_mut(|i| i.consume_key(mods, key));
                self.page_ref_history_key(false);
            }
            return;
        }
    }

    /// Keyboard Ctrl+V → the paste dispatch (paste plan
    /// §2.4; since line R4 the dispatch is the canonical
    /// faces' service paste above plus the external / file
    /// channels below). Gates are `undo_key`'s three
    /// verbatim, plus the
    /// paste-specific ones the plan names:
    /// - a plain Ctrl+V press, first press only (repeats
    ///   ignored), no Shift/Alt (and no `command` exclusion —
    ///   see `undo_key`);
    /// - no widget holds focus — a focused TextEdit keeps
    ///   Ctrl+V for system text, and the page editor's / notes
    ///   editor's own text paste is never hijacked;
    /// - no overlay or dialog (`delete_key_dialog_open`), and
    ///   none of the import follow-up windows either (the
    ///   whole-deck duplicate prompt, the page-merge and
    ///   suspected-duplicate dialogs are modal in effect but
    ///   live outside that gate's list);
    /// - the embedded DeckCraft editor is not open — its focus
    ///   lives outside egui's widget tree, so the focus gate
    ///   cannot see it, and while it is up Ctrl+V is the
    ///   editor's own;
    /// - no insert pick is in flight (the pick owns its wall
    ///   until it lands or cancels).
    /// The hosted show never reaches here: the app update
    /// returns before the key handlers while a show is live.
    /// On a hit the press is consumed and the dispatch decides
    /// the landing — silently where the current page has none.
    pub(crate) fn paste_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::V
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        // Paste log P4 (paste hardening 2026-12-02): every
        // guard's verdict on a real press, so a "Ctrl+V did
        // nothing" report can be read off the log — above all
        // the focused verdict, the one silent swallow on this
        // route.
        if text_input_focused(ctx) {
            paste_log("paste_key", "pressed; guard text-input-focused=true -> swallowed");
            return;
        }
        if self.modal_dialog_open() {
            paste_log("paste_key", "pressed; guard modal-dialog open -> swallowed");
            return;
        }
        if popup_open(ctx) {
            paste_log("paste_key", "pressed; guard popup open -> swallowed");
            return;
        }
        if self.page_merge.is_some() || self.organize_prompt.is_some() {
            paste_log("paste_key", "pressed; guard follow-up prompt open -> swallowed");
            return;
        }
        // Canonical #31 face (line W): paste lands through
        // the unified page-reference service on the face's
        // shown group (spec §5) — the fragment paste below
        // never sees a canonical frame.
        // The #105 rail seam/card target (user ruling
        // 2026-12-15): paste lands in that language group
        // at the located seam, ahead of the face beneath.
        if self.light_rail_paste_key() {
            paste_log("paste_key", "pressed; #105 rail target -> page-ref paste");
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
            return;
        }
        if self.canon_light_topmost().is_some() {
            // The light is the topmost face: paste lands
            // only at a located rail seam/card, never on
            // the face beneath through it.
            paste_log("paste_key", "pressed; #105 on top, no rail target -> hint");
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
            self.say("请先在右侧选中卡片或点插入缝，再粘贴");
            return;
        }
        if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            paste_log("paste_key", "pressed; deck light on top -> swallowed");
            return;
        }
        // Internal-first dispatch (line S3): the payload x
        // face table (page_ref_state::paste_route) decides —
        // a compatible internal payload always lands inside
        // (the #30 wall's internal payloads used to be ignored
        // here and fall straight to the external channel, and
        // a Versions payload on #31 errored with no fallback);
        // an incompatible one returns false and the external /
        // file channels below take the press, exactly as an
        // empty in-app clipboard always has.
        if self.clip_paste_internal() {
            paste_log("paste_key", "pressed; internal payload compatible -> dispatch table");
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
            return;
        }
        // Line R4: the fragment dispatch (paste_dispatch)
        // retired with the legacy clipboard domain (ruling
        // D3). What remains for the faces that reach here is
        // the external channel and the Explorer file
        // channel, routed by the same user32 evidence the
        // unified arbitration routed on: host slides -> the
        // external dispatch; deck files -> the shared file
        // landing table; anything else has no landing here
        // (the unified clipboard's payloads belong to the
        // canonical faces, which divert above).
        paste_log("paste_key", "pressed; all guards clear -> external/file routing");
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
        let Some(landing) = self.paste_landing() else {
            return;
        };
        let bridge = qimu_bridge::platform_bridge();
        let probe = bridge.clipboard_probe();
        if probe_has_host_slides(&probe) {
            paste_log("paste_key", "host slide evidence -> external dispatch");
            self.paste_dispatch_external();
            return;
        }
        if probe.has_files {
            let files = bridge.read_clipboard_files();
            if files.iter().any(|f| {
                f.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
            }) {
                paste_log("paste_key", "deck files -> file landing table");
                self.paste_files_landing(landing, files);
                return;
            }
        }
        self.say_clip_miss(&ClipMiss::InAppEmpty);
    }

    /// Keyboard Ctrl+X → cut the canonical #31 face's
    /// page selection into the unified clipboard (spec
    /// §4): the selection registers as a Cut payload and
    /// the source references leave only when a paste
    /// consumes them. (The legacy fragment deferred cut
    /// and the #30 wall block fall-through retired with
    /// the legacy clipboard domain, phase 6 line R4,
    /// ruling D3: every live Unit frame is canonical, and
    /// the wall's selection belongs to the canonical
    /// workspace, whose operations are in-face.) With no
    /// canonical selection the chord does nothing and is
    /// not consumed. The gates are paste_key's: first
    /// press only with repeats ignored, no widget focus
    /// (a focused TextEdit keeps Ctrl+X for its own text),
    /// no modal dialog, follow-up prompt or pick in
    /// flight. On a hit the press is consumed.
    pub(crate) fn cut_key(&mut self, ctx: &egui::Context) {
        self.clip_key(ctx, true);
    }

    /// Keyboard Ctrl+C → copy the canonical #31 face's
    /// page selection into the unified clipboard (spec
    /// §4): the selection registers as a Copy payload.
    /// (The legacy fragment copy and the #30 wall block
    /// fall-through retired with the legacy clipboard
    /// domain, phase 6 line R4, ruling D3 — see cut_key.)
    /// Gates and consumption are cut_key's.
    pub(crate) fn copy_key(&mut self, ctx: &egui::Context) {
        self.clip_key(ctx, false);
    }

    /// The cut / copy chords' one body (convergence batch
    /// 4, 2026-12-12; the two keys were one gate stack
    /// written twice): register the canonical #31 face's
    /// click-ordered page selection in the app clipboard
    /// as a Cut (`cut`) or Copy payload (spec §4). With no
    /// canonical selection the chord does nothing and is
    /// not consumed.
    fn clip_key(&mut self, ctx: &egui::Context, cut: bool) {
        let key = if cut { egui::Key::X } else { egui::Key::C };
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key: event_key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *event_key == key
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if text_input_focused(ctx) {
            return;
        }
        if self.modal_dialog_open() {
            return;
        }
        if popup_open(ctx) {
            return;
        }
        if self.page_merge.is_some() || self.organize_prompt.is_some() {
            return;
        }
        // The #105 rail selection copies/cuts while the
        // Canon light tops the stack (its cards are the
        // ones in front — with no rail selection the
        // chord stands down rather than reaching the #31
        // selection beneath); otherwise the #31 face's
        // page selection.
        let clip_source = if self.canon_light_topmost().is_some() {
            self.light_rail_clip_source()
        } else if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            None
        } else {
            self.canonical_clip_source()
        };
        if let Some((items, source)) = clip_source {
            if !items.is_empty() {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, key));
                let count = items.len();
                if cut {
                    self.page_ref.clipboard.set_cut(items, source);
                    self.say(format!(
                        "已剪切 {count} 页：粘贴成功后来源引用才会移除"
                    ));
                } else {
                    self.page_ref.clipboard.set_copy(items, source);
                    self.say(format!("已复制 {count} 页"));
                }
                return;
            }
            // An empty page selection falls through (Q7):
            // the face's other standing selection — the
            // #31 marked versions, the #20.1.1 active
            // entry — is what the bottom bar's copy / cut
            // seat would spend, and the chord mirrors the
            // seat. It used to return here, so version and
            // entry copy / cut were menu-and-bar only.
        }
        if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            // A Canon light with no rail selection seats
            // its version whole — the bottom bar's seat,
            // mirrored by the chord (Q7). Any other light
            // seats nothing and the chord stands down.
            if let Some(Overlay::Light(light)) = self.overlays.last() {
                if matches!(light.ctx, LightCtx::Canon) {
                    let version_id = s(&light.version, "id");
                    let module_id = light.unit_id.clone();
                    if !version_id.is_empty() && !module_id.is_empty() {
                        ctx.input_mut(|i| {
                            i.consume_key(egui::Modifiers::CTRL, key)
                        });
                        let versions =
                            vec![crate::page_ref_state::ClipVersion {
                                module_id: module_id.clone(),
                                version_id,
                            }];
                        let source =
                            crate::page_ref_state::ListId::versions(&module_id);
                        if cut {
                            self.page_ref
                                .clipboard
                                .set_cut_versions(versions, source);
                            self.say("已剪切 1 个版本：粘贴到索引按复制生成条目，版本不离开模块（规范 §4.5）");
                        } else {
                            self.page_ref
                                .clipboard
                                .set_copy_versions(versions, source);
                            self.say("已复制 1 个版本：粘贴到索引将生成钉住该版本的条目");
                        }
                    }
                }
            }
            return;
        }
        // The message center (Q7): copy is the card menu's
        // system-clipboard text over the effective
        // selection; cut and paste have no seat there
        // (the menu greys them) and stay unclaimed.
        if !cut && self.page == Page::Messages {
            let ids = effective_selection(
                &self.workspace_controls.msg_anchor,
                &self.workspace_controls.msg_multi,
            );
            let texts: Vec<String> = ids
                .iter()
                .filter_map(|id| {
                    self.messages
                        .iter()
                        .find(|m| s(m, "id") == *id)
                        .map(|m| message_clip_text(&s(m, "title"), &s(m, "body")))
                })
                .collect();
            if !texts.is_empty() {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, key));
                ctx.copy_text(texts.join("\n\n"));
                self.say(format!("已复制 {} 条消息", texts.len()));
                return;
            }
        }
        // The home recent list (Q7): the focused row
        // registers its object through the same typed
        // seat the row menu spends.
        if self.page == Page::Home {
            if let Some((kind, id, title)) = focused_recent(ctx) {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, key));
                self.clip_register_typed(&kind, &id, &title, cut);
                return;
            }
        }
        // Line S3 faces: the #30 wall's modules, the #20
        // wall's indexes, the showroom walls' presentations
        // and the product wall/detail cards register their
        // payloads through the same one clipboard (the
        // assembly is clipboard_dispatch's, shared with the
        // bottom bar's copy/cut seat).
        if self.clip_register_selection(cut) {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, key));
        }
        // No selection anywhere: the chord does nothing and
        // is not consumed (the legacy fall-throughs retired
        // with the domain, see cut_key).
    }

    /// Whether an in-progress pointer/keyboard interaction owns
    /// Escape this frame: a press or armed drag on a wall or in a
    /// detail wall, or a page-binding pick in flight. Each of
    /// these has its own Esc consumer in the render pass (the
    /// drag-arming code clears its press/drag state, the detail
    /// clears its pick) — the app-level back key must stand down
    /// while any of them is live, or one Esc would both cancel
    /// the interaction AND pop the frame behind it.
    fn esc_interaction_active(&self) -> bool {
        if self.folder_press.is_some() {
            return true;
        }
        // The #20 wall's blank-area paste menu owns Esc
        // while it stands (workspace.rs closes it in the
        // render pass; #20 line B).
        if self.page == Page::Index
            && self.index.canonical_wall_blank_menu.is_some()
        {
            return true;
        }
        // (The #105 bind session and bind drawer owned Esc
        // here too until both retired with the binding
        // model, line R1.)
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            // (The old face's page/version-wall presses, drags
            // and seam pins owned Esc here too until they
            // retired with the #31 old body, line R3; the
            // canonical face's interactions live in the
            // page-ref state layer, not this frame.)
            if st.meta_edit.is_some() {
                return true;
            }
        }
        // (The content wall's pinned paste seam owned Esc
        // here too until it retired with the legacy
        // clipboard domain, line R4.)
        // A pinned insertion seam on the index detail's entry
        // wall retires with this same press in the render pass
        // (B line — the content wall's rule above, carried to
        // the entry wall's pin).
        if let SrFrame::Deck(st) = self.showroom.stack.top() {
            if st.page_press.is_some() || st.page_drag.is_some() {
                return true;
            }
        }
        // The view slots' own press / drag states (the
        // normal view's rail drag, the notes view's row
        // drag): each view body cancels them with this
        // same press in the render pass (showroom_normal's
        // and the present renderer's own Escape reads) —
        // the deck frame's rule above, carried to the two
        // slots. The back key runs before the workspace
        // draws, so without the stand-down one press would
        // close the whole view instead of cancelling the
        // drag under it (line WN).
        if let Some(st) = &self.view_slots.normal {
            if st.page_press.is_some() || st.page_drag.is_some() {
                return true;
            }
        }
        if let Some(st) = &self.view_slots.notes {
            if st.page_press.is_some() || st.page_drag.is_some() {
                return true;
            }
        }
        false
    }

    /// Keyboard Escape → the deckbar sdClose path (user ruling
    /// 2026-11-26: Esc and the bottom bar's back button are one
    /// action). On a hit it runs `deckbar_back()` verbatim — the
    /// button's own per-page back path — so the key inherits the
    /// button's whole semantics, and its availability is the
    /// button's: `deckbar_back_label()` returning None (a
    /// first-level page root) makes the key a silent no-op,
    /// exactly the button's grey state. The return standard's
    /// other half — Esc closes an open overlay first — is NOT
    /// duplicated here: the
    /// overlay stack already owns Esc in that scene
    /// (`overlay_stack_ui`, with the page editor's unsaved
    /// guard and the presenter's end_present), so the dialog
    /// gate below stands this handler down whenever any overlay
    /// or modal window is up, and the two paths can never fire
    /// on the same press. Gates, all must pass:
    /// - a plain Escape press, first press only, no modifiers
    ///   (repeats ignored: holding Esc must not walk the whole
    ///   drill stack in one hold);
    /// - no widget holds focus — the established idiom of the
    ///   Delete/undo keys: a focused TextEdit keeps Escape for
    ///   its own cancel (folder rename, the detail's meta and
    ///   renumber edits all cancel in place), and egui's blur
    ///   on Escape must not be misread as anything else;
    /// - no overlay or dialog is open (`delete_key_dialog_open`,
    ///   shared verbatim: the overlay stack, the login window —
    ///   whose own Esc closes it — the delete confirm, the
    ///   share dialogs, the toolbar menus);
    /// - no drag/press/pick interaction is live
    ///   (`esc_interaction_active`): those cancel themselves
    ///   with this same press in the render pass.
    /// On a hit the press is consumed, so no later reader in
    /// the frame can re-interpret it.
    pub(crate) fn deckbar_back_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Escape
                        && *pressed
                        && !*repeat
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.command
                        && !modifiers.shift
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if text_input_focused(ctx) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if popup_open(ctx) {
            return;
        }
        if self.esc_interaction_active() {
            return;
        }
        // Esc cancels the pending clipboard before it
        // navigates back (spec §4.2/§4.5; cut-state ruling
        // 2026-12-21): a cut card wears its faded/dashed
        // state until Esc, a consuming paste, or a re-cut /
        // re-copy — so Esc's first job while anything is
        // pending is cancelling that state, on every face.
        // This seat replaces the two face-local copies
        // (#20 workspace, #31 body) that only fired where
        // they stood and lost to this very back key on
        // drill faces; the gates above keep the standing
        // priorities — text edit, dialog/overlay, popup and
        // armed drag each own Esc first, and the clipboard
        // survives those presses. A second Esc then backs.
        if !self.page_ref.clipboard.is_empty() {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            self.page_ref.clipboard.escape();
            self.say(tr("已取消剪贴板中的待粘贴内容"));
            return;
        }
        if self.deckbar_back_label().is_none() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        self.deckbar_back();
    }

    /// Any overlay or standalone dialog that must shield the
    /// wall from the keyboard Delete shortcut. The overlay
    /// stack covers Confirm / Light / PickTemplate / PageEdit /
    /// DeckInfo / Present; the rest are the
    /// App-level windows and modals drawn beside it, plus the
    /// index detail's pending more-action modal and the
    /// toolbar popup menus. (The search results are a page
    /// of their own since line WF, not a floating window;
    /// the page carries no delete targets, so Delete there
    /// is the bar's usual no-target no-op and needs no
    /// shield entry here.)
    /// (This predicate also gates the deckbar Esc-as-back
    /// key, which is why the index face's delete confirmation
    /// registers here since line US made it a true modal:
    /// its Esc must dismiss the dialog, never navigate.)
    pub(crate) fn delete_key_dialog_open(&self) -> bool {
        // Esc-as-back's gate: any overlay owns Escape
        // (the overlay stack closes it), so the back key
        // stands down under every overlay, Light included.
        if !self.overlays.is_empty() {
            return true;
        }
        self.modal_dialog_open()
    }

    /// A TRUE modal shields the face beneath from the
    /// keyboard chords (Delete / Ctrl+C/X/V/Z/Y): a
    /// non-Light overlay (Confirm / PageEdit / Present /
    /// info panels / assemblies) or a standalone dialog.
    /// A Light is a FACE, not a modal — while it tops
    /// the stack the chords resolve against it (#105
    /// rail first), which the old any-overlay gate made
    /// unreachable: every chord died under #105.
    pub(crate) fn modal_dialog_open(&self) -> bool {
        if self
            .overlays
            .iter()
            .any(|o| !matches!(o, Overlay::Light(_)))
            || self.login_open
            || self.about_open
            || self.folder_sync_open
            || self.msg_clear_open
            || self.media.dialog_open()
            || self.pptx_export.is_some()
            || self.must_change_pw
            || self.folder_delete_confirm.is_some()
            || self
                .index
                .canonical_index_manage
                .as_ref()
                .map_or(false, |m| {
                    m.kind == crate::index::CanonicalIndexManageKind::Delete
                })
            || self.share_dialog.is_some()
            || self.pull_dialog.is_some()
            || self.content.module_delete_confirm.is_some()
            || self.trash.confirm.is_some()
            || self.trash.module_confirm.is_some()
            || self.trash.index_confirm.is_some()
            || self.trash.item_confirm.is_some()
            || self.trash.empty_confirm
            || self.products.wall_delete_confirm.is_some()
            || self.workspace_controls.menu_open()
        {
            return true;
        }
        false
    }
}

#[cfg(test)]
mod q7_key_tests {
    use super::*;

    #[test]
    fn message_clip_text_matches_the_menu_form() {
        assert_eq!(message_clip_text("标题", ""), "标题");
        assert_eq!(message_clip_text("标题", "正文"), "标题\n正文");
    }

    #[test]
    fn recent_focus_registry_id_is_stable() {
        // The writer (home.rs) and the chord readers name
        // the registration through this one constructor.
        assert_eq!(recent_focus_id(), egui::Id::new("q7-recent-focus"));
    }
}
