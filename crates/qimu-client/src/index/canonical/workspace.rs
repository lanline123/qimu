//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(in crate::index) fn canonical_index_workspace_ui(&mut self, ui: &mut egui::Ui) {
        // The wall's list reads, cached on the library's
        // change stamp (perf batch 2026-12-12): this face
        // used to re-run both full-list dispatches — SQL,
        // Value serialization, deep clones — on every
        // frame, drill page included. While the stamp
        // stands nothing committed anywhere, so the cached
        // lists are the lists; a moved stamp re-reads once
        // and re-caches. A contended stamp (background
        // writer holding the store) serves the standing
        // cache for that frame rather than queueing the
        // frame thread; with no library open there is no
        // cache to serve and the reads answer empty exactly
        // as before.
        let stamp = self.local_change_stamp();
        let cached = match (&self.index.canonical_wall_cache, stamp) {
            (Some((cached_stamp, indexes, modules, names)), Some(now))
                if *cached_stamp == now =>
            {
                Some((indexes.clone(), modules.clone(), names.clone()))
            }
            (Some((_, indexes, modules, names)), None) if self.local.is_some() => {
                Some((indexes.clone(), modules.clone(), names.clone()))
            }
            _ => None,
        };
        let mut reads_ok = true;
        let (indexes, modules, module_names) = match cached {
            Some(hit) => hit,
            None => {
                // A failed read never enters the cache: the
                // empty fallback paints this frame exactly as
                // before, and the next frame retries instead
                // of serving a cached empty wall until some
                // unrelated write moves the stamp.
                let indexes_read = self.call_work("GET", "/v1/module-indexes", None);
                let modules_read = self.call_work("GET", "/v1/modules", None);
                reads_ok = indexes_read.is_ok() && modules_read.is_ok();
                let indexes = indexes_read
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let modules = modules_read
                    .ok()
                    .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let module_names: std::collections::HashMap<String, String> = modules
                    .iter()
                    .map(|m| (s(m, "id"), s(m, "name")))
                    .collect();
                // The nav tree's selection derivation reads the open
                // canonical index's home folder from this map (line
                // DF3): refreshed with every list read, the way the
                // legacy derivation read the Detail frame's index.
                self.index.canonical_index_folders = indexes
                    .iter()
                    .map(|ix| (s(ix, "id"), s(ix, "folder_id")))
                    .collect();
                // The drill page's identity name rides the same
                // read (line YB): the shell's page chip names the
                // open index from this memo.
                self.index.canonical_index_names = indexes
                    .iter()
                    .map(|ix| (s(ix, "id"), s(ix, "name")))
                    .collect();
                let indexes = std::rc::Rc::new(indexes);
                let modules = std::rc::Rc::new(modules);
                let module_names = std::rc::Rc::new(module_names);
                if let (Some(stamp), true) = (stamp, reads_ok) {
                    self.index.canonical_wall_cache = Some((
                        stamp,
                        indexes.clone(),
                        modules.clone(),
                        module_names.clone(),
                    ));
                }
                (indexes, modules, module_names)
            }
        };

        let mut actions: Vec<CanonicalAction> = Vec::new();

        // Esc cancels the pending clipboard (spec SS4.2/SS4.5)
        // at the one app-level seat (deck_bar/keys.rs
        // deckbar_back_key, cut-state line 2026-12-21) —
        // every face, before Esc-as-back; overlays/dialogs/
        // popups/armed drags and this wall's blank-area
        // paste menu still own Esc first there.

        // Line DF1: no "back to the legacy wall" exit — this
        // face IS the index page's wall now; leaving the page
        // runs through the sidebar like every other page.
        // No title bar or create form stands at the wall's
        // head (line UM, the #30 slimming's counterpart —
        // user ruling 2026-12-06 18:29): the wall starts
        // straight at its folder sections, and creating an
        // index runs through the one-step dialog alone (line
        // G3), whose own head carries the name field every
        // entry point shares.

        // The list's folder sections (line DF3, gap G1):
        // the sidebar seats land here — the one-shot scroll
        // intent is taken now and spent inside the scroll
        // area, the filter anchor admits its subtree, and
        // the partition is this frame's pure function of
        // the list read and the folder table.
        let canonical_scroll = self.index.canonical_scroll.take();
        let canonical_filter = self.index.canonical_filter.clone();
        let folder_set = canonical_filter
            .as_ref()
            .map(|anchor| index_controls::folder_subtree(&self.folders, "index", anchor));
        // The toolbar search's landing on this wall (line
        // XW, user ruling 2026-12-07 09:21): the term the
        // toolbar run left in `canonical_search` narrows
        // the partition by index name / note — in wall
        // mode only; an open index's workspace reads the
        // full list exactly as before. An empty term is
        // the full wall (clearing the term is the exit).
        // The sections partition, memoized on its full
        // input key (perf batch 2026-12-12): list stamp,
        // folders generation, search, filter, language
        // priority and wall-vs-drill mode. Without a stamp
        // (no library / contended) the partition computes
        // directly, as before.
        let priority = self.lang_priority_codes();
        let sections_key = stamp.filter(|_| reads_ok).map(|stamp| {
            (
                stamp,
                self.folders_gen,
                self.index.canonical_search.clone(),
                canonical_filter.clone(),
                priority.clone(),
                self.index.canonical_selected_id.is_none(),
            )
        });
        let sections = match (&self.index.canonical_sections_cache, &sections_key) {
            (Some((cached_key, sections)), Some(key)) if cached_key == key => {
                sections.clone()
            }
            _ => {
                let shown_owned: Vec<Value>;
                let shown_indexes: &[Value] = if self.index.canonical_selected_id.is_none()
                    && !self.index.canonical_search.trim().is_empty()
                {
                    // Query lowered once for the whole pass,
                    // fields borrowed (perf line P5).
                    let query = crate::workspace_controls::wall_search_query(
                        &self.index.canonical_search,
                    );
                    shown_owned = indexes
                        .iter()
                        .filter(|ix| {
                            crate::workspace_controls::wall_search_hit_lowered(
                                &query,
                                &[
                                    ix.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                                    ix.get("note").and_then(|v| v.as_str()).unwrap_or(""),
                                ],
                            )
                        })
                        .cloned()
                        .collect();
                    &shown_owned
                } else {
                    &indexes
                };
                let sections = std::rc::Rc::new(canonical_index_sections(
                    shown_indexes,
                    &self.folders,
                    &priority,
                    folder_set.as_ref(),
                ));
                if let Some(key) = sections_key {
                    self.index.canonical_sections_cache =
                        Some((key, sections.clone()));
                }
                sections
            }
        };
        // The wall cards' derived facts (line UC): cover
        // version + entry count per listed index, from the
        // branch-head read, memoized on IndexState. The
        // memo's key is (branch, presentation language) —
        // resolution is a function of both, so a change of
        // either drops the whole map before any fact is
        // derived under the new context. Facts are computed
        // here, ahead of the render, like every other read
        // this face makes — never inside an egui closure.
        let wall_key = (self.index.canonical_branch.clone(), self.pref_lang());
        if self.index.canonical_wall_facts_key != wall_key {
            self.index.canonical_wall_facts.clear();
            self.index.canonical_wall_facts_key = wall_key;
            self.index.canonical_wall_facts_stamp = None;
        }
        // While the change stamp stands no branch head can
        // have moved (perf batch 2026-12-12), so the memo
        // serves without the per-index branches probe read
        // canonical_wall_fact otherwise pays every frame.
        // A listed index missing from the memo (first frame
        // under a new search/filter) still derives through
        // the probe, exactly as before.
        let facts_fresh = stamp.is_some()
            && self.index.canonical_wall_facts_stamp == stamp;
        // Ensure the memo holds every listed fact (perf
        // P2): canonical_wall_fact inserts into the memo
        // itself, so the wall render below takes the memo
        // out whole and puts it back after — no per-frame
        // HashMap rebuild and no fact deep-clone per card.
        // The probe-call discipline is unchanged: fresh
        // memo hits skip the probe, everything else probes.
        for sec in sections.iter() {
            for index in &sec.rows {
                let id = s(index, "id");
                if !facts_fresh
                    || !self.index.canonical_wall_facts.contains_key(&id)
                {
                    self.canonical_wall_fact(&id);
                }
            }
        }
        if stamp.is_some() && reads_ok {
            self.index.canonical_wall_facts_stamp = stamp;
        }
        // The empty-folder placeholder's button intents,
        // collected during the section render and spent
        // after it (the legacy wall's discipline: the
        // actions navigate or open the file picker, neither
        // belongs inside the scroll render).
        let mut empty_new: Option<(String, String)> = None;
        let mut empty_import: Option<String> = None;
        // The index-level management dialog (line DF4, gap
        // G4) stands above the layout fork: it is face-level
        // state, reachable from both the wall and the detail
        // header whichever sub-face is showing.
        if self.index.canonical_index_manage.is_some() {
            self.canonical_index_manage_panel(ui, &mut actions);
        }
        // The submission dialog (line XM1) stands beside it
        // on the same ground: face-level state, reachable
        // from the pin face and the history face alike,
        // holding the folder + audience choices the package
        // will carry.
        if self.index.canonical_submission.is_some() {
            self.canonical_submission_panel(ui, &mut actions);
        }
        // The new-branch dialog (line YT) stands with them:
        // face-level state opened from the drill header's
        // branch menu, holding a name draft alone.
        if self.index.canonical_branch_create.is_some() {
            self.canonical_branch_create_panel(ui, &mut actions);
        }
        // The create-from-template picker (line YW) stands
        // on the same face-level ground: the library's
        // indexes offered as templates for a new build
        // session (index/template.rs).
        if self.index.canonical_template_pick_open {
            self.canonical_template_pick_panel(ui, &indexes);
        }

        let selected_id = self.index.canonical_selected_id.clone();
        let wall_selected_id = self.index.canonical_wall_selected_id.clone();
        let wall_multi = self.index.canonical_wall_multi.clone();
        // The wall's display order (sections in render
        // order, rows within): the Shift-range's chain
        // for the shared wall model, collected only when
        // a card is actually clicked (perf P2 — it was a
        // Vec<String> of the whole wall every frame).
        let wall_order = || -> Vec<String> {
            sections
                .iter()
                .flat_map(|sec| sec.rows.iter().map(|r| s(r, "id")))
                .collect()
        };
        // The drill form (user ruling 2026-12-06, line UG):
        // the original's whole-page drill in place of the
        // split columns this face opened with — no OPEN
        // index shows the wall at full width, an open index
        // shows only the workspace. The layout fork keys on
        // the open field alone: since the card-gesture
        // ruling (user ruling 2026-12-06 21:42) the wall
        // carries its own selection (canonical_wall_
        // selected_id) that a single click sets and the
        // bottom bar's back leaves standing; only a double
        // click (SelectIndex), a create, or a deep jump
        // sets the open field, and a delete clears both.
        // The way back is the bottom bar's back button
        // alone (back convergence, user ruling
        // 2026-12-06 17:50).
        if selected_id.is_none() {
            // The wall drag's housekeeping (line WJ, the
            // legacy overview's shape on the shared
            // LongPressGate): the wall's ONE press serves
            // both drags this wall owns — the in-wall
            // reseat and the move-to-folder filing the
            // sidebar's index tree consumes (user ruling
            // 2026-12-02: one press, the drop resolved by
            // target). The gate runs here; once armed it
            // sets / keeps warm the ONE payload,
            // IndexFolderDrag: the tree consumes it for the
            // filing, and the cards read it for their click
            // suppression — the reseat resolve itself works
            // off the press state, never the payload. The
            // press is created after the scroll render,
            // from this frame's card geometry; each consumer
            // retires the press it consumes (the folder
            // tree during its render, the resolve after the
            // wall's), and the post-render watch retires
            // whatever is left when the gesture ends, so a
            // release nobody consumed is a cancel.
            // The drag display state shares the press's
            // lifetime (drag-float batch): a consumer
            // outside the wall — the sidebar tree filing
            // the drop, rendered before the wall — retires
            // the press without retiring the display, so a
            // display with no press standing is cleared
            // here, before anything reads it this frame.
            if self.index.canonical_wall_press.is_none() {
                self.canonical_wall_drag_display_clear();
            }
            match gate_housekeep(
                ui,
                self.index.canonical_wall_press.as_mut().map(|p| &mut p.gate),
            ) {
                DragSeatStep::Cancel => {
                    self.index.canonical_wall_press = None;
                    self.canonical_wall_drag_display_clear();
                }
                DragSeatStep::Arm => {
                    if let Some(press) = &self.index.canonical_wall_press {
                        egui::DragAndDrop::set_payload(
                            ui.ctx(),
                            IndexFolderDrag {
                                ids: press.ids.clone(),
                            },
                        );
                    }
                }
                DragSeatStep::Keep => {}
            }
            if let Some(press) = &self.index.canonical_wall_press {
                if press.gate.armed {
                    // Keep the payload warm every frame, the
                    // way dnd_drag_source does for its own
                    // drags.
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        IndexFolderDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            // Escape aborts a drag at the plugin level (the
            // payload is cleared at pass start): mirror that
            // in the press state so the ghost disappears too.
            if matches!(&self.index.canonical_wall_press, Some(p) if p.gate.armed)
                && egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx()).is_none()
                && ui.input(|i| i.pointer.primary_down())
            {
                self.index.canonical_wall_press = None;
                self.canonical_wall_drag_display_clear();
            }
            // The drag-float display plan for this frame
            // (user ruling 2026-12-21): once the drag is
            // armed and the pointer stands in the content
            // column, the wall renders with the dragged
            // cards lifted out of their seats and
            // placeholder slots opened at the landing seat
            // (`drag_target`), the cards between shifting
            // over under the shared shift animation. The
            // seat is resolved BEFORE the render off the
            // previous frame's geometry (see
            // canonical_wall_drag_seat), so what the render
            // shows is exactly where a release this frame
            // lands. A pointer outside the content column
            // (over the sidebar, whose filing frame is the
            // protagonist there — the ff641604 caliber) or
            // over a seat that cannot land (the dangling
            // bucket) resolves no seat: the placeholder
            // stands down and the dragged cards stand back
            // in their seats under the armed wash. The
            // facts memo is untouched either way — only the
            // display order changes.
            let drag_armed = matches!(
                &self.index.canonical_wall_press,
                Some(p) if p.gate.armed
            );
            let drag_ids: Vec<String> = if drag_armed {
                self.index
                    .canonical_wall_press
                    .as_ref()
                    .map(|p| p.ids.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let drag_placeholder_h = if drag_armed {
                self.index
                    .canonical_wall_press
                    .as_ref()
                    .map(|p| p.size.y)
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            let drag_target = if drag_armed {
                self.canonical_wall_drag_seat(ui)
            } else {
                None
            };
            let drag_now = ui.input(|i| i.time);
            // The drop's home proof and reseat group, read
            // off the standing partition before the render
            // lifts the dragged cards out of it: the render
            // geometry no longer names the dragged cards'
            // homes (they are not in it while the
            // placeholder stands), so the resolve takes
            // both from here. An id the wall does not
            // present proves no home and takes the rehome
            // road, exactly as the geometry-read proof did.
            let drag_homes: Vec<(String, Option<String>)> = if drag_armed {
                sections
                    .iter()
                    .flat_map(|sec| sec.rows.iter())
                    .filter(|row| drag_ids.iter().any(|d| d == &s(row, "id")))
                    .map(|row| {
                        let f = s(row, "folder_id");
                        (s(row, "id"), if f.is_empty() { None } else { Some(f) })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let drag_target_group: Vec<String> = match &drag_target {
                Some((folder, _)) => {
                    let key = folder.as_deref().unwrap_or("__root__");
                    sections
                        .iter()
                        .find(|sec| sec.key == key)
                        .map(|sec| sec.rows.iter().map(|r| s(r, "id")).collect())
                        .unwrap_or_default()
                }
                None => Vec::new(),
            };
            // The wall's content rects, collected for the
            // blank-click clear below (the shared wall
            // model in select.rs): section headers,
            // placeholder frames and cards are content;
            // a click landing on none of them clears the
            // wall selection.
            // The facts memo, taken out for the render and
            // put back at the branch's end (perf P2): the
            // render borrows facts while holding &mut self
            // for the cards, and nothing inside the branch
            // reads the memo through self (canonical_wall_
            // fact is its only other reader, called above).
            let wall_facts = std::mem::take(&mut self.index.canonical_wall_facts);
            let perf_started = wall_perf_start();
            let mut rendered_cards = 0usize;
            let listed_cards: usize =
                sections.iter().map(|sec| sec.rows.len()).sum();
            let mut wall_content_rects: Vec<egui::Rect> = Vec::new();
            // The drag machine's geometry, collected with
            // the render below: every card's id, its home
            // folder group (folder_id verbatim, None for
            // the folder-less root group) and its rect, in
            // display order; and each section's block
            // region (header top to the section's content
            // bottom) in the same folder keying.
            let mut wall_drag_rects: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
            let mut wall_block_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
            let mut wall_empty_rects: Vec<(Option<String>, egui::Rect)> = Vec::new();
            // The placeholder slots' layout rects (drag-float
            // batch): the next frame's seat resolution reads
            // them as the keep zone — a pointer standing on
            // the opened slots keeps the seat that opened
            // them, which is half the anti-oscillation
            // discipline (see canonical_wall_drag_seat).
            let mut wall_placeholder_rects: Vec<egui::Rect> = Vec::new();
            // The wall's content margin (line UM, the UK
            // #30 posture): the folder sections scroll
            // inside a uniform 20px frame, so the group
            // headers, the card grid and the empty-folder
            // placeholders never touch the page edges.
            // The drag payload, read once for the whole
            // render (perf P2): payload::<T> clones the id
            // list, and the card loop read it per card.
            // Nothing inside the render sets or clears it
            // (the housekeeping above is its writer), so
            // one snapshot serves every card — the same
            // snapshot the release-frame comment below
            // already relies on.
            let drag_payload_ids: Option<Vec<String>> =
                egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx())
                    .map(|p| p.ids.clone());
            egui::Frame::new()
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    // Wall width measured outside the scroll area
                    // (the #30 wrap discipline, 2026-12-11): inside,
                    // available_width can ratchet wider than the
                    // screen and the grid stops wrapping; the count
                    // reads this width and the content is pinned to it.
                    let wall_w = ui.available_width().max(1.0);
                    egui::ScrollArea::vertical()
                        .id_salt("canonical-index-list")
                        .show(ui, |ui| {
                            ui.set_max_width(wall_w);
                            // One column count for every
                            // section (perf P2 hoist) and
                            // the row-virtualization arm:
                            // stamp-keyed measured heights,
                            // stood down while a context
                            // menu is open (its card stays
                            // real-built).
                            let (columns, card_w) =
                                showroom_columns_for_width(wall_w, 280.0);
                            let pref = self.pref_lang();
                            let virt = self
                                .index
                                .canonical_card_heights
                                .begin(
                                    stamp.map(|s| {
                                        (s, card_w.to_bits(), 0, pref.as_str())
                                    }),
                                )
                                && !egui::Popup::is_any_open(ui.ctx());
                            // The scroll landing (see the take at
                            // the top): Some(None) rides to the top;
                            // a named folder's section header
                            // scrolls up below.
                            if matches!(canonical_scroll, Some(None)) {
                                ui.scroll_to_cursor(Some(egui::Align::TOP));
                            }
                            if sections.is_empty() && canonical_filter.is_some() {
                                ui.label(
                                    egui::RichText::new(tr("当前筛选下没有索引"))
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            // The empty folder-less group's
                            // landing (user ruling 2026-12-21:
                            // the wall drag crosses folder
                            // groups, 未分类 included): the
                            // standing partition heads no
                            // section for an empty root, so
                            // while a wall drag is armed — and
                            // only then, the standing wall
                            // unchanged — the root group heads
                            // the wall as a header-only block
                            // the drop can land on, in the
                            // shared group header's form. Never
                            // under a filter anchor: the root
                            // stands outside its subtree, and
                            // the wall must not pretend a
                            // landing it would not make.
                            if canonical_filter.is_none()
                                && matches!(&self.index.canonical_wall_press, Some(p) if p.gate.armed)
                                && !sections.iter().any(|sec| sec.key == "__root__")
                            {
                                let root_hdr =
                                    group_header(ui, "根目录", None, 0, |_| {});
                                wall_content_rects.push(root_hdr);
                                let mut root_bottom = root_hdr.bottom();
                                // While the landing seat stands
                                // in this empty root group, the
                                // placeholder slots open under
                                // its header in the card grid's
                                // form (drag-float batch) — the
                                // group holds no cards to shift,
                                // so the slots are its whole
                                // content and its block region
                                // grows to cover them.
                                if matches!(&drag_target, Some((None, _))) {
                                    let prev_spacing = ui.spacing().item_spacing;
                                    ui.spacing_mut().item_spacing =
                                        egui::vec2(12.0, 12.0);
                                    for _row in drag_ids.chunks(columns) {
                                        ui.horizontal_top(|ui| {
                                            for _ in _row {
                                                let (rect, _) = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(
                                                            card_w,
                                                            drag_placeholder_h,
                                                        ),
                                                        egui::Sense::hover(),
                                                    );
                                                paint_drag_placeholder(ui, rect);
                                                wall_content_rects.push(rect);
                                                wall_placeholder_rects.push(rect);
                                                root_bottom =
                                                    root_bottom.max(rect.bottom());
                                            }
                                        });
                                    }
                                    ui.spacing_mut().item_spacing = prev_spacing;
                                }
                                wall_block_rects.push((
                                    None,
                                    egui::Rect::from_min_max(
                                        root_hdr.min,
                                        egui::pos2(root_hdr.right(), root_bottom),
                                    ),
                                ));
                                ui.add_space(12.0);
                            }
                            for (at, sec) in sections.iter().enumerate() {
                                if at > 0 {
                                    // 8 here plus the 4 after each
                                    // section totals the walls' 12px
                                    // block gap.
                                    ui.add_space(8.0);
                                }
                                // The shared group header (user
                                // ruling 2026-12-05: every wall's
                                // group headers take the #30 form —
                                // the folder's ancestor-chain label,
                                // its note beside it, the full-width
                                // rule; no count rides along).
                                let sec_hdr = group_header(
                                    ui,
                                    &sec.label,
                                    sec.note.as_deref(),
                                    sec.depth,
                                    |_| {},
                                );
                                wall_content_rects.push(sec_hdr);
                                // The section's drag block
                                // region starts at its header;
                                // its bottom tracks the
                                // section's content as it
                                // renders below.
                                let mut sec_bottom = sec_hdr.bottom();
                                // The click's scroll landing: the
                                // section whose folder the sidebar
                                // click named — the folder-less
                                // bucket's section answers to the
                                // 未分类 sentinel. Section headers
                                // always build (this list never
                                // virtualizes), so the rect is real.
                                if let Some(Some(want)) = &canonical_scroll {
                                    let hit = if want.is_empty() {
                                        sec.key == "__root__"
                                    } else {
                                        sec.key == *want
                                    };
                                    if hit {
                                        ui.scroll_to_rect(sec_hdr, Some(egui::Align::TOP));
                                    }
                                }
                                // An empty real folder's placeholder
                                // (user ruling 2026-12-05, the #30
                                // form, painted as the legacy wall
                                // paints it): a bordered frame under
                                // the group header carrying the two
                                // create entries for THIS folder —
                                // 新建索引 seats the face here and
                                // focuses the name field, 导入 PPT
                                // runs the picker import whose built
                                // index files here. Only the standing
                                // grouped list shows it: never under
                                // a filter anchor, never for the
                                // pseudo sections (note None marks
                                // them — no folder behind them to
                                // file into), and only when the
                                // folder holds no index at all.
                                // While the landing seat stands in
                                // this empty folder, the create-entry
                                // placeholder stands down and the
                                // placeholder slots open in its
                                // place in the grid below
                                // (drag-float batch) — the seat is
                                // the protagonist, not the create
                                // entries a drop would cover.
                                if canonical_filter.is_none()
                                    && sec.note.is_some()
                                    && sec.rows.is_empty()
                                    && !matches!(
                                        &drag_target,
                                        Some((Some(fid), _)) if *fid == sec.key
                                    )
                                {
                                    // The shared empty-placeholder card
                                    // (widgets::empty_placeholder_card,
                                    // line WR): the standard-card
                                    // geometry and the measured
                                    // create-entry pair are the
                                    // helper's; this face keeps only
                                    // its rect bookkeeping and its
                                    // outcomes.
                                    let (rect, want_new, want_import) = empty_placeholder_card(
                                        ui,
                                        wall_w,
                                        tr("新建索引"),
                                        Some(tr("导入 PPT")),
                                    );
                                    wall_content_rects.push(rect);
                                    wall_empty_rects.push((
                                        if sec.key == "__root__" {
                                            None
                                        } else {
                                            Some(sec.key.clone())
                                        },
                                        rect,
                                    ));
                                    sec_bottom = sec_bottom.max(rect.bottom());
                                    if want_new {
                                        empty_new = Some((sec.key.clone(), sec.label.clone()));
                                    }
                                    if want_import {
                                        empty_import = Some(sec.key.clone());
                                    }
                                }
                                // The section's cards (line UC): the
                                // card grid every other wall draws —
                                // showroom_columns' streaming count at
                                // the 280 minimum, std_card bodies —
                                // in place of the text rows this list
                                // opened with. The 12px grid spacing
                                // is scoped to the grid: the group
                                // header above and the section gap
                                // below keep the list's standing
                                // spacing. The cards' facts (cover,
                                // count) were derived ahead of the
                                // render, with the sections.
                                // The section's display order for
                                // this frame (drag-float batch):
                                // while a landing seat stands, the
                                // dragged cards are lifted out of
                                // every section they home in (the
                                // source groups close up) and the
                                // target section's order is the
                                // shared placeholder order — its
                                // staying cards with one
                                // placeholder slot per dragged
                                // card opened at the seat, the
                                // cards after it shifting back in
                                // the grid. With no seat standing
                                // (no drag, the pointer over the
                                // sidebar, a seat that cannot
                                // land) the section renders in its
                                // standing order, dragged cards
                                // included under the armed wash.
                                // Only the display order is
                                // rebuilt; the partition and the
                                // facts memo stand untouched.
                                let sec_folder: Option<String> =
                                    if sec.key == "__root__" {
                                        None
                                    } else {
                                        Some(sec.key.clone())
                                    };
                                let display_items: Vec<Option<&Value>> =
                                    match &drag_target {
                                        Some((folder, before))
                                            if *folder == sec_folder =>
                                        {
                                            let group: Vec<String> = sec
                                                .rows
                                                .iter()
                                                .map(|r| s(r, "id"))
                                                .collect();
                                            let by_id: std::collections::HashMap<
                                                &str,
                                                &Value,
                                            > = sec
                                                .rows
                                                .iter()
                                                .map(|r| {
                                                    (
                                                        r.get("id")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or_default(),
                                                        r,
                                                    )
                                                })
                                                .collect();
                                            drag_placeholder_order(
                                                &group,
                                                &drag_ids,
                                                before.as_deref(),
                                            )
                                            .into_iter()
                                            .map(|slot| {
                                                slot.and_then(|id| {
                                                    by_id.get(id.as_str()).copied()
                                                })
                                            })
                                            .collect()
                                        }
                                        Some(_) => sec
                                            .rows
                                            .iter()
                                            .filter(|r| {
                                                !drag_ids
                                                    .iter()
                                                    .any(|d| d == &s(r, "id"))
                                            })
                                            .map(Some)
                                            .collect(),
                                        None => {
                                            sec.rows.iter().map(Some).collect()
                                        }
                                    };
                                let prev_spacing = ui.spacing().item_spacing;
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                                for row in display_items.chunks(columns) {
                                    // Row virtualization (perf
                                    // P2, the #30 wall's
                                    // discipline): an
                                    // off-screen row with all
                                    // heights measured
                                    // allocates its measured
                                    // height and synthesizes
                                    // the exact card rects —
                                    // drag geometry, seam seat
                                    // and blank-click content
                                    // read identically.
                                    let row_top = ui.cursor().top();
                                    let skip_h = if virt {
                                        let mut h = 0.0f32;
                                        let mut measured = true;
                                        for item in row {
                                            // A placeholder slot's
                                            // height is the pressed
                                            // card's, known without
                                            // a measurement; a card
                                            // still needs its
                                            // measured height, as
                                            // before.
                                            let item_h = match item {
                                                None => Some(drag_placeholder_h),
                                                Some(index) => self
                                                    .index
                                                    .canonical_card_heights
                                                    .height(&s(index, "id")),
                                            };
                                            match item_h {
                                                Some(ch) => h = h.max(ch),
                                                None => {
                                                    measured = false;
                                                    break;
                                                }
                                            }
                                        }
                                        if measured
                                            && wall_row_offscreen(ui, row_top, h)
                                        {
                                            Some(h)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };
                                    if let Some(row_h) = skip_h {
                                        let row_left = ui.cursor().left();
                                        ui.allocate_exact_size(
                                            egui::vec2(wall_w, row_h),
                                            egui::Sense::hover(),
                                        );
                                        for (col, item) in
                                            row.iter().enumerate()
                                        {
                                            // A virtualized
                                            // placeholder slot
                                            // synthesizes its
                                            // exact rect the way a
                                            // virtualized card
                                            // does, into the
                                            // placeholder geometry
                                            // the seat resolution
                                            // reads — never into
                                            // the card geometry,
                                            // so a slot can never
                                            // be hit as a card.
                                            let (id, ch, folder) = match item {
                                                None => (
                                                    None,
                                                    drag_placeholder_h,
                                                    None,
                                                ),
                                                Some(index) => {
                                                    let id = s(index, "id");
                                                    let ch = self
                                                        .index
                                                        .canonical_card_heights
                                                        .height(&id)
                                                        .unwrap_or(row_h);
                                                    let f =
                                                        s(index, "folder_id");
                                                    (
                                                        Some(id),
                                                        ch,
                                                        if f.is_empty() {
                                                            None
                                                        } else {
                                                            Some(f)
                                                        },
                                                    )
                                                }
                                            };
                                            let rect =
                                                egui::Rect::from_min_size(
                                                    egui::pos2(
                                                        row_left
                                                            + col as f32
                                                                * (card_w + 12.0),
                                                        row_top,
                                                    ),
                                                    egui::vec2(card_w, ch),
                                                );
                                            wall_content_rects.push(rect);
                                            match id {
                                                Some(id) => {
                                                    wall_drag_rects
                                                        .push((id, folder, rect))
                                                }
                                                None => wall_placeholder_rects
                                                    .push(rect),
                                            }
                                        }
                                        sec_bottom =
                                            sec_bottom.max(row_top + row_h);
                                        continue;
                                    }
                                    let row_left = ui.cursor().left();
                                    ui.horizontal_top(|ui| {
                                        for (col, item) in row.iter().enumerate() {
                                            // A placeholder slot
                                            // (drag-float batch):
                                            // one grid seat of the
                                            // pressed card's size,
                                            // painted by the shared
                                            // placeholder painter,
                                            // recorded as layout
                                            // geometry (content +
                                            // the seat resolution's
                                            // keep zone) and never
                                            // as a card.
                                            let Some(index) = item else {
                                                let (rect, _) = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(
                                                            card_w,
                                                            drag_placeholder_h,
                                                        ),
                                                        egui::Sense::hover(),
                                                    );
                                                paint_drag_placeholder(ui, rect);
                                                wall_content_rects.push(rect);
                                                wall_placeholder_rects.push(rect);
                                                sec_bottom =
                                                    sec_bottom.max(rect.bottom());
                                                continue;
                                            };
                                            let index = *index;
                                            let id = s(index, "id");
                                            rendered_cards += 1;
                                            let selected = selection_contains(
                                                &wall_selected_id,
                                                &wall_multi,
                                                &id,
                                            );
                                            let name = s(index, "name");
                                            let note = s(index, "note");
                                            let fact = wall_facts.get(&id);
                                            let cover = fact
                                                .map(|f| f.cover_version_id.as_str())
                                                .unwrap_or_default();
                                            // Borrowed from the
                                            // fact (perf P2), not
                                            // cloned per card.
                                            let entry_vids: &[String] = fact
                                                .map(|f| f.entry_version_ids.as_slice())
                                                .unwrap_or_default();
                                            let entry_count =
                                                fact.map(|f| f.entry_count).unwrap_or(0);
                                            let fell_back =
                                                fact.map(|f| f.cover_fell_back).unwrap_or(false);
                                            let created = fmt_time(i(index, "created_ms"));
                                            // The merged tags (user ruling
                                            // 2026-12-06 23:08): the index
                                            // card's only one of the four is
                                            // 缺译, on a fell-back cover.
                                            let tags = CardTags {
                                                missing: fell_back && !cover.is_empty(),
                                                ..Default::default()
                                            };
                                            let card = StdCard {
                                                width: card_w,
                                                min_height: card_w * 9.0 / 16.0 + CARD_BODY_H,
                                                title: &name,
                                                cover,
                                                cover_page: fact.map_or(0, |f| f.cover_page),
                                                cover_lang: None,
                                                cover_presentation: None,
                                                selected,
                                                scope: None,
                                                variant: CardVariant::Normal,
                                                cut: self.page_ref.clipboard.is_cut(crate::page_ref_state::ClipPayloadKind::Indexes, &id),
                                            };
                                            let body = |app: &mut App, ui: &mut egui::Ui| {
                                                // The note rides the
                                                // body as the info
                                                // line (the text row
                                                // set it beside the
                                                // name; the card puts
                                                // it under the title,
                                                // the product card's
                                                // posture).
                                                if !note.is_empty() {
                                                    ui.label(
                                                        egui::RichText::new(note)
                                                            .size(11.5)
                                                            .color(palette_color(TEXT_WEAK)),
                                                    );
                                                }
                                                card_tag_row(ui, &tags, |ui| {
                                                    app.missing_chip(ui, &id, false);
                                                    // Bottom-to-top
                                                    // (ruling
                                                    // 2026-12-12): any
                                                    // referenced
                                                    // entry version's
                                                    // mark shows on
                                                    // this index card,
                                                    // and so does the
                                                    // index's own
                                                    // mark. The
                                                    // fell-back cover's
                                                    // 缺译 mark rides
                                                    // the merged tags
                                                    // (the tags'
                                                    // `missing` field).
                                                    app.paint_propagated_review_chip(
                                                        ui,
                                                        entry_vids,
                                                        &id,
                                                        "",
                                                        "",
                                                    );
                                                });
                                                std_list_card_meta(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "{} · {}",
                                                            craft_i18n::fmt(
                                                                tr("{n} 个条目"),
                                                                &[(
                                                                    "n",
                                                                    &entry_count.to_string()
                                                                )],
                                                            ),
                                                            created,
                                                        ))
                                                        .size(11.0)
                                                        .color(palette_color(TEXT_WEAK)),
                                                    );
                                                });
                                            };
                                            // The card's layout rect and
                                            // its painted rect are one
                                            // and the same off-drag.
                                            // While the drag is armed
                                            // they split (drag-float
                                            // batch): the grid allocates
                                            // the card's layout slot —
                                            // the geometry every hit
                                            // test, placeholder seat and
                                            // block region reads — and
                                            // the card itself paints in
                                            // a child ui translated by
                                            // the shared shift
                                            // animation's offset for
                                            // that slot, so a card the
                                            // placeholder pushed aside
                                            // glides to its new seat
                                            // while its layout seat is
                                            // already there. The offset
                                            // moves paint alone; it
                                            // never enters the geometry
                                            // the next frame's seat
                                            // resolution reads. Before
                                            // the gate arms, the offset
                                            // is still queried (and
                                            // discarded) at the card's
                                            // standing slot, seeding the
                                            // animation with where the
                                            // card stands so the first
                                            // shift glides from there
                                            // instead of snapping.
                                            let (layout_rect, painted_rect) =
                                                if drag_armed {
                                                    let slot_h = self
                                                        .index
                                                        .canonical_card_heights
                                                        .height(&id)
                                                        .unwrap_or(card.min_height);
                                                    let (slot_rect, _) = ui
                                                        .allocate_exact_size(
                                                            egui::vec2(card_w, slot_h),
                                                            egui::Sense::hover(),
                                                        );
                                                    let offset = match self
                                                        .index
                                                        .canonical_wall_drag_display
                                                        .as_mut()
                                                    {
                                                        Some(display) => display
                                                            .anim
                                                            .offset(
                                                                ui.ctx(),
                                                                &id,
                                                                slot_rect,
                                                                drag_now,
                                                            ),
                                                        None => egui::Vec2::ZERO,
                                                    };
                                                    let mut child = ui.new_child(
                                                        egui::UiBuilder::new()
                                                            .max_rect(
                                                                slot_rect
                                                                    .translate(offset),
                                                            )
                                                            .layout(
                                                                egui::Layout::top_down(
                                                                    egui::Align::LEFT,
                                                                ),
                                                            )
                                                            .id_salt((
                                                                "canonical-wall-drag-card",
                                                                id.as_str(),
                                                            )),
                                                    );
                                                    let inner = self
                                                        .std_card(&mut child, card, body);
                                                    (
                                                        egui::Rect::from_min_size(
                                                            slot_rect.min,
                                                            inner.response.rect.size(),
                                                        ),
                                                        inner.response.rect,
                                                    )
                                                } else {
                                                    if self
                                                        .index
                                                        .canonical_wall_drag_display
                                                        .is_some()
                                                    {
                                                        let slot_h = self
                                                            .index
                                                            .canonical_card_heights
                                                            .height(&id)
                                                            .unwrap_or(
                                                                card.min_height,
                                                            );
                                                        let slot_rect =
                                                            egui::Rect::from_min_size(
                                                                egui::pos2(
                                                                    row_left
                                                                        + col as f32
                                                                            * (card_w
                                                                                + 12.0),
                                                                    row_top,
                                                                ),
                                                                egui::vec2(
                                                                    card_w, slot_h,
                                                                ),
                                                            );
                                                        if let Some(display) = self
                                                            .index
                                                            .canonical_wall_drag_display
                                                            .as_mut()
                                                        {
                                                            let _ = display
                                                                .anim
                                                                .offset(
                                                                    ui.ctx(),
                                                                    &id,
                                                                    slot_rect,
                                                                    drag_now,
                                                                );
                                                        }
                                                    }
                                                    let resp =
                                                        self.std_card(ui, card, body);
                                                    (resp.response.rect, resp.response.rect)
                                                };
                                            wall_content_rects.push(layout_rect);
                                            self.index
                                                .canonical_card_heights
                                                .record(
                                                    &id,
                                                    painted_rect.height(),
                                                );
                                            // The drag machine's
                                            // geometry: the card's
                                            // id and its home
                                            // folder group (the
                                            // section partition's
                                            // own grouping —
                                            // folder_id verbatim,
                                            // None for the
                                            // folder-less root
                                            // group). The wall's
                                            // ONE press is built
                                            // after the render
                                            // from this geometry
                                            // (see the workspace
                                            // tail): it serves
                                            // both drags the wall
                                            // owns — the in-wall
                                            // reseat and the
                                            // move-to-folder
                                            // filing the sidebar
                                            // consumes (user
                                            // ruling 2026-12-02:
                                            // one press, drop
                                            // resolved by target).
                                            wall_drag_rects.push((
                                                id.clone(),
                                                {
                                                    let f = s(index, "folder_id");
                                                    if f.is_empty() {
                                                        None
                                                    } else {
                                                        Some(f)
                                                    }
                                                },
                                                layout_rect,
                                            ));
                                            sec_bottom =
                                                sec_bottom.max(layout_rect.bottom());
                                            // While a wall drag is
                                            // armed, the cards it
                                            // carries wear the
                                            // armed wash (the
                                            // legacy overview's
                                            // ink).
                                            let press_armed = self
                                                .index
                                                .canonical_wall_press
                                                .as_ref()
                                                .is_some_and(|p| {
                                                    p.gate.armed && p.ids.iter().any(|d| d == &id)
                                                });
                                            if press_armed {
                                                paint_armed_wash(ui, painted_rect);
                                            }
                                            // The card's gestures are
                                            // the standard card's
                                            // (user ruling
                                            // 2026-12-06 21:42, read
                                            // in the component —
                                            // cards.rs std_card_
                                            // signals): a single
                                            // click selects the
                                            // index on the wall and
                                            // nothing more; a double
                                            // click raises
                                            // SelectIndex, which
                                            // opens the index as the
                                            // whole-page drill (line
                                            // UG). The right-click
                                            // menu carries the same
                                            // four management entries
                                            // the row's menu offered
                                            // (line DF4, gap G4).
                                            let card_signals = std_card_signals(
                                                ui,
                                                painted_rect,
                                                ui.scope_id()
                                                    .with(("canonical-index-card", id.as_str())),
                                                egui::Sense::click(),
                                            );
                                            // An armed drag owns
                                            // this card's gesture:
                                            // no select, no open,
                                            // no menu — the drop
                                            // resolves by target
                                            // after the render
                                            // (the reseat) or in
                                            // the sidebar (the
                                            // filing). Read off
                                            // the press, or off a
                                            // live payload: on the
                                            // release frame the
                                            // sidebar may already
                                            // have retired the
                                            // press, and the
                                            // payload (read as
                                            // this pass's
                                            // snapshot) is what
                                            // keeps the gesture's
                                            // last frame from also
                                            // landing as a click
                                            // (the legacy
                                            // overview's
                                            // discipline).
                                            let card_drag_armed = press_armed
                                                || drag_payload_ids
                                                    .as_ref()
                                                    .is_some_and(|ids| {
                                                        ids.iter().any(|t| t == &id)
                                                    });
                                            if card_drag_armed {
                                            } else if card_signals.open {
                                                actions
                                                    .push(CanonicalAction::SelectIndex(id.clone()));
                                            } else if card_signals.select {
                                                // Point-card tops
                                                // seam, site-wide:
                                                // the clicked card
                                                // is the paste
                                                // target (its
                                                // folder partition).
                                                self.page_ref.target.activate_card(
                                                    crate::page_ref_state::ListId::index_wall(
                                                        if sec.key == "__root__" {
                                                            ""
                                                        } else {
                                                            &sec.key
                                                        },
                                                    ),
                                                    id.clone(),
                                                );
                                                // The modifiers at the
                                                // click frame, read the
                                                // way the product wall
                                                // reads them, so Ctrl /
                                                // Shift reach the shared
                                                // wall model.
                                                actions.push(CanonicalAction::WallSelectIndex {
                                                    id: id.clone(),
                                                    mods: ui.input(|inp| inp.modifiers),
                                                    order: wall_order(),
                                                });
                                            }
                                            // Right-click selects first
                                            // (line S6): an unselected
                                            // index takes the plain
                                            // wall selection before
                                            // its menu renders.
                                            if !card_drag_armed
                                                && card_signals
                                                    .response
                                                    .secondary_clicked()
                                            {
                                                // Activation is
                                                // unconditional
                                                // (library local
                                                // card caliber):
                                                // right-clicking
                                                // an already-
                                                // selected card
                                                // still tops a
                                                // lit seam; only
                                                // the selection
                                                // reset is gated.
                                                self.page_ref.target.activate_card(
                                                    crate::page_ref_state::ListId::index_wall(if sec.key == "__root__" { "" } else { &sec.key }),
                                                    id.clone(),
                                                );
                                                if wall_selected_id.as_deref()
                                                    != Some(id.as_str())
                                                    && !wall_multi.contains(&id)
                                                {
                                                    actions.push(
                                                        CanonicalAction::WallSelectIndex {
                                                            id: id.clone(),
                                                            mods: egui::Modifiers::NONE,
                                                            order: wall_order(),
                                                        },
                                                    );
                                                }
                                            }
                                            if !card_drag_armed {
                                                // The six-ability
                                                // segment (line S6,
                                                // base 100): copy/cut
                                                // register the wall
                                                // selection, paste
                                                // lands after this
                                                // card (retargeted at
                                                // the pick below),
                                                // delete rides the
                                                // same segment. S4's
                                                // seam segment rides
                                                // at base 10.
                                                // 菜单节点懒构建（perf P2）：
                                                // 只在右键帧/菜单已打开时构建。
                                                let pick = if card_signals
                                                    .response
                                                    .secondary_clicked()
                                                    || card_signals
                                                        .response
                                                        .context_menu_opened()
                                                {
                                                    let mut nodes = vec![
                                                        CardMenuNode::item(0, "重命名"),
                                                        CardMenuNode::item(1, "编辑备注"),
                                                        CardMenuNode::item(2, "移动到文件夹"),
                                                    ];
                                                    nodes.extend(six_ability_nodes(
                                                        100,
                                                        SixAbility::new(
                                                            Some(true),
                                                            Some(true),
                                                            Some(
                                                                self.clip_paste_compatible(
                                                                    crate::page_ref_state::PasteFace::IndexWall,
                                                                ),
                                                            ),
                                                            Some(true),
                                                        )
                                                        .delete_label(tr("删除索引")),
                                                    ));
                                                    nodes.extend(seam_menu_nodes(
                                                        10,
                                                        self.clip_paste_compatible(
                                                            crate::page_ref_state::PasteFace::IndexWall,
                                                        ),
                                                    ));
                                                    card_context_menu(
                                                        &card_signals.response,
                                                        140.0,
                                                        &nodes,
                                                    )
                                                } else {
                                                    None
                                                };
                                                if seam_menu_pick(pick, 10).is_some() {
                                                    // S4 seam segment:
                                                    // locate in front of
                                                    // this card in its
                                                    // folder group; the
                                                    // paste dispatch
                                                    // (S3) consumes the
                                                    // index-wall list.
                                                    let folder = if sec.key == "__root__" {
                                                        None
                                                    } else {
                                                        Some(sec.key.clone())
                                                    };
                                                    let group_ids: Vec<String> = sec
                                                        .rows
                                                        .iter()
                                                        .map(|r| s(r, "id"))
                                                        .collect();
                                                    locate_seam_before(
                                                        &mut self.page_ref.target,
                                                        crate::page_ref_state::ListId::index_wall(
                                                            folder.as_deref().unwrap_or_default(),
                                                        ),
                                                        &group_ids,
                                                        &id,
                                                    );
                                                    clear_wall_selection(
                                                        ui,
                                                        &mut self.index.canonical_wall_selected_id,
                                                        &mut self.index.canonical_wall_multi,
                                                    );
                                                    // 粘贴到此卡前真粘贴
                                                    // （第二批线 A：此前
                                                    // 只定位不粘贴）。
                                                    if seam_menu_pick(pick, 10)
                                                        == Some(SeamMenuPick::Paste)
                                                    {
                                                        self.clip_paste_internal();
                                                    }
                                                }
                                                let kind = match pick {
                                                    Some(0) => {
                                                        Some(CanonicalIndexManageKind::Rename)
                                                    }
                                                    Some(1) => {
                                                        Some(CanonicalIndexManageKind::Note)
                                                    }
                                                    Some(2) => Some(
                                                        CanonicalIndexManageKind::MoveFolder,
                                                    ),
                                                    Some(n) if n == 100 + SIX_DELETE => None,
                                                    _ => None,
                                                };
                                                // Copy/cut register
                                                // the selection as
                                                // an Indexes payload
                                                // and paste runs
                                                // S3's dispatch
                                                // (line S6 wiring).
                                                if pick == Some(100 + SIX_DELETE) {
                                                    // The one resolver
                                                    // (S7): the
                                                    // effective wall
                                                    // selection when
                                                    // this card stands
                                                    // in it, else this
                                                    // card alone.
                                                    let effective = effective_selection(
                                                        &self.index.canonical_wall_selected_id,
                                                        &self.index.canonical_wall_multi,
                                                    );
                                                    if effective.iter().any(|x| x == &id) {
                                                        let targets = self.deckbar_delete_targets();
                                                        self.deckbar_delete_selection(targets);
                                                    } else {
                                                        self.canonical_arm_delete_indexes(&[id.clone()]);
                                                    }
                                                }
                                                match pick {
                                                    Some(n)
                                                        if n == 100 + SIX_COPY
                                                            || n == 100 + SIX_CUT =>
                                                    {
                                                        // The right-click
                                                        // selection queued
                                                        // on the opening
                                                        // frame has applied
                                                        // by the pick frame;
                                                        // this guard covers
                                                        // a menu opened any
                                                        // other way, so the
                                                        // payload is this
                                                        // card (or the set
                                                        // it stands in),
                                                        // never a stale
                                                        // selection (#20
                                                        // line B).
                                                        if !selection_contains(
                                                            &self.index
                                                                .canonical_wall_selected_id,
                                                            &self.index
                                                                .canonical_wall_multi,
                                                            &id,
                                                        ) {
                                                            self.index
                                                                .canonical_wall_selected_id =
                                                                Some(id.clone());
                                                            self.index
                                                                .canonical_wall_multi
                                                                .clear();
                                                        }
                                                        self.clip_register_selection(
                                                            n == 100 + SIX_CUT,
                                                        );
                                                    }
                                                    Some(n) if n == 100 + SIX_PASTE => {
                                                        // Paste names THIS
                                                        // card's folder and
                                                        // the seat after it
                                                        // (#20 line B):
                                                        // without the
                                                        // retarget the
                                                        // dispatch read the
                                                        // standing activation
                                                        // target — the
                                                        // source card the
                                                        // cut selection had
                                                        // seated — and the
                                                        // paste landed back
                                                        // in the source
                                                        // folder.
                                                        self.page_ref
                                                            .target
                                                            .activate_card(
                                                                crate::page_ref_state::ListId::index_wall(
                                                                    if sec.key == "__root__" {
                                                                        ""
                                                                    } else {
                                                                        &sec.key
                                                                    },
                                                                ),
                                                                id.clone(),
                                                            );
                                                        self.clip_paste_internal();
                                                    }
                                                    _ => {}
                                                }
                                                if let Some(kind) = kind {
                                                    actions.push(
                                                        CanonicalAction::OpenIndexManage {
                                                            index_id: id.clone(),
                                                            kind,
                                                        },
                                                    );
                                                }
                                            }
                                        }
                                    });
                                }
                                ui.spacing_mut().item_spacing = prev_spacing;
                                ui.add_space(4.0);
                                // The section's drag block
                                // region: header top to the
                                // section's content bottom,
                                // keyed by the section's own
                                // folder (the "__root__"
                                // bucket is the folder-less
                                // group, None).
                                wall_block_rects.push((
                                    if sec.key == "__root__" {
                                        None
                                    } else {
                                        Some(sec.key.clone())
                                    },
                                    egui::Rect::from_min_max(
                                        egui::pos2(sec_hdr.left(), sec_hdr.top()),
                                        egui::pos2(sec_hdr.right(), sec_bottom),
                                    ),
                                ));
                            }
                        });
                });
            // The insertion-seam seat (S4 partitioned seat):
            // gap click locates, hover previews, empty
            // folders seat their append seam. List identity
            // for the paste dispatch (S3): Index +
            // "index-wall:{folder_id}" (bare prefix = the
            // folder-less group; identity never depends on
            // a card, so an empty folder pastes into being
            // filed there). Never while the wall drag is
            // armed or a face dialog stands.
            let seam_located = if self.index.canonical_index_manage.is_none()
                && self.index.canonical_submission.is_none()
                && !self.index.canonical_pick_open
                && !matches!(&self.index.canonical_wall_press, Some(p) if p.gate.armed)
            {
                let cfg = PartitionedSeamConfig {
                    kind: crate::page_ref_state::WorkspaceKind::Index,
                    key_prefix: "index-wall:".to_string(),
                    fallback: None,
                };
                partitioned_seam_seat(
                    ui,
                    &wall_drag_rects,
                    &wall_block_rects,
                    &wall_empty_rects,
                    &cfg,
                    &mut self.page_ref.target,
                )
            } else {
                false
            };
            // The blank-area paste menu (#20 line B, user
            // ruling 2026-12-21): a right-click anywhere in
            // a section that is not a card — the group
            // header, the empty-folder placeholder, the
            // blank inside the block — opens 粘贴到此文件夹
            // for that section's folder and seats its append
            // seam, so an empty folder (no card to
            // right-click) and a group header are paste
            // entries in the right content column itself.
            // Above the first block / below the last, the
            // nearest section answers (the seam seat's own
            // edge rule). A card's right-click keeps its
            // card menu and closes this one.
            let blank_menu_blocked = self.index.canonical_index_manage.is_some()
                || self.index.canonical_submission.is_some()
                || self.index.canonical_pick_open
                || matches!(&self.index.canonical_wall_press, Some(p) if p.gate.armed);
            if blank_menu_blocked {
                self.index.canonical_wall_blank_menu = None;
            } else if ui.input(|i| {
                i.pointer.button_clicked(egui::PointerButton::Secondary)
            }) {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    let on_card =
                        wall_drag_rects.iter().any(|(_, _, r)| r.contains(pos));
                    if on_card || !ui.clip_rect().contains(pos) {
                        self.index.canonical_wall_blank_menu = None;
                    } else if !wall_block_rects.is_empty() {
                        let folder = wall_block_rects
                            .iter()
                            .find(|(_, r)| r.contains(pos))
                            .or_else(|| {
                                wall_block_rects
                                    .iter()
                                    .rev()
                                    .find(|(_, r)| r.top() <= pos.y)
                            })
                            .or_else(|| wall_block_rects.first())
                            .map(|(folder, _)| folder.clone().unwrap_or_default())
                            .unwrap_or_default();
                        self.page_ref.target.activate_seam(
                            crate::page_ref_state::SeamAnchor {
                                list: crate::page_ref_state::ListId::index_wall(
                                    &folder,
                                ),
                                before: None,
                                after: None,
                            },
                        );
                        clear_wall_selection(
                            ui,
                            &mut self.index.canonical_wall_selected_id,
                            &mut self.index.canonical_wall_multi,
                        );
                        let clip = ui.clip_rect();
                        self.index.canonical_wall_blank_menu = Some((
                            folder,
                            egui::pos2(
                                pos.x.min(clip.right() - 168.0).max(clip.left()),
                                pos.y.min(clip.bottom() - 44.0).max(clip.top()),
                            ),
                        ));
                    }
                }
            }
            if let Some((folder, origin)) =
                self.index.canonical_wall_blank_menu.clone()
            {
                if ui.input(|i| i.key_pressed(egui::Key::Escape))
                    || ui.input(|i| i.smooth_scroll_delta.y != 0.0)
                {
                    self.index.canonical_wall_blank_menu = None;
                } else {
                    let can_paste = self.clip_paste_compatible(
                        crate::page_ref_state::PasteFace::IndexWall,
                    );
                    let mut want_paste = false;
                    let menu = egui::Area::new(egui::Id::new(
                        "canonical-wall-blank-menu",
                    ))
                    .fixed_pos(origin)
                    .order(egui::Order::Foreground)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::NONE
                            .fill(palette_color(CARD_BG))
                            .stroke(egui::Stroke::new(
                                1.0,
                                palette_color(CARD_BORDER),
                            ))
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::same(4))
                            .show(ui, |ui| {
                                ui.set_min_width(152.0);
                                if btn_default_enabled(
                                    ui,
                                    can_paste,
                                    tr("粘贴到此文件夹"),
                                )
                                .clicked()
                                {
                                    want_paste = true;
                                }
                            });
                    });
                    if want_paste {
                        self.index.canonical_wall_blank_menu = None;
                        self.page_ref.target.activate_seam(
                            crate::page_ref_state::SeamAnchor {
                                list: crate::page_ref_state::ListId::index_wall(
                                    &folder,
                                ),
                                before: None,
                                after: None,
                            },
                        );
                        clear_wall_selection(
                            ui,
                            &mut self.index.canonical_wall_selected_id,
                            &mut self.index.canonical_wall_multi,
                        );
                        self.clip_paste_internal();
                    } else if ui.input(|i| i.pointer.primary_clicked())
                        && ui
                            .input(|i| i.pointer.interact_pos())
                            .is_some_and(|pos| !menu.response.rect.contains(pos))
                    {
                        self.index.canonical_wall_blank_menu = None;
                    }
                }
            }
            // The shared wall model (select.rs): a blank
            // click clears the wall selection. It stands
            // down while any face dialog is up — those
            // clicks belong to the dialog, not the wall.
            if seam_located {
                actions.retain(|action| !matches!(action, CanonicalAction::WallSelectIndex { .. }));
                clear_wall_selection(
                    ui,
                    &mut self.index.canonical_wall_selected_id,
                    &mut self.index.canonical_wall_multi,
                );
            } else if self.index.canonical_index_manage.is_none()
                && self.index.canonical_submission.is_none()
                && !self.index.canonical_pick_open
                && blank_click_clear(ui, &wall_content_rects)
            {
                clear_wall_selection(
                    ui,
                    &mut self.index.canonical_wall_selected_id,
                    &mut self.index.canonical_wall_multi,
                );
                self.page_ref.target.clear();
            }
            // A fresh primary press on a card starts the
            // wall drag's long-press watch (the gate
            // housekeeping at this branch's top arms it).
            // Created here, after the render, because this
            // wall collects its card geometry centrally
            // into wall_drag_rects — the press must name a
            // real-built card (the legacy overview's
            // discipline). A press while another is live,
            // or while a face dialog stands, never starts.
            // The dragged set: the whole selection when
            // the pressed card stands in it (the multi
            // set, or the anchor alone), else the pressed
            // card alone — the reseat and the folder
            // filing both already speak id lists.
            if self.index.canonical_wall_press.is_none()
                && self.index.canonical_index_manage.is_none()
                && self.index.canonical_submission.is_none()
                && !self.index.canonical_pick_open
                && ui.input(|i| i.pointer.primary_pressed())
            {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    if let Some((pid, pfolder, prect)) = wall_drag_rects
                        .iter()
                        .find(|(_, _, r)| r.contains(pos))
                        .map(|(id, f, r)| (id.clone(), f.clone(), *r))
                    {
                        let title = indexes
                            .iter()
                            .find(|x| s(x, "id") == pid)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        let now = ui.input(|i| i.time);
                        let drag_ids = if selection_contains(
                            &self.index.canonical_wall_selected_id,
                            &self.index.canonical_wall_multi,
                            &pid,
                        ) {
                            effective_selection(
                                &self.index.canonical_wall_selected_id,
                                &self.index.canonical_wall_multi,
                            )
                        } else {
                            vec![pid.clone()]
                        };
                        // The floating body's face, captured
                        // with the press (drag-float batch):
                        // the pressed card as the wall paints
                        // it — its title, its cover version
                        // (the wall fact's resolved cover,
                        // first page, standing language
                        // resolution, exactly the card's own
                        // StdCard fields) and the tag row's
                        // actual labels in the row's order:
                        // the fell-back cover's 缺译 first,
                        // then the propagated review chip's
                        // 机翻 / 需复核. Captured once here so
                        // the float never re-derives a fact
                        // mid-drag; it rides the display state
                        // beside the press, with the press's
                        // exact lifetime.
                        let face = {
                            let fact = wall_facts.get(&pid);
                            let cover = fact
                                .map(|f| f.cover_version_id.as_str())
                                .unwrap_or_default();
                            let entry_vids: &[String] = fact
                                .map(|f| f.entry_version_ids.as_slice())
                                .unwrap_or_default();
                            let mut extra_tags: Vec<String> = Vec::new();
                            if let Some(source) = self
                                .propagated_review_source(entry_vids, &pid, "", "")
                            {
                                extra_tags.push(
                                    if source == "machine" {
                                        tr("机翻")
                                    } else {
                                        tr("需复核")
                                    }
                                    .to_string(),
                                );
                            }
                            DragFloatFace {
                                title: title.clone(),
                                cover: cover.to_string(),
                                cover_page: fact.map_or(0, |f| f.cover_page),
                                cover_lang: None,
                                cover_presentation: None,
                                tags: CardTags {
                                    missing: fact.is_some_and(|f| f.cover_fell_back)
                                        && !cover.is_empty(),
                                    ..CardTags::default()
                                },
                                extra_tags,
                            }
                        };
                        self.index.canonical_wall_drag_display =
                            Some(CanonicalWallDragDisplay {
                                face: Some(face),
                                anim: DragShiftAnim::default(),
                                target: None,
                                geom_cards: Vec::new(),
                                geom_blocks: Vec::new(),
                                geom_placeholders: Vec::new(),
                                flip_guard: None,
                            });
                        self.index.canonical_wall_press = Some(IndexPress::new(drag_ids, title, pfolder, pos, prect, now));
                    }
                }
            }
            self.canonical_wall_drag_resolve(
                ui,
                &drag_target,
                &drag_homes,
                &drag_target_group,
                &mut actions,
            );
            // While the toolbar search narrows the wall
            // (line XW), the resolve's group is the
            // presented subset of its folder group, but
            // the reseat route takes the group's FULL
            // order: splice the subset's new order back
            // into the group's full display order (off
            // the unfiltered partition) before the action
            // is spent. Off-search the resolve already
            // speaks for the whole group and nothing is
            // spliced. A cross-folder drop never rides
            // this action — its handler reads the target
            // group's full order off a fresh list itself.
            if !self.index.canonical_search.trim().is_empty() {
                if let Some(press) = self.index.canonical_wall_press.clone() {
                    let key = press
                        .folder
                        .clone()
                        .unwrap_or_else(|| "__root__".to_string());
                    let full_sections = canonical_index_sections(
                        &indexes,
                        &self.folders,
                        &self.lang_priority_codes(),
                        folder_set.as_ref(),
                    );
                    if let Some(sec) = full_sections.iter().find(|sec| sec.key == key) {
                        let full: Vec<String> = sec.rows.iter().map(|r| s(r, "id")).collect();
                        for action in actions.iter_mut() {
                            if let CanonicalAction::ReseatIndexes(order) = action {
                                *order = canonical_wall_splice_order(&full, order);
                            }
                        }
                    }
                }
            }
            // The press watch ends with the gesture (the
            // consumers above have already read the press
            // for this release frame). While the gesture
            // stands, this frame's wall geometry becomes
            // the display state's previous-frame geometry —
            // the seat resolution's only hit-test input
            // next frame (drag-float batch), moved, not
            // cloned, out of the render's own vecs.
            if !ui.input(|i| i.pointer.primary_down()) {
                self.index.canonical_wall_press = None;
                self.canonical_wall_drag_display_clear();
            } else if self.index.canonical_wall_press.is_some() {
                if let Some(display) =
                    self.index.canonical_wall_drag_display.as_mut()
                {
                    display.geom_cards = wall_drag_rects;
                    display.geom_blocks = wall_block_rects;
                    display.geom_placeholders = wall_placeholder_rects;
                }
            }
            self.index.canonical_wall_facts = wall_facts;
            wall_perf_log("#20", listed_cards, rendered_cards, perf_started);
        }
        if let Some(index_id) = selected_id.clone() {
            // ── The drill page's shell (line YD, user ruling
            // 2026-12-07 12:38: the page is rebuilt wholesale
            // on the retired original detail page's form —
            // route 甲, the original UI as shell with the
            // canonical capabilities seated in it). The UV
            // modernization's 20px margin frame around the
            // workspace is gone: the page mount gives the
            // title row its 12px top, the backbar adds 8 of
            // its own so the title sits at the standard 20,
            // and the faces below lay out against the same
            // right line the original's reserve discipline
            // held (12 mount + 10 reserve = 22).
            // No way back at the workspace's head: the drill's
            // return is the bottom bar's back button, whose
            // Index arm clears this selection with the same
            // session clearing (back convergence, user ruling
            // 2026-12-06 17:50).
            // The mount (line YQ): the drill face rides the
            // shared body_frame at the original detail page's
            // own margins — left on the 22 line (PAGE_PAD_L),
            // right 12 with the faces' scroll areas carrying
            // the other 10 as their right reserve so every
            // painted right edge lands on the same 22 line
            // (user ruling 2026-12-07 13:49: content frame
            // margins 22 on both sides), top 12 with the
            // backbar's own 8 below it making the standard
            // title baseline of 20.
            // The header branch menu's feed (line YT): the
            // open index's branch names, read with the frame
            // like every read on this face. The working face
            // below already keys its reads on the standing
            // branch; this list is what the header's switch
            // menu renders and what the new-branch dialog
            // snapshots for its duplicate check.
            let branch_names: Vec<String> = self
                .call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/branches"),
                    None,
                )
                .ok()
                .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|b| b.get(0).and_then(Value::as_str).map(str::to_string))
                .filter(|n| !n.is_empty())
                .collect();
            body_frame()
                .inner_margin(egui::Margin {
                    left: 22,
                    right: 12,
                    top: 12,
                    bottom: 0,
                })
                .show(ui, |ui| {
            ui.add_space(8.0);
            // ── Backbar: 索引名称 | flex | 面签 + 管理 + 重选页面 ──
            // One row, the original's (line YQ): the index
            // name rides the standard title component
            // (std_title_chan) on its canonical rename
            // channel — the double-click editor is the
            // component's in-place editor, committing through
            // PUT /v1/module-indexes/{id} (the DF4 dialog
            // stays reachable under 管理 → 重命名; the note
            // does not ride the title bar, the original's own
            // 2026-12-01 ruling). The component's right
            // closure carries the header's right cluster in
            // the original's composition: 重选页面 at the far
            // right in its plain button form, then the 管理
            // menu pill (the four DF4 dialogs one click from
            // the header), then the face tabs in pill form —
            // reading order 索引详情 / 提交图 / 历史版本 /
            // 钉板 / 导出记录 / 派生关系. The row rides the
            // reserve hand-back frame (right margin 10), so
            // the cluster's right edge lands on the mount's
            // 22 line like every face below it.
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    if let Some(current) = indexes.iter().find(|ix| s(ix, "id") == index_id) {
                        let mut title_item = json!({
                            "id": index_id,
                            "title": s(current, "name"),
                        });
                        // The index's OWN review mark
                        // (bottom-to-top ruling
                        // 2026-12-12) rides the title
                        // row beside the name (ruling
                        // 2026-12-12: in the original
                        // tag position, never a row of
                        // its own), read live so the
                        // toolbar toggle lands in the
                        // same frame.
                        let title_chip =
                            self.object_review_mark_source("index", &index_id);
                        self.std_title_chan_chip(
                            ui,
                            &mut title_item,
                            StdTitleRename::CanonicalIndex,
                            None,
                            title_chip,
                            |app, ui| {
                            // Right-to-left: 重选页面 renders
                            // first, so it lands far right;
                            // the 管理 menu follows it, then
                            // the tabs in reverse so their
                            // reading order stands as named
                            // in the backbar note above.
                            // 重选页面 (the original backbar's
                            // far-right button, restored by
                            // line YQ): a plain button — NOT
                            // the pill form — and always
                            // enabled (the original's
                            // 2026-12-04 ruling voided its
                            // selection gating); its anchor
                            // rule lives in the RePickEntry
                            // apply.
                            let repick = egui::Button::new(
                                egui::RichText::new(tr("重选页面")).size(12.5),
                            )
                            .corner_radius(5)
                            .min_size(egui::vec2(0.0, 26.0));
                            if ui.add(repick).clicked() {
                                actions.push(CanonicalAction::RePickEntry);
                            }
                            // The 管理 pill (line YF): menu_button
                            // takes text, not a Button widget —
                            // the E0277 YE fixed by passing the
                            // RichText bare — so the pill form the
                            // three neighbour tabs get from
                            // canonical_pill_button (transparent
                            // fill, radius 5, 26px tall) is
                            // restored here by scoping the style
                            // around the call: inactive fill
                            // transparent, widget radius 5, the
                            // 26px interact floor. Hover/active
                            // fills stay the global ones, exactly
                            // as the pill helper's Button reads
                            // them. The four items below take the
                            // C07 form (btn_default): under the
                            // global style the bare ui.button
                            // already renders the same fill,
                            // radius, text and 28px floor, so the
                            // switch is a pin to the shared
                            // helper, not a visual change — and
                            // the items stay immune to this
                            // scope's overrides by their own
                            // explicit fill/radius/min-size.
                            ui.scope(|ui| {
                                let style = ui.style_mut();
                                style.visuals.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                                style.visuals.widgets.inactive.weak_bg_fill =
                                    egui::Color32::TRANSPARENT;
                                for w in [
                                    &mut style.visuals.widgets.inactive,
                                    &mut style.visuals.widgets.hovered,
                                    &mut style.visuals.widgets.active,
                                    &mut style.visuals.widgets.open,
                                ] {
                                    w.corner_radius = egui::CornerRadius::same(5);
                                }
                                style.spacing.interact_size.y = 26.0;
                                ui.menu_button(
                                    egui::RichText::new("管理")
                                        .size(12.5)
                                        .color(palette_color(TEXT_WEAK)),
                                    |ui| {
                                        if btn_default(ui, "重命名").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Rename,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "编辑备注").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Note,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "移动到文件夹").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::MoveFolder,
                                            });
                                            ui.close();
                                        }
                                        if btn_default(ui, "删除索引").clicked() {
                                            actions.push(CanonicalAction::OpenIndexManage {
                                                index_id: index_id.clone(),
                                                kind: CanonicalIndexManageKind::Delete,
                                            });
                                            ui.close();
                                        }

                                    },
                                );
                            });
                            // The branch menu (line YT): the
                            // working branch's name stands on
                            // the header, one glance away —
                            // weak text on main like the 管理
                            // pill beside it, accent off main,
                            // so a non-default branch can never
                            // pass unnoticed. The menu lists
                            // the index's branches (the standing
                            // one ticked) and the new-branch
                            // door under them. The pill form is
                            // the 管理 menu's scoped recipe
                            // repeated: menu_button takes text,
                            // not a Button widget, so the form
                            // is scoped style here too, and the
                            // items take the same C07 form.
                            ui.scope(|ui| {
                                let style = ui.style_mut();
                                style.visuals.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                                style.visuals.widgets.inactive.weak_bg_fill =
                                    egui::Color32::TRANSPARENT;
                                for w in [
                                    &mut style.visuals.widgets.inactive,
                                    &mut style.visuals.widgets.hovered,
                                    &mut style.visuals.widgets.active,
                                    &mut style.visuals.widgets.open,
                                ] {
                                    w.corner_radius = egui::CornerRadius::same(5);
                                }
                                style.spacing.interact_size.y = 26.0;
                                let current_branch = app.index.canonical_branch.clone();
                                let branch_color = if current_branch == "main" {
                                    palette_color(TEXT_WEAK)
                                } else {
                                    ACCENT
                                };
                                ui.menu_button(
                                    egui::RichText::new(format!("分支：{current_branch}"))
                                        .size(12.5)
                                        .color(branch_color),
                                    |ui| {
                                        for name in &branch_names {
                                            let label = if *name == current_branch {
                                                format!("✓ {name}")
                                            } else {
                                                name.clone()
                                            };
                                            if btn_default(ui, &label).clicked() {
                                                if *name != current_branch {
                                                    actions.push(CanonicalAction::SwitchBranch(
                                                        name.clone(),
                                                    ));
                                                }
                                                ui.close();
                                            }
                                        }
                                        // 分支新建/合并是本地库
                                        // 操作（身份模型
                                        // 2026-12-20）：恒显，
                                        // 与工具栏发起合并同口径。
                                        if app.shows_advanced(AdvancedEntry::BranchMerge) {
                                        ui.separator();
                                        if btn_default(ui, "新建分支").clicked() {
                                            actions.push(CanonicalAction::OpenBranchCreate {
                                                existing: branch_names.clone(),
                                            });
                                            ui.close();
                                        }
                                        // The branch merge seat
                                        // (line YU): merging
                                        // another branch into the
                                        // standing one is branch
                                        // management, so its entry
                                        // stands in this menu
                                        // beside 新建分支 — the
                                        // branch menu line YT
                                        // landed is the merge
                                        // face's home.
                                        if btn_default(ui, "合并分支").clicked() {
                                            actions.push(CanonicalAction::OpenMergeFace);
                                            ui.close();
                                        }
                                        }
                                    },
                                );
                            });
                            for page in IndexPage::ALL.into_iter().rev() {
                                let active = app.index.page == page && app.index.canonical_merge.is_none();
                                if canonical_pill_button(ui, tr(page.identity().1), active) {
                                    actions.push(match page {
                                        IndexPage::Details => CanonicalAction::OpenWorkFace,
                                        IndexPage::Submissions => CanonicalAction::OpenSubmissionsFace,
                                        IndexPage::History => CanonicalAction::OpenHistoryList,
                                        IndexPage::Pins => CanonicalAction::OpenPinsFace,
                                        IndexPage::Exports => CanonicalAction::OpenExportsFace,
                                        IndexPage::Lineage => CanonicalAction::OpenLineageFace,
                                    });
                                }
                            }
                            // The local-fix seat does NOT
                            // stand in this cluster any more
                            // (line YN, user ruling 2026-12-07
                            // 13:40): 固定到演示 is a toolbar
                            // icon beside 投稿 now — see the
                            // seat in index_controls.rs and
                            // `fix_index_local_presentation`
                            // below.
                            },
                        );
                    }
                });
            ui.add_space(15.0);
            let page = self.index.page;
            ui.push_id(("index-page", &index_id, page), |ui| {
                match page {
                    IndexPage::Pins => {
                        self.canonical_pins_face(ui, &index_id, &module_names, &mut actions)
                    }
                    IndexPage::History if self.index.canonical_compare.is_some() => {
                        self.canonical_compare_face(ui, &index_id, &module_names, &mut actions)
                    }
                    IndexPage::History => {
                        self.canonical_history_face(ui, &index_id, &module_names, &mut actions)
                    }
                    IndexPage::Submissions => {
                        self.canonical_submissions_face(ui, &index_id, &mut actions)
                    }
                    IndexPage::Exports => {
                        self.canonical_exports_face(ui, &index_id, &mut actions)
                    }
                    IndexPage::Lineage => {
                        self.canonical_lineage_face(ui, &index_id, &mut actions)
                    }
                    IndexPage::Details if self.index.canonical_merge.is_some() => {
                        self.canonical_merge_face(ui, &index_id, &module_names, &mut actions)
                    }
                    IndexPage::Details => {
                        self.canonical_work_face(ui, &index_id, &modules, &module_names, &mut actions)
                    }
                }
            });
            });
        }

        // The empty-folder placeholder's buttons, spent now
        // that the render is done. 新建索引 joins every
        // other create entry on the build-session road
        // (line XN-1, ruling 2026-12-07 03:32): the face
        // stands in the clicked folder first — the seat IS
        // the session's landing, the folder the new index
        // is born in — and the session opens over on #30;
        // 导入 PPT runs the index-landing picker import
        // for it, the very canonical funnel a drop on this
        // folder in #20 runs (line P5-8).
        if let Some((fid, _label)) = empty_new {
            self.index.canonical_folder = Some(fid.clone());
            self.build_index_open(Some(fid), Vec::new(), true);
            self.navigate_to(Page::Content);
        }
        if let Some(fid) = empty_import {
            self.act_import_ppt_for_index(fid);
        }

        self.canonical_apply_actions(actions, &indexes, &modules);
    }

    /// Retire the wall drag's display state with the
    /// press (drag-float batch): the shift animation is
    /// cleared explicitly before the state drops, so no
    /// card keeps a stale offset into the next gesture.
    /// Called wherever the wall itself retires the press,
    /// and lazily at the wall's head when a consumer
    /// outside the wall (the sidebar tree) retired the
    /// press first.
    fn canonical_wall_drag_display_clear(&mut self) {
        if let Some(mut display) =
            self.index.canonical_wall_drag_display.take()
        {
            display.anim.clear();
        }
    }

    /// Resolve this frame's placeholder seat for the armed
    /// wall drag (drag-float batch), before the render:
    /// (folder, seat-before id), or None when no seat
    /// stands — the pointer outside the content column
    /// (over the sidebar, whose filing frame is the
    /// protagonist there, the ff641604 caliber), over the
    /// dangling bucket (it presents but never lands: its
    /// folder left the index scope, and the folder-less
    /// root is the 未分类 landing), or over no presented
    /// group at all. The seat semantics are the standing
    /// drag_seam_target's, unchanged — the hovered card's
    /// left half seats in front of it, its right half in
    /// front of its successor, a block's blank appends,
    /// the wall's edges seat at the nearest block — over
    /// every group the wall presents, so under a filter
    /// anchor only the anchor's subtree groups can land
    /// and a group the wall does not present never
    /// pretends to.
    ///
    /// The hit test reads the PREVIOUS frame's layout
    /// geometry, never this frame's: the placeholder this
    /// seat opens shifts the very cards the pointer is
    /// judged against, and judging against the shifted
    /// layout in the same frame would let the insertion
    /// move its own seat. Three disciplines together keep
    /// the seat from oscillating under a near-stationary
    /// pointer. First, the previous frame's placeholder
    /// slots are a keep zone: a pointer standing on the
    /// opened slots keeps the seat that opened them (the
    /// slots are not cards and never enter the seam hit
    /// test, so without this the pointer the insertion
    /// just covered would fall through to the block's
    /// append seat and the placeholder would jump to the
    /// group's end). Second, a seat naming a dragged card
    /// itself — the pointer over a dragged card standing
    /// back in its seat while no placeholder stands, or
    /// the successor rule naming the next dragged card —
    /// normalizes to the first staying card after it, the
    /// same physical seat the placeholder opens at. Third,
    /// flip hysteresis: a seat change records the seat it
    /// left and the pointer position of the crossing, and
    /// flipping straight back to that seat within 16px of
    /// the crossing is refused — the residual cycle (a
    /// section boundary where the source group's collapse
    /// and the target group's growth move a different card
    /// under a stationary pointer, whose half then names
    /// the old seat) latches instead of flickering, and
    /// any deliberate move past the band releases it.
    /// The animation offset never enters any of this: the
    /// stored geometry is layout rects alone.
    fn canonical_wall_drag_seat(
        &mut self,
        ui: &egui::Ui,
    ) -> Option<(Option<String>, Option<String>)> {
        let press = self.index.canonical_wall_press.clone()?;
        if !press.gate.armed {
            return None;
        }
        let pos = ui
            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))?;
        let landable = |folder: &Option<String>| match folder {
            None => true,
            Some(fid) => self
                .folders
                .iter()
                .any(|f| s(f, "id") == *fid && s(f, "scope") == "index"),
        };
        let display = self.index.canonical_wall_drag_display.as_mut()?;
        if !ui.clip_rect().contains(pos) {
            display.target = None;
            display.flip_guard = None;
            return None;
        }
        // The flip guard releases once the pointer has
        // deliberately moved past its band.
        if let Some((guard_pos, _)) = &display.flip_guard {
            if pos.distance(*guard_pos) > 16.0 {
                display.flip_guard = None;
            }
        }
        let candidate = if display
            .geom_placeholders
            .iter()
            .any(|r| r.contains(pos))
            && display
                .target
                .as_ref()
                .is_some_and(|(folder, _)| landable(folder))
        {
            // The keep zone: the pointer stands on the
            // slots the standing seat opened.
            display.target.clone()
        } else {
            drag_seam_target(&display.geom_cards, &display.geom_blocks, pos, None)
                .filter(|(folder, _)| landable(folder))
                .map(|(folder, before)| {
                    // Normalize a seat naming a dragged
                    // card to the first staying card after
                    // it in the same group (None appends).
                    let before = match before {
                        Some(bid) if press.ids.iter().any(|d| d == &bid) => display
                            .geom_cards
                            .iter()
                            .skip_while(|(id, _, _)| id != &bid)
                            .skip(1)
                            .find(|(id, f, _)| {
                                *f == folder
                                    && !press.ids.iter().any(|d| d == id)
                            })
                            .map(|(id, _, _)| id.clone()),
                        other => other,
                    };
                    (folder, before)
                })
        };
        let candidate = match (&candidate, &display.target, &display.flip_guard) {
            (Some(next), Some(standing), Some((_, left)))
                if next == left && next != standing =>
            {
                // The flip straight back inside the band:
                // hold the standing seat.
                Some(standing.clone())
            }
            _ => candidate,
        };
        if candidate != display.target {
            display.flip_guard = match (&display.target, &candidate) {
                (Some(left), Some(_)) => Some((pos, left.clone())),
                _ => None,
            };
            display.target = candidate.clone();
        }
        candidate
    }

    /// The wall drag's drop resolution (line WJ; the
    /// drag-float form, user ruling 2026-12-21), run
    /// after the wall render: the floating body — the
    /// pressed card itself, faded, over the shared
    /// drag_ghost_rect grip and clip clamp the empty-frame
    /// ghost rode — paints last over the wall, and a
    /// release lands at the placeholder seat the render
    /// is showing (`target`, resolved before the render
    /// by canonical_wall_drag_seat), so the drop is what
    /// the placeholder promised. No seat standing (the
    /// pointer over the sidebar — the float does not
    /// paint there either, the clip check below is the
    /// ff641604 caliber — or over the dangling bucket)
    /// lands nothing in the wall; the sidebar filing off
    /// the same press stands beside this, not instead of
    /// it. The landing crosses folder groups: a drop
    /// whose whole batch already homes in the target
    /// group (`homes`, read off the standing partition
    /// before the render lifted the dragged cards out of
    /// the geometry; an id the wall does not present
    /// cannot prove its home here and takes the rehome
    /// road, whose fresh read decides) is the standing
    /// reseat over the target group's presented order
    /// (`target_group`), a no-op drop making no call; any
    /// other drop rehomes through
    /// canonical_wall_drop_rehome.
    fn canonical_wall_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        target: &Option<(Option<String>, Option<String>)>,
        homes: &[(String, Option<String>)],
        target_group: &[String],
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(press) = self.index.canonical_wall_press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let Some(pos) = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        // The floating body, painted last so it floats
        // over the wall. The face rides the display state
        // beside the press; it is taken out for the paint
        // (the painter borrows the whole App for the cover
        // thumbnail) and put back — a missing face (no
        // display state standing) falls back to the
        // standing empty-frame ghost rather than painting
        // nothing.
        let ghost = drag_ghost_rect(pos, press.grab, press.size, clip);
        let face = self
            .index
            .canonical_wall_drag_display
            .as_mut()
            .and_then(|display| display.face.take());
        match &face {
            Some(face) => {
                self.paint_drag_float(ui, ghost, face, press.ids.len())
            }
            None => paint_drag_ghost(ui, ghost, &press.title, press.ids.len()),
        }
        if let Some(display) =
            self.index.canonical_wall_drag_display.as_mut()
        {
            display.face = face;
        }
        // Perform the drop on release, at the seat the
        // placeholder is showing.
        if ui.input(|i| i.pointer.any_released()) {
            if let Some((folder, before)) = target.clone() {
                let all_home = press.ids.iter().all(|id| {
                    homes
                        .iter()
                        .find(|(d, _)| d == id)
                        .is_some_and(|(_, f)| *f == folder)
                });
                if all_home {
                    if let Some(order) = canonical_wall_reseat_order(
                        target_group,
                        &press.ids,
                        before.as_deref(),
                    ) {
                        actions.push(CanonicalAction::ReseatIndexes(order));
                    }
                } else {
                    self.canonical_wall_drop_rehome(press.ids.clone(), folder, before);
                }
            }
        }
    }

    /// Landing of a wall index drag on a folder row of
    /// the index tree (move-to-folder, user ruling
    /// 2026-12-02; restored to the canonical wall by line
    /// WJ), consumed by the index scope's folder tree:
    /// file every dragged index into the target folder
    /// through the very PUT the move dialog applies — the
    /// full (name, folder_id, note) triple, because the
    /// route treats an absent field as empty. Indexes
    /// already filed there stay silent partners; when
    /// nothing actually moves the drop says nothing,
    /// exactly like a same-folder deck drop. A target
    /// that is no longer a folder of the index scope
    /// fails honestly and files nothing; a backend
    /// failure mid-batch stops the batch and reports its
    /// error, so the wall shows the true post-state of
    /// the indexes that did move.
    pub(crate) fn canonical_index_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let valid = self
            .folders
            .iter()
            .any(|f| s(f, "id") == folder_id && s(f, "scope") == "index");
        if !valid {
            self.msg = "目标文件夹不存在".to_string();
            return;
        }
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut moved = 0usize;
        for id in &ids {
            let Some(record) = indexes.iter().find(|ix| s(ix, "id") == *id) else {
                continue;
            };
            if s(record, "folder_id") == folder_id {
                continue;
            }
            let body =
                canonical_index_update_body(&s(record, "name"), &folder_id, &s(record, "note"));
            match self.call_work("PUT", &format!("/v1/module-indexes/{id}"), Some(body)) {
                Ok(_) => moved += 1,
                Err(e) => {
                    self.msg = format!("移动失败：{e}");
                    return;
                }
            }
        }
        if moved > 0 {
            self.msg = if moved == 1 {
                "索引已移动".to_string()
            } else {
                format!("已移动 {moved} 个索引")
            };
        }
    }

    /// Landing of a wall index drag inside another folder
    /// group of the wall itself (user ruling 2026-12-21):
    /// file every dragged index into the target group —
    /// the folder-less root (None) is the 未分类 landing —
    /// then seat the batch at the drop seam through the
    /// reseat route over the target group's FULL order.
    /// The writes are the standing ones, in the folder
    /// tree drop's discipline above: one fresh list read,
    /// the full (name, folder_id, note) PUT per index that
    /// actually changes folder, in the batch's relative
    /// order; a backend failure mid-batch stops the batch
    /// (no reseat on a half-moved set) and the message
    /// names how many did move, so the refreshed wall and
    /// the message agree on the true post-state. Indexes
    /// already filed in the target group ride as silent
    /// partners whose seats the reseat still settles. The
    /// target order reads off the pre-write snapshot's
    /// partition (canonical_wall_drop_order seats the
    /// batch whether or not the snapshot already homes it
    /// there), so a search-narrowed wall still reseats
    /// the whole group, never the presented subset.
    fn canonical_wall_drop_rehome(
        &mut self,
        ids: Vec<String>,
        folder: Option<String>,
        before: Option<String>,
    ) {
        if ids.is_empty() {
            return;
        }
        if let Some(fid) = &folder {
            let valid = self
                .folders
                .iter()
                .any(|f| s(f, "id") == *fid && s(f, "scope") == "index");
            if !valid {
                self.msg = "目标文件夹不存在".to_string();
                return;
            }
        }
        let target_folder = folder.clone().unwrap_or_default();
        let indexes = match self.call_work("GET", "/v1/module-indexes", None) {
            Ok(v) => v
                .get("indexes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            Err(e) => {
                self.msg = format!("移动失败：{e}");
                return;
            }
        };
        let mut moved = 0usize;
        for id in &ids {
            let Some(record) = indexes.iter().find(|ix| s(ix, "id") == *id) else {
                continue;
            };
            if s(record, "folder_id") == target_folder {
                continue;
            }
            let body = canonical_index_update_body(
                &s(record, "name"),
                &target_folder,
                &s(record, "note"),
            );
            match self.call_work("PUT", &format!("/v1/module-indexes/{id}"), Some(body)) {
                Ok(_) => moved += 1,
                Err(e) => {
                    self.msg = if moved == 0 {
                        format!("移动失败：{e}")
                    } else {
                        format!("已移动 {moved} 个索引后失败：{e}")
                    };
                    return;
                }
            }
        }
        // The target group's full order off the snapshot
        // partition; an empty root heads no section there
        // and its group is the empty order the batch
        // appends to.
        let priority = self.lang_priority_codes();
        let sections = canonical_index_sections(&indexes, &self.folders, &priority, None);
        let key = folder.as_deref().unwrap_or("__root__");
        let group: Vec<String> = sections
            .iter()
            .find(|sec| sec.key == key)
            .map(|sec| sec.rows.iter().map(|r| s(r, "id")).collect())
            .unwrap_or_default();
        // An id the snapshot no longer holds cannot take a
        // seat (the reseat route refuses the whole list on
        // an unknown id); it also never moved above.
        let order: Vec<String> = canonical_wall_drop_order(&group, &ids, before.as_deref())
            .into_iter()
            .filter(|id| indexes.iter().any(|ix| s(ix, "id") == *id))
            .collect();
        if order.is_empty() || (moved == 0 && order == group) {
            return;
        }
        let body = json!({ "index_ids": order });
        match self.call_work("POST", "/v1/module-indexes/reorder", Some(body)) {
            Ok(_) => {
                self.msg = if moved == 0 {
                    "已重排索引".to_string()
                } else if moved == 1 {
                    "索引已移动".to_string()
                } else {
                    format!("已移动 {moved} 个索引")
                };
            }
            Err(e) => {
                self.msg = if moved == 0 {
                    format!("重排失败：{e}")
                } else {
                    format!("已移动 {moved} 个索引，但重排失败：{e}")
                };
            }
        }
    }
}
