//! 离线缓存与数据目录、缓存策略、高级功能与备份分区。

use crate::*;
use super::*;

pub(crate) fn cache_policy_mode(policy: &Value) -> &'static str {
    match policy.get("mode").and_then(|v| v.as_str()) {
        Some("manual") => "manual",
        Some("forbid") => "forbid",
        Some("allow") => "allow",
        _ => {
            if policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
                "forbid"
            } else {
                "allow"
            }
        }
    }
}

pub(crate) fn cache_policy_label(mode: &str) -> &'static str {
    match mode {
        "manual" => "仅手动缓存",
        "forbid" => "禁止本地缓存",
        _ => "允许被动缓存",
    }
}

pub(crate) fn can_enable_auto_cache(policy: &Value) -> bool {
    cache_policy_mode(policy) != "forbid"
}

impl App {
    pub(crate) fn settings_offline_cache(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| {
            section_title(
                ui,
                "我的离线缓存",
                "管理本机自动缓存开关及已用容量；个人开关不得突破管理员策略上限。",
            );
            let policy_mode = cache_policy_mode(&self.cache_policy);
            let allow_auto = can_enable_auto_cache(&self.cache_policy);
            let cap_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            let used_bytes: i64 = self.cache_entries.iter().map(|e| i(e, "bytes")).sum();
            let used_mb = used_bytes as f64 / 1_048_576.0;
            let pct = if cap_mb > 0 {
                (used_bytes as f64 / (cap_mb as f64 * 1024.0 * 1024.0)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "管理员策略：{}",
                        cache_policy_label(policy_mode)
                    ))
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                badge(
                    ui,
                    &format!("上限 {} MB", cap_mb),
                    if policy_mode == "forbid" {
                        BadgeTone::Bad
                    } else {
                        BadgeTone::Info
                    },
                );
            });
            ui.add_space(8.0);
            let bar_w = ui.available_width().min(560.0);
            let (track, _) = ui.allocate_exact_size(egui::vec2(bar_w, 8.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(track, 4.0, palette_color(HOVER_BG));
            if pct > 0.0 {
                let fill_rect =
                    egui::Rect::from_min_size(track.min, egui::vec2(track.width() * pct, 8.0));
                ui.painter().rect_filled(fill_rect, 4.0, ACCENT);
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "已缓存 {} 条 · 本地已用 {:.1} MB / 上限 {} MB",
                    self.cache_entries.len(),
                    used_mb,
                    cap_mb
                ))
                .size(12.0)
                .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let toggle_label = if self.cache_auto && allow_auto {
                    "关闭自动缓存"
                } else {
                    "开启自动缓存我用过的稿件"
                };
                if btn_default_enabled(ui, allow_auto, tr(toggle_label)).clicked() {
                    self.cache_auto = !self.cache_auto;
                    save_client_settings(json!({ "auto_cache": self.cache_auto }));
                    self.say(if self.cache_auto {
                        if policy_mode == "manual" {
                            "已开启自动缓存偏好（当前管理员策略为「仅手动缓存」，打开稿件时不会被动触发）"
                        } else {
                            "已开启自动缓存我用过的稿件"
                        }
                    } else {
                        "已关闭自动缓存"
                    });
                }
                if !self.cache_entries.is_empty() && btn_danger(ui, tr("清空本地缓存")).clicked()
                {
                    let keys: Vec<String> =
                        self.cache_entries.iter().map(|e| s(e, "key")).collect();
                    for k in keys {
                        self.remove_cache(&k);
                    }
                    self.say("已清空本机全部离线缓存");
                }
            });
            if !allow_auto {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(tr("管理员已禁止本地离线缓存，无法开启自动缓存。"))
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(ROSE)),
                );
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "放映临时缓存",
                "服务器下发的稿件首次放映时拆页缓存在本机（不进本地库），之后直接放映；总量超限时自动清除最久未用的，也可在此手动清空。",
            );
            let (temp_decks, temp_bytes) = crate::temp_cache::usage();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "已缓存 {} 份 · {:.1} MB",
                        temp_decks,
                        temp_bytes as f64 / 1_048_576.0
                    ))
                    .size(12.0)
                    .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(TEXT_WEAK)),
                );
                if temp_decks > 0 && btn_danger(ui, tr("清除放映缓存")).clicked() {
                    crate::temp_cache::clear_all();
                    self.say("已清除放映临时缓存");
                }
            });
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            self.cache_path_ui(ui);
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "本地库备份",
                "把本机库（qimu.db 与内容文件）完整复制到选定目录作为离线冷备。",
            );
            ui.horizontal(|ui| {
                if btn_primary(ui, tr("选择目录立即备份本地库…")).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        let ts = qimu_core::auth::now_ms();
                        let dest = dir.join(format!("qimu-local-backup-{ts}"));
                        match self.local.as_ref() {
                            Some(local) => match local.backup_to(&dest) {
                                Ok(files) => {
                                    let note = format!(
                                        "备份完成：{}（含 {} 个文件）",
                                        dest.display(),
                                        files
                                    );
                                    self.settings.local_backup_note = note.clone();
                                    save_client_settings(json!({ "last_local_backup": note }));
                                    self.say("本地库已备份");
                                }
                                Err(e) => {
                                    self.settings.local_backup_note = format!("备份失败：{e}");
                                    self.say(format!("本地库备份失败：{e}"));
                                }
                            },
                            None => self.say("本地库尚未打开，无法备份"),
                        }
                    }
                }
            });
            if self.settings.local_backup_note.is_empty() {
                if let Some(saved) = client_settings()
                    .get("last_local_backup")
                    .and_then(|v| v.as_str())
                {
                    self.settings.local_backup_note = saved.to_string();
                }
            }
            if !self.settings.local_backup_note.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(&self.settings.local_backup_note)
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        });
        // Import index-failure records (recorded by line
        // P5-5, surfaced by line P5-8): an import whose
        // modules landed but whose auto-index could not be
        // built leaves a durable record. This card is the
        // minimal surface — list, retry, dismiss — in the
        // same shape as the cards above; it loads lazily on
        // first render and reloads after every action.
        if self.import_index_failures.is_none() {
            let loaded = self
                .call_work("GET", "/v1/module-imports/index-failures", None)
                .ok()
                .and_then(|v| v.get("failures").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            self.import_index_failures = Some(loaded);
        }
        let failures = self.import_index_failures.clone().unwrap_or_default();
        if !failures.is_empty() {
            settings_card(ui, |ui| {
                section_title(
                    ui,
                    "导入后未建成的索引",
                    "这些导入的模块已经落地，但配套索引没能建成；处理好原因后可重试，或忽略这条记录。",
                );
                let mut act: Option<(&'static str, String)> = None;
                for f in &failures {
                    let id = s(f, "id");
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!("{}：{}", s(f, "filename"), s(f, "error")))
                            .size(12.5)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.horizontal(|ui| {
                        if btn_default_enabled(ui, true, tr("重试建索引")).clicked() {
                            act = Some(("retry", id.clone()));
                        }
                        if btn_default_enabled(ui, true, tr("忽略")).clicked() {
                            act = Some(("dismiss", id));
                        }
                    });
                }
                if let Some((kind, id)) = act {
                    let path = format!("/v1/module-imports/index-failures/{id}/{kind}");
                    match self.call_work("POST", &path, Some(json!({}))) {
                        Ok(v) => {
                            if kind == "retry" {
                                self.say(format!("已建成索引「{}」", s(&v, "index_name")));
                            } else {
                                self.say("已忽略这条记录");
                            }
                            self.import_index_failures = None;
                        }
                        Err(e) => self.say(format!("操作失败：{e}")),
                    }
                }
            });
        }
    }

    /// 缓存路径（本机设置）、本地库诊断、数据目录搬迁与旧库处置。
    pub(crate) fn cache_path_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("缓存路径（本机设置）")
                .strong()
                .size(15.5)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "离线缓存的加密快照保存在这个目录，装在本机的所有账号共用；与管理员下发的缓存策略无关。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(8.0);
        let effective = cache_dir();
        let total_bytes: u64 = dir_manifest(&effective).iter().map(|(_, n)| n).sum();
        ui.label(
            egui::RichText::new(format!(
                "当前生效：{} · {} 条缓存 · {:.1} MB",
                effective.display(),
                self.cache_entries.len(),
                total_bytes as f64 / 1_048_576.0
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        let user_set = client_settings()
            .get("cache_dir")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if !user_set {
            if let Some(p) = platform_cache_resolved() {
                if p == effective {
                    ui.label(
                        egui::RichText::new(
                            "未手动指定路径：当前使用平台默认位置（Windows 优先 D 盘、macOS 优先非系统卷）。",
                        )
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.cache_dir_input),
            );
            if ui.button("保存路径").clicked() {
                let p = std::path::PathBuf::from(self.cache_dir_input.trim());
                if p.as_os_str().is_empty() {
                    self.msg = "缓存路径不能为空".into();
                } else {
                    match std::fs::create_dir_all(&p) {
                        Ok(()) => {
                            save_client_settings(json!({ "cache_dir": p.to_string_lossy() }));
                            self.cache_entries = load_cache_index();
                            self.msg = "缓存路径已保存，新缓存将写入新目录".into();
                        }
                        Err(e) => self.msg = format!("缓存路径不可用：{e}"),
                    }
                }
            }
            if ui.button("恢复默认").clicked() {
                save_client_settings(json!({ "cache_dir": Value::Null }));
                self.cache_dir_input = default_cache_dir().to_string_lossy().into_owned();
                self.cache_entries = load_cache_index();
                self.msg = "缓存路径已恢复默认".into();
            }
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("本地库")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let local_diag = match &self.local {
            Some(local) => {
                let (units, folders, indexes) = local.counts();
                format!(
                    "已打开：{} · 所有者 {} · 模块 {} · 目录 {} · 索引 {}",
                    local.root.display(),
                    local.owner.display_name,
                    units,
                    folders,
                    indexes
                )
            }
            None => match &self.local_open_error {
                Some(e) => format!(
                    "本地库打开失败：{e}（库根 {}）",
                    local_store::library_dir().display()
                ),
                None => format!(
                    "本地库打开失败（原因见控制台日志）；库根解析为 {}",
                    local_store::library_dir().display()
                ),
            },
        };
        // A failed local library is an error state, not a
        // footnote (hole 3, 2026-11-30 librescue line): while
        // it lasts, the walls are server-fed and the user's
        // local content is invisible — this line renders as
        // an error, and startup raises the same failure as a
        // modal (see App::new).
        let local_failed = self.local.is_none();
        ui.label(
            egui::RichText::new(local_diag)
                .size(if local_failed { 12.5 } else { 11.5 })
                .line_height(Some(
                    (if local_failed { 12.5 } else { 11.5 }) * SETTINGS_NOTE_LINE_HEIGHT,
                ))
                .color(palette_color(if local_failed { ROSE } else { TEXT_WEAK })),
        );
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("数据目录")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "本地库（模块、索引、页面与演示数据）存放的目录。改选新目录后，本次运行继续使用当前目录不受影响；软件会在下次启动时把当前库完整复制到新目录并核对内容，核对通过才切换，失败则继续使用当前目录并给出提示。新目录里已有其他启幕库时不会覆盖或合并，保存会被拒绝。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(4.0);
        let resolution = local_store::library_resolution();
        let origin_note = match resolution.origin {
            local_store::LibraryOrigin::Bootstrap => "来自配置文件",
            local_store::LibraryOrigin::LegacySetting => "来自既有设置",
            local_store::LibraryOrigin::Env => "来自环境变量 QIMU_DATA_DIR",
            local_store::LibraryOrigin::Standard => "标准目录",
            local_store::LibraryOrigin::Migrated => "本次启动由旧版库搬迁而来",
            local_store::LibraryOrigin::FallbackSource => "旧库搬迁未成，暂按原目录使用",
        };
        let current_root = self
            .local
            .as_ref()
            .map(|l| l.root.display().to_string())
            .unwrap_or_else(|| resolution.dir.display().to_string());
        ui.label(
            egui::RichText::new(format!(
                "当前生效：{}（{}）；配置文件：{}",
                current_root,
                origin_note,
                local_store::bootstrap_path().display()
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.label(
            egui::RichText::new(format!(
                "{}：{}",
                tr("数据根目录（设置、日志与临时缓存）"),
                crate::qimu_home().display()
            ))
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        if let Some(pend) = local_store::read_bootstrap().pending_relocate {
            ui.label(
                egui::RichText::new(format!(
                    "已登记下次启动搬迁到：{}（重启软件后执行）",
                    pend.to
                ))
                .size(11.5)
                .color(palette_color(ACCENT_DEEP)),
            );
        }
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("自定义数据根目录")
                .strong()
                .size(12.5)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "上面这个数据根目录默认按规则选定（Windows 有 D 盘时用 D:\\QimuData，否则用个人目录下的 .qimu）。在这里指定一个自定义根目录后，它的优先级最高：保存后下次启动生效；新目录为空时，下次启动会先把当前根目录的数据完整搬迁过去并核对，失败则继续使用当前目录。恢复默认后按默认规则解析，留在自定义目录里的数据不会自动搬回。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        match custom_data_root() {
            Some(c) => {
                let live = c == qimu_home();
                ui.label(
                    egui::RichText::new(format!(
                        "{}：{}{}",
                        tr("自定义数据根目录"),
                        c.display(),
                        if live { "（当前生效）" } else { "（下次启动生效）" }
                    ))
                    .size(11.5)
                    .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                    .color(palette_color(ACCENT_DEEP)),
                );
            }
            None => {
                ui.label(
                    egui::RichText::new("未设置自定义数据根目录，当前按默认规则解析。")
                        .size(11.5)
                        .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.data_root_input),
            );
            if ui.button("选择目录…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.data_root_input = p.to_string_lossy().into_owned();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("保存自定义").clicked() {
                let target = std::path::PathBuf::from(self.data_root_input.trim());
                if target.as_os_str().is_empty() {
                    self.msg = "自定义数据根目录不能为空".into();
                } else {
                    self.apply_custom_root_change(target);
                }
            }
            if ui.button("恢复默认").clicked() {
                match set_custom_data_root(None) {
                    Ok(()) => {
                        self.data_root_input = String::new();
                        self.say("已清除自定义数据根目录：下次启动按默认规则解析；留在原自定义目录里的数据不会自动搬回，如需继续使用请重新设为自定义");
                    }
                    Err(e) => self.say(e),
                }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, 30.0],
                egui::TextEdit::singleline(&mut self.data_dir_input),
            );
            if ui.button("选择目录…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.data_dir_input = p.to_string_lossy().into_owned();
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("保存并搬迁").clicked() {
                let target = std::path::PathBuf::from(self.data_dir_input.trim());
                if target.as_os_str().is_empty() {
                    self.msg = "数据目录不能为空".into();
                } else {
                    self.apply_data_dir_change(target);
                }
            }
            if ui.button("恢复默认目录").clicked() {
                self.apply_data_dir_change(local_store::standard_library_dir());
            }
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("旧库处置（升级搬迁后）")
                .strong()
                .size(14.0)
                .color(palette_color(TEXT_MAIN)),
        );
        ui.add_space(4.0);
        let policy = local_store::read_bootstrap().policy();
        ui.horizontal(|ui| {
            for (val, label) in [
                (local_store::OldLibraryPolicy::Ask, "询问"),
                (local_store::OldLibraryPolicy::Delete, "删除"),
                (local_store::OldLibraryPolicy::Keep, "不删除"),
            ] {
                if ui.radio(policy == val, label).clicked() && policy != val {
                    let mut b = local_store::read_bootstrap();
                    b.old_library_policy = Some(val);
                    local_store::write_bootstrap(&b);
                    self.msg = format!("旧库处置已设为「{label}」");
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "升级时旧库被搬到标准目录、且新库核对通过并启用之后，怎么处置原来的旧库：「询问」每次弹窗问你（默认）；「删除」直接删；「不删除」一直保留。搬迁未成功时旧库就是正在使用的库，任何设置下都不会删。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
    }

    pub(crate) fn apply_data_dir_change(&mut self, target: std::path::PathBuf) {
        let current = self
            .local
            .as_ref()
            .map(|l| l.root.clone())
            .unwrap_or_else(local_store::library_dir);
        if target == current {
            self.say("所选目录就是当前数据目录，无需搬迁");
            return;
        }
        if target.starts_with(&current) || current.starts_with(&target) {
            self.say("新目录不能位于当前数据目录之内，也不能包含当前数据目录");
            return;
        }
        if target.exists() && !target.is_dir() {
            self.say("所选路径是一个文件，不能用作数据目录");
            return;
        }
        if local_store::probe_library(&target)
            .map(|c| c.has_content())
            .unwrap_or(false)
        {
            self.say("新目录里已有另一个启幕库，不会覆盖或合并；请换一个空目录");
            return;
        }
        let mut b = local_store::read_bootstrap();
        b.pending_relocate = Some(local_store::PendingRelocate {
            from: current.to_string_lossy().into_owned(),
            to: target.to_string_lossy().into_owned(),
        });
        local_store::write_bootstrap(&b);
        self.say(format!(
            "已登记：下次启动时把数据目录从 {} 搬迁到 {}；搬迁在启动时执行并核对内容，失败则继续使用当前目录。本次运行不受影响",
            current.display(),
            target.display()
        ));
    }

    /// Register a user-custom data root (user ruling 2026-12-02:
    /// a custom root outranks every default). Only the pointer
    /// is written here; the root itself is adopted — and, when
    /// empty, filled by the verified migration — at the next
    /// launch, so this run is unaffected.
    pub(crate) fn apply_custom_root_change(&mut self, target: std::path::PathBuf) {
        let current = qimu_home();
        if target != current {
            if target.starts_with(&current) || current.starts_with(&target) {
                self.say("新目录不能位于当前数据根目录之内，也不能包含当前数据根目录");
                return;
            }
            if target.exists() && !target.is_dir() {
                self.say("所选路径是一个文件，不能用作数据目录");
                return;
            }
            // A non-empty directory carrying none of the root's
            // marks is somebody else's folder: adopting it as
            // the root would leave the current data behind and
            // start over beside it. A directory that does look
            // like a qimu root may be adopted as-is.
            if dir_has_content(&target)
                && !target.join("client-settings.json").exists()
                && !target.join("bootstrap.json").exists()
                && !target.join("library").is_dir()
            {
                self.say("所选目录非空且不像是启幕的数据目录，不会用作数据根目录；请换一个空目录");
                return;
            }
        }
        match set_custom_data_root(Some(&target)) {
            Ok(()) => {
                self.data_root_input = target.to_string_lossy().into_owned();
                if target == current {
                    self.say(format!(
                        "已保存自定义数据根目录：{}（就是当前目录，下次启动继续使用）",
                        target.display()
                    ));
                } else {
                    self.say(format!(
                        "已登记自定义数据根目录：{}；下次启动时生效，若该目录为空，会先把当前数据完整搬迁过去并核对，失败则继续使用当前目录。本次运行不受影响",
                        target.display()
                    ));
                }
            }
            Err(e) => self.say(e),
        }
    }

    pub(crate) fn settings_advanced_and_backup(&mut self, ui: &mut egui::Ui) {
        if !self.settings.sub_ttl_loaded {
            self.settings.sub_ttl_loaded = true;
            // Async P1-B: both first reads ride the TM; the
            // submissions card's fill-in applies through its
            // pre-submit snapshot (an in-flight edit is never
            // overwritten), the backup card is read-only.
            self.settings.sub_snap = Some((
                self.settings.sub_ttl_days,
                self.settings.pub_self_maint,
                self.settings.pub_default_mode.clone(),
                self.settings.pub_minor_mode.clone(),
            ));
            let _ = self.remote_submit_get(
                RemoteKind::SettingsSubmissions,
                "settings",
                "/v1/settings/submissions".to_string(),
            );
        }
        if !self.settings.server_backup_loaded {
            self.settings.server_backup_loaded = true;
            let _ = self.remote_submit_get(
                RemoteKind::SettingsBackup,
                "settings",
                "/v1/admin/backup".to_string(),
            );
        }

        settings_card(ui, |ui| {
            section_title(
                ui,
                "高级功能 · 成员自维护与投稿策略",
                "控制成员自维护与申请公开总开关、默认审核策略及待审投稿过期保留期限。",
            );
            ui.checkbox(
                &mut self.settings.pub_self_maint,
                tr("开启成员自维护与申请公开功能"),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(tr("默认公开方式"));
                let mode_idx = usize::from(self.settings.pub_default_mode == "auto");
                if let Some(sel) =
                    segmented(ui, &["需要审批", "免审直发"], mode_idx, SegStyle::Soft)
                {
                    self.settings.pub_default_mode =
                        if sel == 1 { "auto" } else { "review" }.into();
                }
                ui.add_space(16.0);
                ui.label(tr("非实质修改"));
                let minor_idx = usize::from(self.settings.pub_minor_mode == "direct");
                if let Some(sel) =
                    segmented(ui, &["跟随审批", "免审直改"], minor_idx, SegStyle::Soft)
                {
                    self.settings.pub_minor_mode =
                        if sel == 1 { "direct" } else { "follow" }.into();
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(tr("待审投稿保留天数"));
                ui.add(egui::DragValue::new(&mut self.settings.sub_ttl_days).range(0..=3650));
                ui.label(tr("天"));
                if btn_primary(ui, tr("保存全局与投稿设置")).clicked()
                    && self.require_org_online("保存投稿设置")
                {
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/settings/submissions".to_string(),
                        Some(json!({
                            "pending_ttl_days": self.settings.sub_ttl_days,
                            "self_maint_enabled": self.settings.pub_self_maint,
                            "default_publish_mode": self.settings.pub_default_mode,
                            "minor_edit_mode": self.settings.pub_minor_mode,
                        })),
                        OrgWriteCtx::new("settings:submissions")
                            .say("全局高级功能与投稿设置已保存")
                            .mergeable(),
                    );
                }
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "待审投稿超过保留天数仍未审批的，服务器会自动清理其暂存文件，提交记录标记为「已过期」（记录保留，提交人可重新提交）。设为 0 表示永不过期。",
                )
                .size(11.5)
                .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                .color(palette_color(TEXT_WEAK)),
            );
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "备份与主机",
                "对组织服务器数据库与文件目录执行一致性快照备份（存于服务器数据目录 backups/ 下）。",
            );
            if let Some(info) = &self.settings.server_backup_info {
                let host = s(info, "host_name");
                let data_dir = s(info, "data_dir");
                let last_ms = i(info, "last_at_ms");
                let last_path = s(info, "last_path");
                let last_files = i(info, "last_files");
                ui.label(
                    egui::RichText::new(format!("主机名：{host} · 数据目录：{data_dir}"))
                        .size(12.0)
                        .line_height(Some(12.0 * SETTINGS_NOTE_LINE_HEIGHT))
                        .color(palette_color(TEXT_WEAK)),
                );
                if last_ms > 0 {
                    ui.label(
                        egui::RichText::new(format!(
                            "最近服务器备份：{} · 路径 {}（含 {} 个文件）",
                            fmt_time(last_ms),
                            last_path,
                            last_files
                        ))
                        .size(11.5)
                        .color(palette_color(CHIP_GREEN_FG)),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(tr("尚未通过界面触发过服务器备份。"))
                            .size(11.5)
                            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
            }
            ui.add_space(8.0);
            if btn_default(ui, tr("立即备份服务器一次")).clicked()
                && self.require_org_online("立即备份服务器")
            {
                self.org_write_submit(
                    OrgChannel::Rest,
                    "POST",
                    "/v1/admin/backup".to_string(),
                    Some(json!({})),
                    OrgWriteCtx::new("settings:backup")
                        .say("服务器备份已完成")
                        .shape(OrgShape::Backup),
                );
            }
        });

        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "媒体压缩",
                "查看本机库内全部图片的体积、引用与压缩状态，逐图选择压衍生（供导出使用，原件不变）或压原件。",
            );
            ui.horizontal(|ui| {
                if btn_primary(ui, tr("打开媒体压缩")).clicked() {
                    self.open_media_page();
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr("在独立页中管理，不离开本机库。"))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
        });
    }

    pub(crate) fn settings_cache_policy(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        settings_card(ui, |ui| {
            section_title(
                ui,
                "离线缓存总策略（服务器下发）",
                "控制全公司终端的缓存模式与本地容量上限；个人自动缓存开关不得突破此策略。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            let cur_mode = cache_policy_mode(&self.cache_policy).to_string();
            let mut next_mode = cur_mode.clone();
            let mut max_mb = self
                .cache_policy
                .get("max_mb")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);

            ui.horizontal(|ui| {
                ui.label(tr("缓存模式"));
                for (val, label) in [
                    ("allow", "允许被动缓存"),
                    ("manual", "仅手动缓存"),
                    ("forbid", "禁止本地缓存"),
                ] {
                    if ui
                        .add_enabled(is_super, egui::RadioButton::new(next_mode == val, tr(label)))
                        .clicked()
                    {
                        next_mode = val.to_string();
                    }
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(tr("容量上限（MB）"));
                let dv = ui.add_enabled(
                    is_super,
                    egui::DragValue::new(&mut max_mb).range(0..=102_400),
                );
                let changed_cap = dv.changed();
                let mode_changed = next_mode != cur_mode;
                if is_super
                    && (btn_primary(ui, tr("保存策略")).clicked() || mode_changed)
                    && self.require_org_online("保存缓存策略")
                {
                    let allowed = next_mode != "forbid";
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/settings/cache-policy".to_string(),
                        Some(json!({
                            "allowed": allowed,
                            "mode": next_mode,
                            "max_mb": max_mb
                        })),
                        OrgWriteCtx::new("settings:cache-policy")
                            .say("离线缓存策略已保存")
                            .mergeable()
                            .shape(OrgShape::CachePolicy {
                                allowed,
                                mode: next_mode.clone(),
                                max_mb,
                            }),
                    );
                } else if changed_cap {
                    self.cache_policy["max_mb"] = json!(max_mb);
                }
            });
        });
    }
}
