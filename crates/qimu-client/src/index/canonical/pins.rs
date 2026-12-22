use super::*;

impl App {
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
            if btn_default(ui, "返回历史版本").clicked() {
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
