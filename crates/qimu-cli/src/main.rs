//! qimu CLI — functionally equivalent to the GUI across all operations
//! (spec §4.4): fully non-interactive, JSON in/out, stable IDs and exit
//! codes (0 ok · 1 error · 2 completed with conflicts/pending items).
//! It runs under a logged-in account with that account's group
//! permissions — it is not a bypass.

use base64::Engine;
use clap::{Parser, Subcommand};
use qimu_core::manifest::{read_deck_id, read_manifest, Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store_media::ExportImageQuality;
use serde_json::{json, Value};
use std::process::ExitCode;

mod connect;
mod lan;
mod local;

#[derive(Parser)]
#[command(name = "qimu", version, about = "启幕 PPT 管理器 CLI")]
struct Cli {
    /// Server base URL (default: $QIMU_SERVER or http://127.0.0.1:8730).
    #[arg(long, global = true)]
    server: Option<String>,
    /// JSON output. The REST face always prints JSON (no-op there);
    /// the local `lib` face defaults to human-readable text and
    /// switches to JSON with this flag.
    #[arg(long, global = true)]
    json: bool,
    /// Local face only: library directory override. Default resolution
    /// Follows bootstrap.json data_dir, then $QIMU_CLIENT_DATA_DIR, then the standard library.
    #[arg(long, global = true)]
    library: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Log in and store the session token in the data root's session.json.
    Login {
        username: String,
        password: String,
    },
    Logout,
    Me,
    /// Operations on a single .pptx file (local + update flow).
    Deck {
        #[command(subcommand)]
        cmd: DeckCommand,
    },
    /// Import a deck (canonical chain): open on the server, then
    /// commit the (possibly adjusted) plan — one new module per
    /// block plus the auto-index; --module lands the whole deck
    /// as new formal versions of an existing module instead.
    Import {
        path: String,
        #[arg(long)]
        module: Option<String>,
        #[arg(long)]
        lang: Option<String>,
        /// Plan JSON array [{name, pages:[0-based], form, lang}];
        /// default: the open's default plan (section blocks).
        #[arg(long)]
        blocks: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        index_folder: Option<String>,
    },
    /// Open a deck on the server without importing: prints the
    /// page plan, the default block plan and the whole-deck
    /// duplicate verdict (canonical module-imports/open).
    ImportPropose {
        path: String,
        #[arg(long)]
        lang: Option<String>,
    },
    /// Canonical modules (local face: `qimu lib modules …`).
    Modules {
        #[command(subcommand)]
        cmd: ModulesCommand,
    },
    /// Canonical module versions (local face: `qimu lib versions …`).
    Versions {
        #[command(subcommand)]
        cmd: ModuleVersionsCommand,
    },
    /// Canonical module indexes (local face: `qimu lib indexes …`).
    Indexes {
        #[command(subcommand)]
        cmd: IndexesCommand,
    },

    Org {
        #[command(subcommand)]
        cmd: OrgCommand,
    },
    Groups,
    Grants {
        #[command(subcommand)]
        cmd: GrantsCommand,
    },
    Folders {
        #[command(subcommand)]
        cmd: FoldersCommand,
    },
    Attachments {
        #[command(subcommand)]
        cmd: AttachmentsCommand,
    },
    Showroom {
        #[command(subcommand)]
        cmd: ShowroomCommand,
    },
    /// Custom groups (custom teams, §7.7).
    Teams {
        #[command(subcommand)]
        cmd: TeamsCommand,
    },
    /// Share a showroom item or assembly to a user / department / team.
    Share {
        /// showroom | assembly
        item_kind: String,
        item_id: String,
        #[arg(long)]
        to_user: Option<String>,
        #[arg(long)]
        to_dept: Option<String>,
        #[arg(long)]
        to_team: Option<String>,
        /// 群组分享有效期（天）：长期=0 / 1 / 5 / 7 / 30，与界面
        /// 预设一致；只对群组（--to-team）生效，其余目标忽略。
        #[arg(long)]
        valid_days: Option<i64>,
    },
    /// Shares addressed to me (direct + my departments).
    Inbox {
        #[command(subcommand)]
        cmd: Option<InboxCommand>,
    },
    /// My library (references I accepted).
    Library {
        #[command(subcommand)]
        cmd: Option<LibraryCommand>,
    },
    /// 本地库直开面（零网络）：与客户端共用 qimu-core、同一本地库、
    /// 同一套写规则；组织侧的服务器命令仍走上面各命令。
    Lib {
        #[command(subcommand)]
        cmd: local::LibCommand,
    },
    /// 分享真链接（令牌通道）：建链 / 解析 / 领取。
    Link {
        #[command(subcommand)]
        cmd: LinkCommand,
    },
    /// 用分享码解析一份群组/定向分享（只看摘要，不领取）。
    Resolve {
        /// 8 位分享码。
        code: String,
    },
    /// 服务器产品：下发列表（products2 端点）。
    Products {
        #[command(subcommand)]
        cmd: ProductsCommand,
    },
    /// 投稿 / 审批 / 落地编排（与界面投稿链同一 REST）。
    Submissions {
        #[command(subcommand)]
        cmd: SubmissionsCommand,
    },
    /// 本地迁移（企业订阅功能）：发起 / 接收 / 会话与待落地状态。
    Migrate {
        #[command(subcommand)]
        cmd: MigrateCommand,
    },
    /// 企业订阅状态（GET /v1/enterprise/status）。
    Entitlements {
        #[command(subcommand)]
        cmd: EntitlementsCommand,
    },
    /// 局域网分享（UDP 47616 / TCP 47617，与客户端同一协议）。
    Lan {
        #[command(subcommand)]
        cmd: LanCommand,
    },
    /// 驱动正在运行的客户端（本地控制口，只读+导航；客户端未运行时明确报错）。
    Connect {
        #[command(subcommand)]
        cmd: ConnectCommand,
    },
    /// Show or set the offline-cache policy (set: super admin).
    CachePolicy {
        #[arg(long, value_parser = ["allow", "manual", "forbid"])]
        mode: Option<String>,
        #[arg(long)]
        max_mb: Option<i64>,
    },
    /// Show the AI-translation glossary, or replace it from a JSON file
    /// (array of {"src","dst"}).
    Glossary {
        #[arg(long)]
        set: Option<String>,
    },
    /// Set personal profile fields (key=value, repeatable).
    Profile {
        #[arg(long = "set")]
        set: Vec<String>,
    },
    /// Set company public-profile fields (super admin; key=value).
    CompanyProfile {
        #[arg(long = "set")]
        set: Vec<String>,
    },
    /// PowerPoint COM bridge (Windows; §4.3).
    Bridge {
        #[command(subcommand)]
        cmd: BridgeCommand,
    },
}

#[derive(Subcommand)]
enum BridgeCommand {
    /// Report whether PowerPoint is running and which deck is open.
    Status,
}

#[derive(Subcommand)]
enum DeckCommand {
    Info {
        path: String,
    },
    SplitVerify {
        path: String,
    },
    /// Print the embedded manifest of a managed deck (when an
    /// editor stripped the embedded copies and only the deck-id
    /// token survives, the local export ledger restores it).
    Manifest {
        path: String,
    },
    /// Compare the deck's manifest against what its source index
    /// resolves to NOW in the local library — entries missing
    /// from the file, changed, or no longer in the index.
    /// Exit 2 when differences exist.
    Check {
        path: String,
        /// Resolve entries for this content language (default: the
        /// library's base-language chain, as at export).
        #[arg(long)]
        lang: Option<String>,
    },
    /// Accept the current resolution IN PLACE: the same file at
    /// the same path is synced surgically — only the ranges the
    /// check names are touched; locally modified ranges are kept
    /// and reported as conflicts. Exit 2 if conflicts remain.
    Apply {
        path: String,
        #[arg(long)]
        lang: Option<String>,
    },
}

#[derive(Subcommand)]
enum ModulesCommand {
    List,
    Get { id: String },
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
    Update {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
    },
    Merge {
        #[arg(long)]
        source: String,
        #[arg(long)]
        target: String,
    },
}

#[derive(Subcommand)]
enum ModuleVersionsCommand {
    /// A module's record + version list.
    List { module: String },
    Get { id: String },
    Pages {
        id: String,
        #[arg(long)]
        lang: String,
    },
    Create { module: String },
    /// Copy a version as a new draft (default target: its own
    /// module, resolved through the version record).
    Copy {
        id: String,
        #[arg(long)]
        to_module: Option<String>,
    },
    Formalize {
        id: String,
        #[arg(long, default_value = "patch")]
        inc: String,
    },
    /// Delete versions (to the recycle bin), one DELETE each.
    Delete { ids: Vec<String> },
    TrashList { module: String },
    Restore { id: String },
    /// Purge versions from the recycle bin, one POST each.
    Purge { ids: Vec<String> },
    Merge {
        #[arg(long)]
        subject: String,
        #[arg(long)]
        consumed: Vec<String>,
    },
    Reorder {
        module: String,
        #[arg(long)]
        moved: String,
        #[arg(long)]
        order: String,
    },
}

#[derive(Subcommand)]
enum IndexesCommand {
    List,
    Get { id: String },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        group: Option<String>,
    },
    /// Branch-head entries: resolved for --lang (or the base
    /// fallback chain); --stored prints the stored rows instead.
    Entries {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        stored: bool,
    },
    /// Commit entries: --entries-json carries the full
    /// ModuleIndexEntry array (the simple latest:/fixed: specs
    /// need a store to anchor, so they exist on the lib face).
    Commit {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        message: Option<String>,
        #[arg(long)]
        entries_json: String,
    },
    Commits {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
    },
    Branches { id: String },
    CreateBranch {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        from: Option<String>,
    },
    Publish {
        id: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        commit: Option<String>,
    },
    Pins {
        id: String,
        #[arg(long)]
        lang: Option<String>,
    },
    ClearPins { id: String },
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// Delete an index (moves it to the recycle bin,
    /// restorable; ruling 2026-12-21).
    Delete { id: String },
    /// Assemble + download the index deck (server export route).
    Export {
        id: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        lang: Option<String>,
        /// Image quality: original, 150, or 220.
        #[arg(long, default_value = "original", value_parser = local::parse_image_quality_arg)]
        image_quality: ExportImageQuality,
        #[arg(short, long)]
        out: String,
    },
}


#[derive(Subcommand)]
enum OrgCommand {
    Show,
    AddDept {
        #[arg(long)]
        name: String,
        #[arg(long)]
        parent: Option<String>,
    },
    AddUser {
        #[arg(long)]
        username: String,
        #[arg(long)]
        display_name: String,
        #[arg(long)]
        password: String,
        #[arg(long)]
        dept: Option<String>,
        #[arg(long)]
        role: Option<String>,
    },
    Disable {
        id: String,
        #[arg(long)]
        enable: bool,
    },
}

#[derive(Subcommand)]
enum GrantsCommand {
    List,
    Add {
        #[arg(long)]
        group: String,
        #[arg(long)]
        subject_type: String,
        #[arg(long)]
        subject_id: String,
        #[arg(long)]
        capability: String,
    },
}

#[derive(Subcommand)]
enum FoldersCommand {
    List,
    Add {
        #[arg(long)]
        name: String,
        #[arg(long)]
        parent: Option<String>,
    },
    Rename {
        id: String,
        #[arg(long)]
        name: String,
    },
    /// Delete an empty folder (server refuses non-empty ones).
    Delete {
        id: String,
    },
    /// Designate the folder's main index (omit --index to clear).
    SetMain {
        id: String,
        #[arg(long)]
        index: Option<String>,
    },
}

#[derive(Subcommand)]
enum AttachmentsCommand {
    Add {
        #[arg(long)]
        parent_type: String,
        #[arg(long)]
        parent_id: String,
        #[arg(long)]
        file: String,
    },
    List {
        #[arg(long)]
        parent_id: String,
    },
    Get {
        id: String,
        #[arg(short, long)]
        out: String,
    },
}

#[derive(Subcommand)]
enum ShowroomCommand {
    List {
        #[arg(long)]
        state: Option<String>,
    },
    Export {
        id: String,
        #[arg(long, default_value = "personal")]
        kind: String,
        /// Image quality: original, 150, or 220.
        #[arg(long, default_value = "original", value_parser = local::parse_image_quality_arg)]
        image_quality: ExportImageQuality,
        #[arg(short, long)]
        out: String,
    },
}

#[derive(Subcommand)]
enum TeamsCommand {
    List,
    Create { name: String },
    AddMember { id: String, user_id: String },
    RemoveMember { id: String, user_id: String },
}

#[derive(Subcommand)]
enum InboxCommand {
    /// Save a received share into my library.
    Accept {
        share_id: String,
        #[arg(long)]
        folder: Option<String>,
    },
}

#[derive(Subcommand)]
enum LibraryCommand {
    Remove { id: String },
}

#[derive(Subcommand)]
enum LinkCommand {
    /// 上传一个分享包文件，换取真链接（qimu://s/<令牌>，30 天有效）。
    Create {
        #[arg(long)]
        file: String,
        /// deck | index | version | pages | product
        #[arg(long)]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// 只看摘要，不下载（令牌可为完整链接或裸令牌）。
    Resolve { token: String },
    /// 领取分享包：--out 写成文件，或 --import 直接导入本地库。
    Claim {
        token: String,
        #[arg(short, long)]
        out: Option<String>,
        #[arg(long)]
        import: bool,
        /// --import 时的目标文件夹。
        #[arg(long)]
        folder: Option<String>,
    },
}

#[derive(Subcommand)]
enum ProductsCommand {
    /// 拉取服务器下发的产品列表（GET /v1/products/dispatched）。
    Dispatched,
    /// 缓存一个下发产品到本地库（R+L：先拉快照，再按客户端
    /// cache 路由同一口径落库）。
    Cache { id: String },
}

#[derive(Subcommand)]
enum SubmissionsCommand {
    /// 投稿列表：--mine 只看自己的；--state 按状态过滤。
    List {
        #[arg(long)]
        mine: bool,
        #[arg(long)]
        state: Option<String>,
    },
    /// 看一份投稿的清单（GET /v1/submissions/{id}/manifest）。
    Get { id: String },
    /// 建投稿：本地构建投稿包（module index，canonical
    /// 组包）后一次 POST 提交。冻结提交缺省钉板优先、
    /// 无钉板取 main 头，--commit 显式指定（钉板在时仍以
    /// 钉板为准）。--folder/--scope 随包旅行，落地时服务
    /// 端按名归夹、按范围定可见。
    Create {
        /// Module index id（canonical 索引；旧 index＋发布
        /// 标签的源解析已随 XM3 退役）。
        #[arg(long)]
        index: String,
        #[arg(long)]
        commit: Option<String>,
        #[arg(long)]
        title: String,
        #[arg(long)]
        intro: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        supersedes: Option<String>,
        /// 落地归夹的文件夹名（服务端按名解析，未命中落
        /// 未分类）。
        #[arg(long)]
        folder: Option<String>,
        /// 公开范围（org_public / parent_org / dept_sub /
        /// dept / group:<id>；缺省 org_public）。
        #[arg(long)]
        scope: Option<String>,
    },
    /// 通过并落地（super；land_submission 在服务端执行）。
    Land {
        id: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// 驳回（super；驳回理由必填，原文回传给投稿人）。
    Reject {
        id: String,
        #[arg(long)]
        note: String,
    },
    /// 撤回自己的待审投稿。破坏性，需 --yes。
    Withdraw {
        id: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum MigrateCommand {
    /// 发起迁移：打包本机库 → 建会话 → 打印链接 → 前台传输
    /// 直到对方落地确认（Ctrl-C 取消并结束会话）。
    Create,
    /// 接收迁移：--link 为迁移链接；--yes 为接收确认（先备份
    /// 本机库再接收），收到后生成待落地包，交换在下次启动
    /// 启幕客户端时执行（CLI 不执行交换）。
    Accept {
        #[arg(long)]
        link: String,
        #[arg(long)]
        yes: bool,
    },
    /// 查一个迁移会话的服务端状态。
    Status {
        #[arg(long)]
        session: String,
    },
    /// 查本机待落地包状态（migration-incoming 暂存）。
    LocalStatus,
}

#[derive(Subcommand)]
enum EntitlementsCommand {
    /// 企业订阅状态：subscribed + 各功能开关（migration/products）。
    Show,
}

#[derive(Subcommand)]
enum ConnectCommand {
    /// 客户端状态与当前页。
    Status,
    /// 列库内对象概要（kind：index | unit | deck）。
    List {
        kind: String,
    },
    /// 让客户端打开指定对象的详情（kind：index | unit | deck）。
    Open {
        kind: String,
        id: String,
    },
}

#[derive(Subcommand)]
enum LanCommand {
    /// 生成一个局域网分享并前台提供服务（Ctrl-C 结束）：
    /// --file 为分享包文件；--kind 缺省 deck。
    Offer {
        #[arg(long)]
        file: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    /// 按分享码解析（只看摘要，不领取；--save-pending 存一条
    /// 待接收记录，稍后 lan pending save 执行接收）。
    Resolve {
        code: String,
        #[arg(long)]
        save_pending: bool,
    },
    /// 按真链接解析（只看摘要，不领取）。
    ResolveLink {
        link: String,
        #[arg(long)]
        save_pending: bool,
    },
    /// 拉取：解析 → 校验 → 取回载荷；--out 写文件，
    /// --import 直接导入本地库（与 link claim --import 同口径）。
    Fetch {
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        link: Option<String>,
        #[arg(short, long)]
        out: Option<String>,
        #[arg(long)]
        import: bool,
        #[arg(long)]
        folder: Option<String>,
    },
    /// 待接收记录（与客户端同一存放位置）。
    Pending {
        #[command(subcommand)]
        cmd: LanPendingCommand,
    },
    /// 监听窗口内收集在线设备（缺省 3 秒）。
    Peers {
        #[arg(long)]
        secs: Option<u64>,
    },
}

#[derive(Subcommand)]
enum LanPendingCommand {
    List,
    /// 保存一条待接收记录（解析后 --yes 确认接收：重解析 →
    /// 校验 → 拉取 → 导入本地库；成功后记录清除；导入是增量
    /// 写入，不覆盖现有库）。
    Save {
        code: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        folder: Option<String>,
    },
    /// 删一条待接收记录。
    Remove {
        code: String,
    },
}

// ---------------- session / HTTP ----------------

fn session_path() -> std::path::PathBuf {
    // The session lives under the same per-user data root the
    // client resolves (see local::qimu_home — including its
    // Windows D-drive rule; the Audit2 X11 HOME/USERPROFILE
    // fallback lives there now).
    local::qimu_home().join("session.json")
}

fn load_session() -> Value {
    std::fs::read_to_string(session_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

fn save_session(v: &Value) {
    let p = session_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Atomic like every other state file in the workspace, and no
    // unwrap on the serialization (audit2 X11).
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    let _ = craft_atomic::atomic_write(&p, text.as_bytes());
}

struct Ctx {
    server: String,
    token: Option<String>,
}

impl Ctx {
    fn new(flag: &Option<String>) -> Ctx {
        let sess = load_session();
        let server = flag
            .clone()
            .or_else(|| std::env::var("QIMU_SERVER").ok())
            .or_else(|| {
                sess.get("server")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "http://127.0.0.1:8730".to_string());
        let token = sess
            .get("token")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        Ctx { server, token }
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        let url = format!("{}{}", self.server, path);
        let mut req = match method {
            "GET" => ureq::get(&url),
            "PUT" => ureq::put(&url),
            "PATCH" => ureq::patch(&url),
            "DELETE" => ureq::delete(&url),
            _ => ureq::post(&url),
        };
        if let Some(t) = &self.token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        let resp = match body {
            Some(b) => req.send_json(b),
            None => req.call(),
        };
        match resp {
            Ok(r) => r
                .into_json::<Value>()
                .map_err(|e| format!("响应解析失败: {e}")),
            Err(ureq::Error::Status(_, r)) => {
                let text = r.into_string().unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| {
                        v.get("error")
                            .and_then(|e| e.as_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or(text);
                Err(msg)
            }
            Err(e) => Err(format!("请求失败: {e}")),
        }
    }

    /// 迁移分片的字节 PUT（客户端 mig_put_chunk_call 同口径）：
    /// 90s 读超时（服务端窗口满时 hold 住等位），x-chunk-sha256 头。
    fn call_bytes_put(&self, path: &str, sha256: &str, bytes: &[u8]) -> Result<(), String> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(5))
            .timeout_read(std::time::Duration::from_secs(90))
            .build();
        let url = format!("{}{}", self.server, path);
        let mut req = agent.put(&url).set("x-chunk-sha256", sha256);
        if let Some(t) = &self.token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        match req.send_bytes(bytes) {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(_, r)) => Err(mig_http_error(r)),
            Err(e) => Err(format!("请求失败: {e}")),
        }
    }

    /// 迁移分片的字节 GET（客户端 mig_get_chunk_call 同口径）：
    /// 40s 读超时；Ok(None) = 204，长轮询窗口内无分片。
    /// 返回 (bytes, x-chunk-sha256 头)。
    fn call_bytes_get(&self, path: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(5))
            .timeout_read(std::time::Duration::from_secs(40))
            .build();
        let url = format!("{}{}", self.server, path);
        let mut req = agent.get(&url);
        if let Some(t) = &self.token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        use std::io::Read;
        match req.call() {
            Ok(r) => {
                if r.status() == 204 {
                    return Ok(None);
                }
                let sha = r.header("x-chunk-sha256").unwrap_or("").to_string();
                let mut buf = Vec::new();
                r.into_reader()
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("读取分片失败: {e}"))?;
                Ok(Some((buf, sha)))
            }
            Err(ureq::Error::Status(_, r)) => Err(mig_http_error(r)),
            Err(e) => Err(format!("请求失败: {e}")),
        }
    }
}

/// 迁移中继的业务错误串抽取（与客户端 mig_http_error 同形）。
fn mig_http_error(r: ureq::Response) -> String {
    let text = r.into_string().unwrap_or_default();
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or(text)
}

/// 迁移硬错误（门关/会话终结/身份拒绝）：与客户端 mig_hard_error
/// 同一组子串——硬错误立即停， transport 抖动才重试。
fn mig_hard_error(e: &str) -> bool {
    e.contains("未开启本地迁移")
        || e.contains("没有权限")
        || e.contains("不存在")
        || e.contains("不在传输状态")
        || e.contains("已过期")
        || e.contains("会话无效")
}

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

fn b64e(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64d(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| e.to_string())
}

fn read_deck(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("read {path}: {e}"))
}

// ---------------- deck manifest / check / apply (local family) ----------------

/// The deck's manifest: the embedded copy first; if an editor
/// stripped it on save, fall back to the deck-id token (core
/// keywords) + the local library's export ledger.
fn deck_manifest_local(library: &Option<String>, path: &str) -> Result<Manifest, String> {
    let bytes = read_deck(path)?;
    if let Some(m) = read_manifest(&bytes) {
        return Ok(m);
    }
    if let Some(deck_id) = read_deck_id(&bytes) {
        let lib = local::LibCtx::open(library)?;
        for rec in lib.store.list_exports(None)? {
            if rec.deck_id == deck_id && !rec.manifest_json.is_empty() {
                let m: Manifest =
                    serde_json::from_str(&rec.manifest_json).map_err(|e| e.to_string())?;
                eprintln!("（内嵌清单已被编辑器剥离，已凭文件中的 deck 标识从本地导出台账恢复清单）");
                return Ok(m);
            }
        }
    }
    Err("该文件没有内嵌清单（不是受管文件，或清单已被编辑器剥离且本地台账无此稿记录）".to_string())
}

/// What the file's source index resolves to NOW: the branch
/// head's entries, materialized through the same canonical
/// export material the export funnel consumes. Returns the
/// current manifest (the file's own deck identity, the head
/// commit as its source) and the current page packages grouped
/// per binding — each entry's speaker scripts written back into
/// its pages, mirroring the funnel's notes write-back.
fn deck_current_state(
    store: &qimu_core::store::Store,
    file_manifest: &Manifest,
    lang: Option<&str>,
) -> Result<(Manifest, Vec<Vec<Package>>), String> {
    let src = file_manifest
        .source
        .clone()
        .ok_or_else(|| "该文件不是由索引导出的受管文件（清单无来源信息）".to_string())?;
    let head = store
        .get_module_index_branch_head(&src.index_id, &src.branch)?
        .ok_or_else(|| "来源分支尚无提交".to_string())?;
    let entries = store.read_module_index_entries_resolved_for_language(&head, lang)?;
    let (pkgs, bindings, scripts) = store.canon_export_material(&entries)?;
    let mut grouped: Vec<Vec<Package>> = Vec::with_capacity(bindings.len());
    let mut cursor = 0usize;
    for (bi, b) in bindings.iter().enumerate() {
        let mut group = Vec::with_capacity(b.page_fps.len());
        for k in 0..b.page_fps.len() {
            let mut p = pkgs[cursor + k].clone();
            let script = scripts
                .get(bi)
                .and_then(|ss| ss.get(k))
                .cloned()
                .unwrap_or_default();
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut p, 0, &script);
            }
            group.push(p);
        }
        cursor += b.page_fps.len();
        grouped.push(group);
    }
    let current = Manifest {
        deck_id: file_manifest.deck_id.clone(),
        kind: file_manifest.kind.clone(),
        source: Some(SourceRef {
            index_id: src.index_id.clone(),
            branch: src.branch.clone(),
            commit_id: head,
            tag: src.tag.clone(),
        }),
        exported_ms: qimu_core::auth::now_ms(),
        // The current resolution is source-quality; the file's
        // own tier stays on the file manifest, not this one.
        image_quality: "original".to_string(),
        exported_page_fps: Vec::new(),
        bindings,
    };
    Ok((current, grouped))
}

fn deck_check(library: &Option<String>, path: &str, lang: Option<&str>) -> Result<i32, String> {
    let m = deck_manifest_local(library, path)?;
    let src = m
        .source
        .clone()
        .ok_or_else(|| "该文件不是由索引导出的受管文件（清单无来源信息）".to_string())?;
    let lib = local::LibCtx::open(library)?;
    if lib.store.get_module_index(&src.index_id)?.is_none() {
        print(&json!({
            "deck_id": m.deck_id, "status": "source_gone", "updates": []
        }));
        return Ok(2);
    }
    let (current, _pages) = deck_current_state(&lib.store, &m, lang)?;
    let diffs = qimu_core::manifest::diff_bindings(&m.bindings, &current.bindings);
    print(&json!({
        "deck_id": m.deck_id,
        "status": "ok",
        "index_id": src.index_id,
        "branch": src.branch,
        "exported_commit": src.commit_id,
        "head_commit": current.source.as_ref().map(|s| s.commit_id.clone()),
        "up_to_date": diffs.is_empty(),
        "updates": serde_json::to_value(&diffs).unwrap(),
    }));
    Ok(if diffs.is_empty() { 0 } else { 2 })
}

fn deck_apply(library: &Option<String>, path: &str, lang: Option<&str>) -> Result<i32, String> {
    let bytes = read_deck(path)?;
    let m = deck_manifest_local(library, path)?;
    let lib = local::LibCtx::open(library)?;
    let (current, grouped) = deck_current_state(&lib.store, &m, lang)?;
    if qimu_core::manifest::diff_bindings(&m.bindings, &current.bindings).is_empty() {
        print(&json!({
            "applied": [], "inserted": [], "removed": [], "conflicts": [],
            "note": "已是最新",
        }));
        return Ok(0);
    }
    let (out_bytes, report) =
        qimu_core::manifest::apply_manifest_update(&bytes, &m, &current, &grouped)?;
    // Atomic in-place write: same path, crash-safe replace via
    // craft-atomic — readers never see a partial file.
    craft_atomic::atomic_write(std::path::Path::new(path), &out_bytes)
        .map_err(|e| e.to_string())?;
    print(&json!({
        "applied": serde_json::to_value(&report.updated).unwrap(),
        "inserted": serde_json::to_value(&report.inserted).unwrap(),
        "removed": serde_json::to_value(&report.removed).unwrap(),
        "conflicts": serde_json::to_value(&report.conflicts).unwrap(),
        "path": path,
    }));
    Ok(if report.conflicts.is_empty() { 0 } else { 2 })
}

// ---------------- run ----------------

fn run() -> Result<i32, String> {
    let cli = Cli::parse();
    let ctx = Ctx::new(&cli.server);
    let library = cli.library.clone();
    match cli.command {
        Command::Login { username, password } => {
            let ctx2 = Ctx {
                server: ctx.server.clone(),
                token: None,
            };
            let r = ctx2.call(
                "POST",
                "/v1/auth/login",
                Some(json!({ "username": username, "password": password })),
            )?;
            let mut sess = load_session();
            sess["server"] = json!(ctx.server);
            sess["token"] = r.get("token").cloned().unwrap_or(Value::Null);
            save_session(&sess);
            print(&json!({ "ok": true, "user": r.get("user") }));
            Ok(0)
        }
        Command::Logout => {
            let _ = ctx.call("POST", "/v1/auth/logout", None);
            save_session(&json!({}));
            print(&json!({ "ok": true }));
            Ok(0)
        }
        Command::Me => {
            print(&ctx.call("GET", "/v1/me", None)?);
            Ok(0)
        }
        Command::Deck { cmd } => match cmd {
            DeckCommand::Info { path } => {
                let bytes = read_deck(&path)?;
                let pkg = Package::load(&bytes)?;
                let slides = pptx::slides(&pkg)?;
                print(&json!({
                    "path": path,
                    "bytes": bytes.len(),
                    "slide_count": slides.len(),
                    "package_fingerprint": pptx::package_fingerprint(&pkg),
                    "slides": slides,
                    "managed": read_manifest(&bytes).is_some(),
                    "deck_id": read_deck_id(&bytes),
                }));
                Ok(0)
            }
            DeckCommand::SplitVerify { path } => {
                let bytes = read_deck(&path)?;
                let pkg = Package::load(&bytes)?;
                let report = pptx::split_reassemble_verify(&pkg)?;
                print(&serde_json::to_value(&report).unwrap());
                if report.ok {
                    Ok(0)
                } else {
                    Err("verification failed".into())
                }
            }
            DeckCommand::Manifest { path } => {
                let m = deck_manifest_local(&library, &path)?;
                print(&serde_json::to_value(&m).unwrap());
                Ok(0)
            }
            DeckCommand::Check { path, lang } => deck_check(&library, &path, lang.as_deref()),
            DeckCommand::Apply { path, lang } => deck_apply(&library, &path, lang.as_deref()),
        },
        Command::ImportPropose { path, lang } => {
            let bytes = read_deck(&path)?;
            let filename = path.rsplit('/').next().unwrap_or(&path);
            print(&ctx.call(
                "POST",
                "/v1/module-imports/open",
                Some(json!({
                    "filename": filename,
                    "language": lang,
                    "data_base64": b64e(&bytes),
                })),
            )?);
            Ok(0)
        }
        Command::Import {
            path,
            module,
            lang,
            blocks,
            group,
            folder,
            index_folder,
        } => {
            let bytes = read_deck(&path)?;
            let filename = path.rsplit('/').next().unwrap_or(&path).to_string();
            let opened_resp = ctx.call(
                "POST",
                "/v1/module-imports/open",
                Some(json!({
                    "filename": filename,
                    "language": lang,
                    "data_base64": b64e(&bytes),
                })),
            )?;
            let opened = opened_resp
                .get("opened")
                .cloned()
                .ok_or("打开结果缺少 opened")?;
            let plan: Value = match &blocks {
                Some(s) => serde_json::from_str(s).map_err(|e| e.to_string())?,
                None => opened_resp
                    .get("plan")
                    .cloned()
                    .ok_or("打开结果缺少 plan")?,
            };
            let r = match &module {
                Some(module_id) => ctx.call(
                    "POST",
                    &format!("/v1/modules/{module_id}/import-pptx"),
                    Some(json!({
                        "filename": filename,
                        "data_base64": b64e(&bytes),
                        "opened": opened,
                        "plan": plan,
                    })),
                )?,
                None => ctx.call(
                    "POST",
                    "/v1/module-imports/commit",
                    Some(json!({
                        "filename": filename,
                        "data_base64": b64e(&bytes),
                        "opened": opened,
                        "plan": plan,
                        "group_id": group,
                        "folder_id": folder,
                        "index_folder_id": index_folder,
                    })),
                )?,
            };
            print(&r);
            Ok(0)
        }

        Command::Modules { cmd } => {
            match cmd {
                ModulesCommand::List => print(&ctx.call("GET", "/v1/modules", None)?),
                ModulesCommand::Get { id } => {
                    print(&ctx.call("GET", &format!("/v1/modules/{id}"), None)?)
                }
                ModulesCommand::Create {
                    name,
                    description,
                    folder,
                    group,
                } => print(&ctx.call(
                    "POST",
                    "/v1/modules",
                    Some(json!({
                        "name": name,
                        "description": description,
                        "folder_id": folder,
                        "group_id": group,
                    })),
                )?),
                ModulesCommand::Update {
                    id,
                    name,
                    description,
                } => print(&ctx.call(
                    "PUT",
                    &format!("/v1/modules/{id}"),
                    Some(json!({ "name": name, "description": description })),
                )?),
                ModulesCommand::Merge { source, target } => print(&ctx.call(
                    "POST",
                    "/v1/modules/merge",
                    Some(json!({ "source_module_id": source, "target_module_id": target })),
                )?),
            }
            Ok(0)
        }

        Command::CachePolicy { mode, max_mb } => {
            if mode.is_none() && max_mb.is_none() {
                print(&ctx.call("GET", "/v1/settings/cache-policy", None)?);
            } else {
                let cur = ctx.call("GET", "/v1/settings/cache-policy", None)?;
                print(&ctx.call(
                    "PUT",
                    "/v1/settings/cache-policy",
                    Some(json!({
                        "mode": mode.as_deref().or_else(|| cur["mode"].as_str()),
                        "max_mb": max_mb.unwrap_or_else(|| cur.get("max_mb").and_then(|v| v.as_i64()).unwrap_or(500)),
                    })),
                )?);
            }
            Ok(0)
        }
        Command::Glossary { set } => {
            if let Some(file) = set {
                let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                let pairs: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                print(&ctx.call(
                    "PUT",
                    "/v1/settings/glossary",
                    Some(json!({ "pairs": pairs })),
                )?);
            } else {
                print(&ctx.call("GET", "/v1/settings/glossary", None)?);
            }
            Ok(0)
        }
        Command::Versions { cmd } => {
            match cmd {
                ModuleVersionsCommand::List { module } => {
                    print(&ctx.call("GET", &format!("/v1/modules/{module}"), None)?)
                }
                ModuleVersionsCommand::Get { id } => {
                    print(&ctx.call("GET", &format!("/v1/module-versions/{id}"), None)?)
                }
                ModuleVersionsCommand::Pages { id, lang } => print(&ctx.call(
                    "GET",
                    &format!("/v1/module-versions/{id}/pages?language={lang}"),
                    None,
                )?),
                ModuleVersionsCommand::Create { module } => print(&ctx.call(
                    "POST",
                    &format!("/v1/modules/{module}/versions"),
                    Some(json!({ "kind": "draft" })),
                )?),
                ModuleVersionsCommand::Copy { id, to_module } => {
                    let target = match to_module {
                        Some(m) => m,
                        None => {
                            let rec = ctx.call(
                                "GET",
                                &format!("/v1/module-versions/{id}"),
                                None,
                            )?;
                            rec.get("version")
                                .and_then(|v| v.get("module_id"))
                                .and_then(|v| v.as_str())
                                .ok_or("版本记录缺少 module_id")?
                                .to_string()
                        }
                    };
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/modules/{target}/versions/copy"),
                        Some(json!({ "source_version_id": id })),
                    )?)
                }
                ModuleVersionsCommand::Formalize { id, inc } => {
                    if !matches!(inc.as_str(), "patch" | "minor" | "major") {
                        return Err(format!("增量无效：{inc}（patch | minor | major）"));
                    }
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/module-versions/{id}/formalize"),
                        Some(json!({ "increment": inc })),
                    )?)
                }
                ModuleVersionsCommand::Delete { ids } => {
                    let mut deleted = Vec::new();
                    for id in &ids {
                        ctx.call("DELETE", &format!("/v1/module-versions/{id}"), None)?;
                        deleted.push(id.clone());
                    }
                    print(&json!({ "ok": true, "deleted": deleted }));
                }
                ModuleVersionsCommand::TrashList { module } => print(&ctx.call(
                    "GET",
                    &format!("/v1/modules/{module}/trashed-versions"),
                    None,
                )?),
                ModuleVersionsCommand::Restore { id } => print(&ctx.call(
                    "POST",
                    &format!("/v1/module-versions/{id}/restore"),
                    Some(json!({})),
                )?),
                ModuleVersionsCommand::Purge { ids } => {
                    let mut purged = Vec::new();
                    for id in &ids {
                        ctx.call(
                            "POST",
                            &format!("/v1/module-versions/{id}/purge"),
                            Some(json!({})),
                        )?;
                        purged.push(id.clone());
                    }
                    print(&json!({ "ok": true, "purged": purged }));
                }
                ModuleVersionsCommand::Merge { subject, consumed } => print(&ctx.call(
                    "POST",
                    "/v1/module-versions/merge",
                    Some(json!({
                        "subject_version_id": subject,
                        "consumed_version_ids": consumed,
                    })),
                )?),
                ModuleVersionsCommand::Reorder {
                    module,
                    moved,
                    order,
                } => {
                    let ids: Vec<&str> = order
                        .split(',')
                        .map(|t| t.trim())
                        .filter(|t| !t.is_empty())
                        .collect();
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/modules/{module}/versions/reorder"),
                        Some(json!({
                            "moved_version_id": moved,
                            "ordered_version_ids": ids,
                        })),
                    )?)
                }
            }
            Ok(0)
        }

        Command::Indexes { cmd } => {
            match cmd {
                IndexesCommand::List => {
                    print(&ctx.call("GET", "/v1/module-indexes", None)?)
                }
                IndexesCommand::Get { id } => {
                    print(&ctx.call("GET", &format!("/v1/module-indexes/{id}"), None)?)
                }
                IndexesCommand::Create {
                    name,
                    folder,
                    group,
                } => print(&ctx.call(
                    "POST",
                    "/v1/module-indexes",
                    Some(json!({
                        "name": name,
                        "folder_id": folder,
                        "group_id": group,
                    })),
                )?),
                IndexesCommand::Entries {
                    id,
                    branch,
                    lang,
                    stored,
                } => {
                    let q = lang
                        .as_ref()
                        .map(|l| format!("?language={l}"))
                        .unwrap_or_default();
                    let r = ctx.call(
                        "GET",
                        &format!("/v1/module-indexes/{id}/branches/{branch}{q}"),
                        None,
                    )?;
                    if stored {
                        let rows = r
                            .get("stored_entries")
                            .cloned()
                            .unwrap_or(json!([]));
                        print(&json!({
                            "branch": branch,
                            "head": r.get("head"),
                            "entries": rows,
                        }));
                    } else {
                        print(&r);
                    }
                }
                IndexesCommand::Commit {
                    id,
                    branch,
                    message,
                    entries_json,
                } => {
                    let entries: Value =
                        serde_json::from_str(&entries_json).map_err(|e| e.to_string())?;
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/module-indexes/{id}/branches/{branch}/commits"),
                        Some(json!({ "message": message, "entries": entries })),
                    )?)
                }
                IndexesCommand::Commits { id, branch } => print(&ctx.call(
                    "GET",
                    &format!("/v1/module-indexes/{id}/branches/{branch}/commits"),
                    None,
                )?),
                IndexesCommand::Branches { id } => print(&ctx.call(
                    "GET",
                    &format!("/v1/module-indexes/{id}/branches"),
                    None,
                )?),
                IndexesCommand::CreateBranch { id, name, from } => print(&ctx.call(
                    "POST",
                    &format!("/v1/module-indexes/{id}/branches"),
                    Some(json!({ "name": name, "from_branch": from })),
                )?),
                IndexesCommand::Publish { id, branch, commit } => {
                    let commit_id = match commit {
                        Some(c) => c,
                        None => {
                            let head = ctx.call(
                                "GET",
                                &format!("/v1/module-indexes/{id}/branches/{branch}"),
                                None,
                            )?;
                            head.get("head")
                                .and_then(|h| h.get("id"))
                                .and_then(|v| v.as_str())
                                .ok_or("分支尚无提交，无法发布")?
                                .to_string()
                        }
                    };
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/module-indexes/{id}/pins"),
                        Some(json!({ "commit_id": commit_id })),
                    )?)
                }
                IndexesCommand::Pins { id, lang } => {
                    let q = lang
                        .as_ref()
                        .map(|l| format!("?language={l}"))
                        .unwrap_or_default();
                    print(&ctx.call(
                        "GET",
                        &format!("/v1/module-indexes/{id}/pins{q}"),
                        None,
                    )?)
                }
                IndexesCommand::ClearPins { id } => print(&ctx.call(
                    "DELETE",
                    &format!("/v1/module-indexes/{id}/pins"),
                    None,
                )?),
                IndexesCommand::Update {
                    id,
                    name,
                    folder,
                    note,
                } => {
                    // The core update is whole-record: backfill
                    // any field the caller did not name from the
                    // current record first.
                    let cur = ctx.call("GET", &format!("/v1/module-indexes/{id}"), None)?;
                    let idx = cur.get("index").cloned().unwrap_or(json!({}));
                    let name = name
                        .or_else(|| idx.get("name").and_then(|v| v.as_str()).map(str::to_string))
                        .unwrap_or_default();
                    let folder = folder.or_else(|| {
                        idx.get("folder_id").and_then(|v| v.as_str()).map(str::to_string)
                    });
                    let note = note.or_else(|| {
                        idx.get("note").and_then(|v| v.as_str()).map(str::to_string)
                    });
                    print(&ctx.call(
                        "PUT",
                        &format!("/v1/module-indexes/{id}"),
                        Some(json!({ "name": name, "folder_id": folder, "note": note })),
                    )?)
                }
                IndexesCommand::Delete { id } => print(&ctx.call(
                    "DELETE",
                    &format!("/v1/module-indexes/{id}"),
                    None,
                )?),
                IndexesCommand::Export {
                    id,
                    kind,
                    lang,
                    image_quality,
                    out,
                } => {
                    let r = ctx.call(
                        "POST",
                        &format!("/v1/module-indexes/{id}/export"),
                        Some(json!({ "kind": kind, "language": lang, "image_quality": image_quality })),
                    )?;
                    verify_export_quality(&r, image_quality)?;
                    let data = r
                        .get("data_base64")
                        .and_then(|v| v.as_str())
                        .ok_or("响应缺少文件数据")?;
                    craft_atomic::atomic_write(std::path::Path::new(&out), &b64d(data)?).map_err(|e| e.to_string())?;
                    print(&json!({
                        "ok": true,
                        "out": out,
                        "page_count": r.get("page_count"),
                    }));
                }
            }
            Ok(0)
        }

        Command::Org { cmd } => {
            match cmd {
                OrgCommand::Show => print(&ctx.call("GET", "/v1/org", None)?),
                OrgCommand::AddDept { name, parent } => print(&ctx.call(
                    "POST",
                    "/v1/org/departments",
                    Some(json!({ "name": name, "parent_id": parent })),
                )?),
                OrgCommand::AddUser {
                    username,
                    display_name,
                    password,
                    dept,
                    role,
                } => print(&ctx.call(
                    "POST",
                    "/v1/org/users",
                    Some(json!({
                        "username": username, "display_name": display_name,
                        "password": password, "dept_id": dept, "role": role
                    })),
                )?),
                OrgCommand::Disable { id, enable } => print(&ctx.call(
                    "POST",
                    &format!("/v1/org/users/{id}/disable"),
                    Some(json!({ "disabled": !enable })),
                )?),
            }
            Ok(0)
        }
        Command::Groups => {
            print(&ctx.call("GET", "/v1/groups", None)?);
            Ok(0)
        }
        Command::Grants { cmd } => {
            match cmd {
                GrantsCommand::List => print(&ctx.call("GET", "/v1/grants", None)?),
                GrantsCommand::Add {
                    group,
                    subject_type,
                    subject_id,
                    capability,
                } => print(&ctx.call(
                    "POST",
                    "/v1/grants",
                    Some(json!({
                        "group_id": group, "subject_type": subject_type,
                        "subject_id": subject_id, "capability": capability
                    })),
                )?),
            }
            Ok(0)
        }
        Command::Folders { cmd } => {
            match cmd {
                FoldersCommand::List => print(&ctx.call("GET", "/v1/folders", None)?),
                FoldersCommand::Add { name, parent } => print(&ctx.call(
                    "POST",
                    "/v1/folders",
                    Some(json!({ "name": name, "parent_id": parent })),
                )?),
                FoldersCommand::Rename { id, name } => print(&ctx.call(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": name })),
                )?),
                FoldersCommand::Delete { id } => {
                    print(&ctx.call("DELETE", &format!("/v1/folders/{id}"), None)?)
                }
                FoldersCommand::SetMain { id, index } => print(&ctx.call(
                    "POST",
                    &format!("/v1/folders/{id}/main-index"),
                    Some(json!({ "index_id": index })),
                )?),
            }
            Ok(0)
        }
        Command::Attachments { cmd } => {
            match cmd {
                AttachmentsCommand::Add {
                    parent_type,
                    parent_id,
                    file,
                } => {
                    let bytes = read_deck(&file)?;
                    print(&ctx.call(
                        "POST",
                        "/v1/attachments",
                        Some(json!({
                            "parent_type": parent_type,
                            "parent_id": parent_id,
                            "filename": file.rsplit('/').next().unwrap_or(&file),
                            "data_base64": b64e(&bytes),
                        })),
                    )?);
                }
                AttachmentsCommand::List { parent_id } => print(&ctx.call(
                    "GET",
                    &format!("/v1/attachments?parent_id={parent_id}"),
                    None,
                )?),
                AttachmentsCommand::Get { id, out } => {
                    let r = ctx.call("GET", &format!("/v1/attachments/{id}/download"), None)?;
                    let data = r
                        .get("data_base64")
                        .and_then(|v| v.as_str())
                        .ok_or("响应缺少文件数据")?;
                    craft_atomic::atomic_write(std::path::Path::new(&out), &b64d(data)?).map_err(|e| e.to_string())?;
                    print(&json!({ "ok": true, "out": out }));
                }
            }
            Ok(0)
        }
        Command::Showroom { cmd } => {
            match cmd {
                ShowroomCommand::List { state } => {
                    let q = state.map(|s| format!("?state={s}")).unwrap_or_default();
                    print(&ctx.call("GET", &format!("/v1/showroom{q}"), None)?)
                }
                ShowroomCommand::Export { id, kind, image_quality, out } => {
                    let r = ctx.call(
                        "POST",
                        &format!("/v1/showroom/{id}/export"),
                        Some(json!({ "kind": kind, "image_quality": image_quality })),
                    )?;
                    verify_export_quality(&r, image_quality)?;
                    let data = r
                        .get("data_base64")
                        .and_then(|v| v.as_str())
                        .ok_or("响应缺少文件数据")?;
                    craft_atomic::atomic_write(std::path::Path::new(&out), &b64d(data)?).map_err(|e| e.to_string())?;
                    print(&json!({ "ok": true, "out": out, "page_count": r.get("page_count") }));
                }
            }
            Ok(0)
        }
        Command::Teams { cmd } => {
            match cmd {
                TeamsCommand::List => print(&ctx.call("GET", "/v1/custom-groups", None)?),
                TeamsCommand::Create { name } => {
                    print(&ctx.call("POST", "/v1/custom-groups", Some(json!({ "name": name })))?)
                }
                TeamsCommand::AddMember { id, user_id } => print(&ctx.call(
                    "POST",
                    &format!("/v1/custom-groups/{id}/members"),
                    Some(json!({ "user_id": user_id })),
                )?),
                TeamsCommand::RemoveMember { id, user_id } => print(&ctx.call(
                    "POST",
                    &format!("/v1/custom-groups/{id}/members/remove"),
                    Some(json!({ "user_id": user_id })),
                )?),
            }
            Ok(0)
        }
        Command::Share {
            item_kind,
            item_id,
            to_user,
            to_dept,
            to_team,
            valid_days,
        } => {
            let (target_kind, target_id) = match (to_user, to_dept, to_team) {
                (Some(u), None, None) => ("user", u),
                (None, Some(d), None) => ("dept", d),
                (None, None, Some(g)) => ("group", g),
                _ => {
                    return Err(
                        "必须且只能给出一个分享目标：--to-user / --to-dept / --to-team".into(),
                    )
                }
            };
            // 群组有效期与界面预设一致（长期=0 / 1 / 5 / 7 / 30）；
            // 服务端只对 target_kind=="group" 计 expiry，其余忽略。
            let valid_days = match valid_days {
                None => 0,
                Some(d) if matches!(d, 0 | 1 | 5 | 7 | 30) => d,
                Some(d) => {
                    return Err(format!(
                        "有效期无效：{d}（与界面预设一致：长期=0 / 1 / 5 / 7 / 30 天）"
                    ))
                }
            };
            print(&ctx.call(
                "POST",
                "/v1/shares",
                Some(json!({
                    "item_kind": item_kind, "item_id": item_id,
                    "target_kind": target_kind, "target_id": target_id,
                    "valid_days": valid_days,
                })),
            )?);
            Ok(0)
        }
        Command::Inbox { cmd } => {
            match cmd {
                None => print(&ctx.call("GET", "/v1/shares/inbox", None)?),
                Some(InboxCommand::Accept { share_id, folder }) => print(&ctx.call(
                    "POST",
                    &format!("/v1/shares/{share_id}/accept"),
                    Some(json!({ "folder": folder })),
                )?),
            }
            Ok(0)
        }
        Command::Library { cmd } => {
            match cmd {
                None => print(&ctx.call("GET", "/v1/library", None)?),
                Some(LibraryCommand::Remove { id }) => print(&ctx.call(
                    "POST",
                    &format!("/v1/library/{id}/delete"),
                    Some(json!({})),
                )?),
            }
            Ok(0)
        }
        Command::Lib { cmd } => {
            // lib products cache 是 R+L 桥接：先拉服务器快照再落库，
            // 不能只走 local::run（它没有 HTTP）。
            if let local::LibCommand::Products {
                cmd: local::ProductsCmd::Cache { id },
            } = &cmd
            {
                return cache_product(&ctx, &cli.library, cli.json, id);
            }
            local::run(cmd, &cli.library, cli.json)
        }
        Command::Link { cmd } => {
            match cmd {
                LinkCommand::Create {
                    file,
                    kind,
                    title,
                    note,
                } => {
                    let bytes = read_deck(&file)?;
                    let file_name = std::path::Path::new(&file)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.clone());
                    print(&ctx.call(
                        "POST",
                        "/v1/link-shares",
                        Some(json!({
                            "kind": kind,
                            "data_base64": b64e(&bytes),
                            "title": title,
                            "note": note,
                            "file_name": file_name,
                        })),
                    )?);
                }
                LinkCommand::Resolve { token } => {
                    print(&ctx.call(
                        "POST",
                        "/v1/link-shares/resolve",
                        Some(json!({ "token": token })),
                    )?);
                }
                LinkCommand::Claim {
                    token,
                    out,
                    import,
                    folder,
                } => {
                    let r = ctx.call(
                        "POST",
                        "/v1/link-shares/claim",
                        Some(json!({ "token": token })),
                    )?;
                    let data = r["data_base64"]
                        .as_str()
                        .ok_or("服务器响应缺少 data_base64")?;
                    let bytes = b64d(data)?;
                    if import {
                        let file_name =
                            r["file_name"].as_str().unwrap_or("shared.pptx").to_string();
                        return local::import_package(
                            &cli.library,
                            cli.json,
                            &file_name,
                            &bytes,
                            folder,
                        );
                    }
                    let dest =
                        out.ok_or("领取需指定 --out 写出文件，或 --import 直接导入本地库")?;
                    craft_atomic::atomic_write(std::path::Path::new(&dest), &bytes).map_err(|e| e.to_string())?;
                    print(&json!({
                        "ok": true,
                        "file": dest,
                        "bytes": bytes.len(),
                        "title": r["title"],
                        "kind": r["kind"],
                    }));
                }
            }
            Ok(0)
        }
        Command::Resolve { code } => {
            print(&ctx.call("POST", "/v1/shares/resolve", Some(json!({ "code": code })))?);
            Ok(0)
        }
        Command::Products { cmd } => {
            match cmd {
                ProductsCommand::Dispatched => {
                    print(&ctx.call("GET", "/v1/products/dispatched", None)?)
                }
                ProductsCommand::Cache { id } => {
                    return cache_product(&ctx, &cli.library, cli.json, &id);
                }
            }
            Ok(0)
        }
        Command::Submissions { cmd } => {
            match cmd {
                SubmissionsCommand::List { mine, state } => {
                    let mut path = "/v1/submissions".to_string();
                    let mut qs: Vec<String> = Vec::new();
                    if mine {
                        qs.push("mine=1".to_string());
                    }
                    if let Some(s) = state {
                        qs.push(format!("state={s}"));
                    }
                    if !qs.is_empty() {
                        path.push('?');
                        path.push_str(&qs.join("&"));
                    }
                    print(&ctx.call("GET", &path, None)?);
                }
                SubmissionsCommand::Get { id } => {
                    print(&ctx.call("GET", &format!("/v1/submissions/{id}/manifest"), None)?);
                }
                SubmissionsCommand::Create {
                    index,
                    commit,
                    title,
                    intro,
                    note,
                    supersedes,
                    folder,
                    scope,
                } => {
                    // 一次构建一次提交：冻结在构建时点解析，无预览漂移窗口。
                    let (manifest, files) =
                        local::build_submission_package(&cli.library, &index, commit.as_deref())?;
                    print(&ctx.call(
                        "POST",
                        "/v1/submissions",
                        Some(json!({
                            "title": title,
                            "intro": intro,
                            "note": note,
                            "supersedes": supersedes,
                            "source_index_id": index,
                            "folder_name": folder,
                            "scope": scope,
                            "manifest": manifest,
                            "files": files,
                        })),
                    )?);
                }
                SubmissionsCommand::Land { id, note } => {
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/submissions/{id}/review"),
                        Some(json!({ "state": "live", "note": note })),
                    )?);
                }
                SubmissionsCommand::Reject { id, note } => {
                    print(&ctx.call(
                        "POST",
                        &format!("/v1/submissions/{id}/review"),
                        Some(json!({ "state": "rejected", "note": note })),
                    )?);
                }
                SubmissionsCommand::Withdraw { id, yes } => {
                    if !yes {
                        return Err("撤回投稿是破坏性操作：确认执行请加 --yes".into());
                    }
                    print(&ctx.call("DELETE", &format!("/v1/submissions/{id}"), None)?);
                }
            }
            Ok(0)
        }
        Command::Migrate { cmd } => {
            match cmd {
                MigrateCommand::Create => mig_source_run(&ctx, &cli.library)?,
                MigrateCommand::Accept { link, yes } => {
                    mig_accept_run(&ctx, &cli.library, &link, yes)?
                }
                MigrateCommand::Status { session } => {
                    print(&ctx.call("GET", &format!("/v1/migration/sessions/{session}"), None)?);
                }
                MigrateCommand::LocalStatus => {
                    print(&local::mig_local_status(&cli.library)?);
                }
            }
            Ok(0)
        }
        Command::Entitlements { cmd } => {
            match cmd {
                EntitlementsCommand::Show => {
                    print(&ctx.call("GET", "/v1/enterprise/status", None)?);
                }
            }
            Ok(0)
        }
        Command::Lan { cmd } => lan_run(&cli.library, cli.json, cmd),
        Command::Connect { cmd } => connect::connect_run(cmd),
        Command::Profile { set } => {
            let mut fields = serde_json::Map::new();
            for kv in &set {
                let mut it = kv.splitn(2, '=');
                fields.insert(
                    it.next().unwrap_or("").to_string(),
                    json!(it.next().unwrap_or("")),
                );
            }
            print(&ctx.call("PUT", "/v1/me/profile", Some(json!({ "fields": fields })))?);
            Ok(0)
        }
        Command::CompanyProfile { set } => {
            let mut fields = serde_json::Map::new();
            for kv in &set {
                let mut it = kv.splitn(2, '=');
                fields.insert(
                    it.next().unwrap_or("").to_string(),
                    json!(it.next().unwrap_or("")),
                );
            }
            print(&ctx.call(
                "PUT",
                "/v1/company-profile",
                Some(json!({ "fields": fields })),
            )?);
            Ok(0)
        }
        Command::Bridge { cmd } => match cmd {
            BridgeCommand::Status => {
                let bridge = qimu_bridge::platform_bridge();
                print(&serde_json::to_value(bridge.status()).map_err(|e| e.to_string())?);
                Ok(0)
            }
        },
    }
}

// ---------------- 二期：产品缓存桥接 ----------------

/// 产品缓存（R+L）：GET /v1/products/{id} 拉快照 → 本地落库。
/// 与客户端 pd_cache_product 同一批端点、同一落库口径：
/// 文件材料拉 blob、PPT 材料拉各自的演示包（引用指向服务器
/// 库 id，靠演示包在本机重建，跨库引用线）。
fn cache_product(
    ctx: &Ctx,
    library: &Option<String>,
    json_out: bool,
    id: &str,
) -> Result<i32, String> {
    let mut detail = ctx.call("GET", &format!("/v1/products/{id}"), None)?;
    let mut blobs = serde_json::Map::new();
    let mut material_decks = serde_json::Map::new();
    let materials = detail["materials"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for m in &materials {
        let kind = m["kind"].as_str().unwrap_or("");
        let mid = m["id"].as_str().unwrap_or("");
        if kind == "ppt" {
            if let Ok(v) = ctx.call(
                "POST",
                &format!("/v1/products/{id}/materials/{mid}/export"),
                Some(json!({})),
            ) {
                if let Some(data) = v["data_base64"]
                    .as_str()
                    .filter(|d| !d.is_empty())
                {
                    material_decks
                        .insert(mid.to_string(), json!(data));
                }
            }
        } else if qimu_core::store_misc::product_material_is_file_kind(
            kind,
        ) {
            if let Some((hash, _)) =
                qimu_core::store_misc::product_material_blob_ref(
                    m["path"].as_str().unwrap_or(""),
                )
            {
                if !blobs.contains_key(&hash) {
                    let v = ctx.call(
                        "GET",
                        &format!(
                            "/v1/products/{id}/materials/{mid}/file"
                        ),
                        None,
                    )?;
                    if let Some(data) = v["data_base64"].as_str() {
                        blobs.insert(hash, json!(data));
                    }
                }
            }
        }
    }
    detail["blobs"] = Value::Object(blobs);
    detail["material_decks"] = Value::Object(material_decks);
    local::land_product_snapshot(library, json_out, id, &detail)
}

// ---------------- 二期：本地迁移 ----------------

/// 迁移源端（与客户端 mig_source_worker 同一序列）：打包 → 建
/// 会话 → 打印链接 → 等对方连接 → 发清单 → 按 want 流式传分片
/// （窗口忙退避 800ms）→ 对方 ack 覆盖 want 总量即完成。
/// 进度打 stderr，stdout 只留最终 JSON（链接/完成）。
fn mig_source_run(ctx: &Ctx, library: &Option<String>) -> Result<(), String> {
    eprintln!("正在打包本地库…");
    let (manifest, pkg) = local::build_migration_package(library)?;
    let cleanup = |pkg: &std::path::Path| {
        let _ = std::fs::remove_dir_all(pkg);
    };
    let created = ctx.call("POST", "/v1/migration/sessions", None);
    let (session_id, secret, expires_ms) = match created {
        Ok(v) => (
            v.get("session_id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            v.get("secret")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            v.get("expires_ms").and_then(|x| x.as_i64()).unwrap_or(0),
        ),
        Err(e) => {
            cleanup(&pkg);
            return Err(e);
        }
    };
    let link = local::mig_link(&ctx.server, &session_id, &secret);
    print(&json!({ "link": link, "session_id": session_id, "expires_ms": expires_ms }));
    eprintln!("迁移链接：{link}");
    let base = format!("/v1/migration/sessions/{session_id}");
    let mut last_beat = std::time::Instant::now();
    let mut manifest_sent = false;
    let mut plan: Vec<local::MigChunkPlan> = Vec::new();
    let mut plan_idx = 0usize;
    let mut want_total: u64 = 0;
    loop {
        if last_beat.elapsed() >= std::time::Duration::from_secs(15) {
            let _ = ctx.call("POST", &format!("{base}/heartbeat"), None);
            last_beat = std::time::Instant::now();
        }
        let st = match ctx.call("GET", &base, None) {
            Ok(v) => v,
            Err(e) => {
                if mig_hard_error(&e) {
                    cleanup(&pkg);
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
                continue;
            }
        };
        match st.get("state").and_then(|x| x.as_str()).unwrap_or("") {
            "done" => {
                cleanup(&pkg);
                eprintln!("对方已全部接收并落地，迁移完成。");
                return Ok(());
            }
            "cancelled" => {
                cleanup(&pkg);
                return Err("对方已取消接收".into());
            }
            "failed" | "expired" => {
                cleanup(&pkg);
                return Err("会话已结束（过期或失败），请重新发起".into());
            }
            "connected" | "transferring" => {
                if !manifest_sent {
                    match ctx.call(
                        "POST",
                        &format!("{base}/manifest"),
                        Some(json!({ "manifest": manifest })),
                    ) {
                        Ok(_) => {
                            manifest_sent = true;
                            eprintln!("对方已连接，等待对方确认接收…");
                        }
                        Err(e) => {
                            if mig_hard_error(&e) {
                                cleanup(&pkg);
                                return Err(e);
                            }
                        }
                    }
                }
                let want: Vec<String> = st
                    .get("want")
                    .and_then(|w| w.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                if !want.is_empty() && plan.is_empty() {
                    want_total = st
                        .get("want_total_bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    plan = local::mig_stream_plan(&manifest, &want);
                    eprintln!("正在传输…");
                }
                while plan_idx < plan.len() {
                    let cp = &plan[plan_idx];
                    let path = if cp.db {
                        pkg.join("qimu.db")
                    } else {
                        let sub = if cp.hash.len() >= 2 {
                            &cp.hash[..2]
                        } else {
                            "00"
                        };
                        pkg.join("files").join(sub).join(format!("{}.bin", cp.hash))
                    };
                    let bytes = match local::mig_read_range(&path, cp.offset, cp.len) {
                        Ok(b) => b,
                        Err(e) => {
                            cleanup(&pkg);
                            return Err(format!("读取迁移包失败：{e}"));
                        }
                    };
                    let sha = qimu_core::store::sha256_hex(&bytes);
                    match ctx.call_bytes_put(&format!("{base}/chunks/{}", cp.seq), &sha, &bytes) {
                        Ok(()) => plan_idx += 1,
                        Err(e) if e.contains("窗口忙") => {
                            std::thread::sleep(std::time::Duration::from_millis(800));
                            continue;
                        }
                        Err(e) => {
                            cleanup(&pkg);
                            return Err(e);
                        }
                    }
                }
                if !plan.is_empty() && plan_idx >= plan.len() {
                    let acked = st.get("acked_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                    eprintln!("已送达 {acked}/{want_total} 字节（对方确认）");
                    if acked >= want_total {
                        cleanup(&pkg);
                        eprintln!("已全部送达，等待对方落地确认。");
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
    }
}

/// 迁移接收端（与客户端 mig_target_worker 同一序列）：连会话 →
/// 等清单 → --yes 确认 → 先备份本机库 → want-diff → 流式收分片
/// （逐片摘要校验、整 blob 校验后落位）→ 暂存设置 + READY →
/// finish done。落成的是待落地包：交换在下次启动启幕客户端
/// 时由 mig_apply_staged_swap 执行，CLI 不执行交换。
fn mig_accept_run(
    ctx: &Ctx,
    library: &Option<String>,
    link: &str,
    yes: bool,
) -> Result<(), String> {
    let (host, session_id, secret) = local::mig_parse_link(link)
        .ok_or_else(|| "链接无效：应为 qimu-migration://<服务器>/m/<会话>#<口令>".to_string())?;
    let my_host = ctx
        .server
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if my_host != host {
        return Err(format!(
            "该迁移链接属于服务器 {host}，当前连接的是 {my_host}：请用 --server 或登录到同一台服务器后重试"
        ));
    }
    let base = format!("/v1/migration/sessions/{session_id}");
    ctx.call(
        "POST",
        &format!("{base}/connect"),
        Some(json!({ "secret": secret })),
    )?;
    eprintln!("已连接源机，等待迁移清单…");
    let mut last_beat = std::time::Instant::now();
    let manifest = loop {
        if last_beat.elapsed() >= std::time::Duration::from_secs(15) {
            let _ = ctx.call("POST", &format!("{base}/heartbeat"), None);
            last_beat = std::time::Instant::now();
        }
        match ctx.call("GET", &base, None) {
            Ok(st) => {
                match st.get("state").and_then(|x| x.as_str()).unwrap_or("") {
                    "cancelled" | "failed" | "expired" => {
                        return Err("源机已结束该会话".into());
                    }
                    _ => {}
                }
                if let Some(m) = st.get("manifest") {
                    if !m.is_null() {
                        break m.clone();
                    }
                }
            }
            Err(e) => {
                if mig_hard_error(&e) {
                    return Err(e);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1500));
    };
    let blobs_n = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let total = manifest
        .get("total_bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    eprintln!("已拿到迁移清单：{blobs_n} 个内容块，共 {total} 字节");
    if !yes {
        return Err(
            "未接收：确认接收请加 --yes（接收前会先备份本机现有库；收到后生成待落地包，交换在下次启动客户端时执行）"
                .into(),
        );
    }
    let libctx = local::LibCtx::open(library)?;
    eprintln!("正在备份本机现有库…");
    let backup_dir = match local::mig_backup_current(&libctx) {
        Ok(d) => d,
        Err(e) => {
            let _ = ctx.call(
                "POST",
                &format!("{base}/finish"),
                Some(json!({ "outcome": "failed" })),
            );
            return Err(format!("备份本机库失败，迁移已中止（现行库未受影响）：{e}"));
        }
    };
    let (want, skipped) = local::mig_want(&libctx, &manifest);
    ctx.call(
        "POST",
        &format!("{base}/want"),
        Some(json!({ "hashes": want })),
    )?;
    eprintln!("正在接收…（跳过本机已有 {skipped} 个内容块）");
    let stage_root = local::mig_stage_root(&libctx);
    std::fs::create_dir_all(stage_root.join("blobs"))
        .map_err(|e| format!("创建迁移暂存目录失败：{e}"))?;
    let plan = local::mig_stream_plan(&manifest, &want);
    let want_total: u64 = want
        .iter()
        .map(|h| local::mig_blob_size(&manifest, h))
        .sum();
    let mut done_bytes: u64 = 0;
    let mut cur_hash = String::new();
    let mut cur_file: Option<std::fs::File> = None;
    for (idx, cp) in plan.iter().enumerate() {
        if cp.hash != cur_hash {
            cur_hash = cp.hash.clone();
            let part = stage_root.join("blobs").join(format!("{}.part", cp.hash));
            cur_file =
                Some(std::fs::File::create(&part).map_err(|e| format!("创建暂存文件失败：{e}"))?);
        }
        let mut retries = 0u32;
        let bytes = loop {
            match ctx.call_bytes_get(&format!("{base}/chunks/{}", cp.seq)) {
                Ok(Some((b, sha))) => {
                    if !sha.is_empty() && qimu_core::store::sha256_hex(&b) != sha {
                        retries += 1;
                        if retries > 5 {
                            return Err("分片校验反复失败，迁移中止".into());
                        }
                        continue;
                    }
                    break b;
                }
                Ok(None) => continue,
                Err(e) => {
                    if mig_hard_error(&e) {
                        return Err(e);
                    }
                    retries += 1;
                    if retries > 10 {
                        return Err(format!("分片接收反复失败：{e}"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                }
            }
        };
        {
            use std::io::Write;
            let f = cur_file.as_mut().expect("part file open");
            if let Err(e) = f.write_all(&bytes) {
                return Err(format!("写入暂存失败：{e}"));
            }
        }
        let _ = ctx.call(
            "POST",
            &format!("{base}/ack"),
            Some(json!({ "seq": cp.seq })),
        );
        done_bytes += bytes.len() as u64;
        let blob_done = idx + 1 >= plan.len() || plan[idx + 1].hash != cp.hash;
        if blob_done {
            drop(cur_file.take());
            local::mig_finish_blob(&libctx, &stage_root, &cp.hash, cp.db)?;
        }
        if done_bytes % (16 * 1024 * 1024) < bytes.len() as u64 {
            eprintln!("已接收 {done_bytes}/{want_total} 字节");
        }
    }
    local::mig_stage_settings(&libctx, &manifest)?;
    let _ = ctx.call(
        "POST",
        &format!("{base}/finish"),
        Some(json!({ "outcome": "done" })),
    );
    print(&json!({
        "ok": true,
        "backup": backup_dir.to_string_lossy(),
        "blobs": want.len(),
        "bytes": want_total,
        "skipped": skipped,
        "note": "待落地包已就绪：下次启动启幕客户端时执行交换（现行库先改名 qimu.db.pre-migration 保留）",
    }));
    Ok(())
}

// ---------------- 二期：局域网分享 ----------------

/// `qimu lan …`：offer / 解析 / 拉取 / 待接收记录 / 在线设备。
/// 协议见 lan.rs（与客户端 lan_share.rs 同构）。
fn lan_run(library: &Option<String>, json: bool, cmd: LanCommand) -> Result<i32, String> {
    match cmd {
        LanCommand::Offer {
            file,
            title,
            note,
            kind,
        } => {
            let bytes = read_deck(&file)?;
            let code = qimu_core::auth::new_share_code();
            let token = qimu_core::auth::new_link_token();
            let locator = token[..10].to_uppercase();
            let title = title.unwrap_or_else(|| {
                std::path::Path::new(&file)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.clone())
            });
            let kind = kind.unwrap_or_else(|| "deck".to_string());
            let note = note.unwrap_or_default();
            let size = bytes.len() as u64;
            // 载荷落临时文件供 TCP fetch 读（进程结束即删）；
            // 客户端的等价位置是 cache/share-lan/<code>.pptx。
            let tmp = std::env::temp_dir().join(format!("qimu-lan-{code}.pptx"));
            std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
            let r = lan::serve_offer(
                &code,
                &token,
                &locator,
                &title,
                &kind,
                &note,
                size,
                &tmp,
                &mut |line| eprintln!("{line}"),
            );
            let _ = std::fs::remove_file(&tmp);
            r?;
            Ok(0)
        }
        LanCommand::Resolve { code, save_pending } => {
            let (offer, addr) = lan::resolve_code(&code, 1800)?;
            if save_pending {
                let rec = lan::pending_record(&offer, &addr, Some(&code), None);
                lan::pending_save(&rec)?;
                print(&json!({ "pending": rec, "addr": addr }));
            } else {
                print(&json!({ "offer": offer, "addr": addr }));
            }
            Ok(0)
        }
        LanCommand::ResolveLink { link, save_pending } => {
            let (offer, addr) = lan::resolve_link(&link, 1800)?;
            let token = lan::parse_link_token(&link).unwrap_or_default();
            if save_pending {
                let rec = lan::pending_record(&offer, &addr, None, Some(&token));
                lan::pending_save(&rec)?;
                print(&json!({ "pending": rec, "addr": addr }));
            } else {
                print(&json!({ "offer": offer, "addr": addr }));
            }
            Ok(0)
        }
        LanCommand::Fetch {
            code,
            link,
            out,
            import,
            folder,
        } => {
            let (offer, addr, auth) = match (code, link) {
                (Some(c), None) => {
                    let (o, a) = lan::resolve_code(&c, 1800)?;
                    (o, a, json!({ "code": lan::normalize_code(&c) }))
                }
                (None, Some(l)) => {
                    let (o, a) = lan::resolve_link(&l, 1800)?;
                    let token = lan::parse_link_token(&l)
                        .ok_or_else(|| "链接不是有效的局域网分享链接".to_string())?;
                    (o, a, json!({ "token": token }))
                }
                _ => return Err("二选一：--code 或 --link".into()),
            };
            let (_ok, title, _size) = lan::tcp_check(&addr, &auth)?;
            let bytes = lan::tcp_fetch(&addr, &auth)?;
            if import {
                let name = if title.is_empty() {
                    "shared.pptx".to_string()
                } else {
                    title
                };
                return local::import_package(library, json, &name, &bytes, folder);
            }
            let dest = out.ok_or("拉取需指定 --out 写出文件，或 --import 直接导入本地库")?;
            craft_atomic::atomic_write(std::path::Path::new(&dest), &bytes).map_err(|e| e.to_string())?;
            print(&json!({
                "ok": true, "file": dest, "bytes": bytes.len(),
                "title": offer.get("title").cloned().unwrap_or(json!("")),
            }));
            Ok(0)
        }
        LanCommand::Pending { cmd } => match cmd {
            LanPendingCommand::List => {
                let rows = lan::pending_list();
                print(&json!({ "pending": rows }));
                Ok(0)
            }
            LanPendingCommand::Save { code, yes, folder } => {
                if !yes {
                    return Err("接收是写库操作：确认执行请加 --yes".into());
                }
                let recs = lan::pending_list();
                let key = lan::normalize_code(&code);
                let rec = recs
                    .iter()
                    .find(|r| {
                        r.get("lan_code").and_then(|x| x.as_str()).unwrap_or("") == key
                            || r.get("id").and_then(|x| x.as_str()).unwrap_or("")
                                == format!("lan:{key}")
                    })
                    .ok_or_else(|| format!("没有该分享码的待接收记录：{code}"))?
                    .clone();
                // 重解析（与客户端 lan_save_worker 同口径）：有 token
                // 走链接，否则走分享码。
                let (offer, addr, auth) = {
                    let token = rec.get("lan_token").and_then(|x| x.as_str()).unwrap_or("");
                    if !token.is_empty() {
                        let link = format!("qimu://s/{token}");
                        let (o, a) = lan::resolve_link(&link, 1800)?;
                        (o, a, json!({ "token": token }))
                    } else {
                        let (o, a) = lan::resolve_code(&code, 1800)?;
                        (o, a, json!({ "code": lan::normalize_code(&code) }))
                    }
                };
                let (_ok, title, _size) = lan::tcp_check(&addr, &auth)?;
                let bytes = lan::tcp_fetch(&addr, &auth)?;
                let name = if title.is_empty() {
                    "shared.pptx".to_string()
                } else {
                    title
                };
                let _ = offer;
                let rc = local::import_package(library, json, &name, &bytes, folder);
                if rc == Ok(0) {
                    let _ = lan::pending_remove(&code);
                }
                rc
            }
            LanPendingCommand::Remove { code } => {
                if lan::pending_remove(&code)? {
                    print(&json!({ "ok": true, "removed": code }));
                } else {
                    return Err(format!("没有该分享码的待接收记录：{code}"));
                }
                Ok(0)
            }
        },
        LanCommand::Peers { secs } => {
            let window = std::time::Duration::from_secs(secs.unwrap_or(3));
            let peers = lan::peers(window)?;
            print(&json!({ "peers": peers }));
            Ok(0)
        }
    }
}

/// Do not save a deck from an older server that ignored the
/// requested tier: any non-original export must come back with
/// `image_quality_applied` naming exactly the tier asked for.
fn verify_export_quality(response: &Value, quality: ExportImageQuality) -> Result<(), String> {
    let key = local::image_quality_key(quality)?;
    if key != "original"
        && response.get("image_quality_applied").and_then(Value::as_str) != Some(key)
    {
        return Err(format!(
            "服务器未确认图片品质 {key}，请更新服务器后重试。"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod export_quality_tests {
    use super::*;

    #[test]
    fn command_parser_accepts_only_surviving_tiers() {
        for prefix in [
            &["qimu", "indexes", "export", "id"][..],
            &["qimu", "showroom", "export", "id"],
            &["qimu", "lib", "export", "index", "id"],
            &["qimu", "lib", "export", "showroom", "id"],
        ] {
            for (quality, accepted) in [
                ("original", true), ("150", true), ("220", true),
                ("96", false), ("custom:150", false), ("custom:72", false),
            ] {
                let args = prefix.iter().copied().chain(["--image-quality", quality, "-o", "deck.pptx"]);
                assert_eq!(Cli::try_parse_from(args).is_ok(), accepted, "{prefix:?}: {quality}");
            }
        }
    }

    #[test]
    fn rejects_old_server_missing_tier_confirmation() {
        assert!(verify_export_quality(&json!({}), ExportImageQuality::Ppi150).is_err());
        assert!(verify_export_quality(
            &json!({"image_quality_applied":"150"}),
            ExportImageQuality::Ppi150
        ).is_ok());
        assert!(verify_export_quality(
            &json!({"image_quality_applied":"220"}),
            ExportImageQuality::Ppi150
        ).is_err());
        assert!(verify_export_quality(&json!({}), ExportImageQuality::Original).is_ok());
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("{}", json!({ "error": e }));
            ExitCode::from(1)
        }
    }
}
