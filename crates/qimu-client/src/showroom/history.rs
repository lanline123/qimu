use super::*;

pub(crate) struct ReleaseBrowser {
    pub(crate) show: String,
    pub(crate) title: String,
    /// The zone the history was entered from, for the
    /// identity path (never a hardcoded 「我的」).
    pub(crate) origin_zone: String,
    pub(crate) rows: Vec<Value>,
    pub(crate) selected: Option<String>,
    scroll_y: f32,
    search: String,
    rename: Option<(String, String)>,
    remove: Option<String>,
}

impl ReleaseBrowser {
    pub(crate) fn selection(&self) -> Option<&Value> {
        let id = self.selected.as_deref()?;
        self.rows.iter().find(|row| s(row, "id") == id)
    }

    pub(crate) fn request_delete(&mut self, id: &str) {
        if self.rename.is_none() && self.remove.is_none() {
            self.remove = self.selection()
                .filter(|row| s(row, "id") == id)
                .map(|row| s(row, "release_id"));
        }
    }

    fn refresh_rows(&mut self, fresh: Self) {
        self.title = fresh.title;
        self.rows = fresh.rows;
        if self.selection().is_none() {
            self.selected = None;
        }
    }
}

impl App {
    /// The version-number link. Returns the show id on
    /// click and opens nothing itself: wall callers open
    /// the history at once, but the deck detail must defer
    /// (its frame is taken out of the stack while it
    /// renders, and an unsaved reorder needs its discard
    /// prompt first) — the detail records the request on
    /// the frame and the dispatcher acts after putting
    /// the frame back.
    pub(crate) fn release_button(&mut self, ui: &mut egui::Ui, item: &Value) -> Option<String> {
        let number = s(item, "release_number");
        if number.is_empty() {
            return None;
        }
        if ui.link(&number).on_hover_text(tr("历史版本")).clicked() {
            let id = s(item, "id");
            return Some(id.split('@').next().unwrap_or_default().to_owned());
        }
        None
    }

    pub(crate) fn reload_release_browser(&mut self) {
        let Some(old) = self.showroom.release_page() else { return };
        let Ok(fresh) = self.load_releases(&old.show) else { return };
        if let Some(SrFrame::History(page)) = self.showroom.stack.frames.iter_mut()
            .find(|f| matches!(f, SrFrame::History(_))) {
            page.refresh_rows(fresh);
        }
    }

    fn load_releases(&self, show: &str) -> Result<ReleaseBrowser, String> {
        let local = self.local.as_ref().ok_or_else(|| tr("本地库未打开").to_string())?;
        let lang = self.pref_lang();
        let store = local.store.lock().unwrap();
        let item = store.get_showroom(show)?.ok_or_else(|| tr("演示已移入回收站").to_string())?;
        let history = store.showroom_release_history(show)?;
        let mut rows = Vec::new();
        for (pos, t) in history.iter().enumerate() {
            let mut row = serde_json::to_value(&item).map_err(|e| e.to_string())?;
            let entries =
                store.read_showroom_canon_entries(&t.id, Some(&t.commit_id), Some(&lang))?;
            row["id"] = json!(format!("{}@{}", show, t.id));
            row["showroom_id"] = json!(show);
            row["release_id"] = json!(t.id);
            row["release_tag"] = json!(t.tag);
            row["release_number"] = json!(format!(
                "v{}.{}.{}",
                t.number.major, t.number.minor, t.number.patch
            ));
            row["canon_index_id"] = json!(t.id);
            row["canon_commit_id"] = json!(t.commit_id);
            row["page_count"] = json!(match store.index_wall_counts(&entries) {
                Ok((pages, _)) => pages,
                Err(_) => 0,
            });
            row["canon_entries"] = json!(entries);
            row["latest"] = json!(pos == 0);
            row["default"] = json!(item.canon_index_id.as_deref() == Some(t.id.as_str()));
            rows.push(row);
        }
        Ok(ReleaseBrowser {
            show: show.into(),
            title: item.title,
            origin_zone: self.showroom.zone.clone(),
            rows,
            selected: None,
            scroll_y: 0.0,
            search: String::new(),
            rename: None,
            remove: None,
        })
    }

    pub(crate) fn close_release_browser(&mut self) {
        if let SrFrame::History(page) = self.showroom.stack.top_mut() {
            if page.rename.take().is_some() || page.remove.take().is_some() {
                return;
            }
            self.showroom.stack.pop();
        }
    }

    pub(crate) fn release_browser(&mut self, ui: &mut egui::Ui) {
        // Own the frame during rendering, just like a deck. The wall's
        // selection, folder, filter and scroll position remain untouched.
        let Some(SrFrame::History(mut page)) = self.showroom.stack.frames.pop() else {
            unreachable!("history dispatch requires a history frame");
        };
        let wall_rects = std::mem::take(&mut self.showroom.frame_rects);
        let heading = craft_i18n::fmt(tr("{title} / 历史版本"), &[("title", &page.title)]);
        let mut action = None;
        let mut open = None;
        let mut pick = None;
        let mut search_changed = false;
        let mut remove_last = false;
        let scroll = egui::ScrollArea::vertical()
            .vertical_scroll_offset(page.scroll_y)
            .id_salt(("release-grid", &page.show))
            .show(ui, |ui| {
                let wall_w = ui.available_width();
                group_header(
                    ui,
                    &heading,
                    Some(tr("版本顺序由版本号决定，不可拖拽调序")),
                    0,
                    |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::TextEdit::singleline(&mut page.search)
                            .hint_text(tr("搜索版本"))
                            .desired_width(ui.available_width().min(180.0))).changed() {
                            page.selected = None;
                            // Back to the top by the stored
                            // offset alone; scroll_to_cursor
                            // fought the forced offset.
                            page.scroll_y = 0.0;
                            search_changed = true;
                        }
                    });
                    },
                );
                let query = page.search.trim().to_lowercase();
                let rows: std::borrow::Cow<'_, [Value]> = if query.is_empty() {
                    std::borrow::Cow::Borrowed(&page.rows)
                } else {
                    std::borrow::Cow::Owned(page.rows.iter().filter(|row| {
                        format!("{} {}", s(row, "release_number"), s(row, "release_tag"))
                            .to_lowercase().contains(&query)
                    }).cloned().collect())
                };
                if rows.is_empty() {
                    ui.weak(tr("没有匹配的版本"));
                }
                let lang = self.pref_lang();
                self.showroom_cards(ui, wall_w, &rows, |app, ui, row, width| {
                    let id = s(row, "id");
                    let release = s(row, "release_id");
                    let number = s(row, "release_number");
                    let title = s(row, "release_tag");
                    let caption = if title.eq_ignore_ascii_case(&number) {
                        &page.title
                    } else {
                        &title
                    };
                    let (cover, fallback) =
                        crate::showroom_walls::local_row_cover(row, &lang).unwrap_or_default();
                    let marked = page.selected.as_ref() == Some(&id);
                    let tags = CardTags {
                        pages: showroom_card_pages(row).filter(|n| *n > 0),
                        missing: fallback,
                        ..Default::default()
                    };
                    let rect = app.showroom_card(
                        ui, width, caption, &cover, &id, None, marked,
                        app.card_mine(&s(row, "submitted_by")), false,
                        |_, ui| {
                            card_tag_row(ui, &tags, |ui| {
                                badge(ui, &number, BadgeTone::Info);
                                if row["latest"] == true {
                                    badge(ui, tr("最新"), BadgeTone::Ok);
                                }
                                if row["default"] == true {
                                    badge(ui, tr("默认"), BadgeTone::Pin);
                                }
                            });
                        },
                    );
                    let signals = std_card_signals(
                        ui, rect, ui.scope_id().with(("release", &id)), egui::Sense::click(),
                    );
                    let resp = signals.response;
                    if signals.select || resp.secondary_clicked() {
                        pick = Some(id.clone());
                    }
                    if signals.open {
                        open = Some(row.clone());
                    }
                    if marked && ui.input(|i| i.key_pressed(egui::Key::F2)) {
                        page.rename = Some((release.clone(), title.clone()));
                    }
                    resp.context_menu(|ui| {
                        if ui.button(tr("打开")).clicked() {
                            open = Some(row.clone());
                            ui.close()
                        }
                        ui.menu_button(tr("发送到"), |ui| {
                            if ui.button(tr("演示页面")).clicked() {
                                action = Some(("shortcut", release.clone(), String::new()));
                                ui.close();
                            }
                        });
                        if ui.button(tr("重命名")).clicked() {
                            page.rename = Some((release.clone(), title.clone()));
                            ui.close()
                        }
                        for label in [
                            "设为默认版本",
                            "恢复自动跟随最新版本",
                            "恢复默认名称",
                            "前往或恢复关联索引",
                            "另存为新索引",
                        ] {
                            if ui.button(tr(label)).clicked() {
                                action = Some((label, release.clone(), String::new()));
                                ui.close()
                            }
                        }
                        ui.separator();
                        // Six-ability segment, history
                        // caliber: copy/cut/paste have no
                        // landing on a version reference and
                        // stand grey with the reason (the
                        // keyboard chords refuse the same
                        // way); delete is 删除版本 below.
                        for label in [tr("复制"), tr("剪切"), tr("粘贴")] {
                            ui.add_enabled(false, egui::Button::new(label))
                                .on_disabled_hover_text(tr(
                                    "历史版本不能复制或剪切：用「发送到演示页面」创建快捷方式",
                                ));
                        }
                        if ui.button(tr("删除版本")).clicked() {
                            page.remove = Some(release.clone());
                            ui.close()
                        }
                    });
                });
            });
        let history_rects = std::mem::take(&mut self.showroom.frame_rects);
        self.showroom.frame_rects = wall_rects;
        if !search_changed {
            page.scroll_y = scroll.state.clamped_offset().y;
        }
        if let Some(id) = pick {
            // Activate-card mutual exclusion, the walls'
            // discipline: this list's card is the standing
            // target, any seam/card elsewhere retires.
            self.page_ref.target.activate_card(
                crate::page_ref_state::ListId::showroom_history(&page.show),
                id.clone(),
            );
            page.selected = Some(id);
        } else if blank_click_clear(ui, &history_rects) {
            page.selected = None;
            if matches!(
                self.page_ref.target.current(),
                crate::page_ref_state::ActivationTarget::Card(card)
                    if card.list.key.starts_with("showroom-history:")
            ) {
                self.page_ref.target.clear();
            }
        }
        if let Some((id, mut name)) = page.rename.take() {
            let mut close = false;
            egui::Window::new(tr("重命名 Tag"))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut name).char_limit(32));
                    ui.label(tr("索引和演示中的名称将同步更新"));
                    ui.horizontal(|ui| {
                        close = ui.button(tr("取消")).clicked();
                        if ui.button(tr("保存")).clicked() {
                            action = Some(("重命名", id.clone(), name.clone()));
                            close = true;
                        }
                    });
                });
            if !close {
                page.rename = Some((id, name))
            }
        }
        if let Some(id) = page.remove.take() {
            let mut close = false;
            let shortcut_count = self
                .local
                .as_ref()
                .and_then(|local| {
                    local
                        .store
                        .lock()
                        .unwrap()
                        .release_shortcut_count(&page.show, Some(&id))
                        .ok()
                })
                .unwrap_or(0);
            egui::Window::new(tr("删除演示版本"))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(if page.rows.len() == 1 {
                        tr("最后一个版本将随演示移入回收站。")
                    } else {
                        tr("从演示中移除此版本，索引中的 Tag 不受影响。")
                    });
                    if shortcut_count > 0 {
                        ui.label(craft_i18n::fmt(
                            tr("该版本的 {count} 个快捷方式将一并删除。"),
                            &[("count", &shortcut_count.to_string())],
                        ));
                    }
                    ui.horizontal(|ui| {
                        close = ui.button(tr("取消")).clicked();
                        if ui.button(tr("删除")).clicked() {
                            remove_last = page.rows.len() == 1;
                            action = Some(("删除", id.clone(), String::new()));
                            close = true;
                        }
                    });
                });
            if !close {
                page.remove = Some(id)
            }
        }
        if let Some((op, id, name)) = action {
            let last_version_delete = remove_last;
            let mut shortcut_added = None;
            let result = (|| -> Result<Option<String>, String> {
                let local = self.local.as_ref().ok_or_else(|| tr("本地库未打开").to_string())?;
                let store = local.store.lock().unwrap();
                match op {
                    "shortcut" => shortcut_added = Some(store.add_release_shortcut(&page.show, &id)?),
                    "重命名" => store.rename_release_tag(&id, &name)?,
                    "删除" => store.remove_showroom_release(&page.show, &id)?,
                    "设为默认版本" => {
                        store.set_showroom_default_release(&page.show, Some(&id))?
                    }
                    "恢复自动跟随最新版本" => {
                        store.set_showroom_default_release(&page.show, None)?
                    }
                    "恢复默认名称" => store.reset_showroom_title(&page.show)?,
                    _ => {
                        return store
                            .index_from_release(
                                &page.show,
                                &id,
                                op == "另存为新索引",
                                &local.default_group_id,
                                &local.owner.display_name,
                            )
                            .map(Some)
                    }
                }
                Ok(None)
            })();
            match result {
                Ok(index) => {
                    self.refresh_local();
                    if let Some(added) = shortcut_added {
                        self.msg = if added {
                            tr("已在本地演示中创建快捷方式")
                        } else {
                            tr("该版本的快捷方式已存在")
                        }.into();
                        self.showroom.stack.push(SrFrame::History(page));
                        return;
                    }
                    if let Some(index) = index {
                        self.showroom.stack.push(SrFrame::History(page));
                        self.navigate_to(Page::Index);
                        self.canonical_action_select_index(index);
                        return;
                    }
                    if last_version_delete {
                        // The show went to the recycle bin
                        // with its last version: say so (not
                        // the reload's error), clear the
                        // wall's ghost selection of it and
                        // its shortcuts, and leave the
                        // history frame instead of pushing
                        // it back over a trashed show.
                        self.msg =
                            tr("最后一个版本已删除，演示已移入回收站，可随时恢复")
                                .into();
                        let show = page.show.clone();
                        if self
                            .showroom
                            .selected_card
                            .as_deref()
                            .is_some_and(|id| {
                                id == show || id.starts_with(&format!("{show}@"))
                            })
                        {
                            self.showroom.selected_card = None;
                        }
                        self.showroom.multi.retain(|id| {
                            id != &show && !id.starts_with(&format!("{show}@"))
                        });
                        if matches!(
                            self.showroom.stack.top(),
                            SrFrame::Deck(st) if s(&st.item, "id").split('@').next()
                                == Some(show.as_str())
                        ) {
                            self.showroom.stack.pop();
                        }
                        return;
                    }
                    match self.load_releases(&page.show) {
                        Ok(fresh) => page.refresh_rows(fresh),
                        Err(e) => {
                            self.msg = e;
                            self.showroom.stack.push(SrFrame::History(page));
                            return;
                        }
                    }
                }
                Err(e) => self.msg = e,
            }
        }
        self.showroom.stack.push(SrFrame::History(page));
        if let Some(row) = open {
            self.push_showroom_deck(&row)
        }
    }
}

impl App {
    pub(crate) fn open_release_history(&mut self, id: &str) {
        let id = id.split('@').next().unwrap_or_default();
        if let Some(depth) = self.showroom.stack.frames.iter().position(
            |frame| matches!(frame, SrFrame::History(page) if page.show == id)
        ) {
            self.showroom.stack.pop_to(depth);
            self.reload_release_browser();
            return;
        }
        match self.load_releases(id) {
            Ok(page) => {
                // Push above the current frame (wall or
                // deck detail): back returns one level to
                // exactly where the history was opened
                // from, never destroying the detail frame.
                self.showroom.stack.push(SrFrame::History(page));
            }
            Err(e) => self.msg = e,
        }
    }

    pub(crate) fn save_release_cover(
        &mut self,
        id: &str,
        page: Option<&str>,
        bytes: Option<&[u8]>,
    ) {
        if let Some(local) = &self.local {
            let store = local.store.lock().unwrap();
            if let Err(e) = store.set_showroom_cover(id, page, bytes) {
                self.msg = e;
                return;
            }
        }
        self.showroom.covers.remove(id);
        self.showroom.cover_pages.remove(id);
    }

    pub(crate) fn upload_release_cover(&mut self, id: &str) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(tr("封面图片"), &["jpg", "jpeg", "png"])
            .pick_file()
        else {
            return;
        };
        let result = (|| -> Result<Vec<u8>, String> {
            if path.metadata().map_err(|e| e.to_string())?.len() > 10 * 1024 * 1024 {
                return Err(tr("封面图片不得超过 10 MB").into());
            }
            let img = image::ImageReader::open(path)
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string())?;
            let mut bytes = std::io::Cursor::new(Vec::new());
            img.thumbnail(960, 960)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok(bytes.into_inner())
        })();
        match result {
            Ok(bytes) => self.save_release_cover(id, None, Some(&bytes)),
            Err(e) => self.msg = e,
        }
    }

    pub(crate) fn pick_release_cover(&mut self, item: &Value) {
        if let Some(deck) = self.canon_item_presentation(item) {
            let mut pages = Vec::new();
            for e in deck.entries {
                for p in e.pages {
                    pages.push((
                        p.page_id,
                        e.version_id.clone(),
                        e.language.clone(),
                        p.position.max(0) as usize,
                    ));
                }
            }
            self.showroom.cover_picker = Some((s(item, "id"), pages));
        }
    }

    pub(crate) fn release_cover_picker(&mut self, ctx: &egui::Context) {
        let Some((id, pages)) = self.showroom.cover_picker.take() else {
            return;
        };
        let mut open = true;
        let mut picked = None;
        egui::Window::new(tr("选择封面页面"))
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(480.0)
                    .show(ui, |ui| {
                        for group in pages.chunks(3) {
                            ui.horizontal(|ui| {
                                for (page, version, lang, pos) in group {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(160., 90.),
                                        egui::Sense::click(),
                                    );
                                    self.paint_std_cover_at(
                                        ui,
                                        rect,
                                        version,
                                        *pos,
                                        Some(lang),
                                        None,
                                        1.0,
                                        None,
                                    );
                                    if resp.clicked() {
                                        picked = Some(page.clone())
                                    }
                                }
                            });
                        }
                    });
            });
        if let Some(page) = picked {
            self.save_release_cover(&id, Some(&page), None)
        } else if open {
            self.showroom.cover_picker = Some((id, pages))
        }
    }

    pub(crate) fn paint_release_cover(&mut self, ui: &mut egui::Ui, id: &str, rect: egui::Rect) {
        if !self.showroom.covers.contains_key(id) {
            let language = self.pref_lang();
            let Some(local) = self.local.as_ref() else {
                return;
            };
            let Ok(store) = local.store.try_lock() else {
                return;
            };
            let Ok((page, image)) = store.showroom_cover_choice(id) else {
                return;
            };
            if let Some(page) = page {
                if let Ok(Some(item)) = store.get_showroom(id) {
                    if let Some(anchor) = item.canon_index_id {
                        if let Ok(pres) = store.read_canon_presentation(
                            &anchor,
                            item.canon_commit_id.as_deref(),
                            Some(&language),
                        ) {
                            for e in pres.entries {
                                if let Some(p) = e.pages.iter().find(|p| p.page_id == page) {
                                    self.showroom.cover_pages.insert(
                                        id.into(),
                                        (e.version_id, p.position.max(0) as usize, e.language),
                                    );
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            drop(store);
            let texture = image
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|img| {
                    let rgba = img.into_rgba8();
                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        &rgba,
                    );
                    ui.ctx()
                        .load_texture(format!("cover-{id}"), ci, egui::TextureOptions::LINEAR)
                });
            self.showroom.covers.insert(id.into(), texture);
        }
        if let Some(Some(texture)) = self.showroom.covers.get(id) {
            let uv = cover_crop_uv(texture.size_vec2().x, texture.size_vec2().y, rect);
            ui.painter()
                .image(texture.id(), rect, uv, egui::Color32::WHITE);
        } else if let Some((vid, pos, lang)) = self.showroom.cover_pages.get(id).cloned() {
            self.paint_std_cover_at(ui, rect, &vid, pos, Some(&lang), None, 1.0, None);
        }
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    fn history() -> ReleaseBrowser {
        ReleaseBrowser {
            show: "show".into(),
            title: "Demo".into(),
            origin_zone: "library".into(),
            rows: vec![json!({"id":"show@release_1","release_id":"release_1"})],
            selected: None,
            search: String::new(),
            scroll_y: 0.0,
            rename: None,
            remove: None,
        }
    }

    #[test]
    fn history_owns_its_selection_and_restores_the_library() {
        let mut state = ShowroomState::default();
        state.selected_card = Some("first".into());
        state.multi = vec!["first".into(), "second".into()];
        state.wall_search = "demo".into();
        state.library_anchor = Some("folder".into());
        state.stack.push(SrFrame::History(history()));
        assert!(state.targets().is_empty());
        assert!(state.active_card().is_none());
        let SrFrame::History(page) = state.stack.top_mut() else { unreachable!() };
        page.selected = Some("show@release_1".into());
        page.scroll_y = 144.0;
        page.search = "v1".into();
        page.refresh_rows(history());
        assert_eq!(page.scroll_y, 144.0);
        assert_eq!(page.search, "v1");
        page.request_delete("first");
        assert!(page.remove.is_none());
        page.request_delete("show@release_1");
        assert_eq!(page.remove.as_deref(), Some("release_1"));
        assert_eq!(state.targets(), ["show@release_1"]);
        assert_eq!(state.active_card(), Some("show@release_1"));
        state.stack.pop();
        assert_eq!(state.targets(), ["first", "second"]);
        assert_eq!(state.active_card(), Some("first"));
        assert_eq!(state.wall_search, "demo");
        assert_eq!(state.library_anchor.as_deref(), Some("folder"));
    }
}
