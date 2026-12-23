//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(crate) fn showroom_body(&mut self, ui: &mut egui::Ui) {
        self.release_cover_picker(ui.ctx());
        // Frame-state take-out, same pattern as content/index.
        // The deck view carries its own header (title + icon
        // actions); no "演示厅" heading above it (James 2026-11-15).
        // A view-page switch the deck bar parked while a view
        // frame was closing (deck_page_pending): it lands once
        // the deck frame is back on top — the closing frame's
        // own arm below folds its state back first, so this
        // runs at most a frame after the click. A request
        // whose deck is gone (or no longer on top) dies here.
        if let Some((item_id, page)) = &self.deck_page_pending {
            match self.showroom.stack.top() {
                SrFrame::Deck(d) if s(&d.item, "id") == *item_id => {
                    let page = *page;
                    self.deck_page_pending = None;
                    match page {
                        DeckView::Normal => self.open_showroom_normal(),
                        DeckView::Notes => self.open_deck_notes(),
                        DeckView::Thumbnails => {}
                    }
                }
                SrFrame::Deck(_) | SrFrame::Wall => {
                    self.deck_page_pending = None;
                }
                _ => {}
            }
        }
        if matches!(self.showroom.stack.top(), SrFrame::Wall) {
            if self.showroom.releases.is_some() {
                self.release_browser(ui);
            } else {
                self.showroom_wall(ui);
            }
            return;
        }
        // #406 (user ruling 2026-12-01): the deck's
        // single-page preview is the content-side light,
        // hosted here the way the content / index bodies
        // host theirs. The deck frame stays on the stack
        // beneath the whole time, so closing the light lands
        // on the deck exactly as it was left — its selected
        // page kept live by the light's paging write-back,
        // no close-time fold.
        if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
            let light_pos = self.overlays.iter().rposition(|o| {
                matches!(o, Overlay::Light(l) if self.deck_light_matches(l))
            });
            if let Some(light_pos) = light_pos {
                let modal_above = light_pos + 1 < self.overlays.len();
                if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                    let next = ui
                        .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                        .inner;
                    if let Some(back) = next {
                        let at = light_pos.min(self.overlays.len());
                        self.overlays.insert(at, back);
                    }
                }
                return;
            }
        }
        // (The 普通视图 is the normal slot now, not a frame
        // over the deck — view slots phase 4. The workspace
        // dispatch renders the slot over this page, so this
        // body never runs under it.)
        // The 讲稿视图 is not a frame any more (view slots,
        // phase 2): the notes slot renders in workspace_ui
        // over whatever frame is current, and the deck frame
        // beneath stays exactly as it is while it is open.
        if let SrFrame::Deck(mut deck) = self.showroom.stack.replace_top(SrFrame::Wall) {
            self.showroom_deck(ui, &mut deck);
            if deck.paste_request {
                // Card-menu / seam-menu paste (old-tail
                // T1): the frame goes back first, then the
                // internal dispatch lands the payload in
                // this deck's working order at the anchor
                // the menu registered.
                deck.paste_request = false;
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.clip_paste_internal();
            } else if let Some(index) = deck.preview_request.take() {
                // #406 convergence (user ruling 2026-12-01):
                // the deck frame goes back first, then the
                // content-side light opens over it at the
                // requested page.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.open_deck_light(index);
            } else if let Some(page) = deck.page_request.take() {
                // A view-page switch from the title-row segctl:
                // the deck frame goes back first, then the
                // chosen page opens over it.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                match page {
                    DeckView::Normal => self.open_showroom_normal(),
                    DeckView::Notes => self.open_deck_notes(),
                    DeckView::Thumbnails => {}
                }
            } else if let Some(copy) = deck.jump_to.take() {
                // N4 「查看我的副本」 (S7, user ruling
                // 2026-11-30): the saved reorder copy's deck is
                // PUSHED over this frame, not swapped in — this
                // frame goes back first with its state intact,
                // and back / Esc pops the copy's deck to land
                // here again in one step.
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.push_showroom_deck(&copy);
            } else if let Some(show) = deck.history_request.take() {
                // A version-number click from the detail
                // title row, deferred until the frame is
                // back: an unsaved reorder asks first (the
                // prompt's affirmative opens the history,
                // cancelling leaves this frame and its
                // working order untouched); a clean deck
                // opens the history directly, which pops
                // this frame to the wall.
                let dirty = deck_reorder_changed(&deck);
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                if dirty {
                    self.confirm_discard_deck_reorder_to_history(show);
                } else {
                    self.open_release_history(&show);
                }
            } else if deck.closed && deck_reorder_changed(&deck) {
                // S6: this pop asks first too — no page sets the
                // closed flag today (drill-align D7), but the
                // guard belongs on every pop of a deck carrying
                // an unsaved reorder, not only the live one in
                // deckbar_back.
                deck.closed = false;
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
                self.confirm_discard_deck_reorder();
            } else if deck.closed {
                self.showroom.stack.pop();
            } else {
                self.showroom.stack.replace_top(SrFrame::Deck(deck));
            }
        }
    }

    /// sdInfo panel (T5): the four metadata fields of the
    /// user's definition — page count, version, submitter,
    /// visible scope — as a read-only overlay in the
    /// Confirm form. Converge batch 3: the centered
    /// Window is the standard modal now; it closes via
    /// the header close mark, the close button, the
    /// backdrop, or Esc (the overlay Esc chain still
    /// pops it first), like its siblings.
    pub(crate) fn deck_info_ui(&mut self, ui: &mut egui::Ui, st: DeckInfoState) -> Option<Overlay> {
        let mut close = false;
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("deck-info"),
                tr("演示稿信息"),
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(340.0),
            |ui| {
                ui.label(
                    egui::RichText::new(&st.title)
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                let mut rows: Vec<(&str, &String)> = vec![
                    ("页数", &st.pages),
                    ("来源索引", &st.source_index),
                ];
                if let Some(entries) = &st.entries {
                    rows.push(("条目", entries));
                }
                if let Some(languages) = &st.languages {
                    rows.push(("语言", languages));
                }
                rows.push(("发布版本", &st.version));
                rows.push(("提交人", &st.submitter));
                rows.push(("可见范围", &st.scope));
                egui::Grid::new("deck_info_grid")
                    .num_columns(2)
                    .spacing(egui::vec2(14.0, 5.0))
                    .show(ui, |ui| {
                        for (label, value) in rows {
                            ui.label(
                                egui::RichText::new(tr(label))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.label(
                                egui::RichText::new(value.as_str())
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.end_row();
                        }
                    });
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default(ui, tr("关闭")).clicked() {
                        close = true;
                    }
                });
            },
        );
        if dialog.should_close() || close {
            return None;
        }
        Some(Overlay::DeckInfo(st))
    }

    /// Back-reference to the source index of a showroom item
    /// (unified content model, user ruling 2026-11-25): the
    /// showroom holds a published index, not a standalone
    /// product, and its surfaces name the index it came from.
    /// A canon-anchored item (line SR1-b) names its module
    /// index through the canonical channel read; a miss —
    /// and a legacy `source_index_id` anchor, whose table
    /// retire batch 2 no longer consults — lands on the
    /// id's short form; "—" for source-less items
    /// (hand-made assemblies).
    pub(crate) fn deck_source_label(&self, item: &Value) -> String {
        let canon_sid = s(item, "canon_index_id");
        if canon_sid.is_empty() {
            return "—".to_string();
        }
        if let Ok(v) = self.call_work(
            "GET",
            &format!("/v1/module-indexes/{canon_sid}"),
            None,
        ) {
            let name = s(&v["index"], "name");
            if !name.is_empty() {
                return name;
            }
        }
        canon_sid.chars().take(8).collect()
    }

    /// The published-commit label of a showroom item: the
    /// pinned commit's message when the open index detail
    /// holds the commit list (commits are labelled by message
    /// in this client), else the commit's short id. An item
    /// with no pinned commit follows its source index's
    /// current head, and the label says so.
    pub(crate) fn deck_commit_label(&self, item: &Value) -> String {
        let cid = s(item, "canon_commit_id");
        if cid.is_empty() {
            return tr("跟随索引最新").to_string();
        }
        let short: String = cid.chars().take(8).collect();
        craft_i18n::fmt(tr("提交 {id}"), &[("id", &short)])
    }

    /// sdInfo click: snapshot the target item's metadata and
    /// open the panel. Page count is the open deck's loaded
    /// page list — a plaza-selected deck has not been loaded
    /// and the item record carries no page count, so the field
    /// stays "—" rather than guessing. The panel also carries
    /// the back-reference to the published index (source index
    /// name + published commit, via the helpers above).
    pub(crate) fn open_deck_info(&mut self, item: &Value, pages: Option<usize>) {
        let version = self.deck_commit_label(item);
        let submitter = s(item, "submitted_by");
        // The canonical arm (line XT-7, gap G11): a
        // canon-anchored item's object is its presentation
        // (line VP) — resolve it through the one channel
        // read and let the panel carry the object's own
        // facts: the real page count (the record carries
        // none, so a wall-picked deck read "—" here), the
        // entry composition with each entry's resolved
        // version, and the landed languages by display
        // name. A failed resolution keeps the record's own
        // fields — the channel read IS the brief's named
        // LocalStore seat for items this library holds and
        // the server's read for organization ones, in one
        // wire shape, so both postures land here.
        let canon = self.canon_item_presentation(item);
        let (pages, source_index, entries, languages) = match &canon {
            Some(pres) => {
                let entries = pres
                    .entries
                    .iter()
                    .map(|e| match &e.version_number {
                        Some(n) => format!("{} v{n}", e.module_name),
                        None => e.module_name.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                let languages = pres
                    .languages()
                    .iter()
                    .map(|code| lang_display_name(code))
                    .collect::<Vec<_>>()
                    .join("、");
                (
                    pres.page_count().to_string(),
                    if pres.index_name.is_empty() {
                        self.deck_source_label(item)
                    } else {
                        pres.index_name.clone()
                    },
                    Some(entries),
                    Some(languages),
                )
            }
            None => (
                pages
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".into()),
                self.deck_source_label(item),
                None,
                None,
            ),
        };
        self.overlays.push(Overlay::DeckInfo(DeckInfoState {
            title: s(item, "title"),
            pages,
            source_index,
            entries,
            languages,
            version,
            submitter: if submitter.is_empty() {
                "—".into()
            } else {
                submitter
            },
            scope: scope_label(&s(item, "scope")),
        }));
    }

    /// The module panel's facts, computed from a canonical
    /// snapshot (line XT-7, gap G11). The shown version is
    /// the snapshot's selected one — on #31 the version the
    /// user is looking at, on the #30 wall the module's
    /// default — and its per-language page counts are the
    /// panel's page row, by language display name.
    pub(crate) fn module_info_state(
        &self,
        cu: &crate::content_detail::CanonicalUnit,
    ) -> ModuleInfoState {
        let folder_id = s(&cu.module, "folder_id");
        let folder = if folder_id.is_empty() {
            tr("未分类").to_string()
        } else {
            self.folders
                .iter()
                .find(|f| s(f, "id") == folder_id)
                .map(|f| s(f, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| folder_id.chars().take(8).collect())
        };
        let formal = cu.versions.iter().filter(|v| v.is_formal()).count();
        let draft = cu.versions.len() - formal;
        let mut versions = craft_i18n::fmt(
            tr("正式 {formal} · 草稿 {draft}"),
            &[
                ("formal", &formal.to_string()),
                ("draft", &draft.to_string()),
            ],
        );
        if !cu.trashed.is_empty() {
            versions = craft_i18n::fmt(
                tr("{versions} · 回收站 {trashed}"),
                &[
                    ("versions", &versions),
                    ("trashed", &cu.trashed.len().to_string()),
                ],
            );
        }
        // The latest formal is the greatest number among the
        // ACTIVE formals (handover §15.6, per the deletion
        // rulings: trashed and consumed numbers never count).
        let latest = cu
            .versions
            .iter()
            .filter(|v| v.is_formal())
            .filter_map(|v| {
                v.number
                    .as_ref()
                    .and_then(|n| qimu_core::semver::SemVer::parse(n).ok().map(|sv| (sv, n)))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, n)| format!("v{n}"))
            .unwrap_or_else(|| "—".into());
        let mut langs: Vec<String> = Vec::new();
        for v in &cu.versions {
            for group in &v.languages {
                if !langs.contains(&group.language) {
                    langs.push(group.language.clone());
                }
            }
        }
        let languages = if langs.is_empty() {
            "—".into()
        } else {
            langs
                .iter()
                .map(|code| lang_display_name(code))
                .collect::<Vec<_>>()
                .join("、")
        };
        let pages = match cu.selected() {
            Some(v) if !v.page_counts.is_empty() => v
                .page_counts
                .iter()
                .map(|(code, n)| {
                    craft_i18n::fmt(
                        tr("{lang} {n} 页"),
                        &[("lang", &lang_display_name(code)), ("n", &n.to_string())],
                    )
                })
                .collect::<Vec<_>>()
                .join(" · "),
            _ => "—".into(),
        };
        ModuleInfoState {
            name: s(&cu.module, "name"),
            folder,
            versions,
            latest,
            languages,
            pages,
        }
    }

    /// Open the module info panel (line XT-7, gap G11). On
    /// the #31 frame the standing snapshot IS the module's
    /// read — the panel renders from it in place; anywhere
    /// else the snapshot is loaded for the click, and a
    /// module that no longer resolves reports instead of
    /// opening a hollow panel.
    pub(crate) fn open_module_info(&mut self, module_id: &str) {
        let from_frame = match self.content.stack.top() {
            ContentFrame::Unit(st) => st
                .canonical
                .as_ref()
                .filter(|cu| s(&cu.module, "id") == module_id)
                .map(|cu| self.module_info_state(cu)),
            _ => None,
        };
        if let Some(state) = from_frame {
            self.overlays.push(Overlay::ModuleInfo(state));
            return;
        }
        match self.load_canonical_snapshot(module_id, None) {
            Ok(cu) => {
                let state = self.module_info_state(&cu);
                self.overlays.push(Overlay::ModuleInfo(state));
            }
            Err(e) => self.msg = format!("{}：{e}", tr("模块信息读取失败")),
        }
    }

    /// The module panel (line XT-7, gap G11): the deck
    /// panel's form — a read-only overlay in the same
    /// shape (standard modal since converge batch 3;
    /// closes via the header close mark, the close
    /// button, the backdrop, or Esc, like its sibling).
    pub(crate) fn module_info_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: ModuleInfoState,
    ) -> Option<Overlay> {
        let mut close = false;
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("module-info"),
                tr("模块信息"),
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(340.0),
            |ui| {
                ui.label(
                    egui::RichText::new(&st.name)
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(8.0);
                egui::Grid::new("module_info_grid")
                    .num_columns(2)
                    .spacing(egui::vec2(14.0, 5.0))
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("所在文件夹", &st.folder),
                            ("版本", &st.versions),
                            ("最新正式版", &st.latest),
                            ("语言", &st.languages),
                            ("呈现页数", &st.pages),
                        ] {
                            ui.label(
                                egui::RichText::new(tr(label))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.label(
                                egui::RichText::new(value.as_str())
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.end_row();
                        }
                    });
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default(ui, tr("关闭")).clicked() {
                        close = true;
                    }
                });
            },
        );
        if dialog.should_close() || close {
            return None;
        }
        Some(Overlay::ModuleInfo(st))
    }
}
