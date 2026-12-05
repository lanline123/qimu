//! 拖放导入域：从资源管理器把 PPT 文件 / 文件夹拖进客户端窗口导入
//! （用户 2026-12-02 17:07 提出、17:08 确认口径后开工）。
//!
//! 口径（确认稿）：
//! - 拖 PPT 文件（一个 / 多个）松手 = 走现有导入通道导入，与点
//!   「导入 PPT」/ 粘贴文件同一条管线（import_ppt_path_scoped），
//!   拆分 / 判重 / 索引钉版语义一字不变。
//! - 拖文件夹 = 该文件夹的目录结构在目标 scope 里照样新建复制，
//!   递归扫描其中 PPT（扩展名以导入通道为准：.pptx），PPT 在磁盘
//!   上的相对文件夹位置 = 导入后的归属文件夹。
//! - 落点由松手位置定：侧栏文件夹行上松手 = 该文件夹为父；墙面
//!   （含侧栏空白处）松手 = 当前目录顶层（当前选中的文件夹为父，
//!   全部 / 未分类时即根级）。
//! - 双 scope 分工：拖入 #20 索引侧 → 索引按结构归位，拆出的内容
//!   块无指定位置 → 页面 scope「未分类」；拖入 #30 页面侧 → 内容
//!   块按结构归位，生成的索引 → 索引 scope「未分类」。
//! - 边角（已定）：同名同级文件夹合并进既有那个（不建重名兄弟）；
//!   非 PPT 文件忽略（汇总里点名）；空子文件夹照样建。
//!
//! 拖放通路：forked egui 的 RawInput 自带 hovered_files /
//! dropped_files（egui-winit 把 winit 的 HoveredFile /
//! DroppedFile 事件映射进来，原生平台为绝对路径）——本模块之前
//! 全仓无人消费。侧栏行命中复用 folder_tree 当帧的 row_rects 与
//! 既有卡片拖拽同一套虚线吸附框；窗口其余位置的松手由
//! os_drop_wall_catch 在 workspace 绘制后兜底（文件夹行已认领的
//! 以 os_drop_claimed 为记）。

use super::*;

/// One queued drag-and-drop import: the deck file plus BOTH
/// scopes' landings, resolved at drop time (the folder chains
/// are built before the first import starts, so a queued job's
/// folders exist by the time it runs). Exactly one of the two
/// folders carries the drop's structure; the other is None —
/// the 未分类 landing — per the dual-scope caliber above.
#[derive(Clone)]
pub(super) struct DropImportJob {
    pub(super) path: std::path::PathBuf,
    pub(super) content_folder: Option<String>,
    pub(super) index_folder: Option<String>,
    /// When present, the file goes through the canonical module
    /// import (`import_module_ppt_path`) into this module.
    pub(super) module_id: Option<String>,
    /// When present, the file is imported as NEW canonical
    /// modules -- one per plan block (line P5-3) -- created
    /// under this (group, folder) placement by the import
    /// itself once its plan is settled, never eagerly at drop
    /// time.
    pub(super) new_module: Option<(String, String)>,
    /// The per-page plan (paste plan, user ruling
    /// 2026-12-02): set from the drop's surface at job
    /// assembly — a content (#30) drop runs per-page, an
    /// index (#20) drop keeps the standing import behavior.
    pub(super) per_page: bool,
}

/// The scan of one drop: every PPT found with its relative
/// folder chain (component names from the dropped root down to
/// the folder holding the file; empty for a loose file), every
/// directory chain the tree copy must create (each a prefix
/// chain, shallowest first), and the names of the non-PPT files
/// that were ignored.
struct DropScan {
    files: Vec<(std::path::PathBuf, Vec<String>)>,
    dirs: Vec<Vec<String>>,
    skipped: Vec<String>,
}

fn is_pptx(p: &std::path::Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
}

fn path_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Recursive walk of one dropped directory: `chain` is the
/// component path of `dir` itself (its last component is dir's
/// own name). Every directory visited — empty ones included —
/// is recorded for the tree copy; every .pptx inside is filed
/// under the chain of the folder holding it. Entries are
/// visited in name order so the import queue order is stable
/// across drops of the same tree. Depth is capped: a pathological
/// tree (symlink loops) stops descending instead of hanging the
/// UI thread — the scan is the only synchronous part of a drop.
fn scan_dir(dir: &std::path::Path, chain: &[String], depth: usize, out: &mut DropScan) {
    out.dirs.push(chain.to_vec());
    if depth >= 32 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<std::path::PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort_by_key(|p| path_name(p));
    for p in entries {
        if p.is_dir() {
            let mut sub = chain.to_vec();
            sub.push(path_name(&p));
            scan_dir(&p, &sub, depth + 1, out);
        } else if is_pptx(&p) {
            out.files.push((p, chain.to_vec()));
        } else {
            out.skipped.push(path_name(&p));
        }
    }
}

fn scan_drop(paths: &[std::path::PathBuf]) -> DropScan {
    let mut out = DropScan {
        files: Vec::new(),
        dirs: Vec::new(),
        skipped: Vec::new(),
    };
    for p in paths {
        if p.is_dir() {
            scan_dir(p, &[path_name(p)], 0, &mut out);
        } else if is_pptx(p) && p.is_file() {
            out.files.push((p.clone(), Vec::new()));
        } else {
            out.skipped.push(path_name(p));
        }
    }
    // Shallowest first, so a chain's parent always exists (in
    // the library or in the ensure cache) before its children.
    out.dirs.sort_by_key(|c| c.len());
    out.dirs.dedup();
    out
}

impl App {
    /// Resolve (or create) the folder at the end of `chain`
    /// under `parent` in `scope`, walking component by component.
    /// Same-name caliber: a sibling with the same name in the
    /// same scope IS the folder — the chain merges into it
    /// instead of minting a namesake. `cache` memoizes chains
    /// resolved during this drop (self.folders is only reloaded
    /// once, after the whole tree is built). Returns the folder
    /// id, or None for an empty chain (= `parent` itself).
    fn drop_ensure_chain(
        &mut self,
        scope: &str,
        parent: &Option<String>,
        chain: &[String],
        cache: &mut std::collections::HashMap<Vec<String>, Option<String>>,
        created: &mut usize,
    ) -> Result<Option<String>, String> {
        let mut cur = parent.clone();
        let mut prefix: Vec<String> = Vec::new();
        for name in chain {
            prefix.push(name.clone());
            if let Some(hit) = cache.get(&prefix) {
                cur = hit.clone();
                continue;
            }
            let existing = self
                .folders
                .iter()
                .find(|f| {
                    s(f, "scope") == scope
                        && s(f, "name") == *name
                        && s(f, "parent_id") == cur.as_deref().unwrap_or("")
                })
                .map(|f| s(f, "id"));
            let id = match existing {
                Some(id) if !id.is_empty() => Some(id),
                _ => {
                    let v = self.call_work(
                        "POST",
                        "/v1/folders",
                        Some(json!({
                            "name": name,
                            "parent_id": cur,
                            "scope": scope,
                        })),
                    )?;
                    *created += 1;
                    let id = s(&v, "id");
                    if id.is_empty() {
                        None
                    } else {
                        Some(id)
                    }
                }
            };
            cache.insert(prefix.clone(), id.clone());
            cur = id;
        }
        Ok(cur)
    }

    /// Handle one OS drop on the index (#20) or content (#30)
    /// surface: `scope` is that surface's folder-tree scope and
    /// `parent` the resolved landing folder (a sidebar row's id,
    /// or the current directory for a wall drop; None = root).
    /// The folder tree copy and the scan run synchronously (they
    /// are directory reads + folder creates only); the decks
    /// themselves enter the standing import pipeline one at a
    /// time through the drop queue, exactly like pasted files.
    pub(super) fn handle_os_drop(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        scope: &str,
        parent: Option<String>,
    ) {
        if paths.is_empty() {
            return;
        }
        if !self.need_identity_local("拖放导入") {
            return;
        }
        // The #30 wall's drops left the legacy unit pipeline
        // with the phase-4 switch (line Q): a content-scope drop
        // always lands in the canonical module model — one fresh
        // module per deck, one fresh draft per import — whatever
        // face received it (the wall catch below and the sidebar
        // folder tree's claim both pass through here). The index
        // scope's drops run through the scoped pipeline funnel,
        // which line P5-8 switched to the same canonical import
        // flow: new modules in the import group, the auto-index
        // filed into the dropped index folder.
        if scope == "content" {
            self.handle_module_wall_os_drop(paths, parent);
            return;
        }
        let scan = scan_drop(&paths);
        if scan.files.is_empty() && scan.dirs.is_empty() {
            if !scan.skipped.is_empty() {
                self.say(format!(
                    "{} 不是可导入的 PPT 文件，已跳过",
                    scan.skipped.join("、")
                ));
            }
            return;
        }
        // Build the folder tree copy first: every directory in
        // the dropped trees, then each file's chain (cache hits
        // by then). A chain that fails to build drops its files
        // with it — named in the summary, never silently
        // rehomed somewhere the user did not drop them.
        let mut cache: std::collections::HashMap<Vec<String>, Option<String>> =
            std::collections::HashMap::new();
        let mut created = 0usize;
        let mut failed_chains: Vec<String> = Vec::new();
        for chain in &scan.dirs {
            if self
                .drop_ensure_chain(scope, &parent, chain, &mut cache, &mut created)
                .is_err()
            {
                failed_chains.push(chain.join("/"));
            }
        }
        if created > 0 {
            self.reload_folders();
        }
        let mut jobs: Vec<DropImportJob> = Vec::new();
        let mut failed_files: Vec<String> = Vec::new();
        for (path, chain) in &scan.files {
            let folder = if chain.is_empty() {
                Ok(parent.clone())
            } else {
                self.drop_ensure_chain(scope, &parent, chain, &mut cache, &mut created)
            };
            match folder {
                Ok(folder) => {
                    let (content_folder, index_folder) = if scope == "index" {
                        (None, folder)
                    } else {
                        (folder, None)
                    };
                    jobs.push(DropImportJob {
                        path: path.clone(),
                        content_folder,
                        index_folder,
                        module_id: None,
                        new_module: None,
                        per_page: scope == "content",
                    });
                }
                Err(_) => failed_files.push(path_name(path)),
            }
        }
        // Start the first deck now when the pipeline is idle;
        // the rest drain one at a time (the pipeline's latch is
        // `importing` itself, shared with every other channel).
        let total = jobs.len();
        let mut it = jobs.into_iter();
        if self.importing.is_none() && self.drop_import_queue.is_empty() {
            if let Some(first) = it.next() {
                self.start_drop_job(first);
            }
        }
        self.drop_import_queue.extend(it);
        // One honest summary on the standing toast: what will
        // import, what the tree copy built, what was skipped,
        // what failed. Per-deck success / failure keeps arriving
        // through the import pipeline's own events afterwards.
        let mut parts: Vec<String> = Vec::new();
        if total > 0 {
            parts.push(format!("开始拖放导入：{total} 份 PPT"));
        }
        if created > 0 {
            parts.push(format!("新建 {created} 个文件夹"));
        }
        if !scan.skipped.is_empty() {
            parts.push(format!(
                "跳过 {} 个非 PPT 文件（{}）",
                scan.skipped.len(),
                scan.skipped.join("、")
            ));
        }
        if !failed_chains.is_empty() {
            parts.push(format!(
                "文件夹「{}」建立失败",
                failed_chains.join("、")
            ));
        }
        if !failed_files.is_empty() {
            parts.push(format!(
                "{} 因所在文件夹建立失败未导入",
                failed_files.join("、")
            ));
        }
        if !parts.is_empty() {
            self.say(parts.join("；"));
        }
    }

    fn start_drop_job(&mut self, job: DropImportJob) {
        if let Some(module_id) = job.module_id {
            self.import_module_ppt_path(job.path, module_id);
        } else if let Some((group_id, folder_id)) = job.new_module {
            self.import_module_ppt_new_path(job.path, group_id, folder_id);
        } else {
            self.import_ppt_path_scoped(
                job.path,
                job.content_folder,
                job.index_folder,
                None,
                job.per_page,
            );
        }
    }

    /// OS drops on the canonical #31 workspace are one-file/one-draft:
    /// each PPT in a dropped selection gets its own fresh module version.
    /// No legacy unit or folder landing is created on this path.
    pub(super) fn handle_module_os_drop(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        module_id: String,
    ) {
        if paths.is_empty() { return; }
        if !self.need_identity_local("导入模块版本") { return; }
        if self.local.is_none() {
            self.say("新模块版本导入目前需要本地工作区".to_string());
            return;
        }
        let scan = scan_drop(&paths);
        if scan.files.is_empty() {
            if !scan.skipped.is_empty() {
                self.say(format!("已跳过非 PPT 文件：{}", scan.skipped.join("、")));
            }
            return;
        }
        let mut jobs = scan.files.into_iter().map(|(path, _)| DropImportJob {
            path,
            content_folder: None,
            index_folder: None,
            module_id: Some(module_id.clone()),
            new_module: None,
            per_page: true,
        }).collect::<Vec<_>>();
        let total = jobs.len();
        if self.importing.is_none() && self.drop_import_queue.is_empty() {
            if !jobs.is_empty() {
                self.start_drop_job(jobs.remove(0));
            }
        }
        self.drop_import_queue.extend(jobs);
        let mut summary = format!("已排队 {total} 份 PPT；每份文件将创建一个全新草稿");
        if !scan.skipped.is_empty() {
            summary.push_str(&format!("；跳过 {} 个非 PPT 文件", scan.skipped.len()));
        }
        self.say(summary);
    }

    /// OS drops on the #30 module wall (phase-4 canonical
    /// switch, line Q): every dropped deck is imported as NEW
    /// canonical module(s) -- the deck is opened first and its
    /// plan decides the modules (line P5-3): one block per
    /// module, so a sectioned deck becomes several modules
    /// named after their sections once the plan prompt is
    /// confirmed, and a sectionless deck the single module
    /// named after the file, as before. The modules are
    /// created by the import commit itself, never eagerly
    /// here, so cancelling the plan leaves nothing behind.
    /// Page-level fingerprint reuse applies inside the
    /// import, and the canonical import's whole-deck check
    /// (line P5-2) runs at the open: when the deck's exact
    /// page sequence already exists as an index, the
    /// three-choice prompt (open existing / import anyway /
    /// cancel) comes first — it is a hint, not a veto, and
    /// dropping the same file twice and choosing "import
    /// anyway" still creates fresh modules, while opening
    /// the existing index or cancelling leaves nothing
    /// behind on this path. Folder trees in the drop
    /// keep their landing semantics -- the chain is resolved
    /// (or created) in the shared folder table and each new
    /// module is filed under its deck's folder. (Drops on the
    /// canonical workspace with a module selected keep their
    /// own road -- drafts into that module,
    /// handle_module_os_drop above.)
    pub(super) fn handle_module_wall_os_drop(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        parent: Option<String>,
    ) {
        let scan = scan_drop(&paths);
        if scan.files.is_empty() && scan.dirs.is_empty() {
            if !scan.skipped.is_empty() {
                self.say(format!(
                    "{} 不是可导入的 PPT 文件，已跳过",
                    scan.skipped.join("、")
                ));
            }
            return;
        }
        let mut cache: std::collections::HashMap<Vec<String>, Option<String>> =
            std::collections::HashMap::new();
        let mut created_folders = 0usize;
        let mut failed_chains: Vec<String> = Vec::new();
        for chain in &scan.dirs {
            if self
                .drop_ensure_chain("content", &parent, chain, &mut cache, &mut created_folders)
                .is_err()
            {
                failed_chains.push(chain.join("/"));
            }
        }
        if created_folders > 0 {
            self.reload_folders();
        }
        let mut jobs: Vec<DropImportJob> = Vec::new();
        let mut failed_files: Vec<String> = Vec::new();
        for (path, chain) in &scan.files {
            let folder = if chain.is_empty() {
                Ok(parent.clone())
            } else {
                self.drop_ensure_chain("content", &parent, chain, &mut cache, &mut created_folders)
            };
            let Ok(folder) = folder else {
                failed_files.push(path_name(path));
                continue;
            };
            jobs.push(DropImportJob {
                path: path.clone(),
                content_folder: None,
                index_folder: None,
                module_id: None,
                new_module: Some((
                    self.content.import_group.clone(),
                    folder.unwrap_or_default(),
                )),
                per_page: true,
            });
        }
        let total = jobs.len();
        let mut it = jobs.into_iter();
        if self.importing.is_none() && self.drop_import_queue.is_empty() {
            if let Some(first) = it.next() {
                self.start_drop_job(first);
            }
        }
        self.drop_import_queue.extend(it);
        let mut parts: Vec<String> = Vec::new();
        if total > 0 {
            parts.push(format!("开始拖放导入：{total} 份 PPT，每份将按其章节计划新建模块"));
        }
        if created_folders > 0 {
            parts.push(format!("新建 {created_folders} 个文件夹"));
        }
        if !scan.skipped.is_empty() {
            parts.push(format!(
                "跳过 {} 个非 PPT 文件（{}）",
                scan.skipped.len(),
                scan.skipped.join("、")
            ));
        }
        if !failed_chains.is_empty() {
            parts.push(format!(
                "文件夹「{}」建立失败",
                failed_chains.join("、")
            ));
        }
        if !failed_files.is_empty() {
            parts.push(format!(
                "{} 未能新建文件夹，未导入",
                failed_files.join("、")
            ));
        }
        if !parts.is_empty() {
            self.say(parts.join("；"));
        }
    }

    /// Drain one queued drop import when the pipeline is idle
    /// (called every frame from the app update, next to
    /// paste_import_drain).
    pub(super) fn drop_import_drain(&mut self) {
        if self.importing.is_some() || self.drop_import_queue.is_empty() {
            return;
        }
        let job = self.drop_import_queue.remove(0);
        self.start_drop_job(job);
    }

    /// The wall-side catch for OS drops, run after the workspace
    /// has drawn (so the sidebar's folder tree has already had
    /// its chance to claim a drop that landed on a folder row —
    /// see the folder_tree segment and `os_drop_claimed`). An
    /// unclaimed drop on the #20 / #30 surfaces lands at the
    /// current directory's top level: the sidebar selection is
    /// the parent, with the 未分类 caliber (全部 and the 未分类
    /// sentinel both normalize to no folder = root). Drops on
    /// every other page are not handled and not faked — the
    /// files simply do nothing there. While files hover, a hint
    /// label at the pointer names the landing (the folder row's
    /// own hint when the tree set one, else the wall's).
    /// The #20 drop landing's folder seat (line DF3, gap
    /// G8): the canonical face's seat while it stands, the
    /// legacy overview seat otherwise. Raw seat — the
    /// 未分类 caliber (全部 and the Some("") sentinel both
    /// read as no folder) is the callers' `.filter` on top.
    fn index_drop_seat(&self) -> Option<String> {
        if self.index.canonical_workspace {
            self.index.canonical_folder.clone()
        } else {
            self.index.overview_folder.clone()
        }
    }

    pub(super) fn os_drop_wall_catch(&mut self, ui: &mut egui::Ui) {
        let hovered = ui.input(|i| !i.raw.hovered_files.is_empty());
        if hovered && matches!(self.page, Page::Index | Page::Content) {
            let text = self.os_drop_hint.clone().unwrap_or_else(|| {
                if self.page == Page::Content && self.content.module_workspace {
                    return if self.content.module_selected_id.is_some() {
                        "松手导入：每份 PPT 创建一个全新模块草稿".to_string()
                    } else {
                        "请先选择目标模块，再拖入 PPT".to_string()
                    };
                }
                let (scope_word, folder) = match self.page {
                    Page::Index => (
                        "索引",
                        self.index_drop_seat().filter(|f| !f.is_empty()),
                    ),
                    _ => (
                        "模块",
                        self.content
                            .folder_filter
                            .clone()
                            .filter(|f| !f.is_empty()),
                    ),
                };
                let name = folder
                    .as_deref()
                    .map(|id| self.folder_name(id))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "未分类".to_string());
                if self.page == Page::Content {
                    // The #30 wall's drops create one new module
                    // per deck since the phase-4 switch (line Q);
                    // the hint names that landing, not the
                    // retired unit-pipeline one.
                    format!("松手导入到「{name}」：每份 PPT 新建一个模块")
                } else {
                    format!("松手导入到{scope_word}目录「{name}」")
                }
            });
            if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                egui::Area::new(egui::Id::new("os_drop_hint"))
                    .fixed_pos(pos + egui::vec2(14.0, 18.0))
                    .order(egui::Order::Foreground)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(text);
                        });
                    });
            }
        }
        let dropped: Vec<std::path::PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() || self.os_drop_claimed {
            return;
        }
        match self.page {
            Page::Index => {
                let parent = self.index_drop_seat().filter(|f| !f.is_empty());
                self.handle_os_drop(dropped, "index", parent);
            }
            Page::Content => {
                if self.content.module_workspace {
                    if let Some(module_id) = self.content.module_selected_id.clone() {
                        self.handle_module_os_drop(dropped, module_id);
                    } else {
                        self.say("请先选择目标模块，再拖入 PPT".to_string());
                    }
                } else {
                    let parent = self.content.folder_filter.clone().filter(|f| !f.is_empty());
                    self.handle_os_drop(dropped, "content", parent);
                }
            }
            _ => {}
        }
    }
}
