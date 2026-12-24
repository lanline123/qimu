//! 服务器列表墙面：组织墙的文件夹/分组形态与广场卡片。
//!
//! 公共（广场）作为独立区已退役（中转模型收敛，
//! 2026-12-04）：服务器列表条目是组织墙可见集的一源，
//! 本文件的墙面形态（文件夹平铺 / 按文件夹分组）由
//! org_view 在对应侧栏状态下调用，卡片（showroom_
//! plaza_card）是组织墙上服务器条目的卡。

use crate::*;
use super::*;

impl App {
    /// The plaza wall's items (showroom_wall's own folder
    /// filter), shared by the wall render and the
    /// selection display order.
    pub(crate) fn plaza_wall_items(&self) -> Vec<Value> {
        // Dual-state tree (user ruling 2026-12-04): the
        // list narrows on the filter anchor's subtree
        // only — the anchor folder's own items plus every
        // descendant folder's, by the item's own folder
        // assignment (the plaza_folder_of caliber). The
        // plain folder selection filters nothing here any
        // more: it is the tree's locate / drag seat, and
        // the un-narrowed presentations (grouped under
        // 全组织， merged under 全部/部门） read this list
        // whole.
        let items: Vec<Value> = if let Some(anchor) = &self.showroom.folder_anchor {
            let set = self.folder_subtree_set("showroom", anchor);
            self.showroom_live
                .iter()
                .filter(|item| set.contains(&self.plaza_folder_of(&s(item, "id"))))
                .cloned()
                .collect()
        } else {
            self.showroom_live.iter().cloned().collect()
        };
        // One seat list, both presentations (tail line A):
        // the folder form reads the merged wall's manual
        // seats (all_wall_seats) exactly as the merged
        // form does, so an in-wall reorder here and there
        // is the same order -- grouping only partitions
        // it, never re-sorts it.
        apply_manual_seats(items, &self.all_wall_seats)
    }

    /// `plaza_wall_items` narrowed to one derived face
    /// (org slice convergence): the org wall's 全组织
    /// presentation shows the org face only. `None` is
    /// the unnarrowed list (the folder presentation,
    /// where filing is orthogonal to face).
    pub(crate) fn plaza_wall_items_face(&self, face: Option<&str>) -> Vec<Value> {
        let items = self.plaza_wall_items();
        match face {
            None => items,
            Some(f) => items
                .into_iter()
                .filter(|item| Self::org_face_of(item) == f)
                .collect(),
        }
    }

    pub(crate) fn showroom_wall(&mut self, ui: &mut egui::Ui) {
        self.deck_drag_housekeep(ui);
        // Per-frame content rects for the blank-click hit
        // test: showroom_card pushes every card it builds.
        self.showroom.frame_rects.clear();
        self.showroom.order_rects.clear();
        self.inbox_drag_housekeep(ui);
        self.all_order_housekeep(ui);
        // Zone normalisation (org slice convergence,
        // 2026-12-04): the retired zone value plaza (an
        // old QIMU_ZONE, a stale writer) lands on the org
        // zone, its successor. "all" is a live zone again
        // (restored the same day), and "groups" is one
        // since the 2026-12-06 23:52 ruling raised it
        // back to a top-level zone (line VX) — the five
        // standing zones are all / org / library / inbox /
        // groups.
        if !matches!(
            self.showroom.zone.as_str(),
            "all" | "org" | "library" | "inbox" | "groups"
        ) {
            self.showroom.zone = "org".into();
        }
        // One-shot landing correction: a client with no
        // organisation presence at all opens the showroom
        // on its local layer (see ShowroomState::
        // org_landing_done). An explicit org pick later is
        // never overridden — this runs exactly once.
        if !self.showroom.org_landing_done {
            self.showroom.org_landing_done = true;
            if self.showroom.zone == "org" && !self.org_presence() {
                self.showroom.zone = "library".into();
            }
        }
        // No zone-name heading here: content areas never display
        // board/zone names (user ruling 2026-11-24); the sidebar
        // segmented control already says which zone this is.
        // No back link at the head: the home deep-jump's
        // return is the bottom bar's back button, whose
        // Showroom arm takes the jump's landing at the wall
        // root (back convergence, user ruling 2026-12-06
        // 17:50).
        if !self.named_session_active() && self.showroom.zone == "org" {
            ui.label(
                egui::RichText::new(tr("未登录：无法访问服务器，组织内容登录后可见"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(4.0);
        }
        if self.showroom.zone == "all" {
            self.uni_wall(ui);
        } else if self.showroom.zone == "org" {
            self.org_view(ui);
        } else if self.showroom.zone == "library" {
            self.library_view(ui);
        } else if self.showroom.zone == "inbox" {
            self.inbox_view(ui);
        } else if self.showroom.zone == "groups" {
            self.groups_view(ui);
        }
        // The folder-drag float paints after the wall
        // (drag-float batch): painted in the housekeeping
        // at the wall's head, the cards would cover it.
        self.sr_paint_press_floats(ui);
    }

    /// The server-list wall in its folder form (the org
    /// wall's folder-selected and 全组织 presentations).
    /// Folder filtering is by the item's OWN folder
    /// assignment (option (a), 2026-11-25): the sidebar's
    /// "showroom"-scope folders are the plaza's own tree, so
    /// filtering by the source index's folder — a disjoint
    /// id space since sidebar isolation — could only ever
    /// empty the wall. 全部 (None) passes everything;
    /// unassigned items pass only there.
    pub(crate) fn plaza_wall_body(&mut self, ui: &mut egui::Ui) {
        self.plaza_wall_body_face(ui, None);
    }

    /// `plaza_wall_body` over one derived face (the org
    /// wall's 全组织 presentation passes Some("org"); the
    /// folder presentation passes None through
    /// `plaza_wall_body`).
    pub(crate) fn plaza_wall_body_face(&mut self, ui: &mut egui::Ui, face: Option<&str>) {
        // The unified landing's one-shot scroll intent
        // (user ruling 2026-12-05), spent here — the one
        // render every org grouped presentation shares, in
        // the shared idiom: Some(None) returns to the top,
        // Some(Some(id)) scrolls that folder's group header
        // to the top (folder groups always build, empty
        // included, so the header's rect is real).
        let folder_scroll = self.showroom.folder_scroll.take();
        let items = self.showroom_wall_search_filter(self.plaza_wall_items_face(face));
        // The wall groups by folder under the shared group
        // header (user ruling 2026-12-05: every wall's
        // group headers take the #30 form) — in the plain
        // presentation and in the filter state alike (the
        // anchor's subtree sections per folder, #30's
        // filter caliber; the old flat filter wall and the
        // counted heading are gone with the old form).
        // Unfiled items open the wall as a header-less
        // lead group (the sidebar's 未分类 seat, user
        // ruling 2026-12-12). Only a
        // client that knows no folders at all keeps the
        // flat wall.
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt("showroom-plaza")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
                if matches!(folder_scroll, Some(None)) {
                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                }
                let groups = self.plaza_folder_groups(&items);
                let has_folders = groups.iter().any(|(fid, _, _, _, _)| !fid.is_empty());
                // The cross-group drag seat, resolved
                // before the groups render off the
                // previous frame's geometry
                // (order_seat_partitioned): the wall
                // landing crosses folder groups, the
                // source group collapses and the target
                // group opens the placeholder slots, the
                // #20 / #30 caliber (2026-12-24). The
                // same long press that arms the
                // move-to-folder drag arms this order
                // press (the dual-press shape); the drop
                // resolves by where the pointer stands --
                // the sidebar tree files, the wall
                // refiles and seats at the seam, landing
                // on the merged wall's seat list
                // (showroom:org).
                let seat =
                    self.order_seat_partitioned(ui, "showroom:org", "showroom", false);
                let dragged: Vec<String> = self
                    .showroom
                    .order_press
                    .as_ref()
                    .filter(|press| press.list == "showroom:org" && press.gate.armed)
                    .map(|press| press.ids.clone())
                    .unwrap_or_default();
                // The order drag's partitioned geometry:
                // every rendered card's folder partition
                // and rect, every group's block (spanning
                // the wall clip, header top to group
                // foot), the placeholder slots -- stored
                // by the resolve below as the next
                // frame's seat hit test.
                let wall_clip = ui.clip_rect();
                let mut order_cards: Vec<(String, Option<String>, egui::Rect)> =
                    Vec::new();
                let mut order_blocks: Vec<(Option<String>, egui::Rect)> = Vec::new();
                let mut order_placeholders: Vec<egui::Rect> = Vec::new();
                if !has_folders {
                    // No folder this client knows: the one
                    // folder-less group is the whole wall,
                    // still through the partitioned seat.
                    let group_top = ui.cursor().top();
                    let ids: Vec<String> =
                        items.iter().map(|item| s(item, "id")).collect();
                    let geom = self.showroom_cards_partitioned(
                        ui,
                        wall_w,
                        &items,
                        &ids,
                        &None,
                        &seat,
                        &dragged,
                        Self::showroom_plaza_card,
                    );
                    for (id, rect) in geom.cards {
                        order_cards.push((id, None, rect));
                    }
                    order_placeholders.extend(geom.placeholders);
                    if !items.is_empty() {
                        order_blocks.push((
                            None,
                            egui::Rect::from_min_max(
                                egui::pos2(wall_clip.left(), group_top),
                                egui::pos2(wall_clip.right(), ui.cursor().top()),
                            ),
                        ));
                    }
                } else {
                    // The empty folder-less group's landing
                    // (the #20 wall's form): the partition
                    // heads no group for an empty root, so
                    // while a wall drag is armed -- and
                    // only then, the standing wall
                    // unchanged -- the root group heads the
                    // wall as a header-only block the drop
                    // can land on. Never under a filter
                    // anchor: the root stands outside its
                    // subtree, and the wall must not
                    // pretend a landing it would not make
                    // (the filter state lands only on the
                    // groups it presents).
                    if self.showroom.folder_anchor.is_none()
                        && !dragged.is_empty()
                        && !groups.iter().any(|(fid, _, _, _, _)| fid.is_empty())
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
                            Self::showroom_plaza_card,
                        );
                        order_placeholders.extend(geom.placeholders);
                        order_blocks.push((
                            None,
                            egui::Rect::from_min_max(
                                egui::pos2(wall_clip.left(), group_top),
                                egui::pos2(wall_clip.right(), ui.cursor().top()),
                            ),
                        ));
                        ui.add_space(12.0);
                    }
                    for (gi, (fid, name, note, depth, list)) in groups.iter().enumerate() {
                        let folder = if fid.is_empty() {
                            None
                        } else {
                            Some(fid.clone())
                        };
                        // The group's block reads from its
                        // head: the header's top for a
                        // folder group, the lead cards' top
                        // for the folder-less group (its
                        // 14px lead-in belongs to the
                        // previous block's foot).
                        let group_top = if fid.is_empty() {
                            if gi > 0 {
                                ui.add_space(14.0);
                            }
                            ui.cursor().top()
                        } else {
                            let top = ui.cursor().top();
                            let hdr = group_header(ui, name, Some(note.as_str()), *depth, |_| {});
                            if matches!(&folder_scroll, Some(Some(want)) if want == fid) {
                                ui.scroll_to_rect(hdr, Some(egui::Align::TOP));
                            }
                            top
                        };
                        let ids: Vec<String> =
                            list.iter().map(|item| s(item, "id")).collect();
                        let geom = self.showroom_cards_partitioned(
                            ui,
                            wall_w,
                            list,
                            &ids,
                            &folder,
                            &seat,
                            &dragged,
                            Self::showroom_plaza_card,
                        );
                        for (id, rect) in geom.cards {
                            order_cards.push((id, folder.clone(), rect));
                        }
                        order_placeholders.extend(geom.placeholders);
                        order_blocks.push((
                            folder,
                            egui::Rect::from_min_max(
                                egui::pos2(wall_clip.left(), group_top),
                                egui::pos2(wall_clip.right(), ui.cursor().top()),
                            ),
                        ));
                        if !fid.is_empty() {
                            ui.add_space(12.0);
                        }
                    }
                }
                self.order_resolve_partitioned(
                    ui,
                    "showroom:org",
                    order_cards,
                    order_blocks,
                    order_placeholders,
                    seat,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    clear_wall_selection(
                        ui,
                        &mut self.showroom.selected_card,
                        &mut self.showroom.multi,
                    );
                    self.page_ref.target.clear();
                }
            });
    }

    /// Personal removal of one organization deck from
    /// this machine's lists (user ruling 2026-12-15):
    /// shadow only -- the server original and any cached
    /// local copy stand -- with the same undo record the
    /// batch trash funnel writes for a removed server
    /// deck, so Ctrl+Z lifts the shadow and the deck
    /// rejoins at the next refresh. The selection sheds
    /// the id either way; a stale selected id would keep
    /// the bottom bar armed on a card that is gone.
    fn plaza_remove_personal(&mut self, id: &str) {
        self.org_remove_local(id);
        self.hist_record_local(
            crate::page_history::RefOpRecord::RemovedDecks {
                rows: Vec::new(),
                org_ids: vec![id.to_string()],
            },
        );
        self.plaza_shed_selection(id);
        self.msg = "仅从我的列表移除，组织演示仍可用".into();
    }

    fn plaza_shed_selection(&mut self, id: &str) {
        if self.showroom.selected_card.as_deref() == Some(id) {
            self.showroom.selected_card = None;
        }
        self.showroom.multi.retain(|t| t != id);
    }

    pub(crate) fn showroom_plaza_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let id = s(item, "id");
        let title = self.obj_name(item, "title", None);
        let cover = self.showroom_cover(&id);
        let language_tags = CardTags::for_showroom(item, &self.pref_lang());
        let selected = selection_contains(
            &self.showroom.selected_card,
            &self.showroom.multi,
            &id,
        );
        // An unlanded canonical demo paints its cover
        // through the presentation channel; a landed one
        // paints the local cover version.
        let presentation =
            (showroom_is_canon(item) && !self.showroom_is_local(&id)).then(|| id.clone());
        let cover_rect = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            &id,
            presentation.as_deref(),
            selected,
            if item["state"] == "rejected" { CardVariant::Rejected } else { self.card_mine(&s(item, "submitted_by")) },
            self.showroom_cut(&id),
            |app, ui| {
                let intro = s(item, "intro");
                if !intro.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(intro).small().weak()).truncate(),
                    );
                }
                let pages = showroom_card_pages(item);
                // The merged tags (user ruling 2026-12-06
                // 23:08): 页数 and 缺译 ride the tag set;
                // the zone / review / status chips stay the
                // caller's own, after the four.
                let tags = CardTags {
                    pages,
                    ..language_tags
                };
                if card_tag_row_with_link(ui, &tags, &s(item, "release_number"), |ui| {
                    app.missing_chip(ui, &id, true);
                    src_zone_chip(ui, item);
                    app.paint_deck_review_chip(ui, item, &cover);
                    if !app.org_online() && !app.showroom_is_local(&id) {
                        badge(ui, tr("离线不可用"), BadgeTone::Warn);
                    }
                }) {
                    app.open_release_history(&id);
                }
                // No visible button row (style
                // convergence, user ruling 2026-12-07
                // 00:08): the standard card's face is
                // title / tag row / rule / info, exactly
                // the #30 / #20 form — this card's actions
                // live in the cover's context menu below,
                // beside the double-click open and the
                // bottom bar's deck actions.
        });
        // While this card belongs to an armed deck drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
        {
            paint_armed_wash(ui, cover_rect);
        }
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
        // The card's actions + move-to-folder (option (a)
        // intake) share one right-click menu on the cover —
        // the same response that takes the card's
        // click/double-click, and the same context-menu
        // form the sidebar folder rows use. The assignment
        // is local state, so the menu is offered offline
        // and on cache-backfilled cards too. Picks are
        // captured and applied after the menu closes (the
        // folder_tree discipline). The action set is the
        // one the retired visible button row carried
        // (style convergence, user ruling 2026-12-07
        // 00:08 — the actions move, the button row does
        // not stay).
        // Right-click selects first (line S6) and tops
        // the seam with this card (the library local
        // card's caliber): activation is unconditional
        // so a right-click on an already-selected card
        // still heals a lit seam; the selection itself
        // only resets when the card was unselected.
        if response.secondary_clicked() {
            self.page_ref.target.activate_card(
                crate::page_ref_state::ListId::showroom_zone(
                    &self.showroom.zone.clone(),
                ),
                id.clone(),
            );
            if !selected {
                self.showroom.select_click(&[], &id, egui::Modifiers::NONE);
            }
        }
        let mut menu_action: Option<&'static str> = None;
        let mut move_pick: Option<String> = None;
        // The menu as data (line WS): the same gated item
        // set, the folder submenu's rows built with their
        // targets alongside (pick id 100 + row index).
        let mut nodes: Vec<CardMenuNode> = Vec::new();
        nodes.push(CardMenuNode::item(0, tr("打开详情")));
        nodes.push(CardMenuNode::item(1, tr("开始演示")));
        if self.org_online()
            && !self
                .library_refs
                .iter()
                .any(|entry| entry["item_id"] == item["id"])
        {
            nodes.push(CardMenuNode::item(2, tr("收藏到我的库（跟随来源）")));
        }
        if self.org_online() {
            let label = if self.showroom_is_local(&id) {
                tr("已在本地库")
            } else {
                tr("保存独立本地副本")
            };
            nodes.push(CardMenuNode::item(3, label));
        }
        // The six-ability segment (line S6, base 200).
        // Delete splits on permission (fifth item,
        // 2026-12-15, refined): an organisation
        // publication, once approved, belongs to the
        // admin of its level and above — only that
        // admin deletes as 下架 (grey offline, the
        // takedown needs the server; employees' cached
        // copies are unaffected). The publisher has no
        // takedown right over the approved copy, and
        // everyone else deletes as 从列表移除 (local
        // shadow only, a cached copy unaffected). The
        // verdict is the ONE shared resolution
        // (`can_takedown_showroom_item`, mirroring core).
        // The two landings stay separate on this card: a
        // takedown holder also gets the personal-removal
        // row (6) and the takedown row arms a confirmation
        // before the server door; everyone else's delete
        // is the personal removal directly. Neither rides
        // the batch trash funnel -- that funnel would trash
        // a landed local copy instead of shadowing the
        // organization row -- so the personal removal
        // records its own undo history (plaza_remove_personal).
        let can_takedown = self.can_takedown_showroom_item(item);
        if can_takedown {
            nodes.push(CardMenuNode::item(6, tr("仅从我的列表移除")));
        }
        nodes.extend(six_ability_nodes(
            200,
            SixAbility::new(
                Some(true),
                Some(true),
                Some(false),
                Some(!can_takedown || self.org_online()),
            )
            .delete_label(if can_takedown {
                tr("下架")
            } else {
                tr("从列表移除")
            }),
        ));
        if self.org_online()
            && self
                .user
                .as_ref()
                .is_some_and(|u| s(u, "id") == s(item, "submitted_by_id"))
        {
            nodes.push(CardMenuNode::item(5, tr("撤回分享")));
        }
        nodes.push(CardMenuNode::Separator);
        let cur = self.plaza_folder_of(&id);
        let options = self.plaza_folder_options();
        let mut folder_targets: Vec<String> = vec![String::new()];
        let mut folder_labels = vec!["无文件夹（仅在「全部」显示）".to_string()];
        for (fid, name, depth) in &options {
            folder_targets.push(fid.clone());
            folder_labels.push(format!("{}{name}", "　".repeat(*depth)));
        }
        let mut folder_nodes: Vec<CardMenuNode> = Vec::new();
        for (row, label) in folder_labels.iter().enumerate() {
            if row == 1 {
                folder_nodes.push(CardMenuNode::Separator);
            }
            folder_nodes.push(CardMenuNode::choice(
                usize::MAX - row, label, cur == folder_targets[row], false,
            ));
        }
        nodes.push(CardMenuNode::submenu("移动到文件夹", folder_nodes));
        match card_context_menu(&response, 160.0, &nodes) {
            Some(0) => menu_action = Some("open"),
            Some(1) => menu_action = Some("present"),
            Some(2) => menu_action = Some("pull"),
            Some(3) => menu_action = Some("land"),
            Some(n) if n == 200 + SIX_COPY => {
                self.clip_register_selection(false);
            }
            Some(n) if n == 200 + SIX_CUT => {
                self.clip_register_selection(true);
            }
            Some(n) if n == 200 + SIX_DELETE => menu_action = Some("trash"),
            Some(5) => menu_action = Some("withdraw"),
            Some(6) => self.plaza_remove_personal(&id),
            Some(n) if usize::MAX - n < folder_targets.len() => {
                move_pick = Some(folder_targets[usize::MAX - n].clone());
            }
            _ => {}
        }
        if let Some(target) = move_pick {
            self.set_plaza_item_folder(&id, &target);
        }
        match menu_action {
            Some("open") => self.open_showroom_deck(item),
            Some("present") => {
                // The deck frame stays as the return
                // context; presenting tries the hosted
                // show, then DeckCraft, and the built-in
                // presenter is the fallback when neither
                // engine could start it.
                self.open_showroom_deck(item);
                if !self.present_via_deckcraft(&id, &title, DcMode::Play, 0) {
                    self.start_present_from_deck(ui);
                }
            }
            Some("pull") => self.open_pull_dialog(item, None),
            Some("land") => {
                if self.showroom_is_local(&id) {
                    self.say("该演示已在本地库");
                } else {
                    self.land_presentation(item);
                }
            }
            Some("trash") if !can_takedown => {
                self.plaza_remove_personal(&id);
            }
            Some("trash") => {
                let key = egui::Id::new(("confirm-org-takedown", &id));
                ui.data_mut(|d| d.insert_temp(key, true));
            }
            Some("withdraw") => {
                self.withdraw_my_deck_shares(&id);
            }
            _ => {}
        }
        let down_key = egui::Id::new(("confirm-org-takedown", &id));
        if ui.data_mut(|d| d.get_temp::<bool>(down_key)).unwrap_or(false) {
            let text = format!("下架「{}」后，组织成员将无法继续从列表打开。已有的本地副本不会删除。", s(item,"title"));
            let outcome = crate::modal_kit::confirm(ui.ctx(), down_key,
                crate::modal_kit::ConfirmSpec::danger("下架此组织演示？",&text,"确认下架"));
            if !matches!(outcome, crate::modal_kit::ConfirmOutcome::Pending) {
                ui.data_mut(|d| d.remove::<bool>(down_key));
                if can_takedown && matches!(outcome, crate::modal_kit::ConfirmOutcome::Confirmed) {
                    match self.call("POST", &format!("/v1/showroom/{id}/takedown"), Some(json!({}))) {
                        Ok(_) => { self.org_drop_from_lists(&id); self.plaza_shed_selection(&id); self.msg = "组织演示已下架".into(); }
                        Err(e) => self.msg = format!("下架失败：{e}"),
                    }
                }
            }
        }
        // Move-to-folder drag (user ruling 2026-12-02): a
        // fresh primary press on the cover starts the shared
        // long-press watch; showroom_wall's housekeeping arms
        // it and the sidebar's showroom tree consumes the
        // drop — the same plaza assignment the menu above
        // applies, so drag and menu can never disagree. The
        // org wall's merged mode arms the order drag instead
        // (its cards reorder in place); every other org mode
        // has the folder tree beside the wall and arms this
        // one. The dragged set is the wall's effective
        // selection when this card belongs to it, this card
        // alone otherwise (the content wall's CardDrag rule).
        if self.showroom.zone == "org" && !self.org_order_mode() && self.showroom.deck_press.is_none() {
            if let Some((origin, now)) = press_hit(ui, cover_rect) {
                let ids = dragged_set(&self.showroom.targets(), &self.sr_wall_order(), &id);
                self.showroom.deck_press =
                    Some(DeckPress::new(ids, title.clone(), false, origin, cover_rect, now));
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
        // mode's press feeds does not serve this mode. The
        // dragged set is the wall's effective selection when
        // this card belongs to it, this card alone otherwise
        // (the content wall's CardDrag rule, read in the
        // merged wall's selection space).
        // Tail line A: the org wall's folder form arms the
        // order press beside the move-to-folder press (the
        // dual-press shape), so its cards reorder in-wall
        // as the merged form's do; the merged forms keep
        // their lists (showroom:org / showroom:all).
        if (self.wall_order_mode() || self.showroom.zone == "org")
            && self.showroom.order_press.is_none()
        {
            if let Some((origin, now)) = press_hit(ui, cover_rect) {
                let ids = dragged_set(&self.showroom.targets(), &self.sr_wall_order(), &id);
                let list = if self.showroom.zone == "all" {
                    "showroom:all"
                } else {
                    "showroom:org"
                };
                self.showroom.order_press = Some(DeckOrderPress::new(
                    ids,
                    title.clone(),
                    list.to_string(),
                    origin,
                    cover_rect,
                    now,
                ));
            }
        }
        // An armed order drag owns this card's gesture the
        // same way the home zone's drag does: no open, no
        // select — all_wall's resolve performs the drop.
        let order_armed = matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id));
        let deck_armed = matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx())
                .is_some_and(|p| !p.library && p.ids.iter().any(|t| t == &id))
            || order_armed;
        // The standard card's gesture signals (user
        // ruling 2026-12-06 21:42), classified in the
        // component (cards.rs CardSignals) off the cover
        // response this card already holds.
        // Q7: the cover interact is this card's Tab seat;
        // the shared ring makes its focus visible.
        paint_focus_ring(ui, &response, CARD_RADIUS as f32);
        let signals = CardSignals::classify(response);
        if deck_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if signals.open
            && (self.org_online() || self.showroom_is_local(&id))
        {
            self.open_showroom_deck(item);
        } else if signals.select {
            // Point-card tops seam, site-wide.
            self.page_ref.target.activate_card(
                crate::page_ref_state::ListId::showroom_zone(
                    &self.showroom.zone.clone(),
                ),
                id.clone(),
            );
            // The shared selection model (the content
            // wall's semantics): plain = fresh single,
            // Ctrl/⌘ toggles, Shift ranges.
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }
}
