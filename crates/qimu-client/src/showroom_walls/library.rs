//! 我的墙：`library_view` 与本地卡片。

use crate::*;
use super::*;

#[test]
fn library_release_chip_is_clickable_and_skips_missing_numbers() {
    let ctx = egui::Context::default();
    let item = json!({"release_number": "v1.2.3"});
    let mut pos = egui::Pos2::ZERO;
    for press in [None, Some(true), Some(false)] {
        let mut input = egui::RawInput::default();
        if let Some(pressed) = press {
            input.events.push(egui::Event::PointerMoved(pos));
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let mut output = ctx.run_ui(input, |ui| {
            let before = ui.cursor();
            assert!(!version_chip(ui, "", true));
            assert_eq!(ui.cursor(), before);
            let clicked = card_tag_row_with_link(ui, &CardTags::default(), &s(&item, "release_number"), |ui| {
                let rect = ui.min_rect();
                assert_eq!(rect.height(), CARD_CHIP_HEIGHT);
                pos = rect.center();
            });
            assert_eq!(clicked, press == Some(false));
        });
        output.textures_delta.clear();
    }
}

impl App {
    pub(crate) fn library_view(&mut self, ui: &mut egui::Ui) {
        // The wall always renders every source group (the
        // sidebar's single-source filter rows were retired,
        // user ruling 2026-12-05).
        // The unified landing's one-shot intent (user
        // ruling 2026-12-05): a library tree click lands
        // on that folder's section of the local decks,
        // spent on its header below (the shared slot
        // shape: Some(None) = the wall's top).
        let library_scroll = self.showroom.library_scroll.take();
        // Group emptiness, read up front (user feedback
        // 2026-11-30): the 18px separator between two groups
        // is added only when BOTH neighbouring groups render
        // cards. An empty group draws nothing, so the old
        // unconditional separators stacked up and pushed the
        // first visible card 18/36/54px below the page top
        // (e.g. with an empty 收藏 group).
        // The toolbar search's narrowing (line XW, user
        // ruling 2026-12-07 09:21): the term filters each
        // of the wall's groups by title, and a group's
        // emptiness follows its filtered list — a group
        // with no match draws nothing, header and
        // separator alike.
        // The favorites' personal seat order (line S8):
        // stored locally per list, applied over the
        // refs before the search narrowing.
        let fav_items = self.showroom_wall_search_filter(self.apply_personal_seats(
            "favorites",
            self.library_refs.clone(),
            |e| s(e, "item_id"),
        ));
        let fav_nonempty = !fav_items.is_empty();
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
            // The 本地演示 group presents this library's
            // canonical presentations only (line VX, plan
            // VG item 4): index-push locals and landed
            // copies are canon-anchored by construction;
            // legacy-anchored local rows are old-format
            // stock and no longer presented (they stay
            // resolvable through find_showroom_item for
            // stray references).
            .filter(|e| showroom_is_canon(e))
            .filter(|e| match &lib_anchor_set {
                None => true,
                Some(set) => set.contains(&self.library_folder_of(&s(e, "id"))),
            })
            .cloned()
            .collect();
        let local_items = self.showroom_wall_search_filter(self.apply_personal_seats(
            "showroom:library",
            local_items,
            |e| s(e, "id"),
        ));
        // The local decks section by library folder (user
        // ruling 2026-12-13: the 我的 wall shows its
        // folders like the index wall — the 2026-12-05
        // group-header ruling had only reached this wall's
        // source groups, and the folder sections were never
        // built). The shared partitioner buckets the rows:
        // the folder-less 未分类 bucket first, then the
        // library folders in tree order under their
        // ancestor-chain headers, an empty folder heading
        // its section with no placeholder card (this face
        // has no create entry to hang on one), a dangling
        // assignment (its folder deleted — the library map
        // keeps no delete bookkeeping) folding into 未分类
        // rather than dropping the deck. The filing read is
        // the client assignment map (library_folder_of),
        // never the row's showroom-scope folder_id. The
        // filter anchor narrows the heads to its subtree as
        // it narrows the rows; while the toolbar search
        // stands, a section with no match draws nothing,
        // header alike (the #30 search caliber).
        let searching = !self.showroom.wall_search.trim().is_empty();
        let priority = self.lang_priority_codes();
        let local_sections = crate::index_controls::folder_sections(
            &local_items,
            crate::index_controls::scope_section_heads(
                &self.folders,
                "library",
                &priority,
                lib_anchor_set.as_ref(),
            ),
            &crate::index_controls::FolderSectionSpec {
                root_key: "",
                root_label: tr("未分类"),
                admit_empty: !searching,
                admit_root: true,
                dangling: crate::index_controls::DanglingFolders::MergeRoot,
            },
            |e| self.library_folder_of(&s(e, "id")),
            |_| (String::new(), None, 0),
            |_| {},
        );
        // Emptiness follows the items, not the sections
        // (audit fix): empty folders head their sections by
        // design, so a sections-based test is never empty
        // and suppressed the wall's empty state whenever a
        // folder existed. The folder headers below still
        // render; only the empty state (and the fav/local
        // separator, which keys on both groups rendering
        // cards) reads this.
        let local_nonempty = !local_items.is_empty();
        if !fav_nonempty && !local_nonempty {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                if searching || lib_anchor_set.is_some() {
                    ui.label(tr("当前筛选下没有演示"));
                    if ui.button(tr("清除筛选")).clicked() {
                        self.showroom.wall_search.clear();
                        self.showroom.library_anchor = None;
                    }
                } else {
                    ui.heading(tr("还没有演示"));
                    ui.label(tr("这里会显示你保存到本机的演示。打开索引后，可将它固定到演示厅。"));
                    if q_primary_button(ui, tr("前往索引")).clicked() {
                        self.navigate_to(Page::Index);
                    }
                    if ui.button(tr("导入素材…")).clicked() {
                        self.run_home_action(Some("import"));
                    }
                    if ui.button(tr("新建索引")).clicked() {
                        self.run_home_action(Some("assemble"));
                    }
                }
            });
        }
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt("showroom-library")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
                if matches!(library_scroll, Some(None)) {
                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                }
                // S4 seam geometry, collected beside the
                // render (frame_rects order = card order).
                let fav_start = self.showroom.frame_rects.len();
                let mut local_cards: Vec<(String, Option<String>, egui::Rect)> = Vec::new();
                let mut local_blocks: Vec<(Option<String>, egui::Rect)> = Vec::new();
                let mut local_placeholders: Vec<egui::Rect> = Vec::new();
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
                    wall_w,
                    &fav_items,
                    |app, ui, e, width| {
                        let item_id = s(e, "item_id");
                        let cover = app.library_cover(&item_id);
                        let selected = selection_contains(
                            &app.showroom.selected_card,
                            &app.showroom.multi,
                            &item_id,
                        );
                        // An unlanded canonical demo paints
                        // its cover through the presentation
                        // channel; a landed one paints the
                        // local cover version.
                        let presentation = (!app.showroom_is_local(&item_id)
                            && app
                                .find_showroom_item(&item_id)
                                .is_some_and(|it| showroom_is_canon(&it)))
                        .then(|| item_id.clone());
                        let cover_rect = app.showroom_card(
                            ui,
                            width,
                            &app.obj_name(e, "title", None),
                            &cover,
                            &item_id,
                            presentation.as_deref(),
                            selected,
                            CardVariant::Normal,
                            app.showroom_cut(&item_id),
                            |app, ui| {
                                let pages = app
                                    .showroom_live
                                    .iter()
                                    .find(|it| s(it, "id") == item_id)
                                    .and_then(|it| showroom_card_pages(it))
                                    .filter(|n| *n > 0);
                                // The merged tags (user
                                // ruling 2026-12-06 23:08):
                                // 页数 and 缺译 ride the
                                // tag set.
                                let tags = CardTags {
                                    pages,
                                    ..app.showroom_language_tags(&item_id)
                                };
                                if card_tag_row_with_link(ui, &tags, &s(e, "release_number"), |ui| {
                                    app.missing_chip(ui, &item_id, true);
                                    // Bottom-to-top review
                                    // chip (ruling
                                    // 2026-12-12): referenced
                                    // versions, the source
                                    // index's own mark, the
                                    // deck's own mark. The
                                    // wall 缺译 mark rides
                                    // the merged tags.
                                    let deck_item = app
                                        .showroom_live
                                        .iter()
                                        .find(|it| s(it, "id") == item_id)
                                        .cloned()
                                        .unwrap_or_else(|| json!({ "id": item_id.clone() }));
                                    app.paint_deck_review_chip(ui, &deck_item, &cover);
                                    if s(&e, "item_kind") == "showroom"
                                        && !app.org_online()
                                        && !app.showroom_is_local(&item_id)
                                    {
                                        // Offline and not held
                                        // locally (T3 ruling): a
                                        // status chip, not an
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
                                }) {
                                    app.open_release_history(&item_id);
                                }
                            },
                        );
                        // Prototype #3 card form: no visible
                        // buttons on the card — the standard
                        // card's gesture signals (user ruling
                        // 2026-12-06 21:42, read in the
                        // component — cards.rs
                        // std_card_signals): single click
                        // selects, double click opens the deck
                        // (the plaza card's interaction, reused).
                        // The meta the prototype folds into the
                        // card tooltip (folder · added time)
                        // rides the cover hover text.
                        // The order drag (line B): the
                        // favorites group had no drag
                        // initiation at all -- the shared
                        // long-press seat now arms it on
                        // the personal-seat list
                        // "favorites" (S8), resolved after
                        // the wall render below.
                        if matches!(&app.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &item_id))
                        {
                            paint_armed_wash(ui, cover_rect);
                        }
                        if app.showroom.order_press.is_none() {
                            if let Some((origin, now)) = press_hit(ui, cover_rect) {
                                let order: Vec<String> = app
                                    .library_refs
                                    .iter()
                                    .map(|x| s(x, "item_id"))
                                    .collect();
                                let ids = dragged_set(
                                    &app.showroom.targets(),
                                    &order,
                                    &item_id,
                                );
                                app.showroom.order_press = Some(DeckOrderPress::new(
                                    ids,
                                    app.obj_name(e, "title", None),
                                    "favorites".to_string(),
                                    origin,
                                    cover_rect,
                                    now,
                                ));
                            }
                        }
                        let folder = s(&e, "folder");
                        let hover = if folder.is_empty() {
                            fmt_time(i(&e, "added_ms"))
                        } else {
                            format!("{} · {}", folder, fmt_time(i(&e, "added_ms")))
                        };
                        let signals = std_card_signals(
                            ui,
                            cover_rect,
                            ui.scope_id().with(("library", &item_id)),
                            egui::Sense::click(),
                        );
                        signals.response.clone().on_hover_text(hover);
                        // The favorites card's menu (line
                        // S6, batch-2 line A wiring): the
                        // six-ability segment — delete is
                        // 从列表移除 (the library bookmark
                        // delete the bottom bar runs; the
                        // deck and any cached copy are
                        // untouched), copy/cut register the
                        // presentation, paste lands as
                        // 保存到我的库 at the favorites
                        // seam (the dispatch table's
                        // ShowroomFavorites cell). The seam
                        // segment rides at base 10.
                        // Right-click selects first.
                        if signals.response.secondary_clicked() {
                            // Activation unconditional (the
                            // local card below); selection
                            // reset only when unselected.
                            app.page_ref.target.activate_card(
                                crate::page_ref_state::ListId::showroom_favorites(),
                                item_id.clone(),
                            );
                            if !selected {
                                app.showroom.select_click(
                                    &[],
                                    &item_id,
                                    egui::Modifiers::NONE,
                                );
                            }
                        }
                        let fav_mappable = Self::clip_share_kind_mappable(
                            &s(&e, "item_kind"),
                        );
                        let mut fav_nodes = six_ability_nodes(
                            0,
                            SixAbility::new(
                                Some(fav_mappable),
                                Some(fav_mappable),
                                Some(app.clip_paste_compatible(
                                    crate::page_ref_state::PasteFace::ShowroomFavorites,
                                )),
                                Some(true),
                            )
                            .delete_label(tr("从列表移除")),
                        );
                        fav_nodes.extend(seam_menu_nodes(
                            10,
                            app.clip_paste_compatible(
                                crate::page_ref_state::PasteFace::ShowroomFavorites,
                            ),
                        ));
                        if let Some(n) =
                            card_context_menu(&signals.response, 160.0, &fav_nodes)
                        {
                            match n {
                                n if n == SIX_COPY => {
                                    app.clip_register_selection(false);
                                }
                                n if n == SIX_CUT => {
                                    app.clip_register_selection(true);
                                }
                                n if n == SIX_PASTE => {
                                    app.page_ref.target.activate_card(
                                        crate::page_ref_state::ListId::showroom_favorites(),
                                        item_id.clone(),
                                    );
                                    app.clip_paste_internal();
                                }
                                n if n == SIX_DELETE => {
                                    app.delete_showroom_card(&item_id);
                                }
                                10 | 11 => {
                                    let group_ids: Vec<String> = app
                                        .library_refs
                                        .iter()
                                        .map(|x| s(x, "item_id"))
                                        .collect();
                                    locate_seam_before(
                                        &mut app.page_ref.target,
                                        crate::page_ref_state::ListId::showroom_favorites(),
                                        &group_ids,
                                        &item_id,
                                    );
                                    clear_wall_selection(
                                        ui,
                                        &mut app.showroom.selected_card,
                                        &mut app.showroom.multi,
                                    );
                                    if seam_menu_pick(Some(n), 10)
                                        == Some(SeamMenuPick::Paste)
                                    {
                                        app.clip_paste_internal();
                                    }
                                }
                                _ => {}
                            }
                        }
                        if matches!(&app.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &item_id))
                        {
                            // An armed order drag owns this
                            // gesture: no open, no select.
                        } else if signals.open
                            && app.share_ref_openable(e, &item_id)
                        {
                            let kind = s(&e, "item_kind");
                            let title = s(&e, "title");
                            app.open_shared_ref(&kind, &item_id, &title);
                        } else if signals.select {
                            // Point-card tops seam, site-wide.
                            app.page_ref.target.activate_card(
                                crate::page_ref_state::ListId::showroom_favorites(),
                                item_id.clone(),
                            );
                            // The shared selection
                            // model over this group's
                            // own order (the refs list) —
                            // narrowed to the presented
                            // set while the toolbar
                            // search stands (line XW).
                            let mods = ui.input(|i| i.modifiers);
                            let query = crate::workspace_controls::wall_search_query(
                                &app.showroom.wall_search,
                            );
                            let order: Vec<String> = app
                                .library_refs
                                .iter()
                                .filter(|x| {
                                    crate::workspace_controls::wall_search_hit_lowered(
                                        &query,
                                        &[
                                            x.get("title")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or(""),
                                            x.get("name")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or(""),
                                            x.get("release_tag")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or(""),
                                            x.get("release_number")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or(""),
                                        ],
                                    )
                                })
                                .map(|x| s(x, "item_id"))
                                .collect();
                            app.showroom.select_click(&order, &item_id, mods);
                        }
                    },
                );
                let fav_rects: Vec<egui::Rect> =
                    self.showroom.frame_rects[fav_start..].to_vec();
                if fav_nonempty && local_nonempty {
                    ui.add_space(18.0);
                }
                // The cross-group drag seat for the local
                // decks, resolved before their sections
                // render off the previous frame's
                // geometry (order_seat_partitioned): the
                // wall landing crosses library folders,
                // the source section collapses and the
                // target section opens the placeholder
                // slots, the #20 / #30 caliber
                // (2026-12-24). The favorites above are
                // another list: a local drag over them
                // stands no seat (guard_above_first).
                let seat = self.order_seat_partitioned(
                    ui,
                    "showroom:library",
                    "library",
                    fav_nonempty,
                );
                let dragged: Vec<String> = self
                    .showroom
                    .order_press
                    .as_ref()
                    .filter(|press| {
                        press.list == "showroom:library" && press.gate.armed
                    })
                    .map(|press| press.ids.clone())
                    .unwrap_or_default();
                let wall_clip = ui.clip_rect();
                // The local decks in their folder sections
                // (partitioned above): each section heads
                // with the shared group header — an empty
                // folder's header stands alone, no
                // placeholder card under it — and the
                // landing intent scrolls its folder's
                // header to the top (the header always
                // builds, empty included, so its rect is
                // real; "" is the 未分类 section).
                // The empty folder-less section's landing
                // (the #20 wall's form): the partition
                // heads no section for an empty root, so
                // while a local drag is armed -- and only
                // then, the standing wall unchanged --
                // 未分类 heads the local decks as a
                // header-only block the drop can land
                // on. Never under the filter anchor (the
                // root stands outside its subtree) and
                // never while searching (the presented
                // sections are the only landings then,
                // empty folders included in that rule).
                let mut section_at = 0usize;
                if lib_anchor_set.is_none()
                    && !searching
                    && !dragged.is_empty()
                    && !local_sections.iter().any(|sec| sec.key.is_empty())
                {
                    let group_top = ui.cursor().top();
                    let hdr = group_header(ui, tr("未分类"), None, 0, |_| {});
                    self.showroom.frame_rects.push(hdr);
                    let geom = self.showroom_cards_partitioned(
                        ui,
                        wall_w,
                        &[],
                        &[],
                        &None,
                        &seat,
                        &dragged,
                        Self::showroom_local_card,
                    );
                    local_placeholders.extend(geom.placeholders);
                    local_blocks.push((
                        None,
                        egui::Rect::from_min_max(
                            egui::pos2(wall_clip.left(), group_top),
                            egui::pos2(wall_clip.right(), ui.cursor().top()),
                        ),
                    ));
                    section_at += 1;
                }
                for sec in local_sections.iter() {
                    if section_at > 0 {
                        ui.add_space(8.0);
                    }
                    section_at += 1;
                    let group_top = ui.cursor().top();
                    let hdr = group_header(
                        ui,
                        &sec.label,
                        sec.note.as_deref(),
                        sec.depth,
                        |_| {},
                    );
                    if matches!(&library_scroll, Some(Some(want)) if want == &sec.key) {
                        ui.scroll_to_rect(hdr, Some(egui::Align::TOP));
                    }
                    let folder = if sec.key.is_empty() {
                        None
                    } else {
                        Some(sec.key.clone())
                    };
                    let ids: Vec<String> =
                        sec.rows.iter().map(|row| s(row, "id")).collect();
                    let geom = self.showroom_cards_partitioned(
                        ui,
                        wall_w,
                        &sec.rows,
                        &ids,
                        &folder,
                        &seat,
                        &dragged,
                        Self::showroom_local_card,
                    );
                    for (id, rect) in geom.cards {
                        local_cards.push((id, folder.clone(), rect));
                    }
                    local_placeholders.extend(geom.placeholders);
                    local_blocks.push((
                        folder,
                        egui::Rect::from_min_max(
                            egui::pos2(wall_clip.left(), group_top),
                            egui::pos2(wall_clip.right(), ui.cursor().top()),
                        ),
                    ));
                }
                // The insertion-seam seats (S4): 收藏 as one
                // flat list, 本地演示 partitioned by library
                // folder (empty folders seat their append
                // seam). List identities for the paste
                // dispatch (S3): Other +
                // "showroom-library:favorites" and
                // "showroom-library:{folder_id}" (bare
                // prefix = 未分类). Never while a deck/order
                // drag is armed.
                let mut seam_located = false;
                if !matches!(&self.showroom.deck_press, Some(p) if p.gate.armed)
                    && !matches!(&self.showroom.order_press, Some(p) if p.gate.armed)
                {
                    if fav_nonempty {
                        let slots: Vec<(usize, egui::Rect)> =
                            fav_rects.iter().cloned().enumerate().collect();
                        let fav_ids: Vec<String> =
                            fav_items.iter().map(|e| s(e, "item_id")).collect();
                        seam_located = grid_seam_seat_cfg(
                            ui,
                            &slots,
                            &fav_ids,
                            &SeamSeatConfig::new(
                                Some(
                                    crate::page_ref_state::ListId::showroom_favorites(),
                                ),
                                None,
                            ),
                            &mut self.page_ref.target,
                        );
                    }
                    let cfg = PartitionedSeamConfig {
                        kind: crate::page_ref_state::WorkspaceKind::Other,
                        key_prefix: "showroom-library:".to_string(),
                        fallback: None,
                    };
                    seam_located |= partitioned_seam_seat(
                        ui,
                        &local_cards,
                        &local_blocks,
                        &[],
                        &cfg,
                        &mut self.page_ref.target,
                    );
                }
                // The order drags' resolves: favorites
                // flat over their card rects, the local
                // decks through the cross-group seat the
                // sections rendered (the geometry stored
                // for the next frame's seat, the release
                // landing the seat shown).
                let fav_order_rects: Vec<(String, egui::Rect)> = fav_items
                    .iter()
                    .map(|e| s(e, "item_id"))
                    .zip(fav_rects.iter().cloned())
                    .collect();
                self.order_resolve_flat(ui, "favorites", &fav_order_rects);
                self.order_resolve_partitioned(
                    ui,
                    "showroom:library",
                    local_cards,
                    local_blocks,
                    local_placeholders,
                    seat,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if seam_located {
                    clear_wall_selection(
                        ui,
                        &mut self.showroom.selected_card,
                        &mut self.showroom.multi,
                    );
                } else if blank_click_clear(ui, &self.showroom.frame_rects) {
                    clear_wall_selection(
                        ui,
                        &mut self.showroom.selected_card,
                        &mut self.showroom.multi,
                    );
                    self.page_ref.target.clear();
                }
            });
    }

    /// One 本地演示 card — the library zone's own showroom
    /// rows. Extracted verbatim from library_view's inline
    /// closure so the 全部 wall dispatches library-owned
    /// entries to the very same card (user ruling
    /// 2026-11-30); behaviour is the closure's, unchanged.
    pub(crate) fn showroom_local_card(&mut self, ui: &mut egui::Ui, e: &Value, width: f32) {
        // Cover: the row's first canonical entry's
        // resolved version (`local_row_cover`), with the
        // wall language-follow fallback flag riding along.
        // A legacy row resolves no cover.
        let (cover, _) =
            local_row_cover(e, &self.pref_lang()).unwrap_or_default();
        let lid = s(e, "id");
        let shortcut = e["release_shortcut"].as_bool().unwrap_or(false);
        let mut title = self.obj_name(e, "title", None);
        if shortcut {
            title = format!("↗ {title} · {}", s(e, "release_tag"));
        }
        let selected = selection_contains(
            &self.showroom.selected_card,
            &self.showroom.multi,
            &lid,
        );
        let cover_rect = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            &lid,
            None,
            selected,
            if e["state"] == "rejected" { CardVariant::Rejected } else { self.card_mine(&s(e, "submitted_by")) },
            self.showroom_cut(&lid),
            |app, ui| {
                let pages = showroom_card_pages(e);
                // The merged tags (user ruling 2026-12-06
                // 23:08): 页数 and 缺译 ride the tag set;
                // the zone / review / state chips stay the
                // caller's own, after the four.
                let tags = CardTags {
                    pages: pages.filter(|n| *n > 0),
                    ..CardTags::for_showroom(e, &app.pref_lang())
                };
                if card_tag_row_with_link(ui, &tags, &s(e, "release_number"), |ui| {
                    app.missing_chip(ui, &lid, true);
                    src_zone_chip(ui, e);
                    // Bottom-to-top review chip (ruling
                    // 2026-12-12): referenced versions, the
                    // source index's own mark, the deck's
                    // own mark. The wall 缺译 mark rides
                    // the merged tags now.
                    app.paint_deck_review_chip(ui, e, &cover);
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
                }) {
                    app.open_release_history(&lid);
                }
            },
        );
        // While this card belongs to an armed deck drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid))
            || matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid))
        {
            paint_armed_wash(ui, cover_rect);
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
        if self.showroom.zone == "library" && self.showroom.deck_press.is_none() {
            if let Some((origin, now)) = press_hit(ui, cover_rect) {
                let order: Vec<String> =
                    self.local_showroom.iter().map(|x| s(x, "id")).collect();
                let ids = dragged_set(&self.showroom.targets(), &order, &lid);
                self.showroom.deck_press =
                    Some(DeckPress::new(ids, s(e, "title"), true, origin, cover_rect, now));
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
        // Line B: the library zone arms the order press
        // beside the folder press (the personal-seat list
        // showroom:library, S8) -- one long press, the
        // drop resolves by where the pointer stands: the
        // sidebar tree files, the wall refiles and seats
        // at the seam, across folder sections (the #20
        // caliber, 2026-12-24). The batch is the whole
        // effective selection in seat order, spanning
        // folders included: a cross-group landing
        // refiles every member into the target section
        // in that relative order, so no same-folder
        // prefilter narrows it here.
        if matches!(self.showroom.zone.as_str(), "all" | "library")
            && self.showroom.order_press.is_none()
        {
            if let Some((origin, now)) = press_hit(ui, cover_rect) {
                let (list, order) = if self.showroom.zone == "all" {
                    ("showroom:all".to_string(), self.sr_wall_order())
                } else {
                    (
                        "showroom:library".to_string(),
                        self.order_current("showroom:library"),
                    )
                };
                let ids = dragged_set(&self.showroom.targets(), &order, &lid);
                self.showroom.order_press = Some(DeckOrderPress::new(
                    ids,
                    s(e, "title"),
                    list,
                    origin,
                    cover_rect,
                    now,
                ));
            }
        }
        // An armed order drag owns this card's gesture the
        // same way the home zone's drag does: no open, no
        // select — all_wall's resolve performs the drop.
        let order_armed = matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &lid));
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
        // action uses. The gestures are the
        // standard card's signals (user ruling
        // 2026-12-06 21:42, read in the
        // component — cards.rs std_card_signals).
        let signals = std_card_signals(
            ui,
            cover_rect,
            ui.scope_id().with(("library-local", &lid)),
            egui::Sense::click(),
        );
        // Right-click selects first (line S6).
        if signals.select || signals.response.secondary_clicked() {
            self.page_ref.target.activate_card(
                if self.showroom.zone == "library" {
                    crate::page_ref_state::ListId::showroom_library(
                        &self.library_folder_of(&lid),
                    )
                } else {
                    crate::page_ref_state::ListId::showroom_zone(
                        &self.showroom.zone.clone(),
                    )
                },
                lid.clone(),
            );
        }
        if !selected && signals.response.secondary_clicked() {
            self.showroom
                .select_click(&[], &lid, egui::Modifiers::NONE);
        }
        // The six-ability segment (line S6, base 100):
        // delete is the standing trash funnel (own local
        // deck — a cached copy in 我的库 deletes into
        // the recycle bin, fifth item); copy/cut/paste
        // grey, a deck payload has no clipboard landing.
        // S4's seam segment rides at base 10 in the
        // library zone.
        let mut nodes = vec![
            CardMenuNode::item(0, tr("打开详情")),
            CardMenuNode::item(1, tr("开始演示")),
        ];
        if shortcut {
            nodes.push(CardMenuNode::item(40, tr("历史版本")));
            // The shortcut's six-ability segment: copy
            // pastes as a new deck of this fixed version,
            // cut moves the shortcut itself, delete
            // removes only the shortcut (kind "shortcut").
            nodes.extend(
                six_ability_nodes(
                    100,
                    SixAbility::new(
                        Some(true),
                        Some(true),
                        Some(
                            self.showroom.zone == "library"
                                && self.clip_paste_compatible(
                                    crate::page_ref_state::PasteFace::ShowroomMine,
                                ),
                        ),
                        Some(true),
                    )
                    .delete_label(tr("删除快捷方式")),
                ),
            );
            if self.showroom.zone == "library" {
                nodes.extend(seam_menu_nodes(
                    10,
                    self.clip_paste_compatible(
                        crate::page_ref_state::PasteFace::ShowroomMine,
                    ),
                ));
            }
        } else {
            nodes.extend(six_ability_nodes(
                100,
                SixAbility::new(
                    Some(true),
                    Some(true),
                    // Paste lands only in 我的： in the 全部
                    // zone this same card's paste seat greys
                    // (the dispatch face there is ShowroomOther).
                    Some(
                        self.showroom.zone == "library"
                            && self.clip_paste_compatible(
                                crate::page_ref_state::PasteFace::ShowroomMine,
                            ),
                    ),
                    Some(true),
                ),
            ));
            if self.showroom.zone == "library" {
                nodes.extend(seam_menu_nodes(
                    10,
                    self.clip_paste_compatible(
                        crate::page_ref_state::PasteFace::ShowroomMine,
                    ),
                ));
            }
            if self.org_online() {
                nodes.push(CardMenuNode::item(3, tr("撤回分享")));
            }
            if !s(e,"release_number").is_empty(){
                nodes.push(CardMenuNode::item(40,tr("历史版本")));
                nodes.push(CardMenuNode::item(41,tr("选择封面页面")));
                nodes.push(CardMenuNode::item(42,tr("上传封面图片")));
                nodes.push(CardMenuNode::item(43,tr("恢复默认封面")));
                nodes.push(CardMenuNode::item(44,tr("恢复默认名称")));
            }
        }
        match card_context_menu(&signals.response, 160.0, &nodes) {
            Some(40)=>self.open_release_history(&lid),
            Some(41)=>self.pick_release_cover(e),
            Some(42)=>self.upload_release_cover(&lid),
            Some(43)=>self.save_release_cover(&lid,None,None),
            Some(44)=>{
                let result=self.local.as_ref().map(|l|l.store.lock().unwrap().reset_showroom_title(&lid));
                if let Some(Err(e))=result{self.msg=e}else{self.refresh_local()}
            }
            Some(n @ (10 | 11)) => {
                let folder = self.library_folder_of(&lid);
                let group_ids: Vec<String> = self
                    .local_showroom
                    .iter()
                    .filter(|x| self.library_folder_of(&s(x, "id")) == folder)
                    .map(|x| s(x, "id"))
                    .collect();
                locate_seam_before(
                    &mut self.page_ref.target,
                    crate::page_ref_state::ListId::showroom_library(&folder),
                    &group_ids,
                    &lid,
                );
                clear_wall_selection(
                    ui,
                    &mut self.showroom.selected_card,
                    &mut self.showroom.multi,
                );
                if seam_menu_pick(Some(n), 10) == Some(SeamMenuPick::Paste) {
                    self.clip_paste_internal();
                }
            }
            Some(0) => self.open_showroom_deck(e),
            Some(1) => {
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
            Some(3) => self.withdraw_my_deck_shares(&s(e, "id")),
            Some(n) if n == 100 + SIX_COPY => {
                self.clip_register_selection(false);
            }
            Some(n) if n == 100 + SIX_CUT => {
                self.clip_register_selection(true);
            }
            Some(n) if n == 100 + SIX_PASTE => {
                self.clip_paste_internal();
            }
            Some(n) if n == 100 + SIX_DELETE => self.delete_showroom_card(&lid),
            _ => {}
        }
        if deck_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if signals.open {
            self.open_showroom_deck(e);
        } else if signals.select {
            // Point-card tops seam, site-wide: library
            // cards activate their folder partition, the
            // 全部 wall its whole-wall identity.
            // The shared selection model: in the 全部
            // zone the range reads the merged wall order;
            // in the library zone this group's own order —
            // both narrowed to the presented set while the
            // toolbar search stands (line XW).
            let mods = ui.input(|i| i.modifiers);
            let order = if self.showroom.zone == "all" {
                self.sr_wall_order()
            } else {
                let query = crate::workspace_controls::wall_search_query(
                    &self.showroom.wall_search,
                );
                self.local_showroom
                    .iter()
                    .filter(|x| {
                        crate::workspace_controls::wall_search_hit_lowered(
                            &query,
                            &[
                                x.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                                x.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                            ],
                        )
                    })
                    .map(|x| s(x, "id"))
                    .collect()
            };
            self.showroom.select_click(&order, &lid, mods);
        }
    }
}
