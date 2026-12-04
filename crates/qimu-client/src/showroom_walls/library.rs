//! 我的墙：`library_view` 与本地卡片。

use crate::*;
use super::*;

impl App {
    pub(crate) fn library_view(&mut self, ui: &mut egui::Ui) {
        let section = self.showroom.library_view;
        // The unified landing's one-shot intent (user
        // ruling 2026-12-05): a library tree click lands
        // on the 本地演示 group — the one group holding
        // folder-filed decks — spent on its header below.
        // The landing set the section to the all-groups
        // view, so the group is on this render.
        let library_scroll = std::mem::take(&mut self.showroom.library_scroll);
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
        // Local decks are the library tree's filing species
        // (move-to-folder, user ruling 2026-12-02). Under
        // the dual-state tree (user ruling 2026-12-04) the
        // group narrows on the library tree's filter
        // anchor's subtree only — the anchor's own decks
        // plus every descendant folder's; the plain folder
        // selection narrows nothing (it is the tree's
        // locate / drag seat), and no anchor passes
        // everything, exactly as before. The group's
        // emptiness follows the filtered list, so a folder
        // with nothing filed into it draws no separator
        // either.
        let lib_anchor_set = self
            .showroom
            .library_anchor
            .as_ref()
            .map(|a| self.folder_subtree_set("library", a));
        let local_items: Vec<Value> = self
            .local_showroom
            .iter()
            .filter(|e| match &lib_anchor_set {
                None => true,
                Some(set) => set.contains(&self.library_folder_of(&s(e, "id"))),
            })
            .cloned()
            .collect();
        let local_nonempty = !local_items.is_empty();
        egui::ScrollArea::vertical()
            .id_salt("showroom-library")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if section == 0 || section == 1 {
                    if fav_nonempty {
                        // Source-group header (user ruling
                        // 2026-12-05: the library wall's
                        // groups take the shared #30 header
                        // form; a source group has no note,
                        // so the note slot stays empty). An
                        // empty group still draws nothing —
                        // the header rides on the group, it
                        // does not resurrect it.
                        group_header(ui, tr("收藏"), None, 0, |_| {});
                    }
                    self.showroom_cards(
                        ui,
                        &self.library_refs.clone(),
                        |app, ui, e, width| {
                            let item_id = s(e, "item_id");
                            let (cover, cover_fb) = app.library_cover(&item_id);
                            let selected = if app.showroom.multi.is_empty() {
                                app.showroom.selected_card.as_deref()
                                    == Some(item_id.as_str())
                            } else {
                                app.showroom.multi.contains(&item_id)
                            };
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &app.obj_name(e, "title", None),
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
                                        // Fallback
                                        // presentation:
                                        // the wall 缺译
                                        // mark (user
                                        // ruling
                                        // 2026-12-04).
                                        if cover_fb && !cover.is_empty() {
                                            chip(
                                                ui,
                                                tr("缺译"),
                                                egui::Color32::WHITE,
                                                CHIP_RED_BG,
                                            );
                                        }
                                        // Review mark on
                                        // the cover
                                        // version (user
                                        // ruling
                                        // 2026-12-04
                                        // 22:38).
                                        app.paint_review_chip_for(ui, &cover);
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
                                                tr("离线不可用"),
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
                    if cache_nonempty {
                        group_header(ui, tr("本地缓存"), None, 0, |_| {});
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
                                &app.obj_name(e, "title", None),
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
                                                tr("已过期"),
                                                palette_color(ROSE),
                                                ROSE_SOFT_BG,
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    tr("正式版已更新或条目已下架"),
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
                    if asm_nonempty {
                        group_header(ui, tr("我的组装"), None, 0, |_| {});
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
                                            &craft_i18n::fmt(tr("{n} 个条目"), &[("n", &i(&a, "entry_count").to_string())]),
                                            palette_color(CHIP_GRAY_FG),
                                            CHIP_GRAY_BG,
                                        );
                                        // Review mark on
                                        // the cover
                                        // version (user
                                        // ruling
                                        // 2026-12-04
                                        // 22:38).
                                        app.paint_review_chip_for(ui, &cover);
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
                                // P4 sync-registered: the
                                // assembly card's double-click
                                // caches the deck inline (a
                                // single POST; the verdict lands
                                // in app.msg on the same
                                // gesture); registered in the
                                // P4 report.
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
                    if local_nonempty {
                        let hdr = group_header(ui, tr("本地演示"), None, 0, |_| {});
                        if library_scroll {
                            ui.scroll_to_rect(hdr, Some(egui::Align::TOP));
                        }
                    }
                    // 本地演示: this library's own showroom rows
                    // (local_showroom, fed by refresh_local),
                    // folder-filtered above (local_items).
                    self.showroom_cards(ui, &local_items, Self::showroom_local_card);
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
    pub(crate) fn showroom_local_card(&mut self, ui: &mut egui::Ui, e: &Value, width: f32) {
        // Cover: the item's pinned first
        // resolved version; the plaza helper
        // reads showroom_live only, so local
        // rows fall back to the source index's
        // cover here. The fallback flag (wall
        // language-follow) rides along: the
        // payload row's own presentation first
        // (`local_row_cover`), the source
        // cover's resolution when the cover
        // came from there.
        let (cover, cover_fb) = match local_row_cover(e, &self.pref_lang()) {
            Some(pair) => pair,
            None => {
                let src = s(e, "source_index_id");
                (self.cover_vid(&src), self.cover_fell_back(&src))
            }
        };
        let lid = s(e, "id");
        let selected = if self.showroom.multi.is_empty() {
            self.showroom.selected_card.as_deref() == Some(lid.as_str())
        } else {
            self.showroom.multi.contains(&lid)
        };
        let cover_rect = self.showroom_card(
            ui,
            width,
            &self.obj_name(e, "title", None),
            &cover,
            selected,
            self.card_mine(&s(e, "submitted_by")),
            |app, ui| {
                let pages = showroom_pages(e).len() as i64;
                card_tag_row(ui, (pages > 0).then_some(pages), |ui| {
                    src_zone_chip(ui, e);
                    // Fallback presentation (the
                    // preference has no counterpart
                    // on this deck's pinned line):
                    // the wall 缺译 mark, the detail
                    // faces' own chip (user ruling
                    // 2026-12-04).
                    if cover_fb && !cover.is_empty() {
                        chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                    }
                    // Review mark on the version the
                    // card face presents (its cover
                    // version): the version-level
                    // reminder propagated up to the
                    // deck card (user ruling
                    // 2026-12-04 22:38).
                    app.paint_review_chip_for(ui, &cover);
                    match s(e, "state").as_str() {
                        "pending" => chip(
                            ui,
                            tr("待审"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        ),
                        "rejected" => chip(
                            ui,
                            tr("已驳回"),
                            palette_color(ROSE),
                            ROSE_SOFT_BG,
                        ),
                        _ => chip(
                            ui,
                            tr("正式版"),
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
                            egui::RichText::new(craft_i18n::fmt(tr("演示厅 · {by}"), &[("by", &s(e, "submitted_by"))]))
                                .size(10.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                });
            },
        );
        // While this card belongs to an armed deck drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid))
            || (self.showroom.zone == "all"
                && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid)))
        {
            ui.painter().rect_filled(
                cover_rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        // Move-to-folder drag: a fresh primary press on the
        // cover starts the shared long-press watch;
        // showroom_wall's housekeeping arms it and the
        // sidebar's library tree consumes the drop into the
        // library assignment map. Only the library zone arms
        // one — the 全部 wall renders this same card with no
        // folder tree beside it. The dragged set is the wall's
        // effective selection when this card belongs to it,
        // this card alone otherwise (the content wall's
        // CardDrag rule).
        if self.showroom.zone == "library"
            && self.showroom.deck_press.is_none()
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| cover_rect.contains(p))
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(cover_rect.center());
            let effective = self.showroom.targets();
            let ids: Vec<String> = if effective.iter().any(|t| t == &lid) {
                self.local_showroom
                    .iter()
                    .map(|x| s(x, "id"))
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![lid.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.deck_press = Some(DeckPress {
                    ids,
                    title: s(e, "title"),
                    library: true,
                    gate: LongPressGate::start(now, origin),
                    grab: origin - cover_rect.min,
                    size: cover_rect.size(),
                });
            }
        }
        // Armed for this card — read off the press, or off
        // the live payload: on the release frame the
        // housekeeping has already retired the press, and the
        // payload (read as this pass's snapshot) is what keeps
        // the gesture's last frame from also landing as a
        // click (content_wall's discipline).
        // The #10 order drag (user ruling 2026-12-02): on
        // the merged wall the same long-press watch starts
        // an order press instead — the folder tree the home
        // zone's press feeds does not stand beside this
        // wall. The dragged set is the wall's effective
        // selection when this card belongs to it, this card
        // alone otherwise (the content wall's CardDrag rule,
        // read in the merged wall's selection space).
        if self.showroom.zone == "all"
            && self.showroom.order_press.is_none()
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| cover_rect.contains(p))
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(cover_rect.center());
            let effective = self.showroom.targets();
            let ids: Vec<String> = if effective.iter().any(|t| t == &lid) {
                self.sr_wall_order()
                    .into_iter()
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![lid.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.order_press = Some(DeckOrderPress {
                    ids,
                    title: s(e, "title"),
                    gate: LongPressGate::start(now, origin),
                    grab: origin - cover_rect.min,
                    size: cover_rect.size(),
                });
            }
        }
        // An armed order drag owns this card's gesture the
        // same way the home zone's drag does: no open, no
        // select — all_wall's resolve performs the drop.
        let order_armed = self.showroom.zone == "all"
            && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid));
        let deck_armed = matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid))
            || egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx())
                .is_some_and(|p| p.library && p.ids.iter().any(|t| t == &lid))
            || order_armed;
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
            if ui.button(tr("打开详情")).clicked() {
                self.open_showroom_deck(e);
            }
            if ui.button(tr("开始演示")).clicked() {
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
            if ui.button(tr("删除")).clicked() {
                self.trash_add("showroom", &s(e, "id"));
            }
        });
        if deck_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if response.double_clicked() {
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
}
