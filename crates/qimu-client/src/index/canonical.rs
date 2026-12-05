//! #20.1.1 索引面的 canonical 数据面（线 E，四阶段客户端迁移）。
//!
//! 读走 canonical resolved 读口（带 language 参数，线 A2），写走
//! canonical commit 口（条目 ID 携带规则见线 O：调用方原样回传
//! 读到的 entry_id）。策略标读存储条目的原 policy（解析读从不
//! 改写 policy）；呈现语言切换只换呈现、永不写提交。
//!
//! 交互状态按《页面索引、页面引用操作与剪贴板机制设计规范》
//! （2026-12-06）§三/§五：激活目标与锚点用共享状态层
//! `crate::page_ref_state`（线 S4）的 Target Manager /
//! SeamAnchor / 粘贴计划类型——互斥枚举、逻辑锚点（列表身份
//! ＋前后条目 ID）、§3.5 生命周期方法都在该模块，本面不自建
//! 第二套目标状态。复制/剪切/粘贴的业务执行归统一操作服务
//! （规范 §十二，另线实现）——执行入口集中在本文件末尾的
//! 「服务接缝」一节，服务落地后在此替换函数体，UI 调用点不动。

use super::*;

// ---------------------------------------------------------------------------
// Pure helpers on canonical entry values
// ---------------------------------------------------------------------------

/// The stored policy's mode, read leniently like the core: a
/// `{"mode":"latest"}` object or a bare `"latest"` string is
/// follow-latest; anything else is a fixed pin.
pub(super) fn canonical_policy_is_latest(policy_json: &str) -> bool {
    if policy_json.trim() == "latest" {
        return true;
    }
    serde_json::from_str::<Value>(policy_json)
        .ok()
        .and_then(|v| {
            v.get("mode")
                .and_then(Value::as_str)
                .map(|m| m.trim().eq_ignore_ascii_case("latest"))
        })
        .unwrap_or(false)
}

/// An entry's JSON payload object (entry identity lives here).
pub(super) fn canonical_entry_payload(entry: &Value) -> Value {
    entry
        .get("entry_json")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_else(|| json!({}))
}

/// The stable entry ID (line O). Every commit hands back exactly
/// the ID it read; the core keeps it or mints a fresh one.
pub(super) fn canonical_entry_id(entry: &Value) -> String {
    canonical_entry_payload(entry)
        .get("entry_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The module an entry belongs to, from its payload.
pub(super) fn canonical_entry_module_id(entry: &Value) -> String {
    canonical_entry_payload(entry)
        .get("module_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Parse-and-patch an entry payload's embedded version ID (line
/// O's invariant: patch the payload, never rebuild it, so the
/// entry ID and every other field survive verbatim).
pub(super) fn canonical_patch_payload_version(entry_json: &str, version_id: &str) -> String {
    let mut payload: Value = serde_json::from_str(entry_json).unwrap_or_else(|_| json!({}));
    payload["version_id"] = json!(version_id);
    payload.to_string()
}

/// One commit row built from a stored entry, verbatim: the
/// caller hands back exactly what it read, entry_id included.
pub(super) fn canonical_commit_row(entry: &Value) -> Value {
    json!({
        "version_id": s(entry, "version_id"),
        "language": s(entry, "language"),
        "policy_json": s(entry, "policy_json"),
        "entry_json": s(entry, "entry_json"),
    })
}

/// The policy toggle (rulings 2026-12-05 16:10, 2026-12-06
/// 00:18): a follow-latest entry locks onto the version the
/// resolved read presents *in the current presentation
/// language* — what you see is what gets pinned. A locked entry
/// releases back to follow-latest with its stored anchor
/// untouched. The stored entry supplies identity and payload;
/// only the lock target comes from the resolved row.
pub(super) fn canonical_toggled_entry(stored: &Value, resolved: &Value) -> Value {
    let mut row = canonical_commit_row(stored);
    if canonical_policy_is_latest(&s(stored, "policy_json")) {
        let pinned = s(resolved, "version_id");
        row["version_id"] = json!(pinned);
        row["policy_json"] = json!("{\"mode\":\"locked\"}");
        row["entry_json"] = json!(canonical_patch_payload_version(&s(stored, "entry_json"), &pinned));
    } else {
        row["policy_json"] = json!("{\"mode\":\"latest\"}");
    }
    row
}

/// The module's latest active formal version ID: the greatest
/// version number among the formal rows of a module detail read
/// (trashed and consumed rows never reach the listing).
pub(super) fn canonical_latest_formal(versions: &[Value]) -> Option<String> {
    versions
        .iter()
        .filter(|v| s(v, "kind") == "formal")
        .max_by_key(|v| semver_key(&s(v, "number")))
        .map(|v| s(v, "id"))
}

/// The landing rule for an entry that newly joins an index or
/// changes module/version (rulings 2026-12-04 23:28/23:30):
/// landing on the module's latest formal version builds a
/// follow-latest entry; landing anywhere older pins that
/// version. Drafts are never a landing (fixed-purity, ruling
/// 2026-12-06 00:12), so a draft choice yields None.
pub(super) fn canonical_landing_entry(
    versions: &[Value],
    chosen_version_id: &str,
    language: &str,
) -> Option<Value> {
    let chosen = versions.iter().find(|v| s(v, "id") == chosen_version_id)?;
    if s(chosen, "kind") != "formal" {
        return None;
    }
    let latest = canonical_latest_formal(versions)?;
    let policy = if latest == chosen_version_id {
        "{\"mode\":\"latest\"}"
    } else {
        "{\"mode\":\"locked\"}"
    };
    Some(json!({
        "version_id": chosen_version_id,
        "language": language,
        "policy_json": policy,
        "entry_json": "{}",
    }))
}

/// One shared missing-translation predicate (ruling 2026-12-06
/// 00:19): the resolved read landed in a language other than
/// the presentation language — whether the pinned version lacks
/// the language or no version carries it at all, the card wears
/// the same single mark.
pub(super) fn canonical_missing_translation(resolved: &Value, presentation_language: &str) -> bool {
    let want = presentation_language.trim().to_ascii_lowercase();
    if want.is_empty() {
        return false;
    }
    let landed = s(resolved, "language").trim().to_ascii_lowercase();
    !landed.is_empty() && landed != want
}

/// Pair stored entries with their resolved counterparts by
/// entry_id (position is only a fallback for rows that carry no
/// ID). The working face renders the resolved row and commits
/// from the stored row; the pair is the unit of the card.
pub(super) fn canonical_pair_entries(stored: &[Value], resolved: &[Value]) -> Vec<(Value, Value)> {
    let mut used = vec![false; resolved.len()];
    let mut pairs = Vec::with_capacity(stored.len());
    for (i, stored_entry) in stored.iter().enumerate() {
        let id = canonical_entry_id(stored_entry);
        let mut pick = None;
        if !id.is_empty() {
            for (j, resolved_entry) in resolved.iter().enumerate() {
                if !used[j] && canonical_entry_id(resolved_entry) == id {
                    pick = Some(j);
                    break;
                }
            }
        }
        let pick = pick.or_else(|| {
            if i < resolved.len() && !used[i] {
                Some(i)
            } else {
                (0..resolved.len()).find(|&j| !used[j])
            }
        });
        match pick {
            Some(j) => {
                used[j] = true;
                pairs.push((stored_entry.clone(), resolved[j].clone()));
            }
            None => pairs.push((stored_entry.clone(), stored_entry.clone())),
        }
    }
    pairs
}

// ---------------------------------------------------------------------------
// Activation target semantics (spec SS3.2/SS3.3/SS3.5, SS5)
// ---------------------------------------------------------------------------

/// This face's list identity in the shared state layer: the
/// index workspace's entry list for one branch.
pub(super) fn canonical_list_id_for(index_id: &str, branch: &str) -> crate::page_ref_state::ListId {
    crate::page_ref_state::ListId::new(
        crate::page_ref_state::WorkspaceKind::Index,
        format!("{index_id}#{branch}"),
    )
}

/// Where a paste into this list would land, composed from the
/// shared layer's paste plan (spec SS5) and anchor resolution
/// (SS3.4, copy side): the seam's resolved position, or right
/// after the active card. No target — or a target belonging to
/// another list — yields None, and the paste fails: never a
/// default append to the end. Position only; executing the
/// paste is the operation service's job (service seam below).
pub(super) fn canonical_paste_position(
    entries: &[Value],
    target: &crate::page_ref_state::ActivationTarget,
    list: &crate::page_ref_state::ListId,
) -> Option<usize> {
    use crate::page_ref_state::{AnchorResolution, PasteTargetPlan};
    match crate::page_ref_state::resolve_paste_target(target, crate::page_ref_state::WorkspaceKind::Index) {
        PasteTargetPlan::NoTarget => None,
        PasteTargetPlan::AtSeam { anchor, .. } => {
            if anchor.list != *list {
                return None;
            }
            let ids: Vec<String> = entries.iter().map(canonical_entry_id).collect();
            match anchor.resolve_for_copy(&ids) {
                AnchorResolution::Exact(at) | AnchorResolution::Degraded(at) => Some(at),
                AnchorResolution::Invalid => None,
            }
        }
        PasteTargetPlan::AfterCard { card, .. } => {
            if card.list != *list {
                return None;
            }
            entries
                .iter()
                .position(|e| canonical_entry_id(e) == card.reference_id)
                .map(|p| p + 1)
        }
    }
}

// ---------------------------------------------------------------------------
// The surface
// ---------------------------------------------------------------------------

/// One entry card's precomputed render data: the working face
/// renders from locals and collects actions, so no call happens
/// inside an egui closure.
struct CanonicalCardData {
    stored: Value,
    resolved: Value,
    module_name: String,
    version_number: String,
    page_titles: Vec<String>,
    page_count: usize,
    missing_translation: bool,
    is_latest: bool,
}

enum CanonicalAction {
    SelectIndex(String),
    CreateIndex,
    SetLang(String),
    OpenWorkFace,
    OpenHistoryList,
    OpenPinsFace,
    ActivateSeam {
        before: Option<String>,
        after: Option<String>,
    },
    ActivateCard(String),
    ClearTarget,
    TogglePolicy(usize),
    MoveEntry(usize, bool),
    DeleteEntry(usize),
    OpenReplace(String),
    OpenVersion(String),
    CopyEntry(String),
    CutEntry(String),
    Paste,
    OpenPick,
    TogglePickModule(String),
    ConfirmPick,
    CancelPick,
    ReplaceWith {
        entry_id: String,
        module_id: String,
        version_id: Option<String>,
    },
    ChangeVersion {
        entry_id: String,
        version_id: String,
    },
    ClosePickers,
    OpenHistory(String),
    CloseHistory,
    PublishPins(String),
    ClearPins,
    BackToWall,
}

impl App {
    fn canonical_list_id(&self) -> crate::page_ref_state::ListId {
        canonical_list_id_for(
            &self.index.canonical_selected_id.clone().unwrap_or_default(),
            &self.index.canonical_branch,
        )
    }

    /// Commit a full stored-entry set through the canonical
    /// commit door. Rows are built from stored entries verbatim
    /// (entry IDs ride along; the core keeps or mints them).
    fn canonical_commit_entries(&mut self, index_id: &str, rows: Vec<Value>, message: &str) -> bool {
        let branch = self.index.canonical_branch.clone();
        let mut body = json!({ "message": message, "entries": rows });
        if !self.index.canonical_lang.is_empty() {
            body["language"] = json!(self.index.canonical_lang);
        }
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
            Some(body),
        ) {
            Ok(_) => {
                self.msg = "已提交".to_string();
                true
            }
            Err(e) => {
                self.msg = format!("提交失败：{e}");
                false
            }
        }
    }

    pub(super) fn canonical_index_workspace_ui(&mut self, ui: &mut egui::Ui) {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let modules = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let module_names: std::collections::HashMap<String, String> = modules
            .iter()
            .map(|m| (s(m, "id"), s(m, "name")))
            .collect();

        let mut actions: Vec<CanonicalAction> = Vec::new();

        ui.horizontal(|ui| {
            if text_action(ui, "‹ 返回索引墙", palette_color(ACCENT_DEEP), 13.0) {
                actions.push(CanonicalAction::BackToWall);
            }
            ui.add_space(12.0);
            ui.heading("索引（新基座）");
        });
        ui.separator();

        let mut create = false;
        ui.horizontal(|ui| {
            ui.label("新索引");
            ui.add(
                egui::TextEdit::singleline(&mut self.index.canonical_new_name)
                    .hint_text("输入索引名称")
                    .desired_width(260.0),
            );
            create = ui.button("创建索引").clicked();
        });
        if create {
            actions.push(CanonicalAction::CreateIndex);
        }
        ui.add_space(8.0);

        let selected_id = self.index.canonical_selected_id.clone();
        ui.columns(2, |cols| {
            cols[0].set_min_width(240.0);
            cols[0].heading(format!("索引列表（{}）", indexes.len()));
            egui::ScrollArea::vertical()
                .id_salt("canonical-index-list")
                .show(&mut cols[0], |ui| {
                    for index in &indexes {
                        let id = s(index, "id");
                        let selected = selected_id.as_deref() == Some(id.as_str());
                        let label = if selected {
                            egui::RichText::new(s(index, "name"))
                                .strong()
                                .color(palette_color(ACCENT_DEEP))
                        } else {
                            egui::RichText::new(s(index, "name"))
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            actions.push(CanonicalAction::SelectIndex(id));
                        }
                    }
                });

            let right = &mut cols[1];
            let Some(index_id) = selected_id.clone() else {
                right.label("从左侧选择一个索引，或在上方新建。");
                return;
            };
            // Face switch: working face / history / pin board.
            right.horizontal(|ui| {
                let on_work = self.index.canonical_history.is_none() && !self.index.canonical_pins_open;
                if ui
                    .selectable_label(on_work, "工作面")
                    .clicked()
                {
                    actions.push(CanonicalAction::OpenWorkFace);
                }
                if ui
                    .selectable_label(self.index.canonical_history.is_some(), "历史版本")
                    .clicked()
                {
                    actions.push(CanonicalAction::OpenHistoryList);
                }
                if ui
                    .selectable_label(self.index.canonical_pins_open, "钉板（发布面）")
                    .clicked()
                {
                    actions.push(CanonicalAction::OpenPinsFace);
                }
            });
            right.separator();
            if self.index.canonical_pins_open {
                self.canonical_pins_face(right, &index_id, &module_names, &mut actions);
            } else if self.index.canonical_history.is_some() {
                self.canonical_history_face(right, &index_id, &module_names, &mut actions);
            } else {
                self.canonical_work_face(right, &index_id, &modules, &module_names, &mut actions);
            }
        });

        self.canonical_apply_actions(actions, &indexes, &modules);
    }

    /// The working face (#20.1.1): entry cards read through the
    /// canonical resolved read for the presentation language;
    /// every write goes back through the commit door built from
    /// the stored entries.
    fn canonical_work_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        modules: &[Value],
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        let lang = self.index.canonical_lang.clone();
        let mut head_path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            head_path.push_str(&format!("?language={lang}"));
        }
        let head = self.call_work("GET", &head_path, None).ok();
        let stored_entries = head
            .as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let resolved_entries = head
            .as_ref()
            .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let head_commit_id = head
            .as_ref()
            .and_then(|h| h.get("head"))
            .map(|c| s(c, "id"))
            .unwrap_or_default();

        // Presentation languages on offer: the union of stored
        // and landed languages. Switching re-reads only.
        let mut languages: Vec<String> = Vec::new();
        for entry in stored_entries.iter().chain(resolved_entries.iter()) {
            let l = s(entry, "language");
            if !l.is_empty() && !languages.contains(&l) {
                languages.push(l);
            }
        }
        languages.sort();
        ui.horizontal(|ui| {
            ui.label("呈现语言：");
            if ui.selectable_label(lang.is_empty(), "默认").clicked() {
                actions.push(CanonicalAction::SetLang(String::new()));
            }
            for l in &languages {
                if ui.selectable_label(lang == *l, l.clone()).clicked() {
                    actions.push(CanonicalAction::SetLang(l.clone()));
                }
            }
            ui.add_space(12.0);
            ui.label(format!("分支 {branch}"));
            if !head_commit_id.is_empty() {
                ui.label(format!("头部 {}", &head_commit_id[..head_commit_id.len().min(8)]));
            }
        });
        ui.separator();

        // Precompute card data (reads happen here, not in closures).
        let pairs = canonical_pair_entries(&stored_entries, &resolved_entries);
        let mut cards: Vec<CanonicalCardData> = Vec::with_capacity(pairs.len());
        for (stored, resolved) in pairs {
            let resolved_id = s(&resolved, "version_id");
            let version_number = self
                .call_work("GET", &format!("/v1/module-versions/{resolved_id}"), None)
                .ok()
                .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                .unwrap_or_default();
            let presentation = if lang.is_empty() {
                s(&resolved, "language")
            } else {
                lang.clone()
            };
            let pages = self
                .call_work(
                    "GET",
                    &format!("/v1/module-versions/{resolved_id}/pages?language={presentation}"),
                    None,
                )
                .ok();
            let (page_titles, page_count, landed_language) = match &pages {
                Some(p) => {
                    let list = p
                        .get("pages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    (
                        list.iter().take(3).map(|pg| s(pg, "title")).collect::<Vec<_>>(),
                        list.len(),
                        s(p, "language"),
                    )
                }
                None => (Vec::new(), 0, String::new()),
            };
            // One shared mark (ruling 2026-12-06 00:19): the
            // pages actually presented landed in another language
            // than requested, whichever fallback produced them.
            let missing_translation = if lang.is_empty() {
                false
            } else if !landed_language.is_empty() {
                landed_language.to_ascii_lowercase() != lang.to_ascii_lowercase()
            } else {
                canonical_missing_translation(&resolved, &lang)
            };
            cards.push(CanonicalCardData {
                module_name: module_names
                    .get(&canonical_entry_module_id(&stored))
                    .cloned()
                    .unwrap_or_else(|| canonical_entry_module_id(&stored)),
                version_number,
                page_titles,
                page_count,
                missing_translation,
                is_latest: canonical_policy_is_latest(&s(&stored, "policy_json")),
                stored,
                resolved,
            });
        }

        // Target toolbar: the one activation target (spec SS3.2)
        // and the paste entry point (spec SS5).
        let target_text = match self.index.canonical_target.current() {
            crate::page_ref_state::ActivationTarget::None => "当前目标：无（粘贴将失败）".to_string(),
            crate::page_ref_state::ActivationTarget::Seam(_) => "当前目标：插入缝".to_string(),
            crate::page_ref_state::ActivationTarget::Card(card) => {
                format!("当前目标：卡片 {}", &card.reference_id[..card.reference_id.len().min(8)])
            }
        };
        ui.horizontal(|ui| {
            ui.label(target_text);
            if ui.button("粘贴").clicked() {
                actions.push(CanonicalAction::Paste);
            }
            if *self.index.canonical_target.current() != crate::page_ref_state::ActivationTarget::None
                && ui.button("清除目标").clicked()
            {
                actions.push(CanonicalAction::ClearTarget);
            }
        });
        ui.separator();

        // Pickers render above the list; opening or cancelling
        // them never touches the target (spec SS3.5).
        if self.index.canonical_pick_open {
            self.canonical_pick_panel(ui, modules, &stored_entries, actions);
        }
        if let Some(entry_id) = self.index.canonical_replace_for.clone() {
            self.canonical_replace_panel(ui, &entry_id, modules, &stored_entries, actions);
        }
        if let Some(entry_id) = self.index.canonical_version_for.clone() {
            self.canonical_version_panel(ui, &entry_id, &stored_entries, actions);
        }

        let list_id = self.canonical_list_id();
        egui::ScrollArea::vertical()
            .id_salt("canonical-entry-list")
            .show(ui, |ui| {
                for i in 0..=cards.len() {
                    // Seam i sits before card i (the last seam
                    // trails the list). Its anchor is the
                    // neighbouring entry IDs, never the index i.
                    let before = if i == 0 {
                        None
                    } else {
                        Some(canonical_entry_id(&cards[i - 1].stored))
                    };
                    let after = if i < cards.len() {
                        Some(canonical_entry_id(&cards[i].stored))
                    } else {
                        None
                    };
                    self.canonical_seam_ui(ui, &list_id, before, after, actions);
                    if i == cards.len() {
                        break;
                    }
                    let card = &cards[i];
                    let entry_id = canonical_entry_id(&card.stored);
                    let is_active_card = matches!(
                        self.index.canonical_target.current(),
                        crate::page_ref_state::ActivationTarget::Card(card) if card.reference_id == entry_id
                    );
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let title = format!("{} · {}", card.module_name, {
                                if card.version_number.is_empty() {
                                    "草稿".to_string()
                                } else {
                                    format!("v{}", card.version_number)
                                }
                            });
                            let title_text = if is_active_card {
                                egui::RichText::new(title).strong().color(palette_color(ACCENT_DEEP))
                            } else {
                                egui::RichText::new(title).strong()
                            };
                            if ui.selectable_label(is_active_card, title_text).clicked() {
                                actions.push(CanonicalAction::ActivateCard(entry_id.clone()));
                            }
                            if card.missing_translation {
                                chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                            }
                            ui.label(format!("{} 页", card.page_count));
                        });
                        for title in &card.page_titles {
                            ui.label(format!("· {title}"));
                        }
                        ui.horizontal(|ui| {
                            // The policy toggle: the label is the
                            // stored policy (the resolved read
                            // never rewrites it), the lock target
                            // is the presented version.
                            let policy_label = if card.is_latest { "保持最新" } else { "版本锁定" };
                            if ui.button(policy_label).clicked() {
                                actions.push(CanonicalAction::TogglePolicy(i));
                            }
                            if ui.small_button("↑").clicked() {
                                actions.push(CanonicalAction::MoveEntry(i, true));
                            }
                            if ui.small_button("↓").clicked() {
                                actions.push(CanonicalAction::MoveEntry(i, false));
                            }
                            if ui.button("模块更换").clicked() {
                                actions.push(CanonicalAction::OpenReplace(entry_id.clone()));
                            }
                            if ui.button("更换版本").clicked() {
                                actions.push(CanonicalAction::OpenVersion(entry_id.clone()));
                            }
                            if ui.button("复制").clicked() {
                                actions.push(CanonicalAction::CopyEntry(entry_id.clone()));
                            }
                            if ui.button("剪切").clicked() {
                                actions.push(CanonicalAction::CutEntry(entry_id.clone()));
                            }
                            if ui.button("删除").clicked() {
                                actions.push(CanonicalAction::DeleteEntry(i));
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
                if cards.is_empty() {
                    ui.label("暂无条目：点击任意插入缝上的 ＋ 选择模块加入。");
                }
            });
    }

    /// One insertion seam (spec SS3.1): the circular + and the
    /// seam body are two different interaction zones — the +
    /// opens the module picker for this position, the body only
    /// activates the position as the paste/insert target.
    fn canonical_seam_ui(
        &self,
        ui: &mut egui::Ui,
        list_id: &crate::page_ref_state::ListId,
        before: Option<String>,
        after: Option<String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let anchor = crate::page_ref_state::SeamAnchor {
            list: list_id.clone(),
            before: before.clone(),
            after: after.clone(),
        };
        let active = matches!(
            self.index.canonical_target.current(),
            crate::page_ref_state::ActivationTarget::Seam(current) if *current == anchor
        );
        ui.horizontal(|ui| {
            if ui.small_button("＋").clicked() {
                // The + claims its own seam as the insertion
                // position and opens the picker; the position is
                // kept through the whole pick flow (spec SS3.5).
                actions.push(CanonicalAction::ActivateSeam {
                    before: before.clone(),
                    after: after.clone(),
                });
                actions.push(CanonicalAction::OpenPick);
            }
            let width = (ui.available_width() - 8.0).max(24.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::click());
            let color = if active {
                palette_color(ACCENT_DEEP)
            } else {
                ui.visuals().weak_text_color()
            };
            ui.painter().line_segment(
                [rect.left_center(), rect.right_center()],
                egui::Stroke::new(if active { 2.0 } else { 1.0 }, color),
            );
            if response.clicked() {
                actions.push(CanonicalAction::ActivateSeam { before, after });
            }
        });
    }

    /// The seam-initiated module picker (the #30 pick form's
    /// canonical counterpart): multi-select in pick order;
    /// confirmation inserts the chosen modules at the seam.
    fn canonical_pick_panel(
        &self,
        ui: &mut egui::Ui,
        modules: &[Value],
        stored_entries: &[Value],
        actions: &mut Vec<CanonicalAction>,
    ) {
        let present: Vec<String> = stored_entries
            .iter()
            .map(canonical_entry_module_id)
            .collect();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("选择要插入的模块（按点击顺序插入）").strong());
            for module in modules {
                let module_id = s(module, "id");
                if present.contains(&module_id) {
                    continue;
                }
                let order = self
                    .index
                    .canonical_pick_selection
                    .iter()
                    .position(|m| *m == module_id);
                let label = match order {
                    Some(pos) => format!("{}. {}", pos + 1, s(module, "name")),
                    None => s(module, "name"),
                };
                if ui
                    .selectable_label(order.is_some(), label)
                    .clicked()
                {
                    actions.push(CanonicalAction::TogglePickModule(module_id));
                }
            }
            ui.horizontal(|ui| {
                if ui.button("确认插入").clicked() {
                    actions.push(CanonicalAction::ConfirmPick);
                }
                if ui.button("取消").clicked() {
                    actions.push(CanonicalAction::CancelPick);
                }
            });
        });
        ui.add_space(6.0);
    }

    /// Module replacement (single-select): the replacement lands
    /// on the chosen module's latest formal version, or on a
    /// specific formal version picked here (the #31 drill-in's
    /// canonical counterpart).
    fn canonical_replace_panel(
        &self,
        ui: &mut egui::Ui,
        entry_id: &str,
        modules: &[Value],
        stored_entries: &[Value],
        actions: &mut Vec<CanonicalAction>,
    ) {
        let current_module = stored_entries
            .iter()
            .find(|e| canonical_entry_id(e) == entry_id)
            .map(canonical_entry_module_id)
            .unwrap_or_default();
        let present: Vec<String> = stored_entries
            .iter()
            .map(canonical_entry_module_id)
            .collect();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("模块更换（单选）").strong());
            for module in modules {
                let module_id = s(module, "id");
                if module_id == current_module || present.contains(&module_id) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(s(module, "name"));
                    if ui.button("换为此模块（最新版）").clicked() {
                        actions.push(CanonicalAction::ReplaceWith {
                            entry_id: entry_id.to_string(),
                            module_id: module_id.clone(),
                            version_id: None,
                        });
                    }
                });
                if let Some(detail) = self
                    .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                    .ok()
                {
                    let versions = detail
                        .get("versions")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    for version in versions.iter().filter(|v| s(v, "kind") == "formal") {
                        if ui
                            .small_button(format!("换为 v{}", s(version, "number")))
                            .clicked()
                        {
                            actions.push(CanonicalAction::ReplaceWith {
                                entry_id: entry_id.to_string(),
                                module_id: module_id.clone(),
                                version_id: Some(s(version, "id")),
                            });
                        }
                    }
                }
            }
            if ui.button("取消").clicked() {
                actions.push(CanonicalAction::ClosePickers);
            }
        });
        ui.add_space(6.0);
    }

    /// Version change (the #31带条 form's canonical counterpart):
    /// formal versions only; the landing rule decides the policy.
    fn canonical_version_panel(
        &self,
        ui: &mut egui::Ui,
        entry_id: &str,
        stored_entries: &[Value],
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(entry) = stored_entries
            .iter()
            .find(|e| canonical_entry_id(e) == entry_id)
        else {
            return;
        };
        let module_id = canonical_entry_module_id(entry);
        let current_version = s(entry, "version_id");
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("更换版本（正式版）").strong());
            if let Some(detail) = self
                .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                .ok()
            {
                let versions = detail
                    .get("versions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for version in versions.iter().filter(|v| s(v, "kind") == "formal") {
                    let version_id = s(version, "id");
                    let label = format!(
                        "v{}{}",
                        s(version, "number"),
                        if version_id == current_version { "（当前）" } else { "" }
                    );
                    if ui.button(label).clicked() {
                        actions.push(CanonicalAction::ChangeVersion {
                            entry_id: entry_id.to_string(),
                            version_id,
                        });
                    }
                }
            }
            if ui.button("取消").clicked() {
                actions.push(CanonicalAction::ClosePickers);
            }
        });
        ui.add_space(6.0);
    }

    /// The history face (#20.1.3's canonical counterpart): commit
    /// list, then a read-only resolved read of one commit through
    /// the same chain as the working face (ruling 2026-12-06
    /// 00:16 — a trashed fixed target lands on the latest formal
    /// here too, so published content can drift with deletions).
    fn canonical_history_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let branch = self.index.canonical_branch.clone();
        let lang = self.index.canonical_lang.clone();
        let open = self.index.canonical_history.clone().unwrap_or_default();
        if open.is_empty() {
            let commits = self
                .call_work(
                    "GET",
                    &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
                    None,
                )
                .ok()
                .and_then(|v| v.get("commits").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            ui.label(format!("历史提交（{}）", commits.len()));
            egui::ScrollArea::vertical()
                .id_salt("canonical-commit-list")
                .show(ui, |ui| {
                    for commit in &commits {
                        let commit_id = s(commit, "id");
                        let label = format!(
                            "{} · {}",
                            s(commit, "message"),
                            &commit_id[..commit_id.len().min(8)]
                        );
                        if ui.selectable_label(false, label).clicked() {
                            actions.push(CanonicalAction::OpenHistory(commit_id));
                        }
                    }
                });
            return;
        }
        ui.horizontal(|ui| {
            if text_action(ui, "‹ 返回历史列表", palette_color(ACCENT_DEEP), 13.0) {
                actions.push(CanonicalAction::CloseHistory);
            }
            if ui.button("发布此提交到钉板").clicked() {
                actions.push(CanonicalAction::PublishPins(open.clone()));
            }
        });
        ui.separator();
        let mut path = format!("/v1/module-indexes/{index_id}/commits/{open}");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let entries = self
            .call_work("GET", &path, None)
            .ok()
            .and_then(|v| v.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("canonical-history-entries")
            .show(ui, |ui| {
                for entry in &entries {
                    let module_id = canonical_entry_module_id(entry);
                    let name = module_names
                        .get(&module_id)
                        .cloned()
                        .unwrap_or(module_id);
                    let number = self
                        .call_work(
                            "GET",
                            &format!("/v1/module-versions/{}", s(entry, "version_id")),
                            None,
                        )
                        .ok()
                        .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                        .unwrap_or_default();
                    let policy = if canonical_policy_is_latest(&s(entry, "policy_json")) {
                        "保持最新"
                    } else {
                        "版本锁定"
                    };
                    ui.label(format!("{name} · v{number} · {policy}"));
                }
            });
    }

    /// The pin board (the published face): the frozen set beside
    /// its entries resolved through the unified chain, so drift
    /// after deletions/consumptions is visible, never hidden.
    fn canonical_pins_face(
        &mut self,
        ui: &mut egui::Ui,
        index_id: &str,
        module_names: &std::collections::HashMap<String, String>,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let lang = self.index.canonical_lang.clone();
        let mut path = format!("/v1/module-indexes/{index_id}/pins");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let pins = self.call_work("GET", &path, None).ok();
        let pin_set = pins
            .as_ref()
            .and_then(|p| p.get("pin_set").cloned())
            .unwrap_or(Value::Null);
        let entries = pins
            .as_ref()
            .and_then(|p| p.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        if pin_set.is_null() {
            ui.label("尚未发布到钉板。");
            let branch = self.index.canonical_branch.clone();
            let head_commit_id = self
                .call_work("GET", &format!("/v1/module-indexes/{index_id}/branches/{branch}"), None)
                .ok()
                .and_then(|h| h.get("head").map(|c| s(c, "id")))
                .unwrap_or_default();
            if !head_commit_id.is_empty() && ui.button("发布当前头部").clicked() {
                actions.push(CanonicalAction::PublishPins(head_commit_id));
            }
            return;
        }
        ui.horizontal(|ui| {
            let commit_id = s(&pin_set, "commit_id");
            ui.label(format!(
                "钉板提交 {}",
                &commit_id[..commit_id.len().min(8)]
            ));
            if ui.button("清除钉板").clicked() {
                actions.push(CanonicalAction::ClearPins);
            }
        });
        ui.separator();
        let frozen = pin_set
            .get("pins")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("canonical-pin-entries")
            .show(ui, |ui| {
                for (i, entry) in entries.iter().enumerate() {
                    let module_id = canonical_entry_module_id(entry);
                    let name = module_names
                        .get(&module_id)
                        .cloned()
                        .unwrap_or(module_id);
                    let number = self
                        .call_work(
                            "GET",
                            &format!("/v1/module-versions/{}", s(entry, "version_id")),
                            None,
                        )
                        .ok()
                        .and_then(|v| v.get("version").map(|ver| s(ver, "number")))
                        .unwrap_or_default();
                    let frozen_id = frozen
                        .get(i)
                        .map(|p| s(p, "version_id"))
                        .unwrap_or_default();
                    let drift = if frozen_id == s(entry, "version_id") {
                        String::new()
                    } else {
                        "（已随解析链漂移）".to_string()
                    };
                    ui.label(format!("{name} · v{number}{drift}"));
                }
            });
    }

    /// The selected index's stored + resolved head entries,
    /// refetched for action application.
    fn canonical_head_entries(&self, index_id: &str) -> (Vec<Value>, Vec<Value>) {
        let branch = self.index.canonical_branch.clone();
        let head = self
            .call_work("GET", &format!("/v1/module-indexes/{index_id}/branches/{branch}"), None)
            .ok();
        (
            head.as_ref()
                .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
                .unwrap_or_default(),
            head.as_ref()
                .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
                .unwrap_or_default(),
        )
    }

    fn canonical_apply_actions(&mut self, actions: Vec<CanonicalAction>, _indexes: &[Value], _modules: &[Value]) {
        for action in actions {
            match action {
                CanonicalAction::BackToWall => {
                    // Leaving the workspace clears the target
                    // (spec SS3.5); the clipboard, being app
                    // level, is not this face's to clear (SS6.1).
                    self.index.canonical_workspace = false;
                    self.index.canonical_selected_id = None;
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                    self.index.canonical_target.leave_workspace();
                    self.index.canonical_pick_open = false;
                    self.index.canonical_replace_for = None;
                    self.index.canonical_version_for = None;
                }
                CanonicalAction::SelectIndex(id) => {
                    if self.index.canonical_selected_id.as_deref() != Some(id.as_str()) {
                        self.index.canonical_selected_id = Some(id);
                        self.index.canonical_target.leave_workspace();
                        self.index.canonical_history = None;
                        self.index.canonical_pins_open = false;
                        self.index.canonical_pick_open = false;
                        self.index.canonical_replace_for = None;
                        self.index.canonical_version_for = None;
                    }
                }
                CanonicalAction::CreateIndex => {
                    let name = self.index.canonical_new_name.trim().to_string();
                    if name.is_empty() {
                        self.msg = "请先填写索引名称".to_string();
                    } else {
                        match self.call_work("POST", "/v1/module-indexes", Some(json!({ "name": name }))) {
                            Ok(v) => {
                                let id = v.get("index").map(|ix| s(ix, "id")).unwrap_or_default();
                                self.index.canonical_new_name.clear();
                                if !id.is_empty() {
                                    self.index.canonical_selected_id = Some(id);
                                    self.index.canonical_target.leave_workspace();
                                }
                                self.msg = "索引已创建".to_string();
                            }
                            Err(e) => self.msg = format!("创建索引失败：{e}"),
                        }
                    }
                }
                CanonicalAction::SetLang(language) => {
                    // Presentation only: a language switch never
                    // writes a commit.
                    self.index.canonical_lang = language;
                }
                CanonicalAction::OpenWorkFace => {
                    self.index.canonical_history = None;
                    self.index.canonical_pins_open = false;
                }
                CanonicalAction::OpenHistoryList => {
                    self.index.canonical_history = Some(String::new());
                    self.index.canonical_pins_open = false;
                }
                CanonicalAction::OpenPinsFace => {
                    self.index.canonical_pins_open = true;
                    self.index.canonical_history = None;
                }
                CanonicalAction::ActivateSeam { before, after } => {
                    let anchor = crate::page_ref_state::SeamAnchor {
                        list: self.canonical_list_id(),
                        before,
                        after,
                    };
                    self.index.canonical_target.activate_seam(anchor);
                }
                CanonicalAction::ActivateCard(entry_id) => {
                    let list = self.canonical_list_id();
                    self.index.canonical_target.activate_card(list, entry_id);
                }
                CanonicalAction::ClearTarget => {
                    self.index.canonical_target.clear();
                }
                CanonicalAction::TogglePolicy(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, resolved) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let pairs = canonical_pair_entries(&stored, &resolved);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[i] = canonical_toggled_entry(&pairs[i].0, &pairs[i].1);
                    self.canonical_commit_entries(&index_id, rows, "切换条目策略");
                }
                CanonicalAction::MoveEntry(i, up) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() || (up && i == 0) || (!up && i + 1 >= stored.len()) {
                        continue;
                    }
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    if up {
                        rows.swap(i, i - 1);
                    } else {
                        rows.swap(i, i + 1);
                    }
                    self.canonical_commit_entries(&index_id, rows, "调整条目顺序");
                }
                CanonicalAction::DeleteEntry(i) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    if i >= stored.len() {
                        continue;
                    }
                    let removed_id = canonical_entry_id(&stored[i]);
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows.remove(i);
                    if self.canonical_commit_entries(&index_id, rows, "删除条目") {
                        let list = self.canonical_list_id();
                        self.index.canonical_target.reference_deleted(&list, &removed_id);
                    }
                }
                CanonicalAction::OpenReplace(entry_id) => {
                    self.index.canonical_replace_for = Some(entry_id);
                    self.index.canonical_version_for = None;
                    self.index.canonical_pick_open = false;
                }
                CanonicalAction::OpenVersion(entry_id) => {
                    self.index.canonical_version_for = Some(entry_id);
                    self.index.canonical_replace_for = None;
                    self.index.canonical_pick_open = false;
                }
                CanonicalAction::ClosePickers => {
                    self.index.canonical_replace_for = None;
                    self.index.canonical_version_for = None;
                }
                CanonicalAction::OpenPick => {
                    self.index.canonical_target.picker_opened();
                    self.index.canonical_pick_open = true;
                    self.index.canonical_pick_selection.clear();
                    self.index.canonical_replace_for = None;
                    self.index.canonical_version_for = None;
                }
                CanonicalAction::TogglePickModule(module_id) => {
                    if module_id.is_empty() {
                        continue;
                    }
                    let selection = &mut self.index.canonical_pick_selection;
                    if let Some(pos) = selection.iter().position(|m| *m == module_id) {
                        selection.remove(pos);
                    } else {
                        selection.push(module_id);
                    }
                }
                CanonicalAction::CancelPick => {
                    // Cancelling the picker keeps the insertion
                    // position (spec SS3.5).
                    self.index.canonical_target.picker_cancelled();
                    self.index.canonical_pick_open = false;
                    self.index.canonical_pick_selection.clear();
                }
                CanonicalAction::ConfirmPick => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let list_id = self.canonical_list_id();
                    let anchor = match self.index.canonical_target.current() {
                        crate::page_ref_state::ActivationTarget::Seam(anchor) if anchor.list == list_id => anchor.clone(),
                        _ => {
                            self.msg = "插入失败：没有激活的插入缝".to_string();
                            continue;
                        }
                    };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let entry_ids: Vec<String> = stored.iter().map(canonical_entry_id).collect();
                    let at = match anchor.resolve_for_copy(&entry_ids) {
                        crate::page_ref_state::AnchorResolution::Exact(at)
                        | crate::page_ref_state::AnchorResolution::Degraded(at) => at,
                        crate::page_ref_state::AnchorResolution::Invalid => {
                            // Both anchors gone: fail, keep the
                            // target and the picker (SS3.4/SS3.5).
                            self.msg = "插入失败：锚点已失效，请重新选择位置".to_string();
                            continue;
                        }
                    };
                    let present: Vec<String> = stored.iter().map(canonical_entry_module_id).collect();
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    let mut inserted = 0usize;
                    let mut skipped: Vec<String> = Vec::new();
                    for module_id in self.index.canonical_pick_selection.clone() {
                        if present.contains(&module_id) {
                            skipped.push(module_id);
                            continue;
                        }
                        let detail = self
                            .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                            .ok();
                        let versions = detail
                            .as_ref()
                            .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                            .unwrap_or_default();
                        let Some(latest) = canonical_latest_formal(&versions) else {
                            skipped.push(module_id);
                            continue;
                        };
                        let language = if !self.index.canonical_lang.is_empty() {
                            self.index.canonical_lang.clone()
                        } else {
                            self.call_work("GET", &format!("/v1/module-versions/{latest}"), None)
                                .ok()
                                .and_then(|v| {
                                    v.get("languages")
                                        .and_then(Value::as_array)
                                        .and_then(|ls| ls.first())
                                        .map(|l| s(l, "language"))
                                })
                                .unwrap_or_default()
                        };
                        if language.is_empty() {
                            skipped.push(module_id);
                            continue;
                        }
                        let Some(entry) = canonical_landing_entry(&versions, &latest, &language) else {
                            skipped.push(module_id);
                            continue;
                        };
                        rows.insert(at + inserted, entry);
                        inserted += 1;
                    }
                    if inserted == 0 {
                        self.msg = "没有可插入的模块（已在索引中或暂无正式版）".to_string();
                        continue;
                    }
                    if self.canonical_commit_entries(&index_id, rows, "插入条目") {
                        // A successful insert consumes the
                        // insertion position (spec SS3.5).
                        self.index.canonical_pick_open = false;
                        self.index.canonical_pick_selection.clear();
                        self.index.canonical_target.insert_succeeded();
                        if !skipped.is_empty() {
                            self.msg = format!("已插入 {inserted} 个模块，跳过 {} 个", skipped.len());
                        }
                    }
                }
                CanonicalAction::ReplaceWith {
                    entry_id,
                    module_id,
                    version_id,
                } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else { continue };
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                        .ok();
                    let versions = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let chosen = version_id.or_else(|| canonical_latest_formal(&versions));
                    let Some(chosen) = chosen else {
                        self.msg = "更换失败：目标模块暂无正式版".to_string();
                        continue;
                    };
                    let Some(mut row) = canonical_landing_entry(&versions, &chosen, &s(&stored[pos], "language")) else {
                        self.msg = "更换失败：所选版本不是正式版".to_string();
                        continue;
                    };
                    // The slot keeps its identity: the payload is
                    // patched to carry the same entry_id (and the
                    // new module/version), never rebuilt (line O).
                    row["entry_json"] = json!(json!({
                        "entry_id": entry_id,
                        "module_id": module_id,
                        "version_id": chosen,
                    }).to_string());
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[pos] = row;
                    if self.canonical_commit_entries(&index_id, rows, "更换条目模块") {
                        self.index.canonical_replace_for = None;
                    }
                }
                CanonicalAction::ChangeVersion { entry_id, version_id } => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    let (stored, _) = self.canonical_head_entries(&index_id);
                    let Some(pos) = stored.iter().position(|e| canonical_entry_id(e) == entry_id) else { continue };
                    let module_id = canonical_entry_module_id(&stored[pos]);
                    let detail = self
                        .call_work("GET", &format!("/v1/modules/{module_id}"), None)
                        .ok();
                    let versions = detail
                        .as_ref()
                        .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let Some(latest) = canonical_latest_formal(&versions) else { continue };
                    // The landing rule: the latest formal follows
                    // latest; anything older pins (fixed-purity:
                    // the picker only offers formals).
                    let policy = if version_id == latest {
                        "{\"mode\":\"latest\"}"
                    } else {
                        "{\"mode\":\"locked\"}"
                    };
                    let mut row = canonical_commit_row(&stored[pos]);
                    row["version_id"] = json!(version_id);
                    row["policy_json"] = json!(policy);
                    row["entry_json"] = json!(canonical_patch_payload_version(&s(&stored[pos], "entry_json"), &version_id));
                    let mut rows: Vec<Value> = stored.iter().map(canonical_commit_row).collect();
                    rows[pos] = row;
                    if self.canonical_commit_entries(&index_id, rows, "更换条目版本") {
                        self.index.canonical_version_for = None;
                    }
                }
                CanonicalAction::OpenHistory(commit_id) => {
                    self.index.canonical_history = Some(commit_id);
                }
                CanonicalAction::CloseHistory => {
                    self.index.canonical_history = Some(String::new());
                }
                CanonicalAction::PublishPins(commit_id) => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work(
                        "POST",
                        &format!("/v1/module-indexes/{index_id}/pins"),
                        Some(json!({ "commit_id": commit_id })),
                    ) {
                        Ok(_) => self.msg = "已发布到钉板".to_string(),
                        Err(e) => self.msg = format!("发布失败：{e}"),
                    }
                }
                CanonicalAction::ClearPins => {
                    let Some(index_id) = self.index.canonical_selected_id.clone() else { continue };
                    match self.call_work("DELETE", &format!("/v1/module-indexes/{index_id}/pins"), None) {
                        Ok(_) => self.msg = "钉板已清除".to_string(),
                        Err(e) => self.msg = format!("清除钉板失败：{e}"),
                    }
                }
                CanonicalAction::Paste => {
                    self.canonical_service_paste();
                }
                CanonicalAction::CopyEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.index.canonical_target.activate_card(list, entry_id);
                    self.canonical_service_copy();
                }
                CanonicalAction::CutEntry(entry_id) => {
                    let list = self.canonical_list_id();
                    self.index.canonical_target.activate_card(list, entry_id);
                    self.canonical_service_cut();
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// SERVICE SEAM — the unified page-reference operation service
// (spec SS12) is built by a parallel line as a new module:
// Target Manager / Clipboard Manager / Page Reference Operation
// Service / Transaction Layer / History Manager. Copy, cut and
// paste business logic lives there and ONLY there (spec SS8.3:
// every entry point calls the one service). This face owns the
// activation-target state semantics above; the three functions
// below are the single, marked hand-off points. When the
// service lands, replace their bodies with service calls — the
// UI call sites do not change. Until then they report the seam
// honestly and honour the state rules that are already this
// face's to honour: a paste with no target fails (spec SS5),
// and an unexecuted paste never consumes the target (SS5.2).
// ---------------------------------------------------------------------------

impl App {
    fn canonical_service_copy(&mut self) {
        self.msg = "复制待统一操作服务接入（剪贴板为应用级状态，规范 §四）".to_string();
    }

    fn canonical_service_cut(&mut self) {
        self.msg = "剪切待统一操作服务接入（剪贴板为应用级状态，规范 §四）".to_string();
    }

    fn canonical_service_paste(&mut self) {
        let Some(index_id) = self.index.canonical_selected_id.clone() else { return };
        let plan = crate::page_ref_state::resolve_paste_target(
            self.index.canonical_target.current(),
            crate::page_ref_state::WorkspaceKind::Index,
        );
        if matches!(plan, crate::page_ref_state::PasteTargetPlan::NoTarget) {
            // Spec SS5, last row: no target, paste fails — never
            // a default append to the end of the list.
            self.msg = "粘贴失败：没有激活的插入位置或卡片（规范 §五：不默认追加到末尾）".to_string();
            return;
        }
        let (stored, _) = self.canonical_head_entries(&index_id);
        let list_id = self.canonical_list_id();
        match canonical_paste_position(&stored, self.index.canonical_target.current(), &list_id) {
            None => {
                self.msg = "粘贴失败：激活目标已失效（规范 §3.4）".to_string();
            }
            Some(_) => {
                self.msg = "粘贴待统一操作服务接入（目标位置已按规范 §五解析，激活目标保留）".to_string();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, version: &str, policy: &str) -> Value {
        json!({
            "version_id": version,
            "language": "zh",
            "policy_json": policy,
            "entry_json": format!("{{\"entry_id\":\"{id}\",\"module_id\":\"m1\",\"version_id\":\"{version}\"}}"),
        })
    }

    fn versions_fixture() -> Vec<Value> {
        vec![
            json!({ "id": "v1", "kind": "formal", "number": "1.0.0" }),
            json!({ "id": "v2", "kind": "formal", "number": "1.1.0" }),
            json!({ "id": "v3", "kind": "draft", "number": null }),
        ]
    }

    #[test]
    fn toggle_lock_pins_the_presented_version() {
        // Ruling 2026-12-06 00:18: locking pins the version the
        // resolved read presents in the presentation language —
        // here the stored entry points at v1 (its stored
        // language's latest) while the English presentation
        // resolved to v9; the lock must land on v9.
        let stored = entry("e1", "v1", "{\"mode\":\"latest\"}");
        let resolved = entry("e1", "v9", "{\"mode\":\"latest\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "version_id"), "v9");
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"locked\"}");
        // Identity survives: the payload still carries e1.
        assert_eq!(canonical_entry_id(&row), "e1");
        assert!(s(&row, "entry_json").contains("\"version_id\":\"v9\""));
    }

    #[test]
    fn toggle_unlock_releases_to_latest_keeping_the_anchor() {
        let stored = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let resolved = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let row = canonical_toggled_entry(&stored, &resolved);
        assert_eq!(s(&row, "policy_json"), "{\"mode\":\"latest\"}");
        assert_eq!(s(&row, "version_id"), "v1", "unlock never moves the stored anchor");
        assert_eq!(canonical_entry_id(&row), "e1");
    }

    #[test]
    fn missing_translation_mark_is_shared_by_both_fallback_kinds() {
        // Ruling 2026-12-06 00:19: a fixed version lacking the
        // language and a latest entry with no version in the
        // language both surface through the same predicate.
        let fixed_landed_elsewhere = entry("e1", "v1", "{\"mode\":\"locked\"}");
        let mut fixed_landed_elsewhere = fixed_landed_elsewhere;
        fixed_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&fixed_landed_elsewhere, "en"));
        let latest_landed_elsewhere = entry("e2", "v2", "{\"mode\":\"latest\"}");
        let mut latest_landed_elsewhere = latest_landed_elsewhere;
        latest_landed_elsewhere["language"] = json!("zh");
        assert!(canonical_missing_translation(&latest_landed_elsewhere, "en"));
        let landed = entry("e3", "v3", "{\"mode\":\"latest\"}");
        let mut landed = landed;
        landed["language"] = json!("en");
        assert!(!canonical_missing_translation(&landed, "en"));
        assert!(!canonical_missing_translation(&landed, ""));
    }

    #[test]
    fn commit_row_carries_the_entry_id_verbatim() {
        let stored = entry("e-stable", "v1", "{\"mode\":\"latest\"}");
        let row = canonical_commit_row(&stored);
        assert_eq!(canonical_entry_id(&row), "e-stable");
        assert_eq!(s(&row, "entry_json"), s(&stored, "entry_json"));
    }

    #[test]
    fn seam_anchor_resolution_follows_spec_3_4() {
        // Spec SS3.4 (copy side) + SS14 F, through the shared
        // state layer's SeamAnchor exactly as ConfirmPick uses it.
        use crate::page_ref_state::{AnchorResolution, SeamAnchor};
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let anchor = |before: Option<&str>, after: Option<&str>| SeamAnchor {
            list: canonical_list_id_for("ix", "main"),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        assert_eq!(anchor(Some("a"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Exact(1));
        assert!(matches!(anchor(Some("gone"), Some("b")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "before gone: land before the after-anchor");
        assert!(matches!(anchor(Some("a"), Some("gone")).resolve_for_copy(&ids), AnchorResolution::Degraded(1)), "after gone: land after the before-anchor");
        assert_eq!(anchor(Some("gone"), Some("also-gone")).resolve_for_copy(&ids), AnchorResolution::Invalid);
        assert_eq!(anchor(None, Some("a")).resolve_for_copy(&ids), AnchorResolution::Exact(0), "head seam");
        assert_eq!(anchor(Some("c"), None).resolve_for_copy(&ids), AnchorResolution::Exact(3), "tail seam");
        assert_eq!(anchor(None, None).resolve_for_copy(&[]), AnchorResolution::Exact(0), "empty list seam");
        // Cut side is strict (SS3.4): any anchor loss is invalid.
        assert_eq!(anchor(Some("gone"), Some("b")).resolve_for_cut(&ids), AnchorResolution::Invalid);
    }

    #[test]
    fn paste_position_composes_plan_and_anchor() {
        // Spec SS5 + SS14 B: seam -> its position, card -> right
        // after it, no target -> failure (never append).
        use crate::page_ref_state::{ActivationTarget, CardTarget, SeamAnchor};
        let entries = vec![entry("a", "v1", "{}"), entry("b", "v1", "{}")];
        let list = canonical_list_id_for("ix", "main");
        assert_eq!(canonical_paste_position(&entries, &ActivationTarget::None, &list), None);
        let card = ActivationTarget::Card(CardTarget { list: list.clone(), reference_id: "a".to_string() });
        assert_eq!(canonical_paste_position(&entries, &card, &list), Some(1));
        let seam = ActivationTarget::Seam(SeamAnchor {
            list: list.clone(),
            before: Some("a".to_string()),
            after: Some("b".to_string()),
        });
        assert_eq!(canonical_paste_position(&entries, &seam, &list), Some(1));
        let foreign = ActivationTarget::Card(CardTarget {
            list: canonical_list_id_for("other", "main"),
            reference_id: "a".to_string(),
        });
        assert_eq!(canonical_paste_position(&entries, &foreign, &list), None, "another list's target is no target here");
    }

    #[test]
    fn target_manager_lifecycle_as_used_by_this_face() {
        // Spec SS3.2/SS3.5 + SS14 A, through the manager this
        // face holds: one mutex target; card replaces seam;
        // deleting the targeted entry clears it; leaving the
        // workspace clears it; picker hooks keep it.
        use crate::page_ref_state::{ActivationTarget, SeamAnchor, TargetManager};
        let list = canonical_list_id_for("ix", "main");
        let mut target = TargetManager::new();
        target.activate_seam(SeamAnchor { list: list.clone(), before: None, after: Some("a".to_string()) });
        assert!(matches!(target.current(), ActivationTarget::Seam(_)));
        target.picker_opened();
        target.picker_cancelled();
        assert!(matches!(target.current(), ActivationTarget::Seam(_)), "the pick flow never clears the position");
        target.activate_card(list.clone(), "a");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "card click replaces the seam");
        target.reference_deleted(&list, "other");
        assert!(matches!(target.current(), ActivationTarget::Card(_)), "unrelated removal keeps the target");
        target.reference_deleted(&list, "a");
        assert_eq!(target.current(), &ActivationTarget::None, "deleting the targeted entry clears it");
        target.activate_card(list.clone(), "a");
        target.leave_workspace();
        assert_eq!(target.current(), &ActivationTarget::None);
    }

    #[test]
    fn landing_rule_latest_follows_and_older_pins() {
        let versions = versions_fixture();
        let at_latest = canonical_landing_entry(&versions, "v2", "zh").unwrap();
        assert_eq!(s(&at_latest, "policy_json"), "{\"mode\":\"latest\"}");
        let at_older = canonical_landing_entry(&versions, "v1", "zh").unwrap();
        assert_eq!(s(&at_older, "policy_json"), "{\"mode\":\"locked\"}");
        assert!(canonical_landing_entry(&versions, "v3", "zh").is_none(), "drafts are never a landing (fixed-purity)");
    }

    #[test]
    fn pairing_follows_entry_id_not_position() {
        let stored = vec![entry("a", "v1", "{}"), entry("b", "v2", "{}")];
        let resolved = vec![entry("b", "v2", "{}"), entry("a", "v1", "{}")];
        let pairs = canonical_pair_entries(&stored, &resolved);
        assert_eq!(canonical_entry_id(&pairs[0].1), "a");
        assert_eq!(canonical_entry_id(&pairs[1].1), "b");
    }
}
