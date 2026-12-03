//! 本地面：`qimu lib …` —— 直开本机库（qimu-core `Store`），零网络。
//!
//! 与客户端进程内的 local_store 走同一条 core 路径：同一个 `Store`、
//! 同一套写语义（发布治理、回收站、导入编排都在 core 里），打开库时
//! 做与 `LocalStore::open` 相同的准备（种子所有者、默认组「本机」与
//! 其四项授权），并持有同一把咨询锁 `qimu-local.lock`——客户端开着
//! 时 CLI 拒绝打开同一库，反之亦然（锁协议逐字对齐客户端实现）。
//!
//! 库定位与客户端 `library_dir()` 同一优先级（见 `resolve_library`），
//! 但 CLI 不做客户端启动时的旧库发现/搬迁/救援：只定位、只打开现状。
//! 命令图与口径见 qimu-cli-full/DESIGN.md。

use base64::Engine as _;
use clap::Subcommand;
use qimu_core::import::{ImportBlockSpec, ImportOpened};
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::model::{EntryPolicy, Id, IndexEntry};
use qimu_core::store::{FolderDeleteMode, Store, UserRec};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------------- 输出 ----------------

/// 本地面的输出口径：缺省人类可读，`--json` 时输出 JSON。
/// 两种模式携带同一份数据（命令先构造 Value，人类文本由同一数据排版）。
struct Out {
    json: bool,
}

impl Out {
    fn emit(&self, v: &Value, human: String) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
        } else {
            println!("{human}");
        }
    }

    /// 纯数据命令（get/list 类）的人类形态：键值/行列由调用方排版，
    /// 这里只负责二选一。
    fn data(&self, v: &Value, human: String) {
        self.emit(v, human);
    }

    fn ok(&self, human: &str) {
        self.emit(&json!({ "ok": true }), human.to_string());
    }
}

fn val<T: serde::Serialize>(t: &T) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

/// 破坏性命令的确认门：没有 `--yes` 一律拒绝（DESIGN §2.4）。
fn require_yes(yes: bool, what: &str) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err(format!(
            "{what}是破坏性操作：确认执行请加 --yes（缺省拒绝，未做任何改动）"
        ))
    }
}

// ---------------- 库定位 ----------------

/// 用户自定义数据根（与客户端 `custom_data_root` 同口径）：
/// 指针文件在旧根旁边的引导层 `<home>/.qimu-data-root.json`，
/// 根解析之前就能读到。缺失或损坏读作「未设置自定义」。
fn custom_data_root(legacy: &Path) -> Option<PathBuf> {
    let pointer = legacy.parent()?.join(".qimu-data-root.json");
    let v = read_json_file(&pointer);
    let s = v.get("custom_root")?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// 客户端的每用户数据根（与客户端 qimu_home 同口径）：用户
/// 自定义（指针文件）优先，其次 Windows 上 D 盘存在时为
/// `D:\QimuData`，否则为旧根 `~/.qimu`。与客户端的差别：
/// CLI 只读定位、从不执行迁移——目标根尚无数据而数据还在
/// 当前根时（客户端还没在新版本上启动过），CLI 按数据现址
/// 读，客户端下次启动完成迁移后 CLI 自然跟随新根。
pub(crate) fn qimu_home() -> PathBuf {
    let legacy = {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_else(|_| ".".into());
        Path::new(&home).join(".qimu")
    };
    let has = |p: &Path| {
        std::fs::read_dir(p)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    };
    let custom = custom_data_root(&legacy);
    if let Some(c) = &custom {
        if has(c) {
            return c.clone();
        }
    }
    #[cfg(target_os = "windows")]
    {
        if Path::new("D:\\").is_dir() {
            let cand = PathBuf::from("D:\\QimuData");
            if has(&cand) || (!has(&legacy) && custom.is_none()) {
                return cand;
            }
        }
    }
    if !has(&legacy) {
        // 任何根都还没有数据：已登记的自定义根就是客户端
        // 下次启动要落的根，CLI 与它对齐。
        if let Some(c) = &custom {
            return c.clone();
        }
    }
    legacy
}

fn read_json_file(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

/// 按客户端 `library_dir()` 的优先级定位库目录，返回 (路径, 命中的层级）。
/// CLI 的 `--library` 是最高优先的显式覆盖（客户端没有这一级）。
/// 与客户端的差别只在最后：标准目录为空时客户端会跑旧库发现/搬迁，
/// CLI 不搬动任何库（DESIGN §2.3 的声明差别）。
pub fn resolve_library(explicit: &Option<String>) -> (PathBuf, &'static str) {
    if let Some(d) = explicit {
        if !d.trim().is_empty() {
            return (PathBuf::from(d), "--library 显式指定");
        }
    }
    let home = qimu_home();
    let boot = read_json_file(&home.join("bootstrap.json"));
    if let Some(d) = boot
        .get("data_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (PathBuf::from(d), "bootstrap.json 的 data_dir");
    }
    let settings = read_json_file(&home.join("client-settings.json"));
    if let Some(d) = settings
        .get("library_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (
            PathBuf::from(d),
            "client-settings.json 的 library_dir（旧版设置）",
        );
    }
    for var in ["QIMU_CLIENT_DATA_DIR", "QIMU_DATA_DIR"] {
        if let Ok(d) = std::env::var(var) {
            if !d.trim().is_empty() {
                return (PathBuf::from(d), "环境变量");
            }
        }
    }
    (home.join("library"), "标准目录（数据根下 library）")
}

// ---------------- 咨询锁（与客户端 LocalStore::open 同协议） ----------------

fn read_lock_pid(lock_path: &Path) -> Option<u32> {
    std::fs::read_to_string(lock_path)
        .ok()?
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

/// 持有者是否存活——与客户端实现同口径：查不动时保守按存活处理，
/// 锁宁可留给人工删，绝不抢活进程的锁。
#[cfg(target_os = "windows")]
fn pid_alive(pid: u32) -> bool {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args([
        "/C",
        "tasklist",
        "/FI",
        &format!("PID eq {pid}"),
        "/FO",
        "CSV",
        "/NH",
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            text.lines().any(|l| l.contains(&format!(",\"{pid}\",")))
        }
        Err(_) => true,
    }
}

#[cfg(not(target_os = "windows"))]
fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(true)
}

/// 持有期间 Drop 释放（删锁文件）——CLI 正常/出错退出都不留锁。
struct LockGuard {
    path: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn acquire_lock(root: &Path) -> Result<LockGuard, String> {
    let lock_path = root.join("qimu-local.lock");
    let mut attempts = 0;
    loop {
        attempts += 1;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                use std::io::Write;
                let started = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let _ = writeln!(f, "{}\n{started}", std::process::id());
                return Ok(LockGuard { path: lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let holder = read_lock_pid(&lock_path);
                let stale =
                    matches!(holder, Some(pid) if pid == std::process::id() || !pid_alive(pid));
                if stale {
                    if attempts < 3 {
                        let _ = std::fs::remove_file(&lock_path);
                        continue;
                    }
                    return Err(format!(
                        "本地库锁文件残留（持有者已不在运行），但重试后仍未能取得锁（锁文件 {}）；请删除该锁文件后重试",
                        lock_path.display()
                    ));
                }
                return Err(match holder {
                    Some(pid) => format!(
                        "本地库已被另一个启幕进程占用（持有者 PID {pid} 仍在运行；锁文件 {}）；若该进程已不在运行，删除该锁文件后重试",
                        lock_path.display()
                    ),
                    None => format!(
                        "本地库已被另一个启幕进程占用（锁文件 {}，持有者信息不可读）；若确认没有其他启幕在运行，删除该锁文件后重试",
                        lock_path.display()
                    ),
                });
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

// ---------------- 打开库（与 LocalStore::open 相同准备序列） ----------------

pub struct LibCtx {
    pub store: Store,
    pub owner: UserRec,
    pub default_group_id: String,
    pub root: PathBuf,
    pub resolved_via: &'static str,
    /// 打开前库文件不存在（本次新建）——盘点口径用。
    pub fresh: bool,
    _lock: LockGuard,
}

impl LibCtx {
    pub fn open(explicit: &Option<String>) -> Result<LibCtx, String> {
        let (root, via) = resolve_library(explicit);
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let fresh = !root.join("qimu.db").is_file();
        let lock = acquire_lock(&root)?;
        let opened = (|| -> Result<(Store, UserRec, String), String> {
            let store = Store::open(&root)?;
            if store.user_count()? == 0 {
                // 与客户端一致的首启准备：随机口令种子（从不展示、
                // 不走任何登录流程）+ 种子所有者 + 默认组与授权。
                store.ensure_seed(&qimu_core::auth::new_token())?;
            }
            let owner = store.seed_owner()?;
            let groups = store.list_groups()?;
            let default_group = match groups.iter().find(|g| g.name == "本机") {
                Some(g) => g.clone(),
                None => store.create_group("本机")?,
            };
            let grants = store.list_grants()?;
            for cap in ["view", "use", "publish", "manage"] {
                let has = grants.iter().any(|g| {
                    g.group_id == default_group.id
                        && g.subject_type == "user"
                        && g.subject_id == owner.id
                        && g.capability == cap
                });
                if !has {
                    store.add_grant(&default_group.id, "user", &owner.id, cap)?;
                }
            }
            Ok((store, owner, default_group.id))
        })();
        match opened {
            Ok((store, owner, gid)) => Ok(LibCtx {
                store,
                owner,
                default_group_id: gid,
                root,
                resolved_via: via,
                fresh,
                _lock: lock,
            }),
            Err(e) => Err(e),
        }
    }

    /// 写操作的署名：库内种子所有者的显示名（与客户端一致）。
    fn author(&self) -> &str {
        &self.owner.display_name
    }

    /// 组参数缺省时落默认组「本机」（客户端 App 恒传当前组，本地
    /// 语境即此组）。
    fn group_or_default<'a>(&'a self, group: &'a Option<String>) -> &'a str {
        group.as_deref().unwrap_or(&self.default_group_id)
    }
}

// ---------------- 命令面 ----------------

#[derive(Subcommand)]
pub enum LibCommand {
    /// 库信息与盘点：解析路径/来源、各域计数、库体积。
    Info,
    /// 全库备份到目标目录（core backup_to）。
    Backup {
        #[arg(long)]
        to: String,
    },
    /// 库内组装导出台账。
    Exports {
        #[arg(long)]
        index: Option<String>,
    },
    /// 全文搜索（内容块 × 版本命中）。
    Search { query: String },
    /// 内容块（组织侧见 `qimu units …`）。
    Units {
        #[command(subcommand)]
        cmd: UnitsCmd,
    },
    /// 版本与发布治理。
    Versions {
        #[command(subcommand)]
        cmd: VersionsCmd,
    },
    /// 页面实体与指纹去重。
    Pages {
        #[command(subcommand)]
        cmd: PagesCmd,
    },
    /// 文件夹。
    Folders {
        #[command(subcommand)]
        cmd: FoldersCmd,
    },
    /// 索引（组织侧见 `qimu index …`）。
    Indexes {
        #[command(subcommand)]
        cmd: IndexesCmd,
    },
    /// 回收站。
    Trash {
        #[command(subcommand)]
        cmd: TrashCmd,
    },
    /// 本地演示厅（本机演示）。
    Showroom {
        #[command(subcommand)]
        cmd: ShowroomCmd,
    },
    /// 组装导出 PPTX（产物即文件分享包）。
    Export {
        #[command(subcommand)]
        cmd: ExportCmd,
    },
    /// 渲染：缩略图 / PDF（进程内 DeckCraft 链，qimu-render）。
    Render {
        #[command(subcommand)]
        cmd: RenderCmd,
    },
    /// 产品。
    Products {
        #[command(subcommand)]
        cmd: ProductsCmd,
    },
    /// 附件（本地库）。
    Attachments {
        #[command(subcommand)]
        cmd: AttachmentsCmd,
    },
    /// 本地消息（消息中心本地副本）。
    Messages {
        #[command(subcommand)]
        cmd: MessagesCmd,
    },
    /// 导入一个 PPTX 到本地库（分块→落库→建索引）。
    /// --propose 用本地提块建议分块；--blocks 给 JSON 数组
    /// [{name, pages:[0起], form, lang}]；缺省按节/逐页口径由 core 定。
    /// --lazy 走懒导入（先打开、CLI 内逐页排空分割）。
    Import {
        path: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
        #[arg(long)]
        propose: bool,
        #[arg(long)]
        lazy: bool,
        /// 懒导入遇整稿重复时放行（缺省停在 dup_hold 待裁决，退出码 2）。
        #[arg(long)]
        dup_proceed: bool,
    },
    /// 本地提块建议（core propose，不开库、不联网）。
    ImportPropose { path: String },
    /// 两段式导入·第一步：打开（每页落一页内容块，输出 opened 状态）。
    ImportOpen {
        path: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
    },
    /// 两段式导入·第二步：分组（--opened 为 import-open 的 JSON 输出文件）。
    ImportGroup {
        #[arg(long)]
        opened: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
    },
    /// 待分割导入队列（懒导入的持久状态）。
    Pending {
        #[command(subcommand)]
        cmd: PendingCmd,
    },
}

#[derive(Subcommand)]
pub enum UnitsCmd {
    List,
    Get {
        id: String,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        /// 把内容块移回根（无文件夹）。
        #[arg(long)]
        to_root: bool,
        #[arg(long)]
        maintainer: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    /// 批量移动/排序：--ids 逗号分隔，--before 指定插入锚点。
    Move {
        #[arg(long)]
        ids: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        before: Option<String>,
    },
    /// 删除内容块（进回收站，等价 trash add --kind unit）。
    Trash {
        id: String,
    },
    /// 列出一个内容块的语言挂载（各形态版本 × 语言的同步态）。
    LangMounts {
        #[arg(long)]
        unit: String,
    },
    /// 写一条语言挂载：--state synced|stale|missing。
    SetLangMount {
        #[arg(long)]
        unit: String,
        #[arg(long)]
        version: String,
        #[arg(long)]
        lang: String,
        #[arg(long)]
        state: String,
    },
    /// 查一个内容块某形态当前选用的版本（use-sel 标记）。
    UseSel {
        #[arg(long)]
        unit: String,
        #[arg(long)]
        rendition: String,
    },
    /// 写选用版本：--version 缺省即清除标记。
    SetUseSel {
        #[arg(long)]
        unit: String,
        #[arg(long)]
        rendition: String,
        #[arg(long)]
        version: Option<String>,
    },
    /// 列出一个内容块的页面绑定。
    Bindings {
        #[arg(long)]
        unit: String,
    },
    /// 加一条页面绑定（--kind 缺省 link；missing + --to-slot -1
    /// 为「标缺译」行，见 core add_page_binding）。
    Bind {
        #[arg(long)]
        unit: String,
        #[arg(long)]
        from_version: String,
        #[arg(long)]
        from_slot: i64,
        #[arg(long)]
        to_version: String,
        #[arg(long)]
        to_slot: i64,
        #[arg(long)]
        kind: Option<String>,
    },
    /// 删一条页面绑定（按绑定行 id）。
    Unbind {
        #[arg(long)]
        unit: String,
        #[arg(long)]
        binding: String,
    },
    /// 单页并入：把单页源内容块并入目标内容块的草稿（源块
    /// 随即溶解、不进回收站；被演示钉住的源块会被 core 拒绝）。
    /// 破坏性，需 --yes。
    MergePageInto {
        #[arg(long)]
        target: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum VersionsCmd {
    /// 列出一个内容块全部形态的版本行。
    List {
        #[arg(long)]
        unit: String,
    },
    Get {
        id: String,
    },
    /// 下载版本片段 PPTX。
    Fragment {
        id: String,
        #[arg(short, long)]
        out: String,
    },
    /// 查看逐页讲稿。
    Scripts {
        id: String,
    },
    /// 从 JSON 文件（字符串数组）替换讲稿，不升版。
    SetScripts {
        id: String,
        #[arg(long)]
        file: String,
    },
    /// 发布草稿（status=draft）为正式版本。
    PublishDraft {
        id: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        bump: Option<String>,
    },
    /// 发布未定号 working 草稿（原地定号）。
    PublishWorking {
        id: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        bump: Option<String>,
    },
    /// 定号插入：把 working 草稿定号到基准版本之后（级联移号留台账）。
    InsertAt {
        id: String,
        #[arg(long)]
        base: String,
    },
    Recall {
        id: String,
    },
    Reject {
        id: String,
        #[arg(long)]
        reason: String,
    },
    Restore {
        id: String,
    },
    Renumber {
        id: String,
        #[arg(long)]
        semver: String,
    },
    /// 硬删版本行（不走回收站）。破坏性，需 --yes。
    Delete {
        id: String,
        #[arg(long)]
        yes: bool,
    },
    /// 列出一个形态的版本行显示顺序（line_pos 序，草稿除外）。
    LineOrder {
        #[arg(long)]
        rendition: String,
    },
    /// 写整条版本线顺序：--order 为逗号分隔的版本 id 全集，
    /// 必须与当前行集合完全一致（core 拒绝半吊子顺序）。
    /// --renumber 同时按显示序重排 semver 号池（#101 已发布
    /// 版本拖拽口径）；缺省只写 line_pos，不改号。
    SetLineOrder {
        #[arg(long)]
        rendition: String,
        #[arg(long)]
        order: String,
        #[arg(long)]
        renumber: bool,
    },
    /// 调整一版的页序：--order 为逗号分隔的页 id 全集。
    /// 定版（normal）自动先开 working 草稿再调序；只有草稿
    /// 与 working 可直接调序。
    ReorderPages {
        #[arg(long)]
        version: String,
        #[arg(long)]
        order: String,
    },
}

#[derive(Subcommand)]
pub enum PagesCmd {
    Get {
        id: String,
    },
    Variants {
        id: String,
    },
    /// 疑似重复页对（指纹去重的提示信号）。
    Suspected,
    MergePreview {
        a: String,
        b: String,
    },
    /// 页面合并：全部引用改指 winner，loser 留作 winner 的一个变体。
    /// 破坏性，需 --yes。
    Merge {
        #[arg(long)]
        winner: String,
        #[arg(long)]
        loser: String,
        #[arg(long)]
        yes: bool,
    },
    /// 撤销页面合并（按 loser 页 id）。
    Unmerge {
        #[arg(long)]
        loser: String,
    },
}

#[derive(Subcommand)]
pub enum FoldersCmd {
    List {
        #[arg(long)]
        scope: Option<String>,
    },
    Add {
        #[arg(long)]
        name: String,
        #[arg(long)]
        parent: Option<String>,
        /// 根文件夹的侧栏树（有父时以父的树为准）：content/index/
        /// library/inbox/showroom 之一，缺省 showroom（与本地 handler 同口径）。
        #[arg(long)]
        scope: Option<String>,
    },
    Rename {
        id: String,
        #[arg(long)]
        name: String,
    },
    Note {
        id: String,
        #[arg(long)]
        note: String,
    },
    Move {
        id: String,
        #[arg(long)]
        parent: Option<String>,
        #[arg(long)]
        before: Option<String>,
    },
    Color {
        id: String,
        #[arg(long)]
        color: Option<String>,
    },
    /// 指定文件夹的主索引（不给 --index 即清除）。
    SetMain {
        id: String,
        #[arg(long)]
        index: Option<String>,
    },
    /// 删除文件夹：--mode lift（内容上提，缺省）| trash（子树进回收站）。
    Delete {
        id: String,
        #[arg(long)]
        mode: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum IndexesCmd {
    List,
    Get {
        id: String,
        #[arg(long)]
        branch: Option<String>,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        scope: Option<String>,
        /// 逗号分隔的 unit_id:rendition_id 对（跟随最新口径）。
        #[arg(long)]
        entries: Option<String>,
        /// 完整条目 JSON 数组（IndexEntry 形状，优先于 --entries）。
        #[arg(long)]
        entries_json: Option<String>,
    },
    Commit {
        id: String,
        #[arg(long)]
        message: String,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long)]
        entries_json: String,
    },
    Commits {
        id: String,
        #[arg(long)]
        branch: Option<String>,
    },
    Branch {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        from: Option<String>,
    },
    Tag {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        branch: Option<String>,
    },
    Graph {
        id: String,
    },
    Rename {
        id: String,
        #[arg(long)]
        name: String,
    },
    Note {
        id: String,
        #[arg(long)]
        note: String,
    },
    Folder {
        id: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        to_root: bool,
    },
    Lifecycle {
        id: String,
        #[arg(long)]
        state: String,
    },
    MergePreview {
        id: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        into: Option<String>,
    },
    /// 执行合并：--resolve key=ours|theirs 可重复；有未决冲突 core 拒绝。
    Merge {
        id: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        into: Option<String>,
        #[arg(long = "resolve")]
        resolve: Vec<String>,
    },
    /// 派生英文索引（条目各形态须有英文版）。
    English {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        branch: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum TrashCmd {
    List,
    /// 入回收站：--kind unit|index|version|showroom。
    Add {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        id: String,
    },
    Restore {
        row: String,
    },
    /// 彻底删除一条回收站记录。破坏性，需 --yes。
    Purge {
        row: String,
        #[arg(long)]
        yes: bool,
    },
    /// 清空回收站。破坏性，需 --yes。
    PurgeAll {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ShowroomCmd {
    List {
        #[arg(long)]
        state: Option<String>,
    },
    Get {
        id: String,
    },
    /// 提交到本地演示：钉住索引当前解析（重提同一索引即更新原行）。
    Submit {
        #[arg(long)]
        index: String,
    },
    Review {
        id: String,
        #[arg(long)]
        state: String,
        #[arg(long)]
        note: Option<String>,
    },
    SetState {
        id: String,
        #[arg(long)]
        state: String,
    },
}

#[derive(Subcommand)]
pub enum ExportCmd {
    /// 索引组装导出：解析分支头（或标签）提交的条目并组装成稿。
    Index {
        id: String,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        /// personal（缺省）| company（公司版，剔除个人占位）。
        #[arg(long)]
        kind: Option<String>,
        /// 把逐页讲稿写进备注页（跳转 DeckCraft 的导出必带）。
        #[arg(long)]
        notes: bool,
        #[arg(short, long)]
        out: String,
        /// pptx（缺省）| pdf（进程内 DeckCraft 导出，不记台账）。
        #[arg(long)]
        format: Option<String>,
        /// pdf 的版式：slides（缺省）| notes | handout。
        #[arg(long)]
        form: Option<String>,
        /// 只导出第 N 页（0 起，pdf 时有效）。
        #[arg(long)]
        page: Option<usize>,
        /// pdf 不写文字层（光栅逃生口：TextLoss 时的补救）。
        #[arg(long)]
        no_text_layer: bool,
    },
    /// 本地演示组装导出：按条目钉版口径组装。
    Showroom {
        id: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        notes: bool,
        #[arg(short, long)]
        out: String,
        /// pptx（缺省）| pdf（进程内 DeckCraft 导出，不记台账）。
        #[arg(long)]
        format: Option<String>,
        /// pdf 的版式：slides（缺省）| notes | handout。
        #[arg(long)]
        form: Option<String>,
        /// 只导出第 N 页（0 起，pdf 时有效）。
        #[arg(long)]
        page: Option<usize>,
        /// pdf 不写文字层（光栅逃生口：TextLoss 时的补救）。
        #[arg(long)]
        no_text_layer: bool,
    },
}

/// 渲染（进程内 DeckCraft 链，与客户端同一批入口，见 qimu-render）：
/// 缩略图写进库内与客户端同一布局的缓存（<root>/thumbs/deckcraft-v2/<key>/r1/），
/// PDF 由组装出的 PPTX 在进程内转出。
#[derive(Subcommand)]
pub enum RenderCmd {
    /// 给一个版本全部页渲染缩略图（页实体键优先，legacy 版
    /// 本退回整片段渲染；已缓存的页跳过）。
    ThumbsVersion {
        #[arg(long)]
        version: String,
    },
    /// 给一个页实体渲染缩略图（0.png，单页包或懒导入底稿）。
    ThumbsPage {
        #[arg(long)]
        page: String,
        /// 只有懒导入底稿时才用：把单页 PNG 写到这里（不进
        /// 实体缓存——与客户端「仅会话内返回」的口径一致）。
        #[arg(long)]
        out: Option<String>,
    },
    /// 直接渲染一个 PPTX 文件全部页到 --out 目录（0.png…，
    /// 同一 epoch 子目录布局；不碰库）。
    ThumbsFile {
        path: String,
        #[arg(short, long)]
        out: String,
    },
}

#[derive(Subcommand)]
pub enum ProductsCmd {
    List,
    Get {
        id: String,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        intro: Option<String>,
        #[arg(long)]
        folder: Option<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        intro: Option<String>,
        #[arg(long)]
        cover_ref: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        to_root: bool,
    },
    /// 删除产品行（服务器下发产品的本地行删除即删本地副本，
    /// 与本地 delete 路由一致）。破坏性，需 --yes。
    Delete {
        id: String,
        #[arg(long)]
        yes: bool,
    },
    /// 取消缓存：删掉服务器下发产品的本地副本。
    Uncache {
        id: String,
    },
    /// 缓存服务器下发的产品（R+L 桥接：main.rs 先从服务器
    /// GET /v1/products/{id} 拉快照，再调 land_product_snapshot
    /// 落库；直接经 local::run 走到此处说明桥接被绕过）。
    Cache {
        id: String,
    },
    Folders {
        #[command(subcommand)]
        cmd: ProductFoldersCmd,
    },
    Materials {
        #[command(subcommand)]
        cmd: ProductMaterialsCmd,
    },
}

#[derive(Subcommand)]
pub enum ProductFoldersCmd {
    List,
    Add {
        #[arg(long)]
        name: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
pub enum ProductMaterialsCmd {
    List {
        #[arg(long)]
        product: String,
    },
    /// --kind ppt（--ref-kind deck|index + --ref-id）| pdf（--path）| link（--url）。
    Add {
        #[arg(long)]
        product: String,
        #[arg(long)]
        kind: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        ref_kind: Option<String>,
        #[arg(long)]
        ref_id: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        url: Option<String>,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
pub enum AttachmentsCmd {
    List {
        #[arg(long)]
        parent: String,
    },
    Add {
        #[arg(long)]
        parent_type: String,
        #[arg(long)]
        parent: String,
        #[arg(long)]
        file: String,
    },
    Get {
        id: String,
        #[arg(short, long)]
        out: String,
    },
}

#[derive(Subcommand)]
pub enum MessagesCmd {
    List,
    /// 未读计数。
    Unread,
    Read {
        id: String,
    },
    Delete {
        id: String,
    },
    /// 清理：--mode all|kind|older（缺省 older，--days 缺省 7，与消息中心弹窗同口径）。
    Clear {
        #[arg(long)]
        mode: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        days: Option<i64>,
    },
    /// 把服务器通知（JSON 文件，NotificationRec 数组）并入本地消息。
    Merge {
        #[arg(long)]
        file: String,
    },
}

#[derive(Subcommand)]
pub enum PendingCmd {
    List,
    /// 分割一页（懒导入的单步）。
    Split {
        pending_id: String,
        index: usize,
    },
    /// 标记待分割记录失败（带失败步的原文）。
    Fail {
        pending_id: String,
        #[arg(long)]
        error: String,
    },
    /// 遗忘一条待分割记录（只删记录，不动已落的页包装块）。
    Forget {
        pending_id: String,
    },
    /// 整稿重复裁决：--proceed 放行续分，其余即丢弃该稿记录。
    DupDecision {
        pending_id: String,
        #[arg(long)]
        proceed: bool,
    },
}

// ---------------- 共享小工具 ----------------

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("读取 {path} 失败：{e}"))
}

/// 逗号分隔的 id 列表（重排类命令的 --order 口径）。
fn split_ids(s: &str) -> Vec<String> {
    s.split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// 导入用的文件名部分（core 的导入以文件名为题名来源）。
fn deck_filename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn parse_blocks(s: &Option<String>) -> Result<Option<Vec<ImportBlockSpec>>, String> {
    match s {
        Some(text) => {
            let v: Vec<ImportBlockSpec> = serde_json::from_str(text)
                .map_err(|e| format!("--blocks 不是合法的块数组 JSON：{e}"))?;
            Ok(Some(v))
        }
        None => Ok(None),
    }
}

/// 条目解析：--entries-json（完整 IndexEntry 数组）优先；
/// --entries 的 unit:rendition 对按本地 handler 同口径构造（跟随最新）。
fn parse_entries(
    pairs: &Option<String>,
    entries_json: &Option<String>,
) -> Result<Vec<IndexEntry>, String> {
    if let Some(text) = entries_json {
        return serde_json::from_str(text).map_err(|e| format!("条目 JSON 无效：{e}"));
    }
    let mut out = Vec::new();
    if let Some(p) = pairs {
        for pair in p.split(',').filter(|s| !s.trim().is_empty()) {
            let mut it = pair.splitn(2, ':');
            out.push(IndexEntry {
                unit_id: Id(it.next().unwrap_or("").trim().to_string()),
                rendition_id: Id(it.next().unwrap_or("").trim().to_string()),
                lang: String::new(),
                policy: EntryPolicy::FollowLatest,
                locked_semver: None,
                excerpt_slots: None,
            });
        }
    }
    Ok(out)
}

/// 回收站来源文案（与客户端 trash_origin 同口径：文件夹名，缺则类目名）。
fn trash_origin(store: &Store, folder_id: Option<&str>, fallback: &str) -> String {
    match folder_id {
        Some(fid) => store
            .list_folders()
            .ok()
            .and_then(|fs| fs.into_iter().find(|f| f.id == fid))
            .map(|f| f.name)
            .unwrap_or_else(|| fallback.to_string()),
        None => fallback.to_string(),
    }
}

/// 入回收站（与客户端本地 handler 的标题/来源组合逐字一致）。
fn trash_add_local(
    store: &Store,
    author: &str,
    kind: &str,
    object_id: &str,
) -> Result<Value, String> {
    let (title, origin) = match kind {
        "index" => {
            let idx = store
                .get_index(object_id)
                .map_err(|_| "对象不存在".to_string())?;
            (
                idx.name.clone(),
                trash_origin(store, idx.folder_id.as_deref(), "索引页"),
            )
        }
        "unit" => {
            let unit = store
                .get_unit(object_id)
                .map_err(|_| "对象不存在".to_string())?;
            (
                unit.name.clone(),
                trash_origin(store, unit.folder_id.as_deref(), "页面"),
            )
        }
        "version" => {
            let ver = store
                .get_version(object_id)
                .map_err(|_| "对象不存在".to_string())?;
            let rend = store
                .get_rendition(&ver.rendition_id)
                .map_err(|_| "对象不存在".to_string())?;
            let unit = store
                .get_unit(&rend.unit_id)
                .map_err(|_| "对象不存在".to_string())?;
            (
                format!("{} · v{}", unit.name, ver.semver),
                trash_origin(store, unit.folder_id.as_deref(), "页面"),
            )
        }
        "showroom" => {
            let item = match store.get_showroom(object_id)? {
                Some(it) => it,
                None => return Err("对象不存在".to_string()),
            };
            (item.title.clone(), "演示厅".to_string())
        }
        _ => return Err(format!("unknown trash kind: {kind}")),
    };
    let rec = store.trash_add(kind, object_id, &title, &origin, author)?;
    Ok(val(&rec))
}

/// 组装一篇稿（与客户端 build_deck_local 相同的 core 调用序列：
/// 逐条目解析版本 → 逐页包 → 组装 → 讲稿回写 → 个性化替换与拦截 →
/// 嵌清单）。个性化缺值时与客户端一样拦截导出。
fn build_deck(
    store: &Store,
    exporter: &UserRec,
    entries: &[IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    use qimu_core::pptx::Package;
    let mut pkgs: Vec<Package> = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut binding_scripts: Vec<Vec<String>> = Vec::new();
    for e in entries {
        let version = store
            .resolve_entry_version(e)?
            .ok_or_else(|| "有条目无法解析到版本（内容块尚无已发布版本）".to_string())?;
        let singles = store.version_page_packages(&version)?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..singles.len()).collect(),
        };
        let mut fps = Vec::new();
        let mut scripts = Vec::new();
        for i in &chosen {
            if let Some(p) = version.pages.get(*i) {
                fps.push(p.fp.clone());
            }
            scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
            pkgs.push(singles[*i].clone());
        }
        binding_scripts.push(scripts);
        bindings.push(Binding {
            unit_id: e.unit_id.0.clone(),
            rendition_id: e.rendition_id.0.clone(),
            version_id: version.id.clone(),
            version_semver: version.semver.clone(),
            page_fps: fps,
        });
    }
    if pkgs.is_empty() {
        return Err("没有可导出的页面".into());
    }
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
    // Layout pruning (user ruling 2026-12-02): the same pruning
    // as the client's export exits — only the slide layouts the
    // exported slides actually use stay in the file.
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    {
        use qimu_core::personalize;
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in store.company_profile()? {
            let token = match k.as_str() {
                "phone" => "company_phone",
                "website" => "company_website",
                "address" => "company_address",
                "gongzhonghao" => "company_gongzhonghao",
                _ => continue,
            };
            if !v.is_empty() {
                values.insert(token.to_string(), v);
            }
        }
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else {
            values.insert("name".to_string(), exporter.display_name.clone());
            for (k, v) in store.profile(&exporter.id)? {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            &[]
        };
        let missing = personalize::substitute(&mut assembled, &values, scrub);
        if !missing.is_empty() {
            return Err(format!(
                "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                missing.join("、")
            ));
        }
    }
    let deck = assembled.to_bytes()?;
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        bindings,
    };
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest)?;
    Ok((deck, manifest, page_count))
}

/// 目录树总字节（盘点用；不存在记 0）。
fn dir_tree_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(m) = e.metadata() {
                    total += m.len();
                }
            }
        }
    }
    total
}

// ---------------- 分发 ----------------

pub fn run(cmd: LibCommand, library: &Option<String>, json_out: bool) -> Result<i32, String> {
    let out = Out { json: json_out };
    // 不开库的命令先行：本地提块只读文件。
    if let LibCommand::ImportPropose { path } = &cmd {
        let bytes = read_file(path)?;
        let pkg = qimu_core::pptx::Package::load(&bytes)?;
        let report = qimu_core::propose::propose_blocks(&pkg)?;
        let v = val(&report);
        let mut human = format!(
            "提块建议（{}，共 {} 页）",
            report.proposer, report.slide_count
        );
        for b in &report.blocks {
            human.push_str(&format!(
                "\n  {} · {} 页 · 置信 {:.2}",
                b.name,
                b.pages.len(),
                b.confidence
            ));
        }
        out.data(&v, human);
        return Ok(0);
    }
    let ctx = LibCtx::open(library)?;
    dispatch(&ctx, &out, cmd)
}

fn dispatch(ctx: &LibCtx, out: &Out, cmd: LibCommand) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        LibCommand::Info => {
            let units = store.list_units(None)?;
            let indexes = store.list_indexes(None)?;
            let mut version_count = 0usize;
            for u in &units {
                for r in store.list_renditions(&u.id)? {
                    version_count += store.list_versions(&r.id)?.len();
                }
            }
            let db_bytes = std::fs::metadata(ctx.root.join("qimu.db"))
                .map(|m| m.len())
                .unwrap_or(0);
            let v = json!({
                "library_dir": ctx.root.to_string_lossy(),
                "resolved_via": ctx.resolved_via,
                "owner": ctx.owner.display_name,
                "default_group_id": ctx.default_group_id,
                "counts": {
                    "units": units.len(),
                    "versions": version_count,
                    "indexes": indexes.len(),
                    "folders": store.list_folders()?.len(),
                    "products": store.list_products()?.len(),
                    "showroom": store.list_showroom(None)?.len(),
                    "trash": store.trash_list()?.len(),
                },
                "db_bytes": db_bytes,
                "tree_bytes": dir_tree_bytes(&ctx.root),
            });
            let c = &v["counts"];
            let human = format!(
                "库目录：{}（{}）\n所有者：{}\n计数：内容块 {} · 版本 {} · 索引 {} · 文件夹 {} · 产品 {} · 演示 {} · 回收站 {}\n体积：qimu.db {} 字节 · 全树 {} 字节{}",
                v["library_dir"].as_str().unwrap_or(""),
                ctx.resolved_via,
                ctx.owner.display_name,
                c["units"], c["versions"], c["indexes"], c["folders"],
                c["products"], c["showroom"], c["trash"],
                db_bytes,
                v["tree_bytes"],
                if ctx.fresh { "（本次新建）" } else { "" },
            );
            out.data(&v, human);
            Ok(0)
        }
        LibCommand::Backup { to } => {
            let n = store.backup_to(Path::new(&to))?;
            out.emit(
                &json!({ "ok": true, "to": to, "files": n }),
                format!("已备份 {n} 个文件到 {to}"),
            );
            Ok(0)
        }
        LibCommand::Exports { index } => {
            let rows = store.list_exports(index.as_deref())?;
            let v = json!({ "exports": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!(
                    "{} · 索引 {} · {} 页 · {}\n",
                    r.id, r.index_id, r.page_count, r.kind
                ));
            }
            out.data(&v, human.trim_end().to_string());
            Ok(0)
        }
        LibCommand::Search { query } => {
            let hits = store.search(&query, None)?;
            let rows: Vec<Value> = hits
                .iter()
                .map(|(u, v)| json!({ "unit": val(u), "version": val(v) }))
                .collect();
            let v = json!({ "hits": rows });
            let mut human = String::new();
            for (u, ver) in &hits {
                human.push_str(&format!("{} · {} · v{}\n", u.id, u.name, ver.semver));
            }
            out.data(&v, human.trim_end().to_string());
            Ok(0)
        }
        LibCommand::Units { cmd } => units_cmd(ctx, out, cmd),
        LibCommand::Versions { cmd } => versions_cmd(ctx, out, cmd),
        LibCommand::Pages { cmd } => pages_cmd(ctx, out, cmd),
        LibCommand::Folders { cmd } => folders_cmd(ctx, out, cmd),
        LibCommand::Indexes { cmd } => indexes_cmd(ctx, out, cmd),
        LibCommand::Trash { cmd } => trash_cmd(ctx, out, cmd),
        LibCommand::Showroom { cmd } => showroom_cmd(ctx, out, cmd),
        LibCommand::Export { cmd } => export_cmd(ctx, out, cmd),
        LibCommand::Render { cmd } => render_cmd(ctx, out, cmd),
        LibCommand::Products { cmd } => products_cmd(ctx, out, cmd),
        LibCommand::Attachments { cmd } => attachments_cmd(ctx, out, cmd),
        LibCommand::Messages { cmd } => messages_cmd(ctx, out, cmd),
        LibCommand::Import { .. }
        | LibCommand::ImportOpen { .. }
        | LibCommand::ImportGroup { .. } => import_cmd(ctx, out, cmd),
        LibCommand::Pending { cmd } => pending_cmd(ctx, out, cmd),
        LibCommand::ImportPropose { .. } => unreachable!(),
    }
}

fn units_cmd(ctx: &LibCtx, out: &Out, cmd: UnitsCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        UnitsCmd::List => {
            let rows = store.list_units(None)?;
            let v = json!({ "units": val(&rows) });
            let mut human = String::new();
            for u in &rows {
                human.push_str(&format!("{} · {}\n", u.id, u.name));
            }
            out.data(&v, human.trim_end().to_string());
        }
        UnitsCmd::Get { id } => {
            let unit = store.get_unit(&id)?;
            out.data(&val(&unit), format!("{} · {}", unit.id, unit.name));
        }
        UnitsCmd::Create {
            name,
            folder,
            group,
            lang,
            description,
        } => {
            let gid = ctx.group_or_default(&group).to_string();
            let unit = store.create_unit(
                &name,
                folder.as_deref(),
                &gid,
                ctx.author(),
                lang.as_deref().unwrap_or("zh"),
                description.as_deref().unwrap_or(""),
            )?;
            out.data(
                &val(&unit),
                format!("已建内容块 {} · {}", unit.id, unit.name),
            );
        }
        UnitsCmd::Update {
            id,
            name,
            folder,
            to_root,
            maintainer,
            description,
        } => {
            let folder_arg: Option<Option<&str>> = if to_root {
                Some(None)
            } else {
                folder.as_deref().map(Some)
            };
            let unit = store.update_unit(
                &id,
                name.as_deref(),
                folder_arg,
                maintainer.as_deref(),
                description.as_deref(),
            )?;
            out.data(&val(&unit), format!("已更新内容块 {}", unit.id));
        }
        UnitsCmd::Move {
            ids,
            folder,
            before,
        } => {
            let id_list: Vec<String> = ids
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            store.move_units(&id_list, folder.as_deref(), before.as_deref())?;
            out.ok("已移动");
        }
        UnitsCmd::Trash { id } => {
            let v = trash_add_local(store, ctx.author(), "unit", &id)?;
            out.data(&v, "已移入回收站".to_string());
        }
        UnitsCmd::LangMounts { unit } => {
            let rows = store.list_lang_mounts(&unit)?;
            let v = json!({ "mounts": val(&rows) });
            let mut human = String::new();
            for m in &rows {
                human.push_str(&format!("{} · {} · {}\n", m.version_id, m.lang, m.state));
            }
            out.data(&v, human.trim_end().to_string());
        }
        UnitsCmd::SetLangMount {
            unit,
            version,
            lang,
            state,
        } => {
            store.set_lang_mount(&unit, &version, &lang, &state)?;
            out.ok("语言挂载已写");
        }
        UnitsCmd::UseSel { unit, rendition } => {
            let sel = store.get_use_sel(&unit, &rendition)?;
            out.data(
                &json!({ "unit_id": unit, "rendition_id": rendition, "version_id": sel }),
                match &sel {
                    Some(v) => format!("选用版本：{v}"),
                    None => "未选用版本（跟随最新）".to_string(),
                },
            );
        }
        UnitsCmd::SetUseSel {
            unit,
            rendition,
            version,
        } => {
            store.set_use_sel(&unit, &rendition, version.as_deref())?;
            let msg = match &version {
                Some(v) => format!("已选用版本 {v}"),
                None => "已清除选用标记".to_string(),
            };
            out.ok(&msg);
        }
        UnitsCmd::Bindings { unit } => {
            let rows = store.list_page_bindings(&unit)?;
            let v = json!({ "bindings": val(&rows) });
            let mut human = String::new();
            for b in &rows {
                human.push_str(&format!(
                    "{} · {}#{} → {}#{} · {}\n",
                    b.id, b.from_version_id, b.from_slot, b.to_version_id, b.to_slot, b.kind
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        UnitsCmd::Bind {
            unit,
            from_version,
            from_slot,
            to_version,
            to_slot,
            kind,
        } => {
            let b = store.add_page_binding(
                &unit,
                &from_version,
                from_slot,
                &to_version,
                to_slot,
                kind.as_deref().unwrap_or("link"),
                ctx.author(),
            )?;
            out.data(&val(&b), format!("已绑定 {} · {}", b.id, b.kind));
        }
        UnitsCmd::Unbind { unit, binding } => {
            store.delete_page_binding(&unit, &binding)?;
            out.ok("绑定已删除");
        }
        UnitsCmd::MergePageInto {
            target,
            source,
            yes,
        } => {
            require_yes(yes, "单页并入（源内容块随即溶解）")?;
            let v = store.merge_unit_page_into(&target, &source, ctx.author())?;
            out.data(
                &val(&v),
                format!(
                    "已并入：源块 {} 已溶解，目标草稿 {} 现 {} 页",
                    source,
                    v.id,
                    v.pages.len()
                ),
            );
        }
    }
    Ok(0)
}

fn versions_cmd(ctx: &LibCtx, out: &Out, cmd: VersionsCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        VersionsCmd::List { unit } => {
            let mut rows: Vec<Value> = Vec::new();
            let mut human = String::new();
            for r in store.list_renditions(&unit)? {
                for v in store.list_versions(&r.id)? {
                    human.push_str(&format!(
                        "{} · v{} · {} · {} 页\n",
                        v.id,
                        v.semver,
                        v.status,
                        v.pages.len()
                    ));
                    rows.push(val(&v));
                }
            }
            out.data(&json!({ "versions": rows }), human.trim_end().to_string());
        }
        VersionsCmd::Get { id } => {
            let v = store.get_version(&id)?;
            out.data(&val(&v), format!("{} · v{} · {}", v.id, v.semver, v.status));
        }
        VersionsCmd::Fragment { id, out: dest } => {
            let ver = store.get_version(&id)?;
            let bytes = store.version_fragment_bytes(&ver)?;
            std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
            out.emit(
                &json!({ "ok": true, "file": dest, "bytes": bytes.len() }),
                format!("已写出 {} 字节到 {dest}", bytes.len()),
            );
        }
        VersionsCmd::Scripts { id } => {
            let ver = store.get_version(&id)?;
            let v = json!({ "scripts": ver.scripts });
            let mut human = String::new();
            for (i, s) in ver.scripts.iter().enumerate() {
                human.push_str(&format!("--- 第 {} 页 ---\n{s}\n", i + 1));
            }
            out.data(&v, human.trim_end().to_string());
        }
        VersionsCmd::SetScripts { id, file } => {
            let text = String::from_utf8(read_file(&file)?)
                .map_err(|e| format!("讲稿文件不是 UTF-8：{e}"))?;
            let scripts: Vec<String> =
                serde_json::from_str(&text).map_err(|e| format!("讲稿 JSON 无效：{e}"))?;
            store.set_version_scripts(&id, &scripts)?;
            out.ok("讲稿已更新（不升版）");
        }
        VersionsCmd::PublishDraft { id, note, bump } => {
            let note = note.as_deref().filter(|s| !s.is_empty());
            let v = store.publish_draft(&id, note, ctx.author(), bump.as_deref(), None)?;
            out.data(&val(&v), format!("已发布 {} · v{}", v.id, v.semver));
        }
        VersionsCmd::PublishWorking { id, note, bump } => {
            let v = store.publish_working_draft(
                &id,
                note.as_deref().unwrap_or(""),
                ctx.author(),
                bump.as_deref(),
                None,
            )?;
            out.data(&val(&v), format!("已发布 {} · v{}", v.id, v.semver));
        }
        VersionsCmd::InsertAt { id, base } => {
            let (v, shifts) = store.insert_working_at(&id, &base, ctx.author())?;
            let mut hv = val(&v);
            hv["shifts"] = val(&shifts);
            out.data(
                &hv,
                format!(
                    "已定号 {} · v{}（级联移号 {} 条）",
                    v.id,
                    v.semver,
                    shifts.len()
                ),
            );
        }
        VersionsCmd::Recall { id } => {
            store.get_version(&id)?;
            store.set_version_status(&id, "recalled")?;
            out.ok("已撤回");
        }
        VersionsCmd::Reject { id, reason } => {
            store.reject_version(&id, &reason, ctx.author())?;
            out.ok("已驳回");
        }
        VersionsCmd::Restore { id } => {
            store.restore_version(&id)?;
            out.ok("已恢复");
        }
        VersionsCmd::Renumber { id, semver } => {
            let sv = qimu_core::semver::SemVer::parse(&semver)?;
            store.renumber_version(&id, sv)?;
            let v = store.get_version(&id)?;
            out.data(&val(&v), format!("已改号为 v{}", v.semver));
        }
        VersionsCmd::Delete { id, yes } => {
            require_yes(yes, "硬删版本")?;
            store.delete_version(&id)?;
            out.ok("版本已硬删");
        }
        VersionsCmd::LineOrder { rendition } => {
            let rows = store.version_line_order(&rendition)?;
            let v = json!({ "versions": val(&rows) });
            let mut human = String::new();
            for ver in &rows {
                human.push_str(&format!("{} · v{} · {}\n", ver.id, ver.semver, ver.status));
            }
            out.data(&v, human.trim_end().to_string());
        }
        VersionsCmd::SetLineOrder {
            rendition,
            order,
            renumber,
        } => {
            let ids = split_ids(&order);
            if renumber {
                let plan = store.reorder_versions_recorded(&rendition, &ids, ctx.author())?;
                let mut human = String::new();
                for (id, from, to) in &plan {
                    human.push_str(&format!("{id} · v{from} → v{to}\n"));
                }
                out.data(
                    &json!({ "renumbered": plan.iter().map(|(id, f, t)| json!({ "id": id, "from": f.to_string(), "to": t.to_string() })).collect::<Vec<_>>() }),
                    if plan.is_empty() {
                        "顺序未变，无重编号".to_string()
                    } else {
                        format!("已重排并重编号 {} 条：\n{}", plan.len(), human.trim_end())
                    },
                );
            } else {
                store.set_version_line_order(&rendition, &ids)?;
                out.ok("版本线顺序已写");
            }
        }
        VersionsCmd::ReorderPages { version, order } => {
            let ids = split_ids(&order);
            let v = store.reorder_version_pages(&version, &ids, ctx.author())?;
            out.data(
                &val(&v),
                format!("已调序：版本 {} 现 {} 页", v.id, v.pages.len()),
            );
        }
    }
    Ok(0)
}

fn pages_cmd(ctx: &LibCtx, out: &Out, cmd: PagesCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        PagesCmd::Get { id } => match store.get_page(&id)? {
            Some(p) => out.data(&val(&p), format!("{} · {}", p.id, p.title)),
            None => return Err("页面不存在".into()),
        },
        PagesCmd::Variants { id } => {
            let rows = store.list_page_variants(&id)?;
            let v = json!({ "variants": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!("{} · {} · {}\n", r.id, r.title, r.fp));
            }
            out.data(&v, human.trim_end().to_string());
        }
        PagesCmd::Suspected => {
            let pairs = store.suspected_duplicate_pairs()?;
            let v = json!({ "pairs": val(&pairs) });
            let mut human = String::new();
            for p in &pairs {
                human.push_str(&format!(
                    "{} · {} ↔ {} · {}\n",
                    p.a.page_id, p.a.title, p.b.page_id, p.b.title
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        PagesCmd::MergePreview { a, b } => {
            let report = store.page_merge_preview(&a, &b)?;
            let v = val(&report);
            let human = format!(
                "a：{}（被引用 {} 处） · b：{}（被引用 {} 处） · 缺省胜者：{}",
                report.a.page.id,
                report.a.ref_count,
                report.b.page.id,
                report.b.ref_count,
                report.default_winner
            );
            out.data(&v, human);
        }
        PagesCmd::Merge { winner, loser, yes } => {
            require_yes(yes, "页面合并")?;
            let report = store.merge_pages(&winner, &loser, ctx.author())?;
            out.data(&val(&report), "页面已合并".to_string());
        }
        PagesCmd::Unmerge { loser } => {
            store.undo_page_merge(&loser)?;
            out.ok("已撤销合并");
        }
    }
    Ok(0)
}

fn folders_cmd(ctx: &LibCtx, out: &Out, cmd: FoldersCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        FoldersCmd::List { scope } => {
            let all = store.list_folders()?;
            let rows: Vec<_> = all
                .iter()
                .filter(|f| scope.as_deref().map_or(true, |s| f.scope == s))
                .collect();
            let v = json!({ "folders": val(&rows) });
            let mut human = String::new();
            for f in &rows {
                human.push_str(&format!("{} · {} · {}\n", f.id, f.name, f.scope));
            }
            out.data(&v, human.trim_end().to_string());
        }
        FoldersCmd::Add {
            name,
            parent,
            scope,
        } => {
            let rec = store.create_folder(
                &name,
                parent.as_deref(),
                scope.as_deref().unwrap_or("showroom"),
                None,
            )?;
            out.data(&val(&rec), format!("已建文件夹 {} · {}", rec.id, rec.name));
        }
        FoldersCmd::Rename { id, name } => {
            store.rename_folder(&id, &name)?;
            let rec = store
                .list_folders()?
                .into_iter()
                .find(|f| f.id == id)
                .ok_or("文件夹不存在".to_string())?;
            out.data(&val(&rec), format!("已改名 {}", rec.id));
        }
        FoldersCmd::Note { id, note } => {
            store.set_folder_note(&id, &note)?;
            let rec = store
                .list_folders()?
                .into_iter()
                .find(|f| f.id == id)
                .ok_or("文件夹不存在".to_string())?;
            out.data(&val(&rec), format!("已更新备注 {}", rec.id));
        }
        FoldersCmd::Move { id, parent, before } => {
            store.move_folder(&id, parent.as_deref(), before.as_deref())?;
            let rec = store
                .list_folders()?
                .into_iter()
                .find(|f| f.id == id)
                .ok_or("文件夹不存在".to_string())?;
            out.data(&val(&rec), format!("已移动 {}", rec.id));
        }
        FoldersCmd::Color { id, color } => {
            store.set_folder_color(&id, color.as_deref())?;
            let rec = store
                .list_folders()?
                .into_iter()
                .find(|f| f.id == id)
                .ok_or("文件夹不存在".to_string())?;
            out.data(&val(&rec), format!("已设颜色 {}", rec.id));
        }
        FoldersCmd::SetMain { id, index } => {
            store.set_folder_main_index(&id, index.as_deref())?;
            out.ok("主索引已更新");
        }
        FoldersCmd::Delete { id, mode } => {
            let m = match mode.as_deref() {
                Some("trash") => FolderDeleteMode::Trash,
                _ => FolderDeleteMode::Lift,
            };
            store.delete_folder(&id, m, ctx.author())?;
            out.ok("文件夹已删除");
        }
    }
    Ok(0)
}

fn indexes_cmd(ctx: &LibCtx, out: &Out, cmd: IndexesCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        IndexesCmd::List => {
            let rows = store.list_indexes(None)?;
            let v = json!({ "indexes": val(&rows) });
            let mut human = String::new();
            for i in &rows {
                human.push_str(&format!("{} · {} · {}\n", i.id, i.name, i.lifecycle));
            }
            out.data(&v, human.trim_end().to_string());
        }
        IndexesCmd::Get { id, branch } => {
            let idx = store.get_index(&id)?;
            let b = branch.as_deref().unwrap_or("main");
            let (entries, head) = match store.branch_head(&id, b)? {
                Some(h) => {
                    let c = store.get_commit(&h)?;
                    (c.entries, Some(h))
                }
                None => (Vec::new(), None),
            };
            let v = json!({
                "index": val(&idx),
                "branch": b,
                "head_commit_id": head,
                "entries": val(&entries),
            });
            out.data(
                &v,
                format!("{} · {}（{} · {} 条）", idx.id, idx.name, b, entries.len()),
            );
        }
        IndexesCmd::Create {
            name,
            folder,
            group,
            scope,
            entries,
            entries_json,
        } => {
            let gid = ctx.group_or_default(&group).to_string();
            let parsed = parse_entries(&entries, &entries_json)?;
            let idx = store.create_index_with_message(
                &name,
                folder.as_deref(),
                &gid,
                ctx.author(),
                scope.as_deref().unwrap_or("company"),
                "",
                parsed,
            )?;
            out.data(&val(&idx), format!("已建索引 {} · {}", idx.id, idx.name));
        }
        IndexesCmd::Commit {
            id,
            message,
            branch,
            entries_json,
        } => {
            let parsed: Vec<IndexEntry> =
                serde_json::from_str(&entries_json).map_err(|e| format!("条目 JSON 无效：{e}"))?;
            let c = store.create_commit(
                &id,
                branch.as_deref().unwrap_or("main"),
                ctx.author(),
                &message,
                parsed,
            )?;
            out.data(&val(&c), format!("已提交 {}", c.id));
        }
        IndexesCmd::Commits { id, branch } => {
            let rows = store.list_commits(&id, branch.as_deref().unwrap_or("main"))?;
            let v = json!({ "commits": val(&rows) });
            let mut human = String::new();
            for c in &rows {
                human.push_str(&format!("{} · {} · {}\n", c.id, c.branch, c.message));
            }
            out.data(&v, human.trim_end().to_string());
        }
        IndexesCmd::Branch { id, name, from } => {
            store.create_branch(&id, &name, from.as_deref().unwrap_or("main"), ctx.author())?;
            out.data(
                &json!({ "index_id": &id, "branch": &name }),
                format!("已建分支 {}", name),
            );
        }
        IndexesCmd::Tag { id, name, branch } => {
            let t = store.create_tag(&id, branch.as_deref().unwrap_or("main"), &name)?;
            out.data(&val(&t), format!("已建标签 {}", t.name));
        }
        IndexesCmd::Graph { id } => {
            let g = store.index_graph(&id)?;
            let v = json!({
                "branches": val(&g.branches),
                "commits": val(&g.commits),
                "tags": val(&g.tags),
            });
            out.data(
                &v,
                format!(
                    "分支 {} · 提交 {} · 标签 {}",
                    g.branches.len(),
                    g.commits.len(),
                    g.tags.len()
                ),
            );
        }
        IndexesCmd::Rename { id, name } => {
            store.rename_index(&id, &name)?;
            out.ok("已改名");
        }
        IndexesCmd::Note { id, note } => {
            store.set_index_note(&id, &note)?;
            out.ok("已更新备注");
        }
        IndexesCmd::Folder {
            id,
            folder,
            to_root,
        } => {
            let folder_id: Option<&str> = if to_root { None } else { folder.as_deref() };
            store.move_index_to_folder(&id, folder_id)?;
            out.ok("文件夹已更新");
        }
        IndexesCmd::Lifecycle { id, state } => {
            store.set_index_lifecycle(&id, &state)?;
            out.ok("状态已更新");
        }
        IndexesCmd::MergePreview { id, from, into } => {
            let rep = store.preview_merge(&id, &from, into.as_deref().unwrap_or("main"))?;
            let v = val(&rep);
            let human = format!(
                "干净合并：{} · 合并后条目 {} 条 · 冲突 {} 条",
                if rep.clean { "是" } else { "否" },
                rep.merged.len(),
                rep.conflicts.len()
            );
            out.data(&v, human);
        }
        IndexesCmd::Merge {
            id,
            from,
            into,
            resolve,
        } => {
            let mut resolutions = std::collections::HashMap::new();
            for r in &resolve {
                let (k, v) = r
                    .split_once('=')
                    .ok_or_else(|| format!("--resolve 需 key=ours|theirs，得到：{r}"))?;
                resolutions.insert(k.to_string(), v.to_string());
            }
            let c = store.execute_merge(
                &id,
                &from,
                into.as_deref().unwrap_or("main"),
                ctx.author(),
                &resolutions,
            )?;
            out.data(&val(&c), format!("已合并为提交 {}", c.id));
        }
        IndexesCmd::English { id, name, branch } => {
            let src = store.get_index(&id)?;
            let idx = store.derive_english_index(
                &ctx.owner,
                &src,
                branch.as_deref().unwrap_or("main"),
                &name,
            )?;
            out.data(
                &val(&idx),
                format!("已派生英文索引 {} · {}", idx.id, idx.name),
            );
        }
    }
    Ok(0)
}

fn trash_cmd(ctx: &LibCtx, out: &Out, cmd: TrashCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        TrashCmd::List => {
            let rows = store.trash_list()?;
            let v = json!({ "trash": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!(
                    "{} · {} · {} · {}\n",
                    r.id, r.kind, r.title, r.origin
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        TrashCmd::Add { kind, id } => {
            let v = trash_add_local(store, ctx.author(), &kind, &id)?;
            out.data(&v, "已移入回收站".to_string());
        }
        TrashCmd::Restore { row } => {
            store.trash_restore(&row)?;
            out.ok("已还原");
        }
        TrashCmd::Purge { row, yes } => {
            require_yes(yes, "彻底删除回收站记录")?;
            store.trash_purge(&row)?;
            out.ok("已彻底删除");
        }
        TrashCmd::PurgeAll { yes } => {
            require_yes(yes, "清空回收站")?;
            let rows = store.trash_list()?;
            let mut n = 0usize;
            for r in &rows {
                store.trash_purge(&r.id)?;
                n += 1;
            }
            out.emit(
                &json!({ "ok": true, "purged": n }),
                format!("已清空回收站（{n} 条）"),
            );
        }
    }
    Ok(0)
}

fn showroom_cmd(ctx: &LibCtx, out: &Out, cmd: ShowroomCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        ShowroomCmd::List { state } => {
            let rows = store.list_showroom(state.as_deref())?;
            let v = json!({ "showroom": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!("{} · {} · {}\n", r.id, r.title, r.state));
            }
            out.data(&v, human.trim_end().to_string());
        }
        ShowroomCmd::Get { id } => {
            let item = store
                .get_showroom(&id)?
                .ok_or_else(|| "演示条目不存在".to_string())?;
            out.data(&val(&item), format!("{} · {}", item.id, item.title));
        }
        ShowroomCmd::Submit { index } => {
            // 与客户端提交到本地演示同一口径：钉住各条目当前解析；
            // 同一来源索引重提即更新原行（不建重复行）。
            let idx = store.get_index(&index)?;
            let head = store
                .branch_head(&index, "main")?
                .ok_or_else(|| "索引尚无提交，无法提交到演示".to_string())?;
            let commit = store.get_commit(&head)?;
            if commit.entries.is_empty() {
                return Err("索引没有条目，无法提交到演示".into());
            }
            let mut pins: Vec<String> = Vec::new();
            for e in &commit.entries {
                let v = store
                    .resolve_entry_version(e)?
                    .ok_or_else(|| "有条目暂无可用版本，无法提交到演示".to_string())?;
                pins.push(v.id.clone());
            }
            let existing = store
                .list_showroom(None)?
                .into_iter()
                .find(|it| it.source_index_id.as_deref() == Some(index.as_str()));
            let item = match existing {
                Some(rec) => {
                    store.update_showroom_commit(&rec.id, &idx.name, &head)?;
                    store.set_showroom_pins(&rec.id, &head, &pins)?;
                    store.get_showroom(&rec.id)?.unwrap_or(rec)
                }
                None => {
                    let rec = store.insert_showroom(
                        &idx.name,
                        "",
                        Some(index.as_str()),
                        Some(head.as_str()),
                        ctx.author(),
                        "live",
                        None,
                        qimu_core::store::SCOPE_ORG_PUBLIC,
                    )?;
                    store.set_showroom_pins(&rec.id, &head, &pins)?;
                    rec
                }
            };
            out.data(
                &val(&item),
                format!("已提交到本地演示 {} · {}", item.id, item.title),
            );
        }
        ShowroomCmd::Review { id, state, note } => {
            store.review_showroom(&id, &state, note.as_deref().unwrap_or(""), ctx.author())?;
            out.ok("审核状态已更新");
        }
        ShowroomCmd::SetState { id, state } => {
            store.set_showroom_state(&id, &state)?;
            out.ok("状态已更新");
        }
    }
    Ok(0)
}

fn export_cmd(ctx: &LibCtx, out: &Out, cmd: ExportCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        ExportCmd::Index {
            id,
            branch,
            tag,
            kind,
            notes,
            out: dest,
            format,
            form,
            page,
            no_text_layer,
        } => {
            let branch = branch.as_deref().unwrap_or("main");
            let (commit, source) = if let Some(tag_name) = &tag {
                let tags = store.list_tags(&id)?;
                let t = tags
                    .iter()
                    .find(|t| t.name == *tag_name && t.branch == branch)
                    .ok_or_else(|| format!("标签不存在：{tag_name}"))?;
                let c = store.get_commit(&t.commit_id)?;
                (
                    c.clone(),
                    SourceRef {
                        index_id: id.clone(),
                        branch: branch.to_string(),
                        commit_id: c.id.clone(),
                        tag: Some(tag_name.clone()),
                    },
                )
            } else {
                let head = store
                    .branch_head(&id, branch)?
                    .ok_or_else(|| "分支尚无提交".to_string())?;
                let c = store.get_commit(&head)?;
                (
                    c.clone(),
                    SourceRef {
                        index_id: id.clone(),
                        branch: branch.to_string(),
                        commit_id: c.id.clone(),
                        tag: None,
                    },
                )
            };
            let kind = kind.as_deref().unwrap_or("personal");
            let (deck, manifest, page_count) = build_deck(
                store,
                &ctx.owner,
                &commit.entries,
                Some(source),
                kind,
                notes,
            )?;
            finish_export_maybe_pdf(
                ctx,
                out,
                &id,
                &commit,
                kind,
                deck,
                manifest,
                page_count,
                &dest,
                format.as_deref(),
                form.as_deref(),
                page,
                no_text_layer,
            )
        }
        ExportCmd::Showroom {
            id,
            kind,
            notes,
            out: dest,
            format,
            form,
            page,
            no_text_layer,
        } => {
            let item = store
                .get_showroom(&id)?
                .ok_or_else(|| "演示条目不存在".to_string())?;
            let idx_id = item
                .source_index_id
                .clone()
                .ok_or_else(|| "该条目没有来源索引".to_string())?;
            let commit = match &item.commit_id {
                Some(cid) => store.get_commit(cid)?,
                None => {
                    let head = store
                        .branch_head(&idx_id, "main")?
                        .ok_or_else(|| "来源索引尚无提交".to_string())?;
                    store.get_commit(&head)?
                }
            };
            let entries = store.pinned_commit_entries(&item, &commit)?;
            let source = SourceRef {
                index_id: idx_id.clone(),
                branch: "main".to_string(),
                commit_id: commit.id.clone(),
                tag: None,
            };
            let kind = kind.as_deref().unwrap_or("personal");
            let (deck, manifest, page_count) =
                build_deck(store, &ctx.owner, &entries, Some(source), kind, notes)?;
            finish_export_maybe_pdf(
                ctx,
                out,
                &idx_id,
                &commit,
                kind,
                deck,
                manifest,
                page_count,
                &dest,
                format.as_deref(),
                form.as_deref(),
                page,
                no_text_layer,
            )
        }
    }
}

/// 导出收尾：--format pdf 时把组装出的 PPTX 在进程内转 PDF
/// 写出（与客户端导出 PDF 同口径：不记导出台账，文件本身
/// 就是产物）；缺省仍走 PPTX 的 finish_export。
#[allow(clippy::too_many_arguments)]
fn finish_export_maybe_pdf(
    ctx: &LibCtx,
    out: &Out,
    index_id: &str,
    commit: &qimu_core::store::CommitRec,
    kind: &str,
    deck: Vec<u8>,
    manifest: Manifest,
    page_count: i64,
    dest: &str,
    format: Option<&str>,
    form: Option<&str>,
    page: Option<usize>,
    no_text_layer: bool,
) -> Result<i32, String> {
    match format.unwrap_or("pptx") {
        "pdf" => {
            let form = form.unwrap_or("slides");
            if !matches!(form, "slides" | "notes" | "handout") {
                return Err("版式无效：slides | notes | handout".into());
            }
            let pdf = qimu_render::export_pdf(&deck, form, page, !no_text_layer).map_err(
                |e| match e {
                    qimu_render::PdfFail::TextLoss { count, sample } => format!(
                        "PDF 导出因缺字中止：{count} 处文字会丢失（如「{sample}」）；加 --no-text-layer 改走光栅导出"
                    ),
                    qimu_render::PdfFail::Other(e) => e,
                },
            )?;
            std::fs::write(dest, &pdf).map_err(|e| e.to_string())?;
            out.emit(
                &json!({
                    "ok": true, "file": dest, "bytes": pdf.len(),
                    "page_count": page_count, "format": "pdf", "form": form,
                }),
                format!("已导出 PDF {page_count} 页（{} 字节）到 {dest}", pdf.len()),
            );
            Ok(0)
        }
        "pptx" => finish_export(
            ctx, out, index_id, commit, kind, deck, manifest, page_count, dest,
        ),
        other => Err(format!("格式无效：{other}（pptx | pdf）")),
    }
}

/// 导出收尾（与客户端本地导出口径一致）：稿进库内容寻址存储、
/// 写一条导出台账、再落到 --out 的文件。
fn finish_export(
    ctx: &LibCtx,
    out: &Out,
    index_id: &str,
    commit: &qimu_core::store::CommitRec,
    kind: &str,
    deck: Vec<u8>,
    manifest: Manifest,
    page_count: i64,
    dest: &str,
) -> Result<i32, String> {
    let store = &ctx.store;
    let deck_hash = store.file_put(&deck)?;
    let rec = qimu_core::store::ExportRec {
        id: qimu_core::auth::new_id("exp"),
        index_id: index_id.to_string(),
        branch: commit.branch.clone(),
        commit_id: commit.id.clone(),
        tag: manifest.source.as_ref().and_then(|s| s.tag.clone()),
        user_id: ctx.owner.id.clone(),
        created_ms: qimu_core::auth::now_ms(),
        deck_hash: deck_hash.clone(),
        page_count,
        kind: kind.to_string(),
        deck_id: manifest.deck_id.clone(),
        manifest_json: serde_json::to_string(&manifest).unwrap_or_default(),
    };
    store.insert_export(&rec)?;
    std::fs::write(dest, &deck).map_err(|e| e.to_string())?;
    out.emit(
        &json!({
            "ok": true,
            "file": dest,
            "bytes": deck.len(),
            "page_count": page_count,
            "deck_id": manifest.deck_id,
            "export_id": rec.id,
        }),
        format!("已导出 {page_count} 页（{} 字节）到 {dest}", deck.len()),
    );
    Ok(0)
}

fn products_cmd(ctx: &LibCtx, out: &Out, cmd: ProductsCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        ProductsCmd::List => {
            let rows = store.list_products()?;
            let v = json!({ "products": val(&rows) });
            let mut human = String::new();
            for p in &rows {
                human.push_str(&format!("{} · {} · {}\n", p.id, p.name, p.origin));
            }
            out.data(&v, human.trim_end().to_string());
        }
        ProductsCmd::Get { id } => {
            let p = store
                .get_product(&id)
                .map_err(|_| "产品不存在".to_string())?;
            out.data(&val(&p), format!("{} · {}", p.id, p.name));
        }
        ProductsCmd::Create {
            name,
            intro,
            folder,
        } => {
            let p = store.create_product(
                &name,
                intro.as_deref().unwrap_or(""),
                "personal",
                &ctx.owner.id,
                folder.as_deref(),
            )?;
            out.data(&val(&p), format!("已建产品 {} · {}", p.id, p.name));
        }
        ProductsCmd::Update {
            id,
            name,
            intro,
            cover_ref,
            folder,
            to_root,
        } => {
            let folder_arg: Option<Option<&str>> = if to_root {
                Some(None)
            } else {
                folder.as_deref().map(Some)
            };
            let p = store.update_product(
                &id,
                name.as_deref(),
                intro.as_deref(),
                cover_ref.as_deref(),
                folder_arg,
            )?;
            out.data(&val(&p), format!("已更新产品 {}", p.id));
        }
        ProductsCmd::Delete { id, yes } => {
            require_yes(yes, "删除产品")?;
            store
                .get_product(&id)
                .map_err(|_| "产品不存在".to_string())?;
            store.delete_product(&id)?;
            out.ok("产品已删除");
        }
        /// 取消缓存：删掉服务器下发产品的本地副本（仅 admin
        /// 来源有副本；个人产品无副本可删）。与客户端本地
        /// uncache 路由同一口径。
        ProductsCmd::Uncache { id } => {
            let p = store
                .get_product(&id)
                .map_err(|_| "本地没有这份缓存".to_string())?;
            if p.origin != "admin" {
                return Err("个人产品没有缓存副本".into());
            }
            store.delete_product(&id)?;
            out.ok("已取消缓存（本地副本已删除）");
        }
        ProductsCmd::Cache { .. } => {
            return Err(
                "产品缓存需先从服务器拉取快照（qimu lib products cache 由主程序桥接 REST 拉取后落库）"
                    .into(),
            );
        }
        ProductsCmd::Folders { cmd } => match cmd {
            ProductFoldersCmd::List => {
                let rows = store.list_product_folders()?;
                let v = json!({ "folders": val(&rows) });
                let mut human = String::new();
                for f in &rows {
                    human.push_str(&format!("{} · {} · {}\n", f.id, f.name, f.origin));
                }
                out.data(&v, human.trim_end().to_string());
            }
            ProductFoldersCmd::Add { name } => {
                let f = store.create_product_folder(&name, &ctx.owner.id, "personal")?;
                out.data(&val(&f), format!("已建产品文件夹 {} · {}", f.id, f.name));
            }
            ProductFoldersCmd::Delete { id } => {
                store.delete_product_folder(&id)?;
                out.ok("产品文件夹已删除");
            }
        },
        ProductsCmd::Materials { cmd } => match cmd {
            ProductMaterialsCmd::List { product } => {
                let rows = store.list_product_materials(&product)?;
                let v = json!({ "materials": val(&rows) });
                let mut human = String::new();
                for m in &rows {
                    human.push_str(&format!("{} · {} · {}\n", m.id, m.kind, m.title));
                }
                out.data(&v, human.trim_end().to_string());
            }
            ProductMaterialsCmd::Add {
                product,
                kind,
                title,
                ref_kind,
                ref_id,
                path,
                url,
            } => {
                let title = title.unwrap_or_else(|| match kind.as_str() {
                    "pdf" => path
                        .as_deref()
                        .map(deck_filename)
                        .unwrap_or_else(|| "PDF".into()),
                    "link" => url.clone().unwrap_or_default(),
                    _ => "PPT".to_string(),
                });
                let m = store.add_product_material(
                    &product,
                    &kind,
                    &title,
                    ref_kind.as_deref().unwrap_or(""),
                    ref_id.as_deref().unwrap_or(""),
                    path.as_deref().unwrap_or(""),
                    url.as_deref().unwrap_or(""),
                )?;
                out.data(&val(&m), format!("已加材料 {} · {}", m.id, m.title));
            }
            ProductMaterialsCmd::Delete { id } => {
                store.delete_product_material(&id)?;
                out.ok("材料已删除");
            }
        },
    }
    Ok(0)
}

fn attachments_cmd(ctx: &LibCtx, out: &Out, cmd: AttachmentsCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        AttachmentsCmd::List { parent } => {
            let rows = store.list_attachments(&parent)?;
            let v = json!({ "attachments": val(&rows) });
            let mut human = String::new();
            for a in &rows {
                human.push_str(&format!("{} · {} · {} 字节\n", a.id, a.filename, a.size));
            }
            out.data(&v, human.trim_end().to_string());
        }
        AttachmentsCmd::Add {
            parent_type,
            parent,
            file,
        } => {
            let bytes = read_file(&file)?;
            let rec = store.insert_attachment(
                &parent_type,
                &parent,
                &deck_filename(&file),
                &bytes,
                ctx.author(),
            )?;
            out.data(
                &val(&rec),
                format!("已加附件 {} · {}", rec.id, rec.filename),
            );
        }
        AttachmentsCmd::Get { id, out: dest } => {
            let rec = store
                .get_attachment(&id)
                .map_err(|_| "附件不存在".to_string())?;
            let bytes = store.file_get(&rec.hash)?;
            std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
            out.emit(
                &json!({ "ok": true, "file": dest, "bytes": bytes.len() }),
                format!("已写出 {} 字节到 {dest}", bytes.len()),
            );
        }
    }
    Ok(0)
}

fn messages_cmd(ctx: &LibCtx, out: &Out, cmd: MessagesCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        MessagesCmd::List => {
            let rows = store.list_local_messages(&ctx.owner.id)?;
            let v = json!({ "messages": val(&rows) });
            let mut human = String::new();
            for m in &rows {
                human.push_str(&format!(
                    "{} · {} · {}{}\n",
                    m.id,
                    m.kind,
                    m.title,
                    if m.read != 0 { "" } else { "（未读）" }
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        MessagesCmd::Unread => {
            let n = store.count_local_unread(&ctx.owner.id)?;
            out.emit(&json!({ "unread": n }), format!("未读 {n} 条"));
        }
        MessagesCmd::Read { id } => {
            store.mark_local_message_read(&id)?;
            out.ok("已标已读");
        }
        MessagesCmd::Delete { id } => {
            store.delete_local_message(&id)?;
            out.ok("消息已删除（仅本地副本）");
        }
        MessagesCmd::Clear { mode, kind, days } => {
            let n = store.clear_local_messages(
                &ctx.owner.id,
                mode.as_deref().unwrap_or("older"),
                kind.as_deref().unwrap_or(""),
                days.unwrap_or(7),
            )?;
            out.emit(
                &json!({ "ok": true, "cleared": n }),
                format!("已清理 {n} 条"),
            );
        }
        MessagesCmd::Merge { file } => {
            let text = String::from_utf8(read_file(&file)?)
                .map_err(|e| format!("通知文件不是 UTF-8：{e}"))?;
            let recs: Vec<qimu_core::store::NotificationRec> =
                serde_json::from_str(&text).map_err(|e| format!("通知 JSON 无效：{e}"))?;
            let n = store.merge_server_notifications(&recs)?;
            out.emit(
                &json!({ "ok": true, "inserted": n }),
                format!("已并入 {n} 条新消息"),
            );
        }
    }
    Ok(0)
}

fn import_cmd(ctx: &LibCtx, out: &Out, cmd: LibCommand) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        LibCommand::Import {
            path,
            folder,
            group,
            blocks,
            propose,
            lazy,
            dup_proceed,
        } => {
            let bytes = read_file(&path)?;
            let filename = deck_filename(&path);
            let gid = ctx.group_or_default(&group).to_string();
            let blocks = if propose && blocks.is_none() {
                let pkg = qimu_core::pptx::Package::load(&bytes)?;
                let report = qimu_core::propose::propose_blocks(&pkg)?;
                Some(
                    report
                        .blocks
                        .iter()
                        .map(|b| ImportBlockSpec {
                            name: b.name.clone(),
                            pages: b.pages.clone(),
                            form: None,
                            lang: None,
                        })
                        .collect(),
                )
            } else {
                parse_blocks(&blocks)?
            };
            if lazy {
                return import_lazy(
                    ctx,
                    out,
                    &filename,
                    &bytes,
                    folder.as_deref(),
                    &gid,
                    blocks,
                    dup_proceed,
                );
            }
            let outcome = store.import_blocks(
                &filename,
                &bytes,
                folder.as_deref(),
                &gid,
                ctx.author(),
                blocks,
                None,
                None,
                false,
            )?;
            let v = val(&outcome);
            let human = format!(
                "已导入 {}：{} 页 → {} 个内容块{}",
                filename,
                outcome.slide_count,
                outcome.units.len(),
                match &outcome.index_id {
                    Some(i) => format!(" · 索引 {i}"),
                    None => String::new(),
                }
            );
            out.data(&v, human);
            Ok(0)
        }
        LibCommand::ImportOpen {
            path,
            folder,
            group,
            blocks,
        } => {
            let bytes = read_file(&path)?;
            let filename = deck_filename(&path);
            let gid = ctx.group_or_default(&group).to_string();
            let blocks = parse_blocks(&blocks)?;
            let opened = store.import_open(
                &filename,
                &bytes,
                folder.as_deref(),
                &gid,
                ctx.author(),
                blocks.as_deref(),
                None,
                false,
            )?;
            let v = val(&opened);
            out.data(
                &v,
                format!(
                    "已打开 {}：{} 页 · {} 节（用 import-group 续行分组）",
                    opened.stem,
                    opened.slide_count,
                    opened.sections.as_ref().map(|s| s.len()).unwrap_or(0)
                ),
            );
            Ok(0)
        }
        LibCommand::ImportGroup {
            opened,
            folder,
            group,
            blocks,
        } => {
            let text = String::from_utf8(read_file(&opened)?)
                .map_err(|e| format!("opened 文件不是 UTF-8：{e}"))?;
            let opened_rec: ImportOpened =
                serde_json::from_str(&text).map_err(|e| format!("opened JSON 无效：{e}"))?;
            let gid = ctx.group_or_default(&group).to_string();
            let blocks = parse_blocks(&blocks)?;
            let outcome =
                store.import_group(&opened_rec, folder.as_deref(), &gid, ctx.author(), blocks, None, None, false)?;
            let v = val(&outcome);
            out.data(&v, format!("分组完成：{} 个内容块", outcome.units.len()));
            Ok(0)
        }
        _ => unreachable!(),
    }
}

/// 懒导入：打开后在本进程内逐页排空分割（core 的状态机不变，
/// CLI 只做驱动）。整稿重复且未放行时停在 dup_hold，退出码 2。
fn import_lazy(
    ctx: &LibCtx,
    out: &Out,
    filename: &str,
    bytes: &[u8],
    folder: Option<&str>,
    group: &str,
    blocks: Option<Vec<ImportBlockSpec>>,
    dup_proceed: bool,
) -> Result<i32, String> {
    let store = &ctx.store;
    let opened = store.lazy_open(
        filename,
        bytes,
        folder,
        group,
        ctx.author(),
        blocks.as_deref(),
        None,
        None,
        false,
    )?;
    let pid = opened.pending_id.clone();
    if opened.duplicate.is_some() {
        if !dup_proceed {
            let v = json!({
                "state": "dup_hold",
                "pending_id": pid,
                "duplicate": val(&opened.duplicate),
            });
            out.data(
                &v,
                "整稿与已有索引页序完全一致，已停在待裁决（dup_hold）：加 --dup-proceed 放行，或用 pending dup-decision 处理".to_string(),
            );
            return Ok(2);
        }
        store.lazy_resolve_duplicate(&pid, true)?;
    }
    for page in &opened.pages {
        if page.split || page.gone {
            continue;
        }
        match store.lazy_split_page(&pid, page.index) {
            Ok(o) => {
                if o.done {
                    break;
                }
            }
            Err(e) => {
                let _ = store.lazy_fail(&pid, &e);
                return Err(format!("懒导入分割失败（已标记失败状态）：{e}"));
            }
        }
    }
    // 分割全部完成时 core 会删掉待分割行（get_pending_import 返回
    // None）——那就是完成态；行还在则报它的当前状态。
    match store.get_pending_import(&pid)? {
        Some(rec) => {
            let v = json!({ "pending": val(&rec) });
            out.data(
                &v,
                format!("懒导入结束：{}（状态 {}）", filename, rec.state),
            );
        }
        None => {
            out.emit(
                &json!({ "state": "done", "pending_id": pid }),
                format!("懒导入完成：{filename}"),
            );
        }
    }
    Ok(0)
}

fn pending_cmd(ctx: &LibCtx, out: &Out, cmd: PendingCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        PendingCmd::List => {
            let rows = store.list_pending_imports()?;
            let v = json!({ "pending": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!(
                    "{} · {} · {} 页 · {}\n",
                    r.id, r.filename, r.slide_count, r.state
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        PendingCmd::Split { pending_id, index } => {
            let o = store.lazy_split_page(&pending_id, index)?;
            out.data(&val(&o), format!("已分割（累计 {} 页）", o.split_count));
        }
        PendingCmd::Fail { pending_id, error } => {
            let st = store.lazy_fail(&pending_id, &error)?;
            out.data(&val(&st), "已标记失败".to_string());
        }
        PendingCmd::Forget { pending_id } => {
            store.delete_pending_import(&pending_id)?;
            out.ok("记录已遗忘");
        }
        PendingCmd::DupDecision {
            pending_id,
            proceed,
        } => {
            let st = store.lazy_resolve_duplicate(&pending_id, proceed)?;
            out.data(&val(&st), format!("裁决完成，状态 {}", st.state));
        }
    }
    Ok(0)
}

/// 链接领取的本地落点（`qimu link claim --import` 调用）：
/// 领取到的分享包按普通导入进本机库，分块走 core 缺省口径。
pub fn import_package(
    library: &Option<String>,
    json_out: bool,
    filename: &str,
    bytes: &[u8],
    folder: Option<String>,
) -> Result<i32, String> {
    let out = Out { json: json_out };
    let ctx = LibCtx::open(library)?;
    let gid = ctx.default_group_id.clone();
    let outcome =
        ctx.store
            .import_blocks(filename, bytes, folder.as_deref(), &gid, ctx.author(), None, None, None, false)?;
    let v = val(&outcome);
    out.data(
        &v,
        format!(
            "已导入 {}：{} 页 → {} 个内容块",
            filename,
            outcome.slide_count,
            outcome.units.len()
        ),
    );
    Ok(0)
}

// ---------------- 二期：渲染 ----------------

/// 与客户端 local_store::thumb_cache_dir 同一布局。
fn thumb_cache_dir(root: &Path, key: &str) -> PathBuf {
    root.join("thumbs").join("deckcraft-v2").join(key)
}

/// 一个页实体的缩略图落缓存（0.png）：单页包存在时渲染整包
/// （包只有一页）；只有懒导入底稿时按 --out 写单页 PNG（不进
/// 缓存——与客户端「仅会话内返回」同一口径），无 --out 则报错。
fn render_page_thumb(ctx: &LibCtx, page_id: &str, out: Option<&str>) -> Result<PathBuf, String> {
    let store = &ctx.store;
    let cache_dir = thumb_cache_dir(&ctx.root, page_id);
    let cached = qimu_render::epoch_dir(&cache_dir).join("0.png");
    if qimu_render::read_cached_png(&cached).is_some() {
        return Ok(cached);
    }
    let pkg = match store.get_page(page_id)? {
        Some(rec) => store.file_get(&rec.hash).ok(),
        None => None,
    };
    match pkg {
        Some(bytes) => {
            qimu_render::render_frag_thumbs(&bytes, &cache_dir)?;
            if qimu_render::read_cached_png(&cached).is_some() {
                Ok(cached)
            } else {
                Err("渲染未产出缩略图".to_string())
            }
        }
        None => {
            let (deck_hash, index) = store
                .lazy_backing_for_page(page_id)?
                .ok_or_else(|| "页无实体包也无懒导入底稿".to_string())?;
            let deck = store.file_get(&deck_hash)?;
            let png = qimu_render::render_deck_page(&deck, index)
                .ok_or_else(|| "懒导入底稿渲染失败".to_string())?;
            let dest = out.ok_or_else(|| {
                "该页尚未分割完成（只有懒导入底稿）：加 --out 把单页 PNG 写到指定文件，或先完成分割再渲染".to_string()
            })?;
            std::fs::write(dest, &png).map_err(|e| e.to_string())?;
            Ok(PathBuf::from(dest))
        }
    }
}

fn render_cmd(ctx: &LibCtx, out: &Out, cmd: RenderCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        RenderCmd::ThumbsVersion { version } => {
            let ver = store.get_version(&version)?;
            let mut rendered: Vec<String> = Vec::new();
            let mut skipped_lazy = 0usize;
            for (idx, info) in ver.pages.iter().enumerate() {
                if info.id.is_empty() {
                    // legacy：整片段渲染，缓存键为版本 id。
                    let cache_dir = thumb_cache_dir(&ctx.root, &version);
                    let frag = store.version_fragment_bytes(&ver)?;
                    match qimu_render::cached_thumb(&frag, &cache_dir, idx) {
                        Some(_) => rendered.push(
                            qimu_render::epoch_dir(&cache_dir)
                                .join(format!("{idx}.png"))
                                .to_string_lossy()
                                .into_owned(),
                        ),
                        None => skipped_lazy += 1,
                    }
                } else {
                    match render_page_thumb(ctx, &info.id, None) {
                        Ok(p) => rendered.push(p.to_string_lossy().into_owned()),
                        Err(e) if e.contains("只有懒导入底稿") => skipped_lazy += 1,
                        Err(e) => return Err(e),
                    }
                }
            }
            out.data(
                &json!({ "version": version, "pages": ver.pages.len(), "rendered": rendered, "skipped_lazy": skipped_lazy }),
                format!(
                    "版本 {}：{} 页，已渲染/已缓存 {}，跳过未分割 {}",
                    version,
                    ver.pages.len(),
                    rendered.len(),
                    skipped_lazy
                ),
            );
        }
        RenderCmd::ThumbsPage { page, out: dest } => {
            let p = render_page_thumb(ctx, &page, dest.as_deref())?;
            out.data(
                &json!({ "page": page, "file": p.to_string_lossy() }),
                format!("缩略图：{}", p.display()),
            );
        }
        RenderCmd::ThumbsFile { path, out: dest } => {
            let bytes = read_file(&path)?;
            let dir = PathBuf::from(&dest);
            qimu_render::render_frag_thumbs(&bytes, &dir)?;
            let epoch = qimu_render::epoch_dir(&dir);
            let mut files: Vec<String> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&epoch) {
                for e in rd.flatten() {
                    if e.path().extension().map(|x| x == "png").unwrap_or(false) {
                        files.push(e.path().to_string_lossy().into_owned());
                    }
                }
            }
            files.sort();
            out.data(
                &json!({ "file": path, "dir": epoch.to_string_lossy(), "pages": files.len(), "files": files }),
                format!("已渲染 {} 页到 {}", files.len(), epoch.display()),
            );
        }
    }
    Ok(0)
}

// ---------------- 二期：产品缓存桥接 ----------------

/// `lib products cache <id>` 的本地落点（main.rs 的 REST 拉取后
/// 调用）：把服务器下发的产品快照（detail["product"] +
/// detail["materials"]）按客户端 pd_cache_product 同一口径落库——
/// id 必须与请求一致且 origin 必须为 admin，否则拒绝。
pub fn land_product_snapshot(
    library: &Option<String>,
    json_out: bool,
    id: &str,
    product: &Value,
    materials: &Value,
) -> Result<i32, String> {
    let out = Out { json: json_out };
    let ctx = LibCtx::open(library)?;
    let p: qimu_core::store::ProductRec =
        serde_json::from_value(product.clone()).map_err(|e| format!("产品快照解析失败：{e}"))?;
    let ms: Vec<qimu_core::store::ProductMaterialRec> =
        serde_json::from_value(materials.clone()).map_err(|e| format!("产品材料解析失败：{e}"))?;
    if p.id != id {
        return Err("服务器返回的产品 id 与请求不一致".into());
    }
    if p.origin != "admin" {
        return Err("只有服务器下发的产品可以缓存到本地".into());
    }
    let landed = ctx.store.import_product_snapshot(&p, &ms)?;
    out.data(
        &val(&landed),
        format!(
            "已缓存产品 {} · {}（{} 个材料）",
            landed.id,
            landed.name,
            ms.len()
        ),
    );
    Ok(0)
}

// ---------------- 二期：投稿包构建 ----------------

/// 投稿包构建（`qimu submissions create` 调用）：与客户端
/// local_store::build_submission_package 同一 core 序列——
/// main 分支的发布标签（--tag 给标签名；缺省取最高语义版本
/// 的 main 标签）→ 提交 → 每条目按当前解析钉版（钉版在构建
/// 时点解析，一次构建一次提交，无预览漂移窗口；版本须与
/// 条目形态一致且 status 为 normal）。返回 (manifest, files)。
pub fn build_submission_package(
    library: &Option<String>,
    index_id: &str,
    tag_name: Option<&str>,
) -> Result<(Value, Value), String> {
    let ctx = LibCtx::open(library)?;
    let store = &ctx.store;
    let index = store.get_index(index_id)?;
    let mut tags: Vec<_> = store
        .list_tags(index_id)?
        .into_iter()
        .filter(|t| t.branch == "main")
        .collect();
    let tag = match tag_name {
        Some(name) => tags
            .iter()
            .find(|t| t.name == name)
            .cloned()
            .ok_or_else(|| format!("标签不存在：{name}"))?,
        None => {
            tags.sort_by(|a, b| {
                qimu_core::semver::SemVer::parse(&b.name)
                    .ok()
                    .cmp(&qimu_core::semver::SemVer::parse(&a.name).ok())
            });
            tags.into_iter()
                .next()
                .ok_or_else(|| "主分支尚无发布标签".to_string())?
        }
    };
    let commit = store.get_commit(&tag.commit_id)?;
    let mut units: Vec<qimu_core::store::SubmissionUnit> = Vec::new();
    let mut renditions: Vec<qimu_core::store::SubmissionRendition> = Vec::new();
    let mut versions: Vec<qimu_core::store::SubmissionVersion> = Vec::new();
    let mut entries: Vec<qimu_core::store::SubmissionEntry> = Vec::new();
    let mut files = serde_json::Map::new();
    for e in &commit.entries {
        let version = store
            .resolve_entry_version(e)?
            .ok_or_else(|| "有条目暂无可用版本，无法投稿".to_string())?;
        if version.rendition_id != e.rendition_id.0 {
            return Err("条目解析与发布版本不匹配".into());
        }
        if version.status != "normal" {
            return Err("投稿摘要中的内容块版本已失效，请重新发布后再提交".into());
        }
        if !units.iter().any(|u| u.id == e.unit_id.0) {
            let u = store.get_unit(&e.unit_id.0)?;
            units.push(qimu_core::store::SubmissionUnit {
                id: u.id.clone(),
                name: u.name.clone(),
                lead_lang: u.lead_lang.clone(),
                description: u.description.clone(),
                current_revision: u.current_revision,
                maintainer: u.maintainer.clone(),
            });
        }
        if !renditions.iter().any(|r| r.id == e.rendition_id.0) {
            let r = store.get_rendition(&e.rendition_id.0)?;
            renditions.push(qimu_core::store::SubmissionRendition {
                id: r.id.clone(),
                unit_id: r.unit_id.clone(),
                form: r.form.clone(),
                lang: r.lang.clone(),
            });
        }
        if !versions.iter().any(|v| v.id == version.id) {
            let bytes = store.version_fragment_bytes(&version)?;
            files.insert(
                version.fragment_hash.clone(),
                Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes)),
            );
            versions.push(qimu_core::store::SubmissionVersion {
                id: version.id.clone(),
                rendition_id: version.rendition_id.clone(),
                semver: version.semver.clone(),
                basis_revision: version.basis_revision,
                author: version.author.clone(),
                note: version.note.clone(),
                status: version.status.clone(),
                created_ms: version.created_ms,
                fragment_hash: version.fragment_hash.clone(),
                page_count: version.page_count,
                scripts: version.scripts.clone(),
            });
        }
        entries.push(qimu_core::store::SubmissionEntry {
            entry: e.clone(),
            version_id: version.id.clone(),
        });
    }
    let manifest = qimu_core::store::SubmissionManifest {
        format: 1,
        index_name: index.name.clone(),
        index_scope: index.scope.clone(),
        commit: qimu_core::store::SubmissionCommit {
            branch: "main".to_string(),
            message: commit.message.clone(),
            entries,
        },
        units,
        renditions,
        versions,
    };
    Ok((
        serde_json::to_value(&manifest).unwrap_or_default(),
        Value::Object(files),
    ))
}

// ---------------- 二期：本地迁移 ----------------

/// 迁移分片大小（设计 §4.5：4 MiB 原始字节）。
pub const MIG_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// 一个计划分片：(manifest, want) 双方从同一输入导出同一计划——
/// want 顺序的 blob、blob 内 4 MiB 切片、一个全局序号。
#[derive(Debug, Clone)]
pub struct MigChunkPlan {
    pub seq: u64,
    pub hash: String,
    pub offset: u64,
    pub len: usize,
    pub db: bool,
}

pub fn mig_chunks_of(size: u64) -> u64 {
    size.div_ceil(MIG_CHUNK_BYTES as u64)
}

/// 读包内一段字节（源端按计划切片用）。
pub fn mig_read_range(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

pub fn mig_stream_plan(manifest: &Value, want: &[String]) -> Vec<MigChunkPlan> {
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut plan = Vec::new();
    let mut seq = 0u64;
    for hash in want {
        let Some(b) = blobs
            .iter()
            .find(|b| b.get("hash").and_then(|v| v.as_str()).unwrap_or("") == hash)
        else {
            continue;
        };
        let size = b.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let db = b.get("db").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut offset = 0u64;
        while offset < size {
            let len = (size - offset).min(MIG_CHUNK_BYTES as u64) as usize;
            plan.push(MigChunkPlan {
                seq,
                hash: hash.clone(),
                offset,
                len,
                db,
            });
            seq += 1;
            offset += len as u64;
        }
    }
    plan
}

pub fn mig_blob_size(manifest: &Value, hash: &str) -> u64 {
    manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .and_then(|blobs| {
            blobs
                .iter()
                .find(|b| b.get("hash").and_then(|v| v.as_str()).unwrap_or("") == hash)
                .and_then(|b| b.get("size").and_then(|v| v.as_u64()))
        })
        .unwrap_or(0)
}

fn mig_normalize_server(server: &str) -> String {
    server.trim_end_matches('/').to_string()
}

/// 迁移链接（设计 §4.2）：host 是源机所连服务器的地址——接收
/// 方必须连同一台服务器（接收侧使用前校验）。
pub fn mig_link(server: &str, session_id: &str, secret: &str) -> String {
    let host = mig_normalize_server(server);
    let host = host
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    format!("qimu-migration://{host}/m/{session_id}#{secret}")
}

pub fn mig_parse_link(text: &str) -> Option<(String, String, String)> {
    let rest = text.trim().strip_prefix("qimu-migration://")?;
    let (host_path, secret) = rest.split_once('#')?;
    let (host, path) = host_path.split_once('/')?;
    let session_id = path.strip_prefix("m/")?;
    if host.is_empty() || session_id.is_empty() || secret.len() < 32 {
        return None;
    }
    Some((host.to_string(), session_id.to_string(), secret.to_string()))
}

fn mig_collect_bins(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                mig_collect_bins(&p, out);
            } else if p.extension().map(|e| e == "bin").unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

/// 迁移包构建（与客户端 mig_build_package 同一序列）：库快照
/// via core backup_to → 快照里源机的 sessions 行清掉 → 清单
/// （blob #0 为数据库快照，其余为内容寻址文件 blob；设置
/// 负载 inline，active_server 去掉、连接簿去口令）。返回
/// (manifest, package dir)；调用方在传输结束时删掉包目录。
pub fn build_migration_package(library: &Option<String>) -> Result<(Value, PathBuf), String> {
    let ctx = LibCtx::open(library)?;
    let pkg = qimu_home().join(format!("migration-pkg-{}", std::process::id()));
    if pkg.exists() {
        let _ = std::fs::remove_dir_all(&pkg);
    }
    std::fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    ctx.store.backup_to(&pkg)?;
    {
        let conn = rusqlite::Connection::open(pkg.join("qimu.db")).map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM sessions", [])
            .map_err(|e| e.to_string())?;
    }
    let mut blobs = Vec::new();
    let mut total: u64 = 0;
    let db_path = pkg.join("qimu.db");
    let db_size = std::fs::metadata(&db_path)
        .map_err(|e| e.to_string())?
        .len();
    let db_hash = qimu_core::store::sha256_file_hex(&db_path)?;
    blobs.push(json!({
        "hash": db_hash,
        "size": db_size,
        "chunks": mig_chunks_of(db_size),
        "db": true,
    }));
    total += db_size;
    let mut hashes: Vec<String> = Vec::new();
    let mut bin_paths = Vec::new();
    mig_collect_bins(&pkg.join("files"), &mut bin_paths);
    for p in bin_paths {
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            if stem.len() == 64 && stem.chars().all(|c| c.is_ascii_hexdigit()) {
                hashes.push(stem.to_string());
            }
        }
    }
    hashes.sort();
    hashes.dedup();
    for hash in &hashes {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        let size = std::fs::metadata(pkg.join("files").join(sub).join(format!("{hash}.bin")))
            .map(|m| m.len())
            .unwrap_or(0);
        blobs.push(json!({
            "hash": hash,
            "size": size,
            "chunks": mig_chunks_of(size),
        }));
        total += size;
    }
    let mut settings = read_json_file(&qimu_home().join("client-settings.json"));
    if let Some(obj) = settings.as_object_mut() {
        obj.remove("active_server");
    }
    let servers: Vec<Value> = read_json_file(&qimu_home().join("servers.json"))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|c| {
            json!({
                "name": c.get("name").cloned().unwrap_or(json!("")),
                "url": c.get("url").cloned().unwrap_or(json!("")),
                "username": c.get("username").cloned().unwrap_or(json!("")),
                "anon": c.get("anon").cloned().unwrap_or(json!(false)),
            })
        })
        .collect();
    let manifest = json!({
        "format": 1,
        "client_version": env!("CARGO_PKG_VERSION"),
        "created_ms": qimu_core::auth::now_ms(),
        "settings": {
            "client_settings": settings,
            "servers": servers,
        },
        "blobs": blobs,
        "total_bytes": total,
    });
    Ok((manifest, pkg))
}

/// 接收侧 want-diff（设计 §4.6）：数据库快照必走；本机已持有
/// 的同内容地址文件 blob 精确跳过。返回 (want, skipped)。
pub fn mig_want(ctx: &LibCtx, manifest: &Value) -> (Vec<String>, usize) {
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut want: Vec<String> = Vec::new();
    for b in &blobs {
        let hash = b
            .get("hash")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let is_db = b.get("db").and_then(|v| v.as_bool()).unwrap_or(false);
        if is_db || !ctx.store.file_path(&hash).exists() {
            want.push(hash);
        }
    }
    let skipped = blobs.len() - want.len();
    (want, skipped)
}

/// 接收侧暂存根：<library>/migration-incoming/（与客户端同一位置，
/// 下次客户端启动时由 mig_apply_staged_swap 执行交换）。
pub fn mig_stage_root(ctx: &LibCtx) -> PathBuf {
    ctx.root.join("migration-incoming")
}

/// 接收前备份本机现有库（设计 §6/D7：先备份再覆盖的唯一路径；
/// 备份失败即中止，现行库 untouched）。返回备份目录。
pub fn mig_backup_current(ctx: &LibCtx) -> Result<PathBuf, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup_dir = ctx
        .root
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| ctx.root.clone())
        .join("backups")
        .join(format!("migration-{ts}"));
    ctx.store.backup_to(&backup_dir)?;
    Ok(backup_dir)
}

/// 把一个收完的 blob 落位并做整 blob 摘要校验：数据库快照
/// → 暂存根的 qimu.db；文件 blob → 直接进 live 内容寻址库
/// （未引用即惰性，半途中止无害）。
pub fn mig_finish_blob(
    ctx: &LibCtx,
    stage_root: &Path,
    hash: &str,
    is_db: bool,
) -> Result<(), String> {
    let part = stage_root.join("blobs").join(format!("{hash}.part"));
    match qimu_core::store::sha256_file_hex(&part) {
        Ok(h) if h == hash => {}
        Ok(_) => {
            return Err(format!(
                "内容 {} 校验失败，迁移中止（现行库未受影响）",
                &hash[..8.min(hash.len())]
            ))
        }
        Err(e) => return Err(e),
    }
    if is_db {
        std::fs::rename(&part, stage_root.join("qimu.db"))
            .map_err(|e| format!("数据库快照就位失败：{e}"))?;
    } else {
        let fin = ctx.store.file_path(hash);
        if fin.exists() {
            let _ = std::fs::remove_file(&part);
        } else {
            if let Some(parent) = fin.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::rename(&part, &fin).map_err(|e| format!("内容落库失败：{e}"))?;
        }
    }
    Ok(())
}

/// 把清单里的设置负载暂存到暂存根旁（设计 §5/#3/#4）：客户
/// 端设置去掉本机不存在的 cache_dir；连接簿按 load_conns 的
/// 形状写、口令置空。READY 最后写——启动交换只信任件件
/// 齐全的暂存目录。
pub fn mig_stage_settings(ctx: &LibCtx, manifest: &Value) -> Result<(), String> {
    let stage_root = mig_stage_root(ctx);
    let settings = manifest.get("settings").cloned().unwrap_or(json!({}));
    let mut cs = settings
        .get("client_settings")
        .cloned()
        .unwrap_or(json!({}));
    if let Some(obj) = cs.as_object_mut() {
        let cache_dir_gone = obj
            .get("cache_dir")
            .and_then(|v| v.as_str())
            .map(|p| !Path::new(p).exists())
            .unwrap_or(false);
        if cache_dir_gone {
            obj.remove("cache_dir");
        }
    }
    let servers_out: Vec<Value> = settings
        .get("servers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    json!({
                        "name": c.get("name").cloned().unwrap_or(json!("")),
                        "url": c.get("url").cloned().unwrap_or(json!("")),
                        "username": c.get("username").cloned().unwrap_or(json!("")),
                        "token": Value::Null,
                        "anon": c.get("anon").cloned().unwrap_or(json!(false)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    std::fs::write(
        stage_root.join("client-settings.json"),
        serde_json::to_string_pretty(&cs).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        stage_root.join("servers.json"),
        serde_json::to_string_pretty(&Value::Array(servers_out)).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(stage_root.join("READY"), b"ok").map_err(|e| e.to_string())?;
    Ok(())
}

/// 本机待落地状态：暂存根是否含齐全的包（qimu.db + READY）。
/// CLI 只报告、不执行交换——交换在下次客户端启动时发生。
pub fn mig_local_status(library: &Option<String>) -> Result<Value, String> {
    let ctx = LibCtx::open(library)?;
    let stage = mig_stage_root(&ctx);
    let has_db = stage.join("qimu.db").exists();
    let ready = stage.join("READY").exists();
    let db_bytes = std::fs::metadata(stage.join("qimu.db"))
        .map(|m| m.len())
        .unwrap_or(0);
    let blobs = std::fs::read_dir(stage.join("blobs"))
        .map(|rd| rd.count())
        .unwrap_or(0);
    Ok(json!({
        "library_dir": ctx.root.to_string_lossy(),
        "staged": has_db,
        "ready": ready,
        "db_bytes": db_bytes,
        "blobs": blobs,
        "note": if ready {
            "待落地包已就绪：下次启动启幕客户端时执行交换（现行库先改名 qimu.db.pre-migration 保留）"
        } else if has_db {
            "暂存不完整（缺 READY），下次启动不会交换"
        } else {
            "无待落地包"
        },
    }))
}
