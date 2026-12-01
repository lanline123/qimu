use super::*;

// ----------------------------------------------------------------
// #101 内容块详情 — 页面绑定簇. Split from content_detail.rs
// (structure audit §4): the bind panel and candidates, the
// binding request / apply / restore / delete operations, the
// missing marks, and the bind language helpers.
// ----------------------------------------------------------------

#[derive(Clone)]
pub(super) struct PageBindingPick {
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub target_lang: String,
}

#[derive(Clone)]
pub(super) struct PageBindingRequest {
    pub unit_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub to_slot: i64,
}

/// The bind panel's open state (prototype `bindPanel{key, pi,
/// lang}`): which page of the shown version it serves, and which
/// target language its candidate list currently shows. Lives on
/// the frame's state so a detail reload (every bind action
/// reloads) keeps the panel where the user left it.
#[derive(Clone)]
pub(super) struct BindPanelState {
    pub page: usize,
    pub lang: String,
}

pub(super) fn binding_targets(detail: &Value, from_version_id: &str) -> Vec<UnitVersion> {
    let source_rendition = unit_versions(detail)
        .into_iter()
        .find(|item| s(&item.version, "id") == from_version_id)
        .map(|item| item.rendition_id)
        .unwrap_or_default();
    let mut targets = detail
        .get("renditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| s(&row["rendition"], "id") != source_rendition)
        .filter_map(|row| {
            let rendition = row.get("rendition")?;
            Some(UnitVersion {
                rendition_id: s(rendition, "id"),
                form: s(rendition, "form"),
                lang: s(rendition, "lang"),
                version: latest_version(row)?,
            })
        })
        .collect::<Vec<_>>();
    targets.sort_by_key(|target| (target.lang != "en", target.lang.clone()));
    targets
}

pub(super) fn exact_binding(bindings: &[Value], request: &PageBindingRequest) -> Option<Value> {
    bindings
        .iter()
        .find(|binding| {
            s(binding, "from_version_id") == request.from_version_id
                && i(binding, "from_slot") == request.from_slot
                && s(binding, "to_version_id") == request.to_version_id
                && i(binding, "to_slot") == request.to_slot
                && s(binding, "kind") != "missing"
        })
        .cloned()
}

pub(super) fn occupied_binding(bindings: &[Value], request: &PageBindingRequest) -> Option<Value> {
    bindings
        .iter()
        .find(|binding| {
            s(binding, "from_version_id") != request.from_version_id
                && s(binding, "to_version_id") == request.to_version_id
                && i(binding, "to_slot") == request.to_slot
                && s(binding, "kind") != "missing"
        })
        .cloned()
}

/// One page's bind state for one target language, read off the
/// frame's binding rows (prototype bindsOf[pi][lang]): a real
/// page binding, a missing-translation mark (kind = "missing",
/// to_slot = -1 — see Store::add_page_binding), or nothing.
pub(super) enum PageBindState {
    Bound(Value),
    Missing(Value),
    Unbound,
}

pub(super) fn page_bind_state(
    bindings: &[Value],
    from_version_id: &str,
    slot: usize,
    target_version_id: &str,
) -> PageBindState {
    let mut missing = None;
    for binding in bindings {
        if s(binding, "from_version_id") != from_version_id
            || i(binding, "from_slot") != slot as i64
            || s(binding, "to_version_id") != target_version_id
        {
            continue;
        }
        if s(binding, "kind") == "missing" {
            missing = Some(binding.clone());
        } else if i(binding, "to_slot") >= 0 {
            return PageBindState::Bound(binding.clone());
        }
    }
    match missing {
        Some(binding) => PageBindState::Missing(binding),
        None => PageBindState::Unbound,
    }
}

impl App {

    /// The prototype's bind language set for the thumb bar and
    /// the panel (bindLangs @2730): the content languages minus
    /// the shown rendition's own language, plus 双语 — always the
    /// full set, whether a version in that language exists or not
    /// (audit R5). The client's language list comes from the
    /// server settings (lang_options); the zh/en/ja fallback
    /// mirrors the translate picker when it has not loaded.
    pub(super) fn bind_lang_codes(&self, shown_lang: &str, targets: &[UnitVersion]) -> Vec<String> {
        let mut codes: Vec<String> = Vec::new();
        let mut push = |codes: &mut Vec<String>, code: &str| {
            if code != shown_lang && !codes.iter().any(|c| c == code) {
                codes.push(code.to_string());
            }
        };
        if self.lang_options.is_empty() {
            for code in ["zh", "en", "ja"] {
                push(&mut codes, code);
            }
        } else {
            for (code, _) in &self.lang_options {
                push(&mut codes, code);
            }
        }
        for target in targets {
            push(&mut codes, &target.lang);
        }
        push(&mut codes, "bi");
        codes
    }

    /// The display name of the language a binding addresses,
    /// resolved through the open frame's own detail (the
    /// prototype's bind copy names languages, never codes).
    fn target_lang_name(
        &self,
        unit_id: &str,
        from_version_id: &str,
        to_version_id: &str,
    ) -> String {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                if let Some(t) = binding_targets(&st.detail, from_version_id)
                    .iter()
                    .find(|t| s(&t.version, "id") == to_version_id)
                {
                    return lang_display_name(&t.lang);
                }
            }
        }
        "目标语言".to_string()
    }
}

impl App {
    // ------------------------------------------------------------
    // Bind panel (SPEC §5, bindPanelHtml @2751): --panel fill,
    // 1px --line border, radius 6, 14px padding, directly below
    // the wall. Title, a segctl language switch whose labels
    // carry the bind status, the candidate grid (targetPagesFor
    // = the target rendition's latest version's pages), and the
    // action row. Candidate click follows tryPageBind: the
    // already-bound candidate only reports; an occupied one
    // goes through the move-confirm overlay; otherwise it binds
    // — and the panel stays OPEN until the bind actually lands
    // (it closes inside apply_page_binding, SPEC §5). When the
    // page is marked missing for the language, the candidate
    // area is replaced by the missing banner. When the target
    // language has NO version yet, the candidates are generated
    // from the source pages in the prototype's own form
    // (targetPagesFor's no-target branch) — but a client
    // binding must address a real target version, so clicking
    // one only reports that; see the REPORT （差 15).
    // ------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    pub(super) fn unit_bind_panel_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        shown: &UnitVersion,
        targets: &[UnitVersion],
        lang_codes: &[String],
        acts: &mut Vec<DetailAct>,
    ) {
        let Some(panel) = st.bind_panel.clone() else {
            return;
        };
        let version_id = s(&shown.version, "id");
        let page_count = i(&shown.version, "page_count").max(0) as usize;
        if panel.page >= page_count {
            st.bind_panel = None;
            return;
        }
        let pi = panel.page;
        let lang = panel.lang.clone();
        let target = targets.iter().find(|t| t.lang == lang).cloned();
        let cur_state = target.as_ref().map(|t| {
            page_bind_state(&st.bindings, &version_id, pi, &s(&t.version, "id"))
        });
        let is_missing = matches!(cur_state, Some(PageBindState::Missing(_)));
        ui.add_space(12.0);
        egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "第 {} 页「{}」· 绑定其他语言的对应页",
                        pi + 1,
                        page_title(&shown.version, pi)
                    ))
                    .size(15.0)
                    .strong(),
                );
                ui.add_space(10.0);
                // .segctl: --panel2 container, 2px inset, buttons
                // 26px tall; the selected one steps to --panel3.
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(SEPARATOR)))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.spacing_mut().button_padding = egui::vec2(12.0, 0.0);
                            for code in lang_codes {
                                let suffix = match targets.iter().find(|t| &t.lang == code) {
                                    Some(t) => match page_bind_state(
                                        &st.bindings,
                                        &version_id,
                                        pi,
                                        &s(&t.version, "id"),
                                    ) {
                                        PageBindState::Bound(b) => {
                                            format!(" · 已绑第 {} 页", i(&b, "to_slot") + 1)
                                        }
                                        PageBindState::Missing(_) => " · 缺译".to_string(),
                                        PageBindState::Unbound => String::new(),
                                    },
                                    None => String::new(),
                                };
                                let active = *code == lang;
                                let btn = egui::Button::new(
                                    egui::RichText::new(format!(
                                        "{}{}",
                                        lang_display_name(code),
                                        suffix
                                    ))
                                    .size(12.5)
                                    .strong()
                                    .color(if active {
                                        palette_color(TEXT_MAIN)
                                    } else {
                                        palette_color(TEXT_WEAK)
                                    }),
                                )
                                .fill(if active {
                                    palette_color(PRESSED_BG)
                                } else {
                                    egui::Color32::TRANSPARENT
                                })
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 26.0));
                                if ui.add(btn).clicked() && !active {
                                    if let Some(p) = &mut st.bind_panel {
                                        p.lang = code.clone();
                                    }
                                }
                            }
                        });
                    });
                if is_missing {
                    ui.add_space(10.0);
                    egui::Frame::NONE
                        .fill(CHIP_ORANGE_BG)
                        .stroke(egui::Stroke::new(
                            1.0,
                            palette_color(CHIP_ORANGE_FG),
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin {
                            left: 12,
                            right: 12,
                            top: 10,
                            bottom: 10,
                        })
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("已标缺译 / 无对应页")
                                    .size(13.0)
                                    .strong(),
                            );
                        });
                } else {
                    // Candidate grid: .bind-cands (prototype
                    // @687), repeat(auto-fill, minmax(170px, 1fr)),
                    // gap 8 — column count derived from the width
                    // with the same minmax semantics, rows laid
                    // out explicitly, card height following
                    // the wrapped text （差 28).
                    let saved_spacing = ui.spacing().item_spacing;
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    let avail_w = ui.available_width();
                    let cols = (((avail_w + 8.0) / (170.0 + 8.0)).floor() as usize).max(1);
                    let card_w = (avail_w - (cols - 1) as f32 * 8.0) / cols as f32;
                    ui.add_space(10.0);
                    match &target {
                        Some(t) => {
                            let target_id = s(&t.version, "id");
                            let cand_pages = i(&t.version, "page_count").max(0) as usize;
                            for row_start in (0..cand_pages).step_by(cols) {
                                ui.horizontal(|ui| {
                                    for ci in row_start..(row_start + cols).min(cand_pages) {
                                        self.bind_candidate_ui(
                                            ui, st, shown, t, &target_id, pi, ci, card_w,
                                            acts,
                                        );
                                    }
                                });
                            }
                        }
                        None => {
                            // No version in this language yet:
                            // the prototype generates candidates
                            // from the SOURCE pages. They render
                            // in the same form; a click reports
                            // the honest state, because a client
                            // binding must address a real target
                            // version （差 15, REPORT).
                            for row_start in (0..page_count).step_by(cols) {
                                ui.horizontal(|ui| {
                                    for ci in row_start..(row_start + cols).min(page_count) {
                                        // Same .bind-cand form as the
                                        // real candidates, height
                                        // following the wrapped text
                                        // （差 28).
                                        let painter = ui.painter().clone();
                                        let wrap_w = (card_w - 20.0).max(40.0);
                                        let g1 = painter.layout(
                                            format!(
                                                "第 {} 页 · {}",
                                                ci + 1,
                                                page_title(&shown.version, ci)
                                            ),
                                            egui::FontId::new(
                                                13.0,
                                                egui::FontFamily::Proportional,
                                            ),
                                            palette_color(TEXT_MAIN),
                                            wrap_w,
                                        );
                                        let g2 = painter.layout(
                                            page_desc(&shown.version, ci),
                                            egui::FontId::new(
                                                11.5,
                                                egui::FontFamily::Proportional,
                                            ),
                                            palette_color(TEXT_FAINT),
                                            wrap_w,
                                        );
                                        let card_h =
                                            9.0 + g1.size().y + 3.0 + g2.size().y + 9.0;
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(card_w, card_h),
                                            egui::Sense::click(),
                                        );
                                        let (fill, stroke) = if resp.hovered() {
                                            (
                                                palette_color(PANEL_BG),
                                                egui::Stroke::new(1.5, ACCENT),
                                            )
                                        } else {
                                            (
                                                palette_color(PANEL_BG),
                                                egui::Stroke::new(1.5, palette_color(LINE_34)),
                                            )
                                        };
                                        painter.rect_filled(rect, 6.0, fill);
                                        painter.rect_stroke(
                                            rect,
                                            6.0,
                                            stroke,
                                            egui::StrokeKind::Inside,
                                        );
                                        let g1_h = g1.size().y;
                                        painter.galley(
                                            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0),
                                            g1,
                                            palette_color(TEXT_MAIN),
                                        );
                                        painter.galley(
                                            egui::pos2(
                                                rect.min.x + 10.0,
                                                rect.min.y + 9.0 + g1_h + 3.0,
                                            ),
                                            g2,
                                            palette_color(TEXT_FAINT),
                                        );
                                        if resp.clicked() {
                                            self.msg = format!(
                                                "尚无{}版本，暂时没有可绑定的对应页。",
                                                lang_display_name(&lang)
                                            );
                                        }
                                    }
                                });
                            }
                        }
                    }
                    ui.spacing_mut().item_spacing = saved_spacing;
                }
                // .bind-acts: the row under the candidates.
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if let Some(PageBindState::Bound(b)) = &cur_state {
                        if btn_default(ui, &format!("解绑{}", lang_display_name(&lang)))
                            .clicked()
                        {
                            acts.push(DetailAct::Unbind {
                                binding_id: s(b, "id"),
                                ok_msg: format!(
                                    "已解绑：第 {} 页 · {}",
                                    pi + 1,
                                    lang_display_name(&lang)
                                ),
                            });
                        }
                    }
                    if is_missing {
                        if btn_default(ui, "取消缺译标记").clicked() {
                            if let Some(PageBindState::Missing(b)) = &cur_state {
                                acts.push(DetailAct::Unbind {
                                    binding_id: s(b, "id"),
                                    ok_msg: format!(
                                        "已取消缺译标记（第 {} 页）。",
                                        pi + 1
                                    ),
                                });
                            }
                        }
                    } else if let Some(t) = &target {
                        if btn_default(ui, "标缺译 / 无对应页").clicked() {
                            acts.push(DetailAct::MarkMissing {
                                from_version_id: version_id.clone(),
                                from_slot: pi as i64,
                                to_version_id: s(&t.version, "id"),
                            });
                        }
                    }
                    if btn_default(ui, "收起").clicked() {
                        st.bind_panel = None;
                    }
                });
            });
    }

    /// One real candidate card of the bind panel (the target
    /// rendition's latest version's pages): current binding in
    /// accent on accent-soft, occupation noted on the second
    /// line — whose text is the candidate page's own 说明，
    /// falling back to the SOURCE page's 说明 when the target
    /// page has none (prototype targetPagesFor: cp.d || p.d).
    #[allow(clippy::too_many_arguments)]
    fn bind_candidate_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &UnitState,
        shown: &UnitVersion,
        target: &UnitVersion,
        target_id: &str,
        pi: usize,
        ci: usize,
        card_w: f32,
        acts: &mut Vec<DetailAct>,
    ) {
        let cand = PageBindingRequest {
            unit_id: st.unit_id.clone(),
            from_version_id: s(&shown.version, "id"),
            from_slot: pi as i64,
            to_version_id: target_id.to_string(),
            to_slot: ci as i64,
        };
        let is_cur = exact_binding(&st.bindings, &cand).is_some();
        let owner = occupied_binding(&st.bindings, &cand).map(|b| i(&b, "from_slot"));
        // .bind-cand: 2px --line border (the current one accent
        // on accent-soft), radius 6, 9/10 padding, two lines —
        // and the card's height FOLLOWS the wrapped text
        // (DIFFERENCES 差 28): both lines are laid out with
        // wrapping at the inner width and the card is as tall
        // as they need, never a fixed 58 with overflow.
        let painter = ui.painter().clone();
        let wrap_w = (card_w - 20.0).max(40.0);
        let line1 = format!("第 {} 页 · {}", ci + 1, page_title(&target.version, ci));
        let g1 = painter.layout(
            line1,
            egui::FontId::new(13.0, egui::FontFamily::Proportional),
            palette_color(TEXT_MAIN),
            wrap_w,
        );
        let cand_desc = page_desc(&target.version, ci);
        let mut line2 = if cand_desc.is_empty() {
            page_desc(&shown.version, ci)
        } else {
            cand_desc
        };
        if is_cur {
            line2.push_str(" · 当前绑定");
        } else if let Some(owner_slot) = owner {
            line2.push_str(&format!(
                " · 已绑在中文第 {} 页，点选将移动绑定",
                owner_slot + 1
            ));
        }
        let g2 = painter.layout(
            line2,
            egui::FontId::new(11.5, egui::FontFamily::Proportional),
            palette_color(TEXT_FAINT),
            wrap_w,
        );
        let card_h = 9.0 + g1.size().y + 3.0 + g2.size().y + 9.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());
        let hovered = resp.hovered();
        let (fill, stroke) = if is_cur {
            (SEL_BG, egui::Stroke::new(1.5, ACCENT))
        } else if hovered {
            (palette_color(PANEL_BG), egui::Stroke::new(1.5, ACCENT))
        } else {
            (
                palette_color(PANEL_BG),
                egui::Stroke::new(1.5, palette_color(LINE_34)),
            )
        };
        painter.rect_filled(rect, 6.0, fill);
        painter.rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
        let g1_h = g1.size().y;
        painter.galley(
            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0),
            g1,
            palette_color(TEXT_MAIN),
        );
        painter.galley(
            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0 + g1_h + 3.0),
            g2,
            palette_color(TEXT_FAINT),
        );
        if resp.clicked() {
            if is_cur {
                self.msg = format!(
                    "第 {} 页已经绑在{}第 {} 页上了。",
                    pi + 1,
                    lang_display_name(&target.lang),
                    ci + 1
                );
            } else {
                // The panel is NOT closed here: it closes when
                // the bind lands (apply_page_binding) or when
                // the user 收起s it — an occupied candidate's
                // confirm overlay must find it still open
                // underneath (SPEC §5).
                acts.push(DetailAct::Bind(cand));
            }
        }
    }
}

impl App {

    /// Prototype confirm copy (SPEC §10.5): moving a binding
    /// asks first, naming the language, the target page, the
    /// source page it is bound from, and the destination.
    pub(super) fn request_page_binding(&mut self, request: PageBindingRequest, bindings: &[Value]) {
        if exact_binding(bindings, &request).is_some() {
            self.msg = "页面已经绑定".into();
            return;
        }
        if let Some(owner) = occupied_binding(bindings, &request) {
            let lang = self.target_lang_name(
                &request.unit_id,
                &request.from_version_id,
                &request.to_version_id,
            );
            // The prototype's full confirm copy (DIFFERENCES
            // 差 41, verified against the HTML): it names the
            // language, the candidate page and its title, the
            // source page it is bound from, and the destination,
            // and says plainly this is not a silent steal. The
            // source language is the shown rendition's own (the
            // prototype hardcodes 中文 as its source).
            let (cand_title, src_lang) =
                if let ContentFrame::Unit(st) = self.content.stack.top() {
                    let cand = binding_targets(&st.detail, &request.from_version_id)
                        .iter()
                        .find(|t| s(&t.version, "id") == request.to_version_id)
                        .map(|t| page_title(&t.version, request.to_slot.max(0) as usize))
                        .unwrap_or_default();
                    let src = rendition_rows(&st.detail)
                        .iter()
                        .find(|r| {
                            r.versions.iter().any(|v| s(v, "id") == request.from_version_id)
                                || r.working
                                    .as_ref()
                                    .is_some_and(|w| s(w, "id") == request.from_version_id)
                        })
                        .map(|r| lang_display_name(&r.lang))
                        .unwrap_or_else(|| "中文".to_string());
                    (cand, src)
                } else {
                    (String::new(), "中文".to_string())
                };
            self.overlays.push(Overlay::Confirm(ConfirmState {
                title: "移动绑定？".into(),
                body: format!(
                    "{}第 {} 页「{}」已经绑在{}第 {} 页上。继续会把它从{}第 {} 页解开、改绑到{}第 {} 页——不是静默抢绑，请你确认。",
                    lang,
                    request.to_slot + 1,
                    cand_title,
                    src_lang,
                    i(&owner, "from_slot") + 1,
                    src_lang,
                    i(&owner, "from_slot") + 1,
                    src_lang,
                    request.from_slot + 1
                ),
                confirm_label: "移动绑定".into(),
                danger: false,
                action: ConfirmAction::MovePageBinding(request),
            }));
        } else {
            self.apply_page_binding(request);
        }
    }

    pub(super) fn apply_page_binding(&mut self, request: PageBindingRequest) {
        let Ok(bindings) = self.call_work(
            "GET",
            &format!("/v1/units/{}/page-bindings", request.unit_id),
            None,
        ) else {
            return;
        };
        let bindings = bindings["bindings"].as_array().cloned().unwrap_or_default();
        let mut replaced = Vec::new();
        for binding in bindings {
            let same_source_target = s(&binding, "from_version_id") == request.from_version_id
                && i(&binding, "from_slot") == request.from_slot
                && s(&binding, "to_version_id") == request.to_version_id;
            let occupied = s(&binding, "from_version_id") != request.from_version_id
                && s(&binding, "to_version_id") == request.to_version_id
                && i(&binding, "to_slot") == request.to_slot
                && s(&binding, "kind") != "missing";
            if same_source_target || occupied {
                replaced.push(binding);
            }
        }
        let mut removed = Vec::new();
        for binding in &replaced {
            let id = s(binding, "id");
            if let Err(error) = self.call_work(
                "POST",
                &format!("/v1/units/{}/page-bindings/{id}/delete", request.unit_id),
                None,
            ) {
                for binding in &removed {
                    self.restore_page_binding(&request.unit_id, binding);
                }
                self.msg = format!("移动绑定失败：{error}");
                return;
            }
            removed.push(binding.clone());
        }
        let result = self.call_work(
            "POST",
            &format!("/v1/units/{}/page-bindings", request.unit_id),
            Some(json!({
                "from_version_id": request.from_version_id,
                "from_slot": request.from_slot,
                "to_version_id": request.to_version_id,
                "to_slot": request.to_slot,
            })),
        );
        if let Err(error) = result {
            for binding in &removed {
                self.restore_page_binding(&request.unit_id, binding);
            }
            self.msg = format!("绑定失败：{error}");
            return;
        }
        // Prototype success toast + the panel closes (the
        // pick-mode flow ends here; the bind bar returns).
        let lang = self.target_lang_name(
            &request.unit_id,
            &request.from_version_id,
            &request.to_version_id,
        );
        self.msg = format!(
            "已绑定：第 {} 页 · {} ↔ 第 {} 页。",
            request.from_slot + 1,
            lang,
            request.to_slot + 1
        );
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == request.unit_id {
                st.bind_panel = None;
                st.bind_pick = None;
            }
        }
        self.reload_unit_detail(&request.unit_id);
        // Bindings reshape the resolved page sequence, so the
        // wall card's page count can move with them.
        self.changed(Change::Units);
    }

    fn restore_page_binding(&mut self, unit_id: &str, binding: &Value) {
        let _ = self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings"),
            Some(json!({
                "from_version_id": s(binding, "from_version_id"),
                "from_slot": i(binding, "from_slot"),
                "to_version_id": s(binding, "to_version_id"),
                "to_slot": i(binding, "to_slot"),
                "kind": s(binding, "kind"),
            })),
        );
    }

    pub(super) fn delete_page_binding(&mut self, unit_id: &str, binding_id: &str) {
        self.delete_page_binding_msg(unit_id, binding_id, "已解除页面绑定");
    }

    pub(super) fn delete_page_binding_msg(&mut self, unit_id: &str, binding_id: &str, ok_msg: &str) {
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings/{binding_id}/delete"),
            None,
        ) {
            Ok(_) => {
                self.msg = ok_msg.into();
                self.reload_unit_detail(unit_id);
                // Same reasoning as apply_page_binding: the
                // resolved sequence (and page count) can move.
                self.changed(Change::Units);
            }
            Err(error) => self.msg = format!("解绑失败：{error}"),
        }
    }

    /// 标缺译 / 无对应页： replace whatever this page had toward
    /// the target version (a real binding or an older mark) with
    /// one kind = "missing" row (to_slot = -1; core stores it as
    /// the mark, see Store::add_page_binding). Unmarking is just
    /// deleting that row.
    pub(super) fn apply_missing_mark(
        &mut self,
        unit_id: &str,
        from_version_id: &str,
        from_slot: i64,
        to_version_id: &str,
    ) {
        let Ok(bindings) = self.call_work(
            "GET",
            &format!("/v1/units/{unit_id}/page-bindings"),
            None,
        ) else {
            return;
        };
        let rows = bindings["bindings"].as_array().cloned().unwrap_or_default();
        for binding in &rows {
            if s(binding, "from_version_id") == from_version_id
                && i(binding, "from_slot") == from_slot
                && s(binding, "to_version_id") == to_version_id
            {
                let id = s(binding, "id");
                let _ = self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/page-bindings/{id}/delete"),
                    None,
                );
            }
        }
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings"),
            Some(json!({
                "from_version_id": from_version_id,
                "from_slot": from_slot,
                "to_version_id": to_version_id,
                "to_slot": -1,
                "kind": "missing",
            })),
        ) {
            Ok(_) => {
                let lang =
                    self.target_lang_name(unit_id, from_version_id, to_version_id);
                self.msg = format!("已标注缺译：第 {} 页 · {}", from_slot + 1, lang);
                self.reload_unit_detail(unit_id);
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("标缺译失败：{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_targets_use_latest_non_recalled_versions() {
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [{"id": "v-zh", "status": "normal"}]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en-old", "status": "recalled"},
                {"id": "v-en-new", "status": "normal"}
            ]}
        ]});
        let targets = binding_targets(&detail, "v-zh");
        assert_eq!(targets.len(), 1);
        assert_eq!(s(&targets[0].version, "id"), "v-en-new");
    }

    #[test]
    fn occupied_binding_requires_a_different_source_page() {
        let request = PageBindingRequest {
            unit_id: "u".into(),
            from_version_id: "v-zh".into(),
            from_slot: 2,
            to_version_id: "v-en".into(),
            to_slot: 1,
        };
        let bindings = vec![json!({
            "id": "b",
            "from_version_id": "v-zh",
            "from_slot": 1,
            "to_version_id": "v-en",
            "to_slot": 1
        })];
        assert_eq!(
            s(&occupied_binding(&bindings, &request).unwrap(), "id"),
            "b"
        );
    }

    #[test]
    fn missing_marks_are_not_bindings() {
        // A kind = "missing" row (to_slot = -1) must never read
        // as an exact or occupying binding, and page_bind_state
        // must surface it as the mark it is.
        let bindings = vec![json!({
            "id": "m",
            "from_version_id": "v-zh",
            "from_slot": 0,
            "to_version_id": "v-en",
            "to_slot": -1,
            "kind": "missing"
        })];
        let request = PageBindingRequest {
            unit_id: "u".into(),
            from_version_id: "v-zh".into(),
            from_slot: 0,
            to_version_id: "v-en".into(),
            to_slot: 0,
        };
        assert!(exact_binding(&bindings, &request).is_none());
        assert!(occupied_binding(&bindings, &request).is_none());
        assert!(matches!(
            page_bind_state(&bindings, "v-zh", 0, "v-en"),
            PageBindState::Missing(_)
        ));
    }
}
