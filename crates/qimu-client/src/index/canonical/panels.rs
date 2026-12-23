//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// The index-level management dialog (line DF4, gap G4),
    /// drawn as one of this face's inline group panels, in the
    /// pick panels' idiom — except Delete, which since line
    /// US is the standard modal confirmation (modal_kit::
    /// confirm) and never reaches the group frame. The dialog
    /// state is taken out for the draw (its text drafts are
    /// edited in place) and put back unless the draw dismissed
    /// it; the confirm actions run afterwards in
    /// `canonical_apply_actions` and read the restored state.
    pub(super) fn canonical_index_manage_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut manage) = self.index.canonical_index_manage.take() else {
            return;
        };
        let mut keep = true;
        if manage.kind == CanonicalIndexManageKind::Delete {
            // The delete confirmation is the standard
            // confirmation dialog (line US, user ruling
            // 2026-12-06 21:43): a modern modal through
            // modal_kit::confirm, not a panel standing in
            // the wall. Since ruling 2026-12-21 the delete
            // is a soft delete into the bin — the body and
            // the confirm button say 移入回收站， the module
            // delete confirmation's caliber; the
            // irreversible wording now lives only on the
            // bin's own purge confirm. The confirm runs
            // the standing ConfirmDeleteIndex action, and
            // every dismissal (cancel, ×, backdrop, Esc)
            // lands on the CancelIndexManage outcome the
            // inline form's 取消 produced.
            let title = if manage.delete_ids.len() > 1 {
                format!("删除选中的 {} 个索引？", manage.delete_ids.len())
            } else {
                format!("删除索引「{}」？", manage.name)
            };
            let body = format!(
                "{}{}",
                tr("索引将移到回收站，可从回收站恢复。"),
                tr("被引用的模块与版本不受影响。")
            );
            match crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canonical-index-delete"),
                crate::modal_kit::ConfirmSpec::danger(
                    &title,
                    &body,
                    tr("移入回收站"),
                ),
            ) {
                crate::modal_kit::ConfirmOutcome::Confirmed => {
                    actions.push(CanonicalAction::ConfirmDeleteIndex);
                }
                crate::modal_kit::ConfirmOutcome::Cancelled => {
                    actions.push(CanonicalAction::CancelIndexManage);
                    keep = false;
                }
                _ => {}
            }
            if keep {
                self.index.canonical_index_manage = Some(manage);
            }
            return;
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            match manage.kind {
                CanonicalIndexManageKind::Rename => {
                    ui.label(panel_title_text("重命名索引"));
                    ui.add(
                        egui::TextEdit::singleline(&mut manage.name)
                            .hint_text("输入索引名称")
                            .desired_width(260.0),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("保存").clicked() {
                            actions.push(CanonicalAction::ConfirmIndexManage);
                        }
                        if ui.button("取消").clicked() {
                            actions.push(CanonicalAction::CancelIndexManage);
                            keep = false;
                        }
                    });
                }
                CanonicalIndexManageKind::Note => {
                    ui.label(panel_title_text(format!("编辑备注 · {}", manage.name)));
                    ui.add(
                        egui::TextEdit::multiline(&mut manage.note)
                            .hint_text("备注显示在索引名之后")
                            .desired_width(320.0)
                            .desired_rows(2),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("保存").clicked() {
                            actions.push(CanonicalAction::ConfirmIndexManage);
                        }
                        if ui.button("取消").clicked() {
                            actions.push(CanonicalAction::CancelIndexManage);
                            keep = false;
                        }
                    });
                }
                CanonicalIndexManageKind::MoveFolder => {
                    ui.label(panel_title_text(format!("移动到文件夹 · {}", manage.name)));
                    let priority = self.lang_priority_codes();
                    if ui
                        .selectable_label(manage.folder_id.is_empty(), "未分类（根目录）")
                        .clicked()
                    {
                        actions.push(CanonicalAction::MoveIndexToFolder(String::new()));
                    }
                    for folder in &self.folders {
                        let fid = s(folder, "id");
                        if fid.is_empty() {
                            continue;
                        }
                        let path = index_controls::resolve_folder_path(&self.folders, &fid, &priority);
                        let label = if path.is_empty() { fid.clone() } else { path };
                        if ui.selectable_label(manage.folder_id == fid, label).clicked() {
                            actions.push(CanonicalAction::MoveIndexToFolder(fid));
                        }
                    }
                    if ui.button("取消").clicked() {
                        actions.push(CanonicalAction::CancelIndexManage);
                        keep = false;
                    }
                }
                CanonicalIndexManageKind::Delete => {
                    // Handled above as the standard modal
                    // confirmation (line US); this arm only
                    // keeps the match exhaustive.
                }
            }
        });
        if keep {
            self.index.canonical_index_manage = Some(manage);
        }
        ui.add_space(6.0);
    }

    /// The new-branch dialog (line YT), in the management
    /// dialog's inline panel idiom: a name draft over a
    /// snapshot (the open index, the branch it forks from,
    /// the branch names at open time). The state is taken
    /// out for the draw (the draft is edited in place) and
    /// put back unless the draw dismissed it; the confirm
    /// runs afterwards in `canonical_apply_actions` and
    /// reads the restored state, like the management
    /// dialog's confirms.
    pub(super) fn canonical_branch_create_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut dialog) = self.index.canonical_branch_create.take() else {
            return;
        };
        let mut keep = true;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(panel_title_text("新建分支"));
            if let Some(commit) = &dialog.from_commit {
                ui.label(format!("从提交 {} 创建分支", commit.chars().take(10).collect::<String>()));
            } else {
                ui.label(format!("从分支「{}」的当前提交创建，新分支从同一起点开始。", dialog.from_branch));
            }
            ui.add(
                egui::TextEdit::singleline(&mut dialog.name)
                    .hint_text("输入分支名称")
                    .desired_width(260.0),
            );
            ui.horizontal(|ui| {
                if ui.button("创建").clicked() {
                    actions.push(CanonicalAction::ConfirmBranchCreate);
                }
                if ui.button("取消").clicked() {
                    actions.push(CanonicalAction::CancelBranchCreate);
                    keep = false;
                }
            });
        });
        if keep {
            self.index.canonical_branch_create = Some(dialog);
        }
        ui.add_space(6.0);
    }

    /// The submission dialog (line XM1; the publish panel's
    /// in-place successor — publish retired wholesale, user
    /// ruling 2026-12-07 03:29): the two decisions the legacy
    /// push dialog froze into a submission — which showroom
    /// folder the landed item files under, and how wide its
    /// audience is — made HERE, at submission time (the
    /// scope is chosen when the package is submitted,
    /// approved by the corresponding admin, and only after
    /// landing visible inside the chosen range). The tier
    /// wording mirrors the retired panel's verbatim, so the
    /// tier reads the same way it always did; there is no
    /// 「同时公开」 switch and no private tier — an index
    /// that is not submitted is not public at all. The
    /// confirm builds the format-2 package from the local
    /// library and POSTs it to the server's submission
    /// door, and the package enters the standing two-gate
    /// review chain at the gate its scope names. The dialog
    /// is a draft like the management dialog: a failed
    /// submission restores it with the choices intact, and
    /// a language rebuild retires it with the face's other
    /// interaction state.
    pub(super) fn canonical_submission_panel(
        &mut self,
        ui: &mut egui::Ui,
        actions: &mut Vec<CanonicalAction>,
    ) {
        let Some(mut submission) = self.index.canonical_submission.take() else {
            return;
        };
        let mut keep = true;
        // A module/version submission is one thing only
        // (user ruling 2026-12-20): submit a new version of
        // that module for review. An index submission is
        // 发布到组织演示厅: it goes through review and an
        // admin puts it on the shelf afterwards — the
        // wording below says so and never promises that
        // approval alone shelves it (audit B9/B10).
        let new_version = matches!(
            submission.target,
            CanonicalSubmissionTarget::Module { .. }
                | CanonicalSubmissionTarget::Version { .. }
        );
        // Every field the confirm sends, snapshotted before
        // the draw: any change after a preview retires the
        // preview (and its preflight summary) so the next
        // confirm re-checks and re-previews instead of
        // sending unpreviewed choices (audit B6).
        let fields_before = (
            match &submission.target {
                CanonicalSubmissionTarget::Index { commit_id, .. } => commit_id.clone(),
                _ => None,
            },
            submission.title.clone(),
            submission.folder_id.clone(),
            submission.scope.clone(),
            submission.publish_strategy.clone(),
            submission.intro.clone(),
            submission.note.clone(),
            submission.supersedes.clone(),
            submission.page_set_language.clone(),
        );
        let source_error = self.index.submission_source_error.clone();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(panel_title_text(
                if new_version { "提交新版本" } else { "发布到组织演示厅" }.to_string(),
            ));
            ui.add_space(4.0);
            if let CanonicalSubmissionTarget::Index { commit_id, .. } = &mut submission.target {
                ui.label("发布来源");
                let before = commit_id.clone();
                let choices = &self.index.submission_sources;
                let current = choices.iter().find(|(id, _)| id.as_ref() == commit_id.as_ref())
                    .map(|(_, name)| name.as_str()).unwrap_or("默认版本");
                egui::ComboBox::from_id_salt("submission_commit")
                    .selected_text(current).show_ui(ui, |ui| {
                        for (id, name) in choices {
                            ui.selectable_value(commit_id, id.clone(), name.as_str());
                        }
                    });
                if before != *commit_id {
                    self.index.submission_preview = None;
                    self.index.submission_check.clear();
                }
            }
            if !source_error.is_empty() {
                ui.strong(format!(
                    "发布来源读取不完整：{source_error}。来源不完整时不能提交，请取消后重试。"
                ));
            }
            let preview = self.index.submission_preview.as_ref();
            egui::ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 210.0).clamp(90.0, 490.0)).show(ui, |ui| {
            if let Some(m) = preview {
                ui.strong(self.index.submission_check.as_str());
                ui.label(format!("提交说明 · {}", s(&m["commit"], "message")));
                ui.strong(format!(
                    "{} {} · 含下列全部语言和备注",
                    if new_version { "实际提交分支" } else { "实际发布分支" },
                    s(&m["commit"], "branch")
                ));
                for v in m["versions"].as_array().into_iter().flatten() {
                    let module = m["modules"].as_array().into_iter().flatten()
                        .find(|x| x["id"] == v["module_id"]).map(|x| s(x,"name")).unwrap_or_default();
                    ui.label(format!("{} · v{}", module, s(v,"number")));
                    for g in v["groups"].as_array().into_iter().flatten() {
                        ui.label(format!("{} · {} 页", s(g,"language"), g["pages"].as_array().map_or(0, Vec::len)));
                        for (p, page) in g["pages"].as_array().into_iter().flatten().enumerate() {
                            let notes = s(page, "notes_text");
                            if !notes.is_empty() {
                                ui.label(format!("第{}页备注：{}", p + 1, notes));
                            }
                        }
                    }
                }
                ui.separator();
            }
            // ── The title (line T7) ──
            // Seeded from the object's own name and
            // editable here — the CLI's --title. The
            // review queues name the package by it, so
            // confirm refuses a blank one (actions.rs).
            ui.label(if new_version { "提交标题" } else { "发布标题" });
            ui.add(
                egui::TextEdit::singleline(&mut submission.title)
                    .hint_text("审批队列里显示的标题")
                    .desired_width(320.0),
            );
            ui.add_space(6.0);
            // ── Where it lands ──
            ui.label("落地到文件夹");
            let priority = self.lang_priority_codes();
            if ui
                .selectable_label(submission.folder_id.is_empty(), "未分类（演示厅根）")
                .clicked()
            {
                submission.folder_id = String::new();
            }
            let search_id = ui.make_persistent_id("submission-folder-filter");
            let mut search = ui.data_mut(|d| d.get_temp::<String>(search_id).unwrap_or_default());
            ui.add(egui::TextEdit::singleline(&mut search).hint_text("搜索文件夹"));
            ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
            for folder in &self.folders {
                if s(folder, "scope") != "showroom" {
                    continue;
                }
                let fid = s(folder, "id");
                if fid.is_empty() {
                    continue;
                }
                let path = index_controls::resolve_folder_path(&self.folders, &fid, &priority);
                let label = if path.is_empty() { fid.clone() } else { path };
                if !label.to_lowercase().contains(&search.trim().to_lowercase()) { continue; }
                if ui.selectable_label(submission.folder_id == fid, label).clicked() {
                    submission.folder_id = fid;
                }
            }
            ui.add_space(6.0);
            // ── How wide ──
            ui.label("公开范围");
            ui.label(if new_version {
                "审核通过并落地后，按此范围公开。"
            } else {
                "审核通过后由管理员上架，上架后条目按此范围公开（以状态为准）。"
            });
            let admin=self.in_admin_identity();
            for (value, title, hint) in [
                ("org_public", "全公司", "公司全体成员登录后可见，未登录看不到"),
                ("parent_org", "上级组织", "本人所在部门的上级节点及其子部门"),
                ("dept_sub", "本部门及子部门", "本人所在部门与下级部门"),
                ("dept", "仅本部门", "只给本人所在部门的直属成员"),
            ] {
                if ui
                    .selectable_label(
                        submission.scope == value,
                        format!("{title} · {hint}"),
                    )
                    .clicked()
                {
                    submission.scope = value.to_string();
                }
            }
            let groups: Vec<(String, String)> = self
                .my_teams
                .iter()
                .map(|g| (s(g, "id"), s(g, "name")))
                .filter(|(id, _)| !id.is_empty())
                .collect();
            if !groups.is_empty() {
                ui.add_space(4.0);
                ui.label("或指定群组");
                for (gid, name) in &groups {
                    let value = format!(
                        "{}{}",
                        qimu_core::store::SCOPE_GROUP_PREFIX,
                        gid
                    );
                    if ui
                        .selectable_label(submission.scope == value, name.as_str())
                        .clicked()
                    {
                        submission.scope = value;
                    }
                }
            }
            ui.add_space(6.0);
            // ── How it tracks the source (line B2) ──
            ui.label("发布策略");
            ui.label("落地后，这份演示怎样跟随源内容更新。");
            for (value, title, hint) in [
                ("latest", "始终最新", "按现行方式解析，源内容更新即跟随"),
                ("reviewed", "跟随审核版", "新版审核通过后才更新到新版"),
                ("frozen", "完全冻结", "按发布时实际展示的清单固定，不再变化"),
            ] {
                if !admin && value!="reviewed"{continue}
                if ui
                    .selectable_label(
                        submission.publish_strategy == value,
                        format!("{title} · {hint}"),
                    )
                    .clicked()
                {
                    submission.publish_strategy = value.to_string();
                }
            }
            // ── Single page set (user model 2026-12-20) ──
            // A module/version submission may carry only
            // one page set (language group); the rest is
            // carried over from the server's current
            // version when the new version lands.
            if new_version && submission.page_set_options.len() > 1 {
                ui.add_space(6.0);
                ui.label("提交范围");
                if ui
                    .selectable_label(
                        submission.page_set_language.is_empty(),
                        "全部页面集（整版提交）",
                    )
                    .clicked()
                {
                    submission.page_set_language = String::new();
                }
                for lang in submission.page_set_options.clone() {
                    if ui
                        .selectable_label(
                            submission.page_set_language == lang,
                            format!("只提交{}页面集", lang_display_name(&lang)),
                        )
                        .clicked()
                    {
                        submission.page_set_language = lang;
                    }
                }
            }
            ui.add_space(6.0);
            // ── The words ──
            ui.label(if new_version { "版本说明" } else { "发布说明" });
            ui.add(
                egui::TextEdit::multiline(&mut submission.intro)
                    .hint_text("落地条目的简介")
                    .desired_width(320.0)
                    .desired_rows(2),
            );
            ui.add_space(4.0);
            ui.label("审核备注");
            ui.add(
                egui::TextEdit::multiline(&mut submission.note)
                    .hint_text("给审核人的话（可选）")
                    .desired_width(320.0)
                    .desired_rows(2),
            );
            // ── Resubmission (line T7) ──
            // Only when a rejected/expired row of mine
            // stands to be replaced; otherwise the
            // selector never shows and the package is a
            // fresh submission, as before.
            if !submission.supersedes_options.is_empty() {
                ui.add_space(6.0);
                ui.label("重提指向");
                if ui
                    .selectable_label(submission.supersedes.is_empty(), "新提交（不指向旧提交）")
                    .clicked()
                {
                    submission.supersedes = String::new();
                }
                for (id, label) in submission.supersedes_options.clone() {
                    if ui
                        .selectable_label(submission.supersedes == id, label.as_str())
                        .clicked()
                    {
                        submission.supersedes = id;
                    }
                }
            }
            ui.add_space(6.0);
            });
            let target = if submission.folder_id.is_empty() { "未分类".to_string() } else {
                index_controls::resolve_folder_path(&self.folders, &submission.folder_id, &self.lang_priority_codes())
            };
            let scope = match submission.scope.as_str() {
                "org_public" => "全公司（登录后可见）", "dept" => "仅本部门", "dept_sub" => "本部门及子部门",
                "parent_org" => "上级组织",
                other if other.starts_with(qimu_core::store::SCOPE_GROUP_PREFIX) => "指定群组",
                other => other,
            };
            let strategy = match submission.publish_strategy.as_str() {
                "frozen" => "完全冻结",
                "reviewed" => "跟随审核版",
                _ => "始终最新",
            };
            ui.label(format!("{target} · {scope} · {strategy}"));
            ui.horizontal(|ui| {
                let confirm_label = if preview.is_some() {
                    if new_version { "提交新版本" } else { "提交审核" }
                } else if new_version {
                    "提交前检查与预览"
                } else {
                    "发布前检查与预览"
                };
                if ui
                    .add_enabled(source_error.is_empty(), egui::Button::new(confirm_label))
                    .clicked()
                {
                    actions.push(CanonicalAction::ConfirmSubmission);
                }
                if ui.button("取消").clicked() {
                    actions.push(CanonicalAction::CancelSubmission);
                    keep = false;
                }
            });
        });
        let fields_after = (
            match &submission.target {
                CanonicalSubmissionTarget::Index { commit_id, .. } => commit_id.clone(),
                _ => None,
            },
            submission.title.clone(),
            submission.folder_id.clone(),
            submission.scope.clone(),
            submission.publish_strategy.clone(),
            submission.intro.clone(),
            submission.note.clone(),
            submission.supersedes.clone(),
            submission.page_set_language.clone(),
        );
        if fields_after != fields_before {
            self.index.submission_preview = None;
            self.index.submission_check.clear();
        }
        if keep {
            self.index.canonical_submission = Some(submission);
        }
        ui.add_space(6.0);
    }
}
