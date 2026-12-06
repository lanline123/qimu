use super::*;
use qimu_core::model::IndexEntry;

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
        // Line I-2 (phase 6 batch 2): the legacy index detail
        // face is deleted — no index frame can stand in the
        // editor seat any more, so the seat's index-detail
        // state is a standing false. The canonical face's
        // language seat is the global-preference arm at the
        // bottom of this function (line L1's design).
        let editor = false;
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
            (false, "先打开一个索引")
        } else {
            (false, "")
        };
        let (tag_ready, tag_reason) = if on_index {
            (false, "先打开一个索引")
        } else {
            (false, "")
        };
        // Whole-index language switch (langswitch line B):
        // the legacy detail's probe / view state fed this
        // seat until the face's deletion (line I-2) — the
        // values below are the standing no-detail values the
        // computation always produced on the canonical face.
        let switch_switched = false;
        let switch_current = String::new();
        let switch_tip: Option<&'static str> = Some("先打开一个索引");
        let icons = ChromeIcons;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // The More seat's menu was the legacy detail's
            // （移动到其他文件夹 / 转为历史 / 删除索引）: it died
            // with the face (line I-2); the canonical face
            // carries its own management dialog. The seat
            // itself renders disabled, as it already did on
            // every non-detail page.
            let _more = icons.tool(ui, ChromeIcon::More, "更多操作", false, false, true);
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
                icons.tool(ui, ChromeIcon::Push, "提交到演示", false, false, true)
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
        });
    }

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
