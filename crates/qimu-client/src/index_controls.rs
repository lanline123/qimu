use super::*;
use qimu_core::model::IndexEntry;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum IndexStatus {
    #[default]
    Active,
    History,
    All,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IndexScope {
    Company,
    ParentOrg,
    DepartmentTree,
    Department,
    Private,
}

impl IndexScope {
    pub(super) const ALL: [Self; 5] = [
        Self::Company,
        Self::ParentOrg,
        Self::DepartmentTree,
        Self::Department,
        Self::Private,
    ];

    pub(super) fn of(index: &Value) -> Self {
        match index["scope"].as_str() {
            Some("company") => Self::Company,
            Some("parent_org" | "ancestor" | "org") => Self::ParentOrg,
            Some("dept_sub" | "deptsub") => Self::DepartmentTree,
            Some("dept") => Self::Department,
            _ => Self::Private,
        }
    }

    pub(super) fn from_api(raw: &str) -> Self {
        match raw {
            "company" => Self::Company,
            "parent_org" | "ancestor" | "org" => Self::ParentOrg,
            "dept_sub" | "deptsub" => Self::DepartmentTree,
            "dept" => Self::Department,
            _ => Self::Private,
        }
    }

    pub(super) fn api_str(self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::ParentOrg => "parent_org",
            Self::DepartmentTree => "dept_sub",
            Self::Department => "dept",
            Self::Private => "private",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Company => tr("全公司"),
            Self::ParentOrg => tr("上级组织"),
            Self::DepartmentTree => tr("本部门及子部门"),
            Self::Department => tr("仅本部门"),
            Self::Private => tr("未公开"),
        }
    }

    pub(super) fn color(self) -> egui::Color32 {
        let (r, g, b) = match self {
            Self::Company => (0x3B, 0x82, 0xC4),
            Self::ParentOrg => (0x8B, 0x7C, 0xC9),
            Self::DepartmentTree => (0x4D, 0xA6, 0x74),
            Self::Department => (0xD0, 0x8A, 0x3E),
            Self::Private => (0x9A, 0xA3, 0x9C),
        };
        egui::Color32::from_rgb(r, g, b)
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct IndexOverviewControls {
    status: IndexStatus,
    scope: Option<IndexScope>,
    pub(super) relationships: bool,
}

impl IndexOverviewControls {
    pub(super) fn matches(&self, index: &Value) -> bool {
        let status = index["lifecycle"].as_str();
        let status_ok = match self.status {
            IndexStatus::Active => matches!(status, None | Some("" | "active")),
            IndexStatus::History => status == Some("history"),
            IndexStatus::All => true,
        };
        status_ok && self.matches_scope(index)
    }

    pub(super) fn matches_scope(&self, index: &Value) -> bool {
        self.scope
            .is_none_or(|scope| scope == IndexScope::of(index))
    }

    pub(super) fn is_active_only(&self) -> bool {
        self.status == IndexStatus::Active
    }

    fn ui(&mut self, ui: &mut egui::Ui, icons: ChromeIcons, enabled: bool) {
        for (relationship, icon, label) in [
            (true, ChromeIcon::Lineage, "派生关系"),
            (false, ChromeIcon::Directory, "按目录"),
        ] {
            if icons
                .tool(
                    ui,
                    icon,
                    label,
                    enabled,
                    self.relationships == relationship,
                    false,
                )
                .clicked()
            {
                self.relationships = relationship;
            }
        }
        tool_vsep(ui);
        ui.add_enabled_ui(enabled, |ui| {
            for scope in IndexScope::ALL.into_iter().rev() {
                let selected = enabled && self.scope == Some(scope);
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        enabled,
                        selected,
                        tr(scope.label()),
                    )
                });
                if selected || response.hovered() || response.has_focus() {
                    ui.painter().rect_stroke(
                        rect,
                        5.0,
                        egui::Stroke::new(1.0, ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                let color = if enabled {
                    scope.color()
                } else {
                    palette_color(TEXT_WEAK)
                };
                ui.painter().circle_filled(rect.center(), 5.0, color);
                if response
                    .on_hover_text(tr(scope.label()))
                    .on_disabled_hover_text(tr(scope.label()))
                    .clicked()
                {
                    self.scope = (!selected).then_some(scope);
                }
            }
        });
        tool_vsep(ui);
        for (status, icon, label) in [
            (IndexStatus::All, ChromeIcon::All, "全部"),
            (IndexStatus::History, ChromeIcon::History, "历史"),
            (IndexStatus::Active, ChromeIcon::Active, "使用中"),
        ] {
            if icons
                .tool(ui, icon, label, enabled, self.status == status, false)
                .clicked()
            {
                self.status = status;
            }
        }
    }
}

pub(super) enum IndexMoreAction {
    Move(Option<String>),
    History,
    Delete,
    /// 「从此派生」 from the lineage face: a new branch off
    /// an existing one. `from_commit` pins the fork point
    /// to a version's commit (a vernode); a branch row
    /// leaves it None and forks at the branch head, exactly
    /// as the standing branch pathway does. `at` is the
    /// fork point's name (a version's tag name or a branch
    /// name — `from_commit` tells the two apart).
    Branch {
        name: String,
        from: String,
        from_commit: Option<String>,
        at: String,
    },
    /// Prompt from the index toolbar or commit detail tag button:
    /// pick major/minor/patch bump while preserving the `0.0.0` semver format.
    PublishTag {
        branch: String,
        bump: usize,
        recommended_bump: usize,
        reason: String,
    },
}

/// The submission success line, word for word as the
/// synchronous seat spoke it (async P2-B): the plain verdict
/// every submission path lands on, and the sentinel the
/// editor's block-publish path composes against.
pub(super) const INDEX_SUBMIT_OK: &str = "已提交，等待审核";

/// Fill-in context for one TM index submission (async P2-B,
/// DESIGN ~/workspace/qimu-async/DESIGN.md §2/§5-P2):
/// everything the landing handler needs that the synchronous
/// `push_index_to_showroom` used to read off its own stack.
/// One entry lives in `App::index_submit_ctx` per in-flight
/// (or lane-queued) submission, keyed by the TM token; an
/// entry naming an index IS that index's submission Pending
/// state — the push dialog's confirm locks while any entry
/// names it.
pub(super) struct IndexSubmitCtx {
    pub(super) index_id: String,
    pub(super) started: std::time::Instant,
    /// The editor block-publish path's save message: when
    /// set, the landing composes the verdict against it (the
    /// composition `publish_saved_block_to_index` used to run
    /// on the synchronous return). The push dialog's path
    /// leaves it None — its landing speaks the bare verdict.
    pub(super) after_saved_msg: Option<String>,
}

/// Compose the message a submission verdict lands as,
/// exactly as the synchronous seat composed it: the plain
/// path speaks the verdict itself; the block-publish path
/// folds it into the save's message — success extends the
/// save line, any other verdict that is not the save line
/// itself is named as the reason the submission did not
/// happen, and a verdict equal to the save line leaves the
/// save line standing.
pub(super) fn compose_index_submit_msg(
    after_saved_msg: Option<&str>,
    verdict: &str,
) -> String {
    match after_saved_msg {
        None => verdict.to_string(),
        Some(saved_msg) => {
            if verdict == INDEX_SUBMIT_OK {
                format!("{saved_msg}，并已申请公开，等待审核")
            } else if verdict != saved_msg {
                format!("{saved_msg}；提交未成：{verdict}")
            } else {
                saved_msg.to_string()
            }
        }
    }
}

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

impl App {
    pub(super) fn index_toolbar(&mut self, ui: &mut egui::Ui) {
        let on_index = self.page == Page::Index;
        let editor = on_index && matches!(self.index.stack.top(), IndexFrame::Detail(_));
        let overview = on_index && matches!(self.index.stack.top(), IndexFrame::Overview(_));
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
            && matches!(self.showroom.stack.top(), SrFrame::Deck(d) if d.lang_src.is_some() || d.lang_canon);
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
        let (merge_ready, merge_reason) = if on_index {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => {
                    if d.detail["branches"]
                        .as_array()
                        .is_some_and(|branches| branches.len() > 1)
                    {
                        (true, "")
                    } else {
                        (false, "需要至少两个分支")
                    }
                }
                _ => (false, "先打开一个索引"),
            }
        } else {
            (false, "")
        };
        let (tag_ready, tag_reason) = if on_index {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => {
                    let head = s(&d.detail["head"], "id");
                    if head.is_empty() {
                        (false, "当前分支尚无提交")
                    } else if d.detail["tags"].as_array().is_some_and(|tags| {
                        tags.iter().any(|tag| s(tag, "commit_id") == head)
                    }) {
                        (false, "最新提交已有 tag")
                    } else {
                        (true, "")
                    }
                }
                _ => (false, "先打开一个索引"),
            }
        } else {
            (false, "")
        };
        // Whole-index language switch (langswitch line B,
        // user rulings 2026-12-03): the open detail's probe
        // and view state, read once here like the merge /
        // tag readiness above. `switch_current` is the
        // language the switch menu checks — the switched
        // target while a switched view stands, else the
        // entries' own standing language (idx_origin_lang).
        let switch_switched = editor
            && matches!(self.index.stack.top(), IndexFrame::Detail(d) if d.view_lang.is_some());
        let switch_origin = if editor {
            self.idx_origin_lang()
        } else {
            String::new()
        };
        let switch_current = if switch_switched {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => {
                    d.view_lang.clone().unwrap_or_else(|| switch_origin.clone())
                }
                _ => switch_origin.clone(),
            }
        } else {
            switch_origin.clone()
        };
        let switch_probe = if editor {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => d.switch_probe.clone(),
                _ => None,
            }
        } else {
            None
        };
        // The menu's languages in global priority order
        // (codes the list does not carry keep discovery
        // order at the tail). The origin language is
        // always present while switched — it is the way
        // back, even if the probe somehow missed it.
        let mut switch_langs = match &switch_probe {
            Some(Ok(langs)) => langs.clone(),
            _ => Vec::new(),
        };
        if switch_switched && !switch_langs.iter().any(|(c, _)| *c == switch_origin) {
            switch_langs.push((switch_origin.clone(), None));
        }
        let prio = self.lang_priority_codes();
        switch_langs
            .sort_by_key(|(c, _)| prio.iter().position(|p| p == c).unwrap_or(usize::MAX));
        let switch_total = if editor {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => d.entry_count(),
                _ => 0,
            }
        } else {
            0
        };
        // Why the Swap button cannot open its menu, when it
        // cannot: no detail open, no probe answer yet, the
        // local-only route failing (no local library, no
        // switch), or no language other than the one
        // already standing (nothing is bound anywhere).
        let switch_tip: Option<&'static str> = if !editor {
            Some("先打开一个索引")
        } else {
            match &switch_probe {
                None => Some("正在读取可切换语言…"),
                Some(Err(_)) => Some("语言切换只走本地库，当前不可用"),
                Some(Ok(_))
                    if !switch_langs.iter().any(|(c, _)| *c != switch_current) =>
                {
                    Some("条目页尚无其他语言绑定，暂无可切换的语言")
                }
                Some(Ok(_)) => None,
            }
        };
        let icons = ChromeIcons;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = icons.tool(
                ui,
                ChromeIcon::More,
                "更多操作",
                editor && !switch_switched,
                false,
                true,
            );
            let mut selected = None;
            if editor && !switch_switched {
                egui::Popup::menu(&more).show(|ui| {
                    ui.set_min_width(156.0);
                    for (index, label) in ["移动到其他文件夹", "转为历史", "删除索引"]
                        .iter()
                        .enumerate()
                    {
                        let enabled = index != 1
                            || matches!(self.index.stack.top(), IndexFrame::Detail(st)
                            if st.detail["index"]["lifecycle"] == "active");
                        if ui
                            .add_enabled(enabled, egui::Button::new(tr(label)))
                            .clicked()
                        {
                            selected = Some(index);
                            ui.close();
                        }
                    }
                });
            }
            let merge = if switch_switched {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Merge,
                    "发起合并",
                    "语言切换查看中，请先切回原文",
                    false,
                    false,
                    true,
                )
            } else if merge_ready || !on_index {
                icons.tool(ui, ChromeIcon::Merge, "发起合并", merge_ready, false, true)
            } else {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Merge,
                    "发起合并",
                    merge_reason,
                    false,
                    false,
                    true,
                )
            }
            .clicked();
            let publish = if switch_switched {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Publish,
                    "打 tag 发布新版本",
                    "语言切换查看中，请先切回原文",
                    false,
                    false,
                    true,
                )
            } else if tag_ready || !on_index {
                icons.tool(
                    ui,
                    ChromeIcon::Publish,
                    "打 tag 发布新版本",
                    tag_ready,
                    false,
                    true,
                )
            } else {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Publish,
                    "打 tag 发布新版本",
                    tag_reason,
                    false,
                    false,
                    true,
                )
            }
            .clicked();
            let push = if switch_switched {
                icons.tool_with_tip(
                    ui,
                    ChromeIcon::Push,
                    "提交到演示",
                    "语言切换查看中，请先切回原文",
                    false,
                    false,
                    true,
                )
            } else {
                icons.tool(ui, ChromeIcon::Push, "提交到演示", on_index, false, true)
            }
            .clicked();
            if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                if let Some(selected) = selected {
                    let index = &st.detail["index"];
                    st.more_action = Some(match selected {
                        0 => IndexMoreAction::Move(index["folder_id"].as_str().map(str::to_owned)),
                        1 => IndexMoreAction::History,
                        _ => IndexMoreAction::Delete,
                    });
                }
                if publish {
                    let branch = if st.branch.is_empty() {
                        "main".to_string()
                    } else {
                        st.branch.clone()
                    };
                    open_publish_tag_dialog(st, branch);
                }
            }
            if merge {
                let opened = match self.index.stack.top() {
                    IndexFrame::Detail(st) => Some(self.build_merge_dialog(
                        &st.index_id,
                        &st.branch,
                        &st.detail,
                    )),
                    _ => None,
                };
                if let Some(res) = opened {
                    match res {
                        Ok(dlg) => {
                            if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                                st.merge_dialog = Some(dlg);
                            }
                        }
                        Err(msg) => self.msg = tr(msg).into(),
                    }
                }
            }
            if push {
                self.submit_top_indexes_to_local_showroom();
            }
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
            let mut lang_pick: Option<Option<String>> = None;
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
            } else if editor {
                let swap = if let Some(tip) = switch_tip {
                    icons.tool_with_tip(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        tip,
                        false,
                        switch_switched,
                        true,
                    )
                } else {
                    icons.tool(
                        ui,
                        ChromeIcon::Swap,
                        "切换语言",
                        editor,
                        switch_switched,
                        true,
                    )
                };
                if switch_tip.is_none() {
                    egui::Popup::menu(&swap).show(|ui| {
                        ui.set_min_width(156.0);
                        for (code, counts) in &switch_langs {
                            let name = self.lang_list_name(code);
                            let resp =
                                ui.add(swap_lang_row(name.clone(), *code == switch_current));
                            let resp = match counts {
                                Some(c) => resp.on_hover_text(lang_switch_hover(
                                    switch_total,
                                    &name,
                                    c,
                                )),
                                None => resp,
                            };
                            if resp.clicked() {
                                // Every row's click is a
                                // preference pick too,
                                // including the standing
                                // language's own row.
                                pref_pick = Some(code.clone());
                                if *code != switch_current {
                                    lang_pick = Some(if *code == switch_origin {
                                        None
                                    } else {
                                        Some(code.clone())
                                    });
                                }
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
            if let Some(pick) = lang_pick {
                match pick {
                    Some(code) => self.apply_lang_switch(&code),
                    None => self.clear_lang_switch(),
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
                // A module detail standing open re-lands
                // by the new preference: clearing the
                // frame's language landing keys returns its
                // shown-version derivation to the priority
                // walk (the #31 entry-default seat).
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    st.selected_rendition = None;
                    st.wall_lang_pin = None;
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
            tool_vsep(ui);
            self.index.overview_controls.ui(ui, icons, overview);
        });
    }

    /// Collect the open detail index or overview selection targets
    /// (supporting both multi-select and single-select) and submit
    /// them to the local showroom; an empty selection prompts inside
    /// `submit_indexes_to_local_showroom`.
    fn submit_top_indexes_to_local_showroom(&mut self) {
        let targets: Vec<(String, String)> = match self.index.stack.top() {
            IndexFrame::Detail(d) => {
                let name = self
                    .indexes
                    .iter()
                    .find(|x| s(x, "id") == d.index_id)
                    .map(|x| s(x, "name"))
                    .unwrap_or_else(|| s(&d.detail["index"], "name"));
                vec![(d.index_id.clone(), name)]
            }
            IndexFrame::Overview(ov) => ov
                .targets()
                .into_iter()
                .map(|id| {
                    let name = self
                        .indexes
                        .iter()
                        .find(|x| s(x, "id") == id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default();
                    (id, name)
                })
                .collect(),
            _ => Vec::new(),
        };
        self.submit_indexes_to_local_showroom(&targets);
    }

    /// Submit an index for showroom review (local-first P3,
    /// design §6.3). An index that lives in the local library is
    /// submitted as a real-byte package (POST /v1/submissions):
    /// the content itself travels, waits in the server's staging
    /// zone, and becomes organization content only when an
    /// approval lands it. A resubmission after a rejection
    /// automatically supersedes the rejected row (the server
    /// requires the link). Content that is not in the local
    /// library (organization-side indexes) keeps the legacy
    /// reference submission for this cycle (design §8.3), as does
    /// the whole action while the local library is closed.
    pub(super) fn push_index_to_showroom(
        &mut self,
        id: &str,
        title: &str,
        published_tag_id: &str,
        pinned_versions: &[(IndexEntry, String)],
        note: &str,
        folder_id: Option<&str>,
        scope: &str,
    ) {
        self.push_index_to_showroom_inner(
            id,
            title,
            published_tag_id,
            pinned_versions,
            note,
            folder_id,
            scope,
            None,
        );
    }

    /// The submission itself (async P2-B): the gates, the F9
    /// pre-check and the package build stay on this
    /// synchronous seat and speak in `self.msg` exactly as
    /// before; only the POST rides the TM (see
    /// `submit_index_remote`). Returns true when the POST
    /// flew — its verdict lands in `on_index_submit_landed`,
    /// composed against `after_saved_msg` when the caller
    /// carries one; false when the action settled on the
    /// spot, with `self.msg` already final.
    pub(super) fn push_index_to_showroom_inner(
        &mut self,
        id: &str,
        title: &str,
        published_tag_id: &str,
        pinned_versions: &[(IndexEntry, String)],
        note: &str,
        folder_id: Option<&str>,
        scope: &str,
        after_saved_msg: Option<String>,
    ) -> bool {
        if !self.require_org_online("申请公开") {
            return false;
        }
        if !self.need_identity("申请公开") {
            return false;
        }
        if let Some(local) = &self.local {
            // F9 pre-check (the server enforces the same rule):
            // one pending package per source index — submitting
            // a second one while the first is still in review
            // forks the review state, so point at the standing
            // package instead of building another.
            if let Some(prev) = self.my_submissions.iter().find(|x| {
                s(x, "source_index_id") == id && s(x, "state") == "pending"
            }) {
                self.msg = format!(
                    "该索引已有一份待审提交（{}），请先在「我的提交」中撤回或等待审批完成",
                    s(prev, "title")
                );
                return false;
            }
            match local.build_submission_package(id, published_tag_id, pinned_versions) {
                Some(Ok(mut body)) => {
                    body["title"] = json!(title);
                    body["intro"] = json!(note);
                    body["note"] = json!(note);
                    body["source_index_id"] = json!(id);
                    if let Some(f) = folder_id {
                        body["folder_id"] = json!(f);
                    } else if let Some(name) = local.index_folder_name(id) {
                        // Relay-model filing (user ruling
                        // 2026-12-04): no folder was pointed
                        // at in the dialog — carry the local
                        // folder's NAME so the server files
                        // the landing under its own same-name
                        // folder (unmatched → 「未分类」).
                        body["folder_name"] = json!(name);
                    }
                    body["scope"] = json!(scope);
                    if let Some(prev) = self.my_submissions.iter().find(|x| {
                        s(x, "source_index_id") == id
                            && matches!(s(x, "state").as_str(), "rejected" | "expired")
                    }) {
                        body["supersedes"] = json!(s(prev, "id"));
                    }
                    return self.submit_index_remote(
                        id,
                        "/v1/submissions",
                        body,
                        after_saved_msg,
                    );
                }
                Some(Err(e)) => {
                    self.msg = format!("提交包构建失败：{e}");
                    return false;
                }
                None => {}
            }
        }
        // The reference submission carries the push summary's
        // confirmed resolution with it (publish pins): the item
        // the approval lands publishes exactly the versions the
        // summary displayed. Without pins (an empty summary —
        // not expected from the dialog) the field is omitted and
        // the server captures the submit-time resolution.
        let mut body = json!({
            "title": title,
            "intro": note,
            "source_index_id": id,
            "published_tag_id": published_tag_id,
            "scope": scope,
        });
        if let Some(f) = folder_id {
            body["folder_id"] = json!(f);
        }
        if !pinned_versions.is_empty() {
            body["pinned_versions"] = json!(pinned_versions
                .iter()
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>());
        }
        self.submit_index_remote(id, "/v1/showroom", body, after_saved_msg)
    }

    /// Send one submission POST on the TM (async P2-B): the
    /// index's lane (`index:{id}`) serializes submissions for
    /// one index in submission order; other indexes proceed
    /// concurrently. On a submission-point refusal nothing has
    /// queued (writes never wait out a refusal, ruling 7): the
    /// refusal's wording is composed at once, exactly as a
    /// synchronous failure of the POST would have been.
    fn submit_index_remote(
        &mut self,
        index_id: &str,
        path: &str,
        body: Value,
        after_saved_msg: Option<String>,
    ) -> bool {
        let lane = format!("index:{index_id}");
        let ctx = IndexSubmitCtx {
            index_id: index_id.to_string(),
            started: std::time::Instant::now(),
            after_saved_msg,
        };
        match self.remote_submit_rest(
            RemoteKind::IndexSubmit,
            &lane,
            "POST",
            path.to_string(),
            Some(body),
            None,
        ) {
            SubmitResult::Flight(token) => {
                self.index_submit_ctx.insert(token, ctx);
                true
            }
            SubmitResult::Gated(f) | SubmitResult::Refused(f) => {
                self.msg = compose_index_submit_msg(
                    ctx.after_saved_msg.as_deref(),
                    &f.into_string(),
                );
                false
            }
        }
    }

    /// A TM submission for this index is in flight (or
    /// queued on its lane): the push dialog's confirm stays
    /// locked until it lands. An entry older than every
    /// timeout the engine carries is stale — its event can
    /// no longer arrive — and stops locking (the content
    /// writes' overdue rule, same bound).
    pub(super) fn index_submit_pending(&self, index_id: &str) -> bool {
        self.index_submit_ctx.values().any(|c| {
            c.index_id == index_id
                && c.started.elapsed() < std::time::Duration::from_secs(150)
        })
    }

    /// Fill-in for an index submission (async P2-B): the
    /// verdict the synchronous POST used to return, spoken
    /// in the same words — the success line itself, or the
    /// failure's own wording — and composed against the
    /// save message when the block-publish path sent it.
    /// Nothing is re-read here: the submissions snapshot
    /// refreshes on the standing sweep, exactly as it did
    /// behind the synchronous call.
    pub(super) fn on_index_submit_landed(
        &mut self,
        outcome: Result<Value, CallFail>,
        ctx: Option<IndexSubmitCtx>,
    ) {
        // A missing context means the identity context was
        // reset under the flight (its landing is void by the
        // generation check's own rule); nothing lands.
        let Some(ctx) = ctx else { return };
        let verdict = match outcome {
            Ok(_) => INDEX_SUBMIT_OK.to_string(),
            Err(e) => e.into_string(),
        };
        self.msg =
            compose_index_submit_msg(ctx.after_saved_msg.as_deref(), &verdict);
    }

    pub(super) fn index_more_dialog(
        &mut self,
        ctx: &egui::Context,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let Some(mut pending) = st.more_action.take() else {
            return;
        };
        let title = match pending {
            IndexMoreAction::Move(_) => "移动到其他文件夹",
            IndexMoreAction::History => "转为历史",
            IndexMoreAction::Delete => "删除索引",
            IndexMoreAction::Branch { .. } => "从此派生",
            IndexMoreAction::PublishTag { .. } => "打 tag 发布新版本",
        };
        let mut submit = false;
        let mut cancel = false;
        let dialog = egui::Modal::new(egui::Id::unique("index-more-action")).show(ctx, |ui| {
            ui.heading(tr(title));
            ui.set_min_width(330.0);
            let can_submit = match &mut pending {
                IndexMoreAction::Move(folder) => {
                    let mut selected = folder
                        .as_deref()
                        .map(|id| self.folder_name(id))
                        .unwrap_or_else(|| tr("未分类").into());
                    if selected.is_empty() {
                        selected = tr("未分类").into();
                    }
                    egui::ComboBox::from_id_salt("move-index-folder")
                        .width(240.0)
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(folder, None, tr("未分类"));
                            // Index-scope folders only (sidebar
                            // isolation, user ruling 2026-11-24):
                            // an index can only home in the index
                            // page's own tree.
                            for item in self
                                .folders
                                .iter()
                                .filter(|f| s(*f, "scope") == "index")
                            {
                                let id = s(item, "id");
                                let label = resolve_folder_path(&self.folders, &id, &self.lang_priority_codes());
                                ui.selectable_value(folder, Some(id), label);
                            }
                        });
                    folder.as_deref() != st.detail["index"]["folder_id"].as_str()
                }
                IndexMoreAction::Branch {
                    name,
                    from_commit,
                    at,
                    ..
                } => {
                    let kind = if from_commit.is_some() { "版本" } else { "分支" };
                    ui.label(format!(
                        "以{kind}「{at}」为分叉点拉出新分支，新分支从该时点的内容起步。"
                    ));
                    ui.add(
                        egui::TextEdit::singleline(name)
                            .desired_width(240.0)
                            .hint_text("新分支名"),
                    );
                    !name.trim().is_empty()
                }
                IndexMoreAction::PublishTag {
                    branch,
                    bump,
                    recommended_bump,
                    reason,
                } => {
                    let (latest, _) = resolve_publish_tag_plan(&st.detail, branch, *bump);
                    match latest {
                        Some(v) => {
                            ui.label(format!("当前最新 tag：V{v}，请选择发布版本类型："));
                        }
                        None => {
                            ui.label("当前尚无 tag，请选择初始发布版本类型（保持 0.0.0 格式）：");
                        }
                    }
                    ui.add_space(6.0);
                    if let Some(selected) =
                        segmented(ui, &["大版本", "小版本", "修订"], *bump, SegStyle::Soft)
                    {
                        *bump = selected;
                    }
                    ui.add_space(6.0);
                    let rec_name = ["大版本", "小版本", "修订"][(*recommended_bump).min(2)];
                    ui.label(
                        egui::RichText::new(format!("智能推荐：{rec_name} · {reason}"))
                            .size(12.5)
                            .color(palette_color(CHIP_GREEN_FG)),
                    );
                    ui.add_space(4.0);
                    let (_, next_ver) = resolve_publish_tag_plan(&st.detail, branch, *bump);
                    ui.label(
                        egui::RichText::new(format!("发布后版本：V{next_ver}"))
                            .strong()
                            .color(palette_color(ACCENT_DEEP)),
                    );
                    true
                }
                IndexMoreAction::History => {
                    ui.label(tr("索引将移到「历史」筛选结果。"));
                    true
                }
                IndexMoreAction::Delete => {
                    ui.label(tr("索引将移到回收站，可从回收站恢复。"));
                    true
                }
            };
            ui.horizontal(|ui| {
                if ui.button(tr("取消")).clicked() {
                    cancel = true;
                }
                if ui
                    .add_enabled(can_submit, egui::Button::new(tr("确认")))
                    .clicked()
                {
                    submit = true;
                }
            });
        });
        if !submit {
            if !cancel && !dialog.should_close() {
                st.more_action = Some(pending);
            }
            return;
        }
        let id = &st.index_id;
        // The Move arm's undo pre-image (user ruling
        // 2026-12-02): the folder the index is leaving,
        // captured before the call lands — after the success
        // refresh, the detail would name the new folder.
        // Only the Move arm files an entry; the captured
        // previous folder travels to the success branch.
        let move_filed_prev = match &pending {
            IndexMoreAction::Move(new_folder) => {
                let prev = s(&st.detail["index"], "folder_id");
                let new = new_folder.clone().unwrap_or_default();
                (prev != new).then_some(prev)
            }
            _ => None,
        };
        let response = match &pending {
            IndexMoreAction::Move(folder) => self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/folder"),
                Some(json!({ "folder_id": folder })),
            ),
            IndexMoreAction::Branch {
                name,
                from,
                from_commit,
                ..
            } => self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/branches"),
                Some(json!({ "name": name.trim(), "from": from, "from_commit": from_commit })),
            ),
            IndexMoreAction::PublishTag { branch, bump, .. } => {
                let (_, next_ver) = resolve_publish_tag_plan(&st.detail, branch, *bump);
                match self.call_work(
                    "POST",
                    &format!("/v1/indexes/{id}/tags"),
                    Some(json!({ "branch": branch, "name": next_ver })),
                ) {
                    Ok(res) => {
                        let tagged_commit = s(&res, "commit_id");
                        let short = if tagged_commit.is_empty() {
                            super::index_version_history::commit_short_id(&s(&st.detail["head"], "id"))
                        } else {
                            super::index_version_history::commit_short_id(&tagged_commit)
                        };
                        self.msg = format!("已在提交 {short} 打 tag V{next_ver} 并发布。");
                        *action = Some(IndexDetailAction::Reload);
                    }
                    Err(error) => {
                        self.msg = format!("打 tag 失败：{error}");
                        st.more_action = Some(pending);
                    }
                }
                return;
            }
            IndexMoreAction::History => self.call_work(
                "POST",
                &format!("/v1/indexes/{id}/lifecycle"),
                Some(json!({ "lifecycle": "history" })),
            ),
            IndexMoreAction::Delete => {
                if self.trash_add("index", id) {
                    st.closed = true;
                } else {
                    st.more_action = Some(pending);
                }
                return;
            }
        };
        match response {
            Ok(_) => {
                self.refresh_all();
                if let Some(prev) = &move_filed_prev {
                    self.push_undo(
                        tr("把索引移入文件夹").to_string(),
                        UndoAction::IndexFolderFiled {
                            entries: vec![(id.clone(), prev.clone())],
                        },
                    );
                }
                self.msg = format!("{} · {}", tr(title), tr("已完成"));
                *action = Some(IndexDetailAction::Reload);
            }
            Err(error) => {
                self.msg = error;
                st.more_action = Some(pending);
            }
        }
    }
}

/// The switch menu's per-language coverage hover
/// (langswitch line B; counts split per the nochip
/// report, user ruling 2026-12-03): the original
/// sentence skeleton — "{total} 个条目中 …" — with the
/// counts named by outcome instead of folded into one
/// covered number: switched (bound), already standing
/// in the language (kept, named on its own so a kept row
/// whose version stamp disagrees with its pages cannot
/// pass as switched), no usable counterpart (missing,
/// with the scattered / marked sub-kinds the entry cards
/// themselves distinguish), and not in the local library
/// (unavailable). Zero clauses are omitted except the
/// lead bound clause, which always stands when counts
/// exist.
fn lang_switch_hover(total: usize, name: &str, c: &LangSwitchCounts) -> String {
    let total_s = total.to_string();
    let bound_s = c.bound.to_string();
    let mut parts: Vec<String> = vec![craft_i18n::fmt(
        tr("{total} 个条目中 {n} 个可切到{lang}版"),
        &[("total", &total_s), ("n", &bound_s), ("lang", name)],
    )];
    if c.kept > 0 {
        let kept_s = c.kept.to_string();
        parts.push(craft_i18n::fmt(
            tr("{n} 个已是{lang}版"),
            &[("n", &kept_s), ("lang", name)],
        ));
    }
    if c.missing > 0 {
        let missing_s = c.missing.to_string();
        let mut clause = craft_i18n::fmt(
            tr("{n} 个缺{lang}译"),
            &[("n", &missing_s), ("lang", name)],
        );
        let mut subs: Vec<String> = Vec::new();
        if c.scattered > 0 {
            let scattered_s = c.scattered.to_string();
            subs.push(craft_i18n::fmt(
                tr("对偶散居 {n} 个"),
                &[("n", &scattered_s)],
            ));
        }
        if c.marked > 0 {
            let marked_s = c.marked.to_string();
            subs.push(craft_i18n::fmt(
                tr("已标缺译 {n} 个"),
                &[("n", &marked_s)],
            ));
        }
        if !subs.is_empty() {
            let joined = subs.join("、");
            clause = craft_i18n::fmt(
                tr("{clause}（含{subs}）"),
                &[("clause", &clause), ("subs", &joined)],
            );
        }
        parts.push(clause);
    }
    if c.unavailable > 0 {
        let unavailable_s = c.unavailable.to_string();
        parts.push(craft_i18n::fmt(
            tr("另 {n} 个不在本地库"),
            &[("n", &unavailable_s)],
        ));
    }
    parts.join("，")
}

/// Open the tag-publish modal on `st` for `branch`, preselecting the
/// smart-recommended bump tier based on revision scope since the previous tag.
pub(super) fn open_publish_tag_dialog(st: &mut IndexDetailState, branch: String) {
    let (recommended_bump, reason) = recommend_tag_bump(st, &branch);
    st.more_action = Some(IndexMoreAction::PublishTag {
        branch,
        bump: recommended_bump,
        recommended_bump,
        reason,
    });
}

/// Infer `(bump_idx, reason)` from the revision scope between the previous tag
/// on `branch` and its current HEAD (0 = Major, 1 = Minor, 2 = Patch).
fn recommend_tag_bump(st: &IndexDetailState, branch: &str) -> (usize, String) {
    let Some(latest_ver) = super::index_version_history::latest_branch_semver(&st.detail, branch) else {
        return (0, "首次发布版本".to_string());
    };
    let latest_str = latest_ver.to_string();
    let prev_tag_commit_id = st.detail["tags"]
        .as_array()
        .and_then(|tags| {
            tags.iter()
                .find(|t| s(t, "branch") == branch && s(t, "name") == latest_str)
                .or_else(|| tags.iter().find(|t| s(t, "branch") == branch))
        })
        .map(|t| s(t, "commit_id"))
        .unwrap_or_default();

    let cur_branch = if st.branch.is_empty() {
        "main"
    } else {
        st.branch.as_str()
    };
    let branch_commits: Vec<&Value> = if branch == cur_branch {
        st.commits
            .as_ref()
            .and_then(|c| c["commits"].as_array())
            .map(|arr| arr.iter().collect())
            .unwrap_or_default()
    } else {
        st.commit_graph
            .as_ref()
            .and_then(|c| c.as_ref().ok())
            .and_then(|c| c["commits"].as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|c| s(c, "branch") == branch)
                    .collect()
            })
            .unwrap_or_default()
    };

    let head_commit = branch_commits.first().copied().or_else(|| {
        (branch == cur_branch && st.detail["head"].is_object()).then_some(&st.detail["head"])
    });
    let prev_commit = branch_commits
        .iter()
        .copied()
        .find(|c| s(c, "id") == prev_tag_commit_id);

    let (Some(head), Some(prev)) = (head_commit, prev_commit) else {
        return (1, "按常规迭代推荐小版本".to_string());
    };

    let commits_since: Vec<&Value> = branch_commits
        .iter()
        .copied()
        .take_while(|c| s(c, "id") != prev_tag_commit_id)
        .collect();
    let messages: Vec<String> = commits_since.iter().map(|c| s(c, "message")).collect();
    let has_major_kw = messages.iter().any(|m| {
        ["重构", "改版", "大改", "大版本", "全新"]
            .iter()
            .any(|kw| m.contains(kw))
    });
    let has_patch_kw = messages.iter().any(|m| {
        [
            "文字", "错别字", "错字", "文案", "微调", "改字", "修正", "修订", "细调", "备注",
            "局部",
        ]
        .iter()
        .any(|kw| m.contains(kw))
    });

    let prev_entries = prev["entries"].as_array().map_or(&[][..], Vec::as_slice);
    let curr_entries = head["entries"].as_array().map_or(&[][..], Vec::as_slice);
    let prev_units: Vec<String> = prev_entries.iter().map(|e| s(e, "unit_id")).collect();
    let curr_units: Vec<String> = curr_entries.iter().map(|e| s(e, "unit_id")).collect();

    let added = curr_units
        .iter()
        .filter(|uid| !prev_units.contains(uid))
        .count();
    let removed = prev_units
        .iter()
        .filter(|uid| !curr_units.contains(uid))
        .count();
    let common_prev: Vec<&str> = prev_units
        .iter()
        .filter(|uid| curr_units.contains(uid))
        .map(String::as_str)
        .collect();
    let common_curr: Vec<&str> = curr_units
        .iter()
        .filter(|uid| prev_units.contains(uid))
        .map(String::as_str)
        .collect();
    let reordered = common_prev != common_curr;

    let mut modified = 0usize;
    let mut locked_patch_only = false;
    let mut excerpt_only_1 = false;
    let mut max_block_bump: Option<usize> = None;
    let mut note_bump = |b: usize| {
        max_block_bump = Some(match max_block_bump {
            Some(cur) => cur.min(b),
            None => b,
        });
    };

    for ce in curr_entries {
        let uid = s(ce, "unit_id");
        let Some(pe) = prev_entries.iter().find(|e| s(e, "unit_id") == uid) else {
            continue;
        };
        if pe != ce {
            modified += 1;
            let same_rend = s(pe, "rendition_id") == s(ce, "rendition_id");
            let same_policy = pe["policy"] == ce["policy"];
            if same_rend && same_policy && pe["excerpt_slots"] != ce["excerpt_slots"] {
                excerpt_only_1 = true;
            } else if same_rend {
                if let (Ok(pv), Ok(cv)) = (
                    qimu_core::SemVer::parse(&s(pe, "locked_semver")),
                    qimu_core::SemVer::parse(&s(ce, "locked_semver")),
                ) {
                    if cv.major > pv.major {
                        note_bump(0);
                    } else if cv.minor > pv.minor {
                        note_bump(1);
                    } else if cv.patch > pv.patch {
                        note_bump(2);
                        locked_patch_only = true;
                    }
                }
            }
        }
    }

    // Check FollowLatest entries for block-level version bumps since `prev["created_ms"]`.
    let prev_ms = i(prev, "created_ms");
    let mut updated_blocks = 0usize;
    let mut page_count_changed = false;
    for ce in curr_entries {
        if ce["policy"].get("locked").is_some() {
            continue;
        }
        let rid = s(ce, "rendition_id");
        let Some(versions) = st.unit_versions.get(&rid) else {
            continue;
        };
        let Some(curr_ver) = versions.first() else {
            continue;
        };
        if i(curr_ver, "created_ms") <= prev_ms {
            continue;
        }
        updated_blocks += 1;
        if let Some(prev_ver) = versions.iter().find(|v| i(v, "created_ms") <= prev_ms) {
            if i(curr_ver, "page_count") != i(prev_ver, "page_count") {
                page_count_changed = true;
            }
            if let (Ok(pv), Ok(cv)) = (
                qimu_core::SemVer::parse(&s(prev_ver, "semver")),
                qimu_core::SemVer::parse(&s(curr_ver, "semver")),
            ) {
                if cv.major > pv.major {
                    note_bump(0);
                } else if cv.minor > pv.minor {
                    note_bump(1);
                } else if cv.patch > pv.patch {
                    note_bump(2);
                }
            }
        }
    }

    let total = curr_entries.len().max(prev_entries.len()).max(1);
    if added + removed >= 3 || (added + removed) * 2 >= total {
        return (
            0,
            format!("结构变动较大（新增 {added}、移除 {removed} 个条目）"),
        );
    }
    if max_block_bump == Some(0) {
        return (0, "包含模块大版本更新".to_string());
    }
    if (added + removed > 0 || modified > 0) && has_major_kw {
        return (0, "修订记录标注为大改版".to_string());
    }

    if added == 0 && removed == 0 && !reordered {
        if modified == 0
            && updated_blocks <= 1
            && max_block_bump != Some(1)
            && !page_count_changed
        {
            let reason = if updated_blocks == 1 {
                "仅单个模块有修订级更新（页数未变）"
            } else if has_patch_kw {
                "仅局部文字 / 细节修订"
            } else {
                "索引结构未变，仅小幅修订"
            };
            return (2, reason.to_string());
        }
        if modified == 1
            && updated_blocks <= 1
            && (locked_patch_only || excerpt_only_1)
            && !page_count_changed
        {
            return (2, "仅调整 1 个条目的微调版本或摘页".to_string());
        }
        if modified <= 1 && has_patch_kw && !page_count_changed {
            return (2, "仅局部文字 / 细节修订".to_string());
        }
    }

    let minor_reason = if added > 0 || removed > 0 {
        format!("条目结构小幅调整（新增 {added}、移除 {removed}）")
    } else if reordered {
        "调整了条目排列顺序".to_string()
    } else if page_count_changed || max_block_bump == Some(1) {
        "包含模块小版本更新或页数变化".to_string()
    } else {
        "多处内容或条目策略更新".to_string()
    };
    (1, minor_reason)
}

/// Compute `(latest_semver, next_semver_0_0_0)` for the tag-publish prompt on `branch`.
fn resolve_publish_tag_plan(
    detail: &Value,
    branch: &str,
    bump: usize,
) -> (Option<qimu_core::SemVer>, String) {
    let latest = super::index_version_history::latest_branch_semver(detail, branch);
    let base = latest.unwrap_or_else(|| qimu_core::SemVer::new(0, 0, 0));
    let inc = match bump {
        0 => qimu_core::Increment::Major,
        1 => qimu_core::Increment::Minor,
        _ => qimu_core::Increment::Patch,
    };
    (latest, base.bumped(inc).to_string())
}

#[derive(Clone)]
pub(super) struct IndexFolderSection {
    pub(super) key: String,
    /// The section's display name in the wall group header:
    /// for a real folder, its ancestor chain joined with
    /// "/" (user ruling 2026-12-05: the hierarchy reads in
    /// the header text itself — the drawing is flat at
    /// every depth; this supersedes the bare-name caliber
    /// of the same morning); the pseudo sections keep
    /// their standing names (「根目录」 for the folder-less
    /// bucket, 「未分类」 for a bucket whose folder is gone)
    /// in the data, and the overview paints them like
    /// any other section's: the two buckets are filing
    /// buckets alongside the real folders, not a
    /// header-less tail (user ruling 2026-12-05).
    pub(super) label: String,
    /// The folder's note for the group header's note slot;
    /// `None` for the pseudo sections (no folder behind
    /// them, so no note slot at all).
    pub(super) note: Option<String>,
    /// The folder's tree depth; 0 for the pseudo sections.
    /// (The header drawing no longer sizes or indents by
    /// it — see `label`.)
    pub(super) depth: usize,
    pub(super) active_count: usize,
    pub(super) history_count: usize,
    pub(super) cards: Vec<Value>,
}

/// The (folder id, main index id) pairs of a folders table,
/// built once per partition instead of rescanned per element:
/// an index is its home folder's main index exactly when its
/// (folder_id, id) pair is in this set — the verbatim form of
/// the per-element `folders.iter().any(...)` test the overview
/// sort and the card tag row used to run (the pair keys on the
/// HOME folder, so a folder pointing at an index homed
/// elsewhere confers nothing, exactly as the scan read).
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

/// Group overview indexes into folder sections (with active/history splitting
/// and inline history toggle support). Every scoped index
/// lands in its folder's section — the separated private
/// sink this function used to split out was removed (user
/// ruling 2026-12-05: a server-era shape the local library
/// could never reach). `visible_folders`
/// is the caller's folder-admission set (the filter
/// anchor's subtree; `None` admits every folder): an
/// admitted index folder that no item bucketed under
/// still heads a header-only section (empty folders show
/// their group header — user ruling 2026-12-05, the #30
/// caliber).
pub(super) fn partition_overview_indexes(
    scoped_items: &[Value],
    folders: &[Value],
    controls: &IndexOverviewControls,
    hist_open: &std::collections::HashSet<String>,
    priority: &[String],
    visible_folders: Option<&std::collections::HashSet<String>>,
) -> Vec<IndexFolderSection> {
    let mut buckets: Vec<(String, String, Vec<Value>)> = Vec::new();
    // Bucket lookup by key (the linear find rescanned every
    // bucket per item) and the section label — the folder's
    // ancestor chain — computed only when a bucket is
    // created, once per distinct folder, not once per item.
    let mut bucket_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for item in scoped_items.iter() {
        let folder_id = s(item, "folder_id");
        let key = if folder_id.is_empty() {
            "__root__".to_string()
        } else {
            folder_id.clone()
        };
        if let Some(&at) = bucket_at.get(&key) {
            buckets[at].2.push(item.clone());
        } else {
            // The section label is the folder's ancestor
            // chain joined with "/" (user ruling
            // 2026-12-05: the hierarchy reads in the
            // header text itself); a bucket whose folder
            // is gone from the table keeps the standing
            // 「未分类」 name.
            let label = if folder_id.is_empty() {
                "根目录".to_string()
            } else {
                match folders.iter().find(|f| s(f, "id") == folder_id) {
                    Some(f) => folder_chain_label(folders, f, priority),
                    None => "未分类".to_string(),
                }
            };
            bucket_at.insert(key.clone(), buckets.len());
            buckets.push((key, label, vec![item.clone()]));
        }
    }
    // Overview order inside one partition: the folder's
    // main index first (the standing rule), then the manual
    // seats (index overview drag reorder, user ruling
    // 2026-12-02), the unseated (seat 0 — every index in a
    // library that has never been reordered) behind them in
    // list order. The sort is stable, so equal keys keep the
    // incoming list order and an all-unseated library
    // displays exactly as before seats existed.
    // The main-index test reads the prebuilt pair set: the
    // key tuple is unchanged ((not-main, seat==0, seat)), so
    // the stable sort lands exactly where the scanning key
    // landed — only the per-comparison folder scan and its
    // String allocations are gone.
    let main_pairs = main_index_pairs(folders);
    let sort_main_first = |list: &mut Vec<Value>| {
        list.sort_by_key(|item| {
            let id = s(item, "id");
            let fid = s(item, "folder_id");
            let seat = i(item, "seat");
            (!main_pairs.contains(&(fid, id)), seat == 0, seat)
        });
    };
    let mut sections = Vec::new();
    for (key, label, mut list) in buckets {
        sort_main_first(&mut list);
        if controls.is_active_only() {
            let mut active = Vec::new();
            let mut hist = Vec::new();
            for item in list {
                match item["lifecycle"].as_str() {
                    Some("history") => hist.push(item),
                    None | Some("" | "active") => active.push(item),
                    _ => {}
                }
            }
            if active.is_empty() && hist.is_empty() {
                continue;
            }
            let active_count = active.len();
            let history_count = hist.len();
            let mut cards = active;
            if hist_open.contains(&key) {
                cards.extend(hist);
            }
            let (note, depth) = section_header_extras(folders, &key);
            sections.push(IndexFolderSection {
                key,
                label,
                note,
                depth,
                active_count,
                history_count,
                cards,
            });
        } else {
            let cards: Vec<Value> = list.into_iter().filter(|x| controls.matches(x)).collect();
            if cards.is_empty() {
                continue;
            }
            let active_count = cards
                .iter()
                .filter(|x| matches!(x["lifecycle"].as_str(), None | Some("" | "active")))
                .count();
            let (note, depth) = section_header_extras(folders, &key);
            sections.push(IndexFolderSection {
                key,
                label,
                note,
                depth,
                active_count,
                history_count: 0,
                cards,
            });
        }
    }
    // Empty folders still head a section (user ruling
    // 2026-12-05, the #30 caliber): every admitted index
    // folder that no item bucketed under joins as a
    // header-only section; the rank sort below files it
    // into tree order like any other section. A folder
    // whose items were all filtered out by the controls
    // HAS a bucket, so it does not sprout a section here —
    // only a folder with nothing in this view's item set
    // at all does.
    for f in folders.iter().filter(|f| s(f, "scope") == "index") {
        let id = s(f, "id");
        if id.is_empty() || bucket_at.contains_key(&id) {
            continue;
        }
        if let Some(set) = visible_folders {
            if !set.contains(&id) {
                continue;
            }
        }
        sections.push(IndexFolderSection {
            label: folder_chain_label(folders, f, priority),
            note: Some(s(f, "note")),
            depth: folder_tree_depth(folders, &id),
            active_count: 0,
            history_count: 0,
            cards: Vec::new(),
            key: id,
        });
    }
    // Section order (folder-order fix, user report
    // 2026-12-02): the sections follow the folder tree —
    // the same derivation the sidebar tree and the #30
    // content wall run (filter to this scope, a stable
    // sort by `sort`, then a depth-first walk down the
    // parent chain) — not the first-appearance order of
    // the index list, which is creation / sync order and
    // reshuffled whenever an index moved folders. The
    // folder-less root group closes the list (the #30
    // wall's folder-less tail group); a bucket whose
    // folder is gone from the table (a dangling
    // folder_id) sits after every known folder and
    // before the root group, dangling buckets keeping
    // their first-appearance order among themselves (the
    // sort is stable). Group-internal order is untouched
    // (sort_main_first above).
    let rank = {
        let mut scoped: Vec<&Value> = folders
            .iter()
            .filter(|f| s(f, "scope") == "index")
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
            .collect::<std::collections::HashMap<String, usize>>()
    };
    sections.sort_by_key(|sec| match rank.get(&sec.key) {
        Some(&at) => (0usize, at),
        None if sec.key == "__root__" => (2, 0),
        None => (1, 0),
    });
    sections
}

/// Effective slide count for one index entry (uses `excerpt_slots.len()` when
/// excerpted, otherwise `resolved.page_count`).
pub(super) fn entry_effective_pages(entry: &Value, ver: &Value) -> i64 {
    if let Some(slots) = entry.get("excerpt_slots").and_then(|x| x.as_array()) {
        slots.len() as i64
    } else {
        i(ver, "page_count")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn overview_partitions_folders_and_history_toggle() {
        let folders = vec![
            json!({"id": "f1", "name": "公司介绍", "scope": "index", "main_index_id": "idx2"}),
            json!({"id": "f2", "name": "华东", "parent_id": "f1", "scope": "index"}),
        ];
        let items = vec![
            json!({"id": "idx1", "name": "副索引", "folder_id": "f1", "scope": "company", "lifecycle": "active", "maintainer": "Alice"}),
            json!({"id": "idx2", "name": "主索引", "folder_id": "f1", "scope": "company", "lifecycle": "active", "maintainer": "Bob"}),
            json!({"id": "idx3", "name": "旧版本", "folder_id": "f1", "scope": "company", "lifecycle": "history", "maintainer": "Bob"}),
            json!({"id": "idx4", "name": "华东方案", "folder_id": "f2", "scope": "dept", "lifecycle": "active", "maintainer": "Bob"}),
            json!({"id": "idx5", "name": "我的草稿", "folder_id": "f1", "scope": "private", "lifecycle": "active", "maintainer": "Alice"}),
        ];
        let controls = IndexOverviewControls::default();
        let closed = HashSet::new();
        let sections = partition_overview_indexes(&items, &folders, &controls, &closed, &[], None);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].label, "公司介绍");
        // The private index (idx5, scope private) lands in
        // its folder's section like every other index —
        // the separated unpublished sink was removed (user
        // ruling 2026-12-05), so it counts and cards here.
        assert_eq!(sections[0].active_count, 3);
        assert_eq!(sections[0].history_count, 1);
        // main index sorted first, history hidden while collapsed
        assert_eq!(s(&sections[0].cards[0], "id"), "idx2");
        assert_eq!(sections[0].cards.len(), 3);
        assert_eq!(s(&sections[0].cards[2], "id"), "idx5");
        // The section label is the folder's ancestor
        // chain joined with "/" (user ruling 2026-12-05:
        // the hierarchy reads in the header text itself),
        // and the depth rides along as data.
        assert_eq!(sections[1].label, "公司介绍/华东");
        assert_eq!(sections[1].depth, 1);
        assert_eq!(sections[0].depth, 0);

        let mut open = HashSet::new();
        open.insert("f1".to_string());
        let sections_open = partition_overview_indexes(&items, &folders, &controls, &open, &[], None);
        assert_eq!(sections_open[0].cards.len(), 4);
        assert_eq!(s(&sections_open[0].cards[3], "id"), "idx3");
    }

    #[test]
    fn overview_partition_empty_folder_heads_a_section() {
        // Empty folders show their group header (user
        // ruling 2026-12-05, the #30 caliber): an admitted
        // index folder with no items joins as a header-only
        // section carrying its note and depth; a folder
        // outside the caller's admission set does not.
        let folders = vec![
            json!({"id": "f1", "name": "公司介绍", "scope": "index", "note": "总览"}),
            json!({"id": "f2", "name": "空夹", "parent_id": "f1", "scope": "index"}),
            json!({"id": "f3", "name": "锚外", "scope": "index"}),
        ];
        let items = vec![
            json!({"id": "idx1", "name": "副索引", "folder_id": "f1", "scope": "company", "lifecycle": "active", "maintainer": "Bob"}),
        ];
        let controls = IndexOverviewControls::default();
        let closed = HashSet::new();
        let sections = partition_overview_indexes(&items, &folders, &controls, &closed, &[], None);
        let keys: Vec<&str> = sections.iter().map(|sec| sec.key.as_str()).collect();
        assert_eq!(keys, ["f1", "f2", "f3"]);
        assert_eq!(sections[1].cards.len(), 0);
        assert_eq!(sections[1].label, "公司介绍/空夹");
        assert_eq!(sections[1].depth, 1);
        assert_eq!(sections[0].note.as_deref(), Some("总览"));
        assert_eq!(sections[1].note.as_deref(), Some(""));

        let mut admitted = HashSet::new();
        admitted.insert("f1".to_string());
        admitted.insert("f2".to_string());
        let narrowed = partition_overview_indexes(
            &items,
            &folders,
            &controls,
            &closed,
            &[],
            Some(&admitted),
        );
        let keys: Vec<&str> = narrowed.iter().map(|sec| sec.key.as_str()).collect();
        assert_eq!(keys, ["f1", "f2"]);
    }

    #[test]
    fn overview_partition_tail_buckets_keep_their_headers() {
        // The folder-less bucket and a bucket whose folder
        // is gone are filing buckets alongside the real
        // folders (user ruling 2026-12-05): their sections
        // carry the standing names — 「未分类」 for the
        // dangling bucket, 「根目录」 for the folder-less
        // one — with no note slot, and the overview paints
        // their group headers like any other section's.
        // Their cards and the section order (real folders,
        // then dangling buckets, the root bucket last) are
        // unchanged, and a real folder's section keeps its
        // chain label.
        let folders = vec![
            json!({"id": "f1", "name": "公司介绍", "scope": "index"}),
        ];
        let items = vec![
            json!({"id": "idx1", "name": "在册", "folder_id": "f1", "scope": "company", "lifecycle": "active", "maintainer": "Bob"}),
            json!({"id": "idx2", "name": "无夹", "folder_id": "", "scope": "company", "lifecycle": "active", "maintainer": "Bob"}),
            json!({"id": "idx3", "name": "悬空", "folder_id": "gone", "scope": "company", "lifecycle": "active", "maintainer": "Bob"}),
        ];
        let controls = IndexOverviewControls::default();
        let closed = HashSet::new();
        let sections = partition_overview_indexes(&items, &folders, &controls, &closed, &[], None);
        let keys: Vec<&str> = sections.iter().map(|sec| sec.key.as_str()).collect();
        assert_eq!(keys, ["f1", "gone", "__root__"]);
        assert_eq!(sections[0].label, "公司介绍");
        assert_eq!(sections[1].label, "未分类");
        assert_eq!(sections[2].label, "根目录");
        assert_eq!(sections[1].note, None);
        assert_eq!(sections[2].note, None);
        assert_eq!(sections[1].cards.len(), 1);
        assert_eq!(s(&sections[1].cards[0], "id"), "idx3");
        assert_eq!(sections[2].cards.len(), 1);
        assert_eq!(s(&sections[2].cards[0], "id"), "idx2");
    }

    #[test]
    fn entry_effective_pages_uses_excerpt_slots() {
        let entry_full = json!({"policy": "follow_latest"});
        let ver = json!({"id": "v1", "semver": "1.0.0", "page_count": 5});
        assert_eq!(entry_effective_pages(&entry_full, &ver), 5);
        let entry_excerpt = json!({"policy": {"locked": {"version_id": "v1"}}, "excerpt_slots": ["s1", "s3"]});
        assert_eq!(entry_effective_pages(&entry_excerpt, &ver), 2);
    }
}
