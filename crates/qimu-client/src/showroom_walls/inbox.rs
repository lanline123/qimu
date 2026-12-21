//! 收件墙：收件视图与分享卡片。

use crate::*;
use super::*;

impl App {
    pub(crate) fn inbox_view(&mut self, ui: &mut egui::Ui) {
        let items = self.showroom_wall_search_filter(self.inbox_wall_items());
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt("showroom-inbox")
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
                // Pending LAN shares （待保存） sit above the
                // server-share wall (lan_share.rs).
                self.lan_pending_section(ui);
                self.showroom_cards(ui, wall_w, &items, |app, ui, item, width| {
                    let id = s(item, "item_id");
                    card_with_order_rect(app, ui, item, width, id, |app, ui, item, width| {
                        app.showroom_shared_card(ui, item, width)
                    });
                });
                // The order drag's resolve (line B): the
                // personal-seat list showroom:inbox.
                let rects = self.showroom.order_rects.clone();
                self.order_resolve_flat(ui, "showroom:inbox", &rects);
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

    pub(crate) fn showroom_shared_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let title = self.obj_name(item, "title", None);
        let id = s(item, "item_id");
        let cover = self.showroom_cover(&id);
        let cover_fb = self.showroom_cover_fell_back(&id);
        let saved = self.share_in_library(item);
        // The offline state (T3 ruling), computed once
        // for the body closure and the context menu below.
        let offline = item["item_kind"] == "showroom"
            && !self.org_online()
            && !self.showroom_is_local(&id);
        // An unlanded canonical demo paints its cover
        // through the presentation channel; a landed one
        // paints the local cover version.
        let presentation = (item["item_kind"] == "showroom"
            && !self.showroom_is_local(&id)
            && self
                .find_showroom_item(&id)
                .is_some_and(|it| showroom_is_canon(&it)))
        .then(|| id.clone());
        let cover_response = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            &id,
            presentation.as_deref(),
            selection_contains(
                &self.showroom.selected_card,
                &self.showroom.multi,
                &id,
            ),
            CardVariant::Normal,
            self.showroom_cut(&id),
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
                let pages = showroom_card_pages(item);
                // The merged tags (user ruling 2026-12-06
                // 23:08): 页数 and 缺译 ride the tag set;
                // the zone / review / status chips stay the
                // caller's own, after the four.
                let tags = CardTags {
                    pages: pages.filter(|n| *n > 0),
                    missing: cover_fb && !cover.is_empty(),
                    ..Default::default()
                };
                card_tag_row(ui, &tags, |ui| {
                    app.missing_chip(ui, &id, true);
                    src_zone_chip(ui, item);
                    // Bottom-to-top review chip (ruling
                    // 2026-12-12): referenced versions, the
                    // source index's own mark, the deck's
                    // own mark.
                    let mut deck_item = item.clone();
                    if s(&deck_item, "id").is_empty() {
                        deck_item["id"] = json!(id.clone());
                    }
                    app.paint_deck_review_chip(ui, &deck_item, &cover);
                    if offline {
                        // Offline with no complete local bundle
                        // (T3 ruling): a status chip instead of
                        // the action row. Non-showroom shares
                        // keep their save action — the bundle
                        // test only speaks for showroom decks.
                        chip(
                            ui,
                            tr("离线不可用"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    } else if saved {
                        chip(
                            ui,
                            tr("已在我的库"),
                            palette_color(CHIP_GRAY_FG),
                            CHIP_GRAY_BG,
                        );
                    }
                    // Inbox password gate (tail D): a
                    // locked share says so on its face.
                    if app.share_locked(item) {
                        chip(
                            ui,
                            tr("需分享密码"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    }
                });
                // No visible button row (style
                // convergence, user ruling 2026-12-07
                // 00:08): the standard card's face is
                // title / tag row / rule / info, exactly
                // the #30 / #20 form — this card's actions
                // live in the cover's context menu below,
                // beside the double-click open.
            },
        );
        // While this card belongs to an armed inbox drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
        {
            paint_armed_wash(ui, cover_response);
        }
        // Move-to-folder drag: a fresh primary press on the
        // cover starts the shared long-press watch;
        // showroom_wall's housekeeping arms it and the
        // sidebar's inbox tree consumes the drop into the
        // inbox assignment map. Only the inbox zone arms one
        // — the org wall renders this same card with no inbox
        // folder tree beside it.
        // The dragged set is the wall's effective selection
        // when this card belongs to it, this card alone
        // otherwise (the content wall's CardDrag rule).
        if self.showroom.zone == "inbox" && self.showroom.inbox_press.is_none() {
            if let Some((origin, now)) = press_hit(ui, cover_response) {
                let ids = dragged_set(&self.showroom.targets(), &self.sr_wall_order(), &id);
                self.showroom.inbox_press =
                    Some(InboxPress::new(ids, title.clone(), origin, cover_response, now));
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
        // Line B: every wall this card stands on arms the
        // order press, each on its own list -- the inbox
        // zone beside its folder press (showroom:inbox),
        // the groups zone and the org tree's group filter
        // on that group's personal seats
        // (showroom:groups:{gid}, the group zone's own
        // list), the merged walls on theirs. One long
        // press; where a folder press stands beside it,
        // the drop resolves by where the pointer stands.
        let order_list: Option<String> = match self.showroom.zone.as_str() {
            "inbox" => Some("showroom:inbox".to_string()),
            "groups" => self
                .active_showroom_group()
                .map(|space| format!("showroom:groups:{}", s(&space["group"], "id"))),
            "org" => match &self.showroom.org_tree_sel {
                Some(OrgTreeSel::Group(gid)) => Some(format!("showroom:groups:{gid}")),
                _ if self.wall_order_mode() => Some("showroom:org".to_string()),
                _ => None,
            },
            "all" => Some("showroom:all".to_string()),
            _ => None,
        };
        if let Some(list) = order_list {
            if self.showroom.order_press.is_none() {
                if let Some((origin, now)) = press_hit(ui, cover_response) {
                    let ids =
                        dragged_set(&self.showroom.targets(), &self.sr_wall_order(), &id);
                    self.showroom.order_press = Some(DeckOrderPress::new(
                        ids,
                        title.clone(),
                        list,
                        origin,
                        cover_response,
                        now,
                    ));
                }
            }
        }
        // An armed order drag owns this card's gesture the
        // same way the home zone's drag does: no open, no
        // select — all_wall's resolve performs the drop.
        let order_armed = matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id));
        let inbox_armed = matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || egui::DragAndDrop::payload::<InboxFolderDrag>(ui.ctx())
                .is_some_and(|p| p.ids.iter().any(|t| t == &id))
            || order_armed;
        // The standard card's gesture signals (user
        // ruling 2026-12-06 21:42, read in the component
        // — cards.rs std_card_signals).
        let signals = std_card_signals(
            ui,
            cover_response,
            ui.scope_id().with(("share", s(item, "id"))),
            egui::Sense::click(),
        );
        // The card's actions in the cover's context menu
        // (the set the retired visible button row carried
        // — style convergence, user ruling 2026-12-07
        // 00:08), gated exactly as the buttons were; the
        // offline state keeps no menu actions, as it kept
        // no buttons.
        if !offline {
            let kind = s(item, "item_kind");
            let mut nodes: Vec<CardMenuNode> = Vec::new();
            if kind == "showroom"
                || ((kind == "unit" || kind == "index") && self.org_online())
            {
                nodes.push(CardMenuNode::item(0, tr("打开详情")));
            }
            if item["item_kind"] == "product" && self.org_online() {
                nodes.push(CardMenuNode::item(1, tr("打开详情")));
            }
            if !saved && self.org_online() {
                nodes.push(CardMenuNode::item(2, tr("保存到我的库")));
            }
            // Server snapshot (share architecture,
            // 2026-12-15): the corresponding version's
            // package as it stands on the server — saves
            // into my own library even while the sharer
            // is offline or the source is gone.
            if item["has_snapshot"] == true && self.org_online() {
                nodes.push(CardMenuNode::item(3, tr("保存快照到我的库")));
            }
            // The six-ability segment (line S6, base
            // 100). Two record shapes share this card:
            // a group PUBLICATION row (scope `group:<id>`,
            // no share sender — the group zone and the
            // org tree's group node) deletes under the
            // organization model (下架 for the group
            // owner / covering admin, 从列表移除 for a
            // member, through the one resolver); a share
            // RECORD deletes under the share model
            // (final, 2026-12-15): the sender withdraws
            // their own share and the group owner /
            // covering admin / super withdraws a group
            // share — 撤回分享 (uncached recipients can
            // no longer receive it, cached copies stand,
            // updates stop); the receiver deletes the
            // record — 删除记录, no further updates,
            // through the one resolver (S7). A
            // multi-selection deletes records (dismiss),
            // never a mixed withdraw. Both verdicts are
            // the shared resolutions in org_copy.rs.
            let group_publication = s(item, "scope").starts_with("group:")
                && s(item, "from_user").is_empty();
            let effective = self.showroom.targets();
            let single = !effective.iter().any(|t| t == &id)
                || effective.len() == 1;
            let can_takedown =
                group_publication && self.can_takedown_showroom_item(item);
            let can_withdraw = !group_publication
                && single
                && self.can_withdraw_share_item(item);
            nodes.extend(six_ability_nodes(
                100,
                SixAbility::new(
                    // 非演示分享按种类登记载荷（尾巴线 B：
                    // module_index→索引、product→产品卡，
                    // 见 clipboard_dispatch 共享分类）。
                    Some(Self::clip_share_kind_mappable(&kind)),
                    Some(Self::clip_share_kind_mappable(&kind)),
                    Some(false),
                    Some(if group_publication {
                        !can_takedown || self.org_online()
                    } else {
                        self.org_online()
                    }),
                )
                .delete_label(if group_publication {
                    if can_takedown {
                        tr("下架")
                    } else {
                        tr("从列表移除")
                    }
                } else if can_withdraw {
                    tr("撤回分享")
                } else {
                    tr("删除记录")
                }),
            ));
            // Right-click selects first (line S6).
            let is_selected = selection_contains(
                &self.showroom.selected_card,
                &self.showroom.multi,
                &id,
            );
            if signals.response.secondary_clicked() {
                // Activation unconditional (library local
                // card caliber): a right-click on an
                // already-selected card still tops a lit
                // seam; selection resets only when the
                // card was unselected.
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::showroom_zone(
                        &self.showroom.zone.clone(),
                    ),
                    id.clone(),
                );
                if !is_selected {
                    self.showroom
                        .select_click(&[], &id, egui::Modifiers::NONE);
                }
            }
            match card_context_menu(&signals.response, 160.0, &nodes) {
                // Password gate (tail D): open / save /
                // snapshot on a locked share ask for the
                // password first; the unlock landing
                // replays the gesture.
                Some(0) | Some(1) if self.share_locked(item) => {
                    self.open_share_unlock(
                        item,
                        crate::share_dialogs::ShareUnlockAction::Open,
                    );
                }
                Some(0) => self.open_shared_ref(&kind, &id, &title),
                Some(1) => self.open_shared_product(&id),
                Some(2) if self.share_locked(item) => {
                    self.open_share_unlock(
                        item,
                        crate::share_dialogs::ShareUnlockAction::Save,
                    );
                }
                Some(2) => {
                    let sid = s(item, "id");
                    self.open_pull_dialog(item, Some(sid));
                }
                Some(3) if self.share_locked(item) => {
                    self.open_share_unlock(
                        item,
                        crate::share_dialogs::ShareUnlockAction::Snapshot,
                    );
                }
                Some(3) => {
                    let sid = s(item, "id");
                    self.claim_share_snapshot(&sid, &title);
                }
                Some(n) if n == 100 + SIX_COPY => {
                    self.clip_register_selection(false);
                }
                Some(n) if n == 100 + SIX_CUT => {
                    self.clip_register_selection(true);
                }
                Some(n) if n == 100 + SIX_DELETE => {
                    if can_withdraw {
                        let sid = s(item, "id");
                        self.withdraw_share_record(&sid);
                    } else {
                        self.delete_showroom_card(&id);
                    }
                }
                _ => {}
            }
        }
        if inbox_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if signals.open && self.share_locked(item) {
            self.open_share_unlock(
                item,
                crate::share_dialogs::ShareUnlockAction::Open,
            );
        } else if signals.open && self.share_ref_openable(item, &id) {
            let kind = s(item, "item_kind");
            self.open_shared_ref(&kind, &id, &title);
        } else if signals.open
            && item["item_kind"] == "product"
            && self.org_online()
        {
            self.open_shared_product(&id);
        } else if signals.select {
            // Point-card tops seam, site-wide.
            self.page_ref.target.activate_card(
                crate::page_ref_state::ListId::showroom_zone(
                    &self.showroom.zone.clone(),
                ),
                id.clone(),
            );
            // The shared selection model: this card had no
            // click selection at all — a plain click now
            // selects like every other wall (the deck bar's
            // count and views read the same fields).
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }

    /// Whether a share record presents canonical content
    /// (legacy-format retirement): the share walls show
    /// canonical shares only. A module-index / module-
    /// version / product / LAN share is canonical by
    /// construction; a showroom share is canonical when
    /// the record itself carries the canonical anchor
    /// (group-bucket rows) or the item it references
    /// resolves — live, pending, local, or group space —
    /// to a canon-anchored demo. Legacy unit / index
    /// shares, and showroom shares whose demo no longer
    /// resolves (delisted or legacy), do not present.
    pub(crate) fn share_is_canon(&self, item: &Value) -> bool {
        match s(item, "item_kind").as_str() {
            "module_index" | "module_version" | "product" | "lan" => true,
            "showroom" => {
                if showroom_is_canon(item) {
                    return true;
                }
                let id = s(item, "item_id");
                self.find_showroom_item(&id)
                    .or_else(|| self.group_space_item(&id))
                    .is_some_and(|it| showroom_is_canon(&it))
            }
            _ => false,
        }
    }

    /// Inbox shares not yet saved into my library — the
    /// prototype's unsavedInbox count behind 待保存 · N.
    /// Counts the presented (canonical) shares only, the
    /// wall's own set.
    pub(crate) fn inbox_unsaved_count(&self) -> usize {
        self.inbox
            .iter()
            .filter(|item| self.share_is_canon(item))
            .filter(|item| !self.share_in_library(item))
            .count()
    }

    /// The inbox wall's items (inbox_view's own source
    /// filter, plus the 待保存 unsaved-only filter when the
    /// sidebar toggle is on, plus the inbox folder filter:
    /// with an inbox folder selected, only the shares filed
    /// into it show — the client-side inbox assignment map,
    /// honored exactly as the plaza wall honors its own
    /// (move-to-folder, user ruling 2026-12-02); no selection
    /// passes everything, exactly as before), shared by the
    /// wall render and the selection display order.
    pub(crate) fn inbox_wall_items(&self) -> Vec<Value> {
        // Dual-state tree (user ruling 2026-12-04): the
        // folder test narrows on the inbox tree's filter
        // anchor's subtree only; the plain folder
        // selection filters nothing (it is the tree's
        // locate / drag seat).
        let anchor_set = self
            .showroom
            .inbox_anchor
            .as_ref()
            .map(|a| self.folder_subtree_set("inbox", a));
        // The share wall's personal seat order (line
        // S8) and the list-removal shadow (fifth item:
        // a share removed from this list stays removed
        // across refreshes; a cached copy is untouched).
        let seated = self.apply_personal_seats(
            "showroom:inbox",
            self.inbox.clone(),
            |item| s(item, "item_id"),
        );
        seated
            .iter()
            .filter(|item| !self.org_shadowed.contains(&s(item, "id")))
            .filter(|item| self.share_is_canon(item))
            .filter(|item| Self::share_matches_source(item, self.showroom.share_source))
            .filter(|item| !self.showroom.inbox_unsaved_only || !self.share_in_library(item))
            .filter(|item| match &anchor_set {
                None => true,
                Some(set) => set.contains(&self.inbox_folder_of(&s(item, "item_id"))),
            })
            .cloned()
            .collect()
    }
}
