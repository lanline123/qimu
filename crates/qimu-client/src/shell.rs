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
            Self::Content => "模块",
            Self::Index => "索引页",
            Self::Trash => "回收站",
            Self::Settings => "设置",
            Self::Messages => "消息中心",
            Self::Media => "媒体压缩",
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
            Self::Media => ChromeIcon::Thumbs,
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
                // The base-language light notice (user
                // ruling 2026-12-05 01:37): ONE merged
                // banner strip at the content area's top
                // for every language appended to the base
                // table's end since this client last
                // looked — never a blocking popup, never
                // one banner per language. 去排序 jumps
                // straight to the base card in settings;
                // 知道了 dismisses it. (A strip inside the
                // central panel, not a TopBottomPanel: the
                // fork's egui root does not re-export that
                // panel type.)
                if let Some(added) = self.base_lang_notice.clone() {
                    egui::Frame::NONE
                        .fill(palette_color(HOVER_BG))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(craft_i18n::fmt(
                                        tr("基准语言表新增：{langs}，已排在末尾"),
                                        &[("langs", &added.join("、"))],
                                    ))
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button(tr("知道了")).clicked() {
                                            self.base_lang_notice = None;
                                        }
                                        if ui.button(tr("去排序")).clicked() {
                                            self.base_lang_notice = None;
                                            self.navigate_to(Page::Settings);
                                            self.select_settings_section("个人偏好");
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(6.0);
                }
                ui.push_id(self.page.label(), |ui| {
                    // The native sequence thumbnails view
                    // (#100 convergence, user ruling
                    // 2026-11-30) covers its home page's body
                    // while open — the deck bar, the sidebar
                    // and the footer stay live around it, so
                    // the other view buttons switch away and
                    // back folds one level at a time.
                    if self.seq_thumbs_here() {
                        self.seq_thumbs_body(ui);
                        return;
                    }
                    // The notes view (#101, view slots phase
                    // 2) covers its home page's body the same
                    // way: one #101 site-wide, homed on the
                    // page it was opened from, over whatever
                    // stack that page carries underneath —
                    // the stack itself is never touched by
                    // the view's opening.
                    if self.notes_here() {
                        self.notes_body(ui);
                        return;
                    }
                    // The normal view (#104) covers its home
                    // page's body the same way (view slots
                    // phase 4), checked on its own home scope.
                    if self.normal_here() {
                        self.normal_slot_body(ui);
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
                        Page::Media => self.media_body(ui),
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
        self.create_index_dialog_ui(ui.ctx());
        self.media_dialogs_ui(ui.ctx());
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
                self.showroom.folder_anchor = None;
                self.showroom.library_anchor = None;
                self.showroom.inbox_anchor = None;
                self.showroom.library_view = 0;
                self.showroom.share_source = 0;
                self.showroom.all_filter = 0;
                self.showroom.all_search.clear();
            }
            Page::Index => {
                self.index.overview_folder = None;
                self.index.overview_filter = None;
                self.index.overview_scroll = None;
            }
            Page::Content => {
                self.content.folder_filter = None;
                self.content.folder_anchor = None;
                // Navigation never carries a pending wall
                // scroll: the reset above changes the selection
                // only (user ruling 2026-11-26, direction B).
                self.content.scroll_intent = None;
            }
            Page::Products => {
                self.products.folder_sel = None;
                self.products.folder_filter = None;
                self.products.folder_scroll = None;
                self.products.search.clear();
                self.products.stale = true;
            }
            _ => {}
        }
    }

    /// Double-click form of navigate_to (user ruling
    /// 2026-12-01): land on the module's home — its drill
    /// stack collapsed to the root frame and its root face
    /// restored — instead of the state the module was left
    /// in. The single-click path above is untouched: it
    /// restores the module exactly as left, stack and zone
    /// included, resetting only the sidebar selection. The
    /// reset clears only the module's own navigation state:
    /// frames above the root are destroyed by the pop, the
    /// same close a breadcrumb jump to the root crumb
    /// performs; view slots survive by their standing rule
    /// and no data is touched.
    pub(super) fn navigate_home(&mut self, page: Page) {
        self.navigate_to(page);
        match page {
            Page::Showroom => {
                // The showroom home is the org wall when the
                // client has any organisation presence, the
                // library wall when it has none (org slice
                // convergence, 2026-12-04: a standalone
                // client's home is its local layer): the
                // zone-entry sequence sr_nav_body performs
                // when the zone is picked, minus the
                // segmented control (navigate_to above
                // already reset the per-zone sidebar
                // selections).
                self.showroom.inbox_unsaved_only = false;
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                self.showroom.stack.pop_to(0);
                if self.org_presence() {
                    self.showroom.zone = "org".to_string();
                    self.showroom.all_filter = 0;
                    self.showroom.folder = None;
                    self.showroom.folder_anchor = None;
                } else {
                    self.showroom.zone = "library".to_string();
                    self.showroom.library_view = 0;
                }
            }
            Page::Index => {
                // The index home is the overview's 按目录
                // face: the 派生关系 face is a view over the
                // overview, not its root — the same field
                // the 按目录 toolbar button sets.
                self.index.overview_controls.relationships = false;
                self.index.stack.pop_to(0);
            }
            Page::Content => {
                // The wall under the 本地缓存 manager: the
                // sidebar action's return performs the same
                // two moves.
                self.content.cache_open = false;
                self.content.stack.pop_to(0);
            }
            Page::Products => {
                self.products.create_open = false;
                self.products.stack.pop_to(0);
            }
            Page::Trash => {
                self.trash.stack.pop_to(0);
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
    /// Numbering (user ruling 2026-12-01, the full
    /// renumber): pages take their module segment in
    /// navigation order — showroom 10–14 (zones 全部 10 /
    /// 公共 11 / 我的 12 / 分享 13 / 群组 14; the 我的 and
    /// 分享 sub-views dot under their zone: 12.1–12.4,
    /// 13.1–13.2), index 20 / 21 (总览·按目录 / 派生关系）,
    /// pages 30–32 （模块墙 30 / 模块详情 31 / 本地缓存
    /// 32), products 40. Drill-down pages hang off their
    /// logical parent with dotted numbers: 索引详情
    /// 20.1 (its five faces registered
    /// 20.1.1–20.1.5; the snapshot wall drilled from
    /// 历史版本 registers 20.1.6), 新建索引 20.2 已废止
    /// (2026-12-02: the create flow is the #30 wall pick
    /// plus a one-step dialog — there is no create page),
    /// 模块视图 31.1 已废止
    /// (2026-12-01 13:36: its entries reroute to the
    /// 大图预览 105; the block detail's in-page 缩略 / 备注
    /// forms stay 31.2 /
    /// 31.3), 产品详情 40.1, 回收站预览 91.1, 审批详情
    /// 92.9.1 / 投稿查看 92.9.2. A drill-down page kind
    /// carries ONE number, whatever instance or entry
    /// zone opens it — the number belongs to the page
    /// kind, not the object. The site-wide singleton
    /// views take the 100 segment: 缩略 100 (a deck
    /// opening lands here too — the deck page's face
    /// is the thumbnails view, and its dotted 10.1
    /// number was abolished the same day) / 备注 101 /
    /// 放映 102 / 演示者 103 / 普通 104 / 大图预览 105 /
    /// 编辑这一页 106 / 媒体压缩 107 (assigned by the user
    /// ruling of 2026-12-02; 107 was previously only a
    /// reservation note for an embedded edit preview that
    /// never took an identity). Pages outside the
    /// four module families take the 90 segment: 主页 90 /
    /// 回收站 91 / 设置 92 (its sections 92.1–92.16 by
    /// sidebar navigation order) / 消息中心 93. Dialogs
    /// and standalone windows keep the 401+ segment (see
    /// dialog). The chip sits at the bottom bar's left
    /// end (2026-11-27).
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
                    id.no = Some("105".to_string());
                    id.name = "大图预览".to_string();
                    id.path.push("大图预览".to_string());
                }
                Overlay::PageEdit(_) => {
                    id.no = Some("106".to_string());
                    id.name = "编辑这一页".to_string();
                    id.path.push("编辑这一页".to_string());
                }
                Overlay::Present(st) => {
                    let view = if st.speaker {
                        "演讲者视图"
                    } else {
                        "放映页"
                    };
                    id.no = Some(if st.speaker { "103" } else { "102" }.to_string());
                    id.name = format!("演示厅 · {} · {view}", st.title);
                    id.path.push(view.to_string());
                }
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
        } else if matches!(
            self.index.stack.top(),
            IndexFrame::Detail(st) if self.page == Page::Index && st.merge_dialog.is_some()
        ) {
            id.dialog("405", "发起合并 · 条目级三方合并");
        }
        id
    }

    /// Identity of the frame the user is actually looking at,
    /// before the overlay layer has its say.
    fn page_frame_identity(&self) -> PageIdentity {
        // The hosted show slot (view slots phase 3) takes
        // the frame over while a show runs: the guest draws
        // the whole window and qimu's own chrome is not
        // rendered, so this identity is a registration more
        // than a display — where a badge does resolve during
        // a hosted session it reads the show view's own
        // number (renumber 2026-12-01: Play 102 / Presenter
        // 103, the same numbers the built-in Present
        // overlay carries; the number belongs to the view
        // kind).
        if let Some(st) = &self.view_slots.show {
            let (no, view) = if st.presenter() {
                ("103", "演示者视图")
            } else {
                ("102", "放映")
            };
            return PageIdentity::new(Some(no), view.to_string(), vec![view.to_string()]);
        }
        // The native sequence thumbnails view is the #100
        // page wherever it opens (user rulings 2026-11-30:
        // page numbers belong to the view; the hosted sorter
        // it replaces carried no number at all and left the
        // badge sitting on the index detail). The overlay
        // layer still resolves above this (a Light over it
        // reads 105).
        if let Some(st) = &self.view_slots.thumbnails {
            if st.home == self.page {
                let home_label = match st.home {
                    Page::Index => "索引",
                    Page::Content => "模块",
                    Page::Showroom => "演示厅",
                    _ => "页面",
                };
                return PageIdentity::new(
                    Some("100"),
                    format!("{home_label} · {} · 缩略视图", st.title),
                    vec![home_label.into(), st.title.clone(), "缩略视图".into()],
                );
            }
        }
        // The notes view is the #101 page wherever it opens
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
                    Page::Content => "模块",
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
                    Some("101"),
                    format!("{home_label} · {title} · {view_word}"),
                    vec![home_label.into(), title, view_word.into()],
                );
            }
        }
        // The normal view is the #104 page wherever it
        // opens (view slots phase 4: the slot carries its
        // home, the badge reads the slot's identity — the
        // thumbnails block's discipline, one block per view
        // kind).
        if let Some(st) = &self.view_slots.normal {
            if st.home == self.page {
                let home_label = match st.home {
                    Page::Index => "索引",
                    Page::Content => "模块",
                    Page::Showroom => "演示厅",
                    _ => "页面",
                };
                let title = s(&st.item, "title");
                return PageIdentity::new(
                    Some("104"),
                    format!("{home_label} · {title} · 普通视图"),
                    vec![home_label.into(), title, "普通视图".into()],
                );
            }
        }
        match self.page {
            Page::Home => PageIdentity::new(Some("90"), "主页".into(), vec!["主页".into()]),
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(st) => {
                    // 缩略视图 100 (user ruling 2026-12-01
                    // 13:22): the deck page's face IS the
                    // standard thumbnails view — opening a
                    // deck lands on the 缩略视图 100, the
                    // same identity the thumbnails slot
                    // carries from an index or pages home.
                    // The dotted 10.1 deck-detail number
                    // from the morning renumber is
                    // abolished.
                    let title = self.obj_name(&st.item, "title", st.view_lang.as_deref());
                    PageIdentity::new(
                        Some("100"),
                        format!("演示厅 · {title} · 缩略视图"),
                        vec!["演示厅".to_string(), title, "缩略视图".to_string()],
                    )
                }
                SrFrame::Wall => {
                    // Zones take the 10 segment (renumber
                    // 2026-12-01; org convergence 2026-12-04;
                    // 全部 restored the same day): 全部 10 /
                    // 组织 10 / 我的 12 / 分享 13. The 我的
                    // and 分享 zones' sidebar sub-views dot
                    // under their zone (12.1–12.4, 13.1–
                    // 13.2), the org zone's scope filters dot
                    // under it too (10.1–10.3); the 全部 row
                    // of a sub-view list is the zone page
                    // itself.
                    let hall = tr("演示厅");
                    let org_seg = tr("组织");
                    let (no, name, path): (&str, String, Vec<String>) =
                        match self.showroom.zone.as_str() {
                            "library" => match self.showroom.library_view {
                                1 => (
                                    "12.1",
                                    "演示厅 · 我的 · 收藏".to_string(),
                                    vec!["演示厅".into(), "我的".into(), "收藏".into()],
                                ),
                                2 => (
                                    "12.2",
                                    "演示厅 · 我的 · 本地缓存".to_string(),
                                    vec!["演示厅".into(), "我的".into(), "本地缓存".into()],
                                ),
                                3 => (
                                    "12.3",
                                    "演示厅 · 我的 · 我的组装".to_string(),
                                    vec!["演示厅".into(), "我的".into(), "我的组装".into()],
                                ),
                                4 => (
                                    "12.4",
                                    "演示厅 · 我的 · 本地演示".to_string(),
                                    vec!["演示厅".into(), "我的".into(), "本地演示".into()],
                                ),
                                _ => (
                                    "12",
                                    "演示厅 · 我的".to_string(),
                                    vec!["演示厅".into(), "我的".into()],
                                ),
                            },
                            "inbox" => match self.showroom.share_source {
                                1 => (
                                    "13.1",
                                    "演示厅 · 分享 · 个人分享".to_string(),
                                    vec!["演示厅".into(), "分享".into(), "个人分享".into()],
                                ),
                                2 => (
                                    "13.2",
                                    "演示厅 · 分享 · 部门分享".to_string(),
                                    vec!["演示厅".into(), "分享".into(), "部门分享".into()],
                                ),
                                _ => (
                                    "13",
                                    "演示厅 · 分享".to_string(),
                                    vec!["演示厅".into(), "分享".into()],
                                ),
                            },
                            // The restored 全部 zone (user
                            // ruling 2026-12-04): the wall
                            // family's root page — the bare
                            // 10 it carried before the
                            // convergence retired it. Its
                            // sidebar rows are filters, not
                            // pages, so nothing dots under
                            // it; the org zone's unfiltered
                            // seat reads the same family
                            // number, told apart by the name
                            // and path beside the number.
                            "all" => (
                                "10",
                                format!("{} · {}", hall, tr("全部")),
                                vec![hall.into(), tr("全部").into()],
                            ),
                            // The org zone takes the 10
                            // segment (org slice convergence,
                            // 2026-12-04): the zone page is
                            // 10, its scope filters dot under
                            // it the way the other zones' sub-
                            // views do (10.1 全组织 / 10.2 部门
                            // / 10.3 群组). The retired zones'
                            // numbers (公共 11, 群组 14) are
                            // not reused; a legacy zone value
                            // reads as the org page through the
                            // default arm.
                            "org" => match self.showroom.all_filter {
                                1 => (
                                    "10.1",
                                    format!("{} · {} · {}", hall, org_seg, tr("全组织")),
                                    vec![hall.into(), org_seg.into(), tr("全组织").into()],
                                ),
                                2 => (
                                    "10.2",
                                    format!("{} · {} · {}", hall, org_seg, tr("部门")),
                                    vec![hall.into(), org_seg.into(), tr("部门").into()],
                                ),
                                3 => (
                                    "10.3",
                                    format!("{} · {} · {}", hall, org_seg, tr("群组")),
                                    vec![hall.into(), org_seg.into(), tr("群组").into()],
                                ),
                                _ => (
                                    "10",
                                    format!("{} · {}", hall, org_seg),
                                    vec![hall.into(), org_seg.into()],
                                ),
                            },
                            _ => (
                                "10",
                                format!("{} · {}", hall, org_seg),
                                vec![hall.into(), org_seg.into()],
                            ),
                        };
                    PageIdentity::new(Some(no), name, path)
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
                        format!("模块 · {top_name} · 下钻页")
                    };
                    let mut path = vec!["模块".to_string()];
                    path.extend(units.iter().map(|st| self.unit_frame_name(st)));
                    let mut identity =
                        PageIdentity::new(Some(&self.unit_page_no(&top.unit_id)), name, path);
                    // The number belongs to the view (user
                    // ruling 2026-11-30): while one of the
                    // detail body's in-page forms is open on
                    // the block — 缩略 (31.2) / 备注 (31.3)
                    // (renumber 2026-12-01: the in-page forms
                    // hang off the block detail 31, they are
                    // not the site-wide view slots) — the
                    // badge takes the form's number and name,
                    // and returning to the detail face
                    // restores 31. (The 模块视图 31.1 that
                    // also rode this block is abolished,
                    // ruling 2026-12-01 13:36: its entries
                    // open the 大图预览 105 instead, and the
                    // overlay layer in page_identity resolves
                    // after this and keeps its priority — a
                    // light over the detail still reads 105.)
                    let view_label = match top.deck_view {
                        UnitDeckView::Thumbnails => {
                            identity.no = Some("31.2".to_string());
                            Some("缩略视图")
                        }
                        UnitDeckView::Notes => {
                            identity.no = Some("31.3".to_string());
                            Some("备注视图")
                        }
                        UnitDeckView::Detail => None,
                    };
                    if let Some(label) = view_label {
                        identity.name = format!("模块 · {top_name} · {label}");
                        identity.path.push(label.to_string());
                    }
                    identity
                } else if self.content.cache_open {
                    PageIdentity::new(
                        Some("32"),
                        "本地缓存".into(),
                        vec!["模块".into(), "本地缓存".into()],
                    )
                } else {
                    PageIdentity::new(Some("30"), "模块 · 目录".into(), vec!["模块".into()])
                }
            }
            Page::Index => match self.index.stack.top() {
                IndexFrame::Detail(st) => {
                    // The detail is one page kind, 20.1
                    // (renumber 2026-12-01; user ruling
                    // 2026-11-27 first split it off the
                    // overview): its five faces register
                    // dotted under it, 20.1.1–20.1.5 in the
                    // tab array's order.
                    // The snapshot wall drilled from
                    // 历史版本 is its own page kind, 20.1.6
                    // (user ruling 2026-12-04): while it
                    // stands open it replaces the tabbed
                    // faces wholesale, so the badge and the
                    // path name it — drilled from 20.1.3 —
                    // not the tab underneath. The compare
                    // face has no number of its own: opened
                    // from 历史版本 it rides 20.1.3, opened
                    // from the snapshot wall (st.snapshot
                    // still standing) it rides 20.1.6.
                    let (no, view) = if st.snapshot.is_some() {
                        ("20.1.6", "历史快照")
                    } else {
                        match st.view {
                            IndexDetailView::Wall => ("20.1.1", "条目图墙"),
                            IndexDetailView::Commits => ("20.1.2", "提交图"),
                            IndexDetailView::Versions => ("20.1.3", "历史版本"),
                            IndexDetailView::Exports => ("20.1.4", "导出记录"),
                            IndexDetailView::Lineage => ("20.1.5", "派生关系"),
                        }
                    };
                    let mut iname = self.obj_name(&st.detail["index"], "name", st.view_lang.as_deref());
                    if iname.is_empty() {
                        iname = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == st.index_id)
                            .map(|x| self.obj_name(x, "name", st.view_lang.as_deref()))
                            .unwrap_or_else(|| st.index_id.clone());
                    }
                    let path = if st.snapshot.is_some() {
                        vec![
                            "索引总览".into(),
                            iname.clone(),
                            "历史版本".into(),
                            view.into(),
                        ]
                    } else {
                        vec!["索引总览".into(), iname.clone(), view.into()]
                    };
                    PageIdentity::new(
                        Some(no),
                        format!("索引页 · {iname} · {view}"),
                        path,
                    )
                }
                IndexFrame::Overview(_) => {
                    if self.index.overview_controls.relationships {
                        PageIdentity::new(
                            Some("21"),
                            "索引页 · 派生关系".into(),
                            vec!["索引总览".into(), "派生关系".into()],
                        )
                    } else {
                        PageIdentity::new(Some("20"), "索引页".into(), vec!["索引总览".into()])
                    }
                }
            },
            Page::Products => match self.products.stack.top() {
                // Product pages take the 40 segment
                // (renumber 2026-12-01): the wall is 40 and
                // its one drill detail dots under it as 40.1.
                ProductsFrame::Detail(st) => {
                    let name = s(&st.detail["product"], "name");
                    let name = if name.is_empty() {
                        "产品详情".to_string()
                    } else {
                        name
                    };
                    PageIdentity::new(
                        Some("40.1"),
                        format!("产品 · {name} · 详情页"),
                        vec!["产品".into(), name],
                    )
                }
                ProductsFrame::Wall => {
                    PageIdentity::new(Some("40"), "产品".into(), vec!["产品".into()])
                }
            },
            Page::Trash => match self.trash.stack.top() {
                // 回收站预览 91.1 (renumber 2026-12-01): the
                // preview frame dots under the trash page 91.
                TrashFrame::Preview(st) => PageIdentity::new(
                    Some("91.1"),
                    "回收站预览".into(),
                    vec!["回收站".into(), st.title.clone()],
                ),
                TrashFrame::List(_) => {
                    PageIdentity::new(Some("91"), "回收站".into(), vec!["回收站".into()])
                }
            },
            Page::Settings => {
                let sections = self.settings_sections();
                let section = sections
                    .get(self.settings.section)
                    .copied()
                    .unwrap_or_default();
                // Settings sections carry sub-numbers by
                // identity — 92.1–92.16 in sidebar
                // navigation order (renumber 2026-12-01;
                // settings_ui's settings_section_no holds
                // the table). A name the table does not hold
                // keeps the bare 92.
                let no = super::settings_ui::settings_section_no(section)
                    .unwrap_or_else(|| "92".to_string());
                if section == "审批队列" {
                    match self.review.stack.top() {
                        ReviewFrame::Detail(d) => {
                            let title = self
                                .find_showroom_item(&d.item_id)
                                .map(|it| s(&it, "title"))
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| d.item_id.clone());
                            // 审批详情 92.9.1 (renumber
                            // 2026-12-01): the review detail
                            // dots under its queue page 92.9.
                            PageIdentity::new(
                                Some("92.9.1"),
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
                            // 投稿查看 92.9.2 (renumber
                            // 2026-12-01): the submission view
                            // dots under the queue page 92.9,
                            // beside the detail's 92.9.1.
                            PageIdentity::new(
                                Some("92.9.2"),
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
                // 消息中心 93 (renumber 2026-12-01): a full
                // page in the 90 segment, not a dialog.
                PageIdentity::new(Some("93"), "消息中心".into(), vec!["消息中心".into()])
            }
            Page::Media => {
                // 媒体压缩 107 (user ruling 2026-12-02): the
                // settings-entered media tool page takes the
                // next free slot in the standalone-view 100
                // segment (the segment's earlier note reserved
                // 107 for an embedded edit preview that was
                // never assigned an identity; the user's media
                // page ruling assigns it here).
                PageIdentity::new(
                    Some("107"),
                    "媒体压缩".into(),
                    vec!["设置".into(), "媒体压缩".into()],
                )
            }
        }
    }

    /// A drilled block's display name, from its own frame
    /// payload (the units cache is only the fallback — a deep
    /// jump can open a block the wall list never loaded).
    fn unit_frame_name(&self, st: &UnitState) -> String {
        // No display language is reachable for a #31
        // frame from this seat, so the name resolves on
        // the global preference alone (names-by-language).
        let name = self.obj_name(&st.detail["unit"], "name", None);
        if !name.is_empty() {
            return name;
        }
        self.unit_name(&st.unit_id)
    }

    /// A drilled block's page number: always 31 (user
    /// ruling 2026-11-30, option 乙; renumber 2026-12-01).
    /// The prototype numbers blocks by their flattened
    /// wall order — that made the number follow the object
    /// and drift as blocks are added or removed. The
    /// standing rule is that the number belongs to the
    /// page kind, not the object: the block detail is one
    /// page kind, so every block shows 31, top level and
    /// drilled sub-block alike. The unit id is no longer
    /// consulted; the parameter stays so the single call
    /// site in page_frame_identity keeps its shape.
    fn unit_page_no(&self, _unit_id: &str) -> String {
        "31".to_string()
    }
}
