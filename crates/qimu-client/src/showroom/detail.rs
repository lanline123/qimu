//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(crate) fn showroom_detail_toolbar(&mut self, ui: &mut egui::Ui) {
        // The normal slot covers the deck frame beneath it
        // (view slots phase 4): while #216 is up, the detail
        // toolbar belongs to the view, not to the deck.
        if self.normal_here() {
            return;
        }
        let (item, reorder_changed, saved_copy, view_lang) =
            match self.showroom.stack.top() {
                SrFrame::Deck(st) => (
                    st.item.clone(),
                    deck_reorder_changed(st),
                    st.saved_copy.clone(),
                    st.view_lang.clone(),
                ),
                SrFrame::Wall | SrFrame::History(_) => return,
            };
        let switched = view_lang.is_some();
        let item_id = s(&item, "id");
        let in_library = self
            .library_refs
            .iter()
            .any(|e| s(e, "item_kind") == "showroom" && s(e, "item_id") == item_id);
        let from_org = self.org_online()
            && !item_id.contains('@')
            && !item_id.is_empty()
            && !self
                .local_showroom
                .iter()
                .any(|item| s(item, "id") == item_id);
        // 整份语言切换：本页的语言座位是顶部工具栏的
        // 标准 Swap 座位（详情模式，用户 2026-12-04 乙案）——
        // 此处原自有槽位已撤除，切换与晋升都由座位接管
        // （index_controls 的 index_toolbar）。
        if self.tool_slot(
            ui,
            from_org && !in_library && !switched,
            false,
            "保存到我的库",
            ChromeIcon::Download,
        ) {
            self.save_showroom_to_library(&item);
        }
        // Canonical presentation operations (line VZ, VG
        // items 11/12): a deck can be copied into a new
        // local presentation (its entry sequence copied by
        // reference on the canonical object), and an
        // organization deck can be LANDED into the local
        // library (VP's member-side channel + core's
        // single-transaction landing) — the landed copy is
        // local stock, edited and re-published from here;
        // the source is never written back. A legacy item
        // carries no canonical object: the produce channel
        // refuses it honestly at click time.
        let local_deck = self.showroom_is_local(&item_id);
        if !local_deck {
            if self.tool_slot(
                ui,
                !switched && from_org,
                false,
                "落地到本地库",
                ChromeIcon::Download,
            ) {
                self.land_presentation(&item);
            }
        }
        if self.tool_slot(
            ui,
            !switched && (local_deck || self.org_online()),
            false,
            "复制为新演示",
            ChromeIcon::CopyPpt,
        ) {
            self.copy_presentation(&item);
        }
        if reorder_changed {
            if self.tool_slot(
                ui,
                !switched,
                false,
                "另存为我的演示",
                ChromeIcon::CopyPpt,
            ) {
                if let SrFrame::Deck(mut deck) =
                    self.showroom.stack.replace_top(SrFrame::Wall)
                {
                    self.save_reordered_copy(&mut deck);
                    self.showroom.stack.replace_top(SrFrame::Deck(deck));
                }
            }
            if self.tool_slot(ui, true, false, "恢复排序", ChromeIcon::History) {
                if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                    st.reorder = None;
                    st.selected_page = None;
                    st.page_press = None;
                    st.page_drag = None;
                }
            }
        }
        if saved_copy.is_some()
            && self.tool_slot(ui, true, false, "查看我的副本", ChromeIcon::FolderOpen)
        {
            if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                st.jump_to = saved_copy;
            }
        }
    }

    /// Whole-deck page view inside the showroom: every page of the deck
    /// in entry order; clicking a page opens the large preview.
    pub(crate) fn showroom_deck(&mut self, ui: &mut egui::Ui, st: &mut DeckState) {
        let item = st.item.clone();
        let id = s(&item, "id");
        let release = s(&item,"canon_index_id");
        if release.starts_with("release_") {
            let commit=s(&item,"canon_commit_id");
            if self.showroom.missing_release.as_ref().map(|v|&v.0)!=Some(&commit) {
                if let Some(local)=&self.local {
                    let store=local.store.lock().unwrap();
                    self.showroom.missing_release=Some((commit.clone(),store.missing_release_entries(&release).unwrap_or_default()));
                }
            }
            let mut refresh=item["refresh_release"]==true;
            if let Some((_,missing))=self.showroom.missing_release.clone(){
                for (pos,mid,name,restore) in missing{
                    egui::Frame::group(ui.style()).show(ui,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.strong(craft_i18n::fmt(tr("{pos} · {name} · 暂无可用版本"),&[("pos",&(pos+1).to_string()),("name",&name)]));
                            if restore && ui.button(tr("恢复模块")).clicked(){self.restore_missing_module(&mid);refresh=true;}
                            if ui.button(tr("替换模块")).clicked(){
                                self.release_replace_open(release.clone(),commit.clone(),pos,mid);
                            }
                            if ui.button(tr("移除引用")).clicked(){
                                if let Some(local)=&self.local{
                                    let store=local.store.lock().unwrap();
                                    match store.repair_release_entry(&release,&commit,pos,&[]){
                                        Ok(next)=>{st.item["canon_commit_id"]=json!(next);refresh=true;}
                                        Err(e)=>self.msg=e,
                                    }
                                }
                            }
                        });
                    });
                }
            }
            if refresh{
                self.showroom.missing_release=None;
                st.item["refresh_release"]=json!(false);
                let lang=st.view_lang.clone().unwrap_or_else(||self.pref_lang());
                if let Some(pres)=self.canon_item_presentation_at(&st.item,&lang){
                    let (pages,titles,_)=canon_presentation_rows(&pres);
                    st.pages=pages;st.titles=titles;
                    st.item["canon_entries"]=json!(pres.resolved_entries());
                }
                self.refresh_local();
                self.reload_release_browser();
            }
        } else if let Ok(refs) = self.reference_snapshot() {
            if let Some((_, modules)) = refs.shows.get(&id) {
                for mid in modules {
                    if let Some(name) = refs.missing.get(mid) {
                        ui.horizontal(|ui| {
                            ui.weak(craft_i18n::fmt(
                                tr("已删除 · {name}　放映时可跳过"),
                                &[("name", name.as_str())]));
                            if refs.restorable.contains(mid) && ui.small_button(tr("恢复模块")).clicked() {
                                self.restore_missing_module(mid);
                                let lang = st.view_lang.clone().unwrap_or_else(|| self.pref_lang());
                                if let Some(pres) = self.canon_item_presentation_at(&item, &lang) {
                                    let (pages, titles, _) = canon_presentation_rows(&pres);
                                    st.pages = pages;
                                    st.titles = titles;
                                    st.item["canon_entries"] = json!(pres.resolved_entries());
                                }
                            }
                            ui.small(tr("可在来源索引中替换或移除引用后重新发布"));
                        });
                    }
                }
            }
        }
        // No crumb row on this page (prototype parity +
        // top-height unification, user ruling 2026-11-28): the
        // prototype deck detail starts at the title. Return
        // rides the bottom bar's back button and Esc, which
        // route through back_from_showroom_detail — the same
        // two actions the crumb's first segment performed
        // (close the page preview, else pop the frame).
        let mut act: Option<&'static str> = None;
        // Landing state (the cache bundle retired): a deck
        // this library holds is 已在本地库； one it does not
        // hold offers 落地到本地库.
        let held_locally = self.showroom_is_local(&s(&item, "id"));
        // The save-to-library action lives in the top toolbar. This
        // header keeps only the landing state.
        // No extra space above the title row (user ruling
        // 2026-11-30): the A segment is the body frame's top
        // margin alone — 20, the prototype's value. The former
        // unconditional add_space(12) here composed to 37 with
        // its dragged-along item_spacing.
        // The title row is the std_title (cards.rs, user
        // ruling 2026-12-01): the cache cluster below is this
        // page's own right-side element, filled through the
        // component's right closure.
        // 整份语言切换: the landing button greys out in
        // the switched view, but the title's rename stays
        // open
        // (names-by-language, user ruling 2026-12-04): a
        // rename made while switched writes only the
        // switched language's name slot, carried through
        // the std_title channel as the edit's lang stamp.
        let rename = StdTitleRename::Deck;
        let switched = st.view_lang.is_some();
        // The deck's own mark and its source index's mark
        // ride the title row beside the name (ruling
        // 2026-12-12: in the original tag position, never
        // a row of its own; version marks ride their
        // segments in the page wall below), read live so
        // the toolbar toggle lands in the same frame.
        let title_chip = self.propagated_review_source(
            &[],
            &s(&item, "canon_index_id"),
            &s(&item, "id"),
            "",
        );
        let release_item = st.item.clone();
        // A version-number click never opens the history
        // from inside this render: the frame is out of the
        // stack, and deck_reorder_changed(st) may be dirty
        // — the click is recorded as the frame's
        // history_request and the dispatcher, frame back
        // on the stack, prompts to discard the reorder or
        // opens the history directly.
        let mut history_click: Option<String> = None;
        self.std_title_chan_chip(
            ui,
            &mut st.item,
            rename,
            st.view_lang.clone(),
            title_chip,
            |app, ui| {
            if s(&release_item, "id").contains('@') {
                ui.small(tr("历史版本 · 改名将修改原演示"))
                    .on_hover_text(tr(
                        "快捷方式与历史版本共用原演示的名称",
                    ));
            }
            if let Some(show) = app.release_button(ui, &release_item) {
                history_click = Some(show);
            }
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(!switched, |ui| {
                if held_locally {
                    if q_primary_button(ui, "已在本地库").clicked() {
                        act = Some("held");
                    }
                } else if btn_default(ui, "落地到本地库").clicked() {
                    act = Some("land");
                }
            });
            // No view-page switch or page count on this
            // title row (user order 2026-11-30): the
            // segmented control （逐页缩略图 / 普通视图 /
            // 讲稿） and the N 页 label that rode the
            // right end are removed — view switching is
            // the bottom bar's five views alone, the same
            // removal the #216 title row already took.
            // This page stays the thumbnails page (#211);
            // the dispatcher still opens #216 / #212 over
            // this frame from the page_request the bottom
            // bar records on it.
            // No view/export icon cluster here (user order
            // 2026-11-27, #211 prototype parity): the prototype
            // detail body carries no action buttons — play /
            // reading / presenter / export live in the bottom
            // deck bar, which resolves this frame as its target.
            },
        );
        if history_click.is_some() {
            st.history_request = history_click;
        }
        // No meta line under the title (user ruling
        // 2026-11-28, superseding the 2026-11-25 in-page
        // display of the back-reference line): the prototype
        // deck detail goes from the title straight to the page
        // wall. The source-index data itself is untouched —
        // it still drives the bottom bar's deck info (sdInfo)
        // and the follow/pin state; only this in-body line is
        // gone.
        // No in-body open/export rows (user order 2026-11-27,
        // #211 prototype parity): opening with an external app
        // follows the present-engine setting through the
        // bottom bar's unified open; whole-deck PDF export is
        // the bottom bar's 导出 PDF. (The handout / notes
        // whole-deck PDF forms lost their only entry with this
        // row — see this line's REPORT.)
        match act {
            Some("land") => self.land_presentation(&item),
            Some("held") => self.say("该演示已在本地库"),
            _ => {}
        }
        self.showroom_deck_pages(ui, st, &item);
    }

    pub(crate) fn showroom_deck_pages(&mut self, ui: &mut egui::Ui, st: &mut DeckState, item: &Value) {
        if st.pages.is_empty() {
            // No early return (user ruling 2026-12-15):
            // the empty wall below still seats seam 0,
            // so a paste can land as the first page.
            ui.label(egui::RichText::new("该稿件暂无可查看的页面").color(palette_color(TEXT_WEAK)));
        }
        // The wall renders the working order while a reorder is
        // in progress (deck_display_pages); the pinned order in
        // `st.pages` is never mutated.
        let pages = deck_display_pages(st);
        // No view-switch row above the wall (user ruling
        // 2026-11-28) and none on the title row either
        // (user order 2026-11-30): the view-page segctl and
        // the page count are gone from showroom_deck's
        // title row too — switching is the bottom bar's
        // alone. (The 预览所选页 button and the drag hint
        // label were already removed from this row on
        // 2026-11-27: the preview opens by double-clicking a
        // page card, and the prototype wall carries no hint
        // row.) This body is the thumbnails page alone now
        // (user ruling 2026-11-30): the notes list that used
        // to render here as a second mode is the #212 page.
        // B segment (title row -> first thumbnail row) = 20
        // (user ruling 2026-11-30): the title row and this
        // wall are both direct allocations of the body ui, so
        // the gap composes as item_spacing 5 + this
        // add_space(15), with the trailing item_spacing
        // zeroed below — the user restructured the same 20
        // as 5 + 15 rather than 5 + 10 + 5. This is a
        // deliberate deviation from the prototype's 12 —
        // the user unified both segments around the #211
        // title at 20. (The space was originally added behind
        // a thumbnails-only guard while the notes mode still
        // lived in this body; with the notes list gone to
        // #212 the guard has nothing left to exclude.)
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        // An unlanded canonical demo's tiles paint through
        // the presentation channel at the frame's language
        // (the switch target, else the preference); a
        // landed demo paints its local versions. The
        // flattened page is the tile page's identity
        // position in the pinned sequence — a reorder in
        // flight moves the tile, never its picture (a
        // repeated page resolves to its first occurrence).
        let pres_item = (showroom_is_canon(item)
            && !self.showroom_is_local(&s(item, "id")))
        .then(|| s(item, "id"));
        let pres_lang = st
            .view_lang
            .clone()
            .unwrap_or_else(|| self.pref_lang());
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            .id_salt(item["id"].as_str())
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_max_width(wall_w);
                ui.spacing_mut().item_spacing = egui::Vec2::splat(CARD_GAP);
                let mut open = false;
                // Thumbnails wall + the N4 page drag: card
                // rects are collected while rendering, then
                // the press/drag resolves against them from
                // raw pointer input (the sidebar folder
                // drag's pattern, long-press gate included
                // since the 2026-11-30 convergence ruling).
                // While a drag is armed, card clicks are
                // suppressed: the release belongs to the drop.
                // Thumbnail size (user real-device feedback
                // 2026-11-30: the pages read too small) — the
                // minimum column width goes 212 -> 280, so the
                // wall fits fewer, larger thumbnails per row.
                // The drag ghost uses the wall's computed width
                // and follows automatically.
                let (columns, width) = card_grid(wall_w);
                // An empty deck still seats seam 0 (user
                // ruling 2026-12-15): a strip where the
                // first card would stand.
                let empty_area = if pages.is_empty() {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(wall_w, 28.0),
                        egui::Sense::hover(),
                    );
                    Some(rect)
                } else {
                    None
                };
                let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                for (row_index, row) in pages.chunks(columns).enumerate() {
                    ui.horizontal_top(|ui| {
                        for (column, page) in row.iter().enumerate() {
                            let index = row_index * columns + column;
                            ui.vertical(|ui| {
                                // 整份语言切换 (line C): one
                                // kept-entry derivation drives
                                // both the tile's orange alert
                                // frame (user order 2026-12-03:
                                // Some(false) — no usable
                                // counterpart — frames the card
                                // itself, the deck twin of the
                                // #20.1.1 entry rule) and the
                                // 缺译 / 对偶散居 chip under it;
                                // scattered pages have
                                // counterparts and keep the
                                // plain frame. Unavailable pages
                                // split out of this derivation
                                // (2026-12-03): their own version
                                // is not in this library, so they
                                // take the grey 不在本地库 chip
                                // below and keep the plain frame.
                                let missing = deck_page_missing(st, index);
                                let presentation = pres_item.as_deref().map(|id| {
                                    let flat = st
                                        .pages
                                        .iter()
                                        .position(|p| {
                                            p.version_id == page.version_id
                                                && p.slot == page.slot
                                        })
                                        .unwrap_or(index);
                                    (id, flat, pres_lang.as_str())
                                });
                                let response = self.page_tile_captioned(
                                    ui,
                                    page,
                                    width,
                                    st.selected_page == Some(index),
                                    missing == Some(false),
                                    index + 1,
                                    11.0,
                                    0.0,
                                    presentation,
                                );
                                rects.push((index, response.rect));
                                // 六能力段（第二批线 A，尾巴线
                                // B 补载荷，旧尾 T1 接粘贴）：
                                // 页卡 version:slot 经共享解
                                // 析登记页面引用载荷（复制/
                                // 剪切，弦/底栏同源）；粘贴落
                                // 个人工作序（分发表
                                // DeckWorkingOrder，卡菜单落
                                // 此卡后、缝段落此卡前，执行
                                // 经 paste_request 延迟到帧回
                                // 栈后）；删除走既有工作序移
                                // 除座位（deck_remove_page，
                                // 底栏/Del 同源）。切换语言视
                                // 图只读：剪切/粘贴/删除置灰。
                                let can_paste = st.view_lang.is_none()
                                    && self.clip_paste_compatible(
                                        crate::page_ref_state::PasteFace::ShowroomDetail,
                                    );
                                let mut deck_nodes = six_ability_nodes(
                                    0,
                                    SixAbility::new(
                                        Some(true),
                                        Some(st.view_lang.is_none()),
                                        Some(can_paste),
                                        Some(st.view_lang.is_none()),
                                    ),
                                );
                                if response.secondary_clicked() {
                                    st.selected_page = Some(index);
                                    self.page_ref.target.activate_card(
                                        crate::page_ref_state::ListId::deck(item["id"].as_str().unwrap_or_default()),
                                        format!("{}:{}", page.version_id, page.slot),
                                    );
                                }
                                deck_nodes.extend(seam_menu_nodes(10, can_paste));
                                if let Some(n) = card_context_menu(
                                    &response,
                                    140.0,
                                    &deck_nodes,
                                ) {
                                    if n == SIX_COPY || n == SIX_CUT {
                                        st.selected_page = Some(index);
                                        self.clip_register_deck_page(
                                            item["id"]
                                                .as_str()
                                                .unwrap_or_default(),
                                            page,
                                            n == SIX_CUT,
                                            st.view_lang.is_none(),
                                        );
                                    } else if n == SIX_PASTE {
                                        // 卡菜单粘贴落此卡后：激
                                        // 活卡即落点锚（与点卡顶
                                        // 缝同一目标），执行延迟
                                        // 到帧回栈（paste_request）。
                                        st.selected_page = Some(index);
                                        self.page_ref.target.activate_card(
                                            crate::page_ref_state::ListId::deck(
                                                item["id"]
                                                    .as_str()
                                                    .unwrap_or_default(),
                                            ),
                                            format!(
                                                "{}:{}",
                                                page.version_id, page.slot
                                            ),
                                        );
                                        st.paste_request = true;
                                    } else if n == SIX_DELETE {
                                        st.selected_page = Some(index);
                                        deck_remove_page(st, index);
                                    } else if let Some(pick) =
                                        seam_menu_pick(Some(n), 10)
                                    {
                                        let page_ids: Vec<String> = pages
                                            .iter()
                                            .map(|pg| {
                                                format!(
                                                    "{}:{}",
                                                    pg.version_id, pg.slot
                                                )
                                            })
                                            .collect();
                                        locate_seam_before(
                                            &mut self.page_ref.target,
                                            crate::page_ref_state::ListId::deck(
                                                item["id"]
                                                    .as_str()
                                                    .unwrap_or_default(),
                                            ),
                                            &page_ids,
                                            &format!(
                                                "{}:{}",
                                                page.version_id, page.slot
                                            ),
                                        );
                                        st.selected_page = None;
                                        ui.ctx().request_repaint();
                                        if pick == SeamMenuPick::Paste {
                                            st.paste_request = true;
                                        }
                                    }
                                }
                                if response.clicked() && st.page_drag.is_none() {
                                    st.selected_page = Some(index);
                                    open = response.double_clicked();
                                    // Point-card tops seam,
                                    // site-wide (user ruling
                                    // 2026-12-15).
                                    self.page_ref.target.activate_card(
                                        crate::page_ref_state::ListId::deck(
                                            item["id"].as_str().unwrap_or_default(),
                                        ),
                                        format!("{}:{}", page.version_id, page.slot),
                                    );
                                }
                                // 整份语言切换 (line C): a
                                // page whose entry kept its
                                // original language under
                                // the switch says so on its
                                // card — 缺译 where no usable
                                // counterpart exists, 对偶散居
                                // where counterparts exist but
                                // share no single version.
                                // The tile's chips share
                                // ONE wrapped row (ruling
                                // 2026-12-12: the review
                                // tag in the original tag
                                // position, never a row of
                                // its own): 缺译 / 对偶散居，
                                // 不在本地库， and the
                                // review mark (user ruling
                                // 2026-12-04 22:38 — the
                                // mark is the VERSION's, not
                                // the page's, so it rides
                                // once per version, under
                                // the first tile of the
                                // version's segment; the
                                // pages here are the
                                // presented ones, so the
                                // chip follows the version
                                // actually on screen), read
                                // live so the toolbar
                                // toggle lands in the same
                                // frame.
                                let seg_head = index == 0
                                    || pages[index - 1].version_id != page.version_id;
                                if missing.is_some() || seg_head {
                                    ui.horizontal_wrapped(|ui| {
                                        match missing {
                                            Some(true) => badge(ui, tr("对偶散居"), BadgeTone::Warn),
                                            Some(false) => card_tags(ui, &CardTags {
                                                language: page.lang.clone(),
                                                missing: true,
                                                ..Default::default()
                                            }),
                                            None => {}
                                        }
                                        if seg_head {
                                            self.paint_review_chip_for(
                                                ui,
                                                &page.version_id,
                                            );
                                        }
                                    });
                                }
                            });
                        }
                    });
                }
                // Set when this frame's release ends a page
                // drag: the seam seat below must not read
                // that same release as a gap click (the
                // resolve takes page_drag first, so the
                // seat's page_drag.is_none() gate alone
                // would pass on the release frame and a
                // long-press micro-drag would clear the
                // selection as if the seam was clicked).
                let mut drag_just_ended = false;
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let primary_down = ui.input(|i| i.pointer.primary_down());
                let primary_released = ui.input(|i| i.pointer.primary_released());
                let now = ui.input(|i| i.time);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    st.page_press = None;
                    st.page_drag = None;
                }
                if let Some(pos) = pointer {
                    if primary_down && st.page_drag.is_none() {
                        // 整份语言切换 (line C): the switched
                        // view is read-only — its pages never
                        // arm the reorder drag (the working
                        // order addresses the original pages).
                        if st.page_press.is_none() && st.view_lang.is_none() {
                            if let Some((idx, rect, origin, _)) =
                                page_press_hit(ui, &rects)
                            {
                                {
                                    st.page_press = Some(PagePress {
                                        slot: idx,
                                        // The frame's own
                                        // titles first (line
                                        // WK — canon decks
                                        // backfill them from
                                        // the presentation
                                        // rows); the legacy
                                        // read stands behind
                                        // for decks whose
                                        // titles never landed.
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
                        if let Some(slot) = page_press_step(ui, &mut st.page_press) {
                            st.page_drag = Some(slot);
                        }
                    }
                    if let Some(from) = st.page_drag {
                        let target = deck_drag_target(&rects, pos);
                        paint_page_drag_seam(ui, &rects, target);
                        if let Some(page) = pages.get(from) {
                            let tex = self
                                .thumb_lang(
                                    &page.version_id,
                                    page.slot,
                                    (!page.lang.is_empty())
                                        .then_some(page.lang.as_str()),
                                )
                                .map(|t| t.id());
                            paint_page_drag_ghost(ui, pos, width, tex);
                        }
                    }
                    if primary_released {
                        if let Some(from) = st.page_drag.take() {
                            drag_just_ended = true;
                            let target = deck_drag_target(&rects, pos);
                            deck_move_page(st, from, target);
                        }
                        st.page_press = None;
                    }
                } else if !primary_down {
                    st.page_press = None;
                    st.page_drag = None;
                }
                // The insertion-seam seat (user rulings
                // 2026-12-11 / 2026-12-12, the shared grid
                // seat in drag.rs): clicking the gap
                // between two page cards shows and locates
                // the seam there — it becomes the
                // activation target and its line stays
                // lit; hovering a gap previews the line.
                // The seat resolution is the page drag's
                // own deck_drag_target over the collected
                // rects, inside the wall's band, and never
                // while a page drag is armed.
                if st.page_drag.is_none() && !drag_just_ended {
                    let page_ids: Vec<String> = pages
                        .iter()
                        .map(|pg| format!("{}:{}", pg.version_id, pg.slot))
                        .collect();
                    let list = crate::page_ref_state::ListId::deck(
                        item["id"].as_str().unwrap_or_default(),
                    );
                    let located = grid_seam_seat(
                        ui,
                        &rects,
                        &page_ids,
                        Some(list),
                        empty_area,
                        &mut self.page_ref.target,
                    );
                    if located || wall_click_points(ui).is_some_and(|(start, end)| {
                        !rects.iter().any(|(_, r)| r.contains(start) || r.contains(end))
                    }) {
                        if !located {
                            self.page_ref.target.clear();
                        }
                        st.selected_page = None;
                        open = false;
                        ui.ctx().request_repaint();
                    }
                }
                if open {
                    st.preview_request = Some(st.selected_page.unwrap_or(0));
                }
            });
    }
}
