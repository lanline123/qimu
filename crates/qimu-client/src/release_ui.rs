use super::*;
use crate::index::BuildIndexSession;
use std::sync::{Arc, atomic::{AtomicU8, Ordering}};
use std::time::{Duration, Instant};

const DRAFT: &str = "index_build_autosave";
pub(crate) const READING: u8 = 1;
pub(crate) const SPLITTING: u8 = 2;
pub(crate) const CANCEL: u8 = 3;
pub(crate) const COMMITTING: u8 = 4;

#[derive(Default)]
pub(crate) struct ReleaseUi {
    pub import_stage: Arc<AtomicU8>,
    pub progress: Option<(usize, usize)>,
    pub last_export: Option<(std::path::PathBuf, Instant)>,
    pub detail: String,
    /// The shown message `detail` belongs to, so a later plain
    /// message can clear the stale detail without wiping the
    /// one say() just recorded for the current message.
    pub detail_msg: String,
    last_save_error: String,
    original: String,
    draft_root: Option<std::path::PathBuf>,
    recover: Option<BuildIndexSession>,
    saved: Option<BuildIndexSession>,
    undo: Vec<BuildIndexSession>,
    redo: Vec<BuildIndexSession>,
    next_save: Option<Instant>,
    welcome: Option<bool>,
    disconnected: bool,
}

impl App {
    pub(crate) fn begin_import_status(&mut self) -> Arc<AtomicU8> {
        self.release_ui.progress = None;
        self.release_ui.import_stage = Arc::new(AtomicU8::new(READING));
        self.release_ui.import_stage.clone()
    }

    pub(crate) fn export_saved(&mut self, path: &std::path::Path) {
        self.release_ui.last_export = Some((path.to_owned(), Instant::now()));
    }

    fn sync_index_draft(&mut self, ctx: &egui::Context) {
        let Some(local) = self.local.as_ref() else { return };
        let state = &mut self.release_ui;
        if state.draft_root.as_ref() != Some(&local.root) {
            let Ok(store) = local.store.try_lock() else { return };
            let Ok(raw) = store.get_setting(DRAFT) else { return };
            state.original = raw.unwrap_or_default();
            state.recover = serde_json::from_str(&state.original).ok();
            state.draft_root = Some(local.root.clone());
            state.saved = None;
            state.undo.clear();
            state.redo.clear();
            state.next_save = None;
            state.last_save_error.clear();
        }
        if state.recover.is_some() || state.saved == self.build_index { return; }
        if state.next_save.is_some_and(|t| Instant::now() < t) {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        let Ok(store) = local.store.try_lock() else {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        };
        let data = match &self.build_index {
            Some(session) => match serde_json::to_string(session) {
                Ok(data) => data,
                Err(_) => return,
            },
            None => String::new(),
        };
        state.next_save = Some(Instant::now() + Duration::from_millis(650));
        if let Err(e) = store.save_index_draft(&state.original, &data) {
            // Same failure retried on the throttle must not
            // re-toast every beat; a CAS conflict is not a
            // disk-space problem and must not be worded as one.
            if state.last_save_error != e {
                self.msg = if e.contains("另一个窗口已更改") {
                    format!("草稿未保存：{e}。对方窗口处理完后本窗口会自动重试保存。")
                } else {
                    format!("草稿未保存，请检查本地库可用空间：{e}")
                };
                state.last_save_error = e;
            }
            return;
        }
        state.last_save_error.clear();
        state.original = data;
        if self.build_index.is_none() {
            state.undo.clear();
            state.redo.clear();
        } else if let Some(old) = state.saved.take() {
            if state.undo.len() >= 32 { state.undo.remove(0); }
            state.undo.push(old);
            state.redo.clear();
        }
        state.saved = self.build_index.clone();
    }

    fn restore_draft(&mut self, restore: bool) {
        let Some(local) = self.local.as_ref() else { return };
        if !restore {
            if let Err(e) = local.lock_timed("discard_draft").save_index_draft(&self.release_ui.original, "") {
                self.msg = format!("草稿清除失败：{e}");
                return;
            }
        }
        if !restore { self.release_ui.original.clear(); }
        if let Some(mut draft) = self.release_ui.recover.take() {
            if restore {
                draft.drill_module = None;
                draft.sort_drag = None;
                if let Some(seed) = &draft.reselect {
                    self.index.canonical_selected_id = Some(seed.index_id.clone());
                    self.index.canonical_branch = seed.branch.clone();
                }
                self.release_ui.saved = Some(draft.clone());
                self.build_index = Some(draft);
                self.navigate_to(Page::Content);
            }
        }
    }

    fn step_draft(&mut self, undo: bool) {
        let Some(local) = self.local.as_ref() else { return };
        let state = &mut self.release_ui;
        let (from, to) = if undo { (&mut state.undo, &mut state.redo) }
            else { (&mut state.redo, &mut state.undo) };
        let Some(next) = from.last().cloned() else { return };
        let Ok(raw) = serde_json::to_string(&next) else { return };
        if let Err(e) = local.lock_timed("draft_step").save_index_draft(&state.original, &raw) {
            self.msg = format!("无法保存草稿：{e}");
            return;
        }
        state.original = raw;
        from.pop();
        state.saved = Some(next.clone());
        if let Some(old) = self.build_index.replace(next) { to.push(old); }
    }

    pub(crate) fn release_status(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        self.sync_index_draft(ctx);
        if self.view_slots.show.is_some() { return; }
        let offline = self.named_session_active() && self.org_unreachable.get();
        if offline != self.release_ui.disconnected {
            self.release_ui.disconnected = offline;
            if offline { self.say("组织连接中断，正在自动重连。本地编辑可继续。"); }
            else if self.named_session_active() { self.say("组织连接已恢复"); }
        }
        if offline { ctx.request_repaint_after(Duration::from_secs(1)); }
        let mut welcome = *self.release_ui.welcome.get_or_insert_with(|| !qimu_home().join(".welcome-done").exists());
        if welcome {
            // Existing users predate .welcome-done: a saved
            // connection or a library already holding content
            // files counts as welcomed, permanently — so a
            // later logout cannot spring the window either.
            let library_used = self.local.as_ref().is_some_and(|l| {
                std::fs::read_dir(l.root.join("files")).is_ok_and(|entries| {
                    entries.flatten().any(|entry| {
                        entry.path().is_file() || std::fs::read_dir(entry.path())
                            .is_ok_and(|mut sub| sub.next().is_some())
                    })
                })
            });
            if !self.conns.is_empty() || library_used {
                self.release_ui.welcome = Some(false);
                let _ = std::fs::create_dir_all(qimu_home());
                let _ = std::fs::write(qimu_home().join(".welcome-done"), b"1");
                welcome = false;
            }
        }
        if self.release_ui.recover.is_some() &&
            self.local.as_ref().map(|l| &l.root) == self.release_ui.draft_root.as_ref() && self.local.is_some() {
            // Never hide an undecided recovery behind a new
            // session: autosave is paused while it stands, and
            // the old draft is only dropped by an explicit
            // 放弃草稿. 继续编辑 stays disabled while a session
            // is open so it cannot silently replace it.
            egui::Window::new("发现未完成的索引").collapsible(false).resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
                    if let Some(draft) = &self.release_ui.recover {
                        ui.label(format!("{} · {} 个模块", draft.name, draft.picks.len()));
                    }
                    if self.build_index.is_some() {
                        ui.label("当前正在编辑新的索引：先处理这份未完成草稿，当前修改才会自动保存。");
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.build_index.is_none(), egui::Button::new("继续编辑")).clicked() { self.restore_draft(true); }
                        if ui.button("放弃草稿").clicked() { self.restore_draft(false); }
                    });
                });
            if self.build_index.is_none() { return; }
        }
        if welcome && self.conns.is_empty() && !self.login_open && self.build_index.is_none() {
            egui::Window::new("欢迎使用启幕").collapsible(false).resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
                    ui.label("本地整理和放映无需登录。共享与审核需要连接组织。");
                    ui.horizontal(|ui| {
                        let local = ui.button("使用本地库").clicked();
                        let org = ui.button("连接组织").clicked();
                        if local || org {
                            self.release_ui.welcome = Some(false);
                            let _ = std::fs::create_dir_all(qimu_home());
                            let _ = std::fs::write(qimu_home().join(".welcome-done"), b"1");
                            if org { self.login_open = true; }
                            else if self.page == Page::Home { self.navigate_to(Page::Content); }
                        }
                    });
                });
            return;
        }
        let (pdf, pptx) = self.single_export_in_flight();
        if self.release_ui.last_export.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs() >= 12) {
            self.release_ui.last_export = None;
        }
        if self.importing.is_none() {
            self.release_ui.progress = None;
            self.release_ui.import_stage.store(0, Ordering::Release);
        }
        if self.build_index.is_none() && self.importing.is_none() && !pdf && !pptx &&
            self.release_ui.last_export.is_none() && !offline { return; }
        egui::Area::new(egui::Id::new("release_status")).order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0)).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    if offline { ui.label("离线 · 自动重连中"); }
                    if self.build_index.is_some() {
                        let blocked = self.release_ui.recover.is_some();
                        let saved = !blocked && self.build_index == self.release_ui.saved;
                        ui.horizontal(|ui| {
                            ui.label(if blocked { "先处理未完成草稿，当前修改暂未保存" }
                                else if saved { "草稿已保存" } else { "正在保存草稿" });
                            if ui.add_enabled(saved && !self.release_ui.undo.is_empty(), egui::Button::new("撤销")).clicked() {
                                self.step_draft(true);
                            }
                            if ui.add_enabled(saved && !self.release_ui.redo.is_empty(), egui::Button::new("重做")).clicked() {
                                self.step_draft(false);
                            }
                        });
                    }
                    if self.importing.is_some() && self.module_import_plan_prompt.is_none() {
                        let stage = self.release_ui.import_stage.load(Ordering::Acquire);
                        if let Some((done, total)) = self.release_ui.progress {
                            ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                .desired_width(230.0).text(format!("已导入 {done}/{total} · 剩余 {} 页", total.saturating_sub(done))));
                        }
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(match stage { READING => "正在读取并分析", CANCEL => "正在停止", _ => "正在导入" });
                            if matches!(stage, READING | SPLITTING) &&
                                ui.button(if stage == READING { "取消" } else { "暂停拆分" }).clicked() {
                                let _ = self.release_ui.import_stage.compare_exchange(stage, CANCEL, Ordering::AcqRel, Ordering::Acquire);
                            }
                        });
                    }
                    if pdf || pptx {
                        ui.horizontal(|ui| { ui.spinner(); ui.label(if pdf { "正在导出 PDF" } else { "正在导出 PPTX" }); });
                    }
                    if let Some((file, _)) = &self.release_ui.last_export {
                        ctx.request_repaint_after(Duration::from_secs(1));
                        if ui.button("打开导出目录").clicked() {
                            if let Some(dir) = file.parent() {
                                #[cfg(windows)]
                                let result = std::process::Command::new("explorer.exe").arg(dir).spawn();
                                #[cfg(not(windows))]
                                let result = spawn_open(dir);
                                if let Err(e) = result { self.msg = format!("打开目录失败：{e}"); }
                            }
                            self.release_ui.last_export = None;
                        }
                    }
                });
            });
    }
}

/// Cache only findings, never the deck bytes. Repeated play of the same
/// slides does not decompress them again for the preflight.
pub(crate) fn check_show<'a>(parts: impl Iterator<Item = &'a [u8]>) -> Result<String, String> {
    use std::collections::{BTreeSet, HashMap};
    use std::sync::{Mutex, OnceLock};
    use qimu_core::pptx::{Package, IntegrityScope, slides, integrity_issues};
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut names = BTreeSet::new();
    let mut nonempty = false;
    for (pos, bytes) in parts.enumerate() {
        nonempty = true;
        let key = qimu_core::store::sha256_hex(bytes);
        let hit = cache.lock().ok().and_then(|map| map.get(&key).cloned());
        if let Some(found) = hit {
            names.extend(found);
            continue;
        }
        let pkg = Package::load(bytes).map_err(|e| format!("第 {} 项读取失败：{e}", pos + 1))?;
        if slides(&pkg)?.is_empty() { return Err(format!("第 {} 项缺少幻灯片", pos + 1)); }
        if let Some(issue) = integrity_issues(&pkg, IntegrityScope::Structural).into_iter()
            .find(|issue| issue.check == "relationships") {
            return Err(format!("第 {} 项缺少页面或媒体资源，请修复后重试：{}", pos + 1, issue.detail));
        }
        let mut found = BTreeSet::new();
        for (path, data) in &pkg.parts {
            if !path.starts_with("ppt/slides/") || !path.ends_with(".xml") { continue; }
            let xml = String::from_utf8_lossy(data);
            for tail in xml.split("typeface=\"").skip(1) {
                if let Some((name, _)) = tail.split_once('"') {
                    if !name.is_empty() && !name.starts_with('+') && name.len() < 128 {
                        found.insert(name.to_owned());
                    }
                }
            }
        }
        if let Ok(mut map) = cache.lock() {
            if map.len() >= 2048 { map.clear(); }
            map.insert(key, found.iter().cloned().collect());
        }
        names.extend(found);
    }
    if !nonempty { return Err("没有可放映的页面".into()); }
    if names.is_empty() { return Ok(String::new()); }
    let mut fonts = fontique::Collection::new(fontique::CollectionOptions {
        shared: true, system_fonts: true,
    });
    let missing: Vec<_> = names.into_iter().filter(|name| fonts.family_id(name).is_none()).take(5).collect();
    Ok(if missing.is_empty() { String::new() } else {
        format!(" · 系统未找到以下字体，排版可能变化：{}", missing.join("、"))
    })
}
