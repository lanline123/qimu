//! 本地面：`qimu lib …` —— 直开本机库（qimu-core `Store`），零网络。
//!
//! 与客户端进程内的 local_store 走同一条 core 路径：同一个 `Store`、
//! 同一套写语义（版本规则、回收站、导入编排都在 core 里），打开库时
//! 做与 `LocalStore::open` 同样的准备（种子所有者、默认组「本机」与
//! 其四项授权；实现机制有差异：客户端走 core 的 ensure_* 原子面，
//! 本面为查后建，见线 CL2 汇报）。实例登记与客户端同款（core
//! `proc::register_instance`）：打开时在库根 `qimu-instances/` 写
//! 一条 `<pid>-<started>.reg`，只作信息登记、从不拒绝打开，退出删
//! 自己的登记文件。旧的咨询锁 `qimu-local.lock` 已随线 I-6 退役：
//! 客户端自多开裁定（2026-12-02）起即只登记不加锁，CLI 此前仍
//! 强制独占锁属锁制漂移——同机开着客户端时 CLI 永远打不开库，
//! 正是本次统一要消除的；残留的旧锁文件本面不读、不删（仍在跑的
//! 旧进程以为自己持有它，其退出时自会删）。
//!
//! 命令面自线 I-6 起全量走 canonical 模型（模块/版本/页面/索引/
//! 导入）；旧 unit/version/index 命令面已摘除，处置清单见 I-6 汇报。
//!
//! 命令行按客户端的目录配置定位库，不执行待处理的搬迁。
//! 命令图与口径见 qimu-cli-full/DESIGN.md。

use base64::Engine as _;
use clap::Subcommand;
use qimu_core::import::ImportBlockSpec;
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::module_model::{
    ModuleIndexEntry, ModuleMergeRequest, VersionKind, VersionMergeRequest,
};
use qimu_core::semver::Increment;
use qimu_core::store::{FolderDeleteMode, Store, UserRec};
use qimu_core::store_media::ExportImageQuality;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The one `--image-quality` parser for every CLI door (local
/// and server faces): only original / 150 / 220 survive the
/// 2026-12-20 ruling; 96 and custom:<ppi> are refused with the
/// same human sentence the server answers, never mapped.
pub fn parse_image_quality_arg(raw: &str) -> Result<ExportImageQuality, String> {
    match raw {
        "original" => Ok(ExportImageQuality::Original),
        "150" => Ok(ExportImageQuality::Ppi150),
        "220" => Ok(ExportImageQuality::Ppi220),
        other => Err(format!(
            "图片品质只能选原始、150 或 220；「{}」已取消或不受支持，请改选后重试",
            other.chars().take(32).collect::<String>()
        )),
    }
}

/// Wire/manifest spelling of a tier; a retired variant reaching
/// here is a loud refusal, not a silent mapping.
pub fn image_quality_key(quality: ExportImageQuality) -> Result<&'static str, String> {
    match quality {
        ExportImageQuality::Original => Ok("original"),
        ExportImageQuality::Ppi150 => Ok("150"),
        ExportImageQuality::Ppi220 => Ok("220"),
        _ => Err("图片品质只能选原始、150 或 220；已取消的档位不能导出".to_string()),
    }
}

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
/// 指针文件位于用户目录下的 .qimu-data-root.json。
/// 根解析之前就能读到。缺失或损坏读作「未设置自定义」。
fn custom_data_root(user: &Path) -> Option<PathBuf> {
    let pointer = user.parent()?.join(".qimu-data-root.json");
    let v = read_json_file(&pointer);
    let s = v.get("custom_root")?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// Does `dir` hold anything at all? A missing or unreadable
/// directory reads as empty. Mirrors the client's
/// `dir_has_content` in `local_env.rs`.
fn dir_has_content(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

/// Probe that `dir` can serve as a data root: create it, then
/// write and remove a scratch file (named per process, so two
/// processes probing the same fresh directory do not trip over
/// each other). Mirrors the client's `dir_writable_probe`.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn dir_writable_probe(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".qimu-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"qimu") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// The preferred data root on Windows, mirroring the client's
/// `preferred_data_root`: `D:\QimuData` whenever a D: drive
/// exists, but an established root (one that already holds
/// data) is adopted as-is while a fresh one must pass the
/// writability probe — a D: drive that cannot be written (or
/// a `D:\QimuData` that is a file) degrades to the user home
/// instead of stranding the CLI on a root the client would
/// not use. `None` off Windows or without a usable D: drive.
#[cfg(target_os = "windows")]
fn preferred_data_root() -> Option<PathBuf> {
    if !Path::new("D:\\").is_dir() {
        return None;
    }
    let cand = PathBuf::from("D:\\QimuData");
    if dir_has_content(&cand) || dir_writable_probe(&cand) {
        Some(cand)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn preferred_data_root() -> Option<PathBuf> {
    None
}

/// Can `dir` serve as a fresh root (create + write probe where
/// the platform probe exists)? Consulted only for a custom
/// root that would start empty — an established root is
/// adopted without probing. Mirrors the client's
/// `custom_root_usable`.
fn custom_root_usable(dir: &Path) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        dir_writable_probe(dir)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::fs::create_dir_all(dir).is_ok()
    }
}

/// Follow a registered custom root under the same guards as
/// the client's `adopt_custom_root`, in the same order, minus
/// the move itself: the CLI never executes a pending move
/// (see the module header), so where the client would move
/// the default root into an empty custom root, the CLI stays
/// on the default root the data still lives in until the
/// client performs the move. `None` rejects the custom root
/// and the caller falls back to the default root.
fn follow_custom_root(default_root: &Path, custom: &Path) -> Option<PathBuf> {
    if custom == default_root || dir_has_content(custom) {
        return Some(custom.to_path_buf());
    }
    if custom.starts_with(default_root) || default_root.starts_with(custom) {
        return None;
    }
    if custom.exists() && !custom.is_dir() {
        return None;
    }
    if dir_has_content(default_root) {
        // Pending move: the data is still in the default root;
        // following the empty custom root would present an
        // empty library, and moving it is the client's job.
        return Some(default_root.to_path_buf());
    }
    // Fresh install with a custom root: start there, unless it
    // cannot be created or written.
    if custom_root_usable(custom) {
        Some(custom.to_path_buf())
    } else {
        None
    }
}

/// Follow the configured root without executing a pending move.
/// Resolution mirrors the client's `resolve_data_root`: the
/// preferred root (Windows D:, guarded as above) or `~/.qimu`
/// is the default, and a registered custom root is followed
/// only under the `adopt_custom_root` guards above.
pub(crate) fn qimu_home() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    let user = Path::new(&home).join(".qimu");
    let custom = custom_data_root(&user);
    let default = preferred_data_root().unwrap_or_else(|| user.clone());
    existing_data_root(&default, &user, custom.as_deref())
}

// If the desktop client would migrate the old home, keep using that home
// until the verified copy is published. Creating a fresh DB at the empty
// destination here would prevent the desktop client from migrating it.
fn existing_data_root(default: &Path, legacy: &Path, custom: Option<&Path>) -> PathBuf {
    if let Some(dir) = custom {
        if dir == legacy || dir_has_content(dir) {
            return dir.to_owned();
        }
    }
    let source = if !dir_has_content(default) && dir_has_content(legacy) {
        legacy
    } else {
        default
    };
    custom
        .filter(|dir| !dir.starts_with(legacy) && !legacy.starts_with(dir))
        .filter(|dir| !dir.starts_with(default) && !default.starts_with(dir))
        .and_then(|dir| follow_custom_root(source, dir))
        .unwrap_or_else(|| source.to_owned())
}

fn read_json_file(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

/// 按客户端 `library_dir()` 的优先级定位库目录，返回 (路径, 命中的层级）。
/// CLI 的 `--library` 是最高优先的显式覆盖（客户端没有这一级）。
pub fn resolve_library(explicit: &Option<String>) -> (PathBuf, &'static str) {
    if let Some(d) = explicit {
        if !d.trim().is_empty() {
            return (PathBuf::from(d), "--library 显式指定");
        }
    }
    let home = qimu_home();
    let boot = read_json_file(&home.join("bootstrap.json"));
    // A registered-but-unexecuted relocation: the library
    // still lives at `from` until the client's next launch
    // performs the move. Prefer it over data_dir / the env
    // override (either may have changed since registration),
    // or the CLI would open — and create — a different
    // library than the one the client is about to move.
    if let Some(d) = boot
        .get("pending_relocate")
        .and_then(|p| p.get("from"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (PathBuf::from(d), "bootstrap.json 待搬迁源目录");
    }
    if let Some(d) = boot
        .get("data_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (PathBuf::from(d), "bootstrap.json 的 data_dir");
    }
    if let Some(d) = std::env::var_os("QIMU_CLIENT_DATA_DIR").filter(|d| !d.is_empty()) {
        return (PathBuf::from(d), "环境变量");
    }
    (home.join("library"), "标准目录（数据根下 library）")
}

// ---------------- 实例登记（与客户端同款；线 I-6 统一） ----------------

/// 实例登记的守卫：Drop 时删自己的登记文件（与客户端
/// `LocalStore` 的 Drop 同口径）。登记只是信息性的——谁在跑、
/// 进程是否还活着——从不拒绝打开；`qimu-local.lock` 的独占
/// 强制已随线 I-6 退役，登记实现在 `qimu_core::proc` 一份，
/// 客户端与本面共用。
struct RegistryGuard(PathBuf);

impl Drop for RegistryGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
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
    _registry: RegistryGuard,
}

impl LibCtx {
    pub fn open(explicit: &Option<String>) -> Result<LibCtx, String> {
        let (root, via) = resolve_library(explicit);
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let fresh = !root.join("qimu.db").is_file();
        let registry = qimu_core::proc::register_instance(&root);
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
                _registry: RegistryGuard(registry),
            }),
            Err(e) => Err(e),
        }
    }

    /// 写操作的署名：库内种子所有者的显示名（与客户端一致）。
    fn author(&self) -> &str {
        &self.owner.display_name
    }

}

// ---------------- 命令面 ----------------

#[derive(Subcommand)]
pub enum LibCommand {
    /// 库信息与盘点：解析路径/来源、各域计数、库体积。
    Info,
    /// 对现有单页及历史版本做资源去重，保留原页面哈希；可中断后重跑。
    DedupPptx,
    /// 全库备份到目标目录（core backup_to）。
    Backup {
        #[arg(long)]
        to: String,
    },
    /// 从整库备份恢复（备份目录或 qimu.db.bak-* 单文件；
    /// core restore_library_backup）。恢复前自动快照当前库，
    /// 备份先校验后换入；须先关闭占用该库的客户端。
    /// 破坏性操作，必须显式 --yes。
    Restore {
        #[arg(long)]
        from: String,
        #[arg(long)]
        yes: bool,
    },
    /// 库内组装导出台账。
    Exports {
        #[arg(long)]
        index: Option<String>,
    },
    /// 模块（canonical；组织侧见 `qimu modules …`）。
    Modules {
        #[command(subcommand)]
        cmd: ModulesCmd,
    },
    /// 模块版本（canonical：草稿/正式化/回收站/合并/重排）。
    Versions {
        #[command(subcommand)]
        cmd: VersionsCmd,
    },
    /// 页面实体（canonical：共享实体、合并/撤销合并）。
    Pages {
        #[command(subcommand)]
        cmd: PagesCmd,
    },
    /// 文件夹。
    Folders {
        #[command(subcommand)]
        cmd: FoldersCmd,
    },
    /// 索引（canonical；组织侧见 `qimu indexes …`）。
    Indexes {
        #[command(subcommand)]
        cmd: IndexesCmd,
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
    /// 导入一个 PPTX 到本地库（canonical：打开→计划→落库）。
    /// 缺省按块新建或复用正式版，自动建索引；--module 把整份稿
    /// 导入已有模块，生成或复用正式版；--blocks 给计划 JSON 数组
    /// [{name, pages:[0起], form, lang}] 覆盖缺省计划（按节分块）。
    Import {
        path: String,
        #[arg(long)]
        module: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        index_folder: Option<String>,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
    },
    /// 导入预演（canonical 打开）：只打开并打印页计划、缺省分块
    /// 计划与整册判重结论，不写任何 canonical 行（与本地分发
    /// POST /v1/module-imports/open 同口径）。
    ImportPropose {
        path: String,
        #[arg(long)]
        lang: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ModulesCmd {
    /// 列出全部模块。
    List,
    /// 模块详情（记录 + 版本列表）。
    Get { id: String },
    /// 新建模块。
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
    },
    /// 改名/改简介（全量口径：未给的字段按空写）。
    Update {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
    },
    /// 模块级合并：源模块全部版本整体过户到目标模块（版本 ID
    /// 与正式/草稿身份不变，同号顺延改号），源模块消解；指向
    /// 源模块的条目同事务改锚并保留锁定（裁定 2026-12-20）。
    Merge {
        #[arg(long)]
        source: String,
        #[arg(long)]
        target: String,
    },
}

#[derive(Subcommand)]
pub enum VersionsCmd {
    /// 某模块的活动版本列表。
    List { module: String },
    /// 版本详情（记录 + 所属模块 + 语言组）。
    Get { id: String },
    /// 版本在某语言下的页面（共享实体引用序）。
    Pages {
        id: String,
        #[arg(long)]
        lang: String,
    },
    /// 给模块新建一个草稿版本（正式版只能由正式化生成）。
    Create { module: String },
    /// 复制版本：缺省复制到同模块为新草稿；--number 给定则为
    /// 正式号目标（须符合 core 的正式号规则）。
    Copy {
        id: String,
        #[arg(long)]
        to_module: Option<String>,
        #[arg(long)]
        number: Option<String>,
    },
    /// 正式化（转正）：--inc patch（小修改）| minor（大修改）|
    /// major（新版本），缺省 patch。
    Formalize {
        id: String,
        #[arg(long, default_value = "patch")]
        inc: String,
    },
    /// 删除版本（进回收站，可多个）：活引用不拦截；任一模块
    /// 不得删到没有活动正式版（core 不变量）。
    Delete { ids: Vec<String> },
    /// 某模块的回收站版本列表。
    TrashList { module: String },
    /// 从回收站恢复：原号未被占则原号恢复，被占则自动生成
    /// 新号（结果里 renumbered/original_number 会标明）。
    Restore { id: String },
    /// 彻底删除回收站中的版本（不可恢复；无自动过期，只能
    /// 手动，可多个）。
    Purge { ids: Vec<String> },
    /// 版本合并：主体版本存续（ID/号/类型不变），被合并版本
    /// 消耗；可多个 --consumed。
    Merge {
        #[arg(long)]
        subject: String,
        #[arg(long)]
        consumed: Vec<String>,
    },
    /// 版本重排：--order 给逗号分隔的版本 id 全序（moved 为
    /// 被拖动的版本 id）。
    Reorder {
        module: String,
        #[arg(long)]
        moved: String,
        #[arg(long)]
        order: String,
    },
}

#[derive(Subcommand)]
pub enum PagesCmd {
    /// 页面实体的单页内容包：--out 写出字节；缺省只报大小与
    /// 内容哈希（实体不存在时报错）。
    Content {
        id: String,
        #[arg(long)]
        out: Option<String>,
    },
    /// 手动合并两页为同一实体：胜者存续、败者全部引用改指
    /// （指纹永不作合并门槛，设计 V2 §2/§8）。
    Merge {
        #[arg(long)]
        winner: String,
        #[arg(long)]
        loser: String,
    },
    /// 撤销一次页面合并（不覆盖合并之后的后续修改）。
    Unmerge { merge_id: String },
    /// 一次页面合并的记录。
    MergeInfo { merge_id: String },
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
    /// 列出全部 canonical 索引（纯本地对象，无公开范围字段）。
    List,
    /// 索引详情（记录 + 分支列表）。
    Get { id: String },
    /// 新建索引（只落本地库；公开范围在推送为演示、发布时才选，
    /// 裁定 2026-12-06 11:00/11:03）。
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
    },
    /// 分支头提交的条目：缺省按 --lang（或基准回退链）解析；
    /// --stored 看存储原样（不解析、带策略原文）。
    Entries {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        stored: bool,
    },
    /// 提交一版条目（整单校验：版本槽撞车/fixed 指向草稿等
    /// 任一不过整单失败、零写入）。--entries 简式（逗号分隔）：
    /// latest:<模块id>[:<语言>] / fixed:<版本id>[:<语言>]；
    /// --entries-json 给完整 ModuleIndexEntry 数组 JSON。
    Commit {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        message: Option<String>,
        #[arg(long)]
        entries: Option<String>,
        #[arg(long)]
        entries_json: Option<String>,
    },
    /// 分支的提交历史。
    Commits {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
    },
    /// 分支列表（名 + 头提交）。
    Branches { id: String },
    /// 新建分支（--from 缺省从 main 分出）。
    CreateBranch {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        from: Option<String>,
    },
    /// 发布：把指定提交（缺省分支头）的解析版本冻结为钉板
    /// （已发布面与工作面共用同一条解析链）。
    Publish {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        commit: Option<String>,
    },
    /// 已发布钉板：冻结集 + 按 --lang 解析的条目。
    Pins {
        id: String,
        #[arg(long)]
        lang: Option<String>,
    },
    /// 清除钉板（取消发布）。
    ClearPins { id: String },
    /// 改名/改文件夹/改备注（core 全量口径：未给的按现值回填）。
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// 删除索引（移入回收站、可恢复，手动彻底删才真删——
    /// 裁定 2026-12-21；canonical 索引是纯本地对象，演示
    /// 锚行不随删）。
    Delete { id: String },
}

#[derive(Subcommand)]
pub enum ShowroomCmd {
    List {
        #[arg(long)]
        state: Option<String>,
    },
    /// 演示条目详情（canon 锚行带 canon_index_id/canon_commit_id）。
    Get { id: String },
    SetState {
        id: String,
        #[arg(long)]
        state: String,
    },
}

#[derive(Subcommand)]
pub enum ExportCmd {
    /// canonical 索引组装导出：解析指定提交（缺省分支头）的
    /// 条目，经 core canon_export_material 组装成稿。
    Index {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        commit: Option<String>,
        /// 呈现语言（缺省走基准回退链逐条目解析）。
        #[arg(long)]
        lang: Option<String>,
        /// personal（缺省）| company（公司版，剔除个人占位）。
        #[arg(long)]
        kind: Option<String>,
        /// 把逐页讲稿写进备注页（跳转 DeckCraft 的导出必带）。
        #[arg(long)]
        notes: bool,
        /// 图片品质：original（原始）、150 或 220。
        #[arg(long, default_value = "original", value_parser = parse_image_quality_arg)]
        image_quality: ExportImageQuality,
        /// 保留所用母版的全部版式，便于在 PowerPoint 中新增页面。
        #[arg(long)]
        keep_layouts: bool,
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
    /// 本地演示组装导出：按演示的 canon 锚（冻结钉板）组装；
    /// 旧锚（仅 source_index_id）条目已无导出路径，随批次 4
    /// 旧面删除一并退役。
    Showroom {
        id: String,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        notes: bool,
        /// 图片品质：original（原始）、150 或 220。
        #[arg(long, default_value = "original", value_parser = parse_image_quality_arg)]
        image_quality: ExportImageQuality,
        /// 保留所用母版的全部版式，便于在 PowerPoint 中新增页面。
        #[arg(long)]
        keep_layouts: bool,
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

/// 索引条目简式解析（线 I-6）：逗号分隔，每项
/// `latest:<模块id>[:<语言>]` 或 `fixed:<版本id>[:<语言>]`。
/// latest 的锚版本取该模块当前最新活动正式版（提交时点），
/// 策略写 {"mode":"latest"}；fixed 锚给定版本、策略
/// {"mode":"locked"}（fixed 只能指向正式版——core 提交校验
/// 会整单拒绝草稿）。语言缺省取锚版本的第一个语言组。
fn parse_entry_specs(
    store: &Store,
    specs: &Option<String>,
    entries_json: &Option<String>,
) -> Result<Vec<ModuleIndexEntry>, String> {
    if let Some(text) = entries_json {
        return serde_json::from_str(text).map_err(|e| format!("条目 JSON 无效：{e}"));
    }
    let mut out = Vec::new();
    if let Some(p) = specs {
        for item in p.split(',').filter(|s| !s.trim().is_empty()) {
            let parts: Vec<&str> = item.trim().split(':').collect();
            let (version_id, policy_json) = match parts.as_slice() {
                ["latest", module_id] | ["latest", module_id, _] => {
                    let anchor = store
                        .latest_active_formal_module_version(module_id)?
                        .ok_or_else(|| {
                            format!("模块 {module_id} 尚无活动正式版，无法建保持最新条目")
                        })?;
                    (anchor.id, "{\"mode\":\"latest\"}".to_string())
                }
                ["fixed", version_id] | ["fixed", version_id, _] => {
                    (version_id.to_string(), "{\"mode\":\"locked\"}".to_string())
                }
                _ => return Err(format!(
                    "条目简式无效：{item}（应为 latest:<模块id>[:语言] 或 fixed:<版本id>[:语言]）"
                )),
            };
            let language = match parts.as_slice() {
                [_, _, lang] if !lang.trim().is_empty() => lang.trim().to_string(),
                _ => store
                    .list_module_languages(&version_id)?
                    .first()
                    .map(|l| l.language.clone())
                    .unwrap_or_else(|| "zh".to_string()),
            };
            out.push(ModuleIndexEntry {
                version_id,
                language,
                policy_json,
                entry_json: "{}".to_string(),
            });
        }
    }
    Ok(out)
}

/// 组装一篇稿（线 I-6 起只吃 canonical 物料：core
/// `canon_export_material` 产出的 (页包, 绑定, 逐条目讲稿) 三元组
/// 与旧 build_deck 的组装尾同形——组装 → 版式裁剪 → 讲稿回写 →
/// 个性化替换与拦截 → 嵌清单——故尾段原样保留，只换物料来源）。
/// 个性化缺值时与客户端一样拦截导出。
fn assemble_deck(
    store: &Store,
    exporter: &UserRec,
    pkgs: Vec<qimu_core::pptx::Package>,
    bindings: Vec<Binding>,
    binding_scripts: Vec<Vec<String>>,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    keep_layouts: bool,
    image_quality: ExportImageQuality,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    if pkgs.is_empty() {
        return Err("没有可导出的页面".into());
    }
    let page_count = pkgs.len() as i64;
    let derivative_plan = store.media_derivative_plan(&pkgs, image_quality)?;
    let degraded = derivative_plan.degraded_images();
    if degraded > 0 {
        eprintln!("提示：{degraded} 张图片此前已经压缩，导出沿用现有品质，没有放大。");
    }
    let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
    qimu_core::store_media::apply_media_derivative_plan(&mut assembled, &derivative_plan);
    // Layout pruning (user ruling 2026-12-02): the same pruning
    // as the client's export exits — only the slide layouts the
    // exported slides actually use stay in the file.
    if !keep_layouts {
        qimu_core::assemble::prune_unused_layouts(&mut assembled);
    }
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
    // Quality replacement already happened above; the manifest
    // is refreshed from the replaced package and embedded last,
    // so its fingerprints describe the delivered file (H2) and
    // the ledger's manifest_json records the tier with it.
    let mut manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        image_quality: image_quality_key(image_quality)?.to_string(),
        exported_page_fps: Vec::new(),
        bindings,
    };
    qimu_core::manifest::refresh_exported_page_fps(&assembled, &mut manifest)?;
    qimu_core::manifest::embed_manifest_into_package(&mut assembled, &manifest)?;
    // The managed-file manifest rides inside the product (line
    // ZD rebuilt the family on the canonical model): `deck
    // check` / `deck apply` read it back from the file itself.
    let deck = assembled.to_delivery_bytes()?;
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
    // Restore replaces the database file, so it runs WITHOUT
    // opening the store (an open Store would hold the very
    // file being swapped, and opening would migrate the
    // library the user is trying to roll back).
    if let LibCommand::Restore { from, yes } = &cmd {
        if !yes {
            return Err(
                "恢复会替换当前库（恢复前会自动快照），确认请加 --yes".into(),
            );
        }
        let (root, via) = resolve_library(library);
        let outcome =
            qimu_core::store::restore_library_backup(&root, Path::new(from))?;
        let pre = outcome
            .pre_restore_backup
            .as_ref()
            .map(|p| p.display().to_string());
        out.emit(
            &json!({
                "ok": true,
                "library_dir": root.to_string_lossy(),
                "resolved_via": via,
                "restored_from": outcome.restored_from.to_string_lossy(),
                "pre_restore_backup": pre,
                "files_copied": outcome.files_copied,
            }),
            format!(
                "已从 {} 恢复到 {}（{}）；恢复前快照：{}；合并内容文件 {} 个",
                outcome.restored_from.display(),
                root.display(),
                via,
                pre.as_deref().unwrap_or("无（此前无库）"),
                outcome.files_copied,
            ),
        );
        return Ok(0);
    }
    let mut ctx = LibCtx::open(library)?;
    dispatch(&mut ctx, &out, cmd)
}

fn dispatch(ctx: &mut LibCtx, out: &Out, cmd: LibCommand) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        LibCommand::Info => {
            let modules = store.list_module_records()?;
            let mut version_count = 0usize;
            let mut trashed_count = 0usize;
            for m in &modules {
                version_count += store.list_module_versions(&m.id)?.len();
                trashed_count += store.list_trashed_module_versions(&m.id)?.len();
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
                    "modules": modules.len(),
                    "module_versions": version_count,
                    "module_indexes": store.list_module_indexes()?.len(),
                    "trashed_versions": trashed_count,
                    "folders": store.list_folders()?.len(),
                    "products": store.list_products()?.len(),
                    "showroom": store.list_showroom(None)?.len(),
                },
                "db_bytes": db_bytes,
                "tree_bytes": dir_tree_bytes(&ctx.root),
            });
            let c = &v["counts"];
            let human = format!(
                "库目录：{}（{}）\n所有者：{}\n计数：模块 {} · 版本 {} · 索引 {} · 回收站版本 {} · 文件夹 {} · 产品 {} · 演示 {}\n体积：qimu.db {} 字节 · 全树 {} 字节{}",
                v["library_dir"].as_str().unwrap_or(""),
                ctx.resolved_via,
                ctx.owner.display_name,
                c["modules"], c["module_versions"], c["module_indexes"], c["trashed_versions"],
                c["folders"], c["products"], c["showroom"],
                db_bytes,
                v["tree_bytes"],
                if ctx.fresh { "（本次新建）" } else { "" },
            );
            out.data(&v, human);
            Ok(0)
        }
        LibCommand::Restore { .. } => {
            unreachable!("restore runs before LibCtx::open")
        }
        LibCommand::DedupPptx => {
            let (converted, skipped, failed) = store.dedup_existing_pages()?;
            let mut human = format!(
                "已转换 {converted} 个单页文件，跳过 {skipped} 个无可拆分资源的文件。旧文件将在回收宽限期后清理。"
            );
            if !failed.is_empty() {
                human.push_str(&format!(
                    "\n{} 个文件未能转换（其余已继续，可修复后重跑）：",
                    failed.len()
                ));
                for entry in &failed {
                    human.push_str(&format!("\n  {entry}"));
                }
            }
            out.emit(
                &json!({ "ok": true, "converted": converted, "skipped": skipped, "failed": failed }),
                human,
            );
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
        LibCommand::Modules { cmd } => modules_cmd(ctx, out, cmd),
        LibCommand::Versions { cmd } => versions_cmd(ctx, out, cmd),
        LibCommand::Pages { cmd } => pages_cmd(ctx, out, cmd),
        LibCommand::Folders { cmd } => folders_cmd(ctx, out, cmd),
        LibCommand::Indexes { cmd } => indexes_cmd(ctx, out, cmd),
        LibCommand::Showroom { cmd } => showroom_cmd(ctx, out, cmd),
        LibCommand::Export { cmd } => export_cmd(ctx, out, cmd),
        LibCommand::Render { cmd } => render_cmd(ctx, out, cmd),
        LibCommand::Products { cmd } => products_cmd(ctx, out, cmd),
        LibCommand::Attachments { cmd } => attachments_cmd(ctx, out, cmd),
        LibCommand::Messages { cmd } => messages_cmd(ctx, out, cmd),
        LibCommand::Import { .. } | LibCommand::ImportPropose { .. } => import_cmd(ctx, out, cmd),
    }
}

fn modules_cmd(ctx: &mut LibCtx, out: &Out, cmd: ModulesCmd) -> Result<i32, String> {
    let default_gid = ctx.default_group_id.clone();
    let store = &mut ctx.store;
    match cmd {
        ModulesCmd::List => {
            let rows = store.list_module_records()?;
            let v = json!({ "modules": val(&rows) });
            let mut human = String::new();
            for m in &rows {
                human.push_str(&format!("{} · {}\n", m.id, m.name));
            }
            out.data(&v, human.trim_end().to_string());
        }
        ModulesCmd::Get { id } => {
            let module = store
                .get_module_record(&id)?
                .ok_or_else(|| "模块不存在".to_string())?;
            let versions = store.list_module_versions(&id)?;
            let human = format!(
                "{} · {} · {} 个版本",
                module.id,
                module.name,
                versions.len()
            );
            let v = json!({ "module": module, "versions": val(&versions) });
            out.data(&v, human);
        }
        ModulesCmd::Create {
            name,
            description,
            folder,
            group,
        } => {
            let gid = group.as_deref().unwrap_or(&default_gid);
            let module = store.create_module_in_group(
                &name,
                description.as_deref().unwrap_or(""),
                gid,
                folder.as_deref().unwrap_or(""),
            )?;
            out.data(
                &val(&module),
                format!("已新建模块 {} · {}", module.id, module.name),
            );
        }
        ModulesCmd::Update {
            id,
            name,
            description,
        } => {
            store.update_module_record(&id, &name, description.as_deref().unwrap_or(""))?;
            let module = store
                .get_module_record(&id)?
                .ok_or_else(|| "模块不存在".to_string())?;
            out.data(
                &val(&module),
                format!("已更新模块 {} · {}", module.id, module.name),
            );
        }
        ModulesCmd::Merge { source, target } => {
            let outcome = store.merge_module(&ModuleMergeRequest {
                source_module_id: source,
                target_module_id: target,
            })?;
            out.data(
                &val(&outcome),
                format!(
                    "已合并模块：{} 个版本过户到 {}（保留正式版身份），源模块消解",
                    outcome.transferred_version_ids.len(),
                    outcome.target_module_id
                ),
            );
        }
    }
    Ok(0)
}

fn versions_cmd(ctx: &mut LibCtx, out: &Out, cmd: VersionsCmd) -> Result<i32, String> {
    let store = &mut ctx.store;
    match cmd {
        VersionsCmd::List { module } => {
            let rows = store.list_module_versions(&module)?;
            let v = json!({ "versions": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                let label = match &r.number {
                    Some(n) => format!("正式版 {n}"),
                    None => "草稿".to_string(),
                };
                human.push_str(&format!("{} · {}\n", r.id, label));
            }
            out.data(&v, human.trim_end().to_string());
        }
        VersionsCmd::Get { id } => {
            let version = store
                .get_module_version(&id)?
                .ok_or_else(|| "版本不存在".to_string())?;
            let module = store.get_module_record(&version.module_id)?;
            let languages = store.list_module_languages(&id)?;
            let human = format!(
                "{} · {} · {} 个语言组",
                version.id,
                version.number.clone().unwrap_or_else(|| "草稿".into()),
                languages.len()
            );
            let v = json!({ "module": module, "version": version, "languages": val(&languages) });
            out.data(&v, human);
        }
        VersionsCmd::Pages { id, lang } => {
            let rows = store.list_module_pages(&id, &lang)?;
            let v = json!({ "pages": val(&rows) });
            let mut human = String::new();
            for p in &rows {
                human.push_str(&format!("{} · {} · {}\n", p.id, p.title, p.fingerprint));
            }
            out.data(&v, human.trim_end().to_string());
        }
        VersionsCmd::Create { module } => {
            let version = store.create_module_version(&module, VersionKind::Draft, None)?;
            out.data(&val(&version), format!("已新建草稿版本 {}", version.id));
        }
        VersionsCmd::Copy {
            id,
            to_module,
            number,
        } => {
            let source = store
                .get_module_version(&id)?
                .ok_or_else(|| "版本不存在".to_string())?;
            let target = to_module.unwrap_or_else(|| source.module_id.clone());
            let (kind, number_ref) = match &number {
                Some(n) => (VersionKind::Formal, Some(n.as_str())),
                None => (VersionKind::Draft, None),
            };
            let version = store.copy_module_version(&id, &target, kind, number_ref)?;
            out.data(&val(&version), format!("已复制为版本 {}", version.id));
        }
        VersionsCmd::Formalize { id, inc } => {
            let increment = match inc.as_str() {
                "patch" => Increment::Patch,
                "minor" => Increment::Minor,
                "major" => Increment::Major,
                other => return Err(format!("增量无效：{other}（patch | minor | major）")),
            };
            let version = store.formalize_module_version(&id, increment)?;
            out.data(
                &val(&version),
                format!("已正式化为 {}", version.number.clone().unwrap_or_default()),
            );
        }
        VersionsCmd::Delete { ids } => {
            if ids.len() == 1 {
                store.delete_module_version(&ids[0])?;
            } else {
                store.delete_module_versions(&ids)?;
            }
            out.ok(&format!("已删除 {} 个版本（进回收站）", ids.len()));
        }
        VersionsCmd::TrashList { module } => {
            let rows = store.list_trashed_module_versions(&module)?;
            let v = json!({ "versions": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!(
                    "{} · {}\n",
                    r.id,
                    r.number.clone().unwrap_or_else(|| "草稿".into())
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        VersionsCmd::Restore { id } => {
            let outcome = store.restore_module_version(&id)?;
            let note = if outcome.renumbered {
                format!(
                    "（原号 {} 已被占用，自动生成新号 {}）",
                    outcome.original_number.clone().unwrap_or_default(),
                    outcome.version.number.clone().unwrap_or_default()
                )
            } else {
                String::new()
            };
            out.data(
                &val(&outcome),
                format!("已恢复版本 {}{}", outcome.version.id, note),
            );
        }
        VersionsCmd::Purge { ids } => {
            if ids.len() == 1 {
                store.purge_module_version(&ids[0])?;
            } else {
                store.purge_module_versions(&ids)?;
            }
            out.ok(&format!("已彻底删除 {} 个版本", ids.len()));
        }
        VersionsCmd::Merge { subject, consumed } => {
            let outcome = store.merge_module_versions(&VersionMergeRequest {
                subject_version_id: subject,
                consumed_version_ids: consumed,
            })?;
            out.data(
                &val(&outcome),
                format!("已合并到主体版本 {}", outcome.survivor_version_id),
            );
        }
        VersionsCmd::Reorder {
            module,
            moved,
            order,
        } => {
            let ids = split_ids(&order);
            let version = store.reorder_module_versions(&module, &moved, &ids, None)?;
            out.data(&val(&version), format!("已重排，版本 {} 就位", version.id));
        }
    }
    Ok(0)
}

fn pages_cmd(ctx: &mut LibCtx, out: &Out, cmd: PagesCmd) -> Result<i32, String> {
    let author = ctx.author().to_string();
    let store = &mut ctx.store;
    match cmd {
        PagesCmd::Content { id, out: dest } => {
            let bytes = store
                .get_module_page_content(&id)?
                .ok_or_else(|| "页面实体不存在".to_string())?;
            match dest {
                Some(path) => {
                    craft_atomic::atomic_write(std::path::Path::new(&path), &bytes).map_err(|e| e.to_string())?;
                    out.emit(
                        &json!({ "ok": true, "page": id, "file": path, "bytes": bytes.len() }),
                        format!("已写出 {} 字节到 {path}", bytes.len()),
                    );
                }
                None => {
                    let hash = qimu_core::store::sha256_hex(&bytes);
                    out.emit(
                        &json!({ "page": id, "bytes": bytes.len(), "content_hash": hash }),
                        format!("页面 {id}：{} 字节 · sha256 {hash}", bytes.len()),
                    );
                }
            }
        }
        PagesCmd::Merge { winner, loser } => {
            let outcome = store.merge_module_pages(&winner, &loser, &author)?;
            out.data(&val(&outcome), format!("已合并页面：{loser} → {winner}"));
        }
        PagesCmd::Unmerge { merge_id } => {
            let outcome = store.unmerge_module_pages(&merge_id)?;
            out.data(&val(&outcome), "已撤销页面合并".to_string());
        }
        PagesCmd::MergeInfo { merge_id } => {
            let rec = store
                .get_module_page_merge(&merge_id)?
                .ok_or_else(|| "合并记录不存在".to_string())?;
            out.data(&val(&rec), format!("合并记录 {}", rec.id));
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
            store.rename_folder(&id, &name, None)?;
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

fn indexes_cmd(ctx: &mut LibCtx, out: &Out, cmd: IndexesCmd) -> Result<i32, String> {
    let author = ctx.author().to_string();
    let default_gid = ctx.default_group_id.clone();
    let store = &mut ctx.store;
    match cmd {
        IndexesCmd::List => {
            let rows = store.list_module_indexes()?;
            let v = json!({ "indexes": val(&rows) });
            let mut human = String::new();
            for r in &rows {
                human.push_str(&format!("{} · {}\n", r.id, r.name));
            }
            out.data(&v, human.trim_end().to_string());
        }
        IndexesCmd::Get { id } => {
            let index = store
                .get_module_index(&id)?
                .ok_or_else(|| "索引不存在".to_string())?;
            let branches = store.list_module_index_branches(&id)?;
            let human = format!("{} · {}", index.id, index.name);
            let v = json!({ "index": index, "branches": val(&branches) });
            out.data(&v, human);
        }
        IndexesCmd::Create {
            name,
            folder,
            group,
        } => {
            let gid = group.as_deref().unwrap_or(&default_gid);
            let index =
                store.create_module_index_in_group(&name, gid, folder.as_deref().unwrap_or(""))?;
            out.data(
                &val(&index),
                format!("已新建索引 {} · {}", index.id, index.name),
            );
        }
        IndexesCmd::Entries {
            id,
            branch,
            lang,
            stored,
        } => {
            let head = store.get_module_index_branch_head(&id, &branch)?;
            let (commit_id, entries) = match head {
                None => (Value::Null, Vec::new()),
                Some(cid) => {
                    let rows = if stored {
                        store.read_module_index_entries(&cid)?
                    } else {
                        store.read_module_index_entries_resolved_for_language(
                            &cid,
                            lang.as_deref(),
                        )?
                    };
                    (json!(cid), rows)
                }
            };
            let v = json!({ "index_id": id, "branch": branch, "head": commit_id, "entries": val(&entries) });
            out.data(
                &v,
                format!("索引 {id} 分支 {branch}：{} 条条目", entries.len()),
            );
        }
        IndexesCmd::Commit {
            id,
            branch,
            message,
            entries,
            entries_json,
        } => {
            let parsed = parse_entry_specs(store, &entries, &entries_json)?;
            let commit_id = store.commit_module_index_entries(
                &id,
                &branch,
                &author,
                message.as_deref().unwrap_or(""),
                &parsed,
            )?;
            let commit = store
                .get_module_index_commit(&commit_id)?
                .ok_or_else(|| "提交不存在".to_string())?;
            let resolved =
                store.read_module_index_entries_resolved_for_language(&commit_id, None)?;
            let human = format!("已提交 {commit_id}（{} 条条目）", resolved.len());
            let v = json!({ "commit": commit, "entries": val(&resolved) });
            out.data(&v, human);
        }
        IndexesCmd::Commits { id, branch } => {
            let rows = store.list_module_index_commits(&id, &branch)?;
            let v = json!({ "commits": val(&rows) });
            let mut human = String::new();
            for c in &rows {
                human.push_str(&format!("{} · {}\n", c.id, c.message));
            }
            out.data(&v, human.trim_end().to_string());
        }
        IndexesCmd::Branches { id } => {
            let rows = store.list_module_index_branches(&id)?;
            let v = json!({ "branches": val(&rows) });
            let mut human = String::new();
            for (name, head) in &rows {
                human.push_str(&format!(
                    "{} · {}\n",
                    name,
                    head.as_deref().unwrap_or("（空）")
                ));
            }
            out.data(&v, human.trim_end().to_string());
        }
        IndexesCmd::CreateBranch { id, name, from } => {
            store.create_module_index_branch(&id, &name, from.as_deref())?;
            out.ok(&format!("已新建分支 {name}"));
        }
        IndexesCmd::Publish { id, branch, commit } => {
            let commit_id = match commit {
                Some(c) => c,
                None => store
                    .get_module_index_branch_head(&id, &branch)?
                    .ok_or_else(|| "分支尚无提交，无法发布".to_string())?,
            };
            let pin_set = store.set_module_index_pins(&id, &commit_id)?;
            out.data(
                &val(&pin_set),
                format!("已发布：钉板冻结自提交 {commit_id}"),
            );
        }
        IndexesCmd::Pins { id, lang } => {
            let pin_set = store.list_module_index_pins(&id)?;
            let entries =
                store.read_module_index_pins_resolved_for_language(&id, lang.as_deref())?;
            let human = match &pin_set {
                Some(p) => format!("钉板冻结自提交 {} · {} 条条目", p.commit_id, entries.len()),
                None => "尚未发布（无钉板）".to_string(),
            };
            let v = json!({ "pin_set": pin_set, "entries": val(&entries) });
            out.data(&v, human);
        }
        IndexesCmd::ClearPins { id } => {
            store.clear_module_index_pins(&id)?;
            out.ok("已清除钉板");
        }
        IndexesCmd::Update {
            id,
            name,
            folder,
            note,
        } => {
            let current = store
                .get_module_index(&id)?
                .ok_or_else(|| "索引不存在".to_string())?;
            let name = name.unwrap_or_else(|| current.name.clone());
            let folder = folder.unwrap_or_else(|| current.folder_id.clone());
            let note = note.unwrap_or_else(|| current.note.clone());
            store.update_module_index(&id, &name, &folder, &note)?;
            let index = store
                .get_module_index(&id)?
                .ok_or_else(|| "索引不存在".to_string())?;
            out.data(
                &val(&index),
                format!("已更新索引 {} · {}", index.id, index.name),
            );
        }
        IndexesCmd::Delete { id } => {
            store.delete_module_index(&id)?;
            out.ok("已将索引移入回收站（可恢复）");
        }
    }
    Ok(0)
}

fn showroom_cmd(ctx: &mut LibCtx, out: &Out, cmd: ShowroomCmd) -> Result<i32, String> {
    let store = &mut ctx.store;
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
        ShowroomCmd::SetState { id, state } => {
            store.set_showroom_state(&id, &state)?;
            out.ok("状态已更新");
        }
    }
    Ok(0)
}

fn export_cmd(ctx: &mut LibCtx, out: &Out, cmd: ExportCmd) -> Result<i32, String> {
    let store = &mut ctx.store;
    match cmd {
        ExportCmd::Index {
            id,
            branch,
            commit,
            lang,
            kind,
            notes,
            keep_layouts,
            image_quality,
            out: dest,
            format,
            form,
            page,
            no_text_layer,
        } => {
            let commit_id = match commit {
                Some(c) => c,
                None => store
                    .get_module_index_branch_head(&id, &branch)?
                    .ok_or_else(|| "分支尚无提交".to_string())?,
            };
            let entries = store
                .read_module_index_entries_resolved_for_language(&commit_id, lang.as_deref())?;
            let (pkgs, bindings, scripts) = store.canon_export_material(&entries)?;
            let source = SourceRef {
                index_id: id.clone(),
                branch: branch.clone(),
                commit_id: commit_id.clone(),
                tag: None,
            };
            let kind = kind.as_deref().unwrap_or("personal");
            let (deck, manifest, page_count) = assemble_deck(
                store,
                &ctx.owner,
                pkgs,
                bindings,
                scripts,
                Some(source),
                kind,
                notes,
                keep_layouts,
                image_quality,
            )?;
            finish_export_maybe_pdf(
                ctx,
                out,
                &id,
                &branch,
                &commit_id,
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
            lang,
            kind,
            notes,
            keep_layouts,
            image_quality,
            out: dest,
            format,
            form,
            page,
            no_text_layer,
        } => {
            let item = store
                .get_showroom(&id)?
                .ok_or_else(|| "演示条目不存在".to_string())?;
            let canon_index_id = item.canon_index_id.clone().ok_or_else(|| {
                "该演示条目是旧锚（无 canonical 索引），导出路径已随旧面退役".to_string()
            })?;
            let entries = store.read_showroom_canon_entries(
                &canon_index_id,
                item.canon_commit_id.as_deref(),
                lang.as_deref(),
            )?;
            let (pkgs, bindings, scripts) = store.canon_export_material(&entries)?;
            let commit_id = item.canon_commit_id.clone().unwrap_or_default();
            let source = SourceRef {
                index_id: canon_index_id.clone(),
                branch: "main".to_string(),
                commit_id: commit_id.clone(),
                tag: None,
            };
            let kind = kind.as_deref().unwrap_or("personal");
            let (deck, manifest, page_count) = assemble_deck(
                store,
                &ctx.owner,
                pkgs,
                bindings,
                scripts,
                Some(source),
                kind,
                notes,
                keep_layouts,
                image_quality,
            )?;
            finish_export_maybe_pdf(
                ctx,
                out,
                &canon_index_id,
                "main",
                &commit_id,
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
    branch: &str,
    commit_id: &str,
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
            craft_atomic::atomic_write(std::path::Path::new(&dest), &pdf).map_err(|e| e.to_string())?;
            out.emit(
                &json!({
                    "ok": true, "file": dest, "bytes": pdf.len(),
                    "page_count": page_count, "format": "pdf", "form": form,
                    "image_quality_applied": manifest.image_quality,
                    "image_quality_note": "图片品质档作用于渲染前的 PPTX 图片；PDF 为约 200 dpi 光栅渲染，档位不改变 PDF 本身的渲染分辨率",
                }),
                format!("已导出 PDF {page_count} 页（{} 字节）到 {dest}", pdf.len()),
            );
            Ok(0)
        }
        "pptx" => finish_export(
            ctx, out, index_id, branch, commit_id, kind, deck, manifest, page_count, dest,
        ),
        other => Err(format!("格式无效：{other}（pptx | pdf）")),
    }
}

/// 导出收尾（与客户端本地导出口径一致）：稿进库内容寻址存储、
/// 写一条导出台账、再落到 --out 的文件。台账的 index_id/branch/
/// commit_id 自线 I-6 起记 canonical 索引坐标（旧 CommitRec 形参
/// 已摘除）。
fn finish_export(
    ctx: &LibCtx,
    out: &Out,
    index_id: &str,
    branch: &str,
    commit_id: &str,
    kind: &str,
    deck: Vec<u8>,
    manifest: Manifest,
    page_count: i64,
    dest: &str,
) -> Result<i32, String> {
    // The export gate (PPTX exits audit): the deck is gated
    // before the content-store write, the ledger insert and
    // the file landing — a refusal is this command's error,
    // nothing lands.
    qimu_core::pptx::check_exportable(&deck)?;
    let store = &ctx.store;
    let deck_hash = store.put_pptx(&deck)?;
    let rec = qimu_core::store::ExportRec {
        id: qimu_core::auth::new_id("exp"),
        index_id: index_id.to_string(),
        branch: branch.to_string(),
        commit_id: commit_id.to_string(),
        tag: manifest.source.as_ref().and_then(|s| s.tag.clone()),
        user_id: ctx.owner.id.clone(),
        created_ms: qimu_core::auth::now_ms(),
        deck_hash: deck_hash.clone(),
        page_count,
        kind: kind.to_string(),
        deck_id: manifest.deck_id.clone(),
        manifest_json: serde_json::to_string(&manifest).map_err(|e| e.to_string())?,
    };
    store.deliver_export(&rec, std::path::Path::new(dest), &deck)?;
    out.emit(
        &json!({
            "ok": true,
            "file": dest,
            "bytes": deck.len(),
            "page_count": page_count,
            "deck_id": manifest.deck_id,
            "export_id": rec.id,
            "image_quality_applied": manifest.image_quality,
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
            craft_atomic::atomic_write(std::path::Path::new(&dest), &bytes).map_err(|e| e.to_string())?;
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

/// 导入用的题干（core 导入以文件题干为缺省块名/模块名来源；
/// 与本地分发 module-imports/open 的 stem 口径一致）。
fn deck_stem(filename: &str) -> String {
    Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "未命名".to_string())
}

fn import_cmd(ctx: &mut LibCtx, out: &Out, cmd: LibCommand) -> Result<i32, String> {
    let author = ctx.author().to_string();
    let default_gid = ctx.default_group_id.clone();
    let store = &mut ctx.store;
    match cmd {
        LibCommand::ImportPropose { path, lang } => {
            let bytes = read_file(&path)?;
            let filename = deck_filename(&path);
            // Real filename (line A): core derives the stem.
            let opened = store.open_module_import(&bytes, lang.as_deref(), &filename)?;
            let report = store.check_module_import_duplicate(&opened)?;
            let human = format!(
                "已打开 {}：{} 页 · 缺省计划 {} 块{}",
                filename,
                opened.pages.len(),
                opened.plan.len(),
                match &report.matched {
                    Some(m) => format!(" · 整册判重：与索引 {} 页序一致", m.index_id),
                    None => String::new(),
                }
            );
            let v = json!({
                "opened": opened,
                "plan": opened.plan,
                "duplicate": report.matched,
                "incomparable_indexes": report.incomparable_indexes,
            });
            out.data(&v, human);
            Ok(0)
        }
        LibCommand::Import {
            path,
            module,
            folder,
            group,
            index_folder,
            lang,
            blocks,
        } => {
            let bytes = read_file(&path)?;
            let filename = deck_filename(&path);
            let stem = deck_stem(&filename);
            let gid = group.as_deref().unwrap_or(&default_gid).to_string();
            let opened = store.open_module_import(&bytes, lang.as_deref(), &filename)?;
            let report = store.check_module_import_duplicate(&opened)?;
            let plan = match parse_blocks(&blocks)? {
                Some(p) => p,
                None => opened.plan.clone(),
            };
            if let Some(module_id) = &module {
                let (versions, index) =
                    store.commit_module_import_report(module_id, &opened, &plan, &bytes)?;
                let page_count: usize = versions.iter().map(|row| row.page_count).sum();
                let labels = versions.iter().map(|row| {
                    let action = if row.reused { "复用" } else { "新建" };
                    let v = &row.version;
                    format!("{action}正式版 {}", v.number.as_deref().unwrap_or(&v.id))
                }).collect::<Vec<_>>().join("、");
                let mut human = format!("已导入 {filename}：{page_count} 页 → 模块 {module_id}，{labels}");
                if versions.iter().any(|row| !row.reused) {
                    human.push_str(" · 跟随最新的引用可能更新");
                }
                if let Some(w) = &index.warning {
                    human.push_str(&format!(" · 索引警告：{w}"));
                }
                let v = json!({
                    "versions": versions,
                    "index_id": index.index_id,
                    "index_name": index.index_name,
                    "index_warning": index.warning,
                    "index_failure_id": index.failure_id,
                    "page_count": page_count,
                    "duplicate": report.matched,
                });
                out.data(&v, human);
                return Ok(0);
            }
            let landed = store.commit_module_import_new_modules(
                &opened,
                &plan,
                &bytes,
                &stem,
                &gid,
                folder.as_deref().unwrap_or(""),
            )?;
            let page_count: usize = landed.iter().map(|(_, _, n, _, _)| *n).sum();
            // 自动建索引（线 P5-5 口径）：尽力而为——失败只记
            // index_failed 并在结果里报告，绝不回滚已落的导入。
            let auto_index = store.build_import_auto_index(
                &landed,
                &filename,
                &stem,
                &author,
                &gid,
                index_folder.as_deref().unwrap_or(""),
            );
            let reused = landed.iter().filter(|item| item.4.reused).count();
            let module_count = landed.len() - reused;
            let modules: Vec<Value> = landed
                .into_iter()
                .map(|(module, version, count, _language, placement)| {
                    json!({ "module": module, "version": version, "page_count": count, "reused": placement.reused, "page_order": placement.page_order })
                })
                .collect();
            let human = module_import_summary(&filename, page_count, module_count, reused, &auto_index);
            let v = json!({
                "modules": modules,
                "page_count": page_count,
                "index_id": auto_index.index_id,
                "index_name": auto_index.index_name,
                "index_warning": auto_index.warning,
                "index_failure_id": auto_index.failure_id,
                "duplicate": report.matched,
            });
            out.data(&v, human);
            Ok(0)
        }
        _ => unreachable!(),
    }
}

/// 链接领取的本地落点（`qimu link claim --import` 调用）：
/// 领取到的分享包按 canonical 普通导入进本机库——逐块新建
/// 模块落正式版 + 自动建索引（线 I-6 起改走 canonical 链；
/// 旧 import_blocks 已随批次 1 删除清单退役）。
pub fn import_package(
    library: &Option<String>,
    json_out: bool,
    filename: &str,
    bytes: &[u8],
    folder: Option<String>,
) -> Result<i32, String> {
    let out = Out { json: json_out };
    let mut ctx = LibCtx::open(library)?;
    let gid = ctx.default_group_id.clone();
    let author = ctx.author().to_string();
    let stem = deck_stem(filename);
    let store = &mut ctx.store;
    let opened = store.open_module_import(bytes, None, filename)?;
    let plan = opened.plan.clone();
    let landed = store.commit_module_import_new_modules(
        &opened,
        &plan,
        bytes,
        &stem,
        &gid,
        folder.as_deref().unwrap_or(""),
    )?;
    let page_count: usize = landed.iter().map(|(_, _, n, _, _)| *n).sum();
    let auto_index = store.build_import_auto_index(&landed, filename, &stem, &author, &gid, "");
    let reused = landed.iter().filter(|item| item.4.reused).count();
    let human = module_import_summary(filename, page_count, landed.len() - reused, reused, &auto_index);
    let modules: Vec<Value> = landed
        .into_iter()
        .map(|(module, version, count, _language, placement)| {
            json!({ "module": module, "version": version, "page_count": count, "reused": placement.reused, "page_order": placement.page_order })
        })
        .collect();
    let v = json!({
        "modules": modules,
        "page_count": page_count,
        "index_id": auto_index.index_id,
        "index_name": auto_index.index_name,
        "index_warning": auto_index.warning,
        "index_failure_id": auto_index.failure_id,
    });
    out.data(&v, human);
    Ok(0)
}

fn module_import_summary(
    filename: &str,
    pages: usize,
    created: usize,
    reused: usize,
    index: &qimu_core::import::ImportAutoIndexOutcome,
) -> String {
    let mut text = format!("已导入 {filename}：{pages} 页 → 新建 {created} 个模块，复用 {reused} 个版本");
    if let Some(name) = &index.index_name {
        text.push_str(&format!(" · 索引 {name}"));
    }
    if let Some(warning) = &index.warning {
        text.push_str(&format!(" · 索引警告：{warning}"));
    }
    text
}

// ---------------- 二期：渲染 ----------------

/// 与客户端 local_store::thumb_cache_dir 同一布局。
fn thumb_cache_dir(root: &Path, key: &str) -> PathBuf {
    root.join("thumbs").join("deckcraft-v2").join(key)
}

/// 一个页面的缩略图落缓存（0.png）：canonical 页面取其实体
/// 内容包（单页包，渲染整包），这是唯一的来源——旧页实体表的
/// 回落已随桥拆除退役（六阶段线 R13、裁定 D8：桥页存量弃置），
/// 无 canonical 内容记录即无实体包报错。旧懒导入的底稿渲染路径
/// 已随其链退役（六阶段批次 1）。`_out` 是历史参数（原底稿路径
/// 的单页 PNG 落点），为兼容调用方保留签名、现不再使用。
fn render_page_thumb(ctx: &LibCtx, page_id: &str, _out: Option<&str>) -> Result<PathBuf, String> {
    let store = &ctx.store;
    let cache_dir = thumb_cache_dir(&ctx.root, page_id);
    let cached = qimu_render::epoch_dir(&cache_dir).join("0.png");
    if qimu_render::read_cached_png(&cached).is_some() {
        return Ok(cached);
    }
    let pkg = store.get_module_page_content(page_id)?;
    match pkg {
        // No content package anywhere: the page never landed
        // as an entity (the legacy lazy import's deck-backing
        // fallback retired with its chain, phase 6 batch 1).
        None => Err("页无实体包".to_string()),
        Some(bytes) => {
            qimu_render::render_frag_thumbs(&bytes, &cache_dir)?;
            if qimu_render::read_cached_png(&cached).is_some() {
                Ok(cached)
            } else {
                Err("渲染未产出缩略图".to_string())
            }
        }
    }
}

fn render_cmd(ctx: &LibCtx, out: &Out, cmd: RenderCmd) -> Result<i32, String> {
    let store = &ctx.store;
    match cmd {
        RenderCmd::ThumbsVersion { version } => {
            // Canonical（线 I-6）：版本各语言组的页面逐个按其实体
            // 内容包渲染（render_page_thumb 先查 canonical 内容）。
            // 同一实体被多组引用时逐引用各渲一份（缓存同键，后渲
            // 命中缓存）。
            let ver = store
                .get_module_version(&version)?
                .ok_or_else(|| "版本不存在".to_string())?;
            let mut rendered: Vec<String> = Vec::new();
            let mut total = 0usize;
            let mut skipped = 0usize;
            for language in store.list_module_languages(&version)? {
                for page in store.list_module_pages(&version, &language.language)? {
                    total += 1;
                    match render_page_thumb(ctx, &page.id, None) {
                        Ok(p) => rendered.push(p.to_string_lossy().into_owned()),
                        Err(e) if e.contains("页无实体包") => skipped += 1,
                        Err(e) => return Err(e),
                    }
                }
            }
            let human = format!(
                "版本 {}：{} 页，已渲染/已缓存 {}，跳过无实体包 {}",
                version,
                total,
                rendered.len(),
                skipped
            );
            out.data(
                &json!({ "version": version, "module_id": ver.module_id, "pages": total, "rendered": rendered, "skipped_no_package": skipped }),
                human,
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
/// detail["materials"] + 材料树 + 文件 blob + 每材料演示包）
/// 按客户端 pd_cache_product 同一口径落库——id 必须与请求
/// 一致且 origin 必须为 admin，否则拒绝。PPT 引用指向服务器
/// 库的 id，靠每材料演示包在本机重建（跨库引用线）；落库后
/// 跑完整性检查，打不开的材料明示而不是报全好。
pub fn land_product_snapshot(
    library: &Option<String>,
    json_out: bool,
    id: &str,
    detail: &Value,
) -> Result<i32, String> {
    let out = Out { json: json_out };
    let mut ctx = LibCtx::open(library)?;
    let p: qimu_core::store::ProductRec =
        serde_json::from_value(detail["product"].clone())
            .map_err(|e| format!("产品快照解析失败：{e}"))?;
    let ms: Vec<qimu_core::store::ProductMaterialRec> =
        serde_json::from_value(detail["materials"].clone())
            .map_err(|e| format!("产品材料解析失败：{e}"))?;
    let folders: Vec<qimu_core::store::ProductMaterialFolderRec> =
        serde_json::from_value(detail["material_folders"].clone())
            .unwrap_or_default();
    if p.id != id {
        return Err("服务器返回的产品 id 与请求不一致".into());
    }
    if p.origin != "admin" {
        return Err("只有服务器下发的产品可以缓存到本地".into());
    }
    let decode_map = |key: &str| -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut rows = Vec::new();
        if let Some(map) = detail.get(key).and_then(Value::as_object) {
            for (k, data) in map {
                let bytes = data
                    .as_str()
                    .and_then(|d| {
                        base64::engine::general_purpose::STANDARD
                            .decode(d)
                            .ok()
                    })
                    .ok_or_else(|| "缓存数据损坏".to_string())?;
                rows.push((k.clone(), bytes));
            }
        }
        Ok(rows)
    };
    let blobs = decode_map("blobs")?;
    let material_decks = decode_map("material_decks")?;
    let landed = ctx.store.import_product_snapshot_full(
        &p,
        &ms,
        &folders,
        &blobs,
        &material_decks,
    )?;
    let issues = ctx.store.product_material_issues(&landed.id)?;
    let mut data = val(&landed);
    data["material_issues"] =
        serde_json::to_value(&issues).unwrap_or(Value::Null);
    out.data(
        &data,
        if issues.is_empty() {
            format!(
                "已缓存产品 {} · {}（{} 个材料）",
                landed.id,
                landed.name,
                ms.len()
            )
        } else {
            format!(
                "已缓存产品 {} · {}（{} 个材料，其中 {} 个在本机打不开）",
                landed.id,
                landed.name,
                ms.len(),
                issues.len()
            )
        },
    );
    Ok(0)
}

// ---------------- 二期：投稿包构建 ----------------

/// 投稿包构建（`qimu submissions create` 调用）：源是本机库
/// 的 module index（canonical），组包走 core 的
/// `Store::build_module_index_submission_package`（line
/// XM0，与客户端投稿对话框同一条组包路）——冻结提交的选
/// 法沿统一口径：钉板优先、无钉板用调用方给的 commit、再
/// 无取 main 头；条目走统一解析链，每个解析版本整版全语
/// 言组入包，产 format 2 清单＋按 content_hash 的文件集
/// （哈希→base64 的线形在本函数转）。返回 (manifest, files)。
/// 旧 index 家族源解析（get_index/list_tags/get_commit/
/// resolve_entry_version → 旧 build_canon_submission_package）
/// 随 line XM3 退役（XL 点名项 3 结案）；投稿命令长期保留
/// （D9），组包恒 format 2、落地侧拒收非 2 的实证不变。
pub fn build_submission_package(
    library: &Option<String>,
    index_id: &str,
    commit_id: Option<&str>,
) -> Result<(Value, Value), String> {
    let ctx = LibCtx::open(library)?;
    let (manifest, files) = ctx
        .store
        .build_module_index_submission_package(index_id, commit_id)?;
    let files = files
        .into_iter()
        .map(|(hash, bytes)| {
            (
                hash,
                Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes)),
            )
        })
        .collect::<serde_json::Map<_, _>>();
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

// ---------------- 线 I-6 测试 ----------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_destinations_do_not_hide_a_legacy_library_before_gui_migration() {
        let root = std::env::temp_dir().join(format!(
            "qimu-cli-home-{}-{}", std::process::id(), qimu_core::auth::now_ms()
        ));
        std::fs::create_dir(&root).unwrap();
        let legacy = root.join("legacy");
        let default = root.join("default");
        let custom = root.join("custom");
        for dir in [&legacy, &default, &custom] {
            std::fs::create_dir(dir).unwrap();
        }
        std::fs::write(legacy.join("bootstrap.json"), "{}").unwrap();
        assert_eq!(existing_data_root(&default, &legacy, None), legacy);
        assert_eq!(existing_data_root(&default, &legacy, Some(&custom)), legacy);
        assert!(!dir_has_content(&default));
        std::fs::write(default.join("bootstrap.json"), "{}").unwrap();
        assert_eq!(existing_data_root(&default, &legacy, Some(&custom)), default);
        std::fs::write(custom.join("bootstrap.json"), "{}").unwrap();
        assert_eq!(existing_data_root(&default, &legacy, Some(&custom)), custom);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 条目简式：fixed 带显式语言不读库即可构造；坏简式先报错。
    #[test]
    fn entry_specs_build_fixed_entries_and_reject_bad_shapes() {
        let root = std::env::temp_dir().join(format!("qimu-i6-specs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        let entries =
            parse_entry_specs(&store, &Some("fixed:ver-1:en".to_string()), &None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version_id, "ver-1");
        assert_eq!(entries[0].language, "en");
        assert_eq!(entries[0].policy_json, "{\"mode\":\"locked\"}");
        let bad = parse_entry_specs(&store, &Some("sideways:ver-1".to_string()), &None);
        assert!(bad.is_err());
        let via_json = parse_entry_specs(
            &store,
            &None,
            &Some(
                "[{\"version_id\":\"v9\",\"language\":\"zh\",\"policy_json\":\"{\\\"mode\\\":\\\"latest\\\"}\",\"entry_json\":\"{}\"}]"
                    .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(via_json.len(), 1);
        assert_eq!(via_json[0].version_id, "v9");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 锁统一回归：打开库只写实例登记、绝不写 `qimu-local.lock`；
    /// 两个上下文同进程共存（旧独占锁下第二个打开会被拒——本
    /// 进程同 pid 虽走 stale 自愈，但登记面不得再出现锁文件）；
    /// 上下文全部析构后登记文件随之消失。
    #[test]
    fn lib_open_registers_instance_and_never_writes_the_retired_lock() {
        let root = std::env::temp_dir().join(format!("qimu-i6-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = Some(root.to_string_lossy().into_owned());
        let reg_dir = root.join("qimu-instances");
        {
            let _ctx1 = LibCtx::open(&lib).unwrap();
            let _ctx2 = LibCtx::open(&lib).unwrap();
            assert!(
                !root.join("qimu-local.lock").exists(),
                "the retired exclusive lock must never be written"
            );
            let regs: Vec<_> = std::fs::read_dir(&reg_dir)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().map(|x| x == "reg").unwrap_or(false))
                .collect();
            // One registration file per (pid, start-second): the
            // two opens may straddle a second boundary and leave
            // two files -- both are this process's, and both are
            // removed on drop (asserted below).
            assert!(!regs.is_empty(), "the open registered this process");
            for reg in &regs {
                let text = std::fs::read_to_string(reg.path()).unwrap();
                assert!(text.starts_with(&std::process::id().to_string()));
            }
        }
        assert!(
            !reg_dir.exists() || std::fs::read_dir(&reg_dir).unwrap().next().is_none(),
            "registration is removed when the last context drops"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
