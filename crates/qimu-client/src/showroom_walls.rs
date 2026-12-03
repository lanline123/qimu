//! 演示厅墙面域：五区墙与聚合、卡片与封面（impl App 自 showroom.rs 拆出）。
use super::*;

impl App {
    /// Sidebar zone header (user ruling 2026-11-24): the zone's
    /// label on the left, its create button at the row's right
    /// end. Returns true when the button was clicked.
    pub(super) fn sr_header_row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        icon: ChromeIcon,
        tip: &str,
    ) -> bool {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, icon, tip) {
                    clicked = true;
                }
            });
        });
        clicked
    }

    /// The folder-tree sidebars' 目录 header: label on the left,
    /// and at the right end the sync button beside the create
    /// button (user ruling 2026-11-25: server folders are pulled
    /// down by hand through the sync dialog — the button opens
    /// it; it never pulls anything by itself). The create half
    /// behaves exactly like sr_header_row's button.
    pub(super) fn sr_folder_header(&mut self, ui: &mut egui::Ui, scope: &str) {
        let mut create = false;
        let mut sync = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("目录")
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.small_icon_button(ui, ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    create = true;
                }
                if self.small_icon_button(ui, ChromeIcon::Download, tr("同步服务器目录")) {
                    sync = true;
                }
            });
        });
        if create {
            self.sr_new_folder(scope);
        }
        if sync {
            self.open_folder_sync();
        }
    }

    /// Open the shared inline editor for a new root folder (the
    /// editor itself renders under the tree's 全部 row, or under
    /// the zone header where the zone has no folder tree).
    pub(super) fn sr_new_folder(&mut self, scope: &str) {
        self.folder_edit = Some(FolderEdit {
            target: None,
            parent: None,
            text: "新文件夹".into(),
            scope: scope.into(),
            after: None,
        });
        self.folder_edit_focus = true;
    }

    pub(super) fn sr_nav_body(&mut self, ui: &mut egui::Ui) {
        let zones = ["all", "plaza", "library", "inbox", "groups"];
        let active = zones
            .iter()
            .position(|id| *id == self.showroom.zone)
            .unwrap_or(0);
        let labels = ["全部", "公共", "我的", "分享", "群组"];
        ui.horizontal(|ui| {
            if let Some(next) = segmented(ui, &labels, active, SegStyle::Soft) {
                self.showroom.zone = zones[next].to_string();
                self.showroom.inbox_unsaved_only = false;
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                self.showroom.stack.pop_to(0);
                // Entering a zone lands on its 全部 selection
                // (user ruling 2026-11-24); the groups zone has
                // no 全部 row and keeps its current group.
                match zones[next] {
                    // Entering 全部 lands on its unfiltered
                    // wall over the four zones' lists as they
                    // stand — no re-read on entry (fix
                    // 2026-11-30: the entry re-read froze the
                    // switch frame on a full local reload plus
                    // four serial blocking requests). The
                    // lists are kept current by the same
                    // refresh paths the other zones rely on,
                    // exactly like entering any other zone.
                    "all" => self.showroom.all_filter = 0,
                    "plaza" => self.showroom.folder = None,
                    "library" => self.showroom.library_view = 0,
                    "inbox" => self.showroom.share_source = 0,
                    _ => {}
                }
            }
        });
        ui.add_space(8.0);
        match self.showroom.zone.as_str() {
            "all" => {
                // The 全部 sidebar (user ruling 2026-11-30):
                // a create header, a search box, and the zone
                // filter rows — NO folder tree (the zone owns
                // no folders; a folder created here is created
                // with the library scope and lands in the
                // library tree). The filter rows are a pure
                // presentation filter over the merged wall;
                // the zone itself stays "all".
                if self.sr_header_row(ui, "全部", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                if matches!(&self.folder_edit, Some(e) if e.target.is_none() && e.parent.is_none())
                {
                    self.folder_edit_row(
                        ui,
                        0.0,
                        ChromeIcon::Folder,
                        palette_color(ICON_TINT),
                    );
                    ui.add_space(2.0);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.showroom.all_search)
                        .hint_text(tr("搜索"))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                let counts = self.all_zone_counts();
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("公共", ChromeIcon::Showroom),
                    ("我的", ChromeIcon::Folder),
                    ("分享", ChromeIcon::Share),
                    ("群组", ChromeIcon::Directory),
                ]
                .into_iter()
                .enumerate()
                {
                    if tree_row(
                        ui,
                        self.showroom.all_filter == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {}", counts[idx]),
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.all_filter = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            "library" => {
                if self.sr_header_row(ui, "目录", ChromeIcon::FolderPlus, tr("新建文件夹")) {
                    self.sr_new_folder("library");
                }
                // (No standalone new-folder editor row here:
                // the library folder tree below renders it, the
                // way every other folder-tree sidebar does.)
                // Sidebar tree rows lead with an icon (prototype
                // .tree blanket rule); the 全部 row reuses the
                // all-applications glyph folder_tree uses for it.
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("收藏", ChromeIcon::Folder),
                    ("本地缓存", ChromeIcon::Cache),
                    ("我的组装", ChromeIcon::Folder),
                    ("本地演示", ChromeIcon::Showroom),
                ]
                .into_iter()
                .enumerate()
                {
                    if tree_row(
                        ui,
                        self.showroom.library_view == idx,
                        0.0,
                        Some(icon),
                        label,
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.library_view = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
                // The library scope's folder tree (folderfix
                // 2026-11-30): folders created by this zone's
                // header button — and by the 全部 zone's, which
                // shares this scope — land in the local library,
                // but until now NO surface listed the library
                // scope, so every created folder was invisible
                // and creation read as broken. This tree is
                // their listing/management surface (create via
                // the header button or the tree's own menus,
                // rename / delete / color / drag included).
                let mut lib_sel = self.showroom.library_folder.clone();
                self.folder_tree(ui, &mut lib_sel, false, "library");
                self.showroom.library_folder = lib_sel;
            }
            "inbox" => {
                if self.sr_header_row(ui, "分享来源", ChromeIcon::FolderPlus, tr("新建文件夹"))
                {
                    self.sr_new_folder("inbox");
                }
                for (idx, (label, icon)) in [
                    ("全部", ChromeIcon::Settings),
                    ("个人分享", ChromeIcon::Share),
                    ("部门分享", ChromeIcon::Directory),
                ]
                .into_iter()
                .enumerate()
                {
                    let count = self
                        .inbox
                        .iter()
                        .filter(|item| Self::share_matches_source(item, idx))
                        .count();
                    // The new-folder button lives on the 分享来源
                    // header row above (user ruling 2026-11-24);
                    // the rows here are plain source filters.
                    let clicked = tree_row(
                        ui,
                        self.showroom.share_source == idx,
                        0.0,
                        Some(icon),
                        &format!("{label} · {count}"),
                        12.5,
                    )
                    .clicked();
                    if clicked {
                        self.showroom.share_source = idx;
                        self.showroom.stack.pop_to(0);
                    }
                }
                // The inbox scope's folder tree (folderfix
                // 2026-11-30): same defect as the library scope
                // — the 分享来源 header's create button wrote
                // inbox-scope folders no surface ever listed.
                // The tree below is their home; it renders the
                // new-folder editor itself.
                let mut inbox_sel = self.showroom.inbox_folder.clone();
                self.folder_tree(ui, &mut inbox_sel, false, "inbox");
                self.showroom.inbox_folder = inbox_sel;
            }
            "groups" => {
                // The header row's button creates a GROUP (user
                // ruling 2026-11-24), not a folder; it toggles an
                // inline name editor under the header that submits
                // through the same path as the groups view's form.
                if self.sr_header_row(ui, "群组", ChromeIcon::Directory, tr("新建群组")) {
                    self.team_create_open = !self.team_create_open;
                }
                if self.team_create_open {
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_team_name);
                        if ui
                            .add_enabled(
                                !self.new_team_name.trim().is_empty(),
                                egui::Button::new("建组"),
                            )
                            .clicked()
                            && self.require_org_online("新建群组")
                        {
                            let name = self.new_team_name.clone();
                            match self.call(
                                "POST",
                                "/v1/custom-groups",
                                Some(json!({ "name": name })),
                            ) {
                                Ok(_) => {
                                    self.new_team_name.clear();
                                    self.team_create_open = false;
                                    self.msg = "群组已创建".into();
                                    self.refresh_all();
                                }
                                Err(e) => self.msg = format!("建组失败：{e}"),
                            }
                        }
                        if ui.button("取消").clicked() {
                            self.team_create_open = false;
                            self.new_team_name.clear();
                        }
                    });
                    ui.add_space(2.0);
                }
                let active = self
                    .active_showroom_group()
                    .map(|space| s(&space["group"], "id"));
                for space in &self.group_spaces {
                    let group = &space["group"];
                    let id = s(group, "id");
                    let label = format!(
                        "{} · {} 人",
                        s(group, "name"),
                        group["members"].as_array().map_or(0, Vec::len),
                    );
                    if tree_row(
                        ui,
                        active.as_ref() == Some(&id),
                        0.0,
                        Some(ChromeIcon::Folder),
                        &label,
                        12.5,
                    )
                    .clicked()
                    {
                        self.showroom.group_id = Some(id);
                        self.showroom.stack.pop_to(0);
                    }
                }
            }
            _ => {
                self.sr_folder_header(ui, "showroom");
                let mut selected = self.showroom.folder.clone();
                self.folder_tree(ui, &mut selected, false, "showroom");
                if selected != self.showroom.folder {
                    self.showroom.stack.pop_to(0);
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                    self.showroom.folder = selected;
                }
            }
        }
    }

    pub(super) fn active_showroom_group(&self) -> Option<&Value> {
        self.group_spaces
            .iter()
            .find(|space| space["group"]["id"].as_str() == self.showroom.group_id.as_deref())
            .or_else(|| self.group_spaces.first())
    }

    pub(super) fn share_matches_source(item: &Value, source: usize) -> bool {
        match source {
            1 => item["target_kind"] == "user",
            2 => item["target_kind"] == "dept",
            _ => true,
        }
    }

    pub(super) fn library_view(&mut self, ui: &mut egui::Ui) {
        let section = self.showroom.library_view;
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
        // (move-to-folder, user ruling 2026-12-02): with a
        // library folder selected, the group shows only the
        // decks filed into it — the plaza wall's
        // folder_filter_ok semantics; no selection passes
        // everything, exactly as before. The group's emptiness
        // follows the filtered list, so a folder with nothing
        // filed into it draws no separator either.
        let local_items: Vec<Value> = self
            .local_showroom
            .iter()
            .filter(|e| {
                self.folder_filter_ok(
                    &self.showroom.library_folder,
                    &self.library_folder_of(&s(e, "id")),
                )
            })
            .cloned()
            .collect();
        let local_nonempty = !local_items.is_empty();
        egui::ScrollArea::vertical()
            .id_salt("showroom-library")
            .show(ui, |ui| {
                if section == 0 || section == 1 {
                    self.showroom_cards(
                        ui,
                        &self.library_refs.clone(),
                        |app, ui, e, width| {
                            let item_id = s(e, "item_id");
                            let cover = app.library_cover(&item_id);
                            let selected = if app.showroom.multi.is_empty() {
                                app.showroom.selected_card.as_deref()
                                    == Some(item_id.as_str())
                            } else {
                                app.showroom.multi.contains(&item_id)
                            };
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &s(e, "title"),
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
                    self.showroom_cards(
                        ui,
                        &self.cache_entries.clone(),
                        |app, ui, e, width| {
                            let key = s(&e, "key");
                            let cover = app.cache_cover(e);
                            let cover_rect = app.showroom_card(
                                ui,
                                width,
                                &s(e, "title"),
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
    pub(super) fn showroom_local_card(&mut self, ui: &mut egui::Ui, e: &Value, width: f32) {
        // Cover: the item's pinned first
        // resolved version; the plaza helper
        // reads showroom_live only, so local
        // rows fall back to the source index's
        // cover here.
        let cover = e["resolved_entries"]
            .as_array()
            .and_then(|a| a.first())
            .map(|en| s(&en["resolved"], "id"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                self.index_covers
                    .get(&s(e, "source_index_id"))
                    .cloned()
                    .unwrap_or_default()
            });
        let lid = s(e, "id");
        let selected = if self.showroom.multi.is_empty() {
            self.showroom.selected_card.as_deref() == Some(lid.as_str())
        } else {
            self.showroom.multi.contains(&lid)
        };
        let cover_rect = self.showroom_card(
            ui,
            width,
            &s(e, "title"),
            &cover,
            selected,
            self.card_mine(&s(e, "submitted_by")),
            |app, ui| {
                let pages = showroom_pages(e).len() as i64;
                card_tag_row(ui, (pages > 0).then_some(pages), |ui| {
                    src_zone_chip(ui, e);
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

    pub(super) fn inbox_view(&mut self, ui: &mut egui::Ui) {
        let items = self.inbox_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-inbox")
            .show(ui, |ui| {
                // Pending LAN shares （待保存） sit above the
                // server-share wall (lan_share.rs).
                self.lan_pending_section(ui);
                self.showroom_cards(
                    ui,
                    &items,
                    Self::showroom_shared_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    pub(super) fn showroom_shared_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let title = s(item, "title");
        let id = s(item, "item_id");
        let cover = self.showroom_cover(&id);
        let saved = self.share_in_library(item);
        let cover_response = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            if self.showroom.multi.is_empty() {
                self.showroom.selected_card.as_deref() == Some(id.as_str())
            } else {
                self.showroom.multi.contains(&id)
            },
            CardVariant::Normal,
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
                let offline = item["item_kind"] == "showroom"
                    && !app.org_online()
                    && !app.sr_bundle_cached(&id);
                let pages = showroom_pages(item).len() as i64;
                card_tag_row(ui, (pages > 0).then_some(pages), |ui| {
                    src_zone_chip(ui, item);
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
                });
                if !offline {
                    ui.horizontal_wrapped(|ui| {
                        let kind = s(item, "item_kind");
                        if (kind == "showroom"
                            || ((kind == "unit" || kind == "index") && app.org_online()))
                            && ui.small_button(tr("打开详情")).clicked()
                        {
                            app.open_shared_ref(&kind, &id, &title);
                        }
                        if item["item_kind"] == "product"
                            && app.org_online()
                            && ui.small_button(tr("打开详情")).clicked()
                        {
                            app.open_shared_product(&id);
                        }
                        if !saved
                            && app.org_online()
                            && ui.small_button(tr("保存到我的库")).clicked()
                        {
                            let sid = s(item, "id");
                            app.open_pull_dialog(item, Some(sid));
                        }
                    });
                }
            },
        );
        // While this card belongs to an armed inbox drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || (self.showroom.zone == "all"
                && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id)))
        {
            ui.painter().rect_filled(
                cover_response,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
        }
        // Move-to-folder drag: a fresh primary press on the
        // cover starts the shared long-press watch;
        // showroom_wall's housekeeping arms it and the
        // sidebar's inbox tree consumes the drop into the
        // inbox assignment map. Only the inbox zone arms one
        // — the groups wall and the 全部 wall render this
        // same card with no inbox folder tree beside them.
        // The dragged set is the wall's effective selection
        // when this card belongs to it, this card alone
        // otherwise (the content wall's CardDrag rule).
        if self.showroom.zone == "inbox"
            && self.showroom.inbox_press.is_none()
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| cover_response.contains(p))
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(cover_response.center());
            let effective = self.showroom.targets();
            let ids: Vec<String> = if effective.iter().any(|t| t == &id) {
                self.sr_wall_order()
                    .into_iter()
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![id.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.inbox_press = Some(InboxPress {
                    ids,
                    title: title.clone(),
                    gate: LongPressGate::start(now, origin),
                    grab: origin - cover_response.min,
                    size: cover_response.size(),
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
                    && i.pointer.interact_pos().is_some_and(|p| cover_response.contains(p))
            })
        {
            let origin = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(cover_response.center());
            let effective = self.showroom.targets();
            let ids: Vec<String> = if effective.iter().any(|t| t == &id) {
                self.sr_wall_order()
                    .into_iter()
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![id.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.order_press = Some(DeckOrderPress {
                    ids,
                    title: title.clone(),
                    gate: LongPressGate::start(now, origin),
                    grab: origin - cover_response.min,
                    size: cover_response.size(),
                });
            }
        }
        // An armed order drag owns this card's gesture the
        // same way the home zone's drag does: no open, no
        // select — all_wall's resolve performs the drop.
        let order_armed = self.showroom.zone == "all"
            && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id));
        let inbox_armed = matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || egui::DragAndDrop::payload::<InboxFolderDrag>(ui.ctx())
                .is_some_and(|p| p.ids.iter().any(|t| t == &id))
            || order_armed;
        let response = ui.interact(
            cover_response,
            ui.scope_id().with(("share", s(item, "id"))),
            egui::Sense::click(),
        );
        if inbox_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if response.double_clicked() && self.share_ref_openable(item, &id) {
            let kind = s(item, "item_kind");
            self.open_shared_ref(&kind, &id, &title);
        } else if response.double_clicked()
            && item["item_kind"] == "product"
            && self.org_online()
        {
            self.open_shared_product(&id);
        } else if response.clicked() {
            // The shared selection model: this card had no
            // click selection at all — a plain click now
            // selects like every other wall (the deck bar's
            // count and views read the same fields).
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }

    pub(super) fn groups_view(&mut self, ui: &mut egui::Ui) {
        let users = self
            .org
            .get("users")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let Some(space) = self.active_showroom_group().cloned() else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("showroom-groups")
            .show(ui, |ui| {
                let head_top = ui.cursor().min.y;
                let g = space.get("group").cloned().unwrap_or(json!({}));
                let gid = s(&g, "id");
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 组长 {}",
                        s(&g, "name"),
                        s(&g, "owner_name")
                    ))
                    .strong(),
                );
                let members = g
                    .get("members")
                    .and_then(|m| m.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|m| s(m, "name"))
                            .collect::<Vec<_>>()
                            .join("、")
                    })
                    .unwrap_or_default();
                ui.label(
                    egui::RichText::new(format!("成员：{members}"))
                        .small()
                        .weak(),
                );
                // owner can add members
                if s(&g, "owner_id") == self.my_id {
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(format!("tm_{gid}"))
                            .selected_text(
                                users
                                    .iter()
                                    .find(|u| s(u, "id") == self.team_member_pick)
                                    .map(|u| s(u, "display_name"))
                                    .unwrap_or_else(|| "选择同事".into()),
                            )
                            .show_ui(ui, |ui| {
                                for u in &users {
                                    ui.selectable_value(
                                        &mut self.team_member_pick,
                                        s(u, "id"),
                                        s(u, "display_name"),
                                    );
                                }
                            });
                        if ui
                            .add_enabled(
                                !self.team_member_pick.is_empty(),
                                egui::Button::new("加成员").small(),
                            )
                            .clicked()
                            && self.require_org_online("添加成员")
                        {
                            let pick = self.team_member_pick.clone();
                            match self.call(
                                "POST",
                                &format!("/v1/custom-groups/{gid}/members"),
                                Some(json!({ "user_id": pick })),
                            ) {
                                Ok(_) => {
                                    self.msg = "成员已加入".into();
                                    self.refresh_all();
                                }
                                Err(e) => self.msg = format!("加成员失败：{e}"),
                            }
                        }
                    });
                }
                // The group header above the cards is
                // content for the blank-click test, never
                // background (its member picker must not
                // read as a wall click).
                let clip = ui.clip_rect();
                self.showroom.frame_rects.push(egui::Rect::from_min_max(
                    egui::pos2(clip.min.x, head_top),
                    egui::pos2(clip.max.x, ui.cursor().min.y),
                ));
                ui.add_space(12.0);
                let items = space["items"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                self.showroom_cards(
                    ui,
                    items,
                    Self::showroom_shared_card,
                );
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    /// Showroom content slot, including the optional review queue.
    pub(super) fn sr_main_body(&mut self, ui: &mut egui::Ui) {
        if self.showroom.zone == "plaza"
            && matches!(self.showroom.stack.top(), SrFrame::Wall)
            && self.role() == "super"
            && (!self.showroom_pending.is_empty() || !self.submissions_pending.is_empty())
        {
            let review_height = ui.available_height() * 0.28;
            egui::Panel::bottom("showroom_review")
                .exact_size(review_height)
                .show(ui, |ui| self.sr_review_body(ui));
        }
        body_frame().show(ui, |ui| self.showroom_body(ui));
    }

    /// Review queue below the showroom wall for super admins.
    pub(super) fn sr_review_body(&mut self, ui: &mut egui::Ui) {
        egui::Frame::NONE
            .fill(palette_color(APP_BG))
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 20,
                bottom: 16,
            })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(tr("待审队列"))
                            .size(15.0)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(10.0);
                    for sub in self.submissions_pending.clone() {
                        // Landing + audience, resolved before the row
                        // closure takes `self` mutably for its jumps.
                        let landing = format!(
                            "{} {} · {} {}",
                            tr("发布到"),
                            self.showroom_folder_label(&s(&sub, "folder_id")),
                            tr("公开范围"),
                            self.scope_label(&s(&sub, "scope"))
                        );
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&sub, "title")).strong());
                            ui.label(format!("提交人 {}", s(&sub, "submitter_name")));
                            ui.label(tr("提交包"));
                            ui.label(
                                egui::RichText::new(&landing)
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                            if ui.button(tr("查看内容")).clicked() {
                                // F1: the package preview lives in
                                // the approval queue as a detail
                                // frame — jump there with the frame
                                // already pushed.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.review.stack.push(ReviewFrame::Submission(
                                    SubmissionDetailState {
                                        sub_id: s(&sub, "id"),
                                        manifest: None,
                                        loaded: false,
                                        load_error: String::new(),
                                        reject_open: false,
                                        reject_text: String::new(),
                                    },
                                ));
                            }
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿") {
                                self.review_submission_act(&s(&sub, "id"), "live", "");
                            }
                            if ui.button("驳回").clicked() {
                                // Rejection needs a reason — continue
                                // in the approval queue, whose
                                // submission cards carry the form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) =
                                    sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review.stack.pop_to(0);
                                self.sub_reject = Some((s(&sub, "id"), String::new()));
                            }
                        });
                    }
                    for item in self.showroom_pending.clone() {
                        let landing = format!(
                            "{} {} · {} {}",
                            tr("发布到"),
                            self.showroom_folder_label(&s(&item, "folder_id")),
                            tr("公开范围"),
                            self.scope_label(&s(&item, "scope"))
                        );
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(s(&item, "title")).strong());
                            ui.label(format!("提交人 {}", s(&item, "submitted_by")));
                            ui.label(
                                egui::RichText::new(&landing)
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                            if ui.button("通过").clicked() && self.need_identity("审批演示厅投稿")
                            {
                                let _ = self.call(
                                    "POST",
                                    &format!("/v1/showroom/{}/review", s(&item, "id")),
                                    Some(json!({ "state": "live" })),
                                );
                                self.refresh_all();
                            }
                            if ui.button("驳回").clicked() {
                                // A rejection now requires a reason
                                // (server-enforced) — continue in the
                                // approval queue's detail frame, which
                                // carries the reason form.
                                self.page = Page::Settings;
                                self.review.jump_source = Some(Page::Showroom);
                                let sections = self.settings_sections();
                                if let Some(pos) = sections.iter().position(|x| *x == "审批队列")
                                {
                                    self.settings.section = pos;
                                }
                                self.review
                                    .stack
                                    .push(ReviewFrame::Detail(ReviewDetailState {
                                        item_id: s(&item, "id"),
                                        reject_open: true,
                                        reject_text: String::new(),
                                        deck: None,
                                        deck_loaded: false,
                                    }));
                            }
                        });
                    }
                });
            });
    }

    pub(super) fn find_showroom_item(&self, id: &str) -> Option<Value> {
        self.showroom_pending
            .iter()
            .chain(self.review.records.iter())
            .chain(self.showroom_live.iter())
            .chain(self.local_showroom.iter())
            .find(|x| s(x, "id") == id)
            .cloned()
    }

    /// The selection id a merged （全部-zone) entry answers
    /// to: share-shaped entries key on the shared item,
    /// everything else on its own row id — the id space
    /// `selected_card` / `multi` live in.
    pub(super) fn sr_entry_sel_id(item: &Value) -> String {
        match s(item, "_zone").as_str() {
            "inbox" | "groups" => s(item, "item_id"),
            _ => s(item, "id"),
        }
    }

    /// The plaza wall's items (showroom_wall's own folder
    /// filter), shared by the wall render and the
    /// selection display order.
    pub(super) fn plaza_wall_items(&self) -> Vec<Value> {
        self.showroom_live
            .iter()
            .filter(|item| {
                self.folder_filter_ok(
                    &self.showroom.folder,
                    &self.plaza_folder_of(&s(item, "id")),
                )
            })
            .cloned()
            .collect()
    }

    /// Whether an inbox share already sits in my library:
    /// the server's own in_library flag, or a library entry
    /// pointing at the same item — the one predicate behind
    /// the inbox card's 已在我的库 chip and the sidebar's
    /// 待保存 count (user ruling 2026-11-30).
    pub(super) fn share_in_library(&self, item: &Value) -> bool {
        item["in_library"] == true
            || self
                .library_refs
                .iter()
                .any(|entry| entry["item_id"] == item["item_id"])
    }

    /// Inbox shares not yet saved into my library — the
    /// prototype's unsavedInbox count behind 待保存 · N.
    pub(super) fn inbox_unsaved_count(&self) -> usize {
        self.inbox
            .iter()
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
    pub(super) fn inbox_wall_items(&self) -> Vec<Value> {
        self.inbox
            .iter()
            .filter(|item| Self::share_matches_source(item, self.showroom.share_source))
            .filter(|item| !self.showroom.inbox_unsaved_only || !self.share_in_library(item))
            .filter(|item| {
                self.folder_filter_ok(
                    &self.showroom.inbox_folder,
                    &self.inbox_folder_of(&s(item, "item_id")),
                )
            })
            .cloned()
            .collect()
    }

    /// The 全部 wall's items under the sidebar zone filter
    /// and search (all_wall's own filter), shared by the
    /// wall render and the selection display order.
    pub(super) fn all_wall_items(&self) -> Vec<Value> {
        let filter = self.showroom.all_filter;
        let query = self.showroom.all_search.trim().to_lowercase();
        self.all_zone_entries_cached()
            .iter()
            .filter(|e| match filter {
                1 => s(e, "_zone") == "plaza",
                2 => s(e, "_zone") == "library",
                3 => s(e, "_zone") == "inbox",
                4 => s(e, "_zone") == "groups",
                _ => true,
            })
            .filter(|e| query.is_empty() || s(e, "title").to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// Display-order selection ids of the merged showroom
    /// walls (plaza / 全部 / inbox / groups, by zone): the
    /// Shift+click range reads it. The library zone's
    /// groups keep their own orders (the refs list, the
    /// local rows) at their click sites.
    pub(super) fn sr_wall_order(&self) -> Vec<String> {
        match self.showroom.zone.as_str() {
            "all" => self
                .all_wall_items()
                .iter()
                .map(Self::sr_entry_sel_id)
                .collect(),
            "inbox" => self
                .inbox_wall_items()
                .iter()
                .map(|x| s(x, "item_id"))
                .collect(),
            "groups" => self
                .active_showroom_group()
                .and_then(|space| space["items"].as_array())
                .map(|items| items.iter().map(|x| s(x, "item_id")).collect())
                .unwrap_or_default(),
            _ => self
                .plaza_wall_items()
                .iter()
                .map(|x| s(x, "id"))
                .collect(),
        }
    }

    /// Resolve a wall selection id to the deck the deck
    /// bar's views play: the live / local / pending item
    /// of that id, else the inbox or group share record
    /// carrying it as its item_id (a share record carries
    /// its own resolved page list — showroom_pages reads
    /// it, the same call the shared card's page count
    /// uses).
    pub(super) fn sr_resolve_item(&self, id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(id) {
            return Some(item);
        }
        self.inbox
            .iter()
            .find(|x| s(x, "item_id") == id)
            .cloned()
            .or_else(|| {
                self.group_spaces.iter().find_map(|space| {
                    space["items"]
                        .as_array()?
                        .iter()
                        .find(|x| s(x, "item_id") == id)
                        .cloned()
                })
            })
    }

    /// The 全部 wall's merged entries, through the
    /// shared cache (`all_zone_cache`): while the four
    /// source lists stand, every caller — the sidebar
    /// counts, the wall list, the selection order, the
    /// deck-bar delete resolution — reads the one merge
    /// computed by `compute_all_zone_entries`; any source
    /// change (a refresh replacing a list, an in-place
    /// edit) changes the fingerprint and the next read
    /// recomputes. This owned-Vec form serves the
    /// on-demand callers; the per-frame callers read the
    /// cache through `all_zone_entries_cached` directly,
    /// without cloning the list.
    pub(super) fn all_zone_entries(&self) -> Vec<Value> {
        self.all_zone_entries_cached().as_ref().clone()
    }

    /// The cached merge itself, shared by Rc: see
    /// `all_zone_entries`.
    pub(super) fn all_zone_entries_cached(&self) -> std::rc::Rc<Vec<Value>> {
        let fingerprint = self.all_zone_sources_fingerprint();
        if let Some((cached_fingerprint, entries)) = &*self.all_zone_cache.borrow() {
            if *cached_fingerprint == fingerprint {
                return entries.clone();
            }
        }
        let entries = std::rc::Rc::new(self.compute_all_zone_entries());
        *self.all_zone_cache.borrow_mut() = Some((fingerprint, entries.clone()));
        entries
    }

    /// Content fingerprint of the four 全部 source
    /// lists: a structural FNV-1a walk over every record
    /// (the group spaces' nested items included), so any
    /// change to any source changes the fingerprint. The
    /// walk allocates nothing apart from number
    /// formatting and is far cheaper than the merge it
    /// guards (four lists cloned, stamped, deduped and
    /// sorted).
    pub(super) fn all_zone_sources_fingerprint(&self) -> u64 {
        fn byte(hash: &mut u64, b: u8) {
            *hash ^= u64::from(b);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        fn bytes(hash: &mut u64, bs: &[u8]) {
            for &b in bs {
                byte(hash, b);
            }
        }
        fn num(hash: &mut u64, n: u64) {
            bytes(hash, &n.to_le_bytes());
        }
        fn value(hash: &mut u64, v: &Value) {
            match v {
                Value::Null => byte(hash, 0),
                Value::Bool(b) => {
                    byte(hash, 1);
                    byte(hash, u8::from(*b));
                }
                Value::Number(n) => {
                    byte(hash, 2);
                    bytes(hash, n.to_string().as_bytes());
                    byte(hash, 0xff);
                }
                Value::String(t) => {
                    byte(hash, 3);
                    num(hash, t.len() as u64);
                    bytes(hash, t.as_bytes());
                }
                Value::Array(items) => {
                    byte(hash, 4);
                    num(hash, items.len() as u64);
                    for item in items {
                        value(hash, item);
                    }
                }
                Value::Object(map) => {
                    byte(hash, 5);
                    num(hash, map.len() as u64);
                    for (k, item) in map {
                        num(hash, k.len() as u64);
                        bytes(hash, k.as_bytes());
                        value(hash, item);
                    }
                }
            }
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for list in [
            &self.local_showroom,
            &self.group_spaces,
            &self.inbox,
            &self.showroom_live,
        ] {
            num(&mut hash, list.len() as u64);
            for item in list {
                value(&mut hash, item);
            }
            num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        }
        // The manual seat list is an input of the merge
        // (compute_all_zone_entries applies it), so it is
        // part of the fingerprint: a drag on #10 must
        // recompute the cached merge on the next read.
        num(&mut hash, self.all_wall_seats.len() as u64);
        for id in &self.all_wall_seats {
            num(&mut hash, id.len() as u64);
            bytes(&mut hash, id.as_bytes());
        }
        num(&mut hash, 0x9e37_79b9_7f4a_7c15);
        hash
    }

    /// The 全部 wall's merged entries (user ruling
    /// 2026-11-30): the four zones' loaded showroom entries
    /// in one list, deduped by entry id — a share record's
    /// entry id is its `item_id`, the other lists carry it
    /// in `id`. Ownership priority 我的 > 群组 > 分享 >
    /// 公共: the highest-priority zone's record wins, and
    /// the winner is stamped with `_zone` / `_src` so the
    /// wall renders it with its owning zone's card and the
    /// tag row carries the source chip. Sorted newest first
    /// (updated_ms when a record carries one, else
    /// created_ms — no list's records carry an updated
    /// stamp today), then re-seated by the wall's manual
    /// seat list when one stands (see all_wall_seats). The
    /// library zone contributes its own
    /// showroom rows (local_showroom): its 收藏 are
    /// references into the other zones' entries (already
    /// represented by the owning records), and its 缓存 /
    /// 组装 are a local cache list and assembly records,
    /// not showroom entries.
    pub(super) fn compute_all_zone_entries(&self) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Value> = Vec::new();
        let mut push = |item: &Value, id: String, zone: &str, label: &str| {
            if id.is_empty() || !seen.insert(id) {
                return;
            }
            let mut entry = item.clone();
            entry["_zone"] = json!(zone);
            entry["_src"] = json!(label);
            out.push(entry);
        };
        for item in &self.local_showroom {
            let id = s(item, "id");
            push(item, id, "library", "我的");
        }
        for space in &self.group_spaces {
            if let Some(items) = space["items"].as_array() {
                for item in items {
                    let id = s(item, "item_id");
                    push(item, id, "groups", "群组");
                }
            }
        }
        for item in &self.inbox {
            let id = s(item, "item_id");
            push(item, id, "inbox", "分享");
        }
        for item in &self.showroom_live {
            let id = s(item, "id");
            push(item, id, "plaza", "公共");
        }
        out.sort_by(|a, b| {
            let key = |e: &Value| {
                let updated = i(e, "updated_ms");
                if updated > 0 {
                    updated
                } else {
                    i(e, "created_ms")
                }
            };
            key(b).cmp(&key(a))
        });
        // Manual seats (user ruling 2026-12-02: #30's drag,
        // wired to #10): entries the seat list names lead
        // in seat order; the rest keep the newest-first
        // order behind them. A seat naming an entry the
        // wall no longer carries is inert — the next drop
        // rewrites the list from the live order and prunes
        // it.
        if !self.all_wall_seats.is_empty() {
            let mut seated: Vec<Value> = Vec::new();
            for id in &self.all_wall_seats {
                if let Some(pos) = out
                    .iter()
                    .position(|e| &Self::sr_entry_sel_id(e) == id)
                {
                    seated.push(out.remove(pos));
                }
            }
            seated.extend(out);
            return seated;
        }
        out
    }

    /// Per-filter entry counts for the 全部 sidebar rows,
    /// after the wall's dedupe: [全部, 公共, 我的, 分享,
    /// 群组].
    pub(super) fn all_zone_counts(&self) -> [usize; 5] {
        let entries = self.all_zone_entries_cached();
        let mut counts = [0usize; 5];
        counts[0] = entries.len();
        for e in entries.iter() {
            match s(e, "_zone").as_str() {
                "plaza" => counts[1] += 1,
                "library" => counts[2] += 1,
                "inbox" => counts[3] += 1,
                "groups" => counts[4] += 1,
                _ => {}
            }
        }
        counts
    }

    /// The 全部 wall: the merged entries under the sidebar's
    /// zone filter and search text. No zone heading — the
    /// content area never names zones (user ruling
    /// 2026-11-24); each card's source chip carries its
    /// zone instead.
    pub(super) fn all_wall(&mut self, ui: &mut egui::Ui) {
        let items = self.all_wall_items();
        egui::ScrollArea::vertical()
            .id_salt("showroom-all")
            .show(ui, |ui| {
                self.showroom_cards(ui, &items, Self::showroom_all_card);
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
                // The order drag's drop resolution, run with
                // this frame's card geometry (the content
                // wall's post-render shape); the press watch
                // then ends with the gesture.
                self.all_order_resolve(ui);
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.showroom.order_press = None;
                }
            });
    }

    /// One card on the 全部 wall: dispatched to the owning
    /// zone's own card, so the entry keeps its zone's action
    /// set and delete semantics (user ruling 2026-11-30).
    pub(super) fn showroom_all_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        // The order drag's geometry: showroom_card files
        // every card it builds into frame_rects, so the
        // first rect this dispatch adds is this entry's —
        // pair it with the entry's selection id for the
        // resolve.
        let built = self.showroom.frame_rects.len();
        match s(item, "_zone").as_str() {
            "library" => self.showroom_local_card(ui, item, width),
            "inbox" | "groups" => self.showroom_shared_card(ui, item, width),
            _ => self.showroom_plaza_card(ui, item, width),
        }
        if self.showroom.frame_rects.len() > built {
            let rect = self.showroom.frame_rects[built];
            self.showroom
                .order_rects
                .push((Self::sr_entry_sel_id(item), rect));
        }
    }

    /// The zone wall (root frame body): the plaza card grid,
    /// the 全部 merged wall, or the library / inbox / groups
    /// sub-view for the zone.
    /// The deck drag's per-frame housekeeping (move-to-folder,
    /// user ruling 2026-12-02): run the long-press gate of a
    /// live deck press, set / keep warm the DeckFolderDrag
    /// payload once armed, paint the ghost, and retire the
    /// press when the gesture ends without the folder tree
    /// consuming it — a release anywhere else is a cancel:
    /// showroom cards have no in-wall drop semantics. The
    /// folder tree renders before the wall and consumes
    /// sidebar drops itself, retiring the press there, so a
    /// release over a folder row never reaches this code with
    /// a live press. Mirrors content_wall's card-press
    /// discipline (App::card_press).
    pub(super) fn deck_drag_housekeep(&mut self, ui: &mut egui::Ui) {
        enum Step {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut self.showroom.deck_press {
            None => Step::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => Step::Keep,
                LongPressStep::Cancel => Step::Cancel,
                LongPressStep::Arm => Step::Arm,
            },
        };
        match step {
            Step::Cancel => self.showroom.deck_press = None,
            Step::Arm => {
                if let Some(press) = &self.showroom.deck_press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        DeckFolderDrag {
                            ids: press.ids.clone(),
                            library: press.library,
                        },
                    );
                }
            }
            Step::Keep => {}
        }
        if let Some(press) = &self.showroom.deck_press {
            if press.gate.armed {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    DeckFolderDrag {
                        ids: press.ids.clone(),
                        library: press.library,
                    },
                );
                // The ghost: the content wall's drag ghost at
                // the pointer, wearing the pressed card's grip.
                if let Some(pos) = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                }) {
                    let ghost = egui::Rect::from_min_size(pos - press.grab, press.size);
                    paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
                }
            }
        }
        // Escape aborts a drag at the plugin level (the payload
        // is cleared at pass start): mirror that in the press
        // state so the ghost disappears too (content_wall's
        // CardDrag discipline).
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.showroom.deck_press = None;
        }
        // The press watch ends with the gesture: a release the
        // folder tree did not consume cancels the drag.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.showroom.deck_press = None;
        }
    }

    pub(super) fn showroom_wall(&mut self, ui: &mut egui::Ui) {
        self.deck_drag_housekeep(ui);
        // Per-frame content rects for the blank-click hit
        // test: showroom_card pushes every card it builds.
        self.showroom.frame_rects.clear();
        self.showroom.order_rects.clear();
        self.inbox_drag_housekeep(ui);
        self.all_order_housekeep(ui);
        // No zone-name heading here: content areas never display
        // board/zone names (user ruling 2026-11-24); the sidebar
        // segmented control already says which zone this is.
        if self.deep_source == Some(Page::Home) {
            ui.horizontal(|ui| {
                if text_action(ui, "‹ 返回主页", palette_color(ACCENT_DEEP), 13.0) {
                    self.deep_source = None;
                    self.page = Page::Home;
                }
            });
            ui.add_space(4.0);
        }
        if self.anon_active() && self.showroom.zone == "plaza" {
            ui.label(
                egui::RichText::new(tr("匿名连接：仅显示公开内容，发布与审批需实名登录"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(4.0);
        }
        if self.showroom.zone == "all" {
            self.all_wall(ui);
            return;
        }
        if self.showroom.zone == "library" {
            self.library_view(ui);
            return;
        }
        if self.showroom.zone == "inbox" {
            self.inbox_view(ui);
            return;
        }
        if self.showroom.zone == "groups" {
            self.groups_view(ui);
            return;
        }
        // Plaza folder filtering is by the item's OWN folder
        // assignment (option (a), 2026-11-25): the sidebar's
        // "showroom"-scope folders are the plaza's own tree, so
        // filtering by the source index's folder — a disjoint
        // id space since sidebar isolation — could only ever
        // empty the wall. 全部 (None) passes everything;
        // unassigned items pass only there.
        let items = self.plaza_wall_items();
        // Under 全部 the wall groups by folder with a counted heading, the
        // way the index overview does — otherwise a folder is only ever
        // visible by clicking it in the sidebar, and 「全部」 reads as an
        // undifferentiated pile. Picking a folder in the sidebar keeps the
        // flat wall (the heading would just repeat the selection).
        let group_under_all = self.showroom.folder.is_none();
        egui::ScrollArea::vertical()
            .id_salt("showroom-plaza")
            .show(ui, |ui| {
                if group_under_all {
                    let groups = self.plaza_folder_groups(&items);
                    // Nothing is filed yet: one 「未分类」 heading over the
                    // whole wall is pure noise, so keep the old flat wall.
                    let all_unfiled = groups.len() <= 1
                        && groups
                            .first()
                            .map(|(id, _, _)| id.is_empty())
                            .unwrap_or(true);
                    if all_unfiled {
                        self.showroom_cards(ui, &items, Self::showroom_plaza_card);
                    } else {
                        for (gi, (_fid, label, list)) in groups.iter().enumerate() {
                            if gi > 0 {
                                ui.add_space(16.0);
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(label)
                                        .strong()
                                        .size(13.5)
                                        .color(palette_color(TEXT_MAIN)),
                                );
                                ui.label(
                                    egui::RichText::new(format!("· {} 份", list.len()))
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            });
                            ui.add_space(8.0);
                            self.showroom_cards(ui, list, Self::showroom_plaza_card);
                        }
                    }
                } else {
                    self.showroom_cards(ui, &items, Self::showroom_plaza_card);
                }
                // Blank click clears the selection (the
                // shared wall model).
                if blank_click_clear(ui, &self.showroom.frame_rects) {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
            });
    }

    pub(super) fn showroom_plaza_card(&mut self, ui: &mut egui::Ui, item: &Value, width: f32) {
        let id = s(item, "id");
        let title = s(item, "title");
        let cover = self.showroom_cover(&id);
        let selected = if self.showroom.multi.is_empty() {
            self.showroom.selected_card.as_deref() == Some(id.as_str())
        } else {
            self.showroom.multi.contains(&id)
        };
        let cover_rect = self.showroom_card(
            ui,
            width,
            &title,
            &cover,
            selected,
            self.card_mine(&s(item, "submitted_by")),
            |app, ui| {
                let intro = s(item, "intro");
                if !intro.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(intro).small().weak()).truncate(),
                    );
                }
                let pages = showroom_pages(item).len() as i64;
                if !app.org_online() && !app.sr_bundle_cached(&id) {
                    // Offline with no complete local bundle (T3
                    // ruling): the tag row carries the status
                    // instead of the action row — every action
                    // here would land on an empty deck or a
                    // failed request. The cover and title stay
                    // as they are.
                    card_tag_row(ui, Some(pages), |ui| {
                        src_zone_chip(ui, item);
                        chip(
                            ui,
                            tr("离线不可用"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        );
                    });
                    return;
                }
                card_tag_row(ui, Some(pages), |ui| {
                    src_zone_chip(ui, item);
                });
                ui.horizontal_wrapped(|ui| {
                if ui.small_button(tr("打开详情")).clicked() {
                    app.open_showroom_deck(item);
                }
                if ui.small_button(tr("开始演示")).clicked() {
                    // The deck frame stays as the return context;
                    // presenting tries the hosted show, then
                    // DeckCraft, and the built-in presenter is the
                    // fallback when neither engine could start it.
                    app.open_showroom_deck(item);
                    if !app.present_via_deckcraft(&id, &title, DcMode::Play, 0) {
                        app.start_present_from_deck(ui);
                    }
                }
                if app.org_online()
                    && !app
                        .library_refs
                        .iter()
                        .any(|entry| entry["item_id"] == item["id"])
                    && ui.small_button(tr("保存到我的库")).clicked()
                {
                    app.open_pull_dialog(item, None);
                }
                if app.org_online() && !s(item, "source_index_id").is_empty() {
                    let key = format!("sr_{id}");
                    let cached = app.cache_entries.iter().any(|entry| entry["key"] == key);
                    let label = if cached {
                        tr("已缓存（点击更新缓存）")
                    } else {
                        tr("缓存到本地")
                    };
                    if app.tool_slot(ui, true, cached, label, ChromeIcon::Download) {
                        app.cache_showroom_deck(item);
                    }
                }
                if app.org_online()
                    && (app.role() == "super"
                        || app
                            .user
                            .as_ref()
                            .is_some_and(|u| s(u, "id") == s(item, "submitted_by_id")))
                {
                    if text_action(ui, tr("删除"), palette_color(BADGE_BAD_FG), 12.0) {
                        app.trash_add("showroom", &id);
                    }
                }
            });
        });
        // While this card belongs to an armed deck drag it
        // wears the content wall's wash: the gesture is a
        // move now, not a click (move-to-folder, user ruling
        // 2026-12-02).
        if matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || (self.showroom.zone == "all"
                && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id)))
        {
            ui.painter().rect_filled(
                cover_rect,
                6.0,
                palette_color(APP_BG).gamma_multiply(0.55),
            );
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
        // Move-to-folder (option (a) intake): a right-click menu
        // on the cover — the same response that takes the card's
        // click/double-click, and the same context-menu form the
        // sidebar folder rows use. The assignment is local state,
        // so the menu is offered offline and on cache-backfilled
        // cards too. The pick is captured and applied after the
        // menu closes (the folder_tree discipline).
        let mut move_pick: Option<String> = None;
        response.context_menu(|ui| {
            ui.menu_button("移动到文件夹", |ui| {
                let cur = self.plaza_folder_of(&id);
                let mut pick = |ui: &mut egui::Ui, target: &str, label: String| {
                    let text = if cur == target {
                        format!("✓ {label}")
                    } else {
                        label
                    };
                    if ui.button(text).clicked() {
                        move_pick = Some(target.to_string());
                        ui.close();
                    }
                };
                pick(ui, "", "无文件夹（仅在「全部」显示）".to_string());
                let options = self.plaza_folder_options();
                if !options.is_empty() {
                    ui.separator();
                    for (fid, name, depth) in options {
                        pick(
                            ui,
                            &fid,
                            format!("{}{name}", "　".repeat(depth)),
                        );
                    }
                }
            });
        });
        if let Some(target) = move_pick {
            self.set_plaza_item_folder(&id, &target);
        }
        // Move-to-folder drag (user ruling 2026-12-02): a
        // fresh primary press on the cover starts the shared
        // long-press watch; showroom_wall's housekeeping arms
        // it and the sidebar's showroom tree consumes the
        // drop — the same plaza assignment the menu above
        // applies, so drag and menu can never disagree. Only
        // the plaza zone arms one: the 全部 wall renders this
        // same card with no folder tree beside it. The
        // dragged set is the wall's effective selection when
        // this card belongs to it, this card alone otherwise
        // (the content wall's CardDrag rule).
        if self.showroom.zone == "plaza"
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
            let ids: Vec<String> = if effective.iter().any(|t| t == &id) {
                self.sr_wall_order()
                    .into_iter()
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![id.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.deck_press = Some(DeckPress {
                    ids,
                    title: title.clone(),
                    library: false,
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
            let ids: Vec<String> = if effective.iter().any(|t| t == &id) {
                self.sr_wall_order()
                    .into_iter()
                    .filter(|t| effective.contains(t))
                    .collect()
            } else {
                vec![id.clone()]
            };
            if !ids.is_empty() {
                let now = ui.input(|i| i.time);
                self.showroom.order_press = Some(DeckOrderPress {
                    ids,
                    title: title.clone(),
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
            && matches!(&self.showroom.order_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id));
        let deck_armed = matches!(&self.showroom.deck_press, Some(p) if p.gate.armed && p.ids.iter().any(|t| t == &id))
            || egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx())
                .is_some_and(|p| !p.library && p.ids.iter().any(|t| t == &id))
            || order_armed;
        if deck_armed {
            // An armed drag owns this gesture: no open, no
            // select (the folder tree or the housekeeping
            // resolves the release).
        } else if response.double_clicked()
            && (self.org_online() || self.sr_bundle_cached(&id))
        {
            self.open_showroom_deck(item);
        } else if response.clicked() {
            // The shared selection model (the content
            // wall's semantics): plain = fresh single,
            // Ctrl/⌘ toggles, Shift ranges.
            let mods = ui.input(|i| i.modifiers);
            let order = self.sr_wall_order();
            self.showroom.select_click(&order, &id, mods);
        }
    }

    pub(super) fn showroom_cover(&self, item_id: &str) -> String {
        let Some(item) = self.showroom_live.iter().find(|item| item["id"] == item_id) else {
            return String::new();
        };
        self.index_covers
            .get(&s(item, "source_index_id"))
            .cloned()
            .unwrap_or_default()
    }

    /// Cover for a library （收藏） row whose item is no longer
    /// in `showroom_live` (delisted items stay in the library):
    /// the live lookup first, then the item's own cached bundle
    /// (its first block's version renders through the ordinary
    /// thumb machinery, offline included), then a local
    /// showroom row of the same id (locally submitted items
    /// never enter `showroom_live`). Empty only when no source
    /// exists at all.
    pub(super) fn library_cover(&self, item_id: &str) -> String {
        let cover = self.showroom_cover(item_id);
        if !cover.is_empty() {
            return cover;
        }
        let key = format!("sr_{item_id}");
        if let Some(e) = self.cache_entries.iter().find(|e| s(e, "key") == key) {
            if let Some(vid) = e
                .get("blocks")
                .and_then(|b| b.as_array())
                .and_then(|a| a.first())
                .map(|b| s(b, "version_id"))
                .filter(|v| !v.is_empty())
            {
                return vid;
            }
            let cover = self
                .index_covers
                .get(&s(e, "source_index_id"))
                .cloned()
                .unwrap_or_default();
            if !cover.is_empty() {
                return cover;
            }
        }
        if let Some(e) = self.local_showroom.iter().find(|e| s(e, "id") == item_id) {
            let cover = e["resolved_entries"]
                .as_array()
                .and_then(|a| a.first())
                .map(|en| s(&en["resolved"], "id"))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| {
                    self.index_covers
                        .get(&s(e, "source_index_id"))
                        .cloned()
                        .unwrap_or_default()
                });
            if !cover.is_empty() {
                return cover;
            }
        }
        String::new()
    }

    pub(super) fn showroom_cards(
        &mut self,
        ui: &mut egui::Ui,
        items: &[Value],
        mut card: impl FnMut(&mut Self, &mut egui::Ui, &Value, f32),
    ) {
        // Empty walls render blank: no placeholder text
        // (user ruling 2026-11-24).
        if items.is_empty() {
            return;
        }
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
        // Width standard (user ruling 2026-11-30): the
        // showroom walls take the #6 standard — the 280
        // minimum — replacing this helper's own 216.
        let (columns, width) = showroom_columns(ui, 280.0);
        for row in items.chunks(columns) {
            ui.horizontal_top(|ui| {
                for item in row {
                    card(self, ui, item, (width - 2.0).max(1.0));
                }
            });
        }
    }

    pub(super) fn showroom_card(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        title: &str,
        cover: &str,
        selected: bool,
        variant: CardVariant,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> egui::Rect {
        let resp = self.std_card(
            ui,
            StdCard {
                width,
                // The unified card height (user ruling
                // 2026-11-28): cover + the one body height,
                // shared with the content wall and the index
                // overview. This forwarder used to pin the
                // height to 0 and swallow the variant; both
                // now carry the caller's real values.
                min_height: width * 9.0 / 16.0 + CARD_BODY_H,
                title,
                cover,
                cover_page: 0,
                selected,
                scope: None,
                variant,
            },
            body,
        );
        // The blank-click hit test's content set: every
        // card the wall built this frame, selectable or
        // not (showroom_wall clears the list per frame).
        self.showroom.frame_rects.push(resp.response.rect);
        resp.inner
    }

    /// The unified card's Mine test, the same one the content
    /// wall and the index overview apply: the card is maintained
    /// by the signed-in user (display-name match).
    pub(super) fn card_mine(&self, maintainer: &str) -> CardVariant {
        let my_name = self
            .user
            .as_ref()
            .map(|u| s(u, "display_name"))
            .unwrap_or_default();
        if !my_name.is_empty() && maintainer == my_name {
            CardVariant::Mine
        } else {
            CardVariant::Normal
        }
    }

    pub(super) fn index_folder_of(&self, index_id: &str) -> String {
        self.indexes
            .iter()
            .find(|x| s(x, "id") == index_id)
            .map(|x| s(x, "folder_id"))
            .unwrap_or_default()
    }

    /// A showroom item's plaza folder home. The item's own server-side
    /// folder wins — that is the folder chosen in the publish dialog,
    /// and it is the same answer on every client; the local
    /// assignment map is the pre-column behavior, kept for items
    /// published before folders existed and for a user's own
    /// regrouping (empty = unassigned, shows only under 全部).
    pub(super) fn plaza_folder_of(&self, item_id: &str) -> String {
        if let Some(server) = self
            .showroom_live
            .iter()
            .find(|x| s(x, "id") == item_id)
            .map(|x| s(x, "folder_id"))
            .filter(|f| !f.is_empty())
        {
            return server;
        }
        self.plaza_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) a showroom item's plaza
    /// folder assignment. The server column is authoritative now, so
    /// this writes through to it first; a caller who may not move the
    /// item (it is someone else's) keeps a local assignment instead of
    /// failing outright.
    pub(super) fn set_plaza_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        // The server filing is attempted only while the
        // server is actually reachable (org-copy line):
        // offline it could only burn one doomed request
        // before the local mapping below does the filing
        // anyway — the copy rule's "never blocked by an
        // unreachable server" applied to the light case.
        let server = if self.org_online() {
            self.call_work(
                "POST",
                &format!("/v1/showroom/{item_id}/folder"),
                Some(json!({
                    "folder_id": if folder_id.is_empty() {
                        Value::Null
                    } else {
                        json!(folder_id)
                    },
                })),
            )
        } else {
            Err(String::new())
        };
        if server.is_ok() {
            if let Some(item) = self
                .showroom_live
                .iter_mut()
                .find(|x| s(x, "id") == item_id)
            {
                item["folder_id"] = if folder_id.is_empty() {
                    Value::Null
                } else {
                    json!(folder_id)
                };
            }
            // The local mapping is the pre-column fallback; the server
            // answer supersedes it, so drop any stale entry rather than
            // leave a value that would resurface if the item ever lost
            // its folder server-side.
            if self.plaza_item_folders.remove(item_id).is_some() {
                save_client_settings(json!({
                    "plaza_item_folders": self.plaza_item_folders.clone(),
                }));
            }
            return;
        }
        let changed = if folder_id.is_empty() {
            self.plaza_item_folders.remove(item_id).is_some()
        } else {
            self.plaza_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// A local deck's library-folder assignment (the library
    /// tree's filing): the client-side library assignment map,
    /// "" when unfiled. Local decks home in no folder column —
    /// their showroom row's folder_id names a "showroom"-scope
    /// folder (core validates it so, and the publish dialog
    /// spends it) — so the library filing is a client-side
    /// mapping in exactly the plaza local assignment's shape.
    pub(super) fn library_folder_of(&self, item_id: &str) -> String {
        self.library_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) a local deck's
    /// library-folder assignment, persisted with the client
    /// settings like the plaza map.
    pub(super) fn set_library_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        let changed = if folder_id.is_empty() {
            self.library_item_folders.remove(item_id).is_some()
        } else {
            self.library_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "library_item_folders": self.library_item_folders.clone(),
            }));
        }
    }

    /// Landing of a deck drag on a folder row (move-to-folder,
    /// user ruling 2026-12-02), consumed by the folder tree:
    /// file every dragged deck into the target folder through
    /// its own channel — plaza items through the plaza
    /// assignment (the very backend the cover's right-click
    /// 移动到文件夹 menu applies), local decks through the
    /// library assignment map. The filing is a move: each deck
    /// leaves its previous folder for the target. Decks
    /// already filed there stay silent partners; when nothing
    /// actually moves the drop says nothing, exactly like a
    /// same-folder card drop on the content wall. A target
    /// that is no longer a folder of the channel's scope
    /// fails honestly and files nothing.
    pub(super) fn deck_folder_drop(
        &mut self,
        library: bool,
        ids: Vec<String>,
        folder_id: String,
    ) {
        let scope = if library { "library" } else { "showroom" };
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == scope)
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = if library {
                self.library_folder_of(id)
            } else {
                self.plaza_folder_of(id)
            };
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        for (id, _) in &entries {
            if library {
                self.set_library_item_folder(id, &folder_id);
            } else {
                self.set_plaza_item_folder(id, &folder_id);
            }
        }
        let moved = entries.len();
        let name = s(&folder, "name");
        self.push_undo(
            if moved == 1 {
                tr("把演示移入文件夹").to_string()
            } else {
                craft_i18n::fmt(tr("把 {n} 份演示移入文件夹"), &[("n", &moved.to_string())])
            },
            UndoAction::DeckFolderFiled { library, entries },
        );
        self.changed(if library {
            Change::Library
        } else {
            Change::ShowroomLive
        });
        self.msg = if moved == 1 {
            craft_i18n::fmt(tr("已把演示移入文件夹「{folder}」"), &[("folder", &name)])
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份演示移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }

    /// Replace the merged 全部 wall's manual seat order,
    /// persisted with the client settings like the filing
    /// maps (the setter deck_order_move and its undo / redo
    /// arms all run through, so a restore can never disagree
    /// with a drop about where the order lives).
    pub(super) fn set_all_wall_seats(&mut self, seats: Vec<String>) {
        if seats == self.all_wall_seats {
            return;
        }
        self.all_wall_seats = seats;
        save_client_settings(json!({
            "all_wall_seats": self.all_wall_seats.clone(),
        }));
    }

    /// Perform a #10 order drag's drop (user ruling
    /// 2026-12-02): seat the dragged cards in front of
    /// `before` — a selection id of the merged wall — or at
    /// the visible wall's end when it is None. The content
    /// wall's card_drag_move, one wall over: the move is
    /// simulated on the display order first, and a drop that
    /// changes nothing stays silent (no write, no undo, no
    /// message). The seat list is rewritten whole from the
    /// merged display order, so it speaks for every entry
    /// the wall carries — under a zone filter the end seat
    /// lands just past the last visible card, and hidden
    /// entries keep their relative order around the moved
    /// set. No deck record is touched: the list is this
    /// client's view state (see load_all_wall_seats), so
    /// server decks reorder without a copy and local decks
    /// without a store write.
    pub(super) fn deck_order_move(&mut self, ids: Vec<String>, before: Option<String>) {
        if let Some(b) = &before {
            if ids.contains(b) {
                return;
            }
        }
        let order: Vec<String> = self
            .all_zone_entries()
            .iter()
            .map(Self::sr_entry_sel_id)
            .collect();
        let visible: Vec<String> = self
            .all_wall_items()
            .iter()
            .map(Self::sr_entry_sel_id)
            .collect();
        let mut next: Vec<String> = order
            .iter()
            .filter(|id| !ids.contains(id))
            .cloned()
            .collect();
        let at = match &before {
            Some(b) => next.iter().position(|id| id == b).unwrap_or(next.len()),
            None => {
                // The visible wall's end in the full order:
                // just past its last remaining member.
                let mut end = next.len();
                for (idx, id) in next.iter().enumerate() {
                    if visible.contains(id) {
                        end = idx + 1;
                    }
                }
                end
            }
        };
        for (k, id) in ids.iter().enumerate() {
            next.insert(at + k, id.clone());
        }
        if next == order {
            return;
        }
        let prev = self.all_wall_seats.clone();
        let moved = ids.len();
        self.set_all_wall_seats(next);
        self.push_undo(
            if moved == 1 {
                tr("移动演示").to_string()
            } else {
                craft_i18n::fmt(tr("移动 {n} 份演示"), &[("n", &moved.to_string())])
            },
            UndoAction::DeckOrderMoved { seats: prev },
        );
        self.msg = craft_i18n::fmt(tr("已移动 {n} 份演示"), &[("n", &moved.to_string())]);
    }

    /// The #10 order drag's per-frame housekeeping (user
    /// ruling 2026-12-02): run the long-press gate of a live
    /// order press — the content wall's gate block, one wall
    /// over. An armed gate never cancels on release (the
    /// gate's own rule), so on the release frame the press
    /// still stands while the cards render: their click
    /// branches read it and stand down, and all_wall's
    /// resolve performs the drop before the press retires.
    /// Escape aborts an armed drag. No payload is set:
    /// nothing outside the wall consumes this drag.
    pub(super) fn all_order_housekeep(&mut self, ui: &mut egui::Ui) {
        if self.showroom.zone != "all" {
            self.showroom.order_press = None;
            return;
        }
        let cancel = match &mut self.showroom.order_press {
            Some(press) => matches!(press.gate.update(ui.ctx()), LongPressStep::Cancel),
            None => false,
        };
        if cancel {
            self.showroom.order_press = None;
        }
        if matches!(&self.showroom.order_press, Some(p) if p.gate.armed)
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.showroom.order_press = None;
        }
    }

    /// The #10 order drag's drop resolution, run at the end
    /// of all_wall with this frame's card geometry — the
    /// content wall's card_drag_resolve in the merged wall's
    /// flatter shape: one list, no folder groups, no merge
    /// target. While the drag is armed it paints the seam
    /// (the shared painters in drag.rs) and the ghost; on
    /// release it performs the drop through deck_order_move.
    pub(super) fn all_order_resolve(&mut self, ui: &mut egui::Ui) {
        let Some(press) = self.showroom.order_press.clone() else {
            return;
        };
        if !press.gate.armed {
            return;
        }
        let pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
        let Some(pos) = pos else {
            return;
        };
        let clip = ui.clip_rect();
        if !clip.contains(pos) {
            return;
        }
        // The seat under the pointer: Some(id) seats in
        // front of that card, None appends to the wall.
        let mut before: Option<String> = None;
        let mut target_known = false;
        if let Some((hid, hrect)) = self
            .showroom
            .order_rects
            .iter()
            .find(|(_, r)| r.contains(pos))
            .map(|(id, r)| (id.clone(), *r))
        {
            target_known = true;
            if pos.x < hrect.center().x {
                before = Some(hid);
            } else {
                // After the hovered card: in front of its
                // successor, or the wall's end.
                before = self
                    .showroom
                    .order_rects
                    .iter()
                    .skip_while(|(id, _)| id != &hid)
                    .nth(1)
                    .map(|(id, _)| id.clone());
            }
        } else if !self.showroom.order_rects.is_empty() {
            // Off a card but inside the wall: above the
            // first card aims at its head seat; anywhere
            // else falls to the wall's end (the single
            // group's end, the content wall's block rule).
            target_known = true;
            let first = self.showroom.order_rects[0].clone();
            if pos.y < first.1.top() {
                before = Some(first.0);
            }
        }
        if target_known {
            match &before {
                Some(bid) => {
                    if let Some((_, r)) =
                        self.showroom.order_rects.iter().find(|(id, _)| id == bid)
                    {
                        paint_seam_line_before(ui.painter(), *r, clip);
                    }
                }
                None => {
                    if let Some((_, r)) = self.showroom.order_rects.last() {
                        paint_seam_line_after(ui.painter(), *r, clip);
                    }
                }
            }
        }
        // The ghost, painted last so it floats over the
        // wall — the shared painter, clamped into the wall
        // the content wall's way.
        let mut top_left = pos - press.grab;
        top_left.x = top_left
            .x
            .clamp(clip.left(), (clip.right() - press.size.x).max(clip.left()));
        top_left.y = top_left
            .y
            .clamp(clip.top(), (clip.bottom() - press.size.y).max(clip.top()));
        let ghost = egui::Rect::from_min_size(top_left, press.size);
        paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
        // Perform the drop on release.
        if target_known && ui.input(|i| i.pointer.any_released()) {
            self.deck_order_move(press.ids.clone(), before);
        }
    }

    /// The plaza sidebar's folders ("showroom" scope) in tree
    /// order, as (id, name, depth) — the move menu's targets.
    pub(super) fn plaza_folder_options(&self) -> Vec<(String, String, usize)> {
        let mut folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        fn depth_of(folders: &[Value], f: &Value) -> usize {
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
        let mut ordered: Vec<Value> = Vec::new();
        fn walk(folders: &[Value], parent: &str, out: &mut Vec<Value>) {
            for f in folders {
                if s(f, "parent_id") == parent {
                    out.push(f.clone());
                    let id = s(f, "id");
                    walk(folders, &id, out);
                }
            }
        }
        walk(&folders, "", &mut ordered);
        for f in &folders {
            if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
                ordered.push(f.clone());
            }
        }
        ordered
            .iter()
            .map(|f| (s(f, "id"), s(f, "name"), depth_of(&folders, f)))
            .collect()
    }

    /// The plaza wall's items bucketed by their folder, in sidebar tree
    /// order, with unassigned items collected last. Empty folders are
    /// dropped — a 「0 份」 heading is noise, and the sidebar tree still
    /// shows them. The label carries the folder's tree indentation so a
    /// subfolder reads as one even without the sidebar beside it.
    pub(super) fn plaza_folder_groups(
        &self,
        items: &[Value],
    ) -> Vec<(String, String, Vec<Value>)> {
        // Read the folder off the item itself rather than through
        // `plaza_folder_of`, which would re-scan the whole live list per
        // item — the same answer, one pass instead of a quadratic one.
        let folder_of = |it: &Value| -> String {
            let server = s(it, "folder_id");
            if !server.is_empty() {
                return server;
            }
            self.plaza_item_folders
                .get(&s(it, "id"))
                .cloned()
                .unwrap_or_default()
        };
        let mut out: Vec<(String, String, Vec<Value>)> = Vec::new();
        for (fid, name, depth) in self.plaza_folder_options() {
            let list: Vec<Value> = items
                .iter()
                .filter(|it| folder_of(it) == fid)
                .cloned()
                .collect();
            if list.is_empty() {
                continue;
            }
            out.push((fid, format!("{}{name}", "　".repeat(depth)), list));
        }
        // Items whose folder is gone (deleted elsewhere) fall back here
        // rather than disappear from the wall.
        let rest: Vec<Value> = items
            .iter()
            .filter(|it| {
                let f = folder_of(it);
                f.is_empty() || !out.iter().any(|(id, _, _)| *id == f)
            })
            .cloned()
            .collect();
        if !rest.is_empty() {
            out.push((String::new(), tr("未分类").to_string(), rest));
        }
        out
    }

    /// Folder-delete bookkeeping for plaza assignments, run on
    /// the delete drain BEFORE the refresh reloads the folder
    /// list (the deleted record is still readable here). Mirrors
    /// the core's own semantics: "lift" promotes the deleted
    /// folder's items to its parent (subfolder items keep their
    /// folders — the subfolders themselves are promoted, not
    /// deleted); "trash" removes the whole subtree, so items
    /// homed anywhere inside it become unassigned.
    pub(super) fn apply_plaza_folder_delete(&mut self, id: &str, mode: &str) {
        if self.plaza_item_folders.is_empty() {
            return;
        }
        let showroom_folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == "showroom")
            .cloned()
            .collect();
        let parent = showroom_folders
            .iter()
            .find(|f| s(f, "id") == id)
            .map(|f| s(f, "parent_id"))
            .unwrap_or_default();
        // subtree of `id` within the showroom scope (id included)
        let mut subtree: Vec<String> = vec![id.to_string()];
        let mut grew = true;
        while grew {
            grew = false;
            for f in &showroom_folders {
                let fid = s(f, "id");
                if !subtree.contains(&fid) && subtree.contains(&s(f, "parent_id")) {
                    subtree.push(fid);
                    grew = true;
                }
            }
        }
        let mut changed = false;
        if mode == "trash" {
            let before = self.plaza_item_folders.len();
            self.plaza_item_folders
                .retain(|_, fid| !subtree.contains(fid));
            changed = self.plaza_item_folders.len() != before;
        } else {
            for fid in self.plaza_item_folders.values_mut() {
                if *fid == id {
                    *fid = parent.clone();
                    changed = true;
                }
            }
            // A root folder's parent is "": promoted items
            // become unassigned (the empty value is not a home).
            if parent.is_empty() {
                let before = self.plaza_item_folders.len();
                self.plaza_item_folders.retain(|_, fid| !fid.is_empty());
                changed = changed || self.plaza_item_folders.len() != before;
            }
        }
        if changed {
            save_client_settings(json!({
                "plaza_item_folders": self.plaza_item_folders.clone(),
            }));
        }
    }

    /// Does an item whose home is `folder_id` pass the folder filter?
    /// The filter Some("") is the index page's 未分类 node: it
    /// matches exactly the items whose folder_id is empty (NULL).
    pub(super) fn folder_filter_ok(&self, filter: &Option<String>, folder_id: &str) -> bool {
        match filter {
            None => true,
            Some(f) => f == folder_id,
        }
    }

    /// The inbox drag's per-frame housekeeping (move-to-folder,
    /// user ruling 2026-12-02): run the long-press gate of a
    /// live inbox press, set / keep warm the InboxFolderDrag
    /// payload once armed, paint the ghost, and retire the
    /// press when the gesture ends without the folder tree
    /// consuming it — a release anywhere else is a cancel:
    /// inbox cards have no in-wall drop semantics. The folder
    /// tree renders before the wall and consumes sidebar
    /// drops itself, retiring the press there, so a release
    /// over a folder row never reaches this code with a live
    /// press. Mirrors the deck drag's housekeeping
    /// (App::deck_drag_housekeep), one payload over.
    pub(super) fn inbox_drag_housekeep(&mut self, ui: &mut egui::Ui) {
        enum Step {
            Keep,
            Cancel,
            Arm,
        }
        let step = match &mut self.showroom.inbox_press {
            None => Step::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => Step::Keep,
                LongPressStep::Cancel => Step::Cancel,
                LongPressStep::Arm => Step::Arm,
            },
        };
        match step {
            Step::Cancel => self.showroom.inbox_press = None,
            Step::Arm => {
                if let Some(press) = &self.showroom.inbox_press {
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        InboxFolderDrag {
                            ids: press.ids.clone(),
                        },
                    );
                }
            }
            Step::Keep => {}
        }
        if let Some(press) = &self.showroom.inbox_press {
            if press.gate.armed {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    InboxFolderDrag {
                        ids: press.ids.clone(),
                    },
                );
                // The ghost: the content wall's drag ghost at
                // the pointer, wearing the pressed card's grip.
                if let Some(pos) = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                }) {
                    let ghost = egui::Rect::from_min_size(pos - press.grab, press.size);
                    paint_drag_ghost(ui, ghost, &press.title, press.ids.len());
                }
            }
        }
        // Escape aborts a drag at the plugin level (the payload
        // is cleared at pass start): mirror that in the press
        // state so the ghost disappears too (content_wall's
        // CardDrag discipline).
        if matches!(&self.showroom.inbox_press, Some(p) if p.gate.armed)
            && egui::DragAndDrop::payload::<InboxFolderDrag>(ui.ctx()).is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.showroom.inbox_press = None;
        }
        // The press watch ends with the gesture: a release the
        // folder tree did not consume cancels the drag.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.showroom.inbox_press = None;
        }
    }

    /// An inbox share's folder assignment (the inbox tree's
    /// filing): the client-side inbox assignment map, "" when
    /// unfiled. A share record homes in no folder model — no
    /// column, and core's folder backfill carries only
    /// indexes and content blocks — so the inbox filing is a
    /// client-side mapping in exactly the library decks'
    /// assignment shape, keyed by item_id (the wall's own
    /// identity space).
    pub(super) fn inbox_folder_of(&self, item_id: &str) -> String {
        self.inbox_item_folders
            .get(item_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Set (or, with an empty folder id, clear) an inbox
    /// share's folder assignment, persisted with the client
    /// settings like the library map.
    pub(super) fn set_inbox_item_folder(&mut self, item_id: &str, folder_id: &str) {
        if item_id.is_empty() {
            return;
        }
        let changed = if folder_id.is_empty() {
            self.inbox_item_folders.remove(item_id).is_some()
        } else {
            self.inbox_item_folders
                .insert(item_id.to_string(), folder_id.to_string())
                .as_deref()
                != Some(folder_id)
        };
        if changed {
            save_client_settings(json!({
                "inbox_item_folders": self.inbox_item_folders.clone(),
            }));
        }
    }

    /// Landing of an inbox drag on a folder row (move-to-folder,
    /// user ruling 2026-12-02), consumed by the inbox scope's
    /// folder tree: file every dragged share into the target
    /// folder through the inbox assignment map. The filing is
    /// a move: each share leaves its previous folder for the
    /// target. Shares already filed there stay silent
    /// partners; when nothing actually moves the drop says
    /// nothing, exactly like a same-folder deck drop. A
    /// target that is no longer a folder of the inbox scope
    /// fails honestly and files nothing.
    pub(super) fn inbox_folder_drop(&mut self, ids: Vec<String>, folder_id: String) {
        let Some(folder) = self
            .folders
            .iter()
            .find(|f| s(f, "id") == folder_id && s(f, "scope") == "inbox")
            .cloned()
        else {
            self.msg = tr("移动失败：目标文件夹不存在").into();
            return;
        };
        let mut entries: Vec<(String, String)> = Vec::new();
        for id in &ids {
            let cur = self.inbox_folder_of(id);
            if cur != folder_id {
                entries.push((id.clone(), cur));
            }
        }
        if entries.is_empty() {
            return;
        }
        for (id, _) in &entries {
            self.set_inbox_item_folder(id, &folder_id);
        }
        let moved = entries.len();
        let name = s(&folder, "name");
        self.push_undo(
            if moved == 1 {
                tr("把演示移入文件夹").to_string()
            } else {
                craft_i18n::fmt(tr("把 {n} 份演示移入文件夹"), &[("n", &moved.to_string())])
            },
            UndoAction::InboxFolderFiled { entries },
        );
        self.changed(Change::Inbox);
        self.msg = if moved == 1 {
            craft_i18n::fmt(tr("已把演示移入文件夹「{folder}」"), &[("folder", &name)])
        } else {
            craft_i18n::fmt(
                tr("已把 {n} 份演示移入文件夹「{folder}」"),
                &[("n", &moved.to_string()), ("folder", &name)],
            )
        };
    }
    /// Ctrl+V landing on an open deck's page wall (paste
    /// phase 2, plan §3 #211): the fragment's pages join
    /// the deck's WORKING order after the selected page
    /// (the end when nothing is selected) — the same
    /// working order the drag seam rearranges, saved
    /// through the same 另存为我的演示 channel, so the
    /// pinned deck itself is never written. Each pasted
    /// page first becomes its own block （未分类） and
    /// enters the order as a reference to that block's
    /// current version.
    pub(super) fn paste_into_deck_wall(&mut self, bytes: &[u8]) {
        let Some((seat, item, display)) = (|| {
            let SrFrame::Deck(st) = self.showroom.stack.top() else {
                return None;
            };
            let display = deck_display_pages(st);
            let seat = st
                .selected_page
                .map(|sel| (sel + 1).min(display.len()))
                .unwrap_or(display.len());
            Some((seat, st.item.clone(), display))
        })() else {
            return;
        };
        // Duplicate guard (phase 2 item 3): the whole
        // segment already sits in the working order, in
        // order — inserting it again would double it in
        // silence. Checked before anything is published,
        // so a refused paste leaves no orphan blocks.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = self.deck_pages_entity_ids(&item, &display);
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该演示中（同序），未重复插入",
                        frag.len()
                    );
                    return;
                }
            }
        }
        let (refs, total, failed) = self.paste_pages_as_refs(bytes);
        if refs.is_empty() {
            if total > 0 {
                self.say("粘贴失败：页面未能成块");
            }
            return;
        }
        let n = refs.len();
        if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
            let mut order = deck_display_pages(st);
            let at = seat.min(order.len());
            for (k, (version_id, slot)) in refs.into_iter().enumerate() {
                order.insert(
                    at + k,
                    ShowroomPage {
                        version_id,
                        slot,
                        note: String::new(),
                    },
                );
            }
            st.reorder = Some(order);
            st.selected_page = Some(at + n - 1);
            // A fresh change retires the previous save's
            // note (deck_move_page's discipline).
            st.saved_copy = None;
        }
        if failed > 0 {
            self.say(format!(
                "已插入 {n} 页到工作序（另有 {failed} 页失败）；点「另存为我的演示」生成新稿，原稿不变"
            ));
        } else {
            self.say(format!(
                "已插入 {n} 页到工作序；点「另存为我的演示」生成新稿，原稿不变"
            ));
        }
    }

    /// Ctrl+V landing on the 我的 wall — and, by the plan's
    /// §3 ruling, on the 全部 wall too (paste phase 2 item
    /// 2, user ruling 2026-12-01): a paste on a deck wall
    /// has no sequence to land in, so the fragment BECOMES
    /// a new local deck — pages to blocks, blocks to a
    /// locked page sequence, the sequence into the local
    /// library through the same composition
    /// save_reordered_copy saves through. On the 全部 wall
    /// the product still lands in 我的 (that wall mixes
    /// every zone's sources; a deck created there would
    /// have no clear home), and the completion line names
    /// the destination either way — the 明示 the plan asks
    /// for. On the 我的 wall the view switches to 本地演示
    /// so the new deck is on screen when the paste lands.
    pub(super) fn paste_create_local_deck(&mut self, bytes: &[u8], from_all: bool) {
        // Whole-sequence duplicate guard (phase 2 item 3):
        // a fragment whose page sequence exactly matches an
        // existing index's must not silently become a
        // second deck of the same pages.
        if let Some(name) = self.seq_fp_duplicate_name(bytes) {
            self.msg = format!("同样的页序已存在索引「{name}」，未重复新建");
            return;
        }
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法新建本地演示".into();
            return;
        };
        let (refs, total, failed) = self.paste_pages_as_refs(bytes);
        if refs.is_empty() {
            if total > 0 {
                self.say("粘贴失败：页面未能成块");
            }
            return;
        }
        // The name takes the clipboard's source label (the
        // #7 fragment-index naming, one object kind over):
        // a named source reads 「{source} 剪贴板演示」, an
        // unnamed one just 「剪贴板演示」.
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        let name = if source.is_empty() || source.contains("剪贴板") {
            "剪贴板演示".to_string()
        } else {
            format!("{source} 剪贴板演示")
        };
        match local.save_reordered_showroom_copy(&name, "", &refs) {
            Ok(_) => {
                if !from_all {
                    self.showroom.library_view = 4;
                }
                self.refresh_local();
                if failed > 0 {
                    self.say(format!(
                        "已新建本地演示「{name}」（{} 页，另有 {failed} 页失败），在演示厅「我的」· 本地演示",
                        refs.len()
                    ));
                } else {
                    self.say(format!(
                        "已新建本地演示「{name}」（{} 页），在演示厅「我的」· 本地演示",
                        refs.len()
                    ));
                }
            }
            Err(e) => self.msg = format!("新建本地演示失败：{e}"),
        }
    }
}
