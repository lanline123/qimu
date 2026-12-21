//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// The working face (#20.1.1): entry cards read through the
    /// canonical resolved read for the presentation language;
    /// every write goes back through the commit door built from
    /// the stored entries.
    pub(super) fn canonical_work_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        modules: &[Value],
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        // Presentation language is the global content-language
        // preference (line L2 / spec SS2.2): this face holds no
        // language of its own, so a toolbar switch lands here on
        // the very next frame (before line L2 the face's private
        // canonical_lang made the toolbar a no-op on this face).
        let lang = self.pref_lang();
        let mut head_path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            head_path.push_str(&format!("?language={lang}"));
        }
        // Audit B6: a malformed Ok (missing entry arrays) is a
        // read failure, never an empty wall — inserting over
        // a fabricated empty set could overwrite the branch.
        let head = self.call_work("GET", &head_path, None).ok().filter(|h| {
            h.get("stored_entries").is_some_and(Value::is_array)
                && h.get("entries").is_some_and(Value::is_array)
        });
        if head.is_none() {
            self.index.canonical_entry_press = None;
            index_notice(ui, "无法读取索引条目", "请检查当前分支是否仍然存在，或稍后重新打开索引。");
            return;
        }
        let stored_entries = head
            .as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let resolved_entries = head
            .as_ref()
            .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();

        // The entry drag's housekeeping (line WJ): the
        // shared EntryPress over the LongPressGate — the
        // press must rest for LONG_PRESS_SECS within the
        // move tolerance before the drag arms, so plain
        // clicks (the title's activation click included)
        // and scroll starts never become drags. Escape
        // aborts an armed drag (this drag carries no
        // payload, so the key is read here directly). While
        // the drag is armed it owns the cards' gestures:
        // the render below reads `entry_drag_armed` and
        // lets no card action fire.
        if gate_housekeep(
            ui,
            self.index.canonical_entry_press.as_mut().map(|p| &mut p.gate),
        ) == DragSeatStep::Cancel
        {
            self.index.canonical_entry_press = None;
        }
        if matches!(&self.index.canonical_entry_press, Some(p) if p.gate.armed)
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.index.canonical_entry_press = None;
        }
        let entry_drag_armed = self
            .index
            .canonical_entry_press
            .as_ref()
            .is_some_and(|p| p.gate.armed);

        // Precompute card data (reads happen here, not in closures).
        let pairs = canonical_pair_entries(&stored_entries, &resolved_entries);
        let mut cards: Vec<CanonicalCardData> = Vec::with_capacity(pairs.len());
        for (stored, resolved) in pairs {
            let resolved_id = s(&resolved, "version_id");
            let version_number = self
                .call_work("GET", &format!("/v1/module-versions/{resolved_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let presentation = if lang.is_empty() {
                s(&resolved, "language")
            } else {
                lang.clone()
            };
            let pages = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{resolved_id}/pages?language={presentation}"),
                    None,
                )
                .ok();
            let (page_count, landed_language) = match &pages {
                Some(p) => (
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map_or(0, |list| list.len()),
                    s(p, "language"),
                ),
                None => (0, String::new()),
            };
            // One shared mark (ruling 2026-12-06 00:19): the
            // pages actually presented landed in another language
            // than requested, whichever fallback produced them.
            let missing_translation = if lang.is_empty() {
                false
            } else if !landed_language.is_empty() {
                landed_language.to_ascii_lowercase() != lang.to_ascii_lowercase()
            } else {
                canonical_missing_translation(&resolved, &lang)
            };
            let module_id = canonical_entry_module_id(&stored);
            // The quick strip's feed: the module's formal
            // versions, newest first (the quick strip's
            // own read, taken here with the card's other
            // reads — never inside a closure).
            let strip_versions: Vec<(String, String)> = self
                .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                .ok()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .map(|versions| {
                    let mut formals: Vec<(String, String)> = versions
                        .iter()
                        .filter(|v| s(v, "kind") == "formal")
                        .map(|v| (s(v, "id"), s(v, "number")))
                        .collect();
                    formals.sort_by(|a, b| {
                        qimu_core::semver::SemVer::parse_lenient(&b.1)
                            .cmp(&qimu_core::semver::SemVer::parse_lenient(&a.1))
                    });
                    formals
                })
                .unwrap_or_default();
            cards.push(CanonicalCardData {
                module_name: module_names
                    .get(&module_id)
                    .cloned()
                    .unwrap_or_else(|| module_id.clone()),
                module_id,
                version_number,
                resolved_version_id: resolved_id,
                page_count,
                missing_translation,
                is_latest: entry_policy_is_latest(&s(&stored, "policy_json")),
                stored,
                resolved,
                strip_versions,
            });
        }

        // (The activation-target seat rides the face strip
        // above since line YD — see its note there.)

        // No replace panel renders here: the entry card's
        // 「模块更换」 lands straight on the #30 wall in a
        // multi-select replacement session (user ruling
        // 2026-12-11 — index/insert_session.rs), and no
        // version panel either: 「更换版本」 lands
        // straight on the module's #31 in a change-version
        // session (user rulings 2026-12-04 23:20 /
        // 2026-12-11 — index/change_version_session.rs).

        // No face head above the working wall (user
        // ruling 2026-12-12): the 「索引详情 · 分支 …」
        // title and its editable note, added 2026-12-11
        // to tell the tabs apart, are not wanted here.
        // The history / pin / submission faces keep
        // their heads.
        // The entry multi-selection (tail line A): prune
        // ids the standing head no longer carries, so a
        // selection never rides an index / branch switch
        // or a delete done elsewhere. The display order
        // is the stored order (canonical_pair_entries).
        let entry_order: Vec<String> = cards
            .iter()
            .map(|c| canonical_entry_id(&c.stored))
            .collect();
        self.index
            .canonical_entry_multi
            .retain(|id| entry_order.contains(id));
        if self
            .index
            .canonical_entry_anchor
            .as_ref()
            .is_some_and(|id| !entry_order.contains(id))
        {
            self.index.canonical_entry_anchor = None;
        }
        let list_id = self.canonical_list_id();
        // The entry drag's geometry, collected with the
        // render: every card's position and frame rect, and
        // every seam's line rect (seam k sits in front of
        // card k; the trailing seam ends the list). The
        // press is built from this geometry after the
        // render, and the resolve reads it for the target
        // seam and its painting.
        let mut entry_card_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut entry_seam_rects: Vec<egui::Rect> = Vec::new();
        // The wall's width arithmetic is the original
        // detail page's (line YD): the cards are laid out
        // against the width outside the scroll area minus
        // the 10pt right reserve the scroll area below
        // carries, and the card's inner width subtracts
        // the frame's whole horizontal footprint (24 of
        // inner margins + the 2×1.5 stroke ring), so the
        // PAINTED card lands exactly on the content box's
        // right edge — the title row's own line.
        let body_w = ui.available_width() - 10.0;
        // The placeholder order (drag-float batch, user
        // ruling 2026-12-21): while an entry drag stands
        // armed, the dragged entries leave the list and a
        // placeholder slot stands at the seat the pointer
        // indicates; the other entries shift on the shared
        // shift animation (their slot heights read the
        // previous frame's rects — entry cards are
        // variable-height). The seam strips keep their
        // rhythm around every display slot.
        let entry_dragged_ids: Vec<String> = self
            .index
            .canonical_entry_press
            .as_ref()
            .filter(|p| p.gate.armed)
            .map(|p| {
                p.positions
                    .iter()
                    .filter_map(|pos| entry_order.get(*pos).cloned())
                    .collect()
            })
            .unwrap_or_default();
        let entry_rect_key = format!("entry-rects:{index_id}:{branch}");
        let entry_active_key = format!("entry-order:{index_id}:{branch}");
        let entry_display: Vec<Option<usize>> = if entry_dragged_ids.is_empty() {
            (0..cards.len()).map(Some).collect()
        } else {
            match dragfloat_begin(
                ui,
                &entry_rect_key,
                &entry_active_key,
                &entry_order,
                &entry_dragged_ids,
                true,
            ) {
                Some(slots) => slots
                    .iter()
                    .map(|slot| {
                        slot.as_ref().map(|id| {
                            entry_order
                                .iter()
                                .position(|r| r == id)
                                .unwrap_or(0)
                        })
                    })
                    .collect(),
                None => (0..cards.len()).map(Some).collect(),
            }
        };
        let entry_placeholder_active =
            entry_display.iter().any(|slot| slot.is_none());
        let entry_prev_heights: std::collections::HashMap<String, f32> =
            dragfloat_prev(ui, &entry_rect_key)
                .rects
                .into_iter()
                .map(|(id, rect)| (id, rect.height()))
                .collect();
        let entry_display_id = |slot: &Option<usize>| -> Option<String> {
            match slot {
                Some(i) => entry_order.get(*i).cloned(),
                None => entry_dragged_ids.first().cloned(),
            }
        };
        egui::ScrollArea::vertical()
            .id_salt("canonical-entry-list")
            // Right reserve (the original detail faces'
            // form): parks the floating scroll bar in the
            // gap the mount's right line leaves.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                // Seam 0 stands before the first card; each
                // card is followed by its trailing seam (the
                // original wall's rhythm: card, 4px, seam,
                // 4px). A seam's anchor is the neighbouring
                // entry IDs, never the index i.
                let seam_rect = self.canonical_seam_ui(
                    ui,
                    &list_id,
                    None,
                    entry_display.first().and_then(entry_display_id),
                    actions,
                );
                entry_seam_rects.push(seam_rect);
                for (display_at, display_slot) in
                    entry_display.iter().enumerate()
                {
                    let Some(i) = *display_slot else {
                        // The placeholder slot at the pressed
                        // card's height (a batch collapses
                        // to the one slot), then the trailing
                        // seam in the standing rhythm.
                        let height = self
                            .index
                            .canonical_entry_press
                            .as_ref()
                            .map(|p| p.size.y)
                            .unwrap_or(220.0);
                        let rect = dragfloat_placeholder_slot(
                            ui,
                            egui::vec2(body_w, height),
                        );
                        let at = self
                            .index
                            .canonical_entry_press
                            .as_ref()
                            .map(|p| p.pos)
                            .unwrap_or(0);
                        entry_card_rects.push((at, rect));
                        ui.add_space(4.0);
                        let seam_rect = self.canonical_seam_ui(
                            ui,
                            &list_id,
                            entry_dragged_ids.first().cloned(),
                            entry_display
                                .get(display_at + 1)
                                .and_then(entry_display_id),
                            actions,
                        );
                        entry_seam_rects.push(seam_rect);
                        ui.add_space(4.0);
                        continue;
                    };
                    let card = &cards[i];
                    let entry_id = canonical_entry_id(&card.stored);
                    let is_active_card = matches!(
                        self.page_ref.target.current(),
                        crate::page_ref_state::ActivationTarget::Card(card) if card.reference_id == entry_id
                    );
                    let (layout_rect, card_rect, blocked_rects) =
                        if entry_placeholder_active {
                            // Shifted on the shared animation
                            // into its display slot; the
                            // layout rect is the geometry
                            // every collection reads.
                            let height = entry_prev_heights
                                .get(&entry_id)
                                .copied()
                                .unwrap_or(220.0);
                            let this = &mut *self;
                            let actions_ref = &mut *actions;
                            let (layout, inner) = dragfloat_slot(
                                ui,
                                egui::vec2(body_w, height),
                                &entry_id,
                                |ui| {
                                    this.canonical_entry_card_ui(
                                        ui,
                                        i,
                                        card,
                                        &stored_entries,
                                        card_inner_width,
                                        entry_drag_armed,
                                        actions_ref,
                                    )
                                },
                            );
                            let (painted, blocked) = inner;
                            (layout, painted, blocked)
                        } else {
                            let (rect, blocked) =
                                self.canonical_entry_card_ui(
                                    ui,
                                    i,
                                    card,
                                    &stored_entries,
                                    card_inner_width,
                                    entry_drag_armed,
                                    actions,
                                );
                            (rect, rect, blocked)
                        };
                    entry_card_rects.push((i, layout_rect));
                    // While the drag is armed its card is
                    // dimmed out of the wall (the original
                    // wall's painting).
                    if self
                        .index
                        .canonical_entry_press
                        .as_ref()
                        .is_some_and(|p| p.gate.armed && p.positions.contains(&i))
                    {
                        paint_armed_wash(ui, card_rect);
                    }
                    // The multi-selection's frame (tail
                    // line A): the standard selected border
                    // on every selected card; the active
                    // card's own frame below paints over it
                    // in the same accent.
                    let entry_selected = selection_contains(
                        &self.index.canonical_entry_anchor,
                        &self.index.canonical_entry_multi,
                        &entry_id,
                    );
                    if entry_selected {
                        ui.painter().rect_stroke(
                            card_rect,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // The missing-translation frame (the
                    // original's missing-counterpart orange,
                    // canonical's one shared mark): colour
                    // only, 1.5px inside — and the active
                    // card's accent frame paints over it
                    // exactly, so an active card reads active.
                    if card.missing_translation {
                        ui.painter().rect_stroke(
                            card_rect,
                            6.0,
                            egui::Stroke::new(1.5, palette_color(CHIP_ORANGE_FG)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if is_active_card {
                        ui.painter().rect_stroke(
                            card_rect,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // 剪切态（用户裁定 2026-12-21）：被剪
                    // 条目整卡变淡＋虚线框，共享 helper
                    // （cards::paint_cut_state），画在选中/
                    // 缺译/激活实线框之后——虚线重画选中
                    // 色，选中与剪切可叠加辨认。
                    if self.page_ref.clipboard.is_cut(
                        crate::page_ref_state::ClipPayloadKind::Entries,
                        &entry_id,
                    ) {
                        paint_cut_state(
                            ui,
                            card_rect,
                            CARD_RADIUS as f32,
                            entry_selected || is_active_card,
                        );
                    }
                    // Card click activation (spec SS3.2):
                    // the whole card is the click surface,
                    // as on the original wall — a click that
                    // lands on a child seat (a button, a
                    // tile, a strip thumb) belongs to that
                    // seat and never also activates.
                    let interact_pos = ui.input(|i| i.pointer.interact_pos());
                    let over_child = interact_pos.is_some_and(|p| {
                        blocked_rects.iter().any(|rect| rect.contains(p))
                    });
                    if !over_child && !entry_drag_armed {
                        let resp = ui.interact(
                            card_rect,
                            ui.id().with(("canon_entry_card", i)),
                            egui::Sense::click(),
                        );
                        // Q7: visible Tab focus on the
                        // entry card (shared ring seat).
                        paint_focus_ring(ui, &resp, CARD_RADIUS as f32);
                        if resp.clicked() {
                            // The shared wall selection
                            // model (tail line A): plain
                            // single, Ctrl toggle, Shift
                            // range over the entry order;
                            // the activation target follows
                            // the click as before.
                            let mods = ui.input(|i| i.modifiers);
                            apply_wall_select(
                                &mut self.index.canonical_entry_anchor,
                                &mut self.index.canonical_entry_multi,
                                &entry_order,
                                &entry_id,
                                mods,
                            );
                            actions.push(CanonicalAction::ActivateCard(entry_id.clone()));
                        }
                        // The entry card's context menu
                        // (line S6): the six-ability
                        // segment alone — copy/cut live
                        // the CopyEntry/CutEntry action
                        // chain (dead until this seat),
                        // paste lands after this card,
                        // delete is the card cluster's
                        // DeleteEntry. Right-click
                        // activates the card first.
                        if resp.secondary_clicked()
                            && !selection_contains(
                                &self.index.canonical_entry_anchor,
                                &self.index.canonical_entry_multi,
                                &entry_id,
                            )
                        {
                            // Right-click selects first --
                            // unless the card already
                            // stands in the multi-selection,
                            // whose batch the menu then
                            // spends whole (tail line A).
                            self.index.canonical_entry_anchor =
                                Some(entry_id.clone());
                            self.index.canonical_entry_multi.clear();
                            actions.push(CanonicalAction::ActivateCard(
                                entry_id.clone(),
                            ));
                        }
                        let mut nodes = six_ability_nodes(
                            0,
                            SixAbility::new(
                                Some(true),
                                Some(true),
                                // The dispatch table's
                                // IndexEntries cell
                                // (batch-2 line A), not a
                                // hand-listed kind set.
                                Some(self.clip_paste_compatible(
                                    crate::page_ref_state::PasteFace::IndexEntries,
                                )),
                                Some(true),
                            ),
                        );
                        // S4's seam segment (batch-2 line
                        // A wiring), base 10.
                        nodes.extend(seam_menu_nodes(
                            10,
                            self.clip_paste_compatible(
                                crate::page_ref_state::PasteFace::IndexEntries,
                            ),
                        ));
                        match card_context_menu(&resp, 140.0, &nodes) {
                            Some(n) if n == SIX_COPY => {
                                actions.push(CanonicalAction::CopyEntry(
                                    entry_id.clone(),
                                ));
                            }
                            Some(n) if n == SIX_CUT => {
                                actions.push(CanonicalAction::CutEntry(
                                    entry_id.clone(),
                                ));
                            }
                            Some(n) if n == SIX_PASTE => {
                                actions.push(CanonicalAction::ActivateCard(
                                    entry_id.clone(),
                                ));
                                actions.push(CanonicalAction::Paste);
                            }
                            Some(n) if n == SIX_DELETE => {
                                actions.push(CanonicalAction::DeleteEntry(i));
                            }
                            Some(n @ (10 | 11)) => {
                                let group_ids: Vec<String> = cards
                                    .iter()
                                    .map(|c| canonical_entry_id(&c.stored))
                                    .collect();
                                // Seam located from the card
                                // menu: the entry selection
                                // yields, exactly as the
                                // ActivateSeam action clears
                                // it -- card and seam never
                                // stand lit together.
                                self.index.canonical_entry_anchor = None;
                                self.index.canonical_entry_multi.clear();
                                locate_seam_before(
                                    &mut self.page_ref.target,
                                    list_id.clone(),
                                    &group_ids,
                                    &entry_id,
                                );
                                if seam_menu_pick(Some(n), 10)
                                    == Some(SeamMenuPick::Paste)
                                {
                                    actions.push(CanonicalAction::Paste);
                                }
                            }
                            _ => {}
                        }
                    }
                    ui.add_space(4.0);
                    let seam_rect = self.canonical_seam_ui(
                        ui,
                        &list_id,
                        Some(entry_id),
                        entry_display
                            .get(display_at + 1)
                            .and_then(entry_display_id),
                        actions,
                    );
                    entry_seam_rects.push(seam_rect);
                    ui.add_space(4.0);
                }
                if cards.is_empty() {
                    index_notice(ui, "从第一个模块开始", "选择模块组成索引，也可以右键上方插入线，导入 PPT 或粘贴条目。");
                    ui.add_space(6.0);
                    if q_primary_button(ui, "从页面库选择模块").clicked() {
                        actions.push(CanonicalAction::ActivateSeam {
                            before: None,
                            after: None,
                        });
                        actions.push(CanonicalAction::OpenPick);
                    }
                }
                if !self.index.canonical_pick_open
                    && self.index.canonical_entry_press.is_none()
                    && !cards.is_empty()
                    && wall_click_points(ui).is_some_and(|(start, end)| {
                        !entry_card_rects.iter().map(|(_, r)| r)
                            .chain(entry_seam_rects.iter())
                            .any(|r| r.contains(start) || r.contains(end))
                    })
                {
                    actions.push(CanonicalAction::ClearTarget);
                    ui.ctx().request_repaint();
                }
            });
        // Leave the layout rects for the next frame's
        // placeholder seat (drag-float batch).
        dragfloat_store_rects(
            ui,
            &entry_rect_key,
            entry_card_rects
                .iter()
                .filter_map(|(pos, rect)| {
                    entry_order.get(*pos).map(|id| (id.clone(), *rect))
                })
                .collect(),
        );
        // A fresh primary press on a card starts the entry
        // drag's long-press watch (created after the
        // render, from real-built card geometry — the
        // walls' shared discipline). A press while another
        // is live, or while a picker stands over the list,
        // never starts.
        if self.index.canonical_entry_press.is_none()
            && !self.index.canonical_pick_open
            && ui.input(|i| i.pointer.primary_pressed())
        {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if let Some((at, rect)) = entry_card_rects
                    .iter()
                    .find(|(_, r)| r.contains(pos))
                    .map(|(i, r)| (*i, *r))
                {
                    let card = &cards[at];
                    let title = format!("{} · {}", card.module_name, {
                        if card.version_number.is_empty() {
                            "草稿".to_string()
                        } else {
                            format!("v{}", card.version_number)
                        }
                    });
                    let now = ui.input(|i| i.time);
                    // The dragged batch (tail line A):
                    // the whole multi-selection in display
                    // order when the pressed card belongs
                    // to it, the pressed card alone
                    // otherwise.
                    let batch = self.canonical_entry_batch_ids(
                        &canonical_entry_id(&card.stored),
                        &stored_entries,
                    );
                    let positions: Vec<usize> = cards
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| {
                            batch.contains(&canonical_entry_id(&c.stored))
                        })
                        .map(|(p, _)| p)
                        .collect();
                    self.index.canonical_entry_press = Some(EntryPress::new(
                        at, positions, title, pos, rect, now,
                    ));
                }
            }
        }
        // The resolve: the target seam lights in the seam
        // language, the ghost rides the pointer (the shared
        // paint_drag_ghost over drag_ghost_rect), and the
        // drop on release lands as a MoveEntriesTo — the
        // full-order commit the ↑/↓ buttons use. The drag
        // never activates a seam or a card on the way: the
        // activation target belongs to clicks alone (spec
        // SS3), and the render above has already refused
        // every card action while the drag is armed.
        if let Some(press) = self.index.canonical_entry_press.clone() {
            if press.gate.armed {
                if let Some(pos) =
                    ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                {
                    // The placeholder seat is the drop
                    // (drag-float batch); no placeholder
                    // keeps the lit seam at the drag target.
                    let standing = dragfloat_active_before_for(
                        ui,
                        &entry_active_key,
                        &entry_dragged_ids,
                    );
                    let target = match &standing {
                        Some(before) => before
                            .as_ref()
                            .and_then(|id| {
                                entry_order.iter().position(|r| r == id)
                            })
                            .unwrap_or(entry_order.len()),
                        None => {
                            let target = canonical_entry_drag_target(
                                &entry_card_rects,
                                pos,
                            );
                            if let Some(seam) = entry_seam_rects.get(target) {
                                // The active seam is the insert
                                // affordance itself, lit —
                                // dragging and clicking share
                                // one exact insertion line (the
                                // original wall's painting).
                                paint_insert_affordance(ui, *seam, true);
                            }
                            target
                        }
                    };
                    // The entry card itself floats: its
                    // resolved version's cover, title and
                    // tags, at standard-card width — the
                    // entry card's own wide form would
                    // paint its cover slot across the whole
                    // list width. Grip scales with the rect.
                    let clip = ui.clip_rect();
                    if clip.contains(pos) {
                        let card = cards.get(press.pos);
                        let face = drag_float_face(
                            press.title.clone(),
                            card.map(|c| c.resolved_version_id.clone())
                                .unwrap_or_default(),
                            0,
                            None,
                            None,
                            CardTags {
                                draft: card
                                    .is_some_and(|c| c.version_number.is_empty()),
                                pages: card
                                    .map(|c| c.page_count as i64)
                                    .filter(|n| *n > 0),
                                missing: card
                                    .is_some_and(|c| c.missing_translation),
                                ..Default::default()
                            },
                        );
                        let width = press.size.x.min(320.0);
                        let size = egui::vec2(
                            width,
                            width * 9.0 / 16.0 + CARD_BODY_H,
                        );
                        let grab = egui::vec2(
                            press.grab.x * size.x / press.size.x.max(1.0),
                            press.grab.y * size.y / press.size.y.max(1.0),
                        );
                        let rect = drag_ghost_rect(pos, grab, size, clip);
                        self.paint_drag_float(
                            ui,
                            rect,
                            &face,
                            press.positions.len(),
                        );
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        dragfloat_clear(ui, &entry_active_key);
                        // The batch reseats as one block;
                        // a no-change landing stays silent
                        // in the handler (tail line A).
                        actions.push(CanonicalAction::MoveEntriesTo(
                            press.positions.clone(),
                            target,
                        ));
                    }
                }
            }
        }
        // The press watch ends with the gesture.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.index.canonical_entry_press = None;
        }
    }

    /// One insertion seam (spec SS3.1): the circular + and the
    /// seam body are two different interaction zones — the +
    /// opens the module picker for this position, the body only
    /// activates the position as the paste/insert target.
    /// Returns the seam line's rect — the entry drag's target
    /// painting (line WJ) keys on it.
    fn canonical_seam_ui(
        &self,
        ui: &mut egui::Ui,
        list_id: &crate::page_ref_state::ListId,
        before: Option<String>,
        after: Option<String>,
        actions: &mut Vec<CanonicalAction>,
    ) -> egui::Rect {
        let anchor = crate::page_ref_state::SeamAnchor {
            list: list_id.clone(),
            before: before.clone(),
            after: after.clone(),
        };
        let active = matches!(
            self.page_ref.target.current(),
            crate::page_ref_state::ActivationTarget::Seam(current) if *current == anchor
        );
        let width = ui.available_width();
        // Clicking a seam only locates it (user ruling
        // 2026-12-11): the seam becomes the activation
        // target and stays lit in the accent form — the
        // one seam behaviour site-wide — and whatever
        // comes next (paste by Ctrl+V / the bottom bar,
        // the picker by the circular +) lands at this
        // position. The strip never expands into a choice
        // row; the seats that row carried （从页面库选 /
        // 插入 PPT 文件 / 粘贴到此位 / 取消定位） live on
        // the seam's right-click menu below, each first
        // locating this seam so its landing is this
        // position.
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
        paint_insert_affordance(ui, rect, resp.hovered() || active);
        // The circular + is a distinct hit target. It alone
        // claims the seam and opens the module picker; the
        // surrounding strip only activates this seam as the
        // paste / insert target (spec SS3.1 — the original
        // kept the same two zones apart for the same reason).
        let plus_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(24.0, 24.0));
        let plus = ui.interact(
            plus_rect,
            ui.id()
                .with(("canonical-insert-plus", before.clone(), after.clone())),
            egui::Sense::click(),
        );
        if plus.clicked() {
            // The + claims its own seam as the insertion
            // position and opens the picker; the position is
            // kept through the whole pick flow (spec SS3.5).
            actions.push(CanonicalAction::ActivateSeam {
                before: before.clone(),
                after: after.clone(),
            });
            actions.push(CanonicalAction::OpenPick);
        } else if resp.clicked() {
            // The seam body only locates this seam as the
            // activation target (spec SS3.1) — no picker,
            // no expansion; a later paste lands here.
            actions.push(CanonicalAction::ActivateSeam {
                before: before.clone(),
                after: after.clone(),
            });
        }
        // The seam's right-click menu: the seats the old
        // activated choice row carried, each locating
        // this seam first so the action lands at this
        // position (the action drain runs in push order).
        resp.context_menu(|ui| {
            prepare_context_menu(ui, 176.0);
            if context_row(ui, "定位到此插入缝", true, MenuTone::Normal).clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                ui.close();
            }
            if context_row(ui, "从页面库选", true, MenuTone::Normal).clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::OpenPick);
                ui.close();
            }
            if context_row(ui, "插入 PPT 文件", true, MenuTone::Normal).clicked() {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::ImportPptAtSeam);
                ui.close();
            }
            // Paste enablement reads the clipboard
            // payload (line S6): entries/versions land
            // here, pages never enter #20.
            let paste_ready = matches!(
                self.clip_payload_kind(),
                Some("entries") | Some("versions") | Some("modules")
            );
            if context_row(ui, "粘贴到此位", paste_ready, MenuTone::Normal).clicked()
            {
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::Paste);
                ui.close();
            }
            if active && context_row(ui, "取消定位", true, MenuTone::Normal).clicked() {
                actions.push(CanonicalAction::ClearTarget);
                ui.close();
            }
        });
        plus.on_hover_text("从页面库选择并插入");
        resp.on_hover_text("点击定位到此插入缝；之后粘贴将落到此处");
        rect
    }

    /// One entry card on the working face, in the original
    /// detail page's entry-card form (line YD): the square
    /// card frame at (12, 12, 9, 9) inner margins, a 220px
    /// minimum height, the presented group's page tiles
    /// wrapping inside the left cover column, and the right
    /// column carrying the chip row (position, the
    /// missing-translation mark, the module title, the
    /// policy chip, the page count), the right-aligned
    /// small action buttons, the marks row and the version
    /// quick strip. Every canonical seat the UV-era card
    /// carried lands here: the policy toggle (with its
    /// slot-block greying), the ↑/↓ reorder pair, module
    /// replacement, version change and entry delete ride
    /// the button cluster; copy / cut stay on the bottom
    /// bar's seats for this face (line XT-3), which read
    /// the same active entry. Returns the card's frame
    /// rect and the child seats' rects — a click landing
    /// on any of them belongs to that seat, never to the
    /// card's own activation click (the original wall's
    /// blocked-rects discipline).
    #[allow(clippy::too_many_arguments)]
    fn canonical_entry_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        card: &CanonicalCardData,
        stored_entries: &[Value],
        card_inner_width: f32,
        entry_drag_armed: bool,
        actions: &mut Vec<CanonicalAction>,
    ) -> (egui::Rect, Vec<egui::Rect>) {
        if let Some((name, restorable)) = self.reference_snapshot().ok()
            .and_then(|refs| refs.missing.get(&card.module_id).cloned()
                .map(|name| (name, refs.restorable.contains(&card.module_id))))
        {
            let mut blocked = Vec::new();
            let frame = card_frame().show(ui, |ui| {
                ui.set_min_width(card_inner_width);
                ui.set_min_height(100.0);
                ui.label(egui::RichText::new(craft_i18n::fmt(
                    tr("{pos} · {name}  已删除"),
                    &[("pos", &(pos + 1).to_string()), ("name", name.as_str())])).weak().strong());
                ui.small(tr("保留原位置，放映时可跳过此模块。"));
                ui.add_enabled_ui(!entry_drag_armed, |ui| {
                    ui.horizontal(|ui| {
                        let restore = ui.add_enabled(restorable, egui::Button::new(
                            if restorable { tr("恢复模块") } else { tr("已彻底删除") }));
                        blocked.push(restore.rect);
                        if restore.clicked() { self.restore_missing_module(&card.module_id); }
                        let replace = ui.button(tr("替换模块"));
                        blocked.push(replace.rect);
                        if replace.clicked() {
                            actions.push(CanonicalAction::OpenReplace(canonical_entry_id(&card.stored)));
                        }
                        let remove = ui.button(tr("移除引用"));
                        blocked.push(remove.rect);
                        if remove.clicked() { actions.push(CanonicalAction::DeleteEntry(pos)); }
                    });
                });
            });
            return (frame.response.rect, blocked);
        }
        let toggle_block =
            canonical_toggle_block_reason(stored_entries, &card.stored, &card.resolved);
        self.canonical_entry_card_body(
            ui,
            pos,
            &card.module_name,
            &card.resolved_version_id,
            &card.version_number,
            card.is_latest,
            card.page_count,
            &s(&card.resolved, "entry_json"),
            card.missing_translation,
            None,
            card_inner_width,
            Some(EntryCardEdit {
                entry_id: canonical_entry_id(&card.stored),
                module_id: &card.module_id,
                toggle_block,
                strip_versions: &card.strip_versions,
                entry_drag_armed,
                actions,
            }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn canonical_entry_card_body(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        name: &str,
        version_id: &str,
        version_number: &str,
        is_latest: bool,
        page_count: usize,
        entry_json: &str,
        missing_translation: bool,
        note: Option<&str>,
        card_inner_width: f32,
        mut edit: Option<EntryCardEdit>,
    ) -> (egui::Rect, Vec<egui::Rect>) {
        let editable = edit.is_some();
        let entry_drag_armed = edit.as_ref().is_some_and(|e| e.entry_drag_armed);
        let entry_id = edit
            .as_ref()
            .map(|e| e.entry_id.clone())
            .unwrap_or_default();
        let module_id = edit
            .as_ref()
            .map(|e| e.module_id.to_string())
            .unwrap_or_default();
        let toggle_block = edit.as_ref().and_then(|e| e.toggle_block);
        let strip_versions: &[(String, String)] = edit
            .as_ref()
            .map(|e| e.strip_versions)
            .unwrap_or(&[]);
        let mut actions: Option<&mut Vec<CanonicalAction>> =
            edit.as_mut().map(|e| &mut *e.actions);
        let mut blocked_rects: Vec<egui::Rect> = Vec::new();
        let column_gap = 16.0;
        let thumb_gap = ui.spacing().item_spacing.x;
        // The presented group's whole page list is the tile
        // span (the original's rule): an empty version
        // still paints its one placeholder tile.
        let tile_pages: Vec<usize> = if version_id.is_empty() {
            Vec::new()
        } else if page_count == 0 {
            vec![0]
        } else {
            qimu_core::module_model::entry_page_order(entry_json, page_count)
        };
        // The cover column's width adapts to the list's
        // length, the original's arithmetic verbatim: a
        // version with exactly ONE page keeps the
        // pre-adaptive cover width (half the inner width,
        // clamped); longer lists spread to at most three
        // tile columns while the right column keeps its
        // 240 floor.
        let cover_width = if tile_pages.len() == 1 && page_count == 1 {
            ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0)
        } else {
            let n = tile_pages.len().max(1);
            let cols = n.min(3) as f32;
            let want = cols * 188.0 + (cols - 1.0) * thumb_gap;
            let max_w = (card_inner_width - column_gap - 240.0).max(240.0);
            want.clamp(240.0, max_w)
        };
        let frame_resp = card_frame()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
                ui.set_min_width(card_inner_width);
                ui.set_min_height(220.0);
                ui.vertical(|ui| {
                    ui.set_width(card_inner_width);
                    ui.horizontal(|ui| {
                        // LEFT — the presented group's page
                        // tiles wrap inside the cover column.
                        ui.vertical(|ui| {
                            ui.set_width(cover_width);
                            if page_count > 1 && !tile_pages.iter().copied().eq(0..page_count) {
                                ui.horizontal(|ui| {
                                    ui.strong(tr("自定义页序"));
                                    if editable {
                                        let reset = ui.add_enabled(!entry_drag_armed, egui::Button::new(tr("恢复模块原序")).small());
                                        blocked_rects.push(reset.rect);
                                        if reset.clicked() {
                                            if let Some(actions) = actions.as_deref_mut() {
                                                actions.push(CanonicalAction::SetPageOrder {
                                                    entry_id: entry_id.clone(), version_id: version_id.into(),
                                                    order: Vec::new(),
                                                });
                                            }
                                        }
                                    }
                                });
                            }
                            if version_id.is_empty() {
                                ui.label(tr("无可用版本"));
                            } else {
                                let vid = version_id.to_string();
                                let n = tile_pages.len();
                                let columns = if n <= 1 {
                                    1
                                } else {
                                    ((cover_width + thumb_gap) / 190.0).floor().max(1.0) as usize
                                };
                                let tile_w = if columns == 1 {
                                    cover_width
                                } else {
                                    (cover_width - thumb_gap * (columns - 1) as f32)
                                        / columns as f32
                                };
                                for (row_start, chunk) in
                                    tile_pages.chunks(columns.max(1)).enumerate()
                                {
                                    if row_start > 0 {
                                        ui.add_space(thumb_gap);
                                    }
                                    ui.horizontal(|ui| {
                                        for (col, &page) in chunk.iter().enumerate() {
                                            let at = row_start * columns + col;
                                            ui.vertical(|ui| {
                                                ui.set_width(tile_w);
                                                let tile = self.thumb_response(ui, &vid, page, tile_w, false);
                                                blocked_rects.push(tile.rect);
                                                if tile.double_clicked() && editable && !entry_drag_armed {
                                                    self.open_canonical_light(&vid, page);
                                                }
                                                if editable && page_count > 1 {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        ui.small(craft_i18n::fmt(
                                                            tr("原第 {n} 页"),
                                                            &[("n", &(page + 1).to_string())]));
                                                        for (label, dest) in [
                                                            (tr("前移"), at.checked_sub(1)),
                                                            (tr("后移"), (at + 1 < page_count).then_some(at + 1)),
                                                        ] {
                                                            let button = ui.add_enabled(
                                                                !entry_drag_armed && dest.is_some(),
                                                                egui::Button::new(label).small(),
                                                            ).on_hover_text(tr("只调整此索引的页序"));
                                                            blocked_rects.push(button.rect);
                                                            if button.clicked() {
                                                                if let (Some(to), Some(actions)) = (dest, actions.as_deref_mut()) {
                                                                    let mut order = tile_pages.clone();
                                                                    order.swap(at, to);
                                                                    actions.push(CanonicalAction::SetPageOrder {
                                                                        entry_id: entry_id.clone(),
                                                                        version_id: vid.clone(),
                                                                        order,
                                                                    });
                                                                }
                                                            }
                                                        }
                                                    });
                                                }
                                            });
                                        }
                                    });
                                }
                            }
                        });
                        ui.add_space(column_gap);
                        // RIGHT — chips, buttons, marks, strip.
                        ui.vertical(|ui| {
                            ui.set_width((card_inner_width - cover_width - column_gap).max(0.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                chip(
                                    ui,
                                    &format!("{}", pos + 1),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                );
                                // The missing-translation mark
                                // rides directly behind the
                                // page number (ruling
                                // 2026-12-03): solid bright
                                // red, white text.
                                if missing_translation && editable {
                                    chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                                }
                                let title_w = (ui.available_width() - 150.0).clamp(72.0, 220.0);
                                // The title in a fixed-width
                                // left-aligned box (the
                                // original's construction —
                                // a sized container would
                                // centre the text against
                                // the label's own alignment).
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_w, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(name)
                                                    .strong()
                                                    .size(13.5)
                                                    .color(palette_color(TEXT_MAIN)),
                                            )
                                            .truncate()
                                            .halign(egui::Align::LEFT),
                                        );
                                    },
                                );
                                if is_latest {
                                    chip(
                                        ui,
                                        tr("保持最新"),
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                } else {
                                    let lock_label = if version_number.is_empty() {
                                        tr("版本锁定").to_string()
                                    } else {
                                        format!("{} v{}", tr("版本锁定"), version_number)
                                    };
                                    chip(
                                        ui,
                                        &lock_label,
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                if page_count > 0 {
                                    chip(
                                        ui,
                                        &format!("{} 页", page_count),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                                // The marks ride this same
                                // chip row (user ruling
                                // 2026-12-12: the review
                                // tag in the original tag
                                // position, never a row of
                                // its own): the draft mark
                                // (a resolved draft — read
                                // off the presented
                                // version's number, never
                                // stored on the entry) and
                                // the presented version's
                                // review mark borrowed onto
                                // the card (ruling
                                // 2026-12-04 22:38), read
                                // live so the toolbar
                                // toggle lands in the same
                                // frame.
                                if editable
                                    && version_number.is_empty()
                                    && !version_id.is_empty()
                                {
                                    chip(
                                        ui,
                                        tr("草稿"),
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                self.paint_review_chip_for(ui, version_id);
                                // The card's action cluster,
                                // right-aligned on the same
                                // row (the original's seats):
                                // delete, module replacement,
                                // the policy toggle, version
                                // change — plus the canonical
                                // ↑/↓ reorder pair, which has
                                // no original counterpart on
                                // the card and rides at the
                                // cluster's inner end.
                                if editable {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            let delete_resp = ui
                                                .add_enabled(
                                                    !entry_drag_armed,
                                                    egui::Button::new(
                                                        egui::RichText::new("删除")
                                                            .size(11.5)
                                                            .color(palette_color(ROSE)),
                                                    ),
                                                )
                                                .on_hover_text("从这个索引移除这个条目（模块保留）");
                                            blocked_rects.push(delete_resp.rect);
                                            if delete_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::DeleteEntry(pos)); }
                                            }
                                            let maint_resp = ui
                                                .add_enabled(
                                                    !entry_drag_armed && !module_id.is_empty(),
                                                    egui::Button::new(
                                                        egui::RichText::new(tr("模块更换")).size(11.5),
                                                    ),
                                                )
                                                .on_hover_text("到选页页为这个条目更换引用的模块");
                                            blocked_rects.push(maint_resp.rect);
                                            if maint_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::OpenReplace(
                                                    entry_id.clone(),
                                                )); }
                                            }
                                            // The policy toggle: the
                                            // button speaks the
                                            // ACTION in both states
                                            // (the original's form —
                                            // the chip above carries
                                            // the state). Following:
                                            // the accent pill, a
                                            // click locks the
                                            // presented version.
                                            // Locked: the plain
                                            // button, a click
                                            // releases to follow-
                                            // latest. A sibling
                                            // holding the target
                                            // slot greys it with
                                            // the reason on hover
                                            // (the standing pre-
                                            // check; the core slot
                                            // check stays final).
                                            let toggle_resp = if is_latest {
                                                ui.add_enabled(
                                                    !entry_drag_armed && toggle_block.is_none(),
                                                    egui::Button::new(
                                                        egui::RichText::new(tr("保持最新"))
                                                            .size(11.5)
                                                            .color(egui::Color32::WHITE),
                                                    )
                                                    .fill(ACCENT)
                                                    .corner_radius(5),
                                                )
                                                .on_hover_text("锁定当前版本")
                                            } else {
                                                ui.add_enabled(
                                                    !entry_drag_armed && toggle_block.is_none(),
                                                    egui::Button::new(
                                                        egui::RichText::new(tr("保持最新")).size(11.5),
                                                    ),
                                                )
                                            };
                                            let toggle_resp = match toggle_block {
                                                Some(reason) => {
                                                    toggle_resp.on_disabled_hover_text(reason)
                                                }
                                                None => toggle_resp,
                                            };
                                            blocked_rects.push(toggle_resp.rect);
                                            if toggle_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::TogglePolicy(pos)); }
                                            }
                                            let version_resp = ui
                                                .add_enabled(
                                                    !entry_drag_armed,
                                                    egui::Button::new(
                                                        egui::RichText::new(tr("更换版本"))
                                                            .size(11.5)
                                                            .color(palette_color(ACCENT_DEEP)),
                                                    ),
                                                )
                                                .on_hover_text(tr(
                                                    "到该模块的版本管理选择版本，确认后切换这个条目引用的版本",
                                                ));
                                            blocked_rects.push(version_resp.rect);
                                            if version_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::OpenVersion(
                                                    entry_id.clone(),
                                                )); }
                                            }
                                            let down_resp = ui.add_enabled(
                                                !entry_drag_armed,
                                                egui::Button::new(egui::RichText::new("↓").size(11.5)),
                                            );
                                            blocked_rects.push(down_resp.rect);
                                            if down_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::MoveEntry(pos, false)); }
                                            }
                                            let up_resp = ui.add_enabled(
                                                !entry_drag_armed,
                                                egui::Button::new(egui::RichText::new("↑").size(11.5)),
                                            );
                                            blocked_rects.push(up_resp.rect);
                                            if up_resp.clicked() {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::MoveEntry(pos, true)); }
                                            }
                                        },
                                    );
                                }
                            });
                            if let Some(note) = note {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(note)
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            // Version quick strip (the
                            // original's .entry-quick): one
                            // small card per formal version
                            // of the entry's module, new to
                            // old — thumbnail + version
                            // number; the presented one
                            // carries the accent frame. A
                            // single click switches the
                            // entry through ChangeVersion
                            // (its landing rule decides
                            // latest vs locked); a double
                            // click previews the version in
                            // the lightbox and does NOT
                            // switch (the original's
                            // arbitration — the branch order
                            // is the arbitration). Overflow
                            // goes to the module's #31
                            // change-version session, the
                            // same seat the 更换版本 button
                            // opens.
                            if !strip_versions.is_empty() {
                                let cur_id = version_id.to_string();
                                let max_quick = ((ui.available_width() + 8.0) / 168.0)
                                    .floor()
                                    .clamp(1.0, 6.0)
                                    as usize;
                                let shown = max_quick.min(strip_versions.len());
                                ui.horizontal_wrapped(|ui| {
                                    for (vid, number) in strip_versions.iter().take(shown) {
                                        let is_cur = *vid == cur_id;
                                        ui.vertical(|ui| {
                                            let thumb_resp =
                                                self.thumb_response(ui, vid, 0, 160.0, is_cur);
                                            blocked_rects.push(thumb_resp.rect);
                                            if thumb_resp.double_clicked() && !entry_drag_armed {
                                                self.open_canonical_light(vid, 0);
                                            } else if thumb_resp.clicked()
                                                && !entry_drag_armed
                                                && !is_cur
                                            {
                                                if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::ChangeVersion {
                                                    entry_id: entry_id.clone(),
                                                    version_id: vid.clone(),
                                                }); }
                                            }
                                            ui.label(
                                                egui::RichText::new(format!("v{number}"))
                                                    .size(10.5)
                                                    .color(palette_color(if is_cur {
                                                        ACCENT_DEEP
                                                    } else {
                                                        TEXT_WEAK
                                                    })),
                                            );
                                        });
                                    }
                                    if shown < strip_versions.len() {
                                        let more_resp = ui.button(craft_i18n::fmt(
                                            tr("更多 · +{n}"),
                                            &[(
                                                "n",
                                                (strip_versions.len() - shown)
                                                    .to_string()
                                                    .as_str(),
                                            )],
                                        ));
                                        blocked_rects.push(more_resp.rect);
                                        if more_resp.clicked() && !entry_drag_armed {
                                            if let Some(actions) = actions.as_deref_mut() { actions.push(CanonicalAction::OpenVersion(
                                                entry_id.clone(),
                                            )); }
                                        }
                                    }
                                });
                            }
                        });
                    });
                });
            });
        (frame_resp.response.rect, blocked_rects)
    }

    /// One read-only entry card (line YD): the working
    /// card's body with no live seats — the original
    /// snapshot wall rendered its entries through the very
    /// same entry card with its seats removed, and the
    /// canonical history and pin faces are that wall's
    /// counterparts. No button cluster and no quick strip
    /// (a read-only face has nothing to switch — the
    /// policy and page chips carry the entry's facts, and
    /// the caller's note line rides under them, the
    /// snapshot card's own seat).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn canonical_entry_card_readonly(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        name: &str,
        version_id: &str,
        version_number: &str,
        is_latest: bool,
        page_count: usize,
        entry_json: &str,
        note: Option<&str>,
        card_inner_width: f32,
    ) {
        let _ = self.canonical_entry_card_body(
            ui,
            pos,
            name,
            version_id,
            version_number,
            is_latest,
            page_count,
            entry_json,
            false,
            note,
            card_inner_width,
            None,
        );
    }
}
