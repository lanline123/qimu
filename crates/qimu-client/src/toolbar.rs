//! The toolbar (top row 2, 36px): page navigation tabs, then
//! the context-specific tool slots of the current page.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).

use super::*;

impl App {
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Prototype toolbar: page navigation, then context-specific tools.
        // Vertical inset (user ruling 2026-11-30: the buttons'
        // distances to the bar's top and to its bottom must be
        // equal). The bar is 36 high and its tallest resident
        // control is the 26px search box, so a symmetric 4px frame
        // inset pins the content band to the bar's exact middle:
        // the 24px page tabs and tool slots (fixed-bar size
        // ruling 2026-11-30) land 6/6 and the search box 5/5
        // by construction, whatever the row layout's own
        // centering makes of the full bar height. The divider
        // under this bar is NOT drawn here (plan B, user ruling
        // 2026-11-30): a line at this panel's outer bottom edge
        // is covered by the panels shown after it (the +INSET
        // compensation tried on 2026-11-30 vanished on real
        // machines), and a line at the content band's bottom
        // edge (the r.max.y - 0.5 drawn here before) sat ~1px
        // under the buttons, because the 4px margin band below
        // it is invisible bar fill (HEADER_BG == APP_BG). The
        // content area below draws the divider instead: the
        // sidebar and the central panel each paint the first
        // row under this bar in SEPARATOR (sidebar.rs
        // shell_sidebar, shell.rs workspace_ui), which puts
        // the line a true 6px under the buttons.
        const TOOL_ROW_V_INSET: i8 = 4;
        egui::Panel::top("tool_row")
            .exact_size(36.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::NONE
                    .fill(palette_color(HEADER_BG))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: TOOL_ROW_V_INSET,
                        bottom: TOOL_ROW_V_INSET,
                    }),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for page in Page::ALL {
                        // No Settings tab in the tool row (user
                        // ruling 2026-11-24). Settings stays
                        // reachable through the View menu and the
                        // menu-row entries, which iterate Page::ALL
                        // unfiltered.
                        if page == Page::Settings {
                            continue;
                        }
                        // No Products tab while the local
                        // product feature is off (settings
                        // ruling 2026-11-30).
                        if page == Page::Products && !super::settings_ui::products_enabled() {
                            continue;
                        }
                        // The module tabs carry their
                        // double-click semantics in the hover
                        // text (user ruling 2026-12-01): a
                        // double-click lands on the module's
                        // home (navigate_home), a single click
                        // keeps today's restore-as-left switch.
                        // The 主页 tab is its own home, so it
                        // keeps the plain name-only hover.
                        let tab = if page == Page::Home {
                            ChromeIcons.tool(
                                ui,
                                page.icon(),
                                page.label(),
                                true,
                                self.page == page,
                                false,
                            )
                        } else {
                            ChromeIcons.tool_with_tip(
                                ui,
                                page.icon(),
                                page.label(),
                                &format!("{} · 双击回首页", page.label()),
                                true,
                                self.page == page,
                                false,
                            )
                        };
                        // The second click of a double-click
                        // reports clicked() as well, so the
                        // double form is tested first and the
                        // single form is its else: a
                        // double-click runs exactly one
                        // navigate_to (inside navigate_home),
                        // never two, and the first click's
                        // switch is idempotent under it.
                        if tab.double_clicked() {
                            self.navigate_home(page);
                        } else if tab.clicked() {
                            self.navigate_to(page);
                        }
                    }
                    tool_vsep(ui);
                    self.workspace_search_box(ui);
                    // Page tool slots: showroom refresh and detail
                    // actions, content imports, index creates.
                    match self.page {
                        Page::Showroom => {
                            if self.tool_slot(ui, true, false, tr("刷新"), ChromeIcon::Refresh) {
                                if self.user.is_some() {
                                    self.refresh_all();
                                } else {
                                    self.refresh_guest();
                                }
                            }
                            self.showroom_detail_toolbar(ui);
                        }
                        Page::Content => {
                            // 智能分块导入 placeholder deleted
                            // (user ruling 2026-12-12: 不要).
                            // Single click imports in the
                            // default language (Chinese), exactly
                            // as before; a right-click offers
                            // 导入为{语言} for every language of
                            // the content-language set (user
                            // ruling 2026-12-01) — the same picker
                            // and pipeline, with the deck's
                            // language chosen up front.
                            let import_resp = self.tool_slot_sized(
                                ui,
                                true,
                                false,
                                tr("导入 PPT"),
                                ChromeIcon::Import,
                                24.0,
                            );
                            if import_resp.clicked() {
                                self.act_import_ppt();
                            }
                            let lang_options = self.mark_lang_options();
                            import_resp.context_menu(|ui| {
                                ui.set_min_width(140.0);
                                for (code, label) in &lang_options {
                                    if ui
                                        .button(format!("导入为{label}"))
                                        .clicked()
                                    {
                                        self.act_import_ppt_as(code);
                                        ui.close();
                                    }
                                }
                            });
                            ui.add_space(2.0);
                            if self.tool_slot(ui, true, false, tr("粘贴新建"), ChromeIcon::Clipboard)
                            {
                                self.create_unit_from_paste();
                            }
                            ui.add_space(2.0);
                            // 新建模块 (tail line T8,
                            // 2026-12-19): the create entry
                            // no longer lives only on an
                            // empty folder's placeholder —
                            // a wall whose folders all hold
                            // modules had no way in. The
                            // toolbar seat opens the wall's
                            // standing create dialog, filed
                            // into the tree selection's
                            // folder (folder_filter, the
                            // create landing) or the root
                            // bucket. It lights only on the
                            // wall face itself — the dialog
                            // renders there — and stands
                            // down in a picking session,
                            // the placeholder's own gate.
                            let create_enabled = matches!(
                                self.content.stack.top(),
                                ContentFrame::Wall(_)
                            ) && !self.content.cache_open
                                && self.build_index.is_none()
                                && self.insert_pick.is_none();
                            if self.tool_slot(
                                ui,
                                create_enabled,
                                false,
                                tr("新建模块"),
                                ChromeIcon::Plus,
                            ) {
                                let folder = self
                                    .content
                                    .folder_filter
                                    .clone()
                                    .filter(|f| !f.is_empty())
                                    .unwrap_or_else(|| "__root__".to_string());
                                self.content.module_pending_create = Some(folder);
                            }
                        }
                        Page::Index => {
                            if self.tool_slot(ui, true, false, tr("新建索引"), ChromeIcon::NewIndex) {
                                self.act_new_index();
                            }
                        }
                        Page::Products => {
                            if self.tool_slot(ui, true, false, tr("刷新"), ChromeIcon::Refresh) {
                                self.products.stale = true;
                            }
                            ui.add_space(2.0);
                            if self.tool_slot(ui, true, false, tr("新建产品"), ChromeIcon::NewIndex)
                            {
                                self.products.stack.pop_to(0);
                                self.products.create_open = true;
                            }
                        }
                        Page::Home | Page::Trash | Page::Messages | Page::Media | Page::Search | Page::Params => {}
                        Page::Settings => {}
                    }
                    self.index_toolbar(ui);
                    // 身份明示签（身份模型 2026-12-20）：
                    // 当前身份恒在工具栏右端明示，不删不
                    // 挤任何既有座位（右对齐追加）。管理员
                    // 账号点签即显式切换身份（与首页切换
                    // 器同一动作）；非管理员只有明示、无
                    // 切换入口。
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let identity = self.identity();
                            let label = tr(identity.label(&self.role()));
                            if self.can_switch_identity() {
                                let tip = if identity.is_admin() {
                                    tr("点击切回本地身份")
                                } else {
                                    tr("点击切入管理员身份，管理对应层级及以下组织内容")
                                };
                                if ui
                                    .button(
                                        egui::RichText::new(label).size(12.0),
                                    )
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    // 只写身份存档：呈现档位
                                    // 存档不覆盖，管理员身份
                                    // 下档位恒管理员、切回本地
                                    // 恢复原呈现（effective_tier
                                    // 夹回兜底）。
                                    self.set_identity(!identity.is_admin());
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new(label)
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        },
                    );
                });
            });
    }

    /// The language-marking list (user ruling 2026-12-01):
    /// the languages the right-click「标记语言」menus and the
    /// import button's「导入为{语言}」menu offer — the global
    /// content-language set, the same list #105's language
    /// modules are built from. It rides the client's ONE
    /// existing read of that set (`lang_options`, filled from
    /// GET /v1/settings/languages on refresh); the zh/en/ja
    /// fallback mirrors the language list's own default for
    /// a profile whose list has not loaded. (Migrated from
    /// version_labels.rs when that file retired with the
    /// old object face, batch 5.)
    pub(super) fn mark_lang_options(&self) -> Vec<(String, String)> {
        if !self.lang_options.is_empty() {
            return self.lang_options.clone();
        }
        ["zh", "en", "ja"]
            .iter()
            .map(|code| (code.to_string(), lang_display_name(code)))
            .collect()
    }
}
