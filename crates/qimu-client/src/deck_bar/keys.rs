//! 键盘镜像：返回 / 删除 / 撤销 / 重做 / 粘贴 / 剪切 / 复制 / Esc。

use crate::*;
use super::*;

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
                SrFrame::Deck(_) => Some("关闭条目详情"),
                SrFrame::Wall => None,
            },
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(_) => Some(if self.content_light_open() {
                    // Prototype updateBarAvail: while a full-page
                    // view (#406) tops the stack, sdClose reads
                    // 关闭当前整页视图 — the close still lands
                    // back on the detail frame (T4).
                    "关闭当前整页视图"
                } else if self.top_unit_deck_view() != UnitDeckView::Detail {
                    // A native deck view (缩略 / 备注) is open
                    // in the detail body: back folds it to the
                    // detail face (deckbar_back's order, after
                    // the light), worded like the embedded
                    // normal view's return.
                    "返回内容页"
                } else if self.content.stack.depth() > 2 {
                    "返回上一层"
                } else {
                    "退回内容长卷"
                }),
                ContentFrame::Wall(_) => None,
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Overview(_) => None,
                // While a #406 light tops the detail, sdClose
                // closes the light, not the frame (deckbar_back
                // is Light-first here too) — the label says so,
                // exactly as the Content arm words it.
                IndexFrame::Detail(_)
                    if self
                        .overlays
                        .iter()
                        .any(|o| matches!(o, Overlay::Light(_))) =>
                {
                    Some("关闭当前整页视图")
                }
                _ => Some("返回上一层"),
            },
            Page::Trash => match self.trash.stack.top() {
                TrashFrame::Preview(_) => Some("返回上一层"),
                TrashFrame::List(_) => None,
            },
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Detail(_) | ReviewFrame::Submission(_)
                    )
                {
                    Some("返回上一层")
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
                } else if self.close_top_unit_deck_view() {
                    // A native deck view (缩略 / 备注) is open
                    // in the detail body: back folds it to the
                    // detail face, one level at a time — the
                    // frame stays (the notes view commits on
                    // the way out). Its place in this order is
                    // the embedded normal view's, after the
                    // light.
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
                } else {
                    // Tag first: acting on the frame must not
                    // happen while a stack borrow is alive.
                    let top = match self.index.stack.top() {
                        IndexFrame::Detail(_) => 1,
                        IndexFrame::Overview(_) => 0,
                    };
                    match top {
                        1 => {
                            if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                                st.closed = true;
                            }
                        }
                        // 0 = the overview: a first-level
                        // page — the chain stops here.
                        _ => {}
                    }
                }
            }
            Page::Trash => {
                if matches!(self.trash.stack.top(), TrashFrame::Preview(_)) {
                    self.trash.stack.pop();
                } else {
                    // The list: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Detail(_) | ReviewFrame::Submission(_)
                    )
                {
                    self.review.stack.pop();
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
        }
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        // Index-detail entry selection takes the key first:
        // Delete removes the selected entries from the index
        // (the sdDel slot's precedence, same here). Line DF1:
        // the arm stands down while the canonical index
        // surface stands — its targets belong to the legacy
        // detail, which that face replaces; entry deletion
        // there is the face's own in-face action.
        if self.page == Page::Index
            && !self.index.canonical_workspace
            && !self.idx_view_switched()
            && !self.idx_entry_targets().is_empty()
        {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
            self.idx_remove_selected_entries();
            return;
        }
        // Canonical #31 face (line W): Delete removes the
        // face's selected page references through the
        // unified service, and the deletion is recorded
        // for undo (§9). Checked before the old #31 page
        // arm below, which a canonical frame must never
        // reach (its selection belongs to the old model).
        if let Some((unit_id, pages, ids)) = self.canonical_delete_ctx() {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
            });
            match self.page_ref_delete(&pages, &ids) {
                Ok(count) => {
                    self.say(format!("已删除 {count} 条页面引用"));
                    self.reload_canonical_frame(&unit_id);
                }
                Err(e) => self.say(format!("操作失败：{e}")),
            }
            return;
        }
        // #31 page selection takes the key the same way: the
        // pages leave the shown working version — and with a
        // published selection the key explains, but never
        // falls through to the block-level targets behind it.
        let (page_targets, page_shown, page_editable) = self.unit_page_bar_ctx();
        if !page_targets.is_empty() {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
            if page_editable {
                let (uid, vid) = match self.content.stack.top() {
                    ContentFrame::Unit(st) => (
                        st.unit_id.clone(),
                        page_shown
                            .as_ref()
                            .map(|v| s(v, "id"))
                            .unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                };
                if self.clip_delete_working_pages(&uid, &vid, &page_targets) {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                }
            } else {
                self.say("已发布版本的页面不能删除（请在草稿中操作）");
            }
            return;
        }
        let targets = self.deckbar_delete_targets();
        if targets.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        self.deckbar_delete_selection(targets);
    }

    /// Keyboard Ctrl+Z → the session undo stack (user ruling
    /// 2026-11-25). Same three gates as the Delete key, for the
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        // Canonical page-reference faces (line W): the chord
        // belongs to the app-level page-reference history
        // (spec §9.5). The old session stack keeps every
        // other face; the two never mix on one face — an
        // empty page-reference history here is a silent
        // no-op, not a fall-through to the old stack.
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
        if self.undo_stack.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Z));
        self.do_undo();
    }

    /// Keyboard Ctrl+Y (and its alias Ctrl+Shift+Z) → the
    /// session redo stack (user ruling 2026-11-25). The gates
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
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
        if self.redo_stack.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(mods, key));
        self.do_redo();
    }

    /// Keyboard Ctrl+V → the PPT paste dispatch (paste plan
    /// §2.4). Gates are `undo_key`'s three verbatim, plus the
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
        if ctx.memory(|m| m.focused().is_some()) {
            paste_log("paste_key", "pressed; guard focused=true -> swallowed");
            return;
        }
        if self.delete_key_dialog_open() {
            paste_log("paste_key", "pressed; guard delete-dialog open -> swallowed");
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            paste_log("paste_key", "pressed; guard follow-up prompt open -> swallowed");
            return;
        }
        if self.pick.is_some() {
            paste_log("paste_key", "pressed; guard pick in flight -> swallowed");
            return;
        }
        // Canonical #31 face (line W): paste lands through
        // the unified page-reference service on the face's
        // shown group (spec §5) — the fragment paste below
        // never sees a canonical frame.
        if self.canonical_unit_face_active() {
            paste_log("paste_key", "pressed; canonical face -> page-ref paste");
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
            self.canonical_paste_key();
            return;
        }
        // Canonical #20 face (line DF1): the canonical index
        // surface is the index page's default face, so Ctrl+V
        // there is the face's own service paste against the
        // one app clipboard (spec SS5) — the fragment dispatch
        // below keys its index landings on the legacy index
        // stack and must never fire under this face.
        if self.page == Page::Index && self.index.canonical_workspace {
            paste_log("paste_key", "pressed; canonical index face -> service paste");
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
            self.canonical_service_paste();
            return;
        }
        paste_log("paste_key", "pressed; all guards clear -> paste_dispatch");
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
        self.paste_dispatch();
    }

    /// Keyboard Ctrl+X → register a deferred cut over
    /// the #31 page selection (phase 2): the fragment is
    /// stored and the PendingCut record stands; the
    /// source pages do not move until a paste consumes
    /// the record (phase 3). Any shown version may be the
    /// source (internalclip fix 2026-12-02 — the record
    /// names a published version as-is and the landings
    /// resolve its endpoint to the working draft). With
    /// no page selection the chord falls through to the
    /// #30 wall's block selection (the same fix): the
    /// keyboard twin of the bar's wall cut button, same
    /// clip_copy_units immediate-trash semantics and the
    /// same post-success multi clear. With neither, the
    /// chord does nothing and is not consumed. The gates
    /// are paste_key's: first press only with repeats
    /// ignored, no widget focus (a focused TextEdit keeps
    /// Ctrl+X for its own text), no modal dialog,
    /// follow-up prompt or pick in flight. On a hit the
    /// press is consumed.
    pub(crate) fn cut_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::X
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            return;
        }
        if self.pick.is_some() {
            return;
        }
        // Canonical #31 face (line W): the chord registers
        // the face's click-ordered page selection in the app
        // clipboard (spec §4) — the old fragment clipboard
        // below never sees a canonical frame.
        if let Some((items, source)) = self.canonical_clip_source() {
            if items.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::X));
            let count = items.len();
            self.page_ref.clipboard.set_cut(items, source);
            self.say(format!(
                "已剪切 {count} 页：粘贴成功后来源引用才会移除"
            ));
            return;
        }
        let (targets, shown, _) = self.unit_page_bar_ctx();
        if targets.is_empty() {
            // #30 wall block selection (internalclip fix
            // 2026-12-02): the bar button's wall arm, keyed —
            // same store-then-trash call, and on success the
            // same multi clear the button performs on the
            // Wall frame (the anchor selection is the
            // button's to leave standing too).
            let wall = self.wall_bar_targets();
            if wall.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::X));
            if self.clip_copy_units(&wall, true) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::X));
        let prep = match self.content.stack.top() {
            ContentFrame::Unit(st) => Some((
                st.unit_id.clone(),
                shown.as_ref().map(|v| s(v, "id")).unwrap_or_default(),
            )),
            _ => None,
        };
        if let Some((uid, vid)) = prep {
            if !uid.is_empty() && !vid.is_empty() {
                self.clip_register_pending_cut(&uid, &vid, &targets);
            }
        }
    }

    /// Keyboard Ctrl+C → copy the #31 page selection to
    /// the PPT clipboard (phase 2): the keyboard twin of
    /// the bar's copy button for page selections — any
    /// version serves, copying out of a published
    /// snapshot is a read. The store inside retires any
    /// standing pending cut (clip_store's rule: a fresh
    /// copy replaces the clipboard, so the cut record
    /// describing the old fragment retires with it).
    /// Gates and consumption are cut_key's. With no page
    /// selection the chord falls through to the #30
    /// wall's block selection (internalclip fix
    /// 2026-12-02), the bar button's wall copy keyed —
    /// no selection state changes on a copy.
    pub(crate) fn copy_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::C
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            return;
        }
        if self.pick.is_some() {
            return;
        }
        // Canonical #31 face (line W): see cut_key — the
        // chord registers the click-ordered page selection
        // in the app clipboard as a copy (spec §4).
        if let Some((items, source)) = self.canonical_clip_source() {
            if items.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C));
            let count = items.len();
            self.page_ref.clipboard.set_copy(items, source);
            self.say(format!("已复制 {count} 页"));
            return;
        }
        let (targets, shown, _) = self.unit_page_bar_ctx();
        if targets.is_empty() {
            // #30 wall block selection (internalclip fix
            // 2026-12-02): the bar button's wall copy arm,
            // keyed — same clip_copy_units call.
            let wall = self.wall_bar_targets();
            if wall.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C));
            self.clip_copy_units(&wall, false);
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C));
        let prep = match (self.content.stack.top(), &shown) {
            (ContentFrame::Unit(st), Some(shown)) => Some((
                st.unit_id.clone(),
                s(shown, "id"),
                self.unit_name(&st.unit_id),
            )),
            _ => None,
        };
        if let Some((uid, vid, source)) = prep {
            self.clip_copy_pages(&uid, &vid, &targets, &source);
        }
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
        // The version-dive's Esc belongs to the pick bar's
        // confirm bar in #31 (it cancels the dive and
        // returns to the wall pick), never to the app's
        // back chain.
        if self.pick_version_target().is_some() {
            return true;
        }
        // The 更换版本 session (user ruling 2026-12-04
        // 23:20): Esc is the swap bar's own cancel while
        // the session's #31 stands on top — the pick bar
        // consumes the key in its render pass, so the
        // app-level back key stands down. Scoped to the
        // session's frame: anywhere else the session is
        // stale and the bar drops it on its next render.
        if let Some(session) = &self.version_swap {
            if matches!(
                self.content.stack.top(),
                ContentFrame::Unit(st) if st.unit_id == session.unit_id
            ) {
                return true;
            }
        }
        if self.card_press.is_some() || self.folder_press.is_some() {
            return true;
        }
        // The #105 bind session (user ruling 2026-12-03):
        // Esc is the session's own — it steps back a dive
        // level or cancels back to the light — consumed by
        // the hosting face in its own render pass (the wall
        // and the unit detail), so the app-level back key
        // stands down while the session is live.
        if matches!(self.pick, Some(PickState::Bind { .. })) {
            return true;
        }
        // The #20 → #30 create pick (user ruling 2026-12-02):
        // Esc cancels the pick and returns to #20 — the pick
        // bar consumes the key in its own render pass, so the
        // app-level back key stands down while it is live,
        // the Bind discipline above.
        if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
            return true;
        }
        // The Insert pick （重选页面 / 插入条目， user
        // report 2026-12-04): Esc cancels the pick back to
        // the index detail — the pick bar consumes the key
        // in its own render pass, so the app-level back key
        // stands down while it is live, the CreateIndex
        // discipline above. (Before this arm the key fell
        // through to the back path, whose label is None at
        // the wall root — Esc read as dead in the pick.)
        if matches!(self.pick, Some(PickState::Insert { .. })) {
            return true;
        }
        // The swap pick （模块更换， user ruling 2026-12-04):
        // the same discipline — at the wall the pick bar
        // consumes Esc as the swap's cancel; inside the
        // version dive the pick_version_target arm above has
        // already claimed the key (the dive steps back to
        // the wall, the session alive).
        if matches!(self.pick, Some(PickState::SwapModule { .. })) {
            return true;
        }
        // The #105 bind drawer (phase 2): while it matches the
        // open light's page, Esc belongs to it — an armed or
        // pending drag cancels, a bare drawer closes — and
        // must not fall through to closing the light itself
        // (the drawer face settles the key in its own pass).
        if let Some(drawer) = &self.bind_drawer {
            if self.overlays.iter().any(|o| match o {
                Overlay::Light(l) => drawer.matches(l),
                _ => false,
            }) {
                return true;
            }
        }
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.page_press.is_some()
                || st.page_drag.is_some()
                || st.wp_press.is_some()
                || st.wp_drag.is_some()
                || st.hist_add_press.is_some()
                || st.hist_add_drag.is_some()
                || st.vh_press.is_some()
                || st.vh_drag.is_some()
                || st.renum_edit.is_some()
                || st.meta_edit.is_some()
                || st.pinned_seam.is_some()
                || st.vh_pinned_seam.is_some()
            {
                return true;
            }
        }
        // A pinned paste seam on the content wall retires with
        // this same press in the render pass (paste plan §2.2).
        if let ContentFrame::Wall(st) = self.content.stack.top() {
            if st.pinned_seam.is_some() {
                return true;
            }
        }
        // A pinned insertion seam on the index detail's entry
        // wall retires with this same press in the render pass
        // (B line — the content wall's rule above, carried to
        // the entry wall's pin).
        if let IndexFrame::Detail(st) = self.index.stack.top() {
            if st.pinned_seam.is_some() {
                return true;
            }
        }
        if let SrFrame::Deck(st) = self.showroom.stack.top() {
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
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.esc_interaction_active() {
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
    /// toolbar popup menus. The search-results window is
    /// deliberately NOT a shield: it is a persistent companion
    /// the wall stays fully interactive under, so selecting a
    /// card and pressing Delete keeps working while it floats.
    pub(crate) fn delete_key_dialog_open(&self) -> bool {
        if !self.overlays.is_empty()
            || self.login_open
            || self.about_open
            || self.folder_sync_open
            || self.msg_clear_open
            || self.media.dialog_open()
            || self.must_change_pw
            || self.folder_delete_confirm.is_some()
            || self.share_dialog.is_some()
            || self.pull_dialog.is_some()
            || self.push_dialog.is_some()
            || self.workspace_controls.menu_open()
        {
            return true;
        }
        match self.index.stack.top() {
            IndexFrame::Detail(st) => st.more_action.is_some() || st.merge_dialog.is_some(),
            _ => false,
        }
    }
}
