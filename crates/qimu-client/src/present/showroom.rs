//! showroom 放映 UI：`showroom_present` 与放映槽 UI（`present_ui`）。

use crate::*;
use super::*;

impl App {
    /// The 讲稿视图 (prototype presentDlg): a full-page stream —
    /// one row per page, the rendered slide on the left and
    /// its notes column on the right, at the layout the cleanup
    /// ruling set (title-only header, the slide at the
    /// prototype notes-row share 0.55 / 1.55 of the row). The
    /// right column is the note box alone (row layout
    /// ruling 2026-12-01): the box is the column's only frame
    /// and stands as tall as the slide; inside it the row's
    /// meta — page number, page title, the 前移/后移 icon
    /// buttons — rides as the box's first row, on one line,
    /// and the note body fills what the box's header rows
    /// leave. The note
    /// box carries the site-standard note discipline merged
    /// from #406 (notes convergence, user ruling 2026-11-30):
    /// a display state and an edit state, a double-click on
    /// the box opens the editor, Esc cancels, focus loss
    /// commits in place (never a version bump), a failed
    /// save keeps the editor and its buffer, and in org mode
    /// the box is dual-track — the official script read-only,
    /// a personal note stored only on this machine. Rows
    /// reorder two ways that coexist: the 前移/后移 icon
    /// buttons and a long-press drag armed on the slide or
    /// on the notes area (the #211 wall's
    /// gate, seam and ghost); either way the parallel arrays
    /// permute together, each page keeps its title, its edit
    /// buffer and its identity-keyed track, and the new
    /// order folds into the deck frame's working order when
    /// this page closes (see sync_present_notes) — never an
    /// immediate write to the pinned order.
    pub(crate) fn showroom_present(&mut self, ui: &mut egui::Ui, st: &mut SrPresentState) {
        // Layout cleanup (user ruling 2026-11-30): no
        // breadcrumb row above the title, no header buttons
        // (the bottom fixed bar carries them), no meta
        // small-print line under the title. The header is the
        // std_title (cards.rs, user ruling 2026-12-01): the
        // name alone straight onto the body frame's top
        // padding, no self-added space above it. script_on
        // keeps its open-time value (true) — the notes are
        // the page. The deck host renders the item itself
        // through std_title (the double-click rename rides
        // the deck channel, as on #211); the other hosts
        // render the same title row in its display form —
        // their rename lives on their own pages (#7c's title
        // bar), never a second channel here.
        if st.host == NotesHost::Deck {
            // The deck frame's switched language is this
            // host's name context (names-by-language), as
            // on the deck's own faces; no matching frame
            // means no context.
            let deck_lang = match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == s(&st.item, "id") => {
                    d.view_lang.clone()
                }
                _ => None,
            };
            self.std_title(ui, &mut st.item, deck_lang, |_app, _ui| {});
        } else {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(std_title_text(&st.title)));
            });
        }
        if st.pages.is_empty() {
            // The empty state's gap takes the std_title B
            // segment's add_space (15), not the old 12 — the
            // title-to-content distance is the definition's
            // 5 + 15 on this page too (normalized 2026-12-01).
            ui.add_space(15.0);
            ui.label(
                egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        // B segment (title -> first row) = 20, composed the
        // #211 way (user ruling 2026-11-30): item_spacing 5 +
        // this add_space(15), trailing item_spacing zeroed
        // before the scroll area below.
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let org_on = self.org_attached();
        // Row outcomes, collected during the render and
        // applied after the scroll area (the frame's standing
        // pattern: a commit's index addresses the pre-move
        // order, and a move permutes the very arrays the rows
        // render from).
        let mut save_idx: Option<usize> = None;
        // S5: the page whose script edit Esc cancelled this
        // frame, if any — handled after the scroll area, next
        // to the focus-loss save it pre-empts.
        let mut cancel_idx: Option<usize> = None;
        // A note box double-clicked this frame: its editor
        // opens after the scroll area (opening seeds the
        // buffer, which the render above must not see move).
        let mut open_idx: Option<usize> = None;
        // A dual-track toggle click: (page identity, mine).
        let mut track_flip: Option<((String, usize), bool)> = None;
        // A reorder collected this frame — a 前移/后移 click
        // or a drag drop: (from, insertion seam) in the
        // pre-move sequence. Both channels share this one
        // application path below.
        let mut page_move: Option<(usize, usize)> = None;
        // Drag surfaces collected during the row render: the
        // slides (press surface) and the full rows (seam
        // geometry), in display order.
        let mut img_rects: Vec<(usize, egui::Rect)> = Vec::new();
        // The notes columns (the drag's second press surface,
        // row layout ruling 2026-11-30): a long press on a
        // row's notes area arms that row's drag exactly as a
        // press on its slide does.
        let mut note_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut row_rects: Vec<(usize, egui::Rect)> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt(("showroom-present", st.view_key.as_str()))
            .show(ui, |ui| {
                let total = st.pages.len();
                for idx in 0..total {
                    let (vid, slot, lang) = (
                        st.pages[idx].version_id.clone(),
                        st.pages[idx].slot,
                        st.pages[idx].lang.clone(),
                    );
                    let title = st.titles.get(idx).cloned().unwrap_or_default();
                    // A canonical row's save base is its
                    // page entity ref, not a scripts array
                    // (line UB's channel, re-based by line
                    // VY): either base covers the row.
                    let covered =
                        st.canon_notes.contains_key(&(vid.clone(), slot));
                    // Dual-track state for this page identity,
                    // loaded lazily on first render (org mode
                    // only — outside it the box is the one
                    // official note, edited as before). An
                    // existing personal note makes its track
                    // the default (the #406 derivation).
                    let (track_mine, track_my) = if org_on {
                        let t = st
                            .note_tracks
                            .entry((vid.clone(), slot))
                            .or_insert_with(|| {
                                let my = load_my_note(&vid, slot);
                                PresentNoteTrack {
                                    mine: my.is_some(),
                                    my_note: my,
                                }
                            });
                        (t.mine, t.my_note.clone())
                    } else {
                        (false, None)
                    };
                    let mine_track = org_on && track_mine;
                    let shown = present_row_shown(st, idx, org_on);
                    let row_editable = if org_on { mine_track } else { covered };
                    let is_editing = st.editing == Some(idx);
                    let row = ui.horizontal_top(|ui| {
                        let avail = ui.available_width();
                        let gap = 14.0;
                        let slide_w = if st.script_on {
                            // Row thumbnail caliber (user
                            // feedback 2026-11-30: the 0.40
                            // share still rendered too tall):
                            // the prototype's per-page notes
                            // row (deck-notes-row) grids its
                            // slide at .55fr against the note
                            // box's 1fr — a 0.55 / 1.55 share
                            // of the post-gap row, 16:9 — and
                            // the note box beside it matches
                            // its height. (The presentDlg
                            // stream's 1.7fr big-slide is a
                            // stage rendering, not a
                            // thumbnail; its 1.7 / 2.7 share
                            // was this row's stage-sized
                            // pre-cleanup caliber.)
                            // Row height floor (user ruling
                            // 2026-12-01 19:12): a flat 150.
                            // An earlier same-day caliber
                            // floored the row at the composed
                            // height of an index-detail entry
                            // card (20.1.1) at this width --
                            // up to 288 on wide windows -- and
                            // the user cut it to a plain 150
                            // minimum. The floor is applied to
                            // the width, converted back through
                            // the 9 / 16 ratio, so the slide
                            // keeps its exact shape and the
                            // note box keeps the slide's
                            // height; the note column absorbs
                            // the difference (its own 160
                            // floor below still applies).
                            // Row height ceiling (user ruling
                            // 2026-12-13): #101 rows cap at
                            // the same height as a 20.1.1
                            // entry card (288). The share
                            // above had no ceiling, so on
                            // wide windows the row outgrew
                            // every other card face; capping
                            // the width at 512 caps the row
                            // at 512 * 9 / 16 = 288, and the
                            // note column absorbs the
                            // difference. The 150 floor is
                            // below the cap, so narrow
                            // windows are unchanged.
                            ((avail - gap) * (0.55 / 1.55))
                                .max(200.0)
                                .max(150.0 * 16.0 / 9.0)
                                .min(512.0)
                        } else {
                            avail
                        };
                        let img_h = slide_w * 9.0 / 16.0;
                        // The left column is the slide alone
                        // (row layout ruling 2026-11-30): the
                        // caption row that rode under it —
                        // page title, page number and the move
                        // buttons — moved into the notes
                        // column on the right, so this column
                        // stands exactly as tall as the slide,
                        // and the row with it.
                        let col = ui.allocate_ui(
                            egui::vec2(slide_w, img_h),
                            |ui| {
                                self.thumb_ui_lang(
                                    ui,
                                    &vid,
                                    slot,
                                    slide_w,
                                    (!lang.is_empty()).then_some(lang.as_str()),
                                );
                            },
                        );
                        // The drag's press surface on this
                        // side: the slide itself. The notes
                        // column opposite is the second
                        // surface (see note_rects below).
                        img_rects.push((
                            idx,
                            egui::Rect::from_min_size(
                                col.response.rect.min,
                                egui::vec2(slide_w, img_h),
                            ),
                        ));
                        if st.script_on {
                            let note_w = (avail - gap - slide_w).max(160.0);
                            let mut box_rect: Option<egui::Rect> = None;
                            // The in-box track toggle's union
                            // rect (org mode), captured while
                            // the frame renders so the hit layer
                            // below can carve it out (the #406
                            // placement discipline).
                            let mut toggle_rect: Option<egui::Rect> = None;
                            // The in-box meta row's rect,
                            // captured the same way: the hit
                            // layer's header band ends below
                            // it (and below the toggle), so
                            // the row's buttons stay
                            // clickable.
                            let mut meta_rect: Option<egui::Rect> = None;
                            let note_col = ui.allocate_ui(egui::vec2(note_w, img_h), |ui| {
                                ui.with_layout(
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                    // The note box is the
                                    // column's only frame (row
                                    // layout ruling 2026-12-01):
                                    // it fills the column's whole
                                    // height — the slide's
                                    // height — and the row's meta
                                    // rides inside it as its
                                    // first row, in the user's
                                    // order on one line: page
                                    // number, page title, the
                                    // move buttons. The note
                                    // body below takes what the
                                    // box's header rows leave.
                                    let box_h = ui.available_height();
                                    let frame = egui::Frame::NONE
                                        .fill(palette_color(HOVER_BG))
                                        // Radius 6 (was 12 — pulled back
                                        // into the site radius scale
                                        // 0/2/4/6; user ruling 2026-11-30).
                                        .corner_radius(egui::CornerRadius::same(6))
                                        .inner_margin(egui::Margin {
                                            left: 14,
                                            right: 14,
                                            top: 12,
                                            bottom: 12,
                                        })
                                        .show(ui, |ui| {
                                            ui.set_min_width(note_w - 28.0);
                                            // The box fills the
                                            // column's height
                                            // (frame margins 12 + 12
                                            // come off the content
                                            // height).
                                            ui.set_min_height(
                                                (box_h - 24.0).max(0.0),
                                            );
                                            // The meta row — the
                                            // box's first row, on
                                            // one line: the page
                                            // number, then the
                                            // page title (12px,
                                            // faint / weak, the
                                            // stack's own forms;
                                            // an empty title
                                            // takes no space),
                                            // then the 前移 / 后移
                                            // icon buttons — the
                                            // icon system's one
                                            // plain arrow —
                                            // ChromeIcon::Back —
                                            // turned a quarter
                                            // turn up / down, in
                                            // the bar buttons'
                                            // box and three-state
                                            // style (see
                                            // row_move_button).
                                            // The position
                                            // disables and the
                                            // live-drag guard are
                                            // the retired text
                                            // buttons' own: a
                                            // click collected
                                            // while a row drag is
                                            // live belongs to the
                                            // drag, never to a
                                            // button (the #216
                                            // rail's guard).
                                            let meta_row = ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "第 {} 页",
                                                        idx + 1
                                                    ))
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                                if !title.is_empty() {
                                                    ui.add_space(6.0);
                                                    // The title is cut to
                                                    // the width the two
                                                    // move buttons leave
                                                    // (notes-overflow fix,
                                                    // user ruling
                                                    // 2026-12-01, plan A):
                                                    // the unbounded label
                                                    // here pushed the
                                                    // buttons out of the
                                                    // box on long titles.
                                                    // The full title
                                                    // rides the hover.
                                                    let title_w = (ui.available_width()
                                                        - 8.0
                                                        - 24.0
                                                        - 2.0 * ui.spacing().item_spacing.x
                                                        - 24.0)
                                                        .max(0.0);
                                                    // Left-anchored like the
                                                    // page-number label before
                                                    // it: add_sized would
                                                    // center a short title
                                                    // inside this box (its
                                                    // built-in layout is
                                                    // centered_and_justified),
                                                    // so the title would drift
                                                    // away from the number by
                                                    // an amount that depends
                                                    // on the title's length.
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(title_w, 24.0),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(&title)
                                                                        .size(12.0)
                                                                        .color(palette_color(TEXT_WEAK)),
                                                                )
                                                                .truncate(),
                                                            );
                                                        },
                                                    )
                                                    .response
                                                    .on_hover_text(&title);
                                                }
                                                ui.add_space(8.0);
                                                // A language-switched
                                                // view's order is locked
                                                // (langviews line): both
                                                // move buttons grey out
                                                // with the switch.
                                                if row_move_button(
                                                    ui,
                                                    idx > 0 && !st.order_locked,
                                                    "前移",
                                                    std::f32::consts::FRAC_PI_2,
                                                ) && st.page_drag.is_none()
                                                {
                                                    page_move = Some((idx, idx - 1));
                                                }
                                                if row_move_button(
                                                    ui,
                                                    idx + 1 < total && !st.order_locked,
                                                    "后移",
                                                    -std::f32::consts::FRAC_PI_2,
                                                ) && st.page_drag.is_none()
                                                {
                                                    page_move = Some((idx, idx + 2));
                                                }
                                            });
                                            meta_rect = Some(meta_row.response.rect);
                                            ui.add_space(6.0);
                                            if org_on {
                                                // Dual-track toggle at
                                                // the right end of the
                                                // box's own top row
                                                // (the #406 placement,
                                                // merged 2026-11-30);
                                                // disabled while this
                                                // row's editor is open,
                                                // as in #406.
                                                ui.horizontal(|ui| {
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add_enabled_ui(!is_editing, |ui| {
                                                                let mine_resp = ui
                                                                    .selectable_label(
                                                                        track_mine,
                                                                        tr("我的备注"),
                                                                    );
                                                                if mine_resp.clicked() {
                                                                    track_flip = Some((
                                                                        (vid.clone(), slot),
                                                                        true,
                                                                    ));
                                                                }
                                                                let official_resp = ui
                                                                    .selectable_label(
                                                                        !track_mine,
                                                                        tr("官方备注"),
                                                                    );
                                                                if official_resp.clicked() {
                                                                    track_flip = Some((
                                                                        (vid.clone(), slot),
                                                                        false,
                                                                    ));
                                                                }
                                                                toggle_rect = Some(
                                                                    mine_resp
                                                                        .rect
                                                                        .union(official_resp.rect),
                                                                );
                                                            });
                                                        },
                                                    );
                                                });
                                                ui.add_space(6.0);
                                            }
                                            // The body region (notes-overflow fix, user
                                            // ruling 2026-12-01, plan A): everything below
                                            // the header band lives in a scroll area whose
                                            // height is what the band leaves of the box —
                                            // measured here, not estimated, so the meta
                                            // row (30) and, in org mode, the toggle row
                                            // (30) are accounted exactly, and the hint
                                            // line below rides inside the same budget. A
                                            // long note scrolls inside its box; the box
                                            // itself never grows past the slide height.
                                            // Drag scrolling stays at the egui
                                            // default (touch only), so mouse drags
                                            // here belong to the long-press row drag
                                            // and to text selection, never to the
                                            // body scroll (the wheel still scrolls).
                                            // The salt is per page, so rows never
                                            // share a scroll state.
                                            let body_h = ui.available_height().max(0.0);
                                            let edit_rows =
                                                ((body_h / 19.0).floor() as usize).clamp(2, 5);
                                            egui::ScrollArea::vertical()
                                                .id_salt(("note-body-212", vid.as_str(), slot))
                                                .max_height(body_h)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                if is_editing {
                                                    let resp = ui.add(
                                                        egui::TextEdit::multiline(
                                                            &mut st.edits[idx],
                                                        )
                                                        .desired_width(ui.available_width())
                                                        .desired_rows(edit_rows)
                                                        .frame(egui::Frame::NONE)
                                                        .hint_text("暂无讲稿"),
                                                    );
                                                    if st.edit_focus {
                                                        resp.request_focus();
                                                        st.edit_focus = false;
                                                    }
                                                    // S5: Esc while this
                                                    // editor holds focus
                                                    // cancels the edit —
                                                    // the site-wide
                                                    // edit-surface rule
                                                    // (#406's note edit,
                                                    // the unit detail's
                                                    // meta edits). The
                                                    // global back key is
                                                    // focus-gated and
                                                    // never sees this Esc,
                                                    // so the frame takes
                                                    // it itself: surrender
                                                    // focus and let the
                                                    // cancel handling
                                                    // below restore the
                                                    // buffer; the
                                                    // focus-loss save the
                                                    // surrender sets up is
                                                    // suppressed there.
                                                    if resp.has_focus()
                                                        && ui.input(|i| {
                                                            i.key_pressed(egui::Key::Escape)
                                                        })
                                                    {
                                                        cancel_idx = Some(idx);
                                                        resp.surrender_focus();
                                                    }
                                                    if resp.lost_focus() {
                                                        save_idx = Some(idx);
                                                    }
                                                } else {
                                                    // Display state (the
                                                    // standard box's form):
                                                    // the note as weak
                                                    // text; the editor
                                                    // exists only while
                                                    // the row is being
                                                    // edited.
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(if shown.is_empty() {
                                                                "这一页暂无备注。"
                                                            } else {
                                                                &shown
                                                            })
                                                            .size(13.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                if mine_track && track_my.is_none() {
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                        )
                                                        .size(11.5)
                                                        .color(palette_color(TEXT_FAINT)),
                                                    );
                                                }
                                            });
                                        });
                                    box_rect = Some(frame.response.rect);
                                },
                                );
                            });
                            note_rects.push((idx, note_col.response.rect));
                            if !is_editing {
                                // Note-body hit layer (the
                                // #406 discipline, merged
                                // 2026-11-30): laid over the
                                // frame's rect below its
                                // header band, so the padding
                                // ring and blank space are live
                                // too — a double-click on the
                                // body opens the editor, a
                                // single click deliberately
                                // does nothing. The header
                                // band — the meta row with its
                                // buttons and, in org mode,
                                // the track toggle under it —
                                // is carved out whole, so its
                                // controls stay clickable and
                                // a double-click on them never
                                // opens the editor. Click/hover
                                // senses only — drags fall
                                // through to the page
                                // ScrollArea.
                                if let Some(full_rect) = box_rect {
                                    let mut hit_rects: Vec<egui::Rect> = Vec::new();
                                    // The header band — the
                                    // meta row and, under it,
                                    // the track toggle — is
                                    // carved out as one band
                                    // across the box's top; the
                                    // hit layer is the note
                                    // body below it.
                                    let header_bottom = [
                                        meta_rect.map(|r| r.max.y),
                                        toggle_rect.map(|r| r.max.y),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .fold(full_rect.min.y, |a: f32, b: f32| a.max(b));
                                    let body_rect = egui::Rect::from_min_max(
                                        egui::pos2(full_rect.min.x, header_bottom),
                                        full_rect.max,
                                    );
                                    if body_rect.height() > 0.0 {
                                        hit_rects.push(body_rect);
                                    }
                                    for (part, hit_rect) in hit_rects.iter().enumerate() {
                                        let box_resp = ui.interact(
                                            *hit_rect,
                                            ui.scope_id().with((
                                                "note_box_212",
                                                vid.as_str(),
                                                slot,
                                                part,
                                            )),
                                            if row_editable {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if row_editable {
                                            if box_resp.double_clicked() {
                                                open_idx = Some(idx);
                                            }
                                            let _ = box_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("双击编辑备注");
                                        } else if org_on {
                                            let _ = box_resp.on_hover_text(
                                                "官方备注只读；要记录个人备注，请切换到「我的备注」。",
                                            );
                                        } else {
                                            let _ = box_resp.on_hover_text(
                                                "此版本讲稿数据不完整，备注只读。",
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    });
                    row_rects.push((idx, row.response.rect));
                    ui.add_space(16.0);
                }
                // Row drag resolution (user ruling 2026-11-30):
                // the #211 wall's long-press discipline in one
                // column — the raw-pointer pattern the #216
                // rail uses, run against the slide and
                // notes-column rects collected above. While a drag is armed, the
                // insertion seam paints across the indicated
                // row boundary and the dragged slide floats as
                // the ghost; the release collects the drop as
                // a page_move, so the drag and the buttons
                // share the one application path below. The
                // seam is the first row whose vertical center
                // the pointer has not passed — the wall's
                // insertion seam in its vertical-list form.
                let seam_of = |pos: egui::Pos2| -> usize {
                    for (i, r) in &row_rects {
                        if pos.y < r.center().y {
                            return *i;
                        }
                    }
                    row_rects.len()
                };
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let primary_down = ui.input(|i| i.pointer.primary_down());
                let primary_released = ui.input(|i| i.pointer.primary_released());
                let now = ui.input(|i| i.time);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    st.page_press = None;
                    st.page_drag = None;
                }
                // A language-switched view's order is locked
                // (langviews line): the whole drag resolution
                // stands down, the press never arms.
                if let Some(pos) = pointer.filter(|_| !st.order_locked) {
                    if primary_down && st.page_drag.is_none() {
                        if st.page_press.is_none()
                            && ui.input(|i| i.pointer.primary_pressed())
                        {
                            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                                // A press starts on either
                                // surface: the slide, or the
                                // row's notes column (row
                                // layout ruling 2026-11-30 —
                                // the notes area is a press
                                // surface too). The one
                                // exception: the notes column
                                // of the row whose editor is
                                // open never arms — its
                                // gestures belong to the
                                // edit; that row's slide
                                // still arms, as before.
                                let hit = img_rects
                                    .iter()
                                    .find(|(_, r)| r.contains(origin))
                                    .map(|(idx, r)| (*idx, *r))
                                    .or_else(|| {
                                        note_rects
                                            .iter()
                                            .find(|(idx, r)| {
                                                r.contains(origin)
                                                    && st.editing != Some(*idx)
                                            })
                                            .map(|(idx, r)| (*idx, *r))
                                    });
                                if let Some((idx, rect)) = hit {
                                    st.page_press = Some(PagePress {
                                        slot: idx,
                                        title: st
                                            .titles
                                            .get(idx)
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
                            // An open note editor commits
                            // before the order moves under it
                            // (its row index is positional) —
                            // the #216 rail's rule, collected
                            // here and applied below.
                            if save_idx.is_none() {
                                save_idx = st.editing;
                            }
                            st.page_drag = Some(slot);
                        }
                    }
                    if let Some(from) = st.page_drag {
                        let target = seam_of(pos);
                        let painter = ui.painter();
                        if let Some((_, r)) = row_rects.get(target) {
                            painter.hline(
                                r.x_range(),
                                r.top() - 4.0,
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        } else if let Some((_, r)) = row_rects.last() {
                            painter.hline(
                                r.x_range(),
                                r.bottom() + 4.0,
                                egui::Stroke::new(2.5, ACCENT),
                            );
                        }
                        if let Some(page) = st.pages.get(from) {
                            let (gvid, gslot, glang) = (
                                page.version_id.clone(),
                                page.slot,
                                page.lang.clone(),
                            );
                            let gw = img_rects
                                .iter()
                                .find(|(i, _)| *i == from)
                                .map(|(_, r)| r.width())
                                .unwrap_or(200.0);
                            let ghost = egui::Rect::from_min_size(
                                pos - egui::vec2(gw / 2.0, 10.0),
                                egui::vec2(gw, gw * 9.0 / 16.0),
                            );
                            if let Some(tex) = self.thumb_lang(
                                &gvid,
                                gslot,
                                (!glang.is_empty()).then_some(glang.as_str()),
                            ) {
                                painter.image(
                                    tex.id(),
                                    ghost,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                                );
                            } else {
                                painter
                                    .rect_filled(ghost, 0.0, palette_color(HOVER_BG));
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
                            let target = seam_of(pos);
                            if page_move.is_none() {
                                page_move = Some((from, target));
                            }
                        }
                        st.page_press = None;
                    }
                } else if !primary_down {
                    st.page_press = None;
                    st.page_drag = None;
                }
            });
        // S5: an Esc-cancelled edit restores its buffer from
        // the row's shown text and never reaches the save
        // path — Esc means the edit did not happen. The
        // editor closes with it, and a recorded save failure
        // for the row is moot once its buffer is restored.
        if let Some(idx) = cancel_idx {
            if save_idx == Some(idx) {
                save_idx = None;
            }
            if idx < st.edits.len() {
                st.edits[idx] = present_row_shown(st, idx, org_on);
            }
            if st.editing == Some(idx) {
                st.editing = None;
            }
            if st.edit_failed == Some(idx) {
                st.edit_failed = None;
            }
        }
        if let Some(idx) = save_idx {
            self.commit_present_row(st, idx);
        }
        // A dual-track toggle flip lands in the identity-keyed
        // track map; the row's shown text re-derives from it
        // next frame.
        if let Some(((fvid, fslot), mine)) = track_flip {
            let entry = st
                .note_tracks
                .entry((fvid.clone(), fslot))
                .or_insert_with(|| {
                    let my = load_my_note(&fvid, fslot);
                    PresentNoteTrack {
                        mine: my.is_some(),
                        my_note: my,
                    }
                });
            entry.mine = mine;
        }
        // Opening a row's editor: another row's open editor
        // commits first (the #216 page-switch rule), then the
        // buffer seeds from the row's shown text — unless the
        // row carries a failed commit's buffer on the same
        // track, which re-entering must show, not overwrite
        // (the failure-retention discipline; edit_failed only
        // ever records official-track failures, and the mine
        // track never re-seeds from it).
        if let Some(idx) = open_idx {
            if let Some(cur) = st.editing {
                if cur != idx {
                    self.commit_present_row(st, cur);
                }
            }
            if st.editing != Some(idx) && idx < st.pages.len() {
                let mine_now = org_on
                    && st
                        .note_tracks
                        .get(&(
                            st.pages[idx].version_id.clone(),
                            st.pages[idx].slot,
                        ))
                        .is_some_and(|t| t.mine);
                let keep_failed = st.edit_failed == Some(idx) && !mine_now;
                if !keep_failed && idx < st.edits.len() {
                    st.edits[idx] = present_row_shown(st, idx, org_on);
                }
                st.edit_failed = None;
                st.editing = Some(idx);
                st.edit_focus = true;
            }
        }
        // Apply a collected reorder AFTER any note commit
        // (the commit's index addresses the pre-move order).
        // An editor still open over the move closes first —
        // its row index is positional; its buffer permutes
        // with its page below, and a failed commit's buffer
        // survives the close through edit_failed (above).
        if let Some((from, seam)) = page_move {
            if let Some(cur) = st.editing {
                self.commit_present_row(st, cur);
                st.editing = None;
            }
            fn move_one<T>(v: &mut Vec<T>, from: usize, seam: usize) {
                if from >= v.len() {
                    return;
                }
                let x = v.remove(from);
                let mut at = seam;
                if at > from {
                    at -= 1;
                }
                at = at.min(v.len());
                v.insert(at, x);
            }
            move_one(&mut st.pages, from, seam);
            move_one(&mut st.edits, from, seam);
            move_one(&mut st.titles, from, seam);
            // The move is view-local until the close folds
            // it into the host: record it as the identity
            // sequence the projection re-applies over each
            // fresh derivation (view ruling 2026-12-04).
            st.view_order = Some(st.pages.iter().map(page_identity).collect());
        }
    }

    /// Playback uses the same DeckCraft thumbnails as the detail page until
    /// the DeckCraft playback view is connected.
    pub(crate) fn start_present_from_deck(&mut self, ui: &egui::Ui) {
        let SrFrame::Deck(deck) = self.showroom.stack.top() else {
            return;
        };
        let item = deck.item.clone();
        let pages = deck.pages.clone();
        self.start_presentation(ui, &item, &pages, false);
    }

    pub(crate) fn start_presentation(
        &mut self,
        ui: &egui::Ui,
        detail: &Value,
        deck: &[ShowroomPage],
        speaker: bool,
    ) {
        if deck.is_empty() {
            self.msg = "没有可放映的页面".into();
            return;
        }
        let (pages, scripts): (Vec<_>, Vec<_>) = deck
            .iter()
            .map(|page| ((page.version_id.clone(), page.slot), page.note.clone()))
            .unzip();
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        self.overlays.push(Overlay::Present(PresentState {
            title: s(detail, "title"),
            pages,
            scripts,
            cur: 0,
            speaker,
            blackout: false,
            menu_open: false,
            started: std::time::Instant::now(),
        }));
    }

    pub(crate) fn end_present(&mut self, ui: &egui::Ui) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }

    pub(crate) fn present_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut p: PresentState,
    ) -> Option<Overlay> {
        if p.pages.is_empty() {
            self.end_present(ui);
            return None;
        }
        // Navigation input: → / ↓ / Space / Enter advance, ← / ↑
        // go back, wheel too; B toggles the blackout.
        let (fwd, back, black) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowRight)
                    || i.key_pressed(egui::Key::ArrowDown)
                    || i.key_pressed(egui::Key::Space)
                    || i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::B),
            )
        });
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if fwd || wheel < -10.0 {
            p.cur = (p.cur + 1).min(p.pages.len() - 1);
        }
        if back || wheel > 10.0 {
            p.cur = p.cur.saturating_sub(1);
        }
        if black {
            p.blackout = !p.blackout;
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));

        let mut exit = false;
        let mut toggle_speaker = false;
        let mut toggle_black = false;
        let mut menu_open_now = false;
        egui::Area::new(egui::Id::new("presenter"))
            .fixed_pos(screen.min)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                let painter = ui.painter();
                // A28 stage black (prototype value, an intentional
                // exception to the app token set).
                let stage_bg = egui::Color32::from_rgb(0x0B, 0x0D, 0x0C);
                painter.rect_filled(rect, 0.0, stage_bg);
                let top_h = if p.speaker { 40.0 } else { 0.0 };
                let rail_w = if p.speaker { 300.0 } else { 0.0 };
                let stage = egui::Rect::from_min_max(
                    egui::pos2(rect.min.x, rect.min.y + top_h),
                    egui::pos2(rect.max.x - rail_w, rect.max.y),
                );
                if !p.blackout {
                    let (vid, page) = &p.pages[p.cur];
                    if let Some(tex) = self.thumb(vid, *page) {
                        let ts = tex.size_vec2();
                        if ts.x > 0.0 && ts.y > 0.0 {
                            let scale = (stage.width() / ts.x).min(stage.height() / ts.y);
                            let r = egui::Rect::from_center_size(stage.center(), ts * scale);
                            painter.image(
                                tex.id(),
                                r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        }
                    }
                }
                // Progress: a thin accent line along the bottom.
                let frac = (p.cur + 1) as f32 / p.pages.len() as f32;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x, rect.max.y - 3.0),
                        egui::pos2(rect.min.x + rect.width() * frac, rect.max.y),
                    ),
                    0.0,
                    ACCENT,
                );
                if p.speaker {
                    // Speaker top bar: title / timer / position.
                    let secs = p.started.elapsed().as_secs();
                    let bar_text = format!(
                        "{}    {:02}:{:02}    {} / {}",
                        p.title,
                        secs / 60,
                        secs % 60,
                        p.cur + 1,
                        p.pages.len()
                    );
                    let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let g = painter.layout_no_wrap(bar_text, font, egui::Color32::from_gray(220));
                    painter.galley(
                        egui::pos2(rect.min.x + 16.0, rect.min.y + 12.0),
                        g,
                        egui::Color32::from_gray(220),
                    );
                    // Right rail: next page preview + this page's
                    // speaker notes.
                    let rail = egui::Rect::from_min_max(
                        egui::pos2(rect.max.x - rail_w, rect.min.y + top_h),
                        rect.max,
                    );
                    painter.rect_filled(rail, 0.0, egui::Color32::from_rgb(0x14, 0x17, 0x16));
                    let mut y = rail.min.y + 14.0;
                    let small = egui::FontId::new(11.5, egui::FontFamily::Proportional);
                    let gray = egui::Color32::from_gray(160);
                    let g = painter.layout_no_wrap(tr("下一页").to_string(), small.clone(), gray);
                    painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                    y += 22.0;
                    if p.cur + 1 < p.pages.len() {
                        let (nvid, npage) = &p.pages[p.cur + 1];
                        if let Some(tex) = self.thumb(nvid, *npage) {
                            let w = rail.width() - 28.0;
                            let h = w * tex.size_vec2().y / tex.size_vec2().x.max(1.0);
                            let r = egui::Rect::from_min_size(
                                egui::pos2(rail.min.x + 14.0, y),
                                egui::vec2(w, h),
                            );
                            painter.image(
                                tex.id(),
                                r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                            y += h + 14.0;
                        }
                    } else {
                        let g = painter.layout_no_wrap(
                            tr("（最后一页）").to_string(),
                            small.clone(),
                            gray,
                        );
                        painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                        y += 22.0;
                    }
                    let g = painter.layout_no_wrap(tr("讲稿").to_string(), small.clone(), gray);
                    painter.galley(egui::pos2(rail.min.x + 14.0, y), g, gray);
                    y += 22.0;
                    let script = p.scripts.get(p.cur).cloned().unwrap_or_default();
                    let body_font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                    let g = painter.layout(
                        if script.is_empty() {
                            tr("（本页无讲稿）").to_string()
                        } else {
                            script
                        },
                        body_font,
                        egui::Color32::from_gray(225),
                        rail.width() - 28.0,
                    );
                    painter.galley(
                        egui::pos2(rail.min.x + 14.0, y),
                        g,
                        egui::Color32::from_gray(225),
                    );
                }
                if resp.clicked() && !p.speaker {
                    p.cur = (p.cur + 1).min(p.pages.len() - 1);
                }
                let menu_resp = resp.context_menu(|ui| {
                    if ui
                        .button(if p.blackout {
                            tr("黑屏 ✓")
                        } else {
                            tr("黑屏")
                        })
                        .clicked()
                    {
                        toggle_black = true;
                        ui.close();
                    }
                    if ui
                        .button(if p.speaker {
                            tr("演讲者视图 ✓")
                        } else {
                            tr("演讲者视图")
                        })
                        .clicked()
                    {
                        toggle_speaker = true;
                        ui.close();
                    }
                    if ui.button(tr("结束放映")).clicked() {
                        exit = true;
                        ui.close();
                    }
                });
                menu_open_now = menu_resp.is_some();
            });
        p.menu_open = menu_open_now;
        if toggle_black {
            p.blackout = !p.blackout;
        }
        if toggle_speaker {
            p.speaker = !p.speaker;
        }
        if exit {
            self.end_present(ui);
            return None;
        }
        Some(Overlay::Present(p))
    }
}
