//! 内容语言、语言优先级与 AI 翻译分区。

use crate::*;
use super::*;

pub(crate) fn parse_languages_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|x: &String| x == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    if out.is_empty() {
        out.push("中文".into());
    }
    out
}

impl App {
    /// The first-read door of the language manager's read
    /// (async P1-B): the settings page's entry read rides
    /// the TM. The read always takes the WORK route (V3,
    /// server-dependence audit 2026-12-04): the local
    /// dispatcher answers first with the local library's
    /// own list — the same seat `refresh_local` reads — a
    /// route this library does not hold falls through to
    /// the server's copy, and the refresh sweep's profile
    /// tail keeps the two in step. The old token flip (pure
    /// REST while a session stood, work otherwise) made a
    /// local setting's readability depend on the org
    /// transport. The fill-in applies the payload exactly
    /// as the synchronous read did (the manager's working
    /// copy, the in-use code set and the shared loaded
    /// options in one pass). The save path's verification
    /// re-read rides the TM too since P2-C (a fresh,
    /// unmerged read submitted from the write's landing —
    /// see `lang_mgmt_save`).
    /// While a read is in flight — or in the short pause
    /// after a failure — re-entry submits nothing: the
    /// synchronous version retried on every frame of a dead
    /// server, which is precisely the freeze this line
    /// removes.
    fn lang_mgmt_reload_async(&mut self) {
        if matches!(self.settings.lang_mgmt_state, CallState::Pending { .. }) {
            return;
        }
        if let Some(after) = self.settings.lang_mgmt_retry_after {
            if std::time::Instant::now() < after {
                return;
            }
        }
        let submitted = self.remote_submit_work_get(
            RemoteKind::SettingsLanguages,
            "settings",
            "/v1/settings/languages".to_string(),
        );
        match submitted {
            SubmitResult::Flight(token) => {
                self.settings.lang_mgmt_state = CallState::Pending {
                    token,
                    started: std::time::Instant::now(),
                };
            }
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_settings_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::SettingsLanguages,
                    res_key: "settings".to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Write the manager's list back through the same
    /// channel, then re-read what actually stands (a write
    /// can be refused — a removal by a non-super server
    /// role — and the card must show the truth, not the
    /// intent).
    fn lang_mgmt_save(&mut self, names: Vec<String>) {
        // Async P2-C: the PUT rides the TM on the save's own
        // channel choice (the server's list while a session
        // token stands, the local library's otherwise — the
        // work-any submit, whose guard is `call_work`'s own
        // both-absent refusal), and the verification re-read
        // that used to be this seat's synchronous tail now
        // lands through the `SettingsLanguages` fill-in (see
        // `OrgShape::LangMgmtSave` in org_write.rs: both
        // outcomes re-read, a failure also speaks).
        let work_route = self.token.is_none();
        if work_route && self.local.is_none() && self.active.is_none() {
            // The architecture wall in its own words — the
            // synchronous `call_work`'s verdict for a claimed
            // write with no library open and no connection:
            // the save is refused on the spot, and the
            // standing list's re-read lands nothing.
            self.msg = tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string();
            let _ = self.remote_submit_read_fresh(
                RemoteKind::SettingsLanguages,
                "settings",
                "/v1/settings/languages".to_string(),
                true,
            );
            return;
        }
        let channel = if work_route {
            OrgChannel::WorkAny
        } else {
            OrgChannel::Rest
        };
        self.org_write_submit(
            channel,
            "PUT",
            "/v1/settings/languages".to_string(),
            Some(json!({ "languages": names })),
            OrgWriteCtx::new("settings:languages")
                .shape(OrgShape::LangMgmtSave { work_route })
                .mergeable(),
        );
    }

    /// The base card's first-read door: the same TM shape
    /// as the language manager's read — the work route
    /// (the local dispatcher answers for a purely local
    /// library) while no session stands, the server's
    /// copy while one does, since the base table is the
    /// organization's presentation rule.
    fn base_mgmt_reload_async(&mut self) {
        if matches!(self.settings.base_mgmt_state, CallState::Pending { .. }) {
            return;
        }
        if let Some(after) = self.settings.base_mgmt_retry_after {
            if std::time::Instant::now() < after {
                return;
            }
        }
        let submitted = self.remote_submit_read_fresh(
            RemoteKind::SettingsBaseLanguages,
            "settings",
            "/v1/settings/base-languages".to_string(),
            self.token.is_none(),
        );
        match submitted {
            SubmitResult::Flight(token) => {
                self.settings.base_mgmt_state = CallState::Pending {
                    token,
                    started: std::time::Instant::now(),
                };
            }
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_settings_read_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::SettingsBaseLanguages,
                    res_key: "settings".to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Write the base order back through the language
    /// manager's channel choice, then re-read what stands
    /// (see `OrgShape::BaseLangSave`).
    fn base_mgmt_save(&mut self, codes: Vec<String>) {
        let work_route = self.token.is_none();
        if work_route && self.local.is_none() && self.active.is_none() {
            self.msg = tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string();
            return;
        }
        let channel = if work_route {
            OrgChannel::WorkAny
        } else {
            OrgChannel::Rest
        };
        self.org_write_submit(
            channel,
            "PUT",
            "/v1/settings/base-languages".to_string(),
            Some(json!({ "codes": codes })),
            OrgWriteCtx::new("settings:base-languages")
                .shape(OrgShape::BaseLangSave { work_route })
                .mergeable(),
        );
    }

    /// 设置 → 个人偏好 → 基准语言 (user ruling 2026-12-05
    /// 01:37): an ordering table SEPARATE from the
    /// content-language priority — position 1 is the
    /// first base; a binding set's base version is the
    /// member earliest in this order, and a presentation
    /// language with no member in the set falls back to
    /// the base version under a 缺译 mark. It governs
    /// nothing else: the in-use three-key derivation and
    /// the Swap promotion never read it, and it never
    /// reads them. Rows reorder by the shared graceful
    /// drag (`widgets::sort_rows` — the dragged row rides
    /// the pointer with a lift, the others slide to open
    /// the slot); the order saves on drop.
    pub(crate) fn settings_base_languages(&mut self, ui: &mut egui::Ui) {
        if self.settings.base_mgmt.is_none() {
            self.base_mgmt_reload_async();
        }
        let pairs = self.settings.base_mgmt.clone().unwrap_or_default();
        let unsorted = self.settings.base_unsorted.clone();
        let mut dropped: Option<Vec<String>> = None;
        let mut join_code: Option<String> = None;
        settings_card(ui, |ui| {
            section_title(
                ui,
                "基准语言",
                "条目引用的版本集合按此序取基准版本：第 1 位最优先；呈现语言在集合里没有版本时，回落显示基准版本并标缺译。与内容语言优先级分开，互不影响。拖动行排序，松手即保存。",
            );
            if pairs.is_empty() {
                ui.label(
                    egui::RichText::new(tr("正在读取…"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            } else {
                let rows: Vec<SortRow> = pairs
                    .iter()
                    .enumerate()
                    .map(|(i, (code, name))| SortRow {
                        key: code.clone(),
                        label: if name == code {
                            name.clone()
                        } else {
                            format!("{name}（{code}）")
                        },
                        badge: if i == 0 {
                            Some(tr("第一基准").to_string())
                        } else {
                            None
                        },
                    })
                    .collect();
                dropped = sort_rows(ui, &mut self.settings.base_sort, &rows, 34.0);
            }
            if !unsorted.is_empty() {
                // Not-yet-ranked languages (line P): in the
                // content (canonical page groups) but not
                // in the base table — the resolver's
                // fallback chain cannot reach them until
                // they hold a rank. Listing them here
                // writes nothing; only the join button
                // saves, appending at the end.
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(tr("未排序语言"))
                        .size(12.5)
                        .strong()
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.label(
                    egui::RichText::new(tr(
                        "这些语言已在模块内容中出现，但还没进入基准顺序，回退呈现暂时用不到它们。加入后排在末尾，可再拖动调整。",
                    ))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(4.0);
                for (code, name) in &unsorted {
                    ui.horizontal(|ui| {
                        let label = if name == code {
                            name.clone()
                        } else {
                            format!("{name}（{code}）")
                        };
                        ui.label(
                            egui::RichText::new(label)
                                .size(13.0)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(tr("加入排序")).clicked() {
                                    join_code = Some(code.clone());
                                }
                            },
                        );
                    });
                    ui.add_space(4.0);
                }
            }
        });
        if let Some(order) = dropped {
            // The card's working copy takes the dropped
            // order at once; the save's re-read confirms
            // what actually stands.
            if let Some(cur) = &self.settings.base_mgmt {
                let mut next: Vec<(String, String)> = Vec::new();
                for code in &order {
                    if let Some(p) = cur.iter().find(|(c, _)| c == code) {
                        next.push(p.clone());
                    }
                }
                self.settings.base_mgmt = Some(next);
            }
            self.base_mgmt_save(order);
        }
        if let Some(code) = join_code {
            // Joining ranks the language at the END of the
            // order — the user's explicit act (opening the
            // card never writes). The working copies move
            // the row at once; the save's re-read confirms
            // what actually stands.
            let mut order: Vec<String> = pairs.iter().map(|(c, _)| c.clone()).collect();
            if !order.contains(&code) {
                order.push(code.clone());
            }
            if let Some(pos) = self
                .settings
                .base_unsorted
                .iter()
                .position(|(c, _)| *c == code)
            {
                let pair = self.settings.base_unsorted.remove(pos);
                let mut cur = self.settings.base_mgmt.clone().unwrap_or_default();
                if !cur.iter().any(|(c, _)| *c == code) {
                    cur.push(pair);
                }
                self.settings.base_mgmt = Some(cur);
            }
            self.base_mgmt_save(order);
        }
    }

    /// 设置 → 外观与语言 → 内容语言管理 (language priority,
    /// user ruling 2026-12-02; preference split off by the
    /// language spec 2026-12-06 §二.2, line L1): the global
    /// content-language LIST — its members and names. The
    /// list's order is the old model's standing priority
    /// walk, nothing more: WHICH language is the global
    /// content-language preference is a separate
    /// single-value setting, badged on its row below and
    /// set by the row's 设为偏好 button (the very write
    /// the toolbar Swap performs) — it is NOT the head
    /// row, and setting it moves no row. The base-language
    /// order is likewise its own card （基准语言） over its
    /// own setting. Additions append at the end; rows drag
    /// to reorder; a language with content (pages marked
    /// with it, renditions in it, #105 bindings into it)
    /// cannot be deleted, an unused one can. #105's
    /// 新增语言 is the same list's other door.
    pub(crate) fn settings_lang_priority(&mut self, ui: &mut egui::Ui) {
        if self.settings.lang_mgmt.is_none() {
            self.lang_mgmt_reload_async();
        }
        let mut names = self.settings.lang_mgmt.clone().unwrap_or_default();
        let used = self.settings.lang_mgmt_used.clone();
        let pref_code = self.pref_lang();
        let mut drag = self.settings.lang_mgmt_drag;
        let mut add_name: Option<String> = None;
        let mut remove_idx: Option<usize> = None;
        let mut refuse_idx: Option<usize> = None;
        let mut pref_idx: Option<usize> = None;
        let mut drag_swap: Option<(usize, usize)> = None;
        let mut drag_ended = false;
        settings_card(ui, |ui| {
            section_title(
                ui,
                "内容语言管理",
                "清单是内容语言的成员与名称表。全局内容语言偏好是独立设置（行上标出，点「设为偏好」更改，工具栏切换语言写的也是它），与清单顺序无关；基准语言顺序在「基准语言」卡里单独管理。拖动排序，有内容的语言不能删除。",
            );
            let mut row_rects: Vec<egui::Rect> = Vec::new();
            for (idx, name) in names.iter().enumerate() {
                let in_use = used.contains(&lang_code_of(name));
                let frame = egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let handle = ui.add(
                                egui::Label::new(
                                    egui::RichText::new("≡")
                                        .size(13.0)
                                        .color(palette_color(TEXT_WEAK)),
                                )
                                .sense(egui::Sense::drag()),
                            );
                            if handle.drag_started() {
                                drag = Some(idx);
                            }
                            ui.label(
                                egui::RichText::new(name)
                                    .strong()
                                    .size(13.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            if lang_code_of(name) == pref_code {
                                badge(ui, tr("内容语言偏好"), BadgeTone::Ok);
                            }
                            if in_use {
                                badge(ui, tr("已有内容"), BadgeTone::Info);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(tr("删除")).clicked() {
                                        if in_use {
                                            refuse_idx = Some(idx);
                                        } else {
                                            remove_idx = Some(idx);
                                        }
                                    }
                                    if lang_code_of(name) != pref_code
                                        && ui.button(tr("设为偏好")).clicked()
                                    {
                                        pref_idx = Some(idx);
                                    }
                                },
                            );
                        });
                    });
                row_rects.push(frame.response.rect);
                ui.add_space(4.0);
            }
            // Drag reorder: while a row is held, crossing
            // another row's band moves the held entry there;
            // the write lands when the drag ends.
            if let Some(d) = drag {
                if ui.input(|i| i.pointer.primary_down()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        for (j, r) in row_rects.iter().enumerate() {
                            if j != d && pos.y >= r.min.y && pos.y <= r.max.y {
                                drag_swap = Some((d, j));
                            }
                        }
                    }
                } else {
                    drag_ended = true;
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [220.0, 28.0],
                    egui::TextEdit::singleline(&mut self.settings.lang_mgmt_input)
                        .hint_text(tr("输入语言名称，如：越南语")),
                );
                if ui.button(tr("添加到清单")).clicked() {
                    add_name = Some(self.settings.lang_mgmt_input.trim().to_string());
                }
            });
        });
        self.settings.lang_mgmt_drag = drag;
        if let Some((from, to)) = drag_swap {
            if from < names.len() && to < names.len() {
                let n = names.remove(from);
                names.insert(to, n);
                self.settings.lang_mgmt = Some(names.clone());
                self.settings.lang_mgmt_drag = Some(to);
                self.settings.lang_mgmt_dirty = true;
            }
        }
        if drag_ended {
            self.settings.lang_mgmt_drag = None;
            if self.settings.lang_mgmt_dirty {
                self.settings.lang_mgmt_dirty = false;
                self.lang_mgmt_save(names.clone());
            }
        }
        if let Some(idx) = refuse_idx {
            self.say(craft_i18n::fmt(
                tr("「{name}」已有内容，不能删除"),
                &[("name", &names.get(idx).cloned().unwrap_or_default())],
            ));
        }
        if let Some(idx) = remove_idx {
            if idx < names.len() {
                let removed = names.remove(idx);
                self.lang_mgmt_save(names.clone());
                self.say(craft_i18n::fmt(tr("已从清单移除「{name}」"), &[("name", &removed)]));
            }
        }
        if let Some(idx) = pref_idx {
            // 设为偏好 writes the preference ONLY (line
            // L1): the row does not move and the list is
            // not saved — the two acts the old 设为主要
            // fused (set the preference / reorder the list)
            // are separate now, and reordering stays the
            // drag's own act above.
            if idx < names.len() {
                let code = lang_code_of(&names[idx]);
                if self.set_content_language_preference(&code) {
                    self.say(tr("已设为内容语言偏好"));
                } else {
                    self.say(tr("设置内容语言偏好失败"));
                }
            }
        }
        if let Some(nm) = add_name {
            if nm.is_empty() {
                self.say(tr("先输入要添加的语言名称"));
            } else if names
                .iter()
                .any(|x| x == &nm || lang_code_of(x) == lang_code_of(&nm))
            {
                self.say(craft_i18n::fmt(tr("「{name}」已在清单中"), &[("name", &nm)]));
            } else {
                names.push(nm.clone());
                self.settings.lang_mgmt_input.clear();
                self.lang_mgmt_save(names);
                self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &nm)]));
            }
        }
    }

    pub(crate) fn settings_languages(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        // V3 (server-dependence audit 2026-12-04): with no
        // session attached, the list on this card is the
        // local library's own copy and the local user is
        // its owner — the card is fully editable then, and
        // its save is answered locally (see the save's tail
        // below), not held behind the super-admin notice
        // that speaks for the organization server's copy.
        let can_edit = is_super || self.token.is_none();
        let mut langs = parse_languages_list(&self.settings.languages_text);
        let mut save_langs = false;

        settings_card(ui, |ui| {
            section_title(
                ui,
                "内容语言清单",
                "模块逐页绑定与整页语言切换的可选目标语言均取自这里；移除语言的既有绑定记录保留，恢复后重新可见。",
            );
            if !can_edit {
                readonly_admin_notice(ui);
            }
            let mut remove_idx: Option<usize> = None;
            for (idx, lang) in langs.iter().enumerate() {
                let is_zh = matches!(lang.as_str(), "中文" | "简体中文" | "zh");
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(lang)
                                    .strong()
                                    .size(13.0)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(if is_zh {
                                    "原文语言 · 逐页绑定的出发点"
                                } else {
                                    "已启用 · 块内绑定与整页切换可选"
                                })
                                .size(11.5)
                                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                                .color(palette_color(TEXT_WEAK)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_zh {
                                        badge(ui, "原文", BadgeTone::Ok);
                                    } else {
                                        if can_edit && ui.button(tr("移除")).clicked() {
                                            remove_idx = Some(idx);
                                        }
                                        badge(ui, "已启用", BadgeTone::Info);
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
            if let Some(idx) = remove_idx {
                let removed = langs.remove(idx);
                self.settings.languages_text = langs.join(", ");
                save_langs = true;
                self.say(craft_i18n::fmt(tr("已从清单移除「{name}」"), &[("name", &removed)]));
            }

            if can_edit {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [220.0, 28.0],
                        egui::TextEdit::singleline(&mut self.settings.lang_input)
                            .hint_text(tr("输入语言名称，如：越南语")),
                    );
                    if btn_primary(ui, tr("添加到清单")).clicked() {
                        let nm = self.settings.lang_input.trim().to_string();
                        if nm.is_empty() {
                            self.say(tr("先输入要添加的语言名称"));
                        } else if langs.iter().any(|x| x == &nm) {
                            self.say(craft_i18n::fmt(tr("「{name}」已在清单中"), &[("name", &nm)]));
                        } else {
                            langs.push(nm.clone());
                            self.settings.languages_text = langs.join(", ");
                            self.settings.lang_input.clear();
                            save_langs = true;
                            self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &nm)]));
                        }
                    }
                });
                let presets: Vec<&str> = ["英语", "日语", "法语", "德语", "韩语", "西班牙语", "葡萄牙语", "俄语", "阿拉伯语"]
                    .into_iter()
                    .filter(|p| !langs.iter().any(|x| x == p))
                    .collect();
                if !presets.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for p in presets {
                            if ui.button(format!("＋ {p}")).clicked() {
                                langs.push(p.to_string());
                                self.settings.languages_text = langs.join(", ");
                                save_langs = true;
                                self.say(craft_i18n::fmt(tr("已加入「{name}」"), &[("name", &p.to_string())]));
                            }
                        }
                    });
                }
            }
        });

        if save_langs {
            if self.token.is_none() {
                // No session: the local dispatcher's own
                // languages route answers the write (V3) —
                // the same work-any channel the language
                // manager's save takes on this side of the
                // door, with no online gate to refuse it.
                self.org_write_submit(
                    OrgChannel::WorkAny,
                    "PUT",
                    "/v1/settings/languages".to_string(),
                    Some(json!({ "languages": langs })),
                    OrgWriteCtx::new("settings:languages")
                        .refresh(OrgRefresh::All)
                        .mergeable(),
                );
            } else if self.require_org_online("保存内容语言") {
                self.org_write_submit(
                    OrgChannel::Rest,
                    "PUT",
                    "/v1/settings/languages".to_string(),
                    Some(json!({ "languages": langs })),
                    OrgWriteCtx::new("settings:languages")
                        .refresh(OrgRefresh::All)
                        .mergeable(),
                );
            }
        }
    }

    pub(crate) fn settings_ai(&mut self, ui: &mut egui::Ui) {
        // AI-translation localization (user ruling
        // 2026-12-04, 甲案）: this section carries TWO
        // configurations. The LOCAL card — this machine's
        // own provider + key + glossary, held by the local
        // library and used by the client's in-process
        // translation — renders in every context, signed
        // out included. The ORGANIZATION card — the server's
        // hosted configuration, kept as the optional path
        // for server-held objects — renders only while a
        // session stands, with its standing super gate.
        if !self.settings.loc_ai_loaded {
            self.settings.loc_ai_loaded = true;
            self.settings.loc_ai_snap = Some((
                self.settings.loc_ai_provider.clone(),
                self.settings.loc_ai_endpoint.clone(),
                self.settings.loc_ai_model.clone(),
                self.settings.loc_ai_has_key,
                self.settings.loc_glossary_text.clone(),
            ));
            let _ = self.remote_submit_work_get(
                RemoteKind::SettingsAiLocal,
                "settings",
                "/v1/settings/ai".to_string(),
            );
            let _ = self.remote_submit_work_get(
                RemoteKind::SettingsGlossaryLocal,
                "settings",
                "/v1/settings/glossary".to_string(),
            );
        }
        if self.token.is_some() && !self.settings.ai_loaded {
            self.settings.ai_loaded = true;
            // Async P1-B: both first reads ride the TM; the
            // fill-ins apply through the pre-submit snapshot,
            // so an edit made while a read was in flight is
            // never overwritten by it.
            self.settings.ai_snap = Some((
                self.settings.ai_provider.clone(),
                self.settings.ai_endpoint.clone(),
                self.settings.ai_model.clone(),
                self.settings.ai_has_key,
                self.settings.glossary_text.clone(),
            ));
            if self.role() == "super" {
                let _ = self.remote_submit_get(
                    RemoteKind::SettingsAi,
                    "settings",
                    "/v1/settings/ai".to_string(),
                );
            }
            let _ = self.remote_submit_get(
                RemoteKind::SettingsGlossary,
                "settings",
                "/v1/settings/glossary".to_string(),
            );
        }

        self.settings_ai_local(ui);
        ui.add_space(12.0);
        self.settings_glossary_local(ui);
        if self.token.is_some() {
            ui.add_space(12.0);
            self.settings_ai_org(ui);
            ui.add_space(12.0);
            self.settings_glossary_org(ui);
        }
    }

    /// The LOCAL AI card: provider / endpoint / model / key
    /// for translations THIS client runs itself. The badge
    /// is a local, self-contained judgment over the card's
    /// own fields (the organization card's /v1/ai/status
    /// signal describes the server, never this machine).
    /// The save rides the work channel into the local
    /// dispatcher's settings/ai arm — no online gate: with
    /// no local library open there is nowhere lawful for a
    /// local key to land, and the save is refused in local
    /// words, exactly as the language manager's save is.
    fn settings_ai_local(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(
                ui,
                "本地 AI 翻译",
                "本机翻译用的服务配置：填入你自己的密钥后，客户端直接在本机执行翻译，不经过组织服务器。译文一律先生成草稿待人工校对。",
            );
            let prov = self.settings.loc_ai_provider.clone();
            let configured = prov == "openai-compat"
                && !self.settings.loc_ai_endpoint.trim().is_empty()
                && !self.settings.loc_ai_model.trim().is_empty()
                && self.settings.loc_ai_has_key;
            ui.horizontal(|ui| {
                badge(
                    ui,
                    if configured {
                        tr("本地服务已配置就绪")
                    } else if prov.is_empty() || prov == "stub" {
                        tr("当前使用本地占位 (stub)")
                    } else {
                        tr("本地配置未完整")
                    },
                    if configured {
                        BadgeTone::Ok
                    } else {
                        BadgeTone::Warn
                    },
                );
                ui.label(
                    egui::RichText::new(if self.settings.loc_ai_model.is_empty() {
                        craft_i18n::fmt(
                            tr("提供方：{provider}"),
                            &[(
                                "provider",
                                &if prov.is_empty() {
                                    "stub".to_string()
                                } else {
                                    prov.clone()
                                },
                            )],
                        )
                    } else {
                        craft_i18n::fmt(
                            tr("提供方：{provider} · 模型：{model}"),
                            &[("provider", &prov), ("model", &self.settings.loc_ai_model)],
                        )
                    })
                    .size(12.0)
                    .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(TEXT_WEAK)),
                );
            });
            ui.add_space(10.0);
            egui::Grid::new("loc_ai_grid")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(tr("提供方"));
                    egui::ComboBox::from_id_salt("loc_ai_provider")
                        .selected_text(if self.settings.loc_ai_provider.is_empty() {
                            "stub".to_string()
                        } else {
                            self.settings.loc_ai_provider.clone()
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings.loc_ai_provider,
                                "stub".into(),
                                tr("stub（本地占位）"),
                            );
                            ui.selectable_value(
                                &mut self.settings.loc_ai_provider,
                                "openai-compat".into(),
                                tr("OpenAI 兼容接口"),
                            );
                        });
                    ui.end_row();
                    ui.label(tr("接口地址"));
                    ui.add_sized(
                        [340.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.loc_ai_endpoint)
                            .hint_text("https://api.openai.com"),
                    );
                    ui.end_row();
                    ui.label(tr("模型"));
                    ui.add_sized(
                        [340.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.loc_ai_model)
                            .hint_text(tr("例如：gpt-4o-mini")),
                    );
                    ui.end_row();
                    ui.label(tr("API 密钥"));
                    ui.add_sized(
                        [340.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.loc_ai_key).password(true),
                    );
                    ui.end_row();
                });
            ui.label(
                egui::RichText::new(if self.settings.loc_ai_has_key {
                    tr("密钥：已设置（留空保存则不更换）")
                } else {
                    tr("密钥：未设置")
                })
                .small()
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(8.0);
            if btn_primary(ui, tr("保存本地 AI 设置")).clicked() {
                if self.local.is_none() {
                    // The architecture wall in its own words
                    // (the language manager's save carries the
                    // same verdict): a local configuration with
                    // no local library open has nowhere to land
                    // and must never fall through to the server.
                    self.msg = tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string();
                } else {
                    let mut body = json!({
                        "provider": if self.settings.loc_ai_provider.is_empty() {
                            "stub".to_string()
                        } else {
                            self.settings.loc_ai_provider.clone()
                        },
                        "endpoint": self.settings.loc_ai_endpoint,
                        "model": self.settings.loc_ai_model,
                    });
                    if !self.settings.loc_ai_key.is_empty() {
                        body["api_key"] = json!(self.settings.loc_ai_key);
                    }
                    let key_sent = !self.settings.loc_ai_key.is_empty();
                    let key_snap = self.settings.loc_ai_key.clone();
                    let mut ai_ctx = OrgWriteCtx::new("settings:ai-local")
                        .say(tr("本地 AI 设置已保存"))
                        .shape(OrgShape::AiLocalSave { key_sent });
                    if key_sent {
                        ai_ctx = ai_ctx.clear(OrgField::AiKeyLocal, key_snap);
                    }
                    self.org_write_submit(
                        OrgChannel::WorkAny,
                        "PUT",
                        "/v1/settings/ai".to_string(),
                        Some(body),
                        ai_ctx,
                    );
                }
            }
        });
    }

    /// The LOCAL glossary card: this machine's own copy of
    /// the term base, enforced by local translations.
    fn settings_glossary_local(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            let pair_count = self
                .settings
                .loc_glossary_text
                .lines()
                .filter(|l| l.contains('='))
                .count();
            section_title(
                ui,
                &craft_i18n::fmt(
                    tr("本地术语库（共 {count} 条）"),
                    &[("count", &pair_count.to_string())],
                ),
                "每行一条：源词=译词；若希望专有名词不译，可写成「源词=源词」。本机翻译时强制校验参照。",
            );
            ui.horizontal(|ui| {
                ui.add_sized(
                    [150.0, 26.0],
                    egui::TextEdit::singleline(&mut self.settings.loc_glossary_src)
                        .hint_text(tr("源词（如：启幕）")),
                );
                ui.label("=");
                ui.add_sized(
                    [150.0, 26.0],
                    egui::TextEdit::singleline(&mut self.settings.loc_glossary_dst)
                        .hint_text(tr("译词（如：Qimu）")),
                );
                if btn_default_enabled(
                    ui,
                    !self.settings.loc_glossary_src.trim().is_empty()
                        && !self.settings.loc_glossary_dst.trim().is_empty(),
                    tr("＋ 加入术语表"),
                )
                .clicked()
                {
                    let line = format!(
                        "{}={}",
                        self.settings.loc_glossary_src.trim(),
                        self.settings.loc_glossary_dst.trim()
                    );
                    if !self.settings.loc_glossary_text.is_empty()
                        && !self.settings.loc_glossary_text.ends_with('\n')
                    {
                        self.settings.loc_glossary_text.push('\n');
                    }
                    self.settings.loc_glossary_text.push_str(&line);
                    self.settings.loc_glossary_src.clear();
                    self.settings.loc_glossary_dst.clear();
                }
            });
            ui.add_space(8.0);
            ui.add_sized(
                [480.0, 140.0],
                egui::TextEdit::multiline(&mut self.settings.loc_glossary_text),
            );
            ui.add_space(8.0);
            if btn_primary(ui, tr("保存本地术语表")).clicked() {
                if self.local.is_none() {
                    self.msg = tr("本地库未打开，本次操作已拦下，不会写入服务器").to_string();
                } else {
                    let pairs: Vec<Value> = self
                        .settings
                        .loc_glossary_text
                        .lines()
                        .filter_map(|l| {
                            let (a, b) = l.split_once('=')?;
                            let a = a.trim();
                            let b = b.trim();
                            if a.is_empty() || b.is_empty() {
                                return None;
                            }
                            Some(json!({ "src": a, "dst": b }))
                        })
                        .collect();
                    self.org_write_submit(
                        OrgChannel::WorkAny,
                        "PUT",
                        "/v1/settings/glossary".to_string(),
                        Some(json!({ "pairs": pairs })),
                        OrgWriteCtx::new("settings:glossary-local").say(tr("本地术语表已保存")),
                    );
                }
            }
        });
    }

    /// The ORGANIZATION AI card (the standing server-hosted
    /// configuration, kept as the optional path for
    /// server-held objects under 甲案）: unchanged seats —
    /// the /v1/ai/status badge, the super-only form, the
    /// REST save behind the online gate.
    fn settings_ai_org(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        settings_card(ui, |ui| {
            section_title(
                ui,
                "组织 AI 翻译服务（服务器）",
                "组织服务器代调的配置：服务器持有的对象走这条路翻译。本机对象的翻译用上面的本地配置。译文一律先生成草稿待人工校对，不会自动发布或覆盖现有绑定。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            if let Some(st) = &self.ai_status {
                let prov = s(st, "provider");
                let configured = st.get("configured").and_then(|v| v.as_bool()) == Some(true);
                let model = s(st, "model");
                ui.horizontal(|ui| {
                    badge(
                        ui,
                        if configured {
                            "服务已配置就绪"
                        } else {
                            "当前使用本地占位 (stub)"
                        },
                        if configured {
                            BadgeTone::Ok
                        } else {
                            BadgeTone::Warn
                        },
                    );
                    ui.label(
                        egui::RichText::new(if model.is_empty() {
                            format!("提供方：{prov}")
                        } else {
                            format!("提供方：{prov} · 模型：{model}")
                        })
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                    );
                    if ui.button(tr("刷新状态")).clicked() {
                        // Async P1-B: the status read rides
                        // the TM; the fill-in sets the status
                        // and says so, as synchronously (a
                        // failure stays silent).
                        let _ = self.remote_submit_get(
                            RemoteKind::SettingsAiStatus,
                            "settings",
                            "/v1/ai/status".to_string(),
                        );
                    }
                });
                ui.add_space(10.0);
            }

            if is_super {
                egui::Grid::new("ai_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label("提供方");
                        egui::ComboBox::from_id_salt("ai_provider")
                            .selected_text(self.settings.ai_provider.clone())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.settings.ai_provider,
                                    "stub".into(),
                                    "stub（本地占位）",
                                );
                                ui.selectable_value(
                                    &mut self.settings.ai_provider,
                                    "openai-compat".into(),
                                    "OpenAI 兼容接口",
                                );
                            });
                        ui.end_row();
                        ui.label("接口地址");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_endpoint)
                                .hint_text("https://api.openai.com"),
                        );
                        ui.end_row();
                        ui.label("模型");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_model)
                                .hint_text("例如：gpt-4o-mini"),
                        );
                        ui.end_row();
                        ui.label("API 密钥");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut self.settings.ai_key).password(true),
                        );
                        ui.end_row();
                    });
                ui.label(
                    egui::RichText::new(if self.settings.ai_has_key {
                        "密钥：已设置（留空保存则不更换）"
                    } else {
                        "密钥：未设置"
                    })
                    .small()
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(8.0);
                if btn_primary(ui, tr("保存 AI 设置")).clicked()
                    && self.require_org_online("保存 AI 设置")
                {
                    let mut body = json!({
                        "provider": self.settings.ai_provider,
                        "endpoint": self.settings.ai_endpoint,
                        "model": self.settings.ai_model,
                    });
                    if !self.settings.ai_key.is_empty() {
                        body["api_key"] = json!(self.settings.ai_key);
                    }
                    let key_sent = !self.settings.ai_key.is_empty();
                    let key_snap = self.settings.ai_key.clone();
                    let mut ai_ctx = OrgWriteCtx::new("settings:ai")
                        .say("AI 设置已保存")
                        .shape(OrgShape::AiSave { key_sent });
                    if key_sent {
                        ai_ctx = ai_ctx.clear(OrgField::AiKey, key_snap);
                    }
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/settings/ai".to_string(),
                        Some(body),
                        ai_ctx,
                    );
                }
            }
        });
    }

    /// The ORGANIZATION glossary card (the standing
    /// server-held term base, super-edited, REST-saved).
    fn settings_glossary_org(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        settings_card(ui, |ui| {
            let pair_count = self
                .settings
                .glossary_text
                .lines()
                .filter(|l| l.contains('='))
                .count();
            section_title(
                ui,
                &format!("公司术语库（共 {pair_count} 条）"),
                "每行一条：源词=译词；若希望专有名词不译，可写成「源词=源词」。翻译时强制校验参照。",
            );
            if is_super {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [150.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.glossary_src)
                            .hint_text("源词（如：启幕）"),
                    );
                    ui.label("=");
                    ui.add_sized(
                        [150.0, 26.0],
                        egui::TextEdit::singleline(&mut self.settings.glossary_dst)
                            .hint_text("译词（如：Qimu）"),
                    );
                    if btn_default_enabled(
                        ui,
                        !self.settings.glossary_src.trim().is_empty()
                            && !self.settings.glossary_dst.trim().is_empty(),
                        tr("＋ 加入术语表"),
                    )
                    .clicked()
                    {
                        let line = format!(
                            "{}={}",
                            self.settings.glossary_src.trim(),
                            self.settings.glossary_dst.trim()
                        );
                        if !self.settings.glossary_text.is_empty()
                            && !self.settings.glossary_text.ends_with('\n')
                        {
                            self.settings.glossary_text.push('\n');
                        }
                        self.settings.glossary_text.push_str(&line);
                        self.settings.glossary_src.clear();
                        self.settings.glossary_dst.clear();
                    }
                });
                ui.add_space(8.0);
                ui.add_sized(
                    [480.0, 140.0],
                    egui::TextEdit::multiline(&mut self.settings.glossary_text),
                );
                ui.add_space(8.0);
                if btn_primary(ui, tr("保存术语表")).clicked()
                    && self.require_org_online("保存术语表")
                {
                    let pairs: Vec<Value> = self
                        .settings
                        .glossary_text
                        .lines()
                        .filter_map(|l| {
                            let (a, b) = l.split_once('=')?;
                            let a = a.trim();
                            let b = b.trim();
                            if a.is_empty() || b.is_empty() {
                                return None;
                            }
                            Some(json!({ "src": a, "dst": b }))
                        })
                        .collect();
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/settings/glossary".to_string(),
                        Some(json!({ "pairs": pairs })),
                        OrgWriteCtx::new("settings:glossary").say("术语表已保存").mergeable(),
                    );
                }
            } else {
                ui.add_enabled(
                    false,
                    egui::TextEdit::multiline(&mut self.settings.glossary_text)
                        .desired_width(480.0)
                        .desired_rows(6),
                );
            }
        });
    }
}
