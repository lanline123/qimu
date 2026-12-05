//! 索引分支合并对话框（#405 mergeDlg）：条目级三方合并预览、单边自动合入明细、
//! 以及冲突逐条裁决（用本分支 / 用对方 / 手动选择形态与版本策略）。

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ManualEntryPick {
    pub(super) unit_id: String,
    pub(super) rendition_id: String,
    pub(super) follow_latest: bool,
    pub(super) version_id: String,
    pub(super) locked_semver: String,
    pub(super) excerpt_slots: Option<Vec<String>>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum MergeChoice {
    Ours,
    Theirs,
    Manual(ManualEntryPick),
}

pub(super) struct MergeDialogState {
    /// Merge queue, in order. One branch is the ordinary single merge;
    /// several are the serial merge queue (§3.3): step N merges into the
    /// result of step N−1.
    pub(super) sources: Vec<String>,
    pub(super) into: String,
    /// Branch currently picked in the "add to queue" dropdown.
    pub(super) picker: String,
    pub(super) preview: Option<Value>,
    pub(super) error: Option<String>,
    /// Keyed by `queue_key(branch, entry key)`, so two queued branches
    /// conflicting on the same entry stay independently adjudicable.
    pub(super) choices: std::collections::HashMap<String, MergeChoice>,
    /// Cache of `unit_id -> renditions` (each `{ rendition, versions }`)
    /// fetched lazily when a conflict switches to manual form/policy selection.
    pub(super) unit_renditions: std::collections::HashMap<String, Vec<Value>>,
}

/// Separator that can never occur in a branch name or an entry key.
const QUEUE_KEY_SEP: char = '\u{1f}';

fn queue_key(branch: &str, key: &str) -> String {
    format!("{branch}{QUEUE_KEY_SEP}{key}")
}

fn split_queue_key(joined: &str) -> (&str, &str) {
    joined.split_once(QUEUE_KEY_SEP).unwrap_or((joined, ""))
}

impl MergeDialogState {
    pub(super) fn new(from: String, into: String) -> Self {
        Self {
            picker: from.clone(),
            sources: vec![from],
            into,
            preview: None,
            error: None,
            choices: Default::default(),
            unit_renditions: Default::default(),
        }
    }
}

fn detail_branches(detail: &Value) -> Vec<String> {
    detail["branches"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|b| b.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn default_source_branch(branches: &[String], into: &str) -> Option<String> {
    branches.iter().find(|b| b.as_str() != into).cloned()
}

fn resolve_unit_name(
    unit_id: &str,
    preview: &Value,
    resolved_entries: &[Value],
    fallback_units: &[Value],
) -> String {
    if let Some(name) = preview
        .get("unit_names")
        .and_then(|m| m.get(unit_id))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return name.to_string();
    }
    for re in resolved_entries {
        if re
            .get("entry")
            .is_some_and(|e| s(e, "unit_id") == unit_id)
        {
            if let Some(name) = re.get("unit_name").and_then(Value::as_str) {
                if !name.is_empty() {
                    return name.to_string();
                }
            }
        }
    }
    for item in fallback_units {
        if let Some(unit) = item.get("unit") {
            if s(unit, "id") == unit_id {
                let name = s(unit, "name");
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    "条目".to_string()
}

fn merge_entry_summary(entry: &Value, rendition_labels: &Value, null_label: &str) -> String {
    if entry.is_null() {
        return null_label.to_string();
    }
    let rid = s(entry, "rendition_id");
    let rend_label = rendition_labels
        .get(&rid)
        .and_then(Value::as_str)
        .unwrap_or("");
    let pol = entry_label(entry);
    if rend_label.is_empty() {
        pol
    } else {
        format!("{rend_label} · {pol}")
    }
}

fn auto_change_badge(kind: &str) -> (&'static str, BadgeTone) {
    match kind {
        "added" => ("新增", BadgeTone::Ok),
        "removed" => ("移除", BadgeTone::Warn),
        _ => ("更新", BadgeTone::Info),
    }
}

fn manual_pick_from_entry(
    unit_id: &str,
    seed: Option<&Value>,
    rends: &[Value],
) -> ManualEntryPick {
    let mut rendition_id = seed
        .map(|e| s(e, "rendition_id"))
        .filter(|id| !id.is_empty())
        .unwrap_or_default();
    if rendition_id.is_empty()
        || (!rends.is_empty()
            && !rends
                .iter()
                .any(|r| s(&r["rendition"], "id") == rendition_id))
    {
        rendition_id = rends
            .first()
            .map(|r| s(&r["rendition"], "id"))
            .unwrap_or(rendition_id);
    }
    let rend_obj = rends
        .iter()
        .find(|r| s(&r["rendition"], "id") == rendition_id)
        .or_else(|| rends.first());
    let first_ver = rend_obj
        .and_then(|r| r["versions"].as_array())
        .and_then(|vs| vs.first());

    let locked_vid = seed
        .and_then(|e| e.get("policy"))
        .and_then(|p| p.get("locked"))
        .map(|l| s(l, "version_id"))
        .filter(|id| !id.is_empty());
    let follow_latest = locked_vid.is_none();
    let version_id = locked_vid
        .or_else(|| first_ver.map(|v| s(v, "id")))
        .unwrap_or_default();
    let locked_semver = seed
        .and_then(|e| e.get("locked_semver"))
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| first_ver.map(|v| s(v, "semver")))
        .unwrap_or_default();
    let excerpt_slots = seed
        .and_then(|e| e.get("excerpt_slots"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        });

    ManualEntryPick {
        unit_id: unit_id.to_string(),
        rendition_id,
        follow_latest,
        version_id,
        locked_semver,
        excerpt_slots,
    }
}

fn manual_pick_to_json(pick: &ManualEntryPick) -> Value {
    let policy = if pick.follow_latest {
        json!("follow_latest")
    } else {
        json!({ "locked": { "version_id": pick.version_id } })
    };
    json!({
        "unit_id": pick.unit_id,
        "rendition_id": pick.rendition_id,
        "policy": policy,
        "locked_semver": if pick.follow_latest { Value::Null } else { json!(pick.locked_semver) },
        "excerpt_slots": pick.excerpt_slots,
    })
}

fn rendition_display_label(r: &Value) -> String {
    let form = s(&r["rendition"], "form");
    let lang = s(&r["rendition"], "lang");
    if lang.is_empty() {
        form
    } else {
        format!("{form} · {lang}")
    }
}

impl App {
    /// Build a branch merge modal state (#405) for an index detail frame,
    /// pre-selecting another branch and immediately loading its 3-way merge preview.
    pub(super) fn build_merge_dialog(
        &self,
        index_id: &str,
        branch: &str,
        detail: &Value,
    ) -> Result<MergeDialogState, &'static str> {
        let branches = detail_branches(detail);
        let into = if branch.is_empty() {
            "main".to_string()
        } else {
            branch.to_string()
        };
        let from = default_source_branch(&branches, &into).ok_or("需要至少两个分支")?;
        let mut dlg = MergeDialogState::new(from, into);
        self.refresh_merge_preview(index_id, &mut dlg);
        Ok(dlg)
    }

    fn refresh_merge_preview(&self, index_id: &str, dlg: &mut MergeDialogState) {
        if dlg.sources.is_empty() {
            dlg.preview = None;
            dlg.error = None;
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/indexes/{index_id}/merge/batch/preview"),
            Some(json!({ "from": &dlg.sources, "into": &dlg.into })),
        ) {
            Ok(v) => {
                dlg.preview = Some(v);
                dlg.error = None;
                // Adjudications are deliberately kept across refreshes:
                // a queue that stopped at step N re-previews into a
                // longer queue once step N is resolved, and the user's
                // earlier decisions must not be silently discarded.
                // Keys that no longer name a conflict are simply unused.
            }
            Err(e) => {
                dlg.preview = None;
                dlg.error = Some(format!("合并预览失败：{e}"));
            }
        }
    }

    fn ensure_merge_unit_renditions(
        &self,
        dlg: &mut MergeDialogState,
        unit_id: &str,
    ) -> Vec<Value> {
        if let Some(cached) = dlg.unit_renditions.get(unit_id) {
            return cached.clone();
        }
        let mut parsed = Vec::new();
        if let Ok(u) = self.call_work("GET", &format!("/v1/units/{unit_id}"), None) {
            if let Some(rends) = u.get("renditions").and_then(Value::as_array) {
                for r in rends {
                    let mut vs: Vec<Value> = r
                        .get("versions")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|v| {
                            let st = s(v, "status");
                            st.is_empty() || st == "normal"
                        })
                        .collect();
                    vs.sort_by(|a, b| {
                        semver_key(&s(b, "semver")).cmp(&semver_key(&s(a, "semver")))
                    });
                    parsed.push(json!({
                        "rendition": r.get("rendition").cloned().unwrap_or(Value::Null),
                        "versions": vs,
                    }));
                }
            }
        }
        dlg.unit_renditions.insert(unit_id.to_string(), parsed.clone());
        parsed
    }

    /// Render the branch merge modal (#405 mergeDlg). One queued branch
    /// is the ordinary three-way merge; several form the serial merge
    /// queue of §3.3 — every step is shown on its own, because step N
    /// merges into step N−1's result, not into the target's original
    /// head. A step that conflicts stops the queue there.
    pub(super) fn index_merge_dialog(
        &mut self,
        ctx: &egui::Context,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let Some(mut dlg) = st.merge_dialog.take() else {
            return;
        };
        let branches = detail_branches(&st.detail);
        let source_branches: Vec<String> = branches
            .iter()
            .filter(|b| b.as_str() != dlg.into)
            .cloned()
            .collect();
        // A queued branch can disappear (deleted elsewhere) or become the
        // target; drop it rather than previewing a queue that cannot run.
        let before = dlg.sources.len();
        dlg.sources.retain(|b| source_branches.contains(b));
        if dlg.sources.len() != before {
            self.refresh_merge_preview(&st.index_id, &mut dlg);
        }
        if !source_branches.contains(&dlg.picker) {
            dlg.picker = source_branches.first().cloned().unwrap_or_default();
        }
        let addable: Vec<String> = source_branches
            .iter()
            .filter(|b| !dlg.sources.contains(b))
            .cloned()
            .collect();

        let resolved_entries = st.detail["resolved_entries"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let index_name = {
            let n = s(&st.detail["index"], "name");
            if n.is_empty() {
                tr("索引").to_string()
            } else {
                n
            }
        };
        let subtitle = format!("{index_name} · {}", tr("条目级三方合并"));

        let mut submit = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique(("index-merge-dlg", &st.index_id)),
                tr("发起合并"),
                ChromeIcon::Merge,
            )
            .subtitle(&subtitle)
            .width(700.0),
            |ui| {
                // ── Header: target branch + the queue itself ──
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("合入目标")
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    badge(ui, &dlg.into, BadgeTone::Info);
                    ui.label(
                        egui::RichText::new(format!("← 合并队列 {} 个分支", dlg.sources.len()))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
                ui.add_space(6.0);

                let mut remove: Option<usize> = None;
                let mut shift: Option<usize> = None;
                if dlg.sources.is_empty() {
                    ui.label(
                        egui::RichText::new("队列为空，请先加入要合入的分支。")
                            .size(12.5)
                            .color(palette_color(CHIP_ORANGE_FG)),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for (i, b) in dlg.sources.iter().enumerate() {
                            if ui
                                .button(format!("{}. {b}  ✕", i + 1))
                                .on_hover_text("从队列中移除")
                                .clicked()
                            {
                                remove = Some(i);
                            }
                            if i + 1 < dlg.sources.len()
                                && ui
                                    .small_button("→")
                                    .on_hover_text("与下一个交换顺序")
                                    .clicked()
                            {
                                shift = Some(i);
                            }
                        }
                    });
                }
                if let Some(i) = remove {
                    dlg.sources.remove(i);
                    self.refresh_merge_preview(&st.index_id, &mut dlg);
                }
                if let Some(i) = shift {
                    dlg.sources.swap(i, i + 1);
                    self.refresh_merge_preview(&st.index_id, &mut dlg);
                }

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if !addable.is_empty() {
                        let pick_label = if dlg.picker.is_empty() {
                            "选择分支".to_string()
                        } else {
                            dlg.picker.clone()
                        };
                        egui::ComboBox::from_id_salt(("merge-add-branch", &st.index_id))
                            .width(170.0)
                            .selected_text(pick_label)
                            .show_ui(ui, |ui| {
                                for br in &addable {
                                    ui.selectable_value(&mut dlg.picker, br.clone(), br);
                                }
                            });
                        if ui.button("加入队列").clicked() && !dlg.picker.is_empty() {
                            dlg.sources.push(dlg.picker.clone());
                            self.refresh_merge_preview(&st.index_id, &mut dlg);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("重新预览").clicked() {
                            self.refresh_merge_preview(&st.index_id, &mut dlg);
                        }
                    });
                });

                if let Some(err) = &dlg.error {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(err)
                            .size(12.5)
                            .color(palette_color(BADGE_BAD_FG)),
                    );
                }

                ui.add_space(10.0);

                let mut can_submit = false;
                let mut unresolved_count = 0usize;
                let mut invalid_manual_count = 0usize;
                let mut blocked_note: Option<String> = None;

                if let Some(preview) = dlg.preview.clone() {
                    let steps = preview["steps"].as_array().cloned().unwrap_or_default();
                    let skipped = preview["skipped"].as_array().cloned().unwrap_or_default();
                    let blocked_at = preview["blocked_at"].as_u64().map(|v| v as usize);
                    let into_head = s(&preview, "into_head");
                    let rendition_labels = preview
                        .get("rendition_labels")
                        .cloned()
                        .unwrap_or(Value::Null);

                    ui.label(
                        egui::RichText::new(format!(
                            "目标分支 {} 当前提交：{}",
                            dlg.into,
                            super::index_version_history::commit_short_id(&into_head)
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    if dlg.sources.len() > 1 {
                        ui.label(
                            egui::RichText::new(
                                "按队列顺序依次合入：每个分支都合到前一步的结果上，因此互不相干的改动会自动接续，撞同一条目的那个分支在此中断。",
                            )
                            .size(11.5)
                            .color(palette_color(TEXT_FAINT)),
                        );
                    }
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical()
                        .id_salt(("merge-dlg-scroll", &st.index_id))
                        .max_height(400.0)
                        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if steps.is_empty() {
                                ui.label(
                                    egui::RichText::new(
                                        "队列中没有可合并的分支（可能都已全部合入）。",
                                    )
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }

                            for (si, step) in steps.iter().enumerate() {
                                let branch = s(step, "from_branch");
                                let step_clean = step["clean"].as_bool().unwrap_or(false);
                                let step_base = step.get("base_commit").and_then(Value::as_str);
                                let auto_changes = step["auto_changes"]
                                    .as_array()
                                    .cloned()
                                    .unwrap_or_default();
                                let conflicts = step["conflicts"]
                                    .as_array()
                                    .cloned()
                                    .unwrap_or_default();

                                // ── Step header ──
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "第 {} 步 · {}",
                                            si + 1,
                                            branch
                                        ))
                                        .strong()
                                        .size(13.5),
                                    );
                                    if step_clean {
                                        badge(ui, "可合入", BadgeTone::Ok);
                                    } else {
                                        badge(ui, "冲突 · 队列中断", BadgeTone::Warn);
                                    }
                                    if let Some(b) = step_base {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "基点 {}",
                                                super::index_version_history::commit_short_id(b)
                                            ))
                                            .size(11.5)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                    }
                                });

                                let theirs_auto: Vec<&Value> = auto_changes
                                    .iter()
                                    .filter(|c| s(c, "side") == "theirs")
                                    .collect();
                                let kept: Vec<&Value> = auto_changes
                                    .iter()
                                    .filter(|c| s(c, "side") != "theirs")
                                    .collect();

                                ui.add_space(4.0);
                                super::modal_kit::section_label(
                                    ui,
                                    &format!("自动合入（{} 条）", theirs_auto.len()),
                                );
                                if theirs_auto.is_empty() {
                                    ui.label(
                                        egui::RichText::new("该分支相对基点无待合入的条目改动。")
                                            .size(12.0)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                } else {
                                    for item in &theirs_auto {
                                        let uid = s(item, "unit_id");
                                        let uname = resolve_unit_name(
                                            &uid,
                                            &preview,
                                            &resolved_entries,
                                            &self.units,
                                        );
                                        let kind = s(item, "kind");
                                        let (klabel, ktone) = auto_change_badge(&kind);
                                        let base_txt = merge_entry_summary(
                                            &item["base"],
                                            &rendition_labels,
                                            "无",
                                        );
                                        let theirs_txt = merge_entry_summary(
                                            &item["theirs"],
                                            &rendition_labels,
                                            "已移除",
                                        );
                                        card_frame()
                                            .inner_margin(egui::Margin::symmetric(10, 8))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(&uname)
                                                            .strong()
                                                            .size(13.0),
                                                    );
                                                    badge(ui, klabel, ktone);
                                                    badge(ui, "自动合入", BadgeTone::Ok);
                                                });
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "基点：{base_txt} → 对方：{theirs_txt}"
                                                    ))
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_WEAK)),
                                                );
                                            });
                                        ui.add_space(4.0);
                                    }
                                }
                                if !kept.is_empty() {
                                    let mut kept_names: Vec<String> = Vec::new();
                                    for item in &kept {
                                        kept_names.push(resolve_unit_name(
                                            &s(item, "unit_id"),
                                            &preview,
                                            &resolved_entries,
                                            &self.units,
                                        ));
                                    }
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "目标侧已有、自动保留的改动（{} 条）：{}",
                                            kept_names.len(),
                                            kept_names.join("、")
                                        ))
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                    );
                                }

                                ui.add_space(10.0);
                                super::modal_kit::section_label(
                                    ui,
                                    &format!("冲突裁决（{} 条）", conflicts.len()),
                                );
                                ui.add_space(4.0);
                                if conflicts.is_empty() {
                                    ui.label(
                                        egui::RichText::new("无条目冲突。")
                                            .size(12.0)
                                            .color(palette_color(CHIP_GREEN_FG)),
                                    );
                                } else {
                                    for c in &conflicts {
                                        let entry_key = s(c, "key");
                                        let key = queue_key(&branch, &entry_key);
                                        let uid = s(c, "unit_id");
                                        let uname = resolve_unit_name(
                                            &uid,
                                            &preview,
                                            &resolved_entries,
                                            &self.units,
                                        );
                                        let base =
                                            c.get("base").cloned().unwrap_or(Value::Null);
                                        let ours =
                                            c.get("ours").cloned().unwrap_or(Value::Null);
                                        let theirs =
                                            c.get("theirs").cloned().unwrap_or(Value::Null);
                                        let ours_null = if base.is_null() {
                                            "无此条目"
                                        } else {
                                            "已移除此条目"
                                        };
                                        let theirs_null = if base.is_null() {
                                            "无此条目"
                                        } else {
                                            "已移除此条目"
                                        };
                                        let cur_choice = dlg.choices.get(&key).cloned();

                                        card_frame()
                                            .inner_margin(egui::Margin::symmetric(12, 10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(&uname)
                                                            .strong()
                                                            .size(13.5),
                                                    );
                                                    badge(
                                                        ui,
                                                        "冲突 · 需裁决",
                                                        BadgeTone::Warn,
                                                    );
                                                    badge(ui, &branch, BadgeTone::Info);
                                                });
                                                if !base.is_null() {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "基点：{}",
                                                            merge_entry_summary(
                                                                &base,
                                                                &rendition_labels,
                                                                "无",
                                                            )
                                                        ))
                                                        .size(11.5)
                                                        .color(palette_color(TEXT_FAINT)),
                                                    );
                                                }
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "本分支（{}）：{}",
                                                        dlg.into,
                                                        merge_entry_summary(
                                                            &ours,
                                                            &rendition_labels,
                                                            ours_null,
                                                        )
                                                    ))
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_WEAK)),
                                                );
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "对方（{}）：{}",
                                                        branch,
                                                        merge_entry_summary(
                                                            &theirs,
                                                            &rendition_labels,
                                                            theirs_null,
                                                        )
                                                    ))
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_WEAK)),
                                                );
                                                ui.add_space(6.0);

                                                let mut next_choice = cur_choice.clone();
                                                ui.horizontal_wrapped(|ui| {
                                                    if ui
                                                        .selectable_label(
                                                            matches!(
                                                                next_choice,
                                                                Some(MergeChoice::Ours)
                                                            ),
                                                            "用本分支",
                                                        )
                                                        .clicked()
                                                    {
                                                        next_choice =
                                                            Some(MergeChoice::Ours);
                                                    }
                                                    if ui
                                                        .selectable_label(
                                                            matches!(
                                                                next_choice,
                                                                Some(MergeChoice::Theirs)
                                                            ),
                                                            "用对方",
                                                        )
                                                        .clicked()
                                                    {
                                                        next_choice =
                                                            Some(MergeChoice::Theirs);
                                                    }
                                                    if ui
                                                        .selectable_label(
                                                            matches!(
                                                                next_choice,
                                                                Some(MergeChoice::Manual(
                                                                    _
                                                                ))
                                                            ),
                                                            "手动选形态与版本策略",
                                                        )
                                                        .clicked()
                                                        && !matches!(
                                                            next_choice,
                                                            Some(MergeChoice::Manual(_))
                                                        )
                                                    {
                                                        let rends = self
                                                            .ensure_merge_unit_renditions(
                                                                &mut dlg, &uid,
                                                            );
                                                        let seed = if !ours.is_null() {
                                                            Some(&ours)
                                                        } else if !theirs.is_null() {
                                                            Some(&theirs)
                                                        } else {
                                                            None
                                                        };
                                                        next_choice = Some(
                                                            MergeChoice::Manual(
                                                                manual_pick_from_entry(
                                                                    &uid, seed, &rends,
                                                                ),
                                                            ),
                                                        );
                                                    }
                                                });

                                                if let Some(MergeChoice::Manual(ref mut pick)) =
                                                    next_choice
                                                {
                                                    let rends = self
                                                        .ensure_merge_unit_renditions(
                                                            &mut dlg, &uid,
                                                        );
                                                    ui.add_space(6.0);
                                                    if rends.is_empty() {
                                                        ui.label(
                                                            egui::RichText::new(
                                                                "无法加载该模块的形态列表",
                                                            )
                                                            .size(12.0)
                                                            .color(palette_color(
                                                                BADGE_BAD_FG,
                                                            )),
                                                        );
                                                    } else {
                                                        let selected_rend_label = rends
                                                            .iter()
                                                            .find(|r| {
                                                                s(&r["rendition"], "id")
                                                                    == pick.rendition_id
                                                            })
                                                            .map(rendition_display_label)
                                                            .unwrap_or_else(|| {
                                                                "选择形态".into()
                                                            });
                                                        ui.horizontal_wrapped(|ui| {
                                                            ui.label(
                                                                egui::RichText::new("形态")
                                                                    .size(12.0)
                                                                    .color(palette_color(
                                                                        TEXT_WEAK,
                                                                    )),
                                                            );
                                                            let prev_rid =
                                                                pick.rendition_id.clone();
                                                            egui::ComboBox::from_id_salt((
                                                                "merge-manual-rend", &key,
                                                            ))
                                                            .width(150.0)
                                                            .selected_text(selected_rend_label)
                                                            .show_ui(ui, |ui| {
                                                                for r in &rends {
                                                                    let rid = s(
                                                                        &r["rendition"],
                                                                        "id",
                                                                    );
                                                                    let label =
                                                                        rendition_display_label(r);
                                                                    ui.selectable_value(
                                                                        &mut pick.rendition_id,
                                                                        rid, label,
                                                                    );
                                                                }
                                                            });
                                                            if pick.rendition_id != prev_rid {
                                                                pick.excerpt_slots = None;
                                                                if let Some(v) = rends
                                                                    .iter()
                                                                    .find(|r| {
                                                                        s(&r["rendition"], "id")
                                                                            == pick.rendition_id
                                                                    })
                                                                    .and_then(|r| {
                                                                        r["versions"].as_array()
                                                                    })
                                                                    .and_then(|vs| vs.first())
                                                                {
                                                                    pick.version_id =
                                                                        s(v, "id");
                                                                    pick.locked_semver =
                                                                        s(v, "semver");
                                                                } else {
                                                                    pick.version_id.clear();
                                                                    pick.locked_semver.clear();
                                                                }
                                                            }

                                                            ui.label(
                                                                egui::RichText::new("版本策略")
                                                                    .size(12.0)
                                                                    .color(palette_color(
                                                                        TEXT_WEAK,
                                                                    )),
                                                            );
                                                            if ui
                                                                .selectable_label(
                                                                    pick.follow_latest,
                                                                    "跟随最新",
                                                                )
                                                                .clicked()
                                                            {
                                                                pick.follow_latest = true;
                                                            }
                                                            if ui
                                                                .selectable_label(
                                                                    !pick.follow_latest,
                                                                    "锁定版本",
                                                                )
                                                                .clicked()
                                                            {
                                                                pick.follow_latest = false;
                                                                if pick.version_id.is_empty() {
                                                                    if let Some(v) = rends
                                                                        .iter()
                                                                        .find(|r| {
                                                                            s(
                                                                                &r["rendition"],
                                                                                "id",
                                                                            ) == pick
                                                                                .rendition_id
                                                                        })
                                                                        .and_then(|r| {
                                                                            r["versions"]
                                                                                .as_array()
                                                                        })
                                                                        .and_then(|vs| {
                                                                            vs.first()
                                                                        })
                                                                    {
                                                                        pick.version_id =
                                                                            s(v, "id");
                                                                        pick.locked_semver =
                                                                            s(v, "semver");
                                                                    }
                                                                }
                                                            }

                                                            if !pick.follow_latest {
                                                                let vs = rends
                                                                    .iter()
                                                                    .find(|r| {
                                                                        s(&r["rendition"], "id")
                                                                            == pick.rendition_id
                                                                    })
                                                                    .and_then(|r| {
                                                                        r["versions"].as_array()
                                                                    })
                                                                    .cloned()
                                                                    .unwrap_or_default();
                                                                let ver_label =
                                                                    if pick
                                                                        .locked_semver
                                                                        .is_empty()
                                                                    {
                                                                        "选择版本".to_string()
                                                                    } else {
                                                                        format!(
                                                                            "v{}",
                                                                            pick.locked_semver
                                                                        )
                                                                    };
                                                                egui::ComboBox::from_id_salt((
                                                                    "merge-manual-ver",
                                                                    &key,
                                                                ))
                                                                .width(120.0)
                                                                .selected_text(ver_label)
                                                                .show_ui(ui, |ui| {
                                                                    for v in &vs {
                                                                        let vid = s(v, "id");
                                                                        let sv = s(v, "semver");
                                                                        if ui
                                                                            .selectable_label(
                                                                                pick.version_id
                                                                                    == vid,
                                                                                format!(
                                                                                    "v{sv}"
                                                                                ),
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            pick.version_id =
                                                                                vid;
                                                                            pick.locked_semver =
                                                                                sv;
                                                                        }
                                                                    }
                                                                });
                                                            }
                                                        });
                                                    }
                                                }

                                                if let Some(choice) = next_choice {
                                                    dlg.choices.insert(key.clone(), choice);
                                                }
                                            });
                                        ui.add_space(6.0);
                                    }
                                }

                                unresolved_count += conflicts
                                    .iter()
                                    .filter(|c| {
                                        !dlg.choices
                                            .contains_key(&queue_key(&branch, &s(c, "key")))
                                    })
                                    .count();
                                invalid_manual_count += conflicts
                                    .iter()
                                    .filter(|c| {
                                        match dlg.choices.get(&queue_key(
                                            &branch,
                                            &s(c, "key"),
                                        )) {
                                            Some(MergeChoice::Manual(pick)) => {
                                                pick.rendition_id.is_empty()
                                                    || (!pick.follow_latest
                                                        && pick.version_id.is_empty())
                                            }
                                            _ => false,
                                        }
                                    })
                                    .count();

                                if si + 1 < steps.len() {
                                    ui.add_space(14.0);
                                    ui.separator();
                                    ui.add_space(10.0);
                                }
                            }
                        });

                    if let Some(at) = blocked_at {
                        blocked_note = Some(format!(
                            "队列停在第 {} 个分支（{}）：它与前面已合入的结果在同一条目上都改过。裁决后队列从这里继续往下合；若更后面还有撞车的分支，会再次停在那一步——前面的各步不会重复合并。",
                            at + 1,
                            steps
                                .get(at)
                                .map(|stp| s(stp, "from_branch"))
                                .unwrap_or_default()
                        ));
                    }
                    if !skipped.is_empty() {
                        let lines: Vec<String> = skipped
                            .iter()
                            .map(|sk| format!("{}：{}", s(sk, "branch"), s(sk, "reason")))
                            .collect();
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("已跳过：{}", lines.join("；")))
                                .size(11.5)
                                .color(palette_color(TEXT_FAINT)),
                        );
                    }

                    can_submit = !steps.is_empty()
                        && unresolved_count == 0
                        && invalid_manual_count == 0;
                }

                if let Some(note) = &blocked_note {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(note)
                            .size(12.0)
                            .color(palette_color(CHIP_ORANGE_FG)),
                    );
                }
                if unresolved_count > 0 {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!("还剩 {unresolved_count} 条冲突未裁决"))
                            .size(12.0)
                            .color(palette_color(CHIP_ORANGE_FG)),
                    );
                } else if invalid_manual_count > 0 {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("请为手动裁决的条目选择有效的形态与版本")
                            .size(12.0)
                            .color(palette_color(CHIP_ORANGE_FG)),
                    );
                }

                submit = super::modal_kit::footer(ui, tr("确认合并"), can_submit);
            },
        );

        if dialog.should_close() {
            return;
        }
        if submit {
            let mut per_branch: std::collections::BTreeMap<
                String,
                serde_json::Map<String, Value>,
            > = Default::default();
            for (joined, choice) in &dlg.choices {
                let (branch, key) = split_queue_key(joined);
                let val = match choice {
                    MergeChoice::Ours => json!("ours"),
                    MergeChoice::Theirs => json!("theirs"),
                    MergeChoice::Manual(pick) => manual_pick_to_json(pick),
                };
                per_branch
                    .entry(branch.to_string())
                    .or_default()
                    .insert(key.to_string(), val);
            }
            match self.call_work(
                "POST",
                &format!("/v1/indexes/{}/merge/batch", st.index_id),
                Some(json!({
                    "from": &dlg.sources,
                    "into": &dlg.into,
                    "resolutions": per_branch,
                })),
            ) {
                Ok(v) => {
                    let merged = v
                        .get("commits")
                        .and_then(Value::as_array)
                        .map(|a| a.len())
                        .unwrap_or(0);
                    self.msg = if merged > 1 {
                        format!("已按队列合入 {merged} 个分支到「{}」", dlg.into)
                    } else {
                        format!("已合并到「{}」", dlg.into)
                    };
                    st.commit_graph = None;
                    *action = Some(IndexDetailAction::Reload);
                }
                Err(e) => {
                    // Re-preview: an atomic queue that failed on a later
                    // step has moved its blocking point, and the user
                    // needs to see the next conflict rather than a stale
                    // "step N" layout. Kept adjudications survive.
                    self.refresh_merge_preview(&st.index_id, &mut dlg);
                    dlg.error = Some(format!("合并失败：{e}"));
                    st.merge_dialog = Some(dlg);
                }
            }
            return;
        }
        st.merge_dialog = Some(dlg);
    }
}
