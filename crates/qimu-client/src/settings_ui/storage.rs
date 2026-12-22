//! 离线缓存与数据目录、缓存策略、高级功能与备份分区。

use super::*;

pub(crate) fn cache_policy_mode(policy: &Value) -> &'static str {
    match policy.get("mode").and_then(|v| v.as_str()) {
        Some("manual") => "manual",
        Some("allow") => "allow",
        _ => "forbid",
    }
}

pub(crate) fn cache_policy_label(mode: &str) -> &'static str {
    match mode {
        "manual" => "仅手动缓存",
        "forbid" => "禁止本地缓存",
        _ => "允许被动缓存",
    }
}

/// The registration-time mirror of `relocate_library`'s
/// execution guard: the target must not exist, or must be an
/// empty directory. Anything else — a non-empty ordinary
/// folder, an initialized-but-empty library (it still holds
/// `qimu.db` and friends), an unreadable directory, a dangling
/// symlink — is refused when the move is registered, not
/// discovered at the next launch.
fn relocate_target_blocked(target: &std::path::Path) -> bool {
    match target.symlink_metadata() {
        Err(_) => return false, // does not exist: execution creates it
        // Execution refuses a symlinked target outright
        // (MigrationStage::create); refuse it here too, or a
        // link to an empty directory registers cleanly and
        // only fails at the next launch.
        Ok(md) if md.file_type().is_symlink() => return true,
        Ok(_) => {}
    }
    match std::fs::read_dir(target) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => true,
    }
}

impl App {
    pub(crate) fn settings_offline_cache(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "管理员策略：{}",
            cache_policy_label(cache_policy_mode(&self.cache_policy))
        ));
        ui.add_space(12.0);
        settings_card(ui, |ui| {
            self.cache_path_ui(ui);
        });

        ui.add_space(10.0);
        if ui.button(tr("查看数据与备份")).clicked() {
            self.select_settings_section("数据与备份");
        }
    }

    pub(crate) fn settings_data_backup(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, |ui| self.local_library_summary(ui));
        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "本地库备份",
                "把本机库（qimu.db 与内容文件）完整复制到选定目录作为离线冷备。",
            );
            ui.horizontal(|ui| {
                if let Some(job) = &self.settings.backup_job {
                    ui.label(job.progress.lock().unwrap_or_else(|e| e.into_inner()).as_str());
                    if ui.button(tr("取消")).clicked() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else if q_primary_button(ui, tr("选择目录立即备份本地库…")).clicked()
                {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        if let Some(local) = self.local.clone() {
                            let dest = dir
                                .join(format!("qimu-local-backup-{}", qimu_core::auth::now_ms()));
                            let staging = dest.with_extension("partial");
                            let (tx, rx) = std::sync::mpsc::channel();
                            let cancel =
                                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                            let progress = std::sync::Arc::new(std::sync::Mutex::new(
                                "正在创建数据库快照…".to_owned(),
                            ));
                            self.settings.local_backup_note.clear();
                            self.settings.backup_job = Some(BackupJob {
                                library: local.root.clone(),
                                rx,
                                cancel: cancel.clone(),
                                progress: progress.clone(),
                            });
                            let worker = std::thread::Builder::new().name("library-backup".into()).spawn(move || {
                                let run = || -> Result<String, String> {
                                    std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
                                    let result = local
                                        .prepare_backup(&staging)
                                        .and_then(|job| {
                                            job.finish(|step| {
                                                use qimu_core::store_backup::BackupProgress::*;
                                                if cancel.load(std::sync::atomic::Ordering::Relaxed)
                                                {
                                                    return Err("已取消备份".into());
                                                }
                                                *progress.lock().unwrap_or_else(|e| e.into_inner()) = match step {
                                                    Copying(n) => format!("已复制 {n} 个文件"),
                                                    Verifying(n) => format!("已校验 {n} 个文件"),
                                                };
                                                Ok(())
                                            })
                                        })
                                        .and_then(|n| {
                                            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                                return Err("已取消备份".into());
                                            }
                                            std::fs::rename(&staging, &dest)
                                                .map(|_| {
                                                    format!(
                                                        "备份完成：{}（含 {n} 个文件）",
                                                        dest.display()
                                                    )
                                                })
                                                .map_err(|e| e.to_string())
                                        });
                                    if result.is_err() {
                                        let _ = std::fs::remove_dir_all(&staging);
                                    }
                                    result
                                };
                                let _ = tx.send(run());
                            });
                            if let Err(e) = worker {
                                self.settings.backup_job = None;
                                self.settings.local_backup_note = format!("无法启动备份：{e}");
                            }
                        } else {
                            self.say("本地库尚未打开，无法备份");
                        }
                    }
                }
            });
            if let Some(local) = &self.local {
                let settings = client_settings();
                let last = &settings["last_verified_backup"];
                if last["library"].as_str() == local.root.to_str() && last["time"].is_i64() {
                    ui.add_space(8.0);
                    ui.label(format!("{} · {}", tr("上次校验通过"), fmt_time(i(last, "time"))));
                    ui.weak(s(last, "note"));
                } else if let Some(old) = settings["last_local_backup"].as_str().filter(|_| last.is_null()) {
                    ui.weak(format!("{} · {old}", tr("历史备份记录")));
                } else {
                    ui.weak(tr("当前库暂无已校验的备份"));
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
        ui.add_space(12.0);
        ui.add_enabled_ui(self.settings.backup_job.is_none(), |ui| {
            settings_card(ui, |ui| self.data_directory_ui(ui));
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

        // 媒体压缩入口（XC，用户裁定 2026-12-07 01:35）：
        // 普通员工也要压自己本地的媒体，这张卡挂在全员
        // 可见的「离线缓存」分区，不再放在超管专属的
        // 「高级功能与备份」里；入口仍只有这一处。
        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "媒体压缩",
                "查看本机库内全部图片的体积、引用与压缩状态，逐图选择压衍生（供导出使用，原件不变）或压原件。",
            );
            ui.horizontal(|ui| {
                if q_primary_button(ui, tr("打开媒体压缩")).clicked() {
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

        // 内容健康检查入口（线 C，我方新增）：与媒体压缩同挂
        // 全员可见分区；只读报告查本机库的过期钉版、重复
        // 模块、产品缺失、语言未更新、引用失效与长期无人
        // 维护（默认 180 天，报告内可改），每项可定位跳转，
        // 不自动修复或删除任何内容。
        ui.add_space(12.0);
        settings_card(ui, |ui| {
            section_title(
                ui,
                "内容健康检查",
                "只读检查本机库：过期钉版、重复模块、产品缺失、语言未更新、引用失效、长期无人维护；每项可定位到对应模块、索引或产品。",
            );
            ui.horizontal(|ui| {
                if q_primary_button(ui, tr("打开健康检查")).clicked() {
                    self.open_health_report();
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr("只列问题，不自动修复。"))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            });
        });
    }

    /// 本机缓存路径设置。
    pub(crate) fn cache_path_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(section_title_text("缓存路径（本机设置）"));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "本机缓存目录用于保存缩略图和临时文件。需要离线使用的演示，请保存为本地副本。",
            )
            .size(11.5)
            .line_height(Some(11.5 * SETTINGS_NOTE_LINE_HEIGHT))
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(8.0);
        let effective = cache_dir();
        ui.weak(effective.display().to_string());
        if let Some(rx) = &self.settings.cache_scan {
            match rx.try_recv() {
                Ok(result) => {
                    self.settings.cache_usage = Some(result);
                    self.settings.cache_scan = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.settings.cache_scan = None;
                    self.settings.cache_usage = Some((effective.clone(), Err("统计任务异常退出".into())));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if let Some((path, usage)) = &self.settings.cache_usage {
                if path == &effective {
                    match usage {
                        Ok(n) => ui.label(format!("{:.1} MB", *n as f64 / 1_048_576.0)),
                        Err(e) => ui.label(e),
                    };
                }
            }
            if self.settings.cache_scan.is_some() {
                ui.weak(tr("正在计算…"));
            } else if ui.button(tr("计算缓存大小")).clicked() {
                let (tx, rx) = std::sync::mpsc::channel();
                self.settings.cache_scan = Some(rx);
                let path = effective.clone();
                let ctx = ui.ctx().clone();
                let worker = std::thread::Builder::new().name("cache-size".into()).spawn(move || {
                    let usage = cache_bytes(&path).map_err(|e| e.to_string());
                    let _ = tx.send((path, usage));
                    ctx.request_repaint();
                });
                if let Err(e) = worker {
                    self.settings.cache_scan = None;
                    self.settings.cache_usage = Some((effective.clone(), Err(format!("无法启动统计：{e}"))));
                }
            }
        });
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
                            self.msg = match try_save_client_settings(json!({ "cache_dir": p.to_string_lossy() })) {
                                Ok(()) => "缓存路径已保存，新缓存将写入新目录".into(),
                                Err(e) => format!("缓存路径未保存：{e}"),
                            };
                        }
                        Err(e) => self.msg = format!("缓存路径不可用：{e}"),
                    }
                }
            }
            if ui.button("恢复默认").clicked() {
                if let Err(e) = try_save_client_settings(json!({ "cache_dir": Value::Null })) {
                    self.msg = format!("缓存路径未恢复：{e}");
                    return;
                }
                self.cache_dir_input = default_cache_dir().to_string_lossy().into_owned();
                self.msg = "缓存路径已恢复默认".into();
            }
        });
    }

    fn local_library_summary(&self, ui: &mut egui::Ui) {
        ui.label(mini_title_text(tr("本地库")));
        ui.add_space(4.0);
        let local_diag = match &self.local {
            Some(local) => format!("{} · {}", local.owner.display_name, local.root.display()),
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
    }

    fn data_directory_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(mini_title_text(tr("数据目录")));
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
            local_store::LibraryOrigin::Env => "来自环境变量 QIMU_CLIENT_DATA_DIR",
            local_store::LibraryOrigin::Standard => "标准目录",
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
        ui.label(mini_title_text("自定义数据根目录"));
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
                        if live {
                            "（当前生效）"
                        } else {
                            "（下次启动生效）"
                        }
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
        if relocate_target_blocked(&target) {
            self.say(
                "新目录不是空目录：搬迁要求目标不存在或为空目录，不会覆盖或合并；请换一个空目录",
            );
            return;
        }
        let registered = local_store::update_bootstrap(|b| {
            b.pending_relocate = Some(local_store::PendingRelocate {
                from: current.to_string_lossy().into_owned(),
                to: target.to_string_lossy().into_owned(),
            });
        });
        if let Err(e) = registered {
            self.say(format!("未登记搬迁：{e}"));
            return;
        }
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
                if let Some(sel) = segmented(ui, &["需要审批", "免审直发"], mode_idx) {
                    self.settings.pub_default_mode =
                        if sel == 1 { "auto" } else { "review" }.into();
                }
                ui.add_space(16.0);
                ui.label(tr("非实质修改"));
                let minor_idx = usize::from(self.settings.pub_minor_mode == "direct");
                if let Some(sel) = segmented(ui, &["跟随审批", "免审直改"], minor_idx) {
                    self.settings.pub_minor_mode =
                        if sel == 1 { "direct" } else { "follow" }.into();
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(tr("待审投稿保留天数"));
                ui.add(egui::DragValue::new(&mut self.settings.sub_ttl_days).range(0..=3650));
                ui.label(tr("天"));
                if q_primary_button(ui, tr("保存全局与投稿设置")).clicked()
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
                "备份数据库与内容文件。默认保存到数据目录旁的独立目录，服务器可通过 QIMU_BACKUP_DIR 指定其他磁盘。",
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
                        .add_enabled(
                            is_super,
                            egui::RadioButton::new(next_mode == val, tr(label)),
                        )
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
                    && (q_primary_button(ui, tr("保存策略")).clicked() || mode_changed)
                    && self.require_org_online("保存缓存策略")
                {
                    self.org_write_submit(
                        OrgChannel::Rest,
                        "PUT",
                        "/v1/settings/cache-policy".to_string(),
                        Some(json!({
                            "mode": next_mode,
                            "max_mb": max_mb
                        })),
                        OrgWriteCtx::new("settings:cache-policy")
                            .say("离线缓存策略已保存")
                            .mergeable()
                            .shape(OrgShape::CachePolicy {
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

#[cfg(test)]
mod relocate_target_tests {
    use super::relocate_target_blocked;

    #[test]
    fn cache_usage_includes_nested_files_and_reports_missing_paths() {
        let root = std::env::temp_dir().join(format!(
            "qimu-cache-size-{}-{}", std::process::id(), qimu_core::auth::now_ms()
        ));
        std::fs::create_dir(&root).unwrap();
        let nested = root.join("nested");
        assert!(super::cache_bytes(&nested).is_err());
        std::fs::create_dir(&nested).unwrap();
        assert_eq!(super::cache_bytes(&root).unwrap(), 0);
        std::fs::write(root.join("a"), b"12").unwrap();
        std::fs::write(nested.join("b"), b"345").unwrap();
        assert_eq!(super::cache_bytes(&root).unwrap(), 5);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn registration_guard_mirrors_execution_guard() {
        let base =
            std::env::temp_dir().join(format!("qimu-relocate-target-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // Missing target: execution creates it.
        assert!(!relocate_target_blocked(&base.join("missing")));
        // Empty directory: allowed.
        let empty = base.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(!relocate_target_blocked(&empty));
        // Non-empty ordinary folder: refused at registration.
        let occupied = base.join("occupied");
        std::fs::create_dir_all(&occupied).unwrap();
        std::fs::write(occupied.join("notes.txt"), "x").unwrap();
        assert!(relocate_target_blocked(&occupied));
        // Initialized-but-empty library (holds qimu.db): refused.
        let empty_lib = base.join("empty-lib");
        std::fs::create_dir_all(&empty_lib).unwrap();
        std::fs::write(empty_lib.join("qimu.db"), "").unwrap();
        assert!(relocate_target_blocked(&empty_lib));
        // A plain file is not an empty directory.
        assert!(relocate_target_blocked(&occupied.join("notes.txt")));
        let _ = std::fs::remove_dir_all(&base);
    }
}

pub(crate) struct BackupJob {
    library: std::path::PathBuf,
    rx: std::sync::mpsc::Receiver<Result<String, String>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    progress: std::sync::Arc<std::sync::Mutex<String>>,
}

impl App {
    pub(crate) fn poll_local_backup(&mut self, ui: &egui::Ui) {
        let Some(job) = &self.settings.backup_job else {
            return;
        };
        let (note, verified) = match job.rx.try_recv() {
            Ok(Ok(note)) => {
                let saved = try_save_client_settings(json!({
                    "last_local_backup": note,
                    "last_verified_backup": {
                        "library": job.library, "time": qimu_core::auth::now_ms(), "note": note,
                    }
                }));
                match saved {
                    Ok(()) => (note, true),
                    Err(e) => (format!("{note}；校验记录未保存：{e}"), false),
                }
            }
            Ok(Err(e)) => (format!("{} {e}", tr("备份未完成")), false),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            Err(_) => (tr("备份线程异常退出").to_owned(), false),
        };
        self.settings.backup_job = None;
        if !verified {
            self.settings.local_backup_note = note.clone();
        }
        self.say(note);
    }
}

fn cache_bytes(root: &std::path::Path) -> std::io::Result<u64> {
    let mut dirs = vec![root.to_owned()];
    let mut total = 0u64;
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            if ty.is_dir() {
                dirs.push(entry.path());
            } else if ty.is_file() {
                total = total.saturating_add(entry.metadata()?.len());
            }
        }
    }
    Ok(total)
}
