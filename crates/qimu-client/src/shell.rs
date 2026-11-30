//! Persistent desktop chrome and workspace slots shared by every top-level page.

use super::*;

impl Page {
    pub(super) const ALL: [Self; 7] = [
        Self::Home,
        Self::Showroom,
        Self::Products,
        Self::Index,
        Self::Content,
        Self::Trash,
        Self::Settings,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Home => "主页",
            Self::Showroom => "演示厅",
            Self::Products => "产品",
            Self::Content => "页面",
            Self::Index => "索引页",
            Self::Trash => "回收站",
            Self::Settings => "设置",
            Self::Messages => "消息中心",
        }
    }

    pub(super) fn icon(self) -> ChromeIcon {
        match self {
            Self::Home => ChromeIcon::Home,
            Self::Showroom => ChromeIcon::Showroom,
            Self::Products => ChromeIcon::Product,
            Self::Index => ChromeIcon::Index,
            Self::Content => ChromeIcon::Content,
            Self::Trash => ChromeIcon::Trash,
            Self::Settings => ChromeIcon::Settings,
            Self::Messages => ChromeIcon::Bell,
        }
    }
}

/// One resolved page identity (see App::page_identity): the
/// number the chip shows, the page name its hover reads, and
/// the path chain the menu row prints. Every full page now
/// carries a number (the last five name-only pages were
/// numbered by the user ruling of 2026-11-30); dialogs and
/// standalone windows take the chip over with their own
/// number (see dialog).
pub(super) struct PageIdentity {
    pub(super) no: Option<String>,
    pub(super) name: String,
    pub(super) path: Vec<String>,
}

impl PageIdentity {
    fn new(no: Option<&str>, name: String, path: Vec<String>) -> Self {
        Self {
            no: no.map(str::to_owned),
            name,
            path,
        }
    }

    /// A dialog or standalone window takes the chip over with
    /// its own number and name; the path stays the underlying
    /// page's. (Dialog numbering, user ruling 2026-11-30:
    /// dialogs with a prototype counterpart take its 401-421
    /// number, client-only dialogs and windows take fresh 4xx
    /// slots from 423 up.)
    fn dialog(&mut self, no: &str, name: &str) {
        self.no = Some(no.to_string());
        self.name = name.to_string();
    }
}

impl App {
    pub(super) fn workspace_ui(&mut self, ui: &mut egui::Ui) {
        self.shell_chrome(ui);
        self.shell_sidebar(ui);
        self.page_footer(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette_color(APP_BG)))
            .show(ui, |ui| {
                ui.push_id(self.page.label(), |ui| {
                    // The native sequence thumbnails view
                    // (#211 convergence, user ruling
                    // 2026-11-30) covers its home page's body
                    // while open — the deck bar, the sidebar
                    // and the footer stay live around it, so
                    // the other view buttons switch away and
                    // back folds one level at a time.
                    if self.seq_thumbs_here() {
                        self.seq_thumbs_body(ui);
                        return;
                    }
                    // The notes view (#212, view slots phase
                    // 2) covers its home page's body the same
                    // way: one #212 site-wide, homed on the
                    // page it was opened from, over whatever
                    // stack that page carries underneath —
                    // the stack itself is never touched by
                    // the view's opening.
                    if self.notes_here() {
                        self.notes_body(ui);
                        return;
                    }
                    // The normal view (#216) and the content
                    // block's view cover their home page's
                    // body the same way (view slots phase 4)
                    // — two separate slots (ruling 2026-12-01
                    // 00:29), each checked on its own home
                    // scope; neither covers the other's page.
                    if self.normal_here() {
                        self.normal_slot_body(ui);
                        return;
                    }
                    if self.unit_here() {
                        self.unit_slot_body(ui);
                        return;
                    }
                    match self.page {
                        Page::Home => self.page_home(ui),
                        Page::Showroom => self.sr_main_body(ui),
                        Page::Products => self.pd_main_body(ui),
                        Page::Content => self.ct_main_body(ui),
                        Page::Index => self.ix_main_body(ui),
                        Page::Trash => self.page_trash(ui),
                        Page::Settings => self.st_main_body(ui),
                        Page::Messages => self.page_messages(ui),
                    }
                });
                // Toolbar divider, central segment (plan B,
                // user ruling 2026-11-30): the content area
                // under the toolbar draws the divider on its
                // own top row — a line drawn by the toolbar
                // panel itself either sat ~1px under the
                // buttons (at its content band's bottom) or
                // vanished under the later panels (at its
                // outer edge). Painted last in this closure,
                // over the panel fill and the page bodies' top
                // margin (every body keeps the shared 20px top
                // inset, so this row is never content), on the
                // panel's own layer — menus and dialogs ride
                // above it. max_rect() is this panel's full
                // rect and its frame carries no margin, so
                // min.y IS the panel's top edge — the row
                // directly under the toolbar's outer bottom
                // edge, a true 6px under the toolbar buttons;
                // +0.5 centers the 1px stroke on that row. The
                // sidebar paints the matching segment over its
                // own width (sidebar.rs shell_sidebar); the two
                // abut into one full-width line.
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.min.y + 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
            });
        self.workspace_control_windows(ui.ctx());
        self.prototype_dialogs_ui(ui.ctx());
    }

    pub(super) fn navigate_to(&mut self, page: Page) {
        // 本机「产品功能」关闭时（设置口径 2026-11-30），去
        // 产品页的导航一律改落主页——分享卡等深链入口也由
        // 此收口，本机产品数据不动。
        let page = if page == Page::Products && !super::settings_ui::products_enabled() {
            Page::Home
        } else {
            page
        };
        // The normal view's unsaved edits block the tear-down
        // this navigation performs (its confirm strip speaks).
        if self.normal_view_blocks_navigation() {
            return;
        }
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        // View slots are NOT torn down here (view-slots
        // definition, user ruling 2026-12-01): an open view
        // survives page switches — it simply does not render
        // off its home page (home scoping decides where a
        // slot shows), and returning to its home page brings
        // it back. Only closing it, or opening a new view of
        // its kind, ends a slot.
        self.index_maintenance_return = None;
        self.page = page;
        self.deep_source = None;
        self.review.jump_source = None;
        // Entering a board lands on its 全部 selection (user
        // ruling 2026-11-24): the showroom zones and the two
        // folder-filtered pages reset their sidebar selection.
        // Only the selection resets — each page's drill stack
        // and frame state survive page switches as before, and
        // returning from a drill-down restores its frame, so
        // this never fires mid-drill (drill returns pop frames,
        // they do not navigate). Deep jumps that set self.page
        // directly carry their own target and are exempt.
        match page {
            Page::Showroom => {
                self.showroom.folder = None;
                self.showroom.library_view = 0;
                self.showroom.share_source = 0;
                self.showroom.all_filter = 0;
                self.showroom.all_search.clear();
            }
            Page::Index => {
                self.index.overview_folder = None;
            }
            Page::Content => {
                self.content.folder_filter = None;
                // Navigation never carries a pending wall
                // scroll: the reset above changes the selection
                // only (user ruling 2026-11-26, direction B).
                self.content.scroll_intent = None;
            }
            Page::Products => {
                self.products.folder_sel = None;
                self.products.search.clear();
                self.products.stale = true;
            }
            _ => {}
        }
    }

    fn shell_chrome(&mut self, ui: &mut egui::Ui) {
        // ==== Main-window chrome: menu bar 32 + toolbar 36 = 68px.
        // (User ruling 2026-11-24: no in-app title bar — the HTML
        // prototype's .titlebar was a web-page imitation of a
        // desktop title bar; the client window uses the OS title
        // bar, which already shows the app title and the window
        // controls. The version string lives in the About dialog
        // and the update section; the current page is marked in
        // the toolbar tabs.)
        // no status bar — the message channel floats as a toast.
        // The menu bar sits on --panel, the toolbar on --bg, each
        // closed by a 1px --line (drawn by hand — the panels' own
        // separator lines stay off).
        // ====
        // Page identity still resolves through page_identity()
        // alone (the deck-bar page chip reads it; the menu row
        // no longer renders a path text — user ruling
        // 2026-11-30).
        self.menu_bar(ui);
        self.toolbar(ui);
    }

    /// The client's single page-identity resolution (page
    /// identity layer, phase 1): the current page + frame stack
    /// + key state in, (page number, page name, path chain) out.
    /// The deck-bar page chip and the menu-row path text both
    /// read from here; nothing else in the client computes a
    /// page number or name of its own.
    ///
    /// Numbering follows the prototype's map (orient audit
    /// §三): top pages 1–9, content blocks at a unified #101,
    /// showroom decks unified per page kind (thumbnails #211,
    /// notes #212, normal #216 — same page, same number,
    /// whatever deck is open; the views are pages in their
    /// own right since the user ruling 2026-11-30; #216 for
    /// the normal view — which the prototype keeps as a mode
    /// of #211 — was confirmed by the user ruling 2026-11-30,
    /// completing the deck view family: 211 thumbnails /
    /// 212 notes / 213 presenter / 214 play / 215 edit-page /
    /// 216 normal),
    /// full-page overlays 401+. Three user rulings override the
    /// prototype: the index detail is split off the overview as
    /// #7c–#7g by its five views (2026-11-27; the prototype
    /// keeps both at #7 and leans on the path text), every
    /// content block's detail is the single page #101 rather
    /// than the prototype's per-block 101+order (2026-11-30;
    /// the number belongs to the view, not the object), and the
    /// chip sits at the bottom bar's left end (2026-11-27,
    /// final seat — a content-column header strip tried
    /// earlier the same day was superseded and removed).
    /// A later ruling (2026-11-30) numbers the five pages
    /// that used to show their name alone: message center
    /// #412 and review detail #420 (the prototype's own
    /// dialog numbers), create-index #7h, trash preview #9b,
    /// and submission view #422 — #421 is the prototype's
    /// pushChkDlg, so that one defers a seat.
    pub(super) fn page_identity(&self) -> PageIdentity {
        let mut id = self.page_frame_identity();
        // Full-page overlays and dialogs resolve first
        // (prototype currentPageNo order: dialog stack → drill
        // stack → top page). Dialogs and standalone windows
        // carry their own numbers (user ruling 2026-11-30):
        // the prototype's dialog number where a counterpart
        // exists, a fresh 4xx slot for client-only ones.
        if let Some(top) = self.overlays.last() {
            match top {
                Overlay::Light(_) => {
                    id.no = Some("406".to_string());
                    id.name = "大图预览".to_string();
                    id.path.push("大图预览".to_string());
                }
                Overlay::PageEdit(_) => {
                    id.no = Some("215".to_string());
                    id.name = "编辑这一页".to_string();
                    id.path.push("编辑这一页".to_string());
                }
                Overlay::Present(st) => {
                    let view = if st.speaker {
                        "演讲者视图"
                    } else {
                        "放映页"
                    };
                    id.no = Some(if st.speaker { "214" } else { "213" }.to_string());
                    id.name = format!("演示厅 · {} · {view}", st.title);
                    id.path.push(view.to_string());
                }
                Overlay::AllVersions { .. } => id.dialog("423", "全部历史版本"),
                Overlay::PickTemplate(_) => id.dialog("424", "从模板新建"),
                Overlay::DeckInfo(_) => id.dialog("425", "演示稿信息"),
                Overlay::InsertOrder(_) => id.dialog("426", "调整插入顺序"),
                Overlay::DraftPublish(_) => id.dialog("401", "发布草稿"),
                Overlay::Confirm(st) => id.dialog("427", &st.title),
            }
        } else if self.push_dialog.is_some() {
            // 申请公开 — the prototype's applyDlg (#411); its
            // self-recommend variant (#410 submitDlg) has no
            // separate client dialog and rides this number.
            id.dialog("411", "申请公开");
        } else if self.pull_dialog.is_some() {
            // 收进我的 — the prototype's pullDlg (#408).
            id.dialog("408", "收进我的");
        } else if self.share_dialog.is_some() {
            // 分享 — the prototype's shareDlg (#409); sharing
            // into a group (#415 shareIntoDlg) is this dialog's
            // group mode and rides this number.
            id.dialog("409", "分享");
        } else if self.login_open {
            id.dialog("428", "登录");
        } else if self.about_open {
            id.dialog("429", "关于启幕");
        } else if self.workspace_controls.search_open {
            // The search-results window floats above the page;
            // a client-only window with its own number, and
            // the path stays the page's own.
            id.dialog("430", "搜索结果");
        } else if self.msg_clear_open {
            id.dialog("431", "清除消息");
        } else if self.folder_sync_open {
            id.dialog("432", "同步服务器目录");
        } else if self.import_dup_prompt.is_some() {
            id.dialog("433", "重复导入提示");
        } else if self.folder_delete_confirm.is_some() {
            id.dialog("434", "删除文件夹");
        } else if self.page_merge.is_some() {
            id.dialog("435", "合并页面");
        } else if self.suspected_prompt.is_some() {
            id.dialog("436", "疑似重复提示");
        }
        id
    }

    /// Identity of the frame the user is actually looking at,
    /// before the overlay layer has its say.
    fn page_frame_identity(&self) -> PageIdentity {
        // The native sequence thumbnails view is the #211
        // page wherever it opens (user rulings 2026-11-30:
        // page numbers belong to the view; the hosted sorter
        // it replaces carried no number at all and left the
        // badge sitting on #7c). The overlay layer still
        // resolves above this (a Light over it reads 406).
        if let Some(st) = &self.view_slots.thumbnails {
            if st.home == self.page {
                let home_label = match st.home {
                    Page::Index => "索引",
                    Page::Content => "页面",
                    Page::Showroom => "演示厅",
                    _ => "页面",
                };
                return PageIdentity::new(
                    Some("211"),
                    format!("{home_label} · {} · 缩略视图", st.title),
                    vec![home_label.into(), st.title.clone(), "缩略视图".into()],
                );
            }
        }
        // The notes view is the #212 page wherever it opens
        // (view slots, phase 2): the view word follows the
        // host — a showroom deck's notes are the 讲稿视图，
        // an index's or a sequence's notes are the 备注视图 —
        // and the number is the view's own either way (page
        // numbers belong to the view, user ruling
        // 2026-11-30).
        if let Some(st) = &self.view_slots.notes {
            if st.home == self.page {
                let home_label = match st.home {
                    Page::Index => "索引",
                    Page::Content => "页面",
                    Page::Showroom => "演示厅",
                    _ => "页面",
                };
                let view_word = if st.host == NotesHost::Deck {
                    "讲稿视图"
                } else {
                    "备注视图"
                };
                let title = if st.host == NotesHost::Deck {
                    s(&st.item, "title")
                } else {
                    st.title.clone()
                };
                return PageIdentity::new(
                    Some("212"),
                    format!("{home_label} · {title} · {view_word}"),
                    vec![home_label.into(), title, view_word.into()],
                );
            }
        }
        // The normal view is the #216 page wherever it
        // opens (view slots phase 4: the slot carries its
        // home, the badge reads the slot's identity — the
        // thumbnails block's discipline, one block per view
        // kind).
        if let Some(st) = &self.view_slots.normal {
            if st.home == self.page {
                let home_label = match st.home {
                    Page::Index => "索引",
                    Page::Content => "页面",
                    Page::Showroom => "演示厅",
                    _ => "页面",
                };
                let title = s(&st.item, "title");
                return PageIdentity::new(
                    Some("216"),
                    format!("{home_label} · {title} · 普通视图"),
                    vec![home_label.into(), title, "普通视图".into()],
                );
            }
        }
        // The content block's view on an index home (a #7c
        // single entry's opening): the same view identity
        // the Content arm below gives it on its own page —
        // the values are HEAD's standing ones, read off the
        // slot now (see this phase's report: the 216 /
        // 普通视图 naming for the unit view predates the
        // slot and is flagged, not renumbered here). A
        // Content home is claimed by the Content arm, which
        // also keys the view to the open block's frame.
        if self.page == Page::Index {
            if let Some(st) = &self.view_slots.unit {
                if st.home == Page::Index {
                    return PageIdentity::new(
                        Some("216"),
                        format!("索引 · {} · 普通视图", st.title),
                        vec!["索引".into(), st.title.clone(), "普通视图".into()],
                    );
                }
            }
        }
        match self.page {
            Page::Home => PageIdentity::new(Some("1"), "主页".into(), vec!["主页".into()]),
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(st) => {
                    let title = s(&st.item, "title");
                    PageIdentity::new(
                        Some("211"),
                        format!("演示厅 · {title} · 详情页"),
                        vec!["演示厅".to_string(), title, "稿件详情".to_string()],
                    )
                }
                SrFrame::Wall => {
                    let (no, zone) = match self.showroom.zone.as_str() {
                        // 全部 (user ruling 2026-11-30): the
                        // 1-10 top segment's only free number —
                        // 1 主页 / 2 公共 / 3 我的 / 4 分享 /
                        // 5 群组 / 6 页面 / 7 索引 / 8 设置 /
                        // 9 回收站 are all taken.
                        "all" => ("10", "全部"),
                        "library" => ("3", "我的"),
                        "inbox" => ("4", "分享"),
                        "groups" => ("5", "群组"),
                        _ => ("2", "公共"),
                    };
                    PageIdentity::new(
                        Some(no),
                        format!("演示厅 · {zone}"),
                        vec!["演示厅".into(), zone.into()],
                    )
                }
            },
            Page::Content => {
                let units: Vec<&UnitState> = self
                    .content
                    .stack
                    .frames
                    .iter()
                    .filter_map(|f| match f {
                        ContentFrame::Unit(st) => Some(st),
                        ContentFrame::Wall(_) => None,
                    })
                    .collect();
                if let Some(top) = units.last() {
                    let top_name = self.unit_frame_name(top);
                    let name = if units.len() > 1 {
                        let parent = self.unit_frame_name(units[units.len() - 2]);
                        format!("子块 · {top_name}（属「{parent}」） · 下钻页")
                    } else {
                        format!("内容块 · {top_name} · 下钻页")
                    };
                    let mut path = vec!["页面".to_string()];
                    path.extend(units.iter().map(|st| self.unit_frame_name(st)));
                    let mut identity =
                        PageIdentity::new(Some(&self.unit_page_no(&top.unit_id)), name, path);
                    // The number belongs to the view (user
                    // ruling 2026-11-30): while a deck view
                    // is open on the block — the embedded
                    // normal view (#216), or a native 缩略
                    // (#211) / 备注 (#212) view in the detail
                    // body — the badge takes the view's
                    // number and name, and returning to the
                    // detail face restores #101. The overlay
                    // layer in page_identity resolves after
                    // this and keeps its priority (a #406
                    // light over a view still reads 406).
                    let view_label = if self
                        .view_slots
                        .unit
                        .as_ref()
                        .is_some_and(|state| state.unit_id == top.unit_id)
                    {
                        identity.no = Some("216".to_string());
                        Some("普通视图")
                    } else {
                        match top.deck_view {
                            UnitDeckView::Thumbnails => {
                                identity.no = Some("211".to_string());
                                Some("缩略视图")
                            }
                            UnitDeckView::Notes => {
                                identity.no = Some("212".to_string());
                                Some("备注视图")
                            }
                            UnitDeckView::Detail => None,
                        }
                    };
                    if let Some(label) = view_label {
                        identity.name = format!("内容块 · {top_name} · {label}");
                        identity.path.push(label.to_string());
                    }
                    identity
                } else if self.content.cache_open {
                    PageIdentity::new(
                        Some("6b"),
                        "本地缓存".into(),
                        vec!["页面".into(), "本地缓存".into()],
                    )
                } else {
                    PageIdentity::new(Some("6"), "页面 · 目录".into(), vec!["页面".into()])
                }
            }
            Page::Index => match self.index.stack.top() {
                IndexFrame::Detail(st) => {
                    // User ruling 2026-11-27: the detail is NOT
                    // the overview's #7 — it splits by view along
                    // the figcraft census word list (#7c–#7g).
                    let (no, view) = match st.view {
                        IndexDetailView::Wall => ("7c", "条目图墙"),
                        IndexDetailView::Commits => ("7d", "提交图"),
                        IndexDetailView::Versions => ("7e", "历史版本"),
                        IndexDetailView::Exports => ("7f", "导出记录"),
                        IndexDetailView::Lineage => ("7g", "派生关系"),
                    };
                    let mut iname = s(&st.detail["index"], "name");
                    if iname.is_empty() {
                        iname = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == st.index_id)
                            .map(|x| s(x, "name"))
                            .unwrap_or_else(|| st.index_id.clone());
                    }
                    PageIdentity::new(
                        Some(no),
                        format!("索引页 · {iname} · {view}"),
                        vec!["索引总览".into(), iname, view.into()],
                    )
                }
                // #7h (user ruling 2026-11-30): the create flow
                // takes the index family's next letter suffix,
                // after 7b and the detail views' 7c–7g.
                IndexFrame::Create(_) => PageIdentity::new(
                    Some("7h"),
                    "新建索引".into(),
                    vec!["索引总览".into(), "新建索引".into()],
                ),
                IndexFrame::Overview(_) => {
                    if self.index.overview_controls.relationships {
                        PageIdentity::new(
                            Some("7b"),
                            "索引页 · 派生关系".into(),
                            vec!["索引总览".into(), "派生关系".into()],
                        )
                    } else {
                        PageIdentity::new(Some("7"), "索引页".into(), vec!["索引总览".into()])
                    }
                }
            },
            Page::Products => match self.products.stack.top() {
                // Product pages (user ruling 2026-11-30, phase
                // 1): the top segment 1-10 is full (see the
                // showroom wall arm), so the product family
                // takes the next top number #11, and its drill
                // detail the family's first letter suffix #11b
                // (the #9 -> #9b pattern).
                ProductsFrame::Detail(st) => {
                    let name = s(&st.detail["product"], "name");
                    let name = if name.is_empty() {
                        "产品详情".to_string()
                    } else {
                        name
                    };
                    PageIdentity::new(
                        Some("11b"),
                        format!("产品 · {name} · 详情页"),
                        vec!["产品".into(), name],
                    )
                }
                ProductsFrame::Wall => {
                    PageIdentity::new(Some("11"), "产品".into(), vec!["产品".into()])
                }
            },
            Page::Trash => match self.trash.stack.top() {
                // #9b (user ruling 2026-11-30): the preview
                // frame takes the trash page's letter suffix.
                TrashFrame::Preview(st) => PageIdentity::new(
                    Some("9b"),
                    "回收站预览".into(),
                    vec!["回收站".into(), st.title.clone()],
                ),
                TrashFrame::List(_) => {
                    PageIdentity::new(Some("9"), "回收站".into(), vec!["回收站".into()])
                }
            },
            Page::Settings => {
                let sections = self.settings_sections();
                let section = sections
                    .get(self.settings.section)
                    .copied()
                    .unwrap_or_default();
                // Settings sections carry sub-numbers by
                // identity — #8.1–#8.16 over settings_ui's
                // canonical list (user ruling 2026-11-30;
                // the prototype keeps all of settings under
                // the single #8). A name the canonical list
                // does not hold keeps the bare #8.
                let no = super::settings_ui::settings_section_no(section)
                    .unwrap_or_else(|| "8".to_string());
                if section == "审批队列" {
                    match self.review.stack.top() {
                        ReviewFrame::Detail(d) => {
                            let title = self
                                .find_showroom_item(&d.item_id)
                                .map(|it| s(&it, "title"))
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| d.item_id.clone());
                            // #420 (user ruling 2026-11-30): the
                            // prototype's rejDlg number, whose
                            // seat sat empty until now.
                            PageIdentity::new(
                                Some("420"),
                                "审批详情".into(),
                                vec!["设置".into(), "审批队列".into(), title],
                            )
                        }
                        ReviewFrame::Submission(st) => {
                            let sub = st
                                .manifest
                                .as_ref()
                                .map(|m| m["submission"].clone())
                                .unwrap_or(Value::Null);
                            let mut title = s(&sub, "title");
                            if title.is_empty() {
                                title = st.sub_id.clone();
                            }
                            // #422 (user ruling 2026-11-30): the
                            // review family's next seat after
                            // #420 — #421 is the prototype's
                            // pushChkDlg, so this one defers a
                            // seat rather than collide.
                            PageIdentity::new(
                                Some("422"),
                                "投稿查看".into(),
                                vec!["设置".into(), "审批队列".into(), title],
                            )
                        }
                        ReviewFrame::Queue(_) => PageIdentity::new(
                            Some(no.as_str()),
                            "设置".into(),
                            vec!["设置".into(), "审批队列".into()],
                        ),
                    }
                } else {
                    PageIdentity::new(
                        Some(no.as_str()),
                        "设置".into(),
                        vec!["设置".into(), section.into()],
                    )
                }
            }
            Page::Messages => {
                // #412 (user ruling 2026-11-30): the message
                // center takes the prototype msgDlg number,
                // even though the client renders it as a full
                // page rather than a dialog.
                PageIdentity::new(Some("412"), "消息中心".into(), vec!["消息中心".into()])
            }
        }
    }

    /// A drilled block's display name, from its own frame
    /// payload (the units cache is only the fallback — a deep
    /// jump can open a block the wall list never loaded).
    fn unit_frame_name(&self, st: &UnitState) -> String {
        let name = s(&st.detail["unit"], "name");
        if !name.is_empty() {
            return name;
        }
        self.unit_name(&st.unit_id)
    }

    /// A drilled block's page number: always #101 (user
    /// ruling 2026-11-30, option 乙). The prototype numbers
    /// blocks by their flattened wall order (101 + position,
    /// with #199 for a block the list does not hold) — that
    /// made the number follow the object and drift as blocks
    /// are added or removed. The standing rule is that the
    /// number belongs to the view, not the object: the block
    /// detail is one view, so every block shows #101, top
    /// level and drilled sub-block alike. The unit id is no
    /// longer consulted; the parameter stays so the single
    /// call site in page_frame_identity keeps its shape.
    fn unit_page_no(&self, _unit_id: &str) -> String {
        "101".to_string()
    }
}
