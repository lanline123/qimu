use super::*;

// 墙卡片：flow_unit_card 渲染、语言标注、显示序与范围选择。

impl App {
    /// One block card inside a folder-flow section (or the
    /// folder-less tail group): the standard wall card and its
    /// click contract, unchanged from the filtered wall — single
    /// click selects, Ctrl/⌘-click toggles the multi-selection,
    /// double-click opens the block's drill-down.
    pub(crate) fn flow_unit_card(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        item: &Value,
        card_w: f32,
        card_h: f32,
        folder: Option<&str>,
        my_name: &str,
    ) {
        let unit = item.get("unit").cloned().unwrap_or(json!({}));
        let uid = s(&unit, "id");
        let rends = item
            .get("renditions")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        // The card displays the priority rendition's line
        // (language priority, user ruling 2026-12-02): the
        // highest-priority language the block has, the lead
        // row only as the fallback. Cover, version chip,
        // language chip and page count below all read this
        // one row, so the card never mixes lines.
        let order_codes = self.lang_priority_codes();
        // The version the card's face reads: the displayed
        // line's IN-USE formal version, never a draft (user
        // ruling 2026-12-03, see wall_cover_version). When
        // the priority line has no formal version in use,
        // the face drops to the next line down the priority
        // walk that has one (wall_cover_row) — the display
        // row follows the version, so the face still reads
        // one line. A block with no formal version anywhere
        // keeps the plain priority row and an empty cover.
        let cover_pick = wall_cover_row(&order_codes, &rends);
        let cover_ver = cover_pick.map(|(_, v)| v).unwrap_or(Value::Null);
        let title = self.obj_name(&unit, "name", None);
        let cover = s(&cover_ver, "id");
        // Lazy import: a wrapper whose page has not split yet is
        // display-only — it renders (its cover comes from the
        // backing deck) but is not usable: no selection ring, no
        // open, no insert; clicking it boosts its split.
        let lazy_page = self.lazy_unit_page.get(&uid).cloned();
        let unsplit = lazy_page.is_some();
        let outer = self.std_card(
            ui,
            StdCard {
                width: card_w,
                min_height: card_h,
                title: &title,
                cover: &cover,
                cover_page: 0,
                selected: !unsplit
                    && if matches!(self.pick, Some(PickState::Insert { .. })) {
                        self.insert_pick_selected(&uid)
                    } else if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
                        self.create_index_pick_selected(&uid)
                    } else if let Some(PickState::SwapModule { selected, .. }) = &self.pick {
                        // The swap pick's radio (user ruling
                        // 2026-12-04): exactly one card wears
                        // the ring — the seeded home module
                        // until a click or a dive moves the
                        // selection to another module.
                        selected == &uid
                    } else if let Some(PickState::Bind { blocks, .. }) = &self.pick {
                        // The bind session's whole-block take
                        // (user ruling 2026-12-03): the ring
                        // reads the session's block set, not
                        // the wall's own selection.
                        blocks.contains(&uid)
                    } else {
                        // The effective-set rule, rendered:
                        // the multi set decides when it holds
                        // anything, else the anchor alone (a
                        // Ctrl-toggled-off anchor must not
                        // keep its ring while out of the set).
                        if w.multi.is_empty() {
                            w.selected.as_deref() == Some(uid.as_str())
                        } else {
                            w.multi.contains(&uid)
                        }
                    },
                scope: None,
                variant: if !my_name.is_empty() && s(&unit, "maintainer") == my_name {
                    CardVariant::Mine
                } else {
                    CardVariant::Normal
                },
            },
            |app, ui| {
                ui.horizontal(|ui| {
                    if unsplit {
                        chip(
                            ui,
                            tr("待拆分"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    }
                    if cover_ver.is_object() {
                        chip(
                            ui,
                            &format!("v{}", s(&cover_ver, "semver")),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                        // Language labels (user rulings
                        // 2026-12-01, 2026-12-02 and
                        // 2026-12-03): the block-wide UNION —
                        // every version card's label set in
                        // #31 (its own language plus the
                        // languages bound to it), unioned over
                        // ALL the block's versions: the own
                        // languages off the version objects
                        // themselves, the bound languages off
                        // the unit payload's bound_langs
                        // digest (every version's entry, not
                        // just the cover version's). Deduped
                        // by code and ordered by the global
                        // language priority list. A language
                        // with nothing in it wears no label,
                        // and unbinding takes the label away.
                        // Plain display chips (chip() takes no
                        // clicks), so a marking / binding shows
                        // on the card as soon as the wall
                        // reloads.
                        let mut union: Vec<String> = Vec::new();
                        let mut push_lang = |union: &mut Vec<String>, raw: &str| {
                            let code = lang_code_of(raw);
                            if !code.is_empty() && !union.contains(&code) {
                                union.push(code);
                            }
                        };
                        for row in &rends {
                            let birth = row
                                .get("rendition")
                                .map(|r| s(r, "lang"))
                                .unwrap_or_default();
                            for v in wall_item_versions(row) {
                                let own = s(&v, "lang");
                                push_lang(
                                    &mut union,
                                    if own.is_empty() { &birth } else { &own },
                                );
                            }
                        }
                        if let Some(map) =
                            item.get("bound_langs").and_then(Value::as_object)
                        {
                            for arr in map.values() {
                                if let Some(arr) = arr.as_array() {
                                    for code in arr.iter().filter_map(Value::as_str) {
                                        push_lang(&mut union, code);
                                    }
                                }
                            }
                        }
                        sort_langs_by_priority(&mut union, &order_codes);
                        for code in &union {
                            chip(
                                ui,
                                &lang_display_name(code),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            );
                        }
                        // Review mark (user ruling 2026-12-04):
                        // when the card face's in-use version —
                        // the cover version above — carries a
                        // mark, its reminder chip joins this
                        // row: 「机翻」 for a machine-born
                        // version, 「需复核」 for a
                        // human-marked one, on the violet pair.
                        if let Some(mark) = item
                            .get("review_marks")
                            .and_then(Value::as_object)
                            .and_then(|m| m.get(cover.as_str()))
                        {
                            let label = if s(mark, "source") == "machine" {
                                tr("机翻")
                            } else {
                                tr("需复核")
                            };
                            chip(ui, label, palette_color(CHIP_VIOLET_FG), CHIP_VIOLET_BG);
                        }
                        // Page count only on multi-page cards
                        // (user ruling 2026-12-01): a 1-page
                        // block's card shows no "{n} 页" text.
                        if i(&cover_ver, "page_count") > 1 {
                            let count = i(&cover_ver, "page_count").to_string();
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("{n} 页"),
                                    &[("n", &count)],
                                ))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(tr("暂无版本"))
                                .small()
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
                if !unsplit
                    && matches!(
                        app.pick,
                        Some(PickState::Insert { .. }) | Some(PickState::CreateIndex { .. })
                    )
                {
                    // The version-dive's mark (user ruling
                    // 2026-12-02): this block's entry will
                    // take the version confirmed in its #31,
                    // not the default latest resolution.
                    if let Some(ver) = app.pick_version(&uid) {
                        ui.add_space(8.0);
                        chip(
                            ui,
                            &craft_i18n::fmt(
                                tr("已指定 v{semver}"),
                                &[("semver", ver.semver.as_str())],
                            ),
                            palette_color(CHIP_GREEN_FG),
                            CHIP_GREEN_BG,
                        );
                    }
                }
                if !unsplit && matches!(app.pick, Some(PickState::Insert { .. })) {
                    ui.add_space(8.0);
                    if let Some(PickState::Insert { selected, .. }) = &app.pick {
                        if let Some(order) = selected
                            .iter()
                            .position(|pick| pick.unit_id == uid)
                        {
                            chip(
                                ui,
                                &craft_i18n::fmt(
                                    tr("第 {n} 个插入"),
                                    &[("n", &(order + 1).to_string())],
                                ),
                                palette_color(CHIP_GREEN_FG),
                                CHIP_GREEN_BG,
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(tr("单击选择 · 再点取消"))
                                    .small()
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                }
            },
        );
        // Feed the folder-flow virtualization's card metric:
        // this card's height over its cover, filed under its
        // variant (pick-insert mode × has a cover version).
        let insert = matches!(self.pick, Some(PickState::Insert { .. }));
        w.flow_metrics.card_body[insert as usize][cover_ver.is_object() as usize] =
            Some(outer.response.rect.height() - card_w * 9.0 / 16.0);
        // Card drag bookkeeping: register this card's rect for
        // the drop resolution after the render, and dim the
        // dragged set's own slots the way the folder tree dims
        // its lifted row (the ghost floats over the wall).
        w.card_rects.push((
            uid.clone(),
            folder.map(|f| f.to_string()),
            outer.response.rect,
        ));
        // The paste scroll target (button route, one-shot):
        // the first render that builds this card after its
        // paste landed scrolls it into view and retires the
        // target. A row the virtualization spacers never
        // builds the card — flow_grid_virtual answers for
        // those rows itself.
        if w.scroll_to_unit.as_deref() == Some(uid.as_str()) {
            w.scroll_to_unit = None;
            ui.scroll_to_rect(outer.response.rect, Some(egui::Align::TOP));
        }
        let drag_armed = matches!(&self.card_press, Some(p) if p.gate.armed);
        if drag_armed
            && self
                .card_press
                .as_ref()
                .is_some_and(|p| p.ids.iter().any(|id| id == &uid))
        {
            ui.painter().rect_filled(
                outer.response.rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        // Click handling rides on an explicit interact over
        // the card rect: allocate_ui's own response carries no
        // click sense, which is why double-click never fired
        // (James 2026-11-15). Single click selects, double
        // click opens the maintenance drill-down — the same
        // contract as the web prototype.
        if unsplit {
            // Viewport priority feed: this card was just
            // rendered, i.e. it sits in (or near) the visible
            // band — its page is queued ahead of the background
            // order at the next drain, and its thumbnail was
            // already requested by the cover draw above.
            self.lazy_visible_boost.insert(uid.clone());
        }
        let click = ui.interact(
            outer.response.rect,
            egui::Id::unique(("unit_card", &uid)),
            egui::Sense::click(),
        );
        let import_locked =
            self.importing.is_some() && self.import_open_units.iter().any(|u| u == &uid);
        // A fresh primary press on this card starts the card
        // drag's long-press watch (the gate at content_wall's
        // top arms it). Unsplit and import-locked cards never
        // start one — their clicks are spoken for (boost / a
        // toast) — and neither do cards while a pick is running
        // or another press is already live. A press inside the
        // open card-rename editor is the editor's (it starts a
        // text selection), never the drag's.
        if self.card_press.is_none()
            && self.pick.is_none()
            && !unsplit
            && !import_locked
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| {
                        outer.response.rect.contains(p)
                            && !(w.card_rename.is_some()
                                && w.card_rename_rect
                                    .is_some_and(|r| r.contains(p)))
                    })
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(outer.response.rect.center());
            // The dragged set: the deck bar's effective
            // selection when the pressed card belongs to it —
            // `multi` when non-empty, else the single selection
            // — re-ordered into display order; the pressed card
            // alone otherwise. Unsplit members are dropped
            // defensively (they cannot be dragged).
            let effective: Vec<String> = if !w.multi.is_empty() {
                w.multi.clone()
            } else if let Some(sel) = &w.selected {
                vec![sel.clone()]
            } else {
                Vec::new()
            };
            let mut ids: Vec<String> = if effective.iter().any(|id| id == &uid) {
                self.wall_display_order()
                    .into_iter()
                    .filter(|id| effective.contains(id))
                    .collect()
            } else {
                vec![uid.clone()]
            };
            ids.retain(|id| !self.lazy_unit_page.contains_key(id));
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.card_press = Some(CardPress {
                    ids,
                    title: title.clone(),
                    gate: LongPressGate::start(now, origin),
                    grab: origin - outer.response.rect.min,
                    size: outer.response.rect.size(),
                });
            }
        }
        // Mutual exclusion (user ruling 2026-12-02): a card
        // click that lands retires the pinned seam, whichever
        // branch below takes it — plain / Ctrl / Shift clicks
        // write the selection in this same frame, and a
        // double-click leaves for the block. One release at
        // this chokepoint, not one per branch. Pick-mode
        // clicks are exempt: they feed the pick's own
        // selection, the wall's pin is not theirs to move,
        // and the seam machine already stands down there.
        if self.pick.is_none() && (click.clicked() || click.double_clicked()) {
            w.pinned_seam = None;
        }
        if drag_armed {
            // An armed drag owns this gesture: no select, no
            // open — content_wall resolves the drop after the
            // render.
        } else if let Some((pid, idx)) = &lazy_page {
            // Unsplit page: any click only moves the page to the
            // front of the split queue (the user's one explicit
            // priority entry) and says so. No selection, no open.
            if click.clicked() || click.double_clicked() {
                let (pid, idx) = (pid.clone(), *idx);
                self.lazy_boost(&pid, idx);
            }
        } else if import_locked && (click.clicked() || click.double_clicked()) {
            self.say("该页正在导入成块，完成后再操作");
        } else if matches!(self.pick, Some(PickState::SwapModule { .. }))
            && (click.clicked() || click.double_clicked())
        {
            // The swap pick's click contract (user ruling
            // 2026-12-04): a plain click moves the single
            // selection to this card (the radio feed — the
            // first half of a double-click feeding it is
            // harmless, the dive selects the same module);
            // a double-click dives into the module's #31 to
            // point at a concrete version, the bar and the
            // session following it there.
            if click.double_clicked() {
                self.swap_version_dive(item);
            } else {
                self.swap_pick_select(item);
            }
        } else if matches!(
            self.pick,
            Some(PickState::CreateIndex { .. }) | Some(PickState::Insert { .. })
        ) && (click.clicked() || click.double_clicked())
        {
            // The two wall picks share the version-dive
            // (user ruling 2026-12-02): a double-click dives
            // into the block's #31 to choose the version its
            // entry will take; a plain click feeds the pick's
            // own selection (the create pick's shared wall
            // model over its own anchor / multi set / the
            // insert pick's toggle — the card's plain-click
            // branch below serves the wall's own selection,
            // which is not the pick's to move). The pick is
            // snapshotted before the feed: if the click
            // turns out to be the first half of a
            // double-click, the dive restores the snapshot,
            // so diving never converges the set.
            if click.double_clicked() {
                let now = ui.input(|i| i.time);
                self.pick_version_dive(item, now);
            } else {
                self.pick_click_snap = Some((
                    uid.clone(),
                    ui.input(|i| i.time),
                    self.pick.clone().unwrap(),
                ));
                if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
                    let mods = ui.ctx().input(|inp| inp.modifiers);
                    self.feed_create_index_pick(item, mods);
                } else {
                    self.toggle_insert_pick_item(item);
                }
            }
        } else if matches!(self.pick, Some(PickState::Bind { .. }))
            && (click.clicked() || click.double_clicked())
        {
            // The bind session's block-grained click (user
            // ruling 2026-12-03): the wall's own selection is
            // not the session's to move. A double-click dives
            // into the block's #31 (the session and its bar
            // follow; a multi-version block's version choice
            // happens there, on its version cards). A plain
            // click takes the block whole only when it has
            // exactly one candidate version
            // (bind_block_version_count): its pages route per
            // language at confirm. A multi-version block
            // refuses with the dive hint; a versionless block
            // says there is nothing to take.
            if click.double_clicked() {
                self.bind_dive_into_block(&uid);
            } else {
                match bind_block_version_count(item) {
                    1 => {
                        if let Some(PickState::Bind { blocks, .. }) = &mut self.pick {
                            if let Some(pos) = blocks.iter().position(|u| u == &uid) {
                                blocks.remove(pos);
                            } else {
                                blocks.push(uid.clone());
                            }
                        }
                    }
                    0 => self.say(tr("该模块暂无版本，无法整块选择")),
                    _ => self.say(tr("有多个版本，双击进入选择")),
                }
            }
        } else if click.double_clicked() {
            if self.pick.is_none() {
                self.open_unit_detail(&uid);
            }
        } else if click.clicked() {
            // Any card click that lands a selection retires a
            // selected placeholder: the wall holds one anchor.
            w.empty_selected = None;
            // Ctrl/⌘-click toggles the card in the
            // multi-selection （组合 / 剪贴板的前置）;
            // a plain click is a fresh single selection: it
            // clears the multi-selection and moves the range
            // anchor (`w.selected`) to the clicked card.
            // Shift+click instead selects the display-order
            // range from the anchor to this card (Ctrl+Shift
            // appends the range) and leaves the anchor where
            // it is; with no usable anchor it falls back to a
            // plain click.
            let mods = ui.ctx().input(|inp| inp.modifiers);
            let multi_key = mods.command || mods.ctrl;
            if mods.shift && self.wall_range_select(w, &uid, multi_key) {
                // Range applied; the anchor stays put.
            } else {
                if multi_key {
                    // Seed the set with the anchor's implicit
                    // membership before toggling: a plain
                    // click leaves the selection in the anchor
                    // alone (multi empty), and toggling
                    // against the bare set dropped that card
                    // from the effective selection — a
                    // Ctrl+click read as a plain click
                    // (user report 2026-12-01). The shared
                    // helper (select.rs) carries the same
                    // fix. A stale anchor outside the display
                    // order is not seeded.
                    if w.multi.is_empty() {
                        if let Some(a) = w.selected.clone() {
                            if self.wall_display_order().iter().any(|x| x == &a) {
                                w.multi.push(a);
                            }
                        }
                    }
                    if let Some(pos) = w.multi.iter().position(|u| u == &uid) {
                        w.multi.remove(pos);
                    } else {
                        w.multi.push(uid.clone());
                    }
                    // Toggling the last selected card off
                    // empties the selection — the anchor
                    // goes too, or the effective-set
                    // fallback would resurrect the card.
                    w.selected = if w.multi.is_empty() {
                        None
                    } else {
                        Some(uid.clone())
                    };
                } else {
                    // A plain click drops the multi-selection
                    // (user ruling 2026-11-26): until now only
                    // the anchor moved and the deck bar kept
                    // acting on the old set, so the click read
                    // as a no-op. This runs at the click — the
                    // release — never at the press: the press
                    // above already captured the set it would
                    // drag from the pre-click selection, and an
                    // armed drag never reaches this branch, so
                    // a batch drag keeps its set intact and only
                    // a true click converges to one card.
                    w.multi.clear();
                    w.selected = Some(uid.clone());
                }
            }
        }
        // Right-click on the wall card (user ruling
        // 2026-12-01): the context menu carries the
        // page-merge entry (fingerprint dedup phase 2, design
        // §5.5 — the bottom bar's action set is a settled
        // ruling and stays untouched) and the 标记语言 group.
        // Selection follows the Explorer discipline: a
        // secondary click on a card OUTSIDE the effective
        // selection converges the selection onto this card
        // before the menu reads it; on a card inside the
        // selection the multi-selection stands, and the
        // marking lands on every selected block.
        if !unsplit && !import_locked && self.pick.is_none() {
            if click.secondary_clicked() {
                let in_selection = if !w.multi.is_empty() {
                    w.multi.iter().any(|id| id == &uid)
                } else {
                    w.selected.as_deref() == Some(uid.as_str())
                };
                if !in_selection {
                    w.multi.clear();
                    w.selected = Some(uid.clone());
                    w.empty_selected = None;
                    // Mutual exclusion (user ruling 2026-12-02,
                    // main-chat addition on the same ruling):
                    // a right-click that rewrites the selection
                    // is a card-side activation too, so the seam
                    // pin retires with it.
                    w.pinned_seam = None;
                }
            }
            let effective: Vec<String> = if !w.multi.is_empty() {
                w.multi.clone()
            } else if let Some(sel) = &w.selected {
                vec![sel.clone()]
            } else {
                Vec::new()
            };
            // The merge item exists only when the effective
            // selection is exactly two single-page,
            // entity-backed units with this card among them;
            // anything else is not a mergeable pair.
            let merge_pair: Option<(String, String)> =
                if effective.len() == 2 && effective.iter().any(|id| id == &uid) {
                    let page_of = |unit_id: &str| -> Option<String> {
                        let it = self.units.iter().find(|it| {
                            it.get("unit")
                                .map(|u| s(u, "id") == unit_id)
                                .unwrap_or(false)
                        })?;
                        let latest = it
                            .get("renditions")
                            .and_then(|r| r.get(0))
                            .and_then(|r| r.get("latest"))?;
                        if i(latest, "page_count") != 1 {
                            return None;
                        }
                        let pid = latest
                            .get("pages")
                            .and_then(|p| p.get(0))
                            .map(|p| s(p, "id"))
                            .unwrap_or_default();
                        if pid.is_empty() {
                            None
                        } else {
                            Some(pid)
                        }
                    };
                    match (page_of(&effective[0]), page_of(&effective[1])) {
                        (Some(pa), Some(pb)) if pa != pb => Some((pa, pb)),
                        _ => None,
                    }
                } else {
                    None
                };
            // The marking group's current-language tick: the
            // language every version of every selected block
            // wears, when they all agree (per-version read —
            // a block whose versions disagree ticks nothing);
            // a mixed selection ticks nothing (the pick still
            // applies to all of them).
            let uniform_lang: Option<String> = {
                let mut it = effective.iter().filter_map(|id| {
                    self.wall_unit_item(id)
                        .and_then(|item| unit_uniform_lang(&item))
                });
                match it.next() {
                    Some(first) if it.all(|l| l == first) => Some(first),
                    _ => None,
                }
            };
            // #30 marking gate (user ruling 2026-12-03): only
            // single-page blocks may be marked on the wall.
            // When nothing in the effective selection is
            // markable, the menu group explains instead of
            // offering languages; a mixed selection stays
            // live and the batch reports the multi-page
            // refusals in its toast.
            let any_markable = effective.iter().any(|id| {
                self.wall_unit_item(id)
                    .map(|item| unit_single_page_entity(&item) == Some(true))
                    .unwrap_or(false)
            });
            let lang_options = self.mark_lang_options();
            click.context_menu(|ui| {
                // 重命名 / 删除 (user order 2026-12-04): the
                // card's own two actions, ahead of the marking
                // group. Rename is a one-card act — offered
                // only when the effective selection is exactly
                // this card; it opens the in-place editor over
                // the card's title strip, seeded with the name
                // on display. Delete resolves the very targets
                // the bottom bar's delete resolves for this
                // selection and runs the same settlement, so
                // its trash landing and undo are the standing
                // ones by construction.
                if effective.len() == 1 {
                    if ui.button(tr("重命名")).clicked() {
                        w.card_rename = Some((uid.clone(), title.clone()));
                        w.card_rename_focus = true;
                        ui.close();
                    }
                }
                if ui.button(tr("删除")).clicked() {
                    let targets = self.deckbar_delete_targets();
                    self.deckbar_delete_selection(targets);
                    ui.close();
                }
                ui.separator();
                if let Some((pa, pb)) = &merge_pair {
                    if ui.button(tr("将所选两页合并为同一页")).clicked() {
                        self.open_page_merge(pa, pb);
                        ui.close();
                    }
                    ui.separator();
                }
                ui.menu_button(tr("标记语言"), |ui| {
                    ui.set_min_width(140.0);
                    if !any_markable {
                        ui.add_enabled(
                            false,
                            egui::Button::new(
                                "多页模块请在模块内按页 / 按卡标记",
                            ),
                        );
                        return;
                    }
                    for (code, label) in &lang_options {
                        let current = uniform_lang.as_deref() == Some(code.as_str());
                        let text = if current {
                            format!("✓ {label}")
                        } else {
                            label.clone()
                        };
                        if ui
                            .add_enabled(!current, egui::Button::new(text))
                            .clicked()
                        {
                            self.mark_wall_units_lang(&effective, code);
                            ui.close();
                        }
                    }
                });
            });
        }
        // The in-place rename editor rides above everything
        // the card drew this frame.
        if w.card_rename
            .as_ref()
            .is_some_and(|(id, _)| id == &uid)
        {
            self.wall_card_rename_editor(
                ui,
                w,
                &unit,
                &title,
                outer.response.rect,
                card_w,
            );
        }
    }

    /// The #30 card's in-place rename editor (context-menu
    /// 重命名, user order 2026-12-04): an anchored overlay
    /// seated exactly on the card's title strip — the std_card
    /// body's first line, at cover bottom + the body's 11px
    /// top margin with 12px side margins — so the card itself
    /// never moves while its name is edited. The commit
    /// contract is the name editors' house rule
    /// (flow_edit_field / commit_meta_edit): focus once on
    /// open, Esc cancels, focus loss commits (Enter
    /// surrenders the focus), an empty or unchanged name
    /// writes nothing.
    fn wall_card_rename_editor(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut WallState,
        unit: &Value,
        title: &str,
        card_rect: egui::Rect,
        card_w: f32,
    ) {
        let Some((uid, text)) = w.card_rename.clone() else {
            return;
        };
        let mut text = text;
        let pos = egui::pos2(
            card_rect.left() + 12.0,
            card_rect.top() + card_w * 9.0 / 16.0 + 11.0,
        );
        let mut commit = false;
        let mut cancel = false;
        let area = egui::Area::new(egui::Id::new(("wall_card_rename", uid.as_str())))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE.fill(palette_color(CARD_BG)).show(ui, |ui| {
                    let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let resp = ui.add_sized(
                        [(card_w - 24.0).max(40.0), 20.0],
                        egui::TextEdit::singleline(&mut text)
                            .font(font)
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if w.card_rename_focus {
                        resp.request_focus();
                        w.card_rename_focus = false;
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        cancel = true;
                    } else if resp.lost_focus() {
                        commit = true;
                    }
                })
            });
        w.card_rename_rect = Some(area.response.rect);
        if let Some((_, buf)) = &mut w.card_rename {
            *buf = text;
        }
        if cancel {
            w.card_rename = None;
        } else if commit {
            self.wall_card_rename_commit(w, unit, title);
        }
    }

    /// Settle the card rename through #31's own write port —
    /// PATCH /v1/units/{id} carrying the per-language name —
    /// so both faces rename one fact. The language written is
    /// the one the card's displayed name was resolved from:
    /// the priority head's slot when the unit carries one,
    /// else the unit's lead (birth) language, whose name the
    /// base column holds. Success marks the units channel
    /// changed: the wall re-reads, and the card shows its new
    /// name from the same payload every reader resolves.
    fn wall_card_rename_commit(&mut self, w: &mut WallState, unit: &Value, title: &str) {
        let Some((uid, text)) = w.card_rename.take() else {
            return;
        };
        let name = text.trim().to_string();
        if name.is_empty() {
            self.msg = "名称不能为空".into();
            return;
        }
        if name == title {
            return;
        }
        let head = self
            .lang_priority_codes()
            .into_iter()
            .next()
            .unwrap_or_else(|| "zh".to_string());
        let head_named = unit
            .get("names")
            .and_then(|n| n.get(&head))
            .and_then(|v| v.as_str())
            .is_some_and(|n| !n.is_empty());
        let lang = if head_named {
            head
        } else {
            let lead = s(unit, "lead_lang");
            if lead.is_empty() {
                head
            } else {
                lead
            }
        };
        match self.call_work(
            "PATCH",
            &format!("/v1/units/{uid}"),
            Some(json!({ "name": name, "lang": lang })),
        ) {
            Ok(_) => {
                self.msg = "已重命名".into();
                self.changed(Change::Units);
            }
            Err(e) => {
                self.msg = format!("保存失败：{e}");
            }
        }
    }

    /// The wall list item of one block, by unit id.
    fn wall_unit_item(&self, uid: &str) -> Option<Value> {
        self.units
            .iter()
            .find(|item| {
                item.get("unit")
                    .map(|u| s(u, "id") == uid)
                    .unwrap_or(false)
            })
            .cloned()
    }

    /// 标记语言 on the #30 wall (user rulings 2026-12-01 and
    /// 2026-12-03): only SINGLE-PAGE blocks may be marked
    /// here — a block whose every version is the same one
    /// page entity (see `unit_single_page_entity`); a
    /// multi-page block refuses (its marking lives inside
    /// #31, per page / per version card), and a block the
    /// payload cannot prove single-page refuses with it (the
    /// strict side). A single-page block relabels ALL its
    /// versions together through the per-version write port
    /// — the page's language is one fact across its history,
    /// and the #30 card's union display would otherwise wear
    /// two languages for one page. No collision refusal
    /// exists anymore: same-language sibling cards coexist
    /// under the per-version model. The batch lands on the
    /// undo stack as ONE entry (a relabel is its own
    /// inverse), and the outcome is summarized in a single
    /// toast of counts.
    pub(crate) fn mark_wall_units_lang(&mut self, unit_ids: &[String], lang: &str) {
        let label = lang_display_name(lang);
        let target = lang_code_of(lang);
        let mut snaps: Vec<VersionLangSnap> = Vec::new();
        let mut changed_blocks = 0usize;
        let mut already = 0usize;
        let mut refused = 0usize;
        let mut failed = 0usize;
        for uid in unit_ids {
            let Some(item) = self.wall_unit_item(uid) else {
                failed += 1;
                continue;
            };
            if unit_single_page_entity(&item) != Some(true) {
                refused += 1;
                continue;
            }
            let pending: Vec<(String, String)> = unit_version_langs(&item)
                .into_iter()
                .filter(|(_, cur)| *cur != target)
                .collect();
            if pending.is_empty() {
                already += 1;
                continue;
            }
            let mut block_failed = false;
            for (version_id, from_lang) in pending {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/language"),
                    Some(json!({ "lang": lang })),
                ) {
                    Ok(_) => snaps.push(VersionLangSnap {
                        unit_id: uid.clone(),
                        version_id,
                        from_lang,
                        to_lang: target.clone(),
                    }),
                    Err(_) => block_failed = true,
                }
            }
            if block_failed {
                failed += 1;
            } else {
                changed_blocks += 1;
            }
        }
        if !snaps.is_empty() {
            self.push_undo(
                format!("标记语言为{label}"),
                UndoAction::VersionLang {
                    entries: snaps.clone(),
                },
            );
            self.changed(Change::Units);
        }
        let mut parts: Vec<String> = Vec::new();
        if changed_blocks > 0 {
            parts.push(format!("已标记 {changed_blocks} 个为{label}"));
        }
        if already > 0 {
            parts.push(format!("{already} 个已是{label}"));
        }
        if refused > 0 {
            parts.push(format!(
                "{refused} 个不是单页模块，未改（请在模块内按页 / 按卡标记）"
            ));
        }
        if failed > 0 {
            parts.push(format!("{failed} 个未成功"));
        }
        if parts.is_empty() {
            parts.push("没有可标记的模块".to_string());
        }
        self.say(parts.join("；"));
    }

    /// The content wall's card ids in display order: the
    /// folder flow flattened — each content-scope folder's
    /// blocks in depth-first tree order (a folder's own blocks
    /// keep the units list order), then the folder-less tail
    /// group. This must match the order `content_wall` renders
    /// in; it is computed on demand (only a Shift+click needs
    /// it), so the render path itself is untouched.
    pub(crate) fn wall_display_order(&self) -> Vec<String> {
        // Flatten the same derived structure the wall renders
        // (WallDerived::build), so this order matches the
        // render order by construction. (The retired hand-rolled
        // copy keyed its tail group on the all-scope folder
        // list, which dropped blocks filed under a foreign
        // folder from the range-select order while the wall
        // shows them in its tail group; the shared builder
        // closes that drift.)
        // The folder filter anchor narrows the flattening
        // exactly as it narrows the render (dual-state tree,
        // user ruling 2026-12-04): a range selection can
        // never reach a card the filter state hides.
        let derived = WallDerived::build(&self.folders, &self.units);
        let mut out: Vec<String> = Vec::new();
        let mut push_group = |group: &[Value]| {
            for it in group {
                out.push(
                    it.get("unit")
                        .map(|u| s(u, "id"))
                        .unwrap_or_default(),
                );
            }
        };
        match self.content.folder_anchor.as_deref() {
            None => {
                for group in derived.groups.iter() {
                    push_group(group);
                }
                push_group(&derived.root);
            }
            Some("") => push_group(&derived.root),
            Some(a) => {
                let set = self.folder_subtree_set("content", a);
                for (f, group) in derived.folders.iter().zip(derived.groups.iter()) {
                    if set.contains(&s(f, "id")) {
                        push_group(group);
                    }
                }
            }
        }
        out
    }

    /// Shift+click on a wall card: select the display-order
    /// range between the anchor (`w.selected`, moved by the
    /// last plain / Ctrl click) and `target`. Without Ctrl the
    /// range replaces the multi-selection; with Ctrl it is
    /// appended to it (ids already present keep their place).
    /// Unsplit (not-yet-usable) cards inside the range are
    /// skipped, matching their click exclusion — they can
    /// never be selected. The anchor itself does not move.
    /// Returns false when there is no usable anchor — none
    /// set, or either end is outside the current display
    /// order (a stale anchor after the wall's contents
    /// changed) — and the caller falls back to a plain click.
    pub(crate) fn wall_range_select(&self, w: &mut WallState, target: &str, append: bool) -> bool {
        let Some(anchor) = w.selected.clone() else {
            return false;
        };
        let order = self.wall_display_order();
        let (Some(a), Some(t)) = (
            order.iter().position(|id| id == &anchor),
            order.iter().position(|id| id == target),
        ) else {
            return false;
        };
        let (lo, hi) = if a <= t { (a, t) } else { (t, a) };
        let range: Vec<String> = order[lo..=hi]
            .iter()
            .filter(|id| !self.lazy_unit_page.contains_key(*id))
            .cloned()
            .collect();
        if append {
            for id in range {
                if !w.multi.contains(&id) {
                    w.multi.push(id);
                }
            }
        } else {
            w.multi = range;
        }
        true
    }

}
