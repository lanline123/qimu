//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// The history face (#20.1.1 历史版本）, rebuilt on the
    /// original HTML prototype's version band （版本带 ·
    /// 发布版本（tag)): a grid of version cards — big version
    /// chip, state badge, one big thumbnail (the snapshot's
    /// first entry's cover page, user ruling 2026-12-12),
    /// and a caption block — each card opening that
    /// commit's read-only snapshot wall under the prototype's
    /// amber old-page banner. Canonical commits carry no
    /// release tag, so the card's big chip is the commit's
    /// short id and the newest commit wears 当前提交 where
    /// the prototype's newest tag wears 当前发布版. The
    /// two-commit comparison pick (line YV) and 发布此提交到
    /// 钉板 are canonical capabilities the prototype face
    /// does not carry; their seats stay — the pick toggle on
    /// each card's head row, the publish button in the
    /// snapshot banner where the prototype puts 导出当时整稿
    /// (no canonical export-this-commit seat exists). The
    /// snapshot read resolves through the same chain as the
    /// working face (ruling 2026-12-06 00:16 — a trashed
    /// fixed target lands on the latest formal here too, so
    /// published content can drift with deletions). No back
    /// link in the banner: the fold back to the list is the
    /// bottom bar's back button (back convergence, user
    /// ruling 2026-12-06 17:50), where the prototype's
    /// banner carries 返回当前版.
    pub(super) fn canonical_history_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        let lang = self.pref_lang();
        let open = self.index.canonical_history.clone().unwrap_or_default();
        if open.is_empty() {
            let Some(commits) = self.canonical_detail_rows(
                ui,
                &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                "commits", "历史版本读取失败",
            ) else { return };
            // The two-commit comparison's pick bar (line
            // YV): each card below carries a pick toggle;
            // with two commits picked, this bar opens the
            // diff.
            let picks = self.index.canonical_compare_picks.clone();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("勾选两个提交，对比它们的条目差异")
                        .color(palette_color(TEXT_WEAK)),
                );
                if picks.len() == 2 && btn_default(ui, "开始对比").clicked() {
                    actions.push(CanonicalAction::OpenCompare);
                }
            });
            ui.add_space(6.0);
            if commits.is_empty() {
                empty_note(ui, "这个分支还没有提交。");
                return;
            }
            // Each card's snapshot facts (entry count and
            // the cover version — the snapshot's first
            // entry as resolved for the presentation
            // language, the wall card's cover derivation)
            // are read ahead of the render, like the
            // snapshot wall's rows.
            let mut cards: Vec<(String, String, String, usize, String)> = Vec::new();
            for commit in &commits {
                let commit_id = s(commit, "id");
                let mut path =
                    format!("/v1/module-indexes/{index_id}/commits/{commit_id}");
                if !lang.is_empty() {
                    path.push_str(&format!("?language={lang}"));
                }
                let entries = self
                    .call_work("GET", &path, None)
                    .ok()
                    .and_then(|v| v.get("entries").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                let cover = entries
                    .first()
                    .map(|entry| s(entry, "version_id"))
                    .unwrap_or_default();
                cards.push((
                    commit_id,
                    s(commit, "message"),
                    fmt_time(i(commit, "created_ms")),
                    entries.len(),
                    cover,
                ));
            }
            let body_w = ui.available_width() - 10.0;
            egui::ScrollArea::vertical()
                .id_salt("canonical-commit-list")
                // The detail faces' right reserve (line YD,
                // the original history view's own form).
                .content_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    // Pin the content to the width measured
                    // outside (the #30 wrap discipline);
                    // the band cards grid at the prototype
                    // vh-card's 248-300px measure (280
                    // minimum, the walls' shared count).
                    ui.set_max_width(body_w);
                    let prev_spacing = ui.spacing().item_spacing;
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    let (columns, card_w) = showroom_columns_for_width(body_w, 280.0);
                    for (row_no, row) in cards.chunks(columns).enumerate() {
                        ui.horizontal_top(|ui| {
                            for (col_no, (commit_id, message, time, entry_count, cover)) in
                                row.iter().enumerate()
                            {
                                let is_current = row_no == 0 && col_no == 0;
                                let pick_no =
                                    picks.iter().position(|pick| pick == commit_id);
                                let mut blocked_rects: Vec<egui::Rect> = Vec::new();
                                let frame_resp = card_frame()
                                    .inner_margin(egui::Margin {
                                        left: 10,
                                        right: 10,
                                        top: 10,
                                        bottom: 10,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 20.0);
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                // The prototype's
                                                // vh-bigver chip.
                                                if is_current {
                                                    chip(
                                                        ui,
                                                        &commit_id
                                                            [..commit_id.len().min(8)],
                                                        palette_color(ACCENT_DEEP),
                                                        CHIP_BLUE_BG,
                                                    );
                                                    chip(
                                                        ui,
                                                        tr("当前提交"),
                                                        palette_color(CHIP_GREEN_FG),
                                                        CHIP_GREEN_BG,
                                                    );
                                                } else {
                                                    chip(
                                                        ui,
                                                        &commit_id
                                                            [..commit_id.len().min(8)],
                                                        palette_color(CHIP_GRAY_FG),
                                                        CHIP_GRAY_BG,
                                                    );
                                                    chip(
                                                        ui,
                                                        tr("历史版本 · 只读"),
                                                        palette_color(CHIP_GRAY_FG),
                                                        CHIP_GRAY_BG,
                                                    );
                                                }
                                                let pick_label = match pick_no {
                                                    Some(no) => format!("已选 {}", no + 1),
                                                    None => "＋对比".to_string(),
                                                };
                                                let pick_resp = ui.small_button(pick_label);
                                                blocked_rects.push(pick_resp.rect);
                                                if pick_resp.clicked() {
                                                    actions.push(
                                                        CanonicalAction::ToggleComparePick(
                                                            commit_id.clone(),
                                                        ),
                                                    );
                                                }
                                            });
                                            // One big thumbnail:
                                            // the snapshot's first
                                            // entry's cover page
                                            // at the card's full
                                            // inner width (user
                                            // ruling 2026-12-12,
                                            // replacing the
                                            // prototype's three
                                            // entry minis). An
                                            // empty snapshot
                                            // keeps the same
                                            // 16:9 seat as a
                                            // placeholder ground
                                            // naming itself; a
                                            // cover not yet
                                            // rendered paints
                                            // thumb_response's
                                            // ground until the
                                            // texture lands.
                                            ui.add_space(9.0);
                                            if cover.is_empty() {
                                                let w = card_w - 20.0;
                                                let (rect, _) = ui
                                                    .allocate_exact_size(
                                                        egui::vec2(w, w * 9.0 / 16.0),
                                                        egui::Sense::hover(),
                                                    );
                                                let painter = ui.painter();
                                                painter.rect_filled(
                                                    rect,
                                                    6.0,
                                                    palette_color(HOVER_BG),
                                                );
                                                let font = egui::TextStyle::Body
                                                    .resolve(ui.style());
                                                let g = painter.layout_no_wrap(
                                                    "（无条目）".to_string(),
                                                    font,
                                                    palette_color(TEXT_WEAK),
                                                );
                                                painter.galley(
                                                    egui::pos2(
                                                        rect.center().x
                                                            - g.size().x / 2.0,
                                                        rect.center().y
                                                            - g.size().y / 2.0,
                                                    ),
                                                    g,
                                                    palette_color(TEXT_WEAK),
                                                );
                                            } else {
                                                let _ = self.thumb_response(
                                                    ui,
                                                    cover,
                                                    0,
                                                    card_w - 20.0,
                                                    false,
                                                );
                                            }
                                            // The prototype's
                                            // vh-caption block.
                                            ui.add_space(8.0);
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "提交说明：{message}\n提交时间：{time} · 快照：{entry_count} 条目\n点开看当时整页图墙 →"
                                                ))
                                                .size(11.5)
                                                .color(palette_color(TEXT_WEAK)),
                                            );
                                        });
                                    });
                                // The whole card opens the
                                // snapshot, as on the
                                // prototype's band; a click
                                // on the pick toggle belongs
                                // to that seat (the walls'
                                // blocked-rect discipline).
                                let interact_pos = ui.input(|i| i.pointer.interact_pos());
                                let over_child = interact_pos.is_some_and(|p| {
                                    blocked_rects.iter().any(|rect| rect.contains(p))
                                });
                                if !over_child {
                                    let resp = ui.interact(
                                        frame_resp.response.rect,
                                        ui.id().with(("canon_history_card", commit_id)),
                                        egui::Sense::click(),
                                    );
                                    if resp.clicked() {
                                        actions.push(CanonicalAction::OpenHistory(
                                            commit_id.clone(),
                                        ));
                                    }
                                    if resp.hovered() {
                                        ui.painter().rect_stroke(
                                            frame_resp.response.rect,
                                            6.0,
                                            egui::Stroke::new(
                                                1.0,
                                                palette_color(ACCENT),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                }
                            }
                        });
                    }
                    ui.spacing_mut().item_spacing = prev_spacing;
                });
            return;
        }
        let mut path = format!("/v1/module-indexes/{index_id}/commits/{open}");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let Some(entries) = self.canonical_detail_rows(
            ui, &path, "entries", "历史条目读取失败",
        ) else {
            // No in-face return button (audit B7): the bottom
            // bar's rightmost return is the only page return.
            return;
        };
        let mut rows: Vec<(String, String, String, bool, usize)> = Vec::new();
        for entry in &entries {
            let module_id = canonical_entry_module_id(entry);
            let name = module_names.get(&module_id).cloned().unwrap_or(module_id);
            let version_id = s(entry, "version_id");
            let number = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let entry_lang = {
                let l = s(entry, "language");
                if l.is_empty() {
                    lang.clone()
                } else {
                    l
                }
            };
            let page_count = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}/pages?language={entry_lang}"),
                    None,
                )
                .ok()
                .and_then(|p| {
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map(|list| list.len())
                })
                .unwrap_or(0);
            rows.push((
                name,
                version_id,
                number,
                entry_policy_is_latest(&s(entry, "policy_json")),
                page_count,
            ));
        }
        let total_pages: usize = rows.iter().map(|row| row.4).sum();
        // The prototype's old-page banner: amber strip
        // naming the version and its snapshot size, the
        // action button at its right end.
        egui::Frame::new()
            .fill(CHIP_ORANGE_BG)
            .stroke(egui::Stroke::new(1.0, palette_color(CHIP_ORANGE_FG)))
            .corner_radius(6.0)
            .inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 11,
                bottom: 11,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.label(
                        egui::RichText::new(format!(
                            "历史版本 {} · 只读",
                            &open[..open.len().min(8)]
                        ))
                        .strong()
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "按该提交的条目快照呈现 · 共 {} 条目 / {} 页",
                            rows.len(),
                            total_pages
                        ))
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            // Same strategy choice as the pin
                            // board (audit B4): publishing from
                            // history must not silently keep or
                            // reset the standing strategy.
                            // Default tier is 始终最新 (ruling
                            // 2026-12-20).
                            ui.add_enabled_ui(!rows.is_empty(), |ui| {
                                ui.menu_button("发布此提交到钉板", |ui| {
                                    for (key, title) in [
                                        ("latest", "始终最新（默认）· 保留条目的版本锁定"),
                                        ("reviewed", "跟随审核版 · 按已发布版本展示"),
                                        ("frozen", "完全冻结 · 保留发布时的快照"),
                                    ] {
                                        if ui.button(title).clicked() {
                                            actions.push(CanonicalAction::PublishPinsWithStrategy {
                                                commit_id: open.clone(),
                                                strategy: key.to_owned(),
                                            });
                                            ui.close();
                                        }
                                    }
                                });
                            });
                        },
                    );
                });
            });
        ui.add_space(14.0);
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt("canonical-history-entries")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                for (pos, (name, version_id, number, is_latest, page_count)) in
                    rows.iter().enumerate()
                {
                    self.canonical_entry_card_readonly(
                        ui,
                        pos,
                        name,
                        version_id,
                        number,
                        *is_latest,
                        *page_count,
                        &s(&entries[pos], "entry_json"),
                        None,
                        card_inner_width,
                    );
                    ui.add_space(8.0);
                }
            });
    }

    /// The history face's two-commit comparison (line YV):
    /// the picked pair's stored entry sets, diffed in the
    /// core and presented read-only in four groups — added,
    /// removed, slot-changed, order-changed. Nothing here
    /// writes; closing returns to the commit list.
    pub(super) fn canonical_compare_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some((from_id, to_id)) = self.index.canonical_compare.clone() else {
            return;
        };
        let graph = self.canonical_commit_graph_cached(ui, index_id, false);
        let commits = graph
            .as_ref()
            .as_ref()
            .ok()
            .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let caption = |commit_id: &str| -> String {
            commits
                .iter()
                .find(|commit| s(commit, "id") == commit_id)
                .map(|commit| {
                    format!(
                        "{} · {} · {} · {}",
                        s(commit, "branch"),
                        s(commit, "message"),
                        &commit_id[..commit_id.len().min(8)],
                        fmt_time(
                            commit
                                .get("created_ms")
                                .and_then(Value::as_i64)
                                .unwrap_or_default(),
                        )
                    )
                })
                .unwrap_or_else(|| commit_id[..commit_id.len().min(8)].to_string())
        };
        ui.horizontal(|ui| {
            ui.label(panel_title_text("提交对比".to_string()));
            if btn_default(ui, "关闭对比").clicked() {
                actions.push(CanonicalAction::CloseCompare);
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!("较早：{}", caption(&from_id)))
                .color(palette_color(TEXT_WEAK)),
        );
        ui.label(
            egui::RichText::new(format!("较新：{}", caption(&to_id)))
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(10.0);
        let response = self.call_work(
            "GET",
            &format!("/v1/module-indexes/{index_id}/compare?from={from_id}&to={to_id}"),
            None,
        );
        let diff = response
            .as_ref()
            .ok()
            .and_then(|v| v.get("diff").cloned())
            .unwrap_or(Value::Null);
        // Every display line is computed ahead of the scroll
        // area, like the history snapshot wall's rows: module
        // names from the face's map, version numbers from the
        // version records, slot texts from the stored policy
        // modes the diff reports.
        let failed = diff.is_null();
        let mut sections: Vec<(String, Vec<String>)> = Vec::new();
        if !failed {
            let rows_of = |key: &str| -> Vec<Value> {
                diff.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
            };
            let added = rows_of("added");
            let removed = rows_of("removed");
            let slot_changes = rows_of("slot_changes");
            let moved = rows_of("moved");
            let orders = rows_of("page_order_changes");
            if added.is_empty() && removed.is_empty() && slot_changes.is_empty() && moved.is_empty() && orders.is_empty() {
                sections.push(("".to_string(), vec!["两个提交的条目完全一致。".to_string()]));
            } else {
                let number_of = |version_id: &str| -> String {
                    self.call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                        .ok()
                        .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                        .unwrap_or_default()
                };
                let slot_text = |latest: bool, version_id: &str| -> String {
                    if latest {
                        "保持最新".to_string()
                    } else {
                        let number = number_of(version_id);
                        if number.is_empty() {
                            "固定版本".to_string()
                        } else {
                            format!("固定 v{number}")
                        }
                    }
                };
                let name_of = |module_id: &str| -> String {
                    module_names
                        .get(module_id)
                        .cloned()
                        .unwrap_or_else(|| module_id.to_string())
                };
                let flag = |row: &Value, key: &str| -> bool {
                    row.get(key).and_then(Value::as_bool).unwrap_or(false)
                };
                let pos = |row: &Value, key: &str| -> i64 {
                    row.get(key).and_then(Value::as_i64).unwrap_or_default() + 1
                };
                if !added.is_empty() {
                    let lines = added
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · {} · 第 {} 位",
                                name_of(&s(row, "module_id")),
                                slot_text(flag(row, "latest"), &s(row, "version_id")),
                                pos(row, "position_to")
                            )
                        })
                        .collect();
                    sections.push((format!("新增条目（{}）", added.len()), lines));
                }
                if !removed.is_empty() {
                    let lines = removed
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · {} · 原第 {} 位",
                                name_of(&s(row, "module_id")),
                                slot_text(flag(row, "latest"), &s(row, "version_id")),
                                pos(row, "position_from")
                            )
                        })
                        .collect();
                    sections.push((format!("删除条目（{}）", removed.len()), lines));
                }
                if !slot_changes.is_empty() {
                    let lines = slot_changes
                        .iter()
                        .map(|row| {
                            let from_module = s(row, "from_module_id");
                            let to_module = s(row, "to_module_id");
                            let name = if from_module == to_module {
                                name_of(&to_module)
                            } else {
                                format!("{} → {}", name_of(&from_module), name_of(&to_module))
                            };
                            format!(
                                "{} · {} → {}",
                                name,
                                slot_text(flag(row, "from_latest"), &s(row, "from_version_id")),
                                slot_text(flag(row, "to_latest"), &s(row, "to_version_id"))
                            )
                        })
                        .collect();
                    sections.push((format!("版本槽变化（{}）", slot_changes.len()), lines));
                }
                if !orders.is_empty() {
                    let lines = orders.iter().map(|row| {
                        format!("第 {} 个条目 · {}", pos(row, "position_to"), name_of(&s(row, "module_id")))
                    }).collect();
                    sections.push((format!("模块内部页序变化（{}）", orders.len()), lines));
                }
                if !moved.is_empty() {
                    let lines = moved
                        .iter()
                        .map(|row| {
                            format!(
                                "{} · 第 {} 位 → 第 {} 位",
                                name_of(&s(row, "module_id")),
                                pos(row, "position_from"),
                                pos(row, "position_to")
                            )
                        })
                        .collect();
                    sections.push((format!("顺序变化（{}）", moved.len()), lines));
                }
            }
        }
        egui::ScrollArea::vertical()
            .id_salt("canonical-compare")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if failed {
                    empty_note(ui, "对比读取失败，请稍后重试。");
                    return;
                }
                for (header, lines) in &sections {
                    if !header.is_empty() {
                        ui.label(egui::RichText::new(header).strong());
                        ui.add_space(4.0);
                    }
                    for line in lines {
                        ui.label(line);
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                }
            });
    }

    /// The pin board (the published face): the frozen set beside
    /// its entries resolved through the unified chain, so drift
    /// after deletions/consumptions is visible, never hidden.
    pub(super) fn canonical_pins_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let lang = self.pref_lang();
        let mut path = format!("/v1/module-indexes/{index_id}/pins");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let pins = match self.call_work("GET", &path, None) {
            Ok(v) if v.get("pin_set").is_some() && v["entries"].is_array() => Some(v),
            Ok(_) => {
                index_notice(ui, "钉板读取失败", "未收到完整的钉板数据，请稍后重试。");
                return;
            }
            Err(e) => {
                index_notice(ui, "钉板读取失败", &e);
                return;
            }
        };
        let pin_set = pins
            .as_ref()
            .and_then(|p| p.get("pin_set").cloned())
            .unwrap_or(Value::Null);
        let entries = pins
            .as_ref()
            .and_then(|p| p.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let branch = self.index.canonical_branch.clone();
        let head = self.call_work(
            "GET",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}"),
            None,
        );
        let current = s(&pin_set, "commit_id");
        let strategy = pins.as_ref().map(|v| s(v, "publish_strategy")).unwrap_or_default();
        let strategy_label = canonical_strategy_label(&strategy);
        if pin_set.is_null() {
            index_notice(ui, "尚未发布到钉板", "选择当前分支的发布策略，或从历史版本中选择要发布的提交。");
        } else {
            ui.label(format!("钉板提交 {} · {} · {} 个条目",
                current.chars().take(8).collect::<String>(), strategy_label, entries.len()));
        }
        ui.horizontal_wrapped(|ui| {
            match &head {
                Ok(value) if value["entries"].as_array().is_some_and(|rows| !rows.is_empty())
                    && !s(&value["head"], "id").is_empty() => {
                    let commit = s(&value["head"], "id");
                    let label = if current.is_empty() { "发布当前分支" } else { "更新钉板" };
                    ui.menu_button(label, |ui| {
                        ui.label(format!("分支 {branch} · {}", commit.chars().take(8).collect::<String>()));
                        if !current.is_empty() {
                            ui.label("选择策略后将替换现有钉板。");
                        }
                        for (key, title) in [
                            ("latest", "始终最新（默认）· 保留条目的版本锁定"),
                            ("reviewed", "跟随审核版 · 按已发布版本展示"),
                            ("frozen", "完全冻结 · 保留发布时的快照"),
                        ] {
                            if ui.button(title).clicked() {
                                actions.push(CanonicalAction::PublishPinsWithStrategy {
                                    commit_id: commit.clone(),
                                    strategy: key.to_owned(),
                                });
                                ui.close();
                            }
                        }
                    });
                }
                Ok(_) => { ui.label("当前分支还没有可发布的内容。"); }
                Err(_) => { ui.label("当前分支读取失败，暂时无法发布。"); }
            }
            if btn_default(ui, "选择历史版本").clicked() {
                actions.push(CanonicalAction::OpenHistoryList);
            }
            if !current.is_empty() {
                ui.menu_button("清除钉板", |ui| {
                    ui.label("清除钉板及其冻结快照？索引条目和提交历史会保留。");
                    if btn_danger(ui, "确认清除").clicked() {
                        actions.push(CanonicalAction::ClearPins);
                        ui.close();
                    }
                });
            }
        });
        if pin_set.is_null() {
            return;
        }
        ui.add_space(10.0);
        let frozen = pin_set
            .get("pins")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // The frozen set's entries render as read-only
        // entry cards (line YD — the original snapshot
        // wall's form), resolved through the unified
        // chain; the drift against the frozen row rides
        // the card's note line, the snapshot card's own
        // disclosure seat, so drift is visible on the
        // card and never hidden in a text row.
        let mut rows: Vec<(String, String, String, bool, usize, Option<String>)> = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let module_id = canonical_entry_module_id(entry);
            let name = module_names.get(&module_id).cloned().unwrap_or(module_id);
            let version_id = s(entry, "version_id");
            let number = self
                .call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let entry_lang = {
                let l = s(entry, "language");
                if l.is_empty() {
                    lang.clone()
                } else {
                    l
                }
            };
            let page_count = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{version_id}/pages?language={entry_lang}"),
                    None,
                )
                .ok()
                .and_then(|p| {
                    p.get("pages")
                        .and_then(Value::as_array)
                        .map(|list| list.len())
                })
                .unwrap_or(0);
            let frozen_id = frozen
                .get(i)
                .map(|p| s(p, "version_id"))
                .unwrap_or_default();
            let note = if frozen_id == version_id {
                None
            } else {
                Some("当前展示的版本已不同于发布时的版本".to_string())
            };
            rows.push((
                name,
                version_id,
                number,
                entry_policy_is_latest(&s(entry, "policy_json")),
                page_count,
                note,
            ));
        }
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt("canonical-pin-entries")
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // Pin the content to the width measured
                // outside (the #30 wrap discipline).
                ui.set_max_width(body_w);
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                for (pos, (name, version_id, number, is_latest, page_count, note)) in
                    rows.iter().enumerate()
                {
                    self.canonical_entry_card_readonly(
                        ui,
                        pos,
                        name,
                        version_id,
                        number,
                        *is_latest,
                        *page_count,
                        &s(&entries[pos], "entry_json"),
                        note.as_deref(),
                        card_inner_width,
                    );
                    ui.add_space(8.0);
                }
            });
    }
}
