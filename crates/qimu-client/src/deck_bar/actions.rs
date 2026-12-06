//! 底栏常驻动作组（`deckbar_actions`）、占位钮与保存块。

use crate::*;
use super::*;

impl App {
    pub(crate) fn deckbar_actions(&mut self, ui: &mut egui::Ui) {
        // A running wall batch export advances one file per
        // frame before anything renders (see
        // export_batch_step).
        self.export_batch_step();
        ui.spacing_mut().item_spacing.x = 6.0;
        // Snapshot of the open deck, cloned out of the frame: the
        // handlers below need &mut self. The deck frame is
        // the thumbnails page (user ruling 2026-11-30: the
        // views are pages). The single-page preview is an
        // overlay (the #406 light), not a frame: the
        // snapshot reads the deck frame beneath it, whose
        // selected page the light keeps live. The 普通视图
        // (#216) and 讲稿 (#212) are slots over the deck
        // frame now (phases 4 and 2): the snapshot still
        // reads the deck frame, but the view buttons' lit
        // states no longer derive from it — they read the
        // one arbitration in lit_view above.
        let (item, pages, from, cached) = match self.showroom.stack.top() {
            SrFrame::Deck(st) => {
                let cache_key = format!("sr_{}", s(&st.item, "id"));
                let cached = self
                    .cache_entries
                    .iter()
                    .any(|e| s(e, "key") == cache_key);
                (
                    Some(st.item.clone()),
                    Some(st.pages.clone()),
                    st.selected_page.unwrap_or(0),
                    cached,
                )
            }
            _ => (None, None, 0, false),
        };
        let deck_open = item.is_some();
        // The same slot read for the pages and the position:
        // the deck frame's pages / selected page only fold
        // back when the view closes, so while the view is
        // up the bar reads the slot's live working pages and
        // reading position (the retired Normal frame arm's
        // snapshot, verbatim) when the slot's deck is the
        // snapshot's deck.
        let slot_matches = match (&self.view_slots.normal, &item) {
            (Some(st), Some(it)) => s(&st.item, "id") == s(it, "id"),
            _ => false,
        };
        let pages = if self.normal_here() && slot_matches {
            self.view_slots.normal.as_ref().map(|st| st.pages.clone())
        } else {
            pages
        };
        let from = if self.normal_here() && slot_matches {
            self.view_slots
                .normal
                .as_ref()
                .map(|st| st.selected_page)
                .unwrap_or(from)
        } else {
            from
        };
        // View target: the open deck first, then the card
        // selected on the current page (bar_view_target
        // carries the full resolution). Resolved twice: the
        // standing deck-first scope for the deck actions and
        // the not-yet-migrated view buttons, and the
        // page-scoped scope for the migrated slot buttons
        // (thumbnails in phase 1, notes in phase 2).
        let view_target = self.bar_view_target(&item, &pages, from, false);
        let page_view_target = self.bar_view_target(&item, &pages, from, true);
        let views_open = view_target.is_some();
        let unit_deck_view = self.top_unit_deck_view();
        // The native unit deck views live in the #101
        // detail body: their bar route applies only while
        // that body is the current frame. A wall selection
        // also resolves to a Unit view target, but it has no
        // detail body to switch — it keeps the unified
        // opener below.
        let unit_frame_top = self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Unit(_));
        // The group-A lit view (缩略 / 备注 / 普通), from
        // the one arbitration: at most one of the three
        // buttons below is lit, and it is the view on
        // screen (ruling 2026-12-01 14:12).
        let lit = self.lit_view();
        // A show actually in progress, for the show
        // buttons' selected (triggered) states — split by
        // mode (ruling 2026-12-01 14:12: Play 102 and
        // Presenter 103 are their own group, lit on top of
        // whichever group-A view is lit, at most one of
        // them): the hosted DeckCraft show lives in the
        // show slot (view slots phase 3; while it runs it
        // owns the whole window, so the bar is not even
        // drawn then) and carries its start mode
        // (HostedShow::presenter); the built-in presenter
        // is an Overlay::Present on the overlay stack and
        // carries its speaker flag. External jumps
        // (DeckCraft app, PowerPoint) keep no live
        // in-client state, so they never light either
        // button. The #212 notes view is a slot
        // (view_slots.notes), not a show — deliberately not
        // counted here.
        let show_presenter = if let Some(show) = &self.view_slots.show {
            Some(show.presenter())
        } else {
            self.overlays.iter().find_map(|o| match o {
                Overlay::Present(p) => Some(p.speaker),
                _ => None,
            })
        };
        let presenting_play = show_presenter == Some(false);
        let presenting_presenter = show_presenter == Some(true);
        // Editor snapshot for sdBlockSave / sdBlockPublish: the
        // two buttons exist only while the page editor is the
        // topmost overlay (prototype: hidden outside the editing
        // state), lit by the editor's own dirty flag — they do
        // not follow the group's grey state.
        let (editing, edit_dirty) = match self.overlays.last() {
            Some(Overlay::PageEdit(pe)) => (true, pe.dirty()),
            _ => (false, false),
        };
        // PPT clipboard snapshot: the content wall's selection
        // drives copy / cut / combine / ungroup and the
        // clear-selection slot, the clipboard's own content
        // drives the two pastes. (The wall once had its own
        // selection strip; the 2026-11-25 consolidation ruling
        // removed it — this group is the one entry point.) The
        // wall target set: the ctrl-click multi set when
        // non-empty, else the anchor selection as a one-block
        // set. Copy targets, in order: the wall selection, the
        // open deck, a plaza-selected deck
        // (prototype: 演示厅复制选中整套稿的全部页).
        let (wall_targets, wall_multi): (Vec<String>, Vec<String>) = if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    let targets = if !w.multi.is_empty() {
                        w.multi.clone()
                    } else if let Some(sel) = &w.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    (targets, w.multi.clone())
                }
                ContentFrame::Unit(st) => {
                    let targets = if st.unit_id.is_empty() {
                        Vec::new()
                    } else {
                        vec![st.unit_id.clone()]
                    };
                    (targets, Vec::new())
                }
            }
        } else {
            (Vec::new(), Vec::new())
        };
        // Index-detail entry selection (user ruling
        // 2026-11-27): while the index detail is the open
        // frame, its entry wall's effective selection is a
        // deck-bar target set of its own — the count, clear,
        // delete, cut and copy slots act on it.
        // In a switched language view (langswitch line B)
        // the entry wall is read-only: the set reads empty
        // while switched, so the count / clear / copy /
        // cut / delete slots that key off it all grey out
        // together — the selection itself is also retired
        // by the switch, this is the belt to that brace.
        let entry_targets: Vec<usize> = if self.page == Page::Index && !self.idx_view_switched()
        {
            self.idx_entry_targets()
        } else {
            Vec::new()
        };
        // #31 page selection (the detail's two page faces —
        // the page wall and the version wall's working
        // card): while a unit detail is the open frame, its
        // page multi-selection is a deck-bar target set of
        // its own. Copy takes the SHOWN version's pages (the
        // page wall's working ?? latest); DELETE still
        // requires that version to be a draft / working one
        // (unit_page_cut_ok below), while CUT registration
        // accepts any shown version since the internalclip
        // fix (2026-12-02): the record names the version
        // as-is and every landing resolves the move's
        // source endpoint to the working draft first, so a
        // published version's pages move for real without
        // the sealed snapshot ever being rewritten.
        let (unit_page_targets, unit_page_shown, unit_page_editable) =
            self.unit_page_bar_ctx();
        let unit_page_cut_ok = !unit_page_targets.is_empty() && unit_page_editable;
        let unit_page_cut_reg_ok = !unit_page_targets.is_empty();
        // The two walls that gained the shared selection
        // model (user ruling 2026-11-30): the index
        // overview's and the showroom wall's multi sets —
        // the count and 清空选择 slots below read them.
        let ov_multi: Vec<String> = if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.multi.clone(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let sr_multi: Vec<String> = if self.page == Page::Showroom {
            self.showroom.multi.clone()
        } else {
            Vec::new()
        };
        // The two pastes light when a paste gesture could
        // land (clipboard arbitration, user ruling
        // 2026-12-02 14:42 — superseding the dual-channel
        // separation's internal-only light): a standing
        // in-app fragment, OR host slides standing on the
        // system clipboard per the throttled user32
        // format/owner probe (clip_probe_external — the
        // same evidence paste_route routes on, cached for
        // a second, and consulted only while no fragment
        // stands). No COM probe feeds this judgment: the
        // retired rule COM-attached to the host every few
        // seconds just to light two buttons, stalling the
        // bar's render whenever the host was busy, and it
        // stays retired — the probe is user32 reads only.
        let has_clip = self.ppt_clip.is_some() || self.clip_probe_external();
        let can_combine = wall_multi.len() >= 2;
        // 解除组合 target: exactly one effective wall target
        // (the multi set, or the anchor selection as a one-block
        // set — the same target set copy/cut act on) whose
        // current version runs to more than one page. A
        // multi-selection of two or more, a single-page block,
        // or a block with no readable version all grey it.
        let ungroup_target: Option<String> = if matches!(self.content.stack.top(), ContentFrame::Wall(_))
            && wall_targets.len() == 1
        {
            let uid = wall_targets[0].clone();
            match self.unit_latest_page_count(&uid) {
                Some(n) if n > 1 => Some(uid),
                _ => None,
            }
        } else {
            None
        };
        let plaza_item: Option<Value> =
            if self.page == Page::Showroom
                && (self.showroom.zone == "org" || self.showroom.zone == "all")
            {
                self.showroom.selected_card.as_ref().and_then(|id| {
                    self.showroom_live
                        .iter()
                        .find(|it| s(it, "id") == *id)
                        .cloned()
                })
            } else {
                None
            };
        // sdInfo target (T5): the same finished-deck targets
        // the group acts on — the open deck first (with its
        // loaded page count), else the plaza-selected deck
        // (not loaded: no page count). No target, no light:
        // the button greys with the group, exactly as the
        // prototype's syncBarState rules sdInfo (lit only when
        // a viewable object exists).
        let info_target: Option<(Value, Option<usize>)> = match (&item, &pages) {
            (Some(it), Some(pgs)) => Some((
                it.clone(),
                if pgs.is_empty() { None } else { Some(pgs.len()) },
            )),
            _ => plaza_item.clone().map(|it| (it, None)),
        };
        let copy_deck: Option<Value> = item.clone().or(plaza_item);
        // sdShare target (user ruling 2026-11-30): a page
        // with a current whole object shares the whole when
        // nothing is selected and only the selection when
        // something is — the open deck (a picked page
        // shares that page alone), the open index (picked
        // entries share their pages alone), the open
        // content block (a picked page shares that page
        // alone). The walls have no whole: the showroom
        // wall shares the selected card's deck, the index
        // overview the selected index, the content wall
        // the selected blocks' pages in wall order — and
        // without a selection they grey out (share_label
        // below states why on hover). Pages with no
        // shareable object at all (主页 / 回收站 / 设置 /
        // 消息) stay grey.
        let share_target: Option<crate::share_dialogs::ShareSubject> =
            if let Some(st) = self.view_slots.notes.as_ref().filter(|st| {
                st.home == self.page && st.host == NotesHost::Deck
            }) {
                // The notes view over a deck (the retired
                // Present frame's branch, slot era): the deck
                // is the current whole object and the view
                // carries no page selection — the whole deck
                // shares.
                Some(crate::share_dialogs::ShareSubject::Item(st.item.clone()))
            } else if deck_open {
            let it = item.clone().unwrap();
            if self.normal_here()
                && self
                    .view_slots
                    .normal
                    .as_ref()
                    .is_some_and(|st| s(&st.item, "id") == s(&it, "id"))
            {
                // #216 is a slot now (phase 4): the picked
                // page is the slot's live reading position
                // over this deck (the retired Normal frame
                // arm's subject, verbatim).
                let st = self.view_slots.normal.as_ref().unwrap();
                match st.pages.get(st.selected_page) {
                    Some(pg) => Some(crate::share_dialogs::ShareSubject::Pages {
                        title: format!("{} · 第 {} 页", s(&it, "title"), st.selected_page + 1),
                        meta: "演示稿所选页面 · 1 页".to_string(),
                        pages: vec![pg.clone()],
                        unit_id: None,
                    }),
                    None => Some(crate::share_dialogs::ShareSubject::Item(it)),
                }
            } else {
                match self.showroom.stack.top() {
                    SrFrame::Deck(st) => match st.selected_page.and_then(|p| {
                        deck_display_pages(st).get(p).cloned().map(|pg| (p, pg))
                    }) {
                        Some((p, pg)) => Some(crate::share_dialogs::ShareSubject::Pages {
                            title: format!("{} · 第 {} 页", s(&it, "title"), p + 1),
                            meta: "演示稿所选页面 · 1 页".to_string(),
                            pages: vec![pg],
                            unit_id: None,
                        }),
                        None => Some(crate::share_dialogs::ShareSubject::Item(it)),
                    },
                    _ => Some(crate::share_dialogs::ShareSubject::Item(it)),
                }
            }
        } else if self.page == Page::Showroom {
            self.showroom
                .selected_card
                .as_deref()
                .and_then(|id| self.find_showroom_item(id))
                .map(crate::share_dialogs::ShareSubject::Item)
        } else if self.page == Page::Index && self.index.canonical_workspace {
            // The canonical face (line SR3-d): the selected
            // canonical index is the page's whole object —
            // the subject names the module index and the
            // server forms share it under the canonical
            // value domain (item_kind "module_index"). The
            // legacy stack arms below serve the legacy face
            // only; on this face their frames are retired
            // (line DF1) and must not lend a stale selection.
            self.index.canonical_selected_id.as_deref().and_then(|id| {
                let indexes = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                indexes
                    .iter()
                    .find(|ix| s(ix, "id") == id)
                    .map(|ix| crate::share_dialogs::ShareSubject::ModuleIndex {
                        title: s(ix, "name"),
                        meta: "整个索引".to_string(),
                        index_id: id.to_string(),
                    })
            })
        } else if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.selected.as_deref().and_then(|id| {
                    self.indexes
                        .iter()
                        .find(|index| s(index, "id") == id)
                        .map(|index| crate::share_dialogs::ShareSubject::Index {
                            title: s(index, "name"),
                            meta: "整个索引".to_string(),
                            index_id: id.to_string(),
                            branch: "main".to_string(),
                        })
                }),
                IndexFrame::Detail(d) => {
                    let targets = d.entry_targets();
                    if targets.is_empty() {
                        Some(crate::share_dialogs::ShareSubject::Index {
                            title: s(&d.detail["index"], "name"),
                            meta: "整个索引".to_string(),
                            index_id: d.index_id.clone(),
                            branch: if d.branch.is_empty() {
                                "main".to_string()
                            } else {
                                d.branch.clone()
                            },
                        })
                    } else {
                        let pages = detail_entry_pages(&d.detail, &targets);
                        if pages.is_empty() {
                            None
                        } else {
                            Some(crate::share_dialogs::ShareSubject::Pages {
                                title: s(&d.detail["index"], "name"),
                                meta: format!(
                                    "所选 {} 个条目 · {} 页",
                                    targets.len(),
                                    pages.len()
                                ),
                                pages,
                                unit_id: None,
                            })
                        }
                    }
                }
                _ => None,
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    // The effective selection (the multi
                    // set, else the anchor as a one-block
                    // set — the copy/cut target rule),
                    // sequenced in WALL order: card_rects is
                    // rebuilt in display order every render;
                    // selected blocks the virtualized wall
                    // never built keep their selection order
                    // at the tail.
                    let wanted: Vec<String> = if !w.multi.is_empty() {
                        w.multi.clone()
                    } else if let Some(sel) = &w.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    let mut ordered: Vec<String> = Vec::new();
                    for (uid, _, _) in &w.card_rects {
                        if wanted.contains(uid) && !ordered.contains(uid) {
                            ordered.push(uid.clone());
                        }
                    }
                    for uid in &wanted {
                        if !ordered.contains(uid) {
                            ordered.push(uid.clone());
                        }
                    }
                    let mut pages: Vec<ShowroomPage> = Vec::new();
                    let mut blocks = 0usize;
                    for uid in &ordered {
                        if let Some(version) = self.unit_latest_version(uid) {
                            let vp = version_pages(&version);
                            if !vp.is_empty() {
                                blocks += 1;
                                pages.extend(vp);
                            }
                        }
                    }
                    if pages.is_empty() {
                        None
                    } else {
                        Some(crate::share_dialogs::ShareSubject::Pages {
                            title: if ordered.len() == 1 {
                                self.unit_name(&ordered[0])
                            } else {
                                format!("所选 {blocks} 个模块")
                            },
                            meta: format!("{} 页", pages.len()),
                            pages,
                            // A selection of exactly one block
                            // is that unit: the share dialog's
                            // server forms can share it by
                            // reference. A multi-block sequence
                            // has no single referent and rides
                            // the link form only.
                            unit_id: if ordered.len() == 1 {
                                Some(ordered[0].clone())
                            } else {
                                None
                            },
                        })
                    }
                }
                ContentFrame::Unit(st) => crate::content_detail::resolve_unit_share(
                    st,
                    &self.lang_priority_codes(),
                )
                .map(
                    |(version, only_page, non_latest)| {
                        let name = st
                            .detail
                            .get("unit")
                            .map(|u| s(u, "name"))
                            .unwrap_or_default();
                        let unit_id = st
                            .detail
                            .get("unit")
                            .map(|u| s(u, "id"))
                            .unwrap_or_default();
                        let (title, meta) = match only_page {
                            Some(slot) => (
                                format!("{name} · 第 {} 页", slot + 1),
                                "所选页面 · 1 页".to_string(),
                            ),
                            None => {
                                let title = if non_latest {
                                    let ver_tag = if s(&version, "status") == "working"
                                        || s(&version, "semver").is_empty()
                                    {
                                        "草稿".to_string()
                                    } else {
                                        format!("v{}", s(&version, "semver"))
                                    };
                                    format!("{name} · {ver_tag}")
                                } else {
                                    name
                                };
                                (
                                    title,
                                    format!(
                                        "{} 页 · 当前版本",
                                        i(&version, "page_count").max(0)
                                    ),
                                )
                            }
                        };
                        crate::share_dialogs::ShareSubject::Version {
                            title,
                            meta,
                            unit_id,
                            version,
                            only_page,
                        }
                    },
                ),
            }
        } else if self.page == Page::Products {
            match self.products.stack.top() {
                ProductsFrame::Detail(st) => {
                    let p = &st.detail["product"];
                    Some(crate::share_dialogs::ShareSubject::Product {
                        title: s(p, "name"),
                        meta: "整个产品".to_string(),
                        product_id: s(p, "id"),
                    })
                }
                ProductsFrame::Wall => self
                    .products
                    .selected
                    .as_deref()
                    .and_then(|id| self.products.items.iter().find(|p| s(p, "id") == id))
                    .map(|p| crate::share_dialogs::ShareSubject::Product {
                        title: s(p, "name"),
                        meta: "整个产品".to_string(),
                        product_id: s(p, "id"),
                    }),
            }
        } else {
            None
        };
        let share_label: &str = if share_target.is_some() {
            "分享给…"
        } else if self.page == Page::Showroom {
            "分享给…（先选中一份演示）"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            "分享给…（先选中一个索引）"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            "分享给…（所选条目尚无可分享的页面）"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            "分享给…（先选中要分享的模块）"
        } else if self.page == Page::Content {
            "分享给…（模块尚无可分享的版本）"
        } else if self.page == Page::Products {
            "分享给…（先选中一个产品）"
        } else {
            "分享给…（当前页面没有可分享的内容）"
        };

        // External-open group （用 PowerPoint / WPS /
        // DeckCraft 打开, user ruling 2026-11-30): its own
        // separator group at the bar's left end (rendered
        // after sdShare below). The target is the
        // share_target above, cloned — the same
        // whole-or-selection resolution the share button
        // acts on, so the three doors never disagree about
        // what would open. A button lights only when BOTH
        // conditions hold: the application was detected at
        // startup (the ext_apps cache) and a target exists.
        // The hover label states the failing condition —
        // 未检测到 names the missing application, otherwise
        // the no-target reason, phrased for opening (the
        // share label's per-page reasons, reworded).
        let ext_target = share_target.clone();
        let ext_no_target: &str = if self.page == Page::Showroom {
            "先选中一份演示"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            "先选中一个索引"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            "所选条目尚无可打开的页面"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            "先选中要打开的模块"
        } else if self.page == Page::Content {
            "模块尚无可打开的版本"
        } else if self.page == Page::Products {
            "先选中一个产品"
        } else {
            "当前页面没有可打开的内容"
        };
        let ext_open_state = |present: bool, name: &str| -> (String, bool) {
            if !present {
                (format!("用 {name} 打开（未检测到 {name}）"), false)
            } else if ext_target.is_none() {
                (format!("用 {name} 打开（{ext_no_target}）"), false)
            } else {
                (format!("用 {name} 打开"), true)
            }
        };
        let (ppt_label, ppt_enabled) =
            ext_open_state(self.ext_apps.powerpoint.is_some(), "PowerPoint");
        let (wps_label, wps_enabled) = ext_open_state(self.ext_apps.wps.is_some(), "WPS");
        let (dc_label, dc_enabled) =
            ext_open_state(self.ext_apps.deckcraft.is_some(), "DeckCraft");
        // sdClose — the global back button. It keeps its own
        // availability and never follows the group's grey state.
        // Its glyph is the redrawn back arrow in the theme
        // accent (user ruling 2026-11-26, this button only —
        // tool_accent); availability, label and action are the
        // plain tool button's.
        let back_label = self.deckbar_back_label();
        if ChromeIcons
            .tool_accent(
                ui,
                ChromeIcon::Back,
                back_label.unwrap_or("返回上一层"),
                back_label.is_some(),
                false,
                true,
            )
            .clicked()
        {
            self.deckbar_back();
        }
        if self.page == Page::Content && self.content_light_open() {
            if ChromeIcons
                .tool(ui, ChromeIcon::Doc, "编辑这一页", true, false, true)
                .clicked()
            {
                self.open_light_editor();
            }
        }
        tool_vsep(ui);
        // sdPresent — the show slot's entry (view slots
        // phase 3): Play and Presenter share the one show
        // slot, opened via open_show_view on the page-scoped
        // target — a deck chain left open on the showroom
        // stack no longer hijacks the show onto that deck
        // (the deck-first target and the unified-opener
        // route both retired for these two buttons). The
        // doors under the entry are fenced for show modes:
        // in-process hosted only, no 「放映打开方式」 read,
        // no external jump. Their selected (accent-filled)
        // states follow the three-state rule's triggered
        // state, split by mode (presenting_play /
        // presenting_presenter above): each is lit only
        // while a show is actually in progress in its own
        // mode — Play used to be hard-wired true as an
        // "accent main button", which read as triggered on
        // every page, and Presenter's was a constant false,
        // so a presenter show lit Play instead of it
        // (ruling 2026-12-01 14:12).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Play,
                "开始演示",
                page_view_target.is_some(),
                presenting_play,
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Play);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Presenter,
                "演示者视图",
                page_view_target.is_some(),
                presenting_presenter,
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Presenter);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Notes,
                "备注视图",
                page_view_target.is_some(),
                lit == Some(ViewKind::Notes),
                true,
            )
            .clicked()
        {
            if unit_frame_top {
                // A content block's notes view is native to
                // the #101 detail body (the hosted show
                // refuses editor views and the embedded
                // editor has no notes entry — see
                // content_detail::open_unit_deck_view). It
                // stays a page-local form (user ruling
                // 2026-12-01 00:30): unified with #212 in
                // implementation and shape, never a slot
                // occupant.
                // From the #105 light over this frame the
                // switch must land visibly: the light closes
                // first (an open note editor on it commits
                // on the way out), or the face flips under
                // the light and the click reads as dead.
                self.close_light();
                self.open_unit_deck_view(UnitDeckView::Notes);
            } else if let Some(target) = &page_view_target {
                // The notes view is a view slot now (view
                // slots phase 2): the unified opener, fed
                // with the page-scoped target — a deck chain
                // left open on the showroom stack no longer
                // swallows this click or hijacks it onto the
                // deck (the deck_chain_switch route and the
                // deck-first target both retired for this
                // button), the index side gets its native
                // entry at last, and no context routes the
                // button through the hosted / external chain
                // (the five views never jump out, user
                // ruling 2026-12-01).
                // A light open over the host page closes as
                // part of the switch: the slot installs
                // either way, but left open the light is
                // what the notes body renders instead of
                // the rows, and the switch never shows.
                self.close_light();
                self.open_view(ui, ViewKind::Notes, target);
            }
        }
        // sdThumbs selected: read from the one arbitration
        // (lit_view) like the other two group-A buttons —
        // the snapshot comparison this replaces defaulted
        // to Thumbnails on every non-Deck frame and lit
        // the button almost everywhere, and each button
        // computing its own predicate let two light at
        // once. The #406 light is an overlay over that
        // page, not a page of its own: with the light open
        // the deck beneath still shows thumbnails, and
        // clicking the button closes the light back to it
        // (deck_chain_switch's close-first).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Thumbs,
                "缩略视图",
                page_view_target.is_some(),
                lit == Some(ViewKind::Thumbnails),
                true,
            )
            .clicked()
        {
            if unit_frame_top {
                // A content block's thumbnails view is
                // native to the #101 detail body (same
                // disposition as the notes view above).
                // From the #105 light over this frame, the
                // light closes first (same disposition as
                // the notes view above).
                self.close_light();
                self.open_unit_deck_view(UnitDeckView::Thumbnails);
            } else if let Some(target) = &page_view_target {
                // The thumbnails view is a view slot now
                // (view slots phase 1): the unified opener,
                // fed with the page-scoped target — a deck
                // chain left open on the showroom stack no
                // longer swallows this click or hijacks it
                // onto the deck (the deck_chain_switch route
                // and the deck-first target both retired for
                // this button).
                // A light open over the host page closes as
                // part of the switch — the close-first the
                // selected-state comment above this button
                // describes: left open, the thumbnails body
                // renders the light instead of the wall and
                // the deck arm below returns onto a screen
                // that never changed.
                self.close_light();
                self.open_view(ui, ViewKind::Thumbnails, target);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Reading,
                "普通视图",
                page_view_target.is_some() || self.normal_here(),
                lit == Some(ViewKind::Normal),
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                // The normal view and the content block's
                // view are view slots now (phase 4): the
                // unified opener, fed with the page-scoped
                // target — a deck chain left open on the
                // showroom stack no longer swallows this
                // click or hijacks it onto the deck (the
                // deck_chain_switch route and the deck-first
                // target both retired for this button), and
                // no route here is hosted or jumps externally
                // (ruling 2026-12-01 00:43).
                // A light open over the host page closes as
                // part of the switch: the normal body renders
                // an open light instead of the view, and the
                // opener's same-deck early return never
                // reached the one close (close_deck_light)
                // the rebuild path had. The unit arm below
                // reopens the light as its own landing —
                // from inside #105 that click restates the
                // landing, at the page the light's paging
                // wrote back to the host frame.
                self.close_light();
                match target {
                    BarViewTarget::Unit { .. } => {
                        // The content block's landing: the
                        // 31.1 unit view is abolished (ruling
                        // 2026-12-01 13:36) — the dispatch
                        // below lands on the 大图预览 105 over
                        // the target's version at its page
                        // (open_unit_view's reroute). The
                        // folds stay as they were for the view:
                        // any native deck view returns to the
                        // detail face first (the notes view
                        // commits on the way out), and a
                        // sequence thumbnails view over the
                        // wall folds away on the same switch.
                        self.view_slots.thumbnails = None;
                        self.close_top_unit_deck_view();
                        self.open_view(ui, ViewKind::UnitView, target);
                    }
                    _ => self.open_view(ui, ViewKind::Normal, target),
                }
            }
        }
        tool_vsep(ui);
        // 导出 PDF / 导出 PPTX (user ruling 2026-12-02):
        // three contexts, in priority order — the page's own
        // context outranks the standing deck snapshot, so a
        // deck chain left open on the showroom stack cannot
        // hijack another page's export (the page-scoped
        // discipline the view buttons already follow).
        //   1. #20.1.1 (the index detail's entry wall): the
        //      open index, whole — PPTX through the detail's
        //      own export_index_file, PDF through the index
        //      chain plus the in-process renderer.
        //   2. The showroom walls (#10–#14, every zone) /
        //      the index overview (#20 and the #21
        //      relationships face): the wall's selection —
        //      one card exports its one file, several
        //      export one file each in wall display order
        //      (wall_export).
        //   3. Everywhere else: the open deck, as before.
        // A running batch greys both buttons and names
        // itself on the working kind's button.
        let detail_index: Option<(Value, String, String, bool, String)> =
            if self.page == Page::Index {
                match self.index.stack.top() {
                    IndexFrame::Detail(d)
                        if d.view == IndexDetailView::Wall
                            && d.snapshot.is_none()
                            && d.compare.is_none() =>
                    {
                        let index = d.detail.get("index").cloned().unwrap_or_default();
                        let mut name = s(&index, "name");
                        if name.is_empty() {
                            name = self
                                .indexes
                                .iter()
                                .find(|x| s(x, "id") == d.index_id)
                                .map(|x| s(x, "name"))
                                .unwrap_or_default();
                        }
                        Some((
                            index,
                            d.index_id.clone(),
                            d.branch.clone(),
                            d.include_notes,
                            name,
                        ))
                    }
                    _ => None,
                }
            } else {
                None
            };
        // Selection export (#30 / #31 / #105, user ruling
        // 2026-12-02): the content faces' own context,
        // resolved BEFORE the three standing contexts below —
        // an open #105 light, a #31 frame or a #30 selection
        // is the page the user is on, and its pages must
        // never be exported as the standing deck snapshot's
        // (the page-scoped discipline the view buttons
        // follow). Only the cheap context is named here; the
        // full resolution runs inside the click branches.
        let unit_ctx = self.unit_export_context();
        // On the index overview the export set is NOT
        // computed per frame (drag-lag fix): the full
        // wall_export_indexes walk — targets resolved
        // against the display order — runs only inside
        // the click branches below, when an export was
        // actually asked for. Availability reads the
        // overview's targets directly: non-empty targets
        // light the buttons. (Corner: targets whose ids
        // have all gone stale light the buttons and the
        // click then exports nothing, where the per-frame
        // computation used to keep them dark — the click
        // guards on the computed set being non-empty.)
        let index_wall = detail_index.is_none()
            && self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_));
        let index_wall_has_targets = index_wall
            && match self.index.stack.top() {
                IndexFrame::Overview(ov) => !ov.targets().is_empty(),
                _ => false,
            };
        let wall_items: Vec<WallExportItem> = if detail_index.is_some() {
            Vec::new()
        } else if self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Wall)
        {
            self.wall_export_decks()
                .into_iter()
                .map(WallExportItem::Deck)
                .collect()
        } else {
            Vec::new()
        };
        // Single-object exports gate the pair exactly
        // like a running batch (interact audit D1): while
        // one flies, both buttons grey out and the flying
        // kind reads 导出中… — a second click can no
        // longer queue a second full production (and a
        // second save dialog) behind the first.
        let (single_pdf, single_pptx) = self.single_export_in_flight();
        let export_enabled = self.export_batch.is_none()
            && !single_pdf
            && !single_pptx
            && (deck_open
                || !wall_items.is_empty()
                || detail_index.is_some()
                || index_wall_has_targets
                || unit_ctx.is_some());
        let pdf_label = if single_pdf
            || matches!(&self.export_batch, Some(b) if b.kind == "pdf")
        {
            "导出中…"
        } else {
            "导出 PDF"
        };
        let pptx_label = if single_pptx
            || matches!(&self.export_batch, Some(b) if b.kind == "pptx")
        {
            "导出中…"
        } else {
            "导出 PPTX"
        };
        if ChromeIcons
            .tool(ui, ChromeIcon::Pdf, pdf_label, export_enabled, false, true)
            .clicked()
        {
            if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pdf(&specs, &stem);
                }
            } else if let Some((_, id, branch, include_notes, name)) = &detail_index {
                let (id, branch, name) = (id.clone(), branch.clone(), name.clone());
                if self.idx_view_switched() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the displayed pages go out through the
                    // explicit entry-set channel — the by-id
                    // chain would assemble the original
                    // language the user no longer sees.
                    let pages = self.idx_switched_export_pages().unwrap_or_default();
                    self.export_entry_set_pdf(&pages, &name, *include_notes);
                } else {
                    self.export_index_bar_pdf(&id, &branch, *include_notes, &name);
                }
            } else if index_wall {
                let items: Vec<WallExportItem> = self
                    .wall_export_indexes()
                    .into_iter()
                    .map(|index| WallExportItem::Index {
                        id: s(&index, "id"),
                        name: s(&index, "name"),
                    })
                    .collect();
                if !items.is_empty() {
                    self.wall_export(items, "pdf");
                }
            } else if !wall_items.is_empty() {
                self.wall_export(wall_items.clone(), "pdf");
            } else {
                let item = item.clone().unwrap();
                if let Some(pages) = self.deck_switched_export_pages() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the deck's displayed (switched) pages,
                    // through the explicit entry-set channel;
                    // notes stay out, the standing slides-form
                    // caliber (try_pdf_local assembles the
                    // by-id deck the same way).
                    let stem = s(&item, "title");
                    self.export_entry_set_pdf(&pages, &stem, false);
                } else {
                    self.export_showroom_pdf(&item, "slides", None);
                }
            }
        }
        if ChromeIcons
            .tool(ui, ChromeIcon::Export, pptx_label, export_enabled, false, true)
            .clicked()
        {
            if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pptx(&specs, &stem);
                }
            } else if let Some((index, _, _, include_notes, name)) = &detail_index {
                if self.idx_view_switched() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the displayed pages go out through the
                    // explicit entry-set channel — the by-id
                    // chain would assemble the original
                    // language the user no longer sees.
                    let pages = self.idx_switched_export_pages().unwrap_or_default();
                    self.export_entry_set_pptx(&pages, name, *include_notes);
                } else {
                    let index = index.clone();
                    self.export_index_file(&index, "personal");
                }
            } else if index_wall {
                let items: Vec<WallExportItem> = self
                    .wall_export_indexes()
                    .into_iter()
                    .map(|index| WallExportItem::Index {
                        id: s(&index, "id"),
                        name: s(&index, "name"),
                    })
                    .collect();
                if !items.is_empty() {
                    self.wall_export(items, "pptx");
                }
            } else if !wall_items.is_empty() {
                self.wall_export(wall_items, "pptx");
            } else {
                let item = item.clone().unwrap();
                if let Some(pages) = self.deck_switched_export_pages() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the deck's displayed (switched) pages,
                    // through the explicit entry-set channel;
                    // notes ride along, the standing deck
                    // PPTX caliber (export_showroom_pptx
                    // assembles the by-id deck with notes).
                    let stem = s(&item, "title");
                    self.export_entry_set_pptx(&pages, &stem, true);
                } else {
                    self.export_showroom_pptx(&item);
                }
            }
        }
        tool_vsep(ui);
        if editing {
            // sdBlockPublish — the editor's save plus the
            // publish half (deckbar_publish_block): when the
            // saved block feeds exactly one local index whose
            // published entries resolve it to the version the
            // save just produced, that index is submitted
            // through the P3 chain. Lit by the same dirty flag
            // as sdBlockSave (the editor snapshot above): the
            // button is the save+publish combo, and
            // re-publishing an already-saved version stays with
            // the index detail's push dialog.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::BlockPublish,
                    "保存并申请公开",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_publish_block();
            }
            // sdBlockSave — 覆盖保存 (106 full editor): the
            // overwrite landing (App::land_overwrite) driven
            // from the bar; the guest editor's own Save arrives
            // through the host-save queue into the same landing.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::BlockSave,
                    "覆盖保存",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_save_block();
            }
            // 另存为新版本… — opens the editor's save-as strip
            // (the §8 bump segment + note, drawn by page_edit_ui);
            // the strip's 发布新版本 runs App::land_save_as.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::Publish,
                    "另存为新版本…",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                if let Some(Overlay::PageEdit(pe)) = self.overlays.last_mut() {
                    if pe.readonly {
                        self.msg = tr("只读打开：修改不会保存").into();
                    } else {
                        pe.save_as_open = !pe.save_as_open;
                    }
                }
            }
        }
        // The selection / PPT-clipboard group (2026-11-25
        // consolidation ruling): the content wall's own
        // selection strip is gone — this group is the only
        // entry for clear-selection, delete, the two
        // combines, ungroup, cut / copy and the two pastes,
        // all calling the same clip_* methods the strip
        // called. (The selection count itself moved to the
        // bar's left end, beside the page-number chip —
        // user ruling 2026-11-30; see page_footer.)
        // Availability follows the prototype's syncBarState
        // table, adapted to the
        // client's clipboard: the pastes light while the
        // in-app clipboard holds pages (see has_clip above),
        // copy lights on any copy
        // target (it does not follow a group grey-out), cut
        // is wall-only (a showroom deck is not your source),
        // the combines need a wall multi-selection of two or
        // more, ungroup needs exactly one multi-page target.
        // Cut and the combines clear the multi set afterwards.
        // The bar lays out right-to-left, so the slots are
        // added in reverse of their reading order — read
        // visually (left to right) the group is: 清空选择 ·
        // 删除 · 组合为模块 · 组合为索引 · 解除组合 ·
        // 剪切 · 复制 · 整组成块 · 逐页成块.
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::PasteSplit,
                "逐页成块：剪贴板每页各成一个模块",
                has_clip,
                false,
                true,
            )
            .clicked()
        {
            // Paste log (pastefix2b): the click itself, with
            // the surface and the light-up source. This is
            // the line whose ABSENCE in a reproduction
            // proves the press never reached this handler —
            // an overlay ate it, or the press turned into a
            // drag before release — read against clip_paste's
            // own entry line, which follows immediately.
            paste_log(
                "button",
                &format!(
                    "PasteSplit clicked page={} frame={} has_clip={has_clip} src={}",
                    self.page.label(),
                    self.paste_click_frame(),
                    if self.ppt_clip.is_some() { "in-app" } else { "host" },
                ),
            );
            self.clip_paste(true);
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::PasteGroup,
                "整组成块：剪贴板各页合为一个多页组块",
                has_clip,
                false,
                true,
            )
            .clicked()
        {
            // Paste log (pastefix2b): same seat as the
            // PasteSplit click line above.
            paste_log(
                "button",
                &format!(
                    "PasteGroup clicked page={} frame={} has_clip={has_clip} src={}",
                    self.page.label(),
                    self.paste_click_frame(),
                    if self.ppt_clip.is_some() { "in-app" } else { "host" },
                ),
            );
            self.clip_paste(false);
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::CopyPpt,
                "复制到 PPT 剪贴板",
                !wall_targets.is_empty()
                    || copy_deck.is_some()
                    || !entry_targets.is_empty()
                    || !unit_page_targets.is_empty(),
                false,
                true,
            )
            .clicked()
        {
            if !entry_targets.is_empty() {
                self.clip_copy_entries(&entry_targets, false);
            } else if !unit_page_targets.is_empty() {
                // #31 page copy: the shown version's picked
                // pages land on the clipboard. Any version
                // serves — copying OUT of a published
                // snapshot is a read; draft governance is
                // untouched.
                if let Some(shown) = &unit_page_shown {
                    let vid = s(shown, "id");
                    let (uid, source) = match self.content.stack.top() {
                        ContentFrame::Unit(st) => {
                            (st.unit_id.clone(), self.unit_name(&st.unit_id))
                        }
                        _ => (String::new(), String::new()),
                    };
                    self.clip_copy_pages(&uid, &vid, &unit_page_targets, &source);
                }
            } else if !wall_targets.is_empty() {
                self.clip_copy_units(&wall_targets, false);
            } else if let Some(deck) = &copy_deck {
                self.clip_copy_deck(deck);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Cut,
                "剪切到 PPT 剪贴板",
                !wall_targets.is_empty() || !entry_targets.is_empty() || unit_page_cut_reg_ok,
                false,
                true,
            )
            .clicked()
        {
            if !unit_page_targets.is_empty() {
                // #31 page cut: REGISTERS the deferred cut
                // and stores the fragment; the pages stay
                // where they are (ghost-washed on both page
                // faces) and the selection stands — the move
                // itself lands when a paste consumes the
                // record (phase 3). Any shown version may be
                // the source since the internalclip fix
                // (2026-12-02): for a published version the
                // record names it as-is, and every landing
                // resolves the move's source endpoint to its
                // working draft first (move_editable_endpoint
                // seeds it) — the sealed snapshot itself is
                // never rewritten; its pages leave through
                // the draft.
                let (uid, vid) = match self.content.stack.top() {
                    ContentFrame::Unit(st) => (
                        st.unit_id.clone(),
                        unit_page_shown
                            .as_ref()
                            .map(|v| s(v, "id"))
                            .unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                };
                self.clip_register_pending_cut(&uid, &vid, &unit_page_targets);
            } else if !entry_targets.is_empty() {
                // Entry cut: the fragment lands in the
                // clipboard first, then the entries leave the
                // source index (clip_copy_entries commits the
                // removal). Selection clears on full success,
                // the same audit-N3 rule as the wall cut below.
                if self.clip_copy_entries(&entry_targets, true) {
                    if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                        d.entry_anchor = None;
                        d.entry_sel.clear();
                    }
                }
            } else if self.clip_copy_units(&wall_targets, true) {
                // Same #406 class as the delete arms: cutting
                // the open block out from under its light flags
                // the frame closed — take the light down first
                // so the flag is consumed next frame.
                if matches!(self.content.stack.top(), ContentFrame::Unit(_)) {
                    self.overlays
                        .retain(|o| !matches!(o, Overlay::Light(_)));
                }
                match self.content.stack.top_mut() {
                    ContentFrame::Wall(w) => {
                        w.multi.clear();
                    }
                    ContentFrame::Unit(st) => {
                        st.closed = true;
                    }
                }
            }
        }
        // 解除组合 — the inverse of 组合为模块, sitting
        // right beside the two combine slots: the one
        // selected multi-page block is split back into
        // single-page blocks in its own folder and the
        // original goes to the recycle bin (App::clip_ungroup_unit).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Split,
                "解除组合：将多页模块拆为单页块",
                ungroup_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            if let Some(uid) = ungroup_target.clone() {
                if self.clip_ungroup_unit(&uid) {
                    if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                        w.multi.clear();
                        if w.selected.as_deref() == Some(uid.as_str()) {
                            w.selected = None;
                        }
                    }
                }
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::NewIndex,
                "组合为索引：将选中的多个模块组合为一个新索引",
                can_combine,
                false,
                true,
            )
            .clicked()
        {
            if self.clip_combine_index(&wall_multi) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Combine,
                "组合为模块：将选中的多个模块组合为一个新模块",
                can_combine,
                false,
                true,
            )
            .clicked()
        {
            if self.clip_combine_units(&wall_multi) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
        }
        // sdDel — wired on every page (user ruling 2026-11-25):
        // whatever object the current context has selected is
        // the target — a showroom entry (open deck or plaza
        // card), an index (open detail or overview selection),
        // wall blocks (单页 and 模块 alike), or, in the open
        // block's detail, the clicked history version when one
        // is selected and the block itself otherwise. It greys
        // only where nothing is selected — the one objectively
        // unexecutable state. One routing exception (user
        // ruling 2026-11-27): in the showroom 「我的」 zone a
        // selected library bookmark makes this same button
        // un-bookmark instead of trash — the tip below names
        // that, so the shared icon never reads as deleting
        // someone else's deck.
        let del_targets = self.deckbar_delete_targets();
        // An open index detail with entries selected deletes
        // the ENTRIES (they leave the index through a commit;
        // the blocks stay in the library) — it takes precedence
        // over the frame's index-level target. An open block
        // detail with pages selected deletes the PAGES the
        // same way (they leave the shown working version; the
        // block stays in the library), ahead of the frame's
        // block-level target (user ruling 2026-12-01).
        let (del_tip, del_enabled) = if !entry_targets.is_empty() {
            (
                format!("删除选中的 {} 个条目", entry_targets.len()),
                true,
            )
        } else if !unit_page_targets.is_empty() {
            (
                format!("删除选中的 {} 页", unit_page_targets.len()),
                true,
            )
        } else {
            (
                match del_targets.len() {
                    0 => "删除".to_string(),
                    // A library target un-bookmarks, it does
                    // not delete the deck: the tip says so
                    // verbatim.
                    1 if del_targets[0].kind == "library" => {
                        format!("移出我的库「{}」", del_targets[0].label)
                    }
                    1 => format!("删除「{}」", del_targets[0].label),
                    n => format!("删除选中的 {n} 项"),
                },
                !del_targets.is_empty(),
            )
        };
        if ChromeIcons
            .tool(ui, ChromeIcon::Trash, &del_tip, del_enabled, false, true)
            .clicked()
        {
            if !entry_targets.is_empty() {
                self.idx_remove_selected_entries();
            } else if !unit_page_targets.is_empty() {
                // #31 page delete: only a draft / working shown
                // version gives its pages up here — published
                // history is a snapshot, and its pages leave
                // only through a draft, so with a published
                // selection the button explains instead of
                // falling through to the whole-block delete
                // (the cut slot's discipline, and the very
                // mis-touch the 2026-12-01 ruling removes). On
                // success the selection clears: the slots
                // behind the delete now address other pages.
                if unit_page_cut_ok {
                    let (uid, vid) = match self.content.stack.top() {
                        ContentFrame::Unit(st) => (
                            st.unit_id.clone(),
                            unit_page_shown
                                .as_ref()
                                .map(|v| s(v, "id"))
                                .unwrap_or_default(),
                        ),
                        _ => (String::new(), String::new()),
                    };
                    if self.clip_delete_working_pages(&uid, &vid, &unit_page_targets) {
                        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                            st.page_anchor = None;
                            st.page_sel.clear();
                        }
                    }
                } else {
                    self.say("已发布版本的页面不能删除（请在草稿中操作）");
                }
            } else {
                self.deckbar_delete_selection(del_targets);
            }
        }
        // 清空选择 — directly in front of 删除 (added after it
        // in this right-to-left layout): drops the wall's
        // multi-selection only; no data is touched. Grey
        // while nothing is multi-selected. (The overview
        // and showroom arms drop the anchor with the set —
        // on those walls the anchor alone drives delete /
        // views, so leaving it would keep a selection the
        // user just cleared.)
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Refresh,
                "清空选择",
                !wall_multi.is_empty()
                    || !entry_targets.is_empty()
                    || !ov_multi.is_empty()
                    || !sr_multi.is_empty()
                    || !unit_page_targets.is_empty(),
                false,
                true,
            )
            .clicked()
        {
            if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                w.multi.clear();
            }
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.page_anchor = None;
                st.page_sel.clear();
            }
            if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                d.entry_anchor = None;
                d.entry_sel.clear();
            }
            if let IndexFrame::Overview(ov) = self.index.stack.top_mut() {
                ov.selected = None;
                ov.multi.clear();
            }
            if matches!(self.showroom.stack.top(), SrFrame::Wall) {
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
            }
        }
        // 已选计数 — the selection count no longer renders
        // in this group: it sits at the bar's left end,
        // immediately right of the page-number chip (user
        // ruling 2026-11-30; see page_footer, which reads
        // the same wall_multi / entry_targets sets).
        tool_vsep(ui);
        // sdInfo — the deck's metadata panel (T5 ruling
        // 2026-11-24: defined, not deleted). Its slot sits in
        // the first group beside sdCache: the prototype's
        // syncBarState pairs sdInfo with the sdPull slot, and
        // share / cache / info are the group's three
        // about-this-deck actions. Availability = a finished
        // deck target exists (open or plaza-selected); the
        // panel itself is App::open_deck_info.
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Info,
                "演示稿信息",
                info_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            let (it, pgs) = info_target.clone().unwrap();
            self.open_deck_info(&it, pgs);
        }
        // sdCache — the prototype's sdPull slot (T6 ruling
        // 2026-11-24: the slot is 缓存, not a save-to-library
        // action — the prototype itself was wrong). Accent-filled
        // while the open deck sits in the local cache (the same
        // cache-entry probe the deck header uses); clicking
        // (re)caches through the deck header's own cache handler.
        if ChromeIcons
            .tool(ui, ChromeIcon::Cache, "缓存到本地", deck_open, cached, true)
            .clicked()
        {
            let item = item.clone().unwrap();
            self.cache_showroom_deck(&item);
        }
        // sdShare (user ruling 2026-11-30): the target is
        // the share_target resolved above — the page's
        // whole object or its selection. The dialog's
        // forms are the historical pair (2026-11-24): a
        // showroom item shares by reference on the server
        // forms and assembles for the link form; every
        // other subject rides the link form's locally
        // assembled file. (sdExport / sdExportPdf keep
        // their own deck-open availability above — they do
        // not follow this resolution.)
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Share,
                share_label,
                share_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            if let Some(subject) = share_target {
                use crate::share_dialogs::ShareSubject;
                match subject {
                    ShareSubject::Item(deck_item) => self.open_share_dialog(&deck_item),
                    subject => {
                        // Non-item subjects carry their own
                        // title/meta in the variant; item_id is
                        // the server referent the server forms
                        // share by reference: an index subject
                        // its index id, a unit subject (a #101
                        // version, or a one-block wall
                        // selection) its unit id. A bare page
                        // sequence has none and rides the link
                        // form only.
                        let (item_id, title, meta) = match &subject {
                            ShareSubject::Pages {
                                title,
                                meta,
                                unit_id,
                                ..
                            } => (
                                unit_id.clone().unwrap_or_default(),
                                title.clone(),
                                meta.clone(),
                            ),
                            ShareSubject::Index {
                                title,
                                meta,
                                index_id,
                                ..
                            } => (index_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::ModuleIndex {
                                title,
                                meta,
                                index_id,
                            } => (index_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Version {
                                title,
                                meta,
                                unit_id,
                                ..
                            } => (unit_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Product {
                                title,
                                meta,
                                product_id,
                            } => (product_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Item(_) => unreachable!(),
                        };
                        self.open_share_dialog_subject(subject, item_id, title, meta);
                    }
                }
            }
        }

        tool_vsep(ui);
        // External-open group (user ruling 2026-11-30) —
        // added last in this right-to-left layout, so it
        // reads as the bar's leftmost group, in reading
        // order PowerPoint · WPS · DeckCraft (added in
        // reverse below, like every group here). One-shot
        // actions: no selected state; availability and the
        // hover reasons were resolved with the share target
        // above (ppt_label / wps_label / dc_label).
        if ChromeIcons
            .tool(ui, ChromeIcon::ExtDeckCraft, &dc_label, dc_enabled, false, true)
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_deckcraft(subject);
            }
        }
        if ChromeIcons
            .tool(ui, ChromeIcon::ExtWps, &wps_label, wps_enabled, false, true)
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_wps(subject);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::ExtPowerPoint,
                &ppt_label,
                ppt_enabled,
                false,
                true,
            )
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_powerpoint(subject);
            }
        }
    }

    /// Placeholder slot — a bottom-bar slot whose feature is
    /// not built yet. The full-set ruling (2026-11-24) keeps
    /// every slot of the user's picked set: a placeholder renders
    /// in the group's disabled form (muted glyph, no fill) with a
    /// tooltip that states the slot's purpose, and lights up by
    /// replacing its deckbar_placeholder call with the real
    /// handler when the feature lands. It is painted by hand
    /// rather than through the disabled tool button because a
    /// disabled scope swallows hover — the tooltip must still
    /// work. Registry: currently empty — sdPasteSplit,
    /// sdPasteGroup, sdCopyPpt, sdCutPpt and sdCombine lit up
    /// with the clipboard package, and sdBlockPublish, the
    /// last entry, lit up with the P3 submission chain
    /// (deckbar_publish_block). The helper stays for any
    /// future slot.
    fn deckbar_placeholder(&mut self, ui: &mut egui::Ui, icon: ChromeIcon, label: &str) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
        let glyph = palette_color(TEXT_WEAK).gamma_multiply(0.5);
        ChromeIcons.paint(ui, icon, rect.center(), 14.0, glyph);
        resp.on_hover_text(tr(label));
    }

    /// sdBlockSave: run the 106 editor's overwrite landing
    /// (App::land_overwrite) from the bottom bar — the same
    /// landing the guest's own Save reaches through the
    /// host-save queue, so the governance exists exactly once.
    /// The overlay is taken out of the stack for the call (the
    /// landing needs &mut App while the state borrows it) and
    /// always put back: the full editor stays open across saves,
    /// and a failed landing keeps it dirty via save_failed.
    fn deckbar_save_block(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(_)))
        else {
            return;
        };
        if !matches!(self.overlays.last(), Some(Overlay::PageEdit(_))) {
            return; // a confirm dialog sits over the editor
        }
        let mut overlay = self.overlays.remove(pos);
        let Overlay::PageEdit(pe) = &mut overlay else {
            self.overlays.insert(pos, overlay);
            return;
        };
        if pe.readonly {
            // Read-only session (phase 2): the save cluster
            // is dark (dirty() is always false there) — a
            // click answers with why, not silence.
            self.msg = tr("只读打开：修改不会保存").into();
            self.overlays.insert(pos, overlay);
            return;
        }
        if pe.dirty() {
            match pe.core.export_bytes() {
                Ok(bytes) => {
                    pe.save_failed = self.land_overwrite(pe, bytes).is_none();
                }
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    pe.save_failed = true;
                }
            }
        }
        self.overlays.insert(pos, overlay);
    }
}
