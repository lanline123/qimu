//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// History cards are tagged releases of the selected branch. Fetch
    /// their snapshots only after filtering the shared graph.
    pub(super) fn canonical_history_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        if self.index.viewing_pins() {
            self.canonical_pins_face(ui, index_id, module_names, actions);
            return;
        }
        let branch = self.index.canonical_branch.clone();
        let lang = self.pref_lang();
        let open = self.index.history().cloned().unwrap_or_default();
        let refresh_key = ui.scope_id().with(("history-pins", index_id));
        let refresh = ui.data_mut(|d| d.remove_temp::<bool>(refresh_key)).unwrap_or(false);
        let response = self.canonical_commit_graph_cached(ui, index_id, refresh);
        if open.is_empty() {
            // Publishing does not require a tag. Keep management reachable
            // even when the filtered version list is empty.
            let graph = response.as_ref().as_ref().ok();
            let published = graph.and_then(|g| g["published"].as_str());
            let tag = graph.and_then(|g| g["commits"].as_array())
                .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == published))
                .and_then(|row| super::commit_graph::release_tag_for(row, &branch)
                    .or_else(|| super::commit_graph::release_tag(row)));
            ui.horizontal_wrapped(|ui| {
                ui.strong(tr("当前发布版"));
                if let Some(tag) = tag {
                    chip(ui, tag, palette_color(ACCENT_DEEP), CHIP_BLUE_BG);
                } else if graph.is_some() {
                    ui.weak(if published.is_some() { "未打 Tag" } else { "尚未发布" });
                }
                if btn_default(ui, "管理发布").clicked() {
                    ui.data_mut(|d| d.insert_temp(refresh_key, true));
                    actions.push(CanonicalAction::OpenPinsFace);
                }
            });
            ui.separator();
        }
        // An already-open snapshot stands on its own commit
        // read below; the graph only lends it a Tag title.
        // A graph failure therefore degrades the snapshot to
        // the untagged title instead of erroring the whole
        // face over content that already opened (audit fix).
        // The list face has nothing without the graph, so it
        // keeps the error note.
        let graph = match response.as_ref() {
            Ok(graph) => Some(graph),
            Err(error) if open.is_empty() => {
                return empty_note(ui, &format!("历史版本读取失败：{error}"))
            }
            Err(_) => None,
        };
        let graph_rows = graph
            .and_then(|graph| graph["commits"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        if open.is_empty() {
            let graph = graph.expect("list face returned above on graph failure");
            // History is this branch's tagged releases: the
            // tag's branch decides, not the branch that
            // created the commit (a fork head tagged from
            // dev is dev history even though main wrote it).
            let mut commits: Vec<_> = graph_rows.iter()
                .filter_map(|row| Some((row,
                    super::commit_graph::release_tag_for(row, &branch)?)))
                .collect();
            let version = |row:&Value| -> [i64;3] {
                let Some(t)=row["tags"].as_array().and_then(|a|a.iter().find(|t|t["branch"]==branch)) else{return [0;3]};
                std::array::from_fn(|i|t["number"][i].as_i64().unwrap_or_default())
            };
            commits.sort_by_key(|(row,_)|std::cmp::Reverse(version(row)));
            if graph["truncated"] == true {
                ui.weak("仅展示最近 5000 条提交中的标签版本。");
            }
            if commits.is_empty() {
                return empty_note(ui, "当前分支暂无已打 Tag 的历史版本。");
            }
            let picks = self.index.canonical_compare_picks.clone();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("勾选两个标签版本，对比它们的条目差异")
                        .color(palette_color(TEXT_WEAK)),
                );
                if picks.len() == 2 && btn_default(ui, "开始对比").clicked() {
                    actions.push(CanonicalAction::OpenCompare);
                }
            });
            ui.add_space(6.0);
            // Each card's snapshot facts (entry count and
            // the cover version — the snapshot's first
            // entry as resolved for the presentation
            // language, the wall card's cover derivation)
            // are read ahead of the render, like the
            // snapshot wall's rows.
            let mut cards: Vec<(String, String, String, usize, String, &str)> = Vec::new();
            for (commit, tag) in commits {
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
                    tag,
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
                    for row in cards.chunks(columns) {
                        ui.horizontal_top(|ui| {
                            for (commit_id, message, time, entry_count, cover, caption) in row {
                                let is_current = graph["published"].as_str() == Some(commit_id.as_str());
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
                                                        caption,
                                                        palette_color(ACCENT_DEEP),
                                                        CHIP_BLUE_BG,
                                                    );
                                                    chip(
                                                        ui,
                                                        tr("当前发布版"),
                                                        palette_color(CHIP_GREEN_FG),
                                                        CHIP_GREEN_BG,
                                                    );
                                                } else {
                                                    chip(
                                                        ui,
                                                        caption,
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
                                    let draft=ui.id().with(("edit-index-tag",commit_id));
                                    resp.context_menu(|ui|{
                                        let mut name=ui.data(|d|d.get_temp::<String>(draft)).unwrap_or_else(||(*caption).to_string());
                                        ui.add(egui::TextEdit::singleline(&mut name).char_limit(32));
                                        ui.data_mut(|d|d.insert_temp(draft,name.clone()));
                                        let change=ui.button(tr("重命名 Tag")).clicked();
                                        let delete=ui.button(tr("移除 Tag（保留演示版本）")).clicked();
                                        if change||delete{
                                            let body=json!({"branch":branch,"commit_id":commit_id,"label":name,"remove":delete});
                                            match self.call_work("POST",&format!("/v1/module-indexes/{index_id}/tags/manage"),Some(body)){
                                                Ok(_)=>{ui.data_mut(|d|{d.remove::<String>(draft);d.insert_temp(refresh_key,true);});self.refresh_local();}
                                                Err(e)=>self.msg=e
                                            }
                                            ui.close();
                                        }
                                    });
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
                            graph_rows.iter()
                                .find(|row| row["id"] == open)
                                .and_then(|row| super::commit_graph::release_tag_for(
                                    row, &branch)
                                    .or_else(|| super::commit_graph::release_tag(row)))
                                .unwrap_or("快照")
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
                        super::commit_graph::release_tag_for(
                            commit, &self.index.canonical_branch)
                            .or_else(|| super::commit_graph::release_tag(commit))
                            .unwrap_or("未打 Tag"),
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
}
