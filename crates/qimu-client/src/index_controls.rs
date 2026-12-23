use super::*;

/// One row of a language menu — shared by the Swap
/// seats and the 标记语言 menus. The standing language's
/// row is highlighted instead of carrying a check mark
/// (user ruling 2026-12-05): light-blue fill
/// (CHIP_BLUE_BG) + accent bold name. Every other row
/// is a plain button.
pub(super) fn swap_lang_row(label: String, current: bool) -> egui::Button<'static> {
    if current {
        egui::Button::new(
            egui::RichText::new(label)
                .color(palette_color(ACCENT))
                .strong(),
        )
        .fill(palette_color(CHIP_BLUE_BG))
    } else {
        egui::Button::new(label)
    }
}

/// What the toolbar's 发布到组织 / 提交新版本 seat
/// will package when it fires (line YH — the road's four object
/// kinds, user ruling 2026-12-07 13:20): an index (from
/// #20, or from the showroom, where the target is the
/// presentation's anchored index and commit), a module
/// (from the #30 wall — its standing resolution, frozen),
/// or one named version of a module (from #31 — that
/// version, frozen; the dialog title rides along, built
/// from the face's own snapshot).
enum SubmitObject {
    Index {
        index_id: String,
        commit_id: Option<String>,
    },
    Module {
        module_id: String,
    },
    Version {
        module_id: String,
        version_id: String,
        title: String,
    },
}

impl App {
    pub(super) fn index_toolbar(&mut self, ui: &mut egui::Ui) {
        let on_index = self.page == Page::Index;
        // Toolbar Swap seat, deck-detail mode (user ruling
        // 2026-12-04, 乙案): the seat is a standing toolbar
        // resident like 主页 — on a deck detail it renders
        // in detail mode and takes the switch over from the
        // detail toolbar's own Swap slot, which is retired.
        // The open deck's switch state is read once here,
        // like the index probe below: its standing view
        // language, its own language, the probe's available
        // languages and the pending-reorder gate.
        let deck_detail = self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Deck(_));
        let deck_view_lang = if deck_detail {
            match self.showroom.stack.top() {
                SrFrame::Deck(d) => d.view_lang.clone(),
                _ => None,
            }
        } else {
            None
        };
        let deck_switched = deck_view_lang.is_some();
        let deck_own = if deck_detail {
            match self.showroom.stack.top() {
                // A canonical deck (line SR1-e) reports the
                // own language its probe captured: a switch
                // replaces the frame's canon_entries, so the
                // item itself no longer names the language
                // the way back returns to. Legacy decks
                // never set `lang_own` and read their own
                // language off the item as before.
                SrFrame::Deck(d) => d
                    .lang_own
                    .clone()
                    .unwrap_or_else(|| deck_own_lang(&d.item)),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let deck_cur_lang = deck_view_lang.clone().unwrap_or_else(|| deck_own.clone());
        let deck_src_ok = deck_detail
            && matches!(self.showroom.stack.top(), SrFrame::Deck(d) if d.lang_canon);
        let deck_avail = if deck_detail {
            match self.showroom.stack.top() {
                SrFrame::Deck(d) => d.lang_avail.clone(),
                _ => None,
            }
        } else {
            None
        };
        let deck_reorder = deck_detail
            && match self.showroom.stack.top() {
                SrFrame::Deck(d) => deck_reorder_changed(d),
                _ => false,
            };
        // The deck menu's languages in global priority
        // order. While switched, the deck's own language
        // is always present — it is the way back, even if
        // a later probe's union lost it.
        let mut deck_langs: Vec<String> = deck_avail.clone().unwrap_or_default();
        {
            let prio = self.lang_priority_codes();
            deck_langs
                .sort_by_key(|c| prio.iter().position(|p| p == c).unwrap_or(usize::MAX));
        }
        deck_langs.dedup();
        if deck_switched && !deck_own.is_empty() && !deck_langs.contains(&deck_own) {
            deck_langs.insert(0, deck_own.clone());
        }
        let deck_foreign = deck_langs.iter().any(|c| *c != deck_own);
        // Why the seat cannot open its menu on a deck
        // detail, when it cannot — the same gates the
        // retired slot named, in the same order.
        let deck_tip: Option<&'static str> = if !deck_detail {
            None
        } else if !deck_src_ok {
            Some("此演示的页面不可逐条对位，暂不可切换")
        } else if deck_avail.is_none() {
            Some("页面不在本地库，暂不可切换")
        } else if !deck_switched && !deck_foreign {
            Some("暂无其他语言的绑定页")
        } else if !deck_switched && deck_reorder {
            Some("请先另存或恢复未保存的页序调整")
        } else {
            None
        };
        // Toolbar Swap seat, product-detail mode (user
        // ruling 2026-12-04 22:58): the same standing
        // seat in detail mode, like the deck's — the
        // open product's switch state read once here.
        // The product holds no language of its own: the
        // standing presentation follows the global
        // preference, so the seat's standing language
        // IS the preference; while a switch stands, the
        // language captured at its apply (lang_stand)
        // joins the menu as the way back.
        let product_detail = self.page == Page::Products
            && matches!(self.products.stack.top(), ProductsFrame::Detail(_));
        let pd_view_lang = if product_detail {
            match self.products.stack.top() {
                ProductsFrame::Detail(d) => d.view_lang.clone(),
                _ => None,
            }
        } else {
            None
        };
        let pd_switched = pd_view_lang.is_some();
        let pd_stand = if product_detail {
            match self.products.stack.top() {
                ProductsFrame::Detail(d) => d.lang_stand.clone(),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let pd_cur_lang = pd_view_lang.clone().unwrap_or_else(|| self.pref_lang());
        let pd_src_ok = product_detail
            && matches!(self.products.stack.top(), ProductsFrame::Detail(d) if d.lang_src.is_some());
        let pd_avail = if product_detail {
            match self.products.stack.top() {
                ProductsFrame::Detail(d) => d.lang_avail.clone(),
                _ => None,
            }
        } else {
            None
        };
        let mut pd_langs: Vec<String> = pd_avail.clone().unwrap_or_default();
        {
            let prio = self.lang_priority_codes();
            pd_langs.sort_by_key(|c| prio.iter().position(|p| p == c).unwrap_or(usize::MAX));
        }
        pd_langs.dedup();
        if pd_switched && !pd_stand.is_empty() && !pd_langs.contains(&pd_stand) {
            pd_langs.insert(0, pd_stand.clone());
        }
        let pd_foreign = pd_langs.iter().any(|c| *c != pd_cur_lang);
        // Why the seat cannot open its menu on a product
        // detail, when it cannot — the deck seat's gates,
        // in the deck seat's order, in product wording.
        let pd_tip: Option<&'static str> = if !product_detail {
            None
        } else if !pd_src_ok {
            Some("此产品的材料不可逐条对位，暂不可切换")
        } else if pd_avail.is_none() {
            Some("材料不在本地库，暂不可切换")
        } else if !pd_switched && !pd_foreign {
            Some("暂无其他语言的绑定页")
        } else {
            None
        };
        // 发起合并 seat (toolbar fix 2026-12-12, user
        // ruling: 接通）: one seat, the current face's
        // merge — the open index's branch merge on #20,
        // module merge arming on the #30 wall, version
        // merge on #31. Direction is uniform: the
        // selected object is the source / consumed side.
        // Every arm spends an existing flow; nothing here
        // merges by itself.
        enum MergeSeat {
            Index,
            Version {
                unit_id: String,
                consumed_id: String,
                others: Vec<(String, String)>,
            },
            None(&'static str),
        }
        let merge_seat = if on_index {
            if self.index.canonical_selected_id.is_some() {
                MergeSeat::Index
            } else {
                MergeSeat::None(tr("先打开一个索引"))
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(_) => {
                    MergeSeat::None(tr("请剪切来源模块，再打开目标模块粘贴"))
                }
                ContentFrame::Unit(st) => match st
                    .canonical
                    .as_ref()
                    .filter(|cu| cu.found)
                    .and_then(|cu| cu.selected().map(|v| (cu, v)))
                {
                    Some((cu, version)) if cu.versions.len() > 1 => {
                        MergeSeat::Version {
                            unit_id: st.unit_id.clone(),
                            consumed_id: version.id.clone(),
                            others: cu
                                .versions
                                .iter()
                                .filter(|v| v.id != version.id)
                                .map(|v| {
                                    let label = if v.name.trim().is_empty() {
                                        v.label()
                                    } else {
                                        format!("{} · {}", v.display_name(), v.label())
                                    };
                                    (v.id.clone(), label)
                                })
                                .collect(),
                        }
                    }
                    Some(_) => MergeSeat::None(tr("该模块只有一个版本")),
                    None => MergeSeat::None(tr("先选中一个版本")),
                },
            }
        } else {
            MergeSeat::None("")
        };
        let merge_active = matches!(&merge_seat, MergeSeat::Index)
            && self.index.canonical_merge.is_some();
        // 更多操作 seat (toolbar fix 2026-12-12, user
        // ruling: 接通）: the legacy index-detail menu died
        // with its face (line I-2); the seat now carries
        // the current context's existing operations — the
        // index manage four on #20, the module wall's
        // open / rename on #30/#31, the deck detail
        // toolbar's save / land / copy on the showroom.
        // No new capability: every item spends the same
        // state or helper its home face spends.
        enum MoreSeat {
            Index(String),
            Module { id: String, wall: bool },
            Deck(Value),
            None(&'static str),
        }
        let more_seat = if on_index {
            match self
                .index
                .canonical_selected_id
                .clone()
                .or_else(|| self.index.canonical_wall_selected_id.clone())
            {
                Some(id) => MoreSeat::Index(id),
                None => MoreSeat::None("先选中一个索引"),
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(_) => {
                    if self.build_index.is_some() {
                        MoreSeat::None("选择会话中暂不可用")
                    } else if effective_selection(
                        &self.content.module_selected_id,
                        &self.content.module_multi,
                    )
                    .len()
                        > 1
                    {
                        MoreSeat::None("先只选中一个模块")
                    } else {
                        match effective_selection(
                            &self.content.module_selected_id,
                            &self.content.module_multi,
                        )
                        .into_iter()
                        .next()
                        {
                            Some(id) => MoreSeat::Module { id, wall: true },
                            None => MoreSeat::None("先选中一个模块"),
                        }
                    }
                }
                ContentFrame::Unit(st) => MoreSeat::Module {
                    id: st.unit_id.clone(),
                    wall: false,
                },
            }
        } else if self.page == Page::Showroom {
            let item = match self.showroom.stack.top() {
                SrFrame::Deck(d) => Some(d.item.clone()),
                SrFrame::History(page) => page.selection().cloned(),
                SrFrame::Wall => self.showroom.selected_card.as_ref().and_then(|id| {
                    self.local_showroom
                        .iter()
                        .find(|row| s(row, "id") == *id)
                        .cloned()
                }),
            };
            match item {
                Some(item) => MoreSeat::Deck(item),
                None => MoreSeat::None("先选中一个演示"),
            }
        } else {
            MoreSeat::None("")
        };
        // Submission seat (line XM1; the Publish seat's
        // successor — publish retired wholesale, user ruling
        // 2026-12-07 03:29; the target set widened to four
        // object kinds by line YH, user ruling 2026-12-07
        // 13:20): the object is the one the current face
        // presents, in the open-first-else-selection read the
        // faces' own seats use — the open or wall-selected
        // index on #20; the #30 wall's selected module; the
        // #31 face's selected version (formal only — the
        // packager refuses drafts, and the seat says so
        // before the dialog ever opens); the open or
        // wall-selected presentation on the showroom wall,
        // which is the item's anchored index and commit,
        // submittable only while THIS library holds that
        // index (the package is built from the local
        // library; an organization deck this machine does
        // not hold has nothing to package). On a face with
        // no submittable object the seat stands down, as the
        // retired seat did on every non-detail page.
        let on_content = self.page == Page::Content;
        let on_showroom = self.page == Page::Showroom;
        let on_submit_face = on_index || on_content || on_showroom;
        let (submit_object, submit_reason): (Option<SubmitObject>, &'static str) = if on_index {
            (
                self.index
                    .canonical_selected_id
                    .clone()
                    .or_else(|| self.index.canonical_wall_selected_id.clone())
                    .map(|index_id| SubmitObject::Index {
                        index_id,
                        commit_id: None,
                    }),
                tr("先打开一个索引"),
            )
        } else if on_content {
            match self.content.stack.top() {
                ContentFrame::Unit(st) => (
                    st.canonical.as_ref().and_then(|cu| {
                        if !cu.found {
                            return None;
                        }
                        let version = cu.selected()?;
                        if !version.is_formal() {
                            return None;
                        }
                        Some(SubmitObject::Version {
                            module_id: st.unit_id.clone(),
                            version_id: version.id.clone(),
                            title: format!(
                                "{} · {}",
                                s(&cu.module, "name"),
                                version.number.clone().unwrap_or_default()
                            ),
                        })
                    }),
                    tr("先选中一个正式版"),
                ),
                ContentFrame::Wall(_) => (
                    self.content
                        .module_selected_id
                        .clone()
                        .map(|module_id| SubmitObject::Module { module_id }),
                    tr("先选中一个模块"),
                ),
            }
        } else if on_showroom {
            let item = match self.showroom.stack.top() {
                SrFrame::Deck(d) => Some(d.item.clone()),
                SrFrame::History(page) => page.selection().cloned(),
                SrFrame::Wall => self.showroom.selected_card.as_ref().and_then(|id| {
                    self.local_showroom
                        .iter()
                        .find(|row| s(row, "id") == *id)
                        .cloned()
                }),
            };
            match item {
                Some(item) => {
                    let anchor = s(&item, "canon_index_id");
                    if anchor.is_empty() {
                        (None, tr("该演示没有新版内容可发布"))
                    } else if !self
                        .local
                        .as_ref()
                        .map(|l| l.holds_module_index(&anchor))
                        .unwrap_or(false)
                    {
                        (None, tr("该演示不在本地库"))
                    } else {
                        let commit_id = s(&item, "canon_commit_id");
                        // A presentation's anchor is its
                        // RELEASE tag, not an index: publish
                        // the source index at the release's
                        // fixed commit, so the dialog reads
                        // the index's own sources / title and
                        // the lineage names a real index. A
                        // detached release (source index gone)
                        // keeps the release anchor — the
                        // packager builds that fixed version
                        // directly (local_release_title).
                        let index_id = if anchor.starts_with("release_") {
                            self.local
                                .as_ref()
                                .and_then(|l| {
                                    l.store
                                        .lock()
                                        .unwrap()
                                        .release_source_index(&anchor)
                                        .ok()
                                        .flatten()
                                })
                                .unwrap_or(anchor)
                        } else {
                            anchor
                        };
                        (
                            Some(SubmitObject::Index {
                                index_id,
                                commit_id: if commit_id.is_empty() {
                                    None
                                } else {
                                    Some(commit_id)
                                },
                            }),
                            "",
                        )
                    }
                }
                None => (None, tr("先打开一个演示")),
            }
        } else {
            (None, "")
        };
        let submit_ready = submit_object.is_some();
        // The local-fix seat's target (line YN, user ruling
        // 2026-12-07 13:40): the submission seat's INDEX
        // object, read the same open-first-else-selection
        // way — and only on the index face, the one face
        // that read belongs to. Off the face the seat
        // stands disabled beside 发布到组织， the way the other
        // seats stand down off theirs.
        let fix_target: Option<String> = if on_index {
            self.index
                .canonical_selected_id
                .clone()
                .or_else(|| self.index.canonical_wall_selected_id.clone())
        } else {
            None
        };
        let fix_ready = fix_target.is_some();
        let icons = ChromeIcons;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // 更多操作 (toolbar fix 2026-12-12): the menu
            // is the current context's existing operations
            // (see more_seat above); off-context it stands
            // greyed with the reason, the toolbar's
            // standing three-state rule.
            enum MorePick {
                IndexManage(crate::index::CanonicalIndexManageKind),
                ModuleOpen,
                ModuleRename,
                DeckSave,
                DeckLand,
                DeckCopy,
            }
            let mut more_pick: Option<MorePick> = None;
            match &more_seat {
                MoreSeat::None(reason) if !reason.is_empty() => {
                    icons.tool_with_tip(
                        ui,
                        ChromeIcon::More,
                        "更多操作",
                        reason,
                        false,
                        false,
                        true,
                    );
                }
                MoreSeat::None(_) => {
                    icons.tool(ui, ChromeIcon::More, "更多操作", false, false, true);
                }
                MoreSeat::Index(_) => {
                    let resp =
                        icons.tool(ui, ChromeIcon::More, "更多操作", true, false, true);
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_min_width(160.0);
                        use crate::index::CanonicalIndexManageKind as Kind;
                        for (label, kind) in [
                            ("重命名", Kind::Rename),
                            ("编辑备注", Kind::Note),
                            ("移动到文件夹", Kind::MoveFolder),
                            ("删除索引", Kind::Delete),
                        ] {
                            if ui.button(label).clicked() {
                                more_pick = Some(MorePick::IndexManage(kind));
                                ui.close();
                            }
                        }
                    });
                }
                MoreSeat::Module { wall, .. } => {
                    let resp =
                        icons.tool(ui, ChromeIcon::More, "更多操作", true, false, true);
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_min_width(160.0);
                        if *wall && ui.button("打开详情").clicked() {
                            more_pick = Some(MorePick::ModuleOpen);
                            ui.close();
                        }
                        if ui.button("重命名…").clicked() {
                            more_pick = Some(MorePick::ModuleRename);
                            ui.close();
                        }
                    });
                }
                MoreSeat::Deck(item) => {
                    // The deck detail toolbar's gates,
                    // verbatim: save-to-library and landing
                    // are organization-deck roads, copy
                    // needs a local deck or the organization.
                    let item_id = s(item, "id");
                    let in_library = self.library_refs.iter().any(|e| {
                        s(e, "item_kind") == "showroom" && s(e, "item_id") == item_id
                    });
                    let from_org = self.org_online()
                        && !Self::is_history_ref(item)
                        && !item_id.contains('@')
                        && !item_id.is_empty()
                        && !self
                            .local_showroom
                            .iter()
                            .any(|row| s(row, "id") == item_id);
                    let local_deck = self.showroom_is_local(&item_id);
                    let resp =
                        icons.tool(ui, ChromeIcon::More, "更多操作", true, false, true);
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_min_width(160.0);
                        if ui
                            .add_enabled(
                                from_org && !in_library,
                                egui::Button::new("收藏到我的库（跟随来源）"),
                            )
                            .clicked()
                        {
                            more_pick = Some(MorePick::DeckSave);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                !local_deck && from_org,
                                egui::Button::new("落地到本地库"),
                            )
                            .clicked()
                        {
                            more_pick = Some(MorePick::DeckLand);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                local_deck || self.org_online(),
                                egui::Button::new("复制为新演示"),
                            )
                            .clicked()
                        {
                            more_pick = Some(MorePick::DeckCopy);
                            ui.close();
                        }
                    });
                }
            }
            if let Some(pick) = more_pick {
                match (pick, &more_seat) {
                    (MorePick::IndexManage(kind), MoreSeat::Index(index_id)) => {
                        // The manage dialog snapshots the
                        // index's stored fields at open
                        // time (line DF4) — the same list
                        // read the canonical face opens it
                        // from, spent on the pick.
                        let record = self
                            .call_work("GET", "/v1/module-indexes", None)
                            .ok()
                            .and_then(|v| {
                                v.get("indexes")
                                    .and_then(Value::as_array)
                                    .cloned()
                            })
                            .and_then(|indexes| {
                                indexes
                                    .into_iter()
                                    .find(|ix| s(ix, "id") == *index_id)
                            });
                        match record {
                            Some(record) => {
                                self.index.canonical_index_manage =
                                    Some(crate::index::CanonicalIndexManage {
                                        index_id: index_id.clone(),
                                        kind,
                                        name: s(&record, "name"),
                                        folder_id: s(&record, "folder_id"),
                                        note: s(&record, "note"),
                                        delete_ids: Vec::new(),
                                    });
                            }
                            None => {
                                self.msg = "索引已不存在".to_string();
                            }
                        }
                    }
                    (MorePick::ModuleOpen, MoreSeat::Module { id, .. }) => {
                        self.content.module_selected_id = Some(id.clone());
                        self.open_unit_detail(id);
                    }
                    (MorePick::ModuleRename, MoreSeat::Module { id, .. }) => {
                        // The wall rename dialog's snapshot
                        // (id + name draft + the description
                        // the write carries back), read off
                        // the module list like the wall's
                        // own menu pick.
                        let record = self
                            .call_work("GET", "/v1/modules", None)
                            .ok()
                            .and_then(|v| {
                                v.get("modules")
                                    .and_then(Value::as_array)
                                    .cloned()
                            })
                            .and_then(|modules| {
                                modules.into_iter().find(|m| s(m, "id") == *id)
                            });
                        match record {
                            Some(record) => {
                                self.content.module_rename = Some((
                                    id.clone(),
                                    s(&record, "name"),
                                    s(&record, "description"),
                                ));
                            }
                            None => {
                                self.msg = "模块已不存在".to_string();
                            }
                        }
                    }
                    (MorePick::DeckSave, MoreSeat::Deck(item)) => {
                        self.save_showroom_to_library(item);
                    }
                    (MorePick::DeckLand, MoreSeat::Deck(item)) => {
                        self.land_presentation(item);
                    }
                    (MorePick::DeckCopy, MoreSeat::Deck(item)) => {
                        self.copy_presentation(item);
                    }
                    _ => {}
                }
            }
            if on_index {
                let detail = self.index.canonical_selected_id.is_some();
                let editable = !detail || (self.index.history().is_none()
                    && !self.index.viewing_pins() && self.index.canonical_compare.is_none());
                if icons.tool(ui, ChromeIcon::Tag, "打 Tag", fix_ready && editable, false, true).clicked() {
                    if let Some(index_id) = &fix_target {
                        let branch = if detail { self.index.canonical_branch.as_str() } else { "main" };
                        let body = serde_json::json!({"branch": branch});
                        self.msg = match self.call_work("POST", &format!("/v1/module-indexes/{index_id}/tags"), Some(body)) {
                            Ok(v) if v["tag"].is_string() => format!("已创建历史版本 {}", s(&v, "tag")),
                            Ok(_) => "未确认 Tag 创建结果，请刷新提交图".into(),
                            Err(e) => e,
                        };
                        ui.ctx().request_repaint();
                    }
                }
            }
            let mut merge_version_pick: Option<String> = None;
            let merge = match &merge_seat {
                MergeSeat::None(reason) if !reason.is_empty() => icons.tool_with_tip(
                    ui,
                    ChromeIcon::Merge,
                    tr("发起合并"),
                    reason,
                    false,
                    false,
                    true,
                ),
                MergeSeat::None(_) => {
                    icons.tool(ui, ChromeIcon::Merge, tr("发起合并"), false, false, true)
                }
                MergeSeat::Version { others, .. } => {
                    let resp =
                        icons.tool(ui, ChromeIcon::Merge, tr("发起合并"), true, false, true);
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_min_width(180.0);
                        ui.label(tr("将当前版本合并到…"));
                        ui.separator();
                        for (id, label) in others {
                            if ui.button(label).clicked() {
                                merge_version_pick = Some(id.clone());
                                ui.close();
                            }
                        }
                    });
                    resp
                }
                _ => icons.tool(
                    ui,
                    ChromeIcon::Merge,
                    tr("发起合并"),
                    true,
                    merge_active,
                    true,
                ),
            }
            .clicked();
            if merge {
                match &merge_seat {
                    MergeSeat::Index => {
                        // Already on the merge face: leave
                        // the picked source / resolutions
                        // standing.
                        if self.index.canonical_merge.is_none() {
                            self.open_canonical_merge_face();
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(subject_id), MergeSeat::Version {
                unit_id,
                consumed_id,
                ..
            }) = (merge_version_pick, &merge_seat)
            {
                match self.merge_version_into(&subject_id, consumed_id) {
                    Ok(msg) => {
                        self.msg = msg;
                        self.reload_canonical_frame(unit_id);
                    }
                    Err(e) => {
                        self.msg = format!("{}：{e}", tr("合并失败"));
                    }
                }
            }
            // The submission seat (line XM1): the retired
            // Publish seat's place and icon, renamed and wired
            // — the click is collected here and spent with the
            // other seats' picks below. The Push seat that
            // stood beside it (「提交到演示」, a standing grey
            // seat with no consumer) is deleted: one seat, one
            // action — submit the current face's object (line
            // YH: an index, a presentation, a module, or one
            // version of a module) to the organization for
            // review.
            // With no face selection the seat opens the
            // create picker instead of standing grey (line
            // T7): choosing the index or presentation is
            // part of creating, not a precondition for the
            // entry. Off the submission faces it stands
            // down as before; no seat is added or removed.
            let submit_tip = if submit_ready {
                if on_index || on_showroom {
                    tr("发布到组织演示厅：提交审核，审核通过后由管理员上架（以状态为准）")
                } else {
                    tr("提交当前选中对象的新版本，提交后进入审批")
                }
                .to_string()
            } else if submit_reason.is_empty() {
                tr("发布到组织：选择要发布的索引或演示").to_string()
            } else {
                tr("发布到组织：选择要发布的索引或演示（{reason}）")
                    .replace("{reason}", submit_reason)
            };
            let submit = if on_submit_face {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Publish,
                    if on_index || on_showroom {
                        tr("发布到组织")
                    } else {
                        tr("投稿")
                    },
                    &submit_tip,
                    true,
                    false,
                    true,
                )
            } else {
                icons.tool(ui, ChromeIcon::Publish, tr("投稿"), false, false, true)
            }
            .clicked();
            // The local-fix seat (line YN, user ruling
            // 2026-12-07 13:40): the local presentation
            // seat stands beside the organization seat as
            // a peer icon — same bar, same form, a
            // different road. Publishing pushes the index
            // to the organization for review; this one
            // freezes it into a local presentation in
            // the local collection and never leaves the
            // machine, so no org gate stands on it. The
            // seat moved here from the index-detail header
            // pill cluster, where line YH first landed it.
            // Labels are the user's 2026-12-23 ruling:
            // the adjacent pair reads as the organization
            // road and the local road, with the long tip
            // carrying the never-leaves-the-machine part.
            let fix = if fix_ready || !on_index {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Fix,
                    tr("发布到演示"),
                    tr("发布到演示：冻结为本机演示，存入「我的」，不出本机"),
                    fix_ready,
                    false,
                    true,
                )
            } else {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Fix,
                    tr("发布到演示"),
                    tr("发布到演示：先打开一个索引（冻结为本机演示，不出本机）"),
                    false,
                    false,
                    true,
                )
            }
            .clicked();
            // Language switch (langswitch line B): the
            // Swap button + language menu. The button face
            // never names the current language — the known
            // cost of the tool-row placement (user ruling
            // 2026-12-03) — the menu highlights the standing
            // language's row, and each row's hover carries
            // its coverage. While
            // a switched view stands this button stays
            // live (active face): it is the way back. The
            // index-level seats above grey out while
            // switched; the entry wall's own writes stay
            // live (user ruling 2026-12-05 12:43).
            //
            // Preference line (language spec 2026-12-06
            // §四, line L1 — superseding the 2026-12-04
            // \"one pick, two effects\" promotion): this seat
            // is the Swap button on EVERY page, and every
            // pick writes the ONE global content-language
            // preference — a single-value setting; the write
            // never reorders the content-language list and
            // never touches the base-language table. With an
            // index or deck detail open the pick ALSO runs
            // that face's own temporary switch (the old
            // faces' own chain, theirs until phase 6): the
            // switch is the face's, the preference write is
            // the seat's, and neither reorders anything.
            // The deck detail toolbar's own Swap slot stays
            // retired, so this seat is the deck page's only
            // one, and it stays up under the view slots as
            // well. Everywhere else the seat is the
            // preference's own entry: the menu lists the
            // content-language list with the standing
            // preference's row highlighted, and a pick only
            // writes the preference — plus, when a module
            // detail stands open underneath, re-lands it by
            // the new preference.
            let mut deck_pick: Option<Option<String>> = None;
            let mut pd_pick: Option<Option<String>> = None;
            let mut pref_pick: Option<String> = None;
            let mut global_pick: Option<String> = None;
            if deck_detail {
                let swap = if let Some(tip) = deck_tip {
                    icons.tool_with_tip(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        tip,
                        false,
                        deck_switched,
                        true,
                    )
                } else {
                    icons.tool(ui, ChromeIcon::Swap, "切换语言", true, deck_switched, true)
                };
                if deck_tip.is_none() {
                    egui::Popup::menu(&swap).show(|ui| {
                        ui.set_min_width(156.0);
                        for code in &deck_langs {
                            let name = self.lang_list_name(code);
                            if ui.add(swap_lang_row(name, *code == deck_cur_lang)).clicked() {
                                // One pick, two effects:
                                // the deck switch below,
                                // and the pick's write of
                                // the global content-language
                                // preference (line L1: a
                                // single-value write — the
                                // 2026-12-04 promotion's
                                // list reorder is retired
                                // by the 2026-12-06 spec).
                                pref_pick = Some(code.clone());
                                deck_pick = Some(if *code == deck_own {
                                    None
                                } else {
                                    Some(code.clone())
                                });
                                ui.close();
                            }
                        }
                    });
                }
            } else if product_detail {
                let swap = if let Some(tip) = pd_tip {
                    icons.tool_with_tip(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        tip,
                        false,
                        pd_switched,
                        true,
                    )
                } else {
                    icons.tool(ui, ChromeIcon::Swap, "切换语言", true, pd_switched, true)
                };
                if pd_tip.is_none() {
                    egui::Popup::menu(&swap).show(|ui| {
                        ui.set_min_width(156.0);
                        for code in &pd_langs {
                            let name = self.lang_list_name(code);
                            if ui.add(swap_lang_row(name, *code == pd_cur_lang)).clicked() {
                                // One pick, two effects:
                                // the product switch below,
                                // and the pick's write of
                                // the global content-language
                                // preference (line L1: a
                                // single-value write, no
                                // list reorder). A pick that
                                // changes no switch state
                                // (the standing row while
                                // unswitched, the current
                                // row while switched) only
                                // writes the preference.
                                pref_pick = Some(code.clone());
                                if pd_switched && *code == pd_stand {
                                    pd_pick = Some(None);
                                } else if *code != pd_cur_lang {
                                    pd_pick = Some(Some(code.clone()));
                                }
                                ui.close();
                            }
                        }
                    });
                }
            } else {
                let pairs = self.content_language_pairs();
                if pairs.len() < 2 {
                    icons.tool_with_tip(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        "内容语言清单中暂无其他语言",
                        false,
                        false,
                        true,
                    );
                } else {
                    let swap = icons.tool(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        true,
                        false,
                        true,
                    );
                    egui::Popup::menu(&swap).show(|ui| {
                        ui.set_min_width(156.0);
                        for (code, name) in &pairs {
                            let standing = *code == self.pref_lang();
                            if ui.add(swap_lang_row(name.clone(), standing)).clicked() {
                                global_pick = Some(code.clone());
                                ui.close();
                            }
                        }
                    });
                }
            }
            if let Some(pick) = deck_pick {
                if pick != deck_view_lang {
                    self.deck_lang_switch(pick);
                }
            }
            if let Some(pick) = pd_pick {
                if pick != pd_view_lang {
                    self.pd_lang_switch(pick);
                }
            }
            if let Some(code) = pref_pick {
                self.set_content_language_preference(&code);
            }
            if let Some(code) = global_pick {
                // Wall language-follow (user ruling
                // 2026-12-04): a preference write that
                // actually moves the preference
                // invalidates the walls' presentations —
                // covers retire and the wall lists
                // re-read, so #10–#14 / #20 present the
                // new preference in place. The detail
                // seat above (pref_pick) deliberately
                // does NOT come through here: a detail
                // face's own preference write re-derives
                // its own presentation, and the walls pick
                // the change up on their next ordinary
                // re-read rather than double-firing.
                let pref_before = self.pref_lang();
                if self.set_content_language_preference(&code) {
                    let pref_after = self.pref_lang();
                    if pref_after != pref_before {
                        self.on_content_language_preference_changed();
                    }
                }
            }
            if submit {
                // The gates stand at the seat, in review.rs's
                // posture: they speak through msg, and only a
                // gated-through click arms the dialog. The
                // dialog itself is the canonical face's state;
                // arming it here opens it over the current
                // face, whichever of the four object faces
                // (line YH) the seat fired on — the index face
                // renders it in place, the shell's overlay
                // renders it over the others. An index target
                // names its source commit explicitly (the
                // showroom anchor, the opened history commit,
                // or the detail head); the dialog's source
                // list preserves that choice, and only the
                // pins face / an unnamed caller defaults to
                // the published board (seats.rs).
                let gate = match &submit_object {
                    Some(SubmitObject::Module { .. })
                    | Some(SubmitObject::Version { .. }) => "提交新版本",
                    _ => "发布到组织",
                };
                if self.require_org_online(gate) && self.need_identity(gate) {
                    match &submit_object {
                        Some(SubmitObject::Index {
                            index_id,
                            commit_id,
                        }) => {
                            let mut selected = commit_id.clone();
                            // History face with no version opened,
                            // or compare mode: refuse like the
                            // 发布到演示 seat instead of silently
                            // defaulting to the branch head
                            // (audit B2).
                            let mut history_unselected = false;
                            if on_index && self.index.canonical_selected_id.as_deref() == Some(index_id.as_str())
                                && !self.index.viewing_pins() {
                                if let Some(id) = self.index.history() {
                                    if !id.is_empty() && self.index.canonical_compare.is_none() {
                                        selected = Some(id.clone());
                                    } else {
                                        history_unselected = true;
                                    }
                                } else if self.index.canonical_compare.is_some() {
                                    history_unselected = true;
                                }
                            }
                            if history_unselected {
                                self.msg = "请先打开一个历史版本".into();
                            }
                            if !history_unselected && selected.is_none() && self.index.canonical_selected_id.as_deref() == Some(index_id.as_str()) {
                                let branch = self.index.canonical_branch.clone();
                                let path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
                                match self.call_work("GET", &path, None) {
                                    Ok(h) => {
                                        selected = Some(s(&h["head"], "id"))
                                            .filter(|id| !id.is_empty());
                                        if selected.is_none() {
                                            self.msg =
                                                "当前分支没有可发布的提交，请先保存".into();
                                        }
                                    }
                                    Err(e) => {
                                        self.msg =
                                            format!("当前分支读取失败，暂不能发布：{e}");
                                    }
                                }
                            }
                            if !history_unselected
                                && (selected.is_some()
                                    || self.index.canonical_selected_id.as_deref()
                                        != Some(index_id.as_str()))
                            {
                                self.canonical_open_submission(index_id, selected);
                            }
                        }
                        Some(SubmitObject::Module { module_id }) => {
                            self.canonical_open_submission_module(module_id);
                        }
                        Some(SubmitObject::Version {
                            module_id,
                            version_id,
                            title,
                        }) => {
                            self.canonical_open_submission_version(
                                module_id,
                                version_id,
                                title.clone(),
                            );
                        }
                        None => {
                            // Nothing selected (line T7):
                            // the create picker chooses the
                            // index or presentation first,
                            // then the same dialog arms.
                            self.canonical_open_submission_pick();
                        }
                    }
                }
            }
            if fix {
                // No gates (line YH's discipline, kept by
                // line YN): the freeze and the showroom
                // filing are purely local — the helper is
                // the canonical face's own, shared verbatim.
                if let Some(index_id) = &fix_target {
                    self.fix_index_local_presentation(index_id);
                }
            }
            // AI translation seat (user ruling 2026-12-04):
            // one standing toolbar button beside this Swap
            // seat — the current selection decides the
            // objects, the seat's own language menu decides
            // this run's target language.
            self.translate_toolbar_seat(ui, icons);
            // 人工复核 seat (user ruling 2026-12-04): the
            // same selection model as the translation seat —
            // a click flips every target version's review
            // mark individually.
            self.review_toolbar_seat(ui, icons);
            // Split-out seat (retire batch 5, user ruling
            // 2026-12-12): the canonical rebuild of 拆出为
            // 独立模块 — a standing toolbar resident beside
            // the translation / review seats, lit only over
            // a Canon #105 light's current page.
            self.split_out_toolbar_seat(ui, icons);
            tool_vsep(ui);
        });
    }
}

impl App {
    /// The toolbar's split-out seat (retire batch 5, user
    /// ruling 2026-12-12): 拆出为独立模块 rebuilt on the
    /// canonical model — the #105 current page becomes a
    /// standalone module. The legacy seat (the language
    /// rail's 拆出, Unit lights only) stands untouched
    /// until its own retirement slice; this seat is the
    /// Canon light's. A standing resident beside the
    /// translation / review seats on every page the
    /// toolbar renders: lit only while the top overlay is
    /// a Canon #105 light and the local library is open
    /// (the split is a local-library write), greyed with
    /// the reason on hover otherwise — the toolbar's
    /// standing three-state rule. A click raises the
    /// standard confirmation; only its affirmative answer
    /// spends the page reference captured here.
    pub(crate) fn split_out_toolbar_seat(
        &mut self,
        ui: &mut egui::Ui,
        icons: ChromeIcons,
    ) {
        // The current page's reference, read off the top
        // overlay: a Canon light keys its canon_notes by
        // (version id, slot), and sync_to keeps `slot` on
        // the shown page, so the pair names exactly the
        // page on stage. Any other top overlay (no light,
        // a Unit / Deck light, a dialog above the light)
        // leaves the seat without an object.
        let target: Option<(String, String)> = match self.overlays.last() {
            Some(Overlay::Light(light))
                if matches!(light.ctx, LightCtx::Canon) =>
            {
                let version_id = s(&light.version, "id");
                light
                    .canon_notes
                    .get(&(version_id, light.slot))
                    .filter(|r| !r.reference_id.is_empty())
                    .map(|r| (r.reference_id.clone(), r.title.clone()))
            }
            _ => None,
        };
        let Some((reference_id, title)) = target else {
            icons.tool_with_tip(
                ui,
                ChromeIcon::Split,
                "拆出为独立模块",
                "在 #105 打开模块页面后可拆出当前页",
                false,
                false,
                true,
            );
            return;
        };
        if self.local.is_none() {
            icons.tool_with_tip(
                ui,
                ChromeIcon::Split,
                "拆出为独立模块",
                "本地库未打开",
                false,
                false,
                true,
            );
            return;
        }
        if icons
            .tool(ui, ChromeIcon::Split, "拆出为独立模块", true, false, true)
            .clicked()
        {
            // Two tr() lines joined by the newline: a source
            // string with an embedded newline can never be a
            // TSV catalog key, so the one-literal form rendered
            // Chinese in the English UI (i18n test batch
            // 2026-12-23). The Chinese rendering is unchanged.
            let body = if title.is_empty() {
                format!(
                    "{}\n{}",
                    tr("将当前页拆出为独立模块？"),
                    tr("新模块将进入 #30 未分类，原模块保留不变。")
                )
            } else {
                format!(
                    "{}\n{}",
                    craft_i18n::fmt(
                        tr("将当前页《{title}》拆出为独立模块？"),
                        &[("title", &title)],
                    ),
                    tr("新模块将进入 #30 未分类，原模块保留不变。")
                )
            };
            self.overlays.push(Overlay::Confirm(ConfirmState {
                title: tr("拆出为独立模块").into(),
                body,
                confirm_label: tr("拆出").into(),
                danger: false,
                action: ConfirmAction::SplitOutCurrentPage { reference_id },
            }));
        }
    }

    /// Spend the split-out confirmation (retire batch 5):
    /// the captured page reference through the from-refs
    /// per-page route — one new single-page module
    /// referencing the same page entity, filed with an
    /// empty folder_id, which the dispatch reads as #30
    /// 未分类 (no group_id rides along, so the default
    /// group files it). The source version and its
    /// reference are untouched, so the open light stands
    /// as it was; no wall refresh is owed either — the
    /// #30 wall re-reads its module list every frame
    /// (module_workspace_ui), the same discipline
    /// deckbar_blocks_from_refs spends this route under:
    /// the toast is the whole receipt.
    pub(crate) fn split_out_current_page(&mut self, reference_id: &str) {
        let body = json!({
            "reference_ids": [reference_id],
            "mode": "per_page",
            "folder_id": "",
        });
        match self.call_work("POST", "/v1/page-ref-ops/from-refs", Some(body)) {
            Ok(resp) => {
                let name = resp
                    .get("modules")
                    .and_then(Value::as_array)
                    .and_then(|modules| modules.first())
                    .map(|m| s(&m["module"], "name"))
                    .unwrap_or_default();
                self.msg = if name.is_empty() {
                    tr("已拆出为独立模块").to_string()
                } else {
                    craft_i18n::fmt(
                        tr("已拆出为独立模块《{name}》"),
                        &[("name", &name)],
                    )
                };
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("拆出失败"));
            }
        }
    }
}

pub(super) fn main_index_pairs(
    folders: &[Value],
) -> std::collections::HashSet<(String, String)> {
    folders
        .iter()
        .filter_map(|f| {
            let mid = s(f, "main_index_id");
            if mid.is_empty() {
                None
            } else {
                Some((s(f, "id"), mid))
            }
        })
        .collect()
}

/// Resolve the slash-separated display path of a folder from `folders`.
pub(super) fn resolve_folder_path(
    folders: &[Value],
    folder_id: &str,
    priority: &[String],
) -> String {
    if folder_id.is_empty() {
        return String::new();
    }
    let Some(item) = folders.iter().find(|f| s(f, "id") == folder_id) else {
        return String::new();
    };
    let preset = s(item, "path");
    if !preset.is_empty() {
        return preset;
    }
    let mut names = vec![crate::content_light::obj_name_resolved(item, "name", None, priority)];
    let mut parent = item["parent_id"].as_str();
    for _ in 0..folders.len() {
        let Some(next) = parent.and_then(|pid| folders.iter().find(|f| s(f, "id") == pid)) else {
            break;
        };
        names.push(crate::content_light::obj_name_resolved(next, "name", None, priority));
        parent = next["parent_id"].as_str();
    }
    names.reverse();
    names.join(" / ")
}

/// The group-header label of a folder: its ancestor
/// chain joined with "/" (a top-level folder shows its
/// bare name) — the hierarchy reads in the header text
/// itself now that the header drawing is flat at every
/// depth (user ruling 2026-12-05, superseding the
/// bare-name caliber of the same morning). Mirrors
/// `resolve_folder_path`'s walk, minus its preset-path
/// shortcut: the header caliber is the name chain.
/// Shared with the canonical index list's sections
/// (line DF3): one caliber for every wall's header text.
pub(super) fn folder_chain_label(folders: &[Value], folder: &Value, priority: &[String]) -> String {
    let mut names = vec![crate::content_light::obj_name_resolved(
        folder,
        "name",
        None,
        priority,
    )];
    let mut parent = folder["parent_id"].as_str();
    for _ in 0..folders.len() {
        let Some(next) = parent.and_then(|pid| folders.iter().find(|f| s(f, "id") == pid)) else {
            break;
        };
        names.push(crate::content_light::obj_name_resolved(
            next,
            "name",
            None,
            priority,
        ));
        parent = next["parent_id"].as_str();
    }
    names.reverse();
    names.join("/")
}

/// Tree depth of a folder in `folders` (its ancestor
/// count), with a runaway guard against a cyclic parent
/// chain.
fn folder_tree_depth(folders: &[Value], folder_id: &str) -> usize {
    let mut depth = 0;
    let mut cur = folders
        .iter()
        .find(|f| s(f, "id") == folder_id)
        .map(|f| s(f, "parent_id"))
        .unwrap_or_default();
    while !cur.is_empty() && depth <= folders.len() {
        depth += 1;
        cur = folders
            .iter()
            .find(|f| s(f, "id") == cur)
            .map(|f| s(f, "parent_id"))
            .unwrap_or_default();
    }
    depth
}

/// The group-header extras of one section key: the
/// folder's note for the header's note slot (`None` for
/// the pseudo sections — the folder-less bucket and a
/// bucket whose folder is gone) and the folder's tree
/// depth. Shared with the canonical index list's
/// sections (line DF3).
pub(super) fn section_header_extras(folders: &[Value], key: &str) -> (Option<String>, usize) {
    if key == "__root__" {
        return (None, 0);
    }
    match folders.iter().find(|f| s(f, "id") == key) {
        Some(f) => (Some(s(f, "note")), folder_tree_depth(folders, key)),
        None => (None, 0),
    }
}

/// The folder set a filter anchor displays (the dual-state
/// caliber, user ruling 2026-12-04): the anchor's whole
/// subtree within one folder scope — the folder itself
/// plus every descendant — with each folder still
/// sectioned separately downstream. The "" 未分类 anchor
/// yields just the empty id, so folder-less items alone
/// pass (top-level folders carry parent_id "" too and are
/// NOT its children). An anchor whose folder has left the
/// table degrades to the singleton set. The one pure form
/// every wall shares (convergence batch 1, 2026-12-12 —
/// the index/content/App copies are deleted).
pub(super) fn folder_subtree(
    folders: &[Value],
    scope: &str,
    anchor: &str,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    set.insert(anchor.to_string());
    if anchor.is_empty() {
        return set;
    }
    let mut frontier = vec![anchor.to_string()];
    while let Some(parent) = frontier.pop() {
        for f in folders
            .iter()
            .filter(|f| s(f, "scope") == scope && s(f, "parent_id") == parent)
        {
            let id = s(f, "id");
            if set.insert(id.clone()) {
                frontier.push(id);
            }
        }
    }
    set
}

/// Section order ranks over the folder table: one scope's
/// folders in a stable `sort` order, walked depth-first
/// down the parent chain; a folder the walk never reaches
/// (a cyclic or orphaned parent chain) keeps its sorted
/// place at the end. The one pure form the sectioned
/// walls share (convergence batch 1, 2026-12-12).
pub(super) fn folder_rank(
    folders: &[Value],
    scope: &str,
) -> std::collections::HashMap<String, usize> {
    let mut scoped: Vec<&Value> = folders
        .iter()
        .filter(|f| s(f, "scope") == scope)
        .collect();
    scoped.sort_by_key(|f| i(f, "sort"));
    fn walk(folders: &[&Value], parent: &str, out: &mut Vec<String>) {
        for f in folders {
            if s(f, "parent_id") == parent {
                out.push(s(f, "id"));
                let id = s(f, "id");
                walk(folders, &id, out);
            }
        }
    }
    let mut order: Vec<String> = Vec::new();
    walk(&scoped, "", &mut order);
    for f in &scoped {
        let id = s(f, "id");
        if !order.contains(&id) {
            order.push(id);
        }
    }
    order
        .iter()
        .enumerate()
        .map(|(at, id)| (id.clone(), at))
        .collect()
}

/// One folder section of a sectioned wall: the shared
/// group header's data (key, ancestor-chain label, note
/// slot, tree depth) over the section's rows. The one
/// section shape the four sectioned walls share — #30
/// modules, #20 indexes, the plaza and #40 products
/// (convergence batch 4, 2026-12-12; each wall hand-rolled
/// the bucketing before, over the pure helpers batch 1
/// extracted). `note: None` marks a pseudo section (the
/// folder-less bucket, a dangling-folder bucket on the
/// walls that keep one) — no real folder stands behind
/// it, so no empty-folder placeholder paints for it.
pub(super) struct FolderSection {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) note: Option<String>,
    pub(super) depth: usize,
    pub(super) rows: Vec<Value>,
}

/// What a wall does with a row whose folder heads no
/// section — each wall's standing caliber, named by the
/// caller, never unified away.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DanglingFolders {
    /// Its own bucket after every known folder, headed by
    /// the caller's dangling head (#30 / #20: 「未分类」,
    /// or the chain label when the folder stands in the
    /// table under another scope).
    Separate,
    /// Folded into the folder-less bucket (plaza / #40:
    /// a gone folder's rows read as unfiled, never dropped
    /// from the wall).
    MergeRoot,
    /// Dropped with the folder-less rows (#40 under a
    /// folder anchor: only the anchor subtree's sections
    /// stand).
    Drop,
}

/// The per-wall calibers of `folder_sections`: the
/// folder-less bucket's key and label are each wall's
/// ruling （根目录 / 未分类 / 未分组）, as are empty-folder
/// admission and the dangling rule.
pub(super) struct FolderSectionSpec<'a> {
    pub(super) root_key: &'a str,
    pub(super) root_label: &'a str,
    pub(super) admit_empty: bool,
    pub(super) admit_root: bool,
    pub(super) dangling: DanglingFolders,
}

/// Bucket `items` into folder sections: the folder-less
/// bucket first (the sidebar tree's 未分类 seat — user
/// ruling 2026-12-12; only when it holds rows), then the
/// caller's `heads` in the order given (each wall's tree
/// order; empty heads stand or fall by `admit_empty`),
/// then any separate dangling buckets in first-seen
/// order. `folder_of` reads a row's folder; `dangling_head`
/// heads a separate bucket; `sort_rows` orders each
/// section's rows (the walls' seat calibers). Admission
/// filtering (a filter anchor's subtree) is the caller's:
/// it narrows `items` and `heads` before the call, in
/// each wall's own shape.
pub(super) fn folder_sections(
    items: &[Value],
    heads: Vec<FolderSection>,
    spec: &FolderSectionSpec,
    folder_of: impl Fn(&Value) -> String,
    dangling_head: impl Fn(&str) -> (String, Option<String>, usize),
    mut sort_rows: impl FnMut(&mut Vec<Value>),
) -> Vec<FolderSection> {
    let mut sections: Vec<FolderSection> = heads
        .into_iter()
        .map(|mut head| {
            head.rows = Vec::new();
            head
        })
        .collect();
    let head_at: std::collections::HashMap<String, usize> = sections
        .iter()
        .enumerate()
        .map(|(at, sec)| (sec.key.clone(), at))
        .collect();
    let mut root_rows: Vec<Value> = Vec::new();
    let mut dangling: Vec<FolderSection> = Vec::new();
    let mut dangling_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for item in items {
        let folder_id = folder_of(item);
        if folder_id.is_empty() {
            if spec.admit_root {
                root_rows.push(item.clone());
            }
        } else if let Some(&at) = head_at.get(&folder_id) {
            sections[at].rows.push(item.clone());
        } else {
            match spec.dangling {
                DanglingFolders::MergeRoot => {
                    if spec.admit_root {
                        root_rows.push(item.clone());
                    }
                }
                DanglingFolders::Drop => {}
                DanglingFolders::Separate => {
                    if let Some(&at) = dangling_at.get(&folder_id) {
                        dangling[at].rows.push(item.clone());
                    } else {
                        let (label, note, depth) = dangling_head(&folder_id);
                        dangling_at.insert(folder_id.clone(), dangling.len());
                        dangling.push(FolderSection {
                            key: folder_id,
                            label,
                            note,
                            depth,
                            rows: vec![item.clone()],
                        });
                    }
                }
            }
        }
    }
    sort_rows(&mut root_rows);
    let mut out: Vec<FolderSection> = Vec::new();
    if !root_rows.is_empty() {
        out.push(FolderSection {
            key: spec.root_key.to_string(),
            label: spec.root_label.to_string(),
            note: None,
            depth: 0,
            rows: root_rows,
        });
    }
    for mut sec in sections {
        sort_rows(&mut sec.rows);
        if spec.admit_empty || !sec.rows.is_empty() {
            out.push(sec);
        }
    }
    for mut sec in dangling {
        sort_rows(&mut sec.rows);
        out.push(sec);
    }
    out
}

/// The section heads of one folder scope in tree order —
/// the #30 / #20 walls' head source: every admitted
/// folder of the scope (a filter anchor's subtree narrows
/// them, as it narrows the rows), labelled by its
/// ancestor chain with the shared header extras.
pub(super) fn scope_section_heads(
    folders: &[Value],
    scope: &str,
    priority: &[String],
    visible: Option<&std::collections::HashSet<String>>,
) -> Vec<FolderSection> {
    let rank = folder_rank(folders, scope);
    let mut heads: Vec<FolderSection> = folders
        .iter()
        .filter(|f| s(f, "scope") == scope)
        .filter(|f| {
            let id = s(f, "id");
            !id.is_empty() && visible.is_none_or(|set| set.contains(&id))
        })
        .map(|f| {
            let id = s(f, "id");
            let (note, depth) = section_header_extras(folders, &id);
            FolderSection {
                label: folder_chain_label(folders, f, priority),
                note,
                depth,
                rows: Vec::new(),
                key: id,
            }
        })
        .collect();
    heads.sort_by_key(|sec| rank.get(&sec.key).copied().unwrap_or(usize::MAX));
    heads
}

/// Depth-first tree order over one scope's folder rows
/// (already filtered to the scope and sorted by `sort`):
/// children follow their parent, and a row the walk never
/// reaches (a cyclic or orphaned parent chain) keeps its
/// sorted place at the end. The one walk the sidebar
/// tree, the product wall, the plaza options and the
/// sync dialog share (convergence batch 1, 2026-12-12).
pub(super) fn folder_walk_order(rows: &[Value]) -> Vec<Value> {
    fn walk(rows: &[Value], parent: &str, out: &mut Vec<Value>) {
        for f in rows {
            if s(f, "parent_id") == parent {
                out.push(f.clone());
                let id = s(f, "id");
                walk(rows, &id, out);
            }
        }
    }
    let mut ordered: Vec<Value> = Vec::new();
    walk(rows, "", &mut ordered);
    for f in rows {
        if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
            ordered.push(f.clone());
        }
    }
    ordered
}

/// Tree depth of one folder row within its scope's rows
/// (its ancestor count, capped at 8 against a cyclic
/// parent chain) — the sidebar tree's standing caliber,
/// shared with the product wall and the plaza options
/// (convergence batch 1, 2026-12-12).
pub(super) fn folder_depth_of(folders: &[Value], f: &Value) -> usize {
    let mut d = 0;
    let mut cur = s(f, "parent_id");
    while !cur.is_empty() && d < 8 {
        d += 1;
        match folders.iter().find(|x| s(x, "id") == cur) {
            Some(p) => cur = s(p, "parent_id"),
            None => break,
        }
    }
    d
}
