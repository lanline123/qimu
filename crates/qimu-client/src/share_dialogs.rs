use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShareMode {
    Person,
    Department,
    Group,
    /// The link form auto-routes (share architecture,
    /// 2026-12-15): same organization — the package
    /// lands on the organization server and recipients
    /// fetch it while the sharer is offline; not in
    /// the same organization — this machine is the
    /// server on the LAN (lan_share.rs) and recipients
    /// are told the sharer is offline when it is down.
    /// No manual tab chooses between them.
    Link,
}

/// What the share dialog is sharing (user ruling
/// 2026-11-30): the bottom bar resolves one subject per
/// page context. The server forms (个人 / 部门 / 群组)
/// share a subject's REFERENCE via POST /v1/shares when
/// the subject has a server-side referent
/// (`ShareSubject::server_share_kind`): a showroom `Item`,
/// an `Index` (its index id), a `ModuleIndex` (its
/// canonical module-index id, line SR3-d), or a content
/// unit — a #101 `Version` subject with no single page
/// picked, or a #6 wall `Pages` subject whose selection
/// is exactly one block. The link form assembles the
/// subject's deck locally. A subject with no referent (a
/// bare page sequence: several blocks, picked index
/// entries, one picked page) rides the link form only —
/// its PPTX is assembled locally from the very pages the
/// user is looking at, and nothing is persisted (no new
/// document, no showroom entry, no change of ownership
/// for other people's content).
#[derive(Clone)]
pub(super) enum ShareSubject {
    Item(Value),
    Pages {
        title: String,
        meta: String,
        pages: Vec<ShowroomPage>,
    },
    /// A canonical (module) index, shared from the
    /// canonical #20 face (line SR3-d): the server forms
    /// share it by reference under item_kind
    /// "module_index"; the link form assembles its deck
    /// from the canonical export snapshot. The legacy
    /// `Index` subject above keeps naming legacy indexes —
    /// the two value domains never alias.
    ModuleIndex {
        title: String,
        meta: String,
        index_id: String,
    },
    /// A product (product module phase 1): like the showroom
    /// item it has a server-side referent, so the server forms
    /// share it by reference (item_kind "product"); the link
    /// form assembles the product's PPT materials into one
    /// deck file.
    Product {
        title: String,
        meta: String,
        product_id: String,
    },
    /// One canonical module version, whole (line XT-4, gap
    /// G6): the #30 wall's one seated module, the canonical
    /// #31 frame's active version, or the Canon light's
    /// version. A module is a local-only object (ruling
    /// G3), so the subject has no server-side referent: it
    /// rides the link and LAN forms with the version's
    /// material deck assembled locally, and nothing is
    /// persisted or re-owned.
    ModuleVersion {
        title: String,
        meta: String,
        version_id: String,
    },
    /// Several canonical module versions concatenated
    /// (line XT-4, gap G6): the #30 wall's multi-selection,
    /// each module at its seated version, in selection
    /// order — the wall's one-file caliber. Link/LAN only,
    /// like every multi-object sequence.
    ModuleVersions {
        title: String,
        meta: String,
        version_ids: Vec<String>,
    },
    /// Picked pages of one canonical module version (line
    /// XT-4, gap G6): the canonical #31 frame's picked page
    /// references, as slots into the version's presented
    /// language group in page order. A temporary sequence
    /// assembled from the version's material deck, never
    /// persisted — the picked-excerpt caliber.
    ModulePages {
        title: String,
        meta: String,
        version_id: String,
        slots: Vec<usize>,
    },
}

impl ShareSubject {
    /// The POST /v1/shares item kind this subject can be
    /// shared by reference under, or None when it has no
    /// server-side referent and rides the link form only
    /// (share extension, user ruling 2026-11-30). A #101
    /// subject with a single page picked has a referent
    /// (its unit) but shares a one-page excerpt, not the
    /// unit — it stays link-only, like every other picked
    /// excerpt.
    pub(super) fn server_share_kind(&self) -> Option<&'static str> {
        match self {
            // A fixed historical release (`show@release_…`)
            // is a local seat: the server holds no such
            // referent, and a by-reference share would either
            // 404 or land the recipient on the base show's
            // current version instead of the fixed one. It
            // rides the link form, whose package is assembled
            // from exactly that release and kept in sync by
            // the local link tracking (92165bde).
            ShareSubject::Item(item) if s(item, "id").contains('@') => None,
            ShareSubject::Item(_) => Some("showroom"),
            ShareSubject::ModuleIndex { .. } => Some("module_index"),
            ShareSubject::Pages { .. } => None,
            ShareSubject::Product { .. } => Some("product"),
            // Canonical module subjects (line XT-4): a
            // module never leaves this machine as a server
            // object (ruling G3), so none of them has a
            // server-side referent — link and LAN forms
            // only, assembled locally.
            ShareSubject::ModuleVersion { .. }
            | ShareSubject::ModuleVersions { .. }
            | ShareSubject::ModulePages { .. } => None,
        }
    }
}

pub(super) struct ShareDialogState {
    item_id: String,
    subject: ShareSubject,
    title: String,
    meta: String,
    mode: ShareMode,
    target: String,
    note: String,
    valid_days: i64,
    /// Optional acquisition password (share
    /// architecture, 2026-12-15), every form.
    password: String,
    search: String,
    contacts: Vec<Value>,
    reload_contacts: bool,
    link: String,
    link_error: String,
    /// Honest-channel note under a generated link (true-link
    /// ruling 2026-11-30): set when the link could only be
    /// produced as a local file because no server channel
    /// was available at generation time.
    link_note: String,
    /// LAN tab results once generated: the verbal code
    /// and the true-link text (lan_share.rs, design §9).
    lan_code: String,
    lan_link: String,
    lan_error: String,
}

pub(super) struct ShareCodeState {
    input: String,
    /// The share password the recipient presents when
    /// the share carries one (empty otherwise).
    password: String,
    resolved: Option<Value>,
    error: String,
    /// A resolved true-link summary (token channel), kept
    /// apart from `resolved`: its save/open claims a
    /// package download instead of a library reference.
    link_resolved: Option<Value>,
    /// The token behind `link_resolved`, for the claim.
    link_token: String,
}

/// What a locked inbox share was about to do when
/// the password gate stopped it (tail D): the unlock
/// landing replays exactly this gesture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShareUnlockAction {
    Open,
    Save,
    Snapshot,
}

/// The inbox password-unlock dialog (tail D): a
/// password share delivered by identity stands locked
/// in the inbox until the recipient presents the
/// password once; the server records the per-user
/// unlock and the interrupted gesture proceeds.
pub(super) struct ShareUnlockState {
    pub(super) item: Value,
    pub(super) action: ShareUnlockAction,
    pub(super) password: String,
    pub(super) error: String,
}

pub(super) struct ShareSentState {
    code: String,
    valid_days: i64,
}

/// Display form of a share code: two groups of four.
fn format_share_code(code: &str) -> String {
    if code.len() == 8 {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

/// What the merged fetch dialog's input turned out to be
/// (prototype 粘贴链接 + share-code entry merged into one,
/// user ruling 2026-11-30).
enum ShareFetch {
    /// An 8-character share code, normalized (uppercase,
    /// separators stripped) for /v1/shares/resolve.
    Code(String),
    /// A true link's token (true-link ruling 2026-11-30):
    /// 32 lowercase hex characters lifted out of a
    /// `qimu://s/<token>` string (or pasted bare), resolved
    /// through /v1/link-shares/resolve.
    Token(String),
    /// A legacy file link. Before the true-link ruling the
    /// link channel's artifact WAS the generated PPTX
    /// (generate_share_link wrote the file and handed over
    /// its file:// path); those strings still resolve to
    /// the file they point at — the import fallback.
    Link(std::path::PathBuf),
}

/// The token inside a pasted true link: the segment after
/// `qimu://s/`, or a bare whitespace-delimited 32-hex
/// token standing in the text. Returns the normalized
/// (lowercase) token.
fn link_token_in(text: &str) -> Option<String> {
    let segment = match text.find("qimu://s/") {
        Some(at) => text[at + "qimu://s/".len()..]
            .split_whitespace()
            .next()
            .unwrap_or(""),
        None => text
            .split_whitespace()
            .find(|t| t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit()))
            .unwrap_or(""),
    };
    let token = segment.trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ','));
    if token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(token.to_lowercase())
    } else {
        None
    }
}

/// Percent-decode a pasted file:// URL (%XX triplets);
/// anything malformed passes through untouched.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Classify the fetch dialog's one input: link-shaped
/// text (a file:// URL, or a path ending in .pptx) goes
/// down the legacy file channel; a true link
/// (`qimu://s/<token>`) goes down the token channel;
/// anything else is tried as a share code — the whole
/// input normalized, else one whitespace-separated token
/// within it, so a code pasted inside a sentence still
/// resolves. Err carries the user-facing reason the
/// input is none of them.
fn classify_share_input(raw: &str) -> Result<ShareFetch, String> {
    let text = raw.trim();
    let lower = text.to_lowercase();
    if lower.starts_with("file://") || lower.ends_with(".pptx") {
        let mut path = if lower.starts_with("file://") {
            text[7..].to_string()
        } else {
            text.to_string()
        };
        // file:///C:/… → C:/… (the generated links carry a
        // raw local path; a browser-copied one may add the
        // extra slash before the drive letter).
        if path.len() > 2 && path.starts_with('/') && path.as_bytes()[2] == b':' {
            path.remove(0);
        }
        return Ok(ShareFetch::Link(std::path::PathBuf::from(percent_decode(
            &path,
        ))));
    }
    if let Some(token) = link_token_in(text) {
        return Ok(ShareFetch::Token(token));
    }
    let normalized = |t: &str| -> String {
        t.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_uppercase())
            .collect()
    };
    let whole = normalized(text);
    if whole.len() == 8 {
        return Ok(ShareFetch::Code(whole));
    }
    for token in text.split_whitespace() {
        let code = normalized(token);
        if code.len() == 8 {
            return Ok(ShareFetch::Code(code));
        }
    }
    Err("无法识别：请粘贴分享链接（qimu:// 链接或 .pptx 文件链接）或 8 位分享码".into())
}

fn share_kind_label(kind: &str) -> &'static str {
    match kind {
        // Legacy labels stay readable for stock link shares
        // minted before the canonical rename (batch 5);
        // producers write only the canonical pair.
        "unit" | "version" | "module_version" => "模块",
        "index" | "module_index" => "索引",
        "pages" => "页面序列",
        "product" => "产品",
        "lan" => "局域网分享",
        _ => "演示稿",
    }
}

/// Remaining-life text for a resolved share summary.
fn share_expiry_text(expires_ms: i64) -> String {
    if expires_ms <= 0 {
        return "长期有效".into();
    }
    let remain = expires_ms - client_now_ms();
    if remain <= 0 {
        return "已过期".into();
    }
    let days = remain / 86_400_000;
    let hours = (remain % 86_400_000) / 3_600_000;
    if days > 0 {
        format!("还剩 {days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("还剩 {hours} 小时")
    } else {
        "还剩不到 1 小时".into()
    }
}

/// Record a created true-link token in the local link
/// registry (DESIGN §6): `cache_dir()/share/link_tokens.json`,
/// a JSON array of {token, title, path, created_ms} capped
/// at the newest 100. This is the LAN line's hook — a
/// peer listener on this machine can answer resolve /
/// claim for a registered token from the cached artifact
/// at `path`. Best-effort: a registry failure never fails
/// the share itself.
fn record_link_token(token: &str, title: &str, path: &std::path::Path) {
    if token.is_empty() {
        return;
    }
    let file = cache_dir().join("share").join("link_tokens.json");
    let mut entries: Vec<Value> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    entries.retain(|e| s(e, "token") != token);
    entries.push(json!({
        "token": token,
        "title": title,
        "path": path.display().to_string(),
        "created_ms": client_now_ms(),
    }));
    if entries.len() > 100 {
        let drop = entries.len() - 100;
        entries.drain(..drop);
    }
    if let Ok(text) = serde_json::to_string(&entries) {
        let _ = std::fs::write(&file, text);
    }
}

/// Human size for a true-link package summary.
fn share_size_text(size: i64) -> String {
    if size >= 1024 * 1024 {
        format!("{:.1} MB", size as f64 / 1_048_576.0)
    } else if size >= 1024 {
        format!("{:.0} KB", size as f64 / 1024.0)
    } else {
        format!("{size} B")
    }
}

/// Shape a LAN offer reply into the resolved-item form
/// the share-code dialog renders (lan_share.rs): kind
/// "lan", the pending-save key in `lan_code` (the verbal
/// code, or a link share's locator), and the full token
/// in `lan_token` when the share arrived by link — the
/// save-time worker presents it on the direct
/// connection (design §9).
fn lan_resolved_item(offer: &Value, key: &str, token: &str) -> Value {
    json!({
        "id": format!("lan:{key}"),
        "item_kind": "lan",
        "title": s(offer, "title"),
        "from_name": s(offer, "name"),
        "note": s(offer, "note"),
        "expires_ms": i(offer, "expires_ms"),
        "has_password": offer["has_password"] == true,
        "created_ms": i(offer, "created_ms"),
        "lan_code": key,
        "lan_token": token,
        "lan_addr": s(offer, "lan_addr"),
    })
}

pub(super) struct PullDialogState {
    share_id: Option<String>,
    item_kind: String,
    item_id: String,
    title: String,
    meta: String,
    folder: String,
    new_folder: String,
    folders: Vec<String>,
}

/// File-name stem for a generated share artifact: deck
/// titles are user text, so path separators and control
/// characters fold to underscores; a title with nothing
/// usable left falls back to a neutral stem.
pub(super) fn sanitize_file_stem(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "分享稿件".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The share options row every form carries (share
/// architecture, 2026-12-15): optional lifetime and
/// optional acquisition password, one seat for
/// person / department / group / link alike.
fn share_options_ui(ui: &mut egui::Ui, valid_days: &mut i64, password: &mut String) {
    ui.add_space(10.0);
    super::modal_kit::section_label(ui, tr("有效期"));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (label, days) in [
            ("长期", 0i64),
            ("1 天", 1),
            ("5 天", 5),
            ("7 天", 7),
            ("30 天", 30),
        ] {
            if ui.selectable_label(*valid_days == days, tr(label)).clicked() {
                *valid_days = days;
            }
        }
    });
    ui.add_space(8.0);
    super::modal_kit::section_label(ui, tr("分享密码（可选）"));
    ui.add_space(6.0);
    ui.add_sized(
        [ui.available_width(), 30.0],
        egui::TextEdit::singleline(password)
            .password(true)
            .hint_text(tr("设置后，对方获取时需输入（含收件箱打开 / 保存）")),
    );
}

fn department_depth(departments: &[Value], id: &str) -> usize {
    let mut depth = 0;
    let mut current = id.to_string();
    for _ in 0..departments.len() {
        let Some(dept) = departments.iter().find(|dept| s(dept, "id") == current) else {
            break;
        };
        let Some(parent) = dept["parent_id"].as_str() else {
            break;
        };
        depth += 1;
        current = parent.to_string();
    }
    depth
}

impl App {
    pub(super) fn share_dialogs_ui(&mut self, ctx: &egui::Context) {
        self.share_dialog_ui(ctx);
        self.pull_dialog_ui(ctx);
        self.share_code_dialog_ui(ctx);
        self.share_sent_dialog_ui(ctx);
        self.share_unlock_dialog_ui(ctx);
    }

    /// Whether this inbox share stands password-locked
    /// for me (tail D). Rows from an older server carry
    /// no password_unlocked stamp; has_password alone
    /// then reads locked, and the unlock door (or its
    /// refusal) settles the truth.
    pub(super) fn share_locked(&self, item: &Value) -> bool {
        item["has_password"] == true && item["password_unlocked"] != true
    }

    /// Open the unlock dialog for a locked inbox share,
    /// remembering the gesture it interrupted.
    pub(super) fn open_share_unlock(
        &mut self,
        item: &Value,
        action: ShareUnlockAction,
    ) {
        self.share_unlock_dialog = Some(ShareUnlockState {
            item: item.clone(),
            action,
            password: String::new(),
            error: String::new(),
        });
    }

    fn share_unlock_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.share_unlock_dialog.take() else {
            return;
        };
        let mut submit = false;
        let title = s(&state.item, "title");
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("share-unlock"),
                tr("输入分享密码"),
                ChromeIcon::Share,
            )
            .subtitle(tr("这份分享设置了密码，输入正确后即可打开或保存"))
            .width(460.0),
            |ui| {
                ui.label(
                    egui::RichText::new(title.clone())
                        .strong()
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(10.0);
                let response = ui.add_sized(
                    [ui.available_width(), 30.0],
                    egui::TextEdit::singleline(&mut state.password)
                        .password(true)
                        .hint_text(tr("分享密码")),
                );
                if response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                {
                    submit = true;
                }
                if !state.error.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(state.error.clone())
                            .size(12.0)
                            .color(palette_color(ROSE)),
                    );
                }
                submit = super::modal_kit::footer(ui, tr("解锁"), true) || submit;
            },
        );
        if dialog.should_close() && !submit {
            return;
        }
        if submit {
            if !self.require_org_online("输入分享密码") {
                self.share_unlock_dialog = Some(state);
                return;
            }
            let share_id = s(&state.item, "id");
            let password = state.password.trim().to_string();
            self.org_write_submit(
                OrgChannel::Rest,
                "POST",
                format!("/v1/shares/{share_id}/unlock"),
                Some(json!({ "password": password })),
                OrgWriteCtx::new("share:unlock").shape(OrgShape::ShareUnlock {
                    item: state.item.clone(),
                    action: state.action,
                }),
            );
            return;
        }
        self.share_unlock_dialog = Some(state);
    }

    /// The unlock landing (tail D): success stamps the
    /// inbox row unlocked and replays the interrupted
    /// gesture; failure reopens the dialog with the
    /// server's verdict in its error seat.
    pub(super) fn share_unlock_landed(
        &mut self,
        item: Value,
        action: ShareUnlockAction,
        outcome: Result<Value, CallFail>,
    ) {
        match outcome {
            Ok(_) => {
                let share_id = s(&item, "id");
                for row in self.inbox.iter_mut() {
                    if s(row, "id") == share_id {
                        row["password_unlocked"] = json!(true);
                    }
                }
                let mut item = item;
                item["password_unlocked"] = json!(true);
                match action {
                    ShareUnlockAction::Open => {
                        let kind = s(&item, "item_kind");
                        if kind == "product" {
                            self.open_shared_product(&s(&item, "item_id"));
                        } else {
                            self.open_shared_ref(
                                &kind,
                                &s(&item, "item_id"),
                                &s(&item, "title"),
                            );
                        }
                    }
                    ShareUnlockAction::Save => {
                        let sid = s(&item, "id");
                        self.open_pull_dialog(&item, Some(sid));
                    }
                    ShareUnlockAction::Snapshot => {
                        self.claim_share_snapshot(
                            &s(&item, "id"),
                            &s(&item, "title"),
                        );
                    }
                }
            }
            Err(e) => {
                self.share_unlock_dialog = Some(ShareUnlockState {
                    item,
                    action,
                    password: String::new(),
                    error: e.into_string(),
                });
            }
        }
    }

    /// Auto-claim a link share's follow-latest package
    /// (tail D): fired by the instant channel's
    /// share_update for a link this user already
    /// claimed and saved. Identity alone claims it;
    /// the landing imports it as a fresh copy.
    pub(super) fn auto_claim_link_update(&mut self, ref_id: &str) {
        if !self.org_online() || self.user.is_none() {
            return;
        }
        let _ = self.submit_produce(
            RemoteKind::LinkClaim,
            "link-update-claim",
            ProduceJob::LinkUpdateClaim {
                ref_id: ref_id.to_string(),
            },
            ProduceCtx::LinkUpdate,
        );
    }

    /// The auto-update landing: a new package imports
    /// at once (or queues behind a running import);
    /// the copy already in my library is never
    /// overwritten — each side edits its own library.
    pub(super) fn finish_link_update(&mut self, report: &Value) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            self.say_important(format!("分享新版自动同步失败：{e}"));
            return;
        }
        if report["updated"] != true {
            return;
        }
        let title = s(report, "title");
        let path = std::path::PathBuf::from(s(report, "path"));
        if self.importing.is_some() {
            self.link_update_queue.push((title, path));
            return;
        }
        let folder_id = self.content.folder_filter.clone();
        self.import_ppt_path(path, folder_id, None);
        self.msg = format!(
            "「{title}」新版已自动同步到我的库，你原来的副本未被覆盖"
        );
    }

    /// Drain one queued auto-update package whenever
    /// the import pipeline idles (frame point beside
    /// the paste queue).
    pub(super) fn drain_link_update_queue(&mut self) {
        if self.importing.is_some() || self.link_update_queue.is_empty() {
            return;
        }
        let (title, path) = self.link_update_queue.remove(0);
        let folder_id = self.content.folder_filter.clone();
        self.import_ppt_path(path, folder_id, None);
        self.msg = format!(
            "「{title}」新版已自动同步到我的库，你原来的副本未被覆盖"
        );
    }

    pub(super) fn open_share_dialog(&mut self, item: &Value) {
        // The dialog hosts two coexisting share forms (user
        // ruling 2026-11-24): the server forms (个人 / 部门 /
        // 群组, POST /v1/shares) and the export-style 链接
        // form, which is login-free and works offline. The
        // dialog therefore opens unconditionally and starts on
        // the 链接 tab whenever the server forms are not usable
        // right now; the server forms keep their gates at the
        // send point in share_dialog_ui (the org-online
        // re-check from audit issue 4, plus the identity check
        // that used to sit here).
        let pages = i(item, "page_count").max(0);
        let meta = if pages > 0 {
            format!("{} 页 · 维护人 {}", pages, s(item, "submitted_by"))
        } else {
            format!("维护人 {}", s(item, "submitted_by"))
        };
        self.open_share_dialog_subject(
            ShareSubject::Item(item.clone()),
            s(item, "id"),
            s(item, "title"),
            meta,
        );
    }

    /// Open the share dialog on a subject the bottom bar
    /// resolved (user ruling 2026-11-30). The two share
    /// forms coexist exactly as they do for a showroom
    /// item; a subject with no server referent starts on
    /// the 链接 tab and the server forms gate themselves
    /// in share_dialog_ui — the contacts preload below
    /// serves the server forms of any subject that has a
    /// referent.
    pub(super) fn open_share_dialog_subject(
        &mut self,
        subject: ShareSubject,
        item_id: String,
        title: String,
        meta: String,
    ) {
        let server_ready = self.org_online();
        let server_subject = subject.server_share_kind().is_some();
        let mut state = ShareDialogState {
            item_id,
            subject,
            title,
            meta,
            mode: if server_ready && server_subject {
                ShareMode::Person
            } else {
                ShareMode::Link
            },
            target: String::new(),
            note: String::new(),
            valid_days: 0,
            password: String::new(),
            search: String::new(),
            contacts: Vec::new(),
            reload_contacts: server_ready && server_subject,
            link: String::new(),
            link_error: String::new(),
            link_note: String::new(),
            lan_code: String::new(),
            lan_link: String::new(),
            lan_error: String::new(),
        };
        if server_ready && server_subject {
            // P4 sync-registered: share-dialog constructor
            // contacts read — best-effort (the dialog opens
            // regardless); an already-open dialog's re-read
            // rides the TM ContactsReread flight instead.
            if let Ok(response) = self.call("GET", "/v1/org/contacts", None) {
                state.contacts = response["users"].as_array().cloned().unwrap_or_default();
                state.target = state
                    .contacts
                    .iter()
                    .find(|user| s(user, "id") != self.my_id)
                    .map(|user| s(user, "id"))
                    .unwrap_or_default();
                state.reload_contacts = false;
            }
        }
        self.share_dialog = Some(state);
    }

    fn share_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.share_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut copy_link = false;
        let mut copy_lan_code = false;
        let subtitle = format!("「{}」 · {}", state.title, state.meta);
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("share-deck"),
                if matches!(state.subject, ShareSubject::Item(_)) {
                    tr("分享这套演示稿")
                } else {
                    tr("分享")
                },
                ChromeIcon::Share,
            )
            .subtitle(&subtitle)
            .width(680.0),
            |ui| {
                let previous_mode = state.mode;
                if let Some(view) = segmented(
                    ui,
                    &["个人", "部门", "群组", "链接"],
                    match state.mode {
                        ShareMode::Person => 0,
                        ShareMode::Department => 1,
                        ShareMode::Group => 2,
                        ShareMode::Link => 3,
                    },
                ) {
                    state.mode = match view {
                        0 => ShareMode::Person,
                        1 => ShareMode::Department,
                        2 => ShareMode::Group,
                        _ => ShareMode::Link,
                    };
                }
                if state.mode != previous_mode {
                    state.target.clear();
                    state.search.clear();
                    state.reload_contacts = state.mode == ShareMode::Person;
                }
                // The 链接 form generates on its footer
                // gesture (share architecture, 2026-12-15):
                // lifetime and password are chosen first,
                // then one 生成链接 routes automatically —
                // organization server when signed in to
                // one, this machine on the LAN otherwise.
                // Fixed body height (user ruling 2026-12-12):
                // the dialog height never changes across tabs;
                // it is set by the tallest tab （群组： 220 list
                // + 有效期 block + 附言）, shorter tabs leave
                // blank space below their content instead of
                // shrinking the dialog. The unsupported-subject
                // note rides inside the fixed region too, so
                // its appearing/disappearing cannot jump the
                // height either.
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 500.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                if state.subject.server_share_kind().is_none()
                    && state.mode != ShareMode::Link
                {
                    ui.label(
                        egui::RichText::new(tr(
                            "这份内容不在演示厅中，个人 / 部门 / 群组分享暂不支持，请使用链接分享。",
                        ))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                }
                ui.add_space(14.0);
                match state.mode {
                    ShareMode::Person => {
                        super::modal_kit::section_label(ui, tr("选择收件人"));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let response = ui.add_sized(
                                [ui.available_width() - 78.0, 28.0],
                                egui::TextEdit::singleline(&mut state.search)
                                    .hint_text(tr("搜索公司通讯录姓名或账号")),
                            );
                            if (response.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                                || ui.button(tr("搜索")).clicked()
                            {
                                state.reload_contacts = true;
                            }
                        });
                        super::modal_kit::section_label(ui, tr("公司通讯录"));
                        if !self.my_contacts.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(tr("常用联系人："))
                                        .size(11.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                                for name in &self.my_contacts {
                                    // Q1: frequent contacts are
                                    // remembered by name, but a
                                    // name is not an identity —
                                    // auto-pick only on a unique
                                    // match. Same-name colleagues
                                    // fall back to search, where
                                    // the picker rows carry the
                                    // department / username and
                                    // the target lands by user id.
                                    let mut matches = state.contacts.iter().filter(|c| {
                                        s(c, "display_name") == *name || s(c, "username") == *name
                                    });
                                    let matched = match (matches.next(), matches.next()) {
                                        (Some(only), None) => Some(only),
                                        _ => None,
                                    };
                                    let selected = matched
                                        .map(|c| s(c, "id") == state.target)
                                        .unwrap_or(false);
                                    if ui.selectable_label(selected, name).clicked() {
                                        if let Some(c) = matched {
                                            state.target = s(c, "id");
                                        } else {
                                            state.search = name.clone();
                                            state.reload_contacts = true;
                                        }
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("share-contacts")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                if state.contacts.is_empty() {
                                    if self.role() == "member" {
                                        ui.label(tr(
                                            "普通成员不可浏览公司通讯录，可切换到群组分享。",
                                        ));
                                    } else {
                                        ui.label(tr("没有匹配的同事"));
                                    }
                                }
                                for contact in &state.contacts {
                                    let id = s(contact, "id");
                                    let selected = state.target == id;
                                    let name = s(contact, "display_name");
                                    let detail = if s(contact, "dept_name").is_empty() {
                                        s(contact, "username")
                                    } else {
                                        s(contact, "dept_name")
                                    };
                                    if super::modal_kit::choice_row(ui, &name, &detail, selected) {
                                        state.target = id;
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                    }
                    ShareMode::Department => {
                        super::modal_kit::section_label(ui, tr("选择部门"));
                        ui.label(
                            egui::RichText::new(tr("部门全体成员（含子部门）可见。"))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                        ui.add_space(6.0);
                        let departments = self.org["departments"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default();
                        egui::ScrollArea::vertical()
                            .id_salt("share-departments")
                            .max_height(160.0)
                            .show(ui, |ui| {
                                for dept in departments {
                                    let id = s(&dept, "id");
                                    let depth = department_depth(
                                        self.org["departments"]
                                            .as_array()
                                            .map(Vec::as_slice)
                                            .unwrap_or_default(),
                                        &id,
                                    );
                                    let selected = state.target == id;
                                    let name =
                                        format!("{}{}", "　".repeat(depth), s(&dept, "name"));
                                    if super::modal_kit::choice_row(ui, &name, "", selected) {
                                        state.target = id;
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                    }
                    ShareMode::Group => {
                        super::modal_kit::section_label(ui, tr("选择群组"));
                        ui.label(
                            egui::RichText::new(tr("群组全体成员可见可用。"))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical()
                            .id_salt("share-groups")
                            .max_height(160.0)
                            .show(ui, |ui| {
                                if self.my_teams.is_empty() {
                                    // The "no groups" line is only
                                    // honest when the list is known
                                    // empty — a session whose server
                                    // stopped answering (or failed
                                    // validation at launch) and has
                                    // no floor to show says so
                                    // instead of claiming the user
                                    // never joined a group.
                                    let unreachable = !self.org_online()
                                        && self
                                            .active
                                            .and_then(|i| self.conns.get(i))
                                            .is_some_and(|c| {
                                                matches!(
                                                    c.status,
                                                    ConnStatus::Connected
                                                        | ConnStatus::Failed
                                                )
                                            });
                                    if unreachable {
                                        ui.label(tr("暂时连不上服务器，群组名单暂不可用"));
                                    } else {
                                        ui.label(tr("还没有加入任何群组"));
                                    }
                                }
                                for group in &self.my_teams {
                                    let id = s(group, "id");
                                    let selected = state.target == id;
                                    let member_count = group["members"]
                                        .as_array()
                                        .map(Vec::len)
                                        .unwrap_or_default();
                                    let name = s(group, "name");
                                    let detail = format!("{member_count} 位成员");
                                    if super::modal_kit::choice_row(ui, &name, &detail, selected) {
                                        state.target = id;
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                        ui.label(
                            egui::RichText::new(tr(
                                "分享的对应版本会在服务器存一份快照，分享者不在线群组成员也能看；管理权归对应层级及之上管理员。",
                            ))
                            .size(11.5)
                            .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ShareMode::Link => {
                        // Auto-route (share architecture,
                        // 2026-12-15): signed in to an
                        // organization — the package lands
                        // on the organization server, the
                        // sharer need not stay online; not
                        // in the same organization — this
                        // machine is the server on the LAN,
                        // and recipients are told the
                        // sharer is offline when it is down.
                        let org_route =
                            self.org_online() && self.named_session_active();
                        egui::Frame::new()
                            .fill(palette_color(FIELD_BG))
                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                            .corner_radius(12)
                            .inner_margin(egui::Margin::same(14))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(36.0, 36.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        icon_rect,
                                        9,
                                        palette_color(ACCENT_SOFT),
                                    );
                                    ChromeIcons.paint(
                                        ui,
                                        ChromeIcon::Link,
                                        icon_rect.center(),
                                        18.0,
                                        ACCENT_DEEP,
                                    );
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        let lan_route = !state.lan_code.is_empty();
                                        ui.label(mini_title_text(tr(if lan_route {
                                            "局域网链接 · 本机为服务器"
                                        } else if org_route {
                                            "组织服务器链接"
                                        } else {
                                            "局域网链接 · 本机为服务器"
                                        })));
                                        ui.label(
                                            egui::RichText::new(tr(if lan_route {
                                                "与对方在同一局域网时可获取保存；你下线或关闭局域网分享后，对方会提示分享者不在线。"
                                            } else if org_route {
                                                "同组织同事凭链接获取保存到我的库，你不在线也能打开；内容更新后链接跟随最新。"
                                            } else {
                                                "当前未连接组织服务器：将以本机为服务器走局域网，对方需与你在同一局域网，你下线后对方会提示分享者不在线。"
                                            }))
                                            .size(11.5)
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                if !state.link.is_empty() {
                                    if !state.lan_code.is_empty() {
                                        ui.horizontal(|ui| {
                                            super::modal_kit::section_label(
                                                ui,
                                                tr("分享码"),
                                            );
                                            ui.label(
                                                egui::RichText::new(format_share_code(
                                                    &state.lan_code,
                                                ))
                                                .strong()
                                                .size(18.0)
                                                .color(palette_color(TEXT_MAIN)),
                                            );
                                            if ui.button(tr("复制分享码")).clicked() {
                                                copy_lan_code = true;
                                            }
                                        });
                                        ui.add_space(8.0);
                                    }
                                    ui.horizontal(|ui| {
                                        let mut shown = state.link.clone();
                                        ui.add_sized(
                                            [ui.available_width() - 92.0, 30.0],
                                            egui::TextEdit::singleline(&mut shown),
                                        );
                                        if ui.button(tr("复制链接")).clicked() {
                                            copy_link = true;
                                        }
                                    });
                                    if !state.link_note.is_empty() {
                                        ui.add_space(8.0);
                                        ui.label(
                                            egui::RichText::new(state.link_note.clone())
                                                .size(11.5)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                    if !self.lan_share_on && !state.lan_code.is_empty() {
                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new(tr(
                                                "你已在设置中关闭局域网分享：对方现在无法保存；开启后即可保存。",
                                            ))
                                            .size(11.5)
                                            .color(palette_color(CHIP_ORANGE_FG)),
                                        );
                                    }
                                } else if !state.link_error.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "分享链接生成失败：{}",
                                            state.link_error
                                        ))
                                        .size(12.0)
                                        .color(palette_color(ROSE)),
                                    );
                                } else {
                                    ui.label(
                                        egui::RichText::new(tr(
                                            "选好有效期与密码（可选）后点「生成链接」，统一可存进对方的库。",
                                        ))
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                    );
                                }
                            });
                    }
                }
                share_options_ui(ui, &mut state.valid_days, &mut state.password);
                {
                    ui.add_space(14.0);
                    super::modal_kit::section_label(ui, tr("附言（可选）"));
                    ui.add_space(6.0);
                    ui.add_sized(
                        [ui.available_width(), 54.0],
                        egui::TextEdit::multiline(&mut state.note)
                            .hint_text(tr("给收件人补充说明"))
                            .margin(egui::vec2(10.0, 8.0)),
                    );
                }
                    },
                );
                let can_send = if state.mode == ShareMode::Link {
                    // Generation is never gated; the
                    // route is chosen automatically at
                    // generation (organization server or
                    // LAN), and the receiver-side gates
                    // sit at acquisition.
                    true
                } else {
                    // The server forms share a subject by
                    // reference; a subject with no server
                    // referent can only ride the link form
                    // (user ruling 2026-11-30).
                    state.subject.server_share_kind().is_some() && !state.target.is_empty()
                };
                submit = super::modal_kit::footer(
                    ui,
                    if state.mode == ShareMode::Link {
                        if state.link.is_empty() {
                            tr("生成链接")
                        } else {
                            tr("复制链接")
                        }
                    } else {
                        tr("发送分享")
                    },
                    can_send,
                );
            },
        );
        if copy_link {
            ctx.copy_text(state.link.clone());
            self.msg = "链接已复制".into();
        }
        if copy_lan_code {
            ctx.copy_text(state.lan_code.clone());
            self.msg = "分享码已复制".into();
        }
        if state.reload_contacts {
            // Async P3: the re-read rides a GET flight; the
            // landing applies the assignment to the open
            // dialog (`on_contacts_reread_landed`). The flag
            // clears at submit exactly as the sync seat
            // cleared it after its attempt.
            let query = state.search.trim().to_string();
            let _ = self.remote_submit_get(
                RemoteKind::ContactsReread,
                "contacts",
                format!("/v1/org/contacts?q={}", query_component(&query)),
            );
            state.reload_contacts = false;
        }
        if dialog.should_close() {
            return;
        }
        if submit {
            // The 链接 form (share architecture,
            // 2026-12-15): the first submit generates,
            // routing automatically — organization
            // server when a named org session stands
            // (the package then waits on the server,
            // sharer offline or not), this machine on
            // the LAN otherwise (the offer registers
            // locally; recipients are told the sharer
            // is offline when it goes down). The second
            // submit copies the link and closes.
            if state.mode == ShareMode::Link {
                if !state.link.is_empty() {
                    ctx.copy_text(state.link.clone());
                    self.msg = "链接已复制".into();
                    return;
                }
                state.link_error.clear();
                if self.org_online() && self.named_session_active() {
                    match self.generate_share_link(state) {
                        Some(s) => self.share_dialog = Some(s),
                        None => {}
                    }
                } else {
                    self.generate_lan_share(&mut state);
                    if state.lan_error.is_empty() {
                        state.link = state.lan_link.clone();
                        state.link_note =
                            "已走局域网：对方需与你在同一局域网获取，你下线后对方会提示分享者不在线。"
                                .into();
                    } else {
                        state.link_error = state.lan_error.clone();
                    }
                    self.share_dialog = Some(state);
                }
                return;
            }
            // Execution-point re-check (audit issue 4): the
            // dialog may have been opened while online and the
            // network dropped since — an open-time gate is not
            // enough. On a failed check the dialog stays open
            // with its draft intact. The identity check sits at
            // this same point: since the 链接 form landed
            // (2026-11-24) the dialog opens without gates so
            // the link form stays login-free, and the server
            // forms enforce both gates here instead.
            let Some(item_kind) = state.subject.server_share_kind() else {
                self.msg = "这份内容只能通过链接分享".into();
                self.share_dialog = Some(state);
                return;
            };
            if !self.require_org_online("分享给…") {
                self.share_dialog = Some(state);
                return;
            }
            if !self.need_identity("分享给…") {
                self.share_dialog = Some(state);
                return;
            }
            let target_kind = match state.mode {
                ShareMode::Person => "user",
                ShareMode::Department => "dept",
                ShareMode::Group => "group",
                ShareMode::Link => unreachable!(),
            };
            // Async P2-C: the POST rides the TM; the dialog
            // closes on the gesture exactly as it closed on
            // the synchronous call's return, and the landing
            // (`share_created_landed`) speaks the verdict —
            // the code dialog or the plain sent line.
            self.org_write_submit(
                OrgChannel::Rest,
                "POST",
                "/v1/shares".to_string(),
                Some(json!({
                    "item_kind": item_kind,
                    "item_id": state.item_id,
                    "target_kind": target_kind,
                    "target_id": state.target,
                    "note": state.note.trim(),
                    "valid_days": state.valid_days,
                    "password": state.password.trim(),
                })),
                OrgWriteCtx::new("share:create")
                    .err_prefix("分享失败：")
                    .shape(OrgShape::ShareCreate {
                        valid_days: state.valid_days,
                    }),
            );
            return;
        }
        self.share_dialog = Some(state);
    }

    /// The share creation's landing (async P2-C): every
    /// server share carries a code (share-code ruling
    /// 2026-11-30) — show it in its own dialog so the sender
    /// can hand it over. An older server answers without
    /// one — fall back to the plain toast.
    pub(super) fn share_created_landed(&mut self, response: &Value, valid_days: i64) {
        let code = s(response, "code");
        if code.is_empty() {
            self.msg = "分享已发送".into();
        } else {
            self.share_sent_dialog = Some(ShareSentState {
                code,
                valid_days,
            });
        }
    }

    /// Open the merged fetch dialog (prototype 粘贴链接 +
    /// share-code entry merged into one, user ruling
    /// 2026-11-30). The entry lives in the showroom
    /// sidebar's bottom action slot, 分享 zone only. The
    /// dialog opens ungated: the legacy file-link arm is
    /// login-free and offline (it resolves to a PPTX file
    /// on disk); the code and true-link token arms keep
    /// their org gates, checked at fetch time in
    /// share_code_dialog_ui — the pull dialog's
    /// confirm-time pattern.
    pub(super) fn open_share_fetch_dialog(&mut self) {
        self.share_code_dialog = Some(ShareCodeState {
            input: String::new(),
            password: String::new(),
            resolved: None,
            error: String::new(),
            link_resolved: None,
            link_token: String::new(),
        });
    }

    fn share_code_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.share_code_dialog.take() else {
            return;
        };
        let mut want_fetch = false;
        let mut do_save = false;
        let mut do_link_save = false;
        let mut do_open = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("share-code-open"),
                tr("粘贴链接 / 分享码"),
                ChromeIcon::Share,
            )
            .subtitle(tr(
                "粘贴同事发来的分享链接或 8 位分享码，获取后保存到你的库或直接打开",
            ))
            .width(520.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("链接或分享码"));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let response = ui.add_sized(
                        [ui.available_width() - 78.0, 30.0],
                        egui::TextEdit::singleline(&mut state.input)
                            .hint_text(tr("粘贴分享链接，或输入如 K7QX-9MDP 的分享码")),
                    );
                    if (response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        || ui.button(tr("获取")).clicked()
                    {
                        want_fetch = true;
                    }
                });
                ui.add_space(8.0);
                ui.add_sized(
                    [ui.available_width(), 30.0],
                    egui::TextEdit::singleline(&mut state.password)
                        .password(true)
                        .hint_text(tr("分享密码（如对方设置了）")),
                );
                if !state.error.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(state.error.clone())
                            .size(12.0)
                            .color(palette_color(ROSE)),
                    );
                }
                if let Some(item) = &state.resolved {
                    ui.add_space(12.0);
                    egui::Frame::new()
                        .fill(palette_color(FIELD_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(s(item, "title"))
                                    .strong()
                                    .size(13.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · 来自 {} · {}",
                                    share_kind_label(&s(item, "item_kind")),
                                    s(item, "from_name"),
                                    if s(item, "item_kind") == "lan" {
                                        format!(
                                            "对方在线时可保存 · {}{}",
                                            share_expiry_text(i(item, "expires_ms")),
                                            if item["has_password"] == true {
                                                " · 需分享密码"
                                            } else {
                                                ""
                                            },
                                        )
                                    } else {
                                        share_expiry_text(i(item, "expires_ms"))
                                    },
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            if !s(item, "note").is_empty() {
                                ui.label(
                                    egui::RichText::new(s(item, "note"))
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            ui.add_space(8.0);
                            // A LAN share has no reference
                            // save: its one action is 加入
                            // 待保存， on the footer below.
                            if s(item, "item_kind") != "lan"
                                && ui.button(tr("保存到我的库")).clicked()
                            {
                                do_save = true;
                            }
                        });
                }
                if let Some(item) = &state.link_resolved {
                    ui.add_space(12.0);
                    egui::Frame::new()
                        .fill(palette_color(FIELD_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(s(item, "title"))
                                    .strong()
                                    .size(13.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · 来自 {} · {} · {}",
                                    share_kind_label(&s(item, "kind")),
                                    s(item, "from_name"),
                                    share_expiry_text(i(item, "expires_ms")),
                                    share_size_text(i(item, "size")),
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            if !s(item, "note").is_empty() {
                                ui.label(
                                    egui::RichText::new(s(item, "note"))
                                        .size(11.5)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            ui.add_space(8.0);
                            if ui.button(tr("保存到我的库")).clicked() {
                                do_link_save = true;
                            }
                        });
                }
                let resolved_lan = state
                    .resolved
                    .as_ref()
                    .is_some_and(|item| s(item, "item_kind") == "lan");
                do_open = super::modal_kit::footer(
                    ui,
                    if resolved_lan {
                        tr("加入待保存")
                    } else {
                        tr("打开")
                    },
                    state.resolved.is_some() || state.link_resolved.is_some(),
                );
            },
        );
        if dialog.should_close() {
            return;
        }
        if want_fetch {
            match classify_share_input(&state.input) {
                Ok(ShareFetch::Code(code)) => {
                    // The code channel: the server resolves
                    // first when it is reachable — its gates
                    // run at fetch time (see
                    // open_share_fetch_dialog). Async P3: the
                    // server leg rides a TM flight; the LAN
                    // fallback and the error seats run in
                    // `finish_resolve_code` — inline when no
                    // server leg stands at all (LAN ruling
                    // 2026-11-30: resolving a LAN code needs
                    // neither org gate).
                    if self.org_online() {
                        if !self.require_org_online("粘贴链接 / 分享码")
                            || !self.need_identity("粘贴链接 / 分享码")
                        {
                            self.share_code_dialog = Some(state);
                            return;
                        }
                        self.submit_share_resolve(state, false, code);
                        return;
                    }
                    self.finish_resolve_code(state, None, String::new(), &code);
                    return;
                }
                Ok(ShareFetch::Token(token)) => {
                    // The true-link channel: the server
                    // resolves first when it is reachable —
                    // its gates run at fetch time like the
                    // code channel's (DESIGN §4). Async P3:
                    // the server leg rides a TM flight; the
                    // LAN fallback and the error seats run in
                    // `finish_resolve_token` — inline when no
                    // server leg stands at all.
                    if self.org_online() {
                        if !self.require_org_online("粘贴链接 / 分享码")
                            || !self.need_identity("粘贴链接 / 分享码")
                        {
                            self.share_code_dialog = Some(state);
                            return;
                        }
                        self.submit_share_resolve(state, true, token);
                        return;
                    }
                    self.finish_resolve_token(state, None, String::new(), &token);
                    return;
                }
Ok(ShareFetch::Link(path)) => {
                    // The link channel: fetching the link IS
                    // importing the PPTX it points at, under
                    // the import gates, into the content
                    // wall's current folder — act_import_ppt's
                    // own target choice.
                    if !path.exists() {
                        state.error = format!("链接指向的文件不存在：{}", path.display());
                    } else if self.need_identity_local("导入 PPT") {
                        if self.importing.is_some() {
                            state.error = "正在导入，请稍候…".into();
                        } else {
                            let folder_id = self.content.folder_filter.clone();
                            self.import_ppt_path(path, folder_id, None);
                            return;
                        }
                    }
                }
Err(error) => {
                    state.resolved = None;
                    state.error = error;
                }
            }
        }
        if do_link_save {
            // Saving a true link = claiming the package
            // into my library through the import pipeline
            // (DESIGN §2). On failure the dialog stays open
            // with the summary intact.
            if !self.need_identity_local("保存分享链接") {
                self.share_code_dialog = Some(state);
                return;
            }
            if self.importing.is_some() {
                state.error = "正在导入，请稍候…".into();
                self.share_code_dialog = Some(state);
                return;
            }
            // Async P3: the claim rides a production flight;
            // the landing imports and speaks, or restores
            // this dialog with the error.
            self.submit_link_claim(state, false);
            return;
        }
        if do_save {
            if let Some(mut item) = state.resolved.clone() {
                if s(&item, "item_kind") == "lan" {
                    item["share_password"] = json!(state.password.trim());
                    self.lan_add_pending(&item);
                    return;
                }
                let share_id = s(&item, "id");
                self.open_pull_dialog(&item, Some(share_id));
            }
            return;
        }
        if do_open {
            if state.link_resolved.is_some() {
                // Opening a true link claims and imports it
                // the same way saving does — the package
                // becomes a local deck either way; the
                // import lands it on the content wall.
                if !self.need_identity_local("打开分享链接") {
                    self.share_code_dialog = Some(state);
                    return;
                }
                if self.importing.is_some() {
                    state.error = "正在导入，请稍候…".into();
                    self.share_code_dialog = Some(state);
                    return;
                }
                // Async P3: the claim rides a production
                // flight; the landing imports and speaks, or
                // restores this dialog with the error.
                self.submit_link_claim(state, true);
                return;
            }
            if let Some(mut item) = state.resolved.clone() {
                if s(&item, "item_kind") == "lan" {
                    // The footer's 加入待保存 for a LAN
                    // share: metadata lands in 待保存；
                    // the content moves at save time.
                    item["share_password"] = json!(state.password.trim());
                    self.lan_add_pending(&item);
                    return;
                }
                self.open_resolved_share(&item);
            }
            return;
        }
        self.share_code_dialog = Some(state);
    }

    /// Open a code-resolved share (share-code ruling
    /// 2026-11-30): decks open in the showroom, legacy
    /// indexes land on #7c, canonical indexes on the
    /// canonical index face, units on #101 — the same
    /// doors the share cards use.
    fn open_resolved_share(&mut self, item: &Value) {
        let kind = s(item, "item_kind");
        let item_id = s(item, "item_id");
        match kind.as_str() {
            "unit" => {
                self.page = Page::Content;
                self.open_unit_detail(&item_id);
            }
            "index" => {
                self.page = Page::Index;
                self.open_index_face();
            }
            // A canonical index share lands on the
            // canonical index face (line SR3-d) — the same
            // landing the product materials use.
            "module_index" => {
                self.pd_open_canonical_index(&item_id);
            }
            // A product share lands on the product detail
            // (#11b) through the shared-card door — the
            // deck door below rejects non-showroom kinds
            // (merge-line small fix, 2026-11-30; watch
            // report 2026-11-30-c60de862).
            "product" => {
                self.open_shared_product(&item_id);
            }
            _ => {
                if self.org_online() && !self.showroom_live.iter().any(|x| s(x, "id") == item_id) {
                    self.reread_showroom_live();
                }
                self.open_deck_for_ref(&kind, &item_id, &s(item, "title"));
            }
        }
    }

    fn share_sent_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(state) = self.share_sent_dialog.take() else {
            return;
        };
        let mut copy_code = false;
        let mut done = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("share-sent-code"),
                tr("分享已发送"),
                ChromeIcon::Share,
            )
            .subtitle(tr(
                "把分享码告诉同事，对方在演示厅「分享」左栏「粘贴链接 / 分享码」粘贴即可保存或打开",
            ))
            .width(460.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("分享码"));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format_share_code(&state.code))
                            .strong()
                            .size(22.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(10.0);
                    if ui.button(tr("复制分享码")).clicked() {
                        copy_code = true;
                    }
                });
                if state.valid_days > 0 {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "有效期 {} 天，到期后收件人将看不到这份分享。",
                            state.valid_days
                        ))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                    );
                }
                done = super::modal_kit::footer(ui, tr("完成"), true);
            },
        );
        if copy_code {
            ctx.copy_text(state.code.clone());
            self.msg = "分享码已复制".into();
            self.share_sent_dialog = Some(state);
            return;
        }
        if dialog.should_close() || done {
            return;
        }
        self.share_sent_dialog = Some(state);
    }

    /// The 链接 share form (the prototype shareDlg's fourth
    /// The 局域网 share form (user ruling 2026-11-30):
    /// assemble the subject's artifact exactly the way
    /// the link form acquires it, park it in the LAN
    /// cache, and register the offer on this machine
    /// under a fresh code AND a true-link token
    /// (lan_share.rs design §9). Generation is never
    /// gated — with the settings switch off the offer
    /// registers all the same and simply cannot be saved
    /// until the sender turns the feature on.
    fn generate_lan_share(&mut self, state: &mut ShareDialogState) {
        let acquired = match &state.subject {
            ShareSubject::Item(_) => self.share_link_bytes(&state.item_id),
            ShareSubject::Pages { pages, .. } => self.share_pages_bytes(pages),
            ShareSubject::ModuleIndex { index_id, .. } => {
                self.share_module_index_bytes(index_id)
            }
            ShareSubject::Product { product_id, .. } => self.share_product_bytes(product_id),
            ShareSubject::ModuleVersion { version_id, .. } => {
                self.canon_version_deck_bytes(version_id)
            }
            ShareSubject::ModuleVersions { version_ids, .. } => {
                self.canon_versions_deck_bytes(version_ids)
            }
            ShareSubject::ModulePages {
                version_id, slots, ..
            } => self.canon_version_subset_bytes(version_id, slots),
        };
        let bytes = match acquired {
            Ok(bytes) => bytes,
            Err(e) => {
                state.lan_error = format!("分享内容组装失败：{e}");
                return;
            }
        };
        // The export gate (PPTX exits audit): the sync
        // seat's LAN write is a real .pptx landing — the
        // receiver imports it through the structural
        // checker, but a deck Qimu itself would refuse to
        // export must not leave through the share door
        // either. The async share family gates at its
        // acquisition exit (acquire_subject); this seat
        // assembles through the share_*_bytes family
        // directly, so its gate stands here, before the
        // cache write, reported in the same seat as an
        // assembly failure.
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            state.lan_error = format!("分享内容组装失败：{e}");
            return;
        }
        let code = qimu_core::auth::new_share_code();
        let (locator, token) = super::lan_share::lan_mint_token();
        let dir = cache_dir().join("share-lan");
        let path = dir.join(format!("{code}.pptx"));
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &bytes)) {
            state.lan_error = format!("分享文件写入失败：{e}");
            return;
        }
        let kind_label = match &state.subject {
            ShareSubject::Item(_) => "演示稿",
            ShareSubject::Pages { .. } => "演示稿",
            ShareSubject::ModuleIndex { .. } => "索引",
            ShareSubject::ModuleVersion { .. }
            | ShareSubject::ModuleVersions { .. }
            | ShareSubject::ModulePages { .. } => "模块",
            ShareSubject::Product { .. } => "产品",
        };
        let password_hash = if state.password.trim().is_empty() {
            String::new()
        } else {
            qimu_core::auth::hash_password(state.password.trim()).unwrap_or_default()
        };
        self.lan_service.register_offer(super::lan_share::LanOffer {
            code: code.clone(),
            locator,
            token: token.clone(),
            title: state.title.clone(),
            kind_label: kind_label.to_string(),
            note: state.note.trim().to_string(),
            path,
            size: bytes.len() as u64,
            created_ms: client_now_ms(),
            expires_ms: if state.valid_days > 0 {
                client_now_ms() + state.valid_days.min(3650) * 86_400_000
            } else {
                0
            },
            password_hash,
        });
        state.lan_code = code;
        state.lan_link = super::lan_share::lan_link_for(&token);
        state.lan_error.clear();
    }

    /// The 链接 share form's generation (async P3): the
    /// acquisition + the named session's upload ride one TM
    /// production flight; the artifact write and the link
    /// fields settle in `finish_share_link`. Returns the
    /// state when it settled inline (only the both-absent
    /// refusal can — every other road parks), None when the
    /// flight took it (the dialog closes meanwhile and the
    /// landing restores it).
    fn generate_share_link(
        &mut self,
        mut state: ShareDialogState,
    ) -> Option<ShareDialogState> {
        if self.local.is_none() && self.active.is_none() {
            state.link_error = CallFail::Transport(
                "remote: no local library and no active connection".into(),
            )
            .into_string();
            return Some(state);
        }
        let named = self.named_session_active();
        // The source identity the server package follows
        // to the latest (share architecture, 2026-12-15):
        // only subjects with a server referent have one.
        let (source_kind, source_id) = match &state.subject {
            ShareSubject::Item(_) => ("showroom".to_string(), state.item_id.clone()),
            ShareSubject::ModuleIndex { index_id, .. } => {
                ("module_index".to_string(), index_id.clone())
            }
            ShareSubject::Product { product_id, .. } => {
                ("product".to_string(), product_id.clone())
            }
            _ => (String::new(), String::new()),
        };
        let job = ProduceJob::ShareAcquire {
            subject: state.subject.clone(),
            upload: true,
            named,
            title: state.title.clone(),
            valid_days: state.valid_days,
            password: state.password.trim().to_string(),
            note: state.note.trim().to_string(),
            source_kind,
            source_id,
        };
        match self.remote_submit_produce(RemoteKind::ShareLinkGen, "share-link-gen", job) {
            SubmitResult::Flight(tok) => {
                self.produce_ctx.insert(
                    tok,
                    ProduceCtx::ShareLink {
                        state: Box::new(state),
                    },
                );
                None
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                state.link_error = f.into_string();
                Some(state)
            }
        }
    }

    /// The link generation's landing (async P3): the sync
    /// seat's tail, verbatim — the artifact write (its
    /// failure is 写入失败：{e} in the link_error seat), the
    /// file link, and the upload verdict's three shapes
    /// (a link, an empty link, an upload failure), or the
    /// unconnected note when no named session stood at
    /// submit. The dialog is restored with the state.
    pub(super) fn finish_share_link(
        &mut self,
        mut state: ShareDialogState,
        report: &Value,
    ) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            state.link_error = crate::error_text::humanize_error_text(e);
            self.share_dialog = Some(state);
            return;
        }
        let bytes = report
            .get("bytes_b64")
            .and_then(|v| v.as_str())
            .and_then(|d| b64d(d).ok())
            .unwrap_or_default();
        // Q8：无字节不再写空文件生成假链接。
        if bytes.is_empty() {
            state.link_error = "生成分享链接失败：未返回分享内容，请重试".into();
            self.share_dialog = Some(state);
            return;
        }
        let dir = cache_dir().join("share");
        let file_name = format!("{}.pptx", sanitize_file_stem(&state.title));
        let path = dir.join(&file_name);
        if let Err(e) = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, &bytes))
        {
            state.link_error =
                crate::error_text::humanize_error_text(&format!("写入失败：{e}"));
            self.share_dialog = Some(state);
            return;
        }
        let shown = path.display().to_string().replace('\\', "/");
        let file_link = if shown.starts_with('/') {
            format!("file://{shown}")
        } else {
            format!("file:///{shown}")
        };
        state.link_error.clear();
        if let Some(error) = report.get("upload_error").and_then(|v| v.as_str()) {
            // Auto-route fallback (share architecture,
            // 2026-12-15): the organization server did
            // not take the package, so this machine
            // serves it on the LAN instead — the link
            // stays a qimu:// link, recipients on the
            // same LAN fetch it while the sharer runs.
            self.generate_lan_share(&mut state);
            if state.lan_error.is_empty() {
                state.link = state.lan_link.clone();
                state.link_note = format!(
                    "上传组织服务器失败（{error}），已自动改走局域网：对方需与你在同一局域网获取，你下线后对方会提示分享者不在线。"
                );
            } else {
                state.link = file_link;
                state.link_note = format!("上传服务器失败（{error}），已生成本地文件链接。");
            }
        } else if let Some(link) = report.get("link").and_then(|v| v.as_str()) {
            if link.is_empty() {
                state.link = file_link;
                state.link_note = "服务器未返回链接，已生成本地文件链接。".into();
            } else {
                state.link = link.to_string();
                state.link_note.clear();
                record_link_token(
                    &s(report, "token"),
                    &state.title,
                    &path,
                );
            }
        } else {
            state.link = file_link;
            state.link_note =
                "当前未连接服务器，此链接需在连接服务器或与分享方同一局域网时打开；本地文件链接可直接发送文件导入。"
                    .into();
        }
        self.share_dialog = Some(state);
    }

    /// Submit a true-link claim (async P3): the claim POST
    /// and the artifact write ride the production flight;
    /// the import runs in `finish_link_claim`. The caller's
    /// gates (identity, already-importing) have already run,
    /// at the same seats as the sync flow. An immediate
    /// refusal restores the dialog with the error, exactly
    /// like the sync claim's failure.
    fn submit_link_claim(&mut self, state: ShareCodeState, open: bool) {
        let token = state.link_token.clone();
        let password = state.password.trim().to_string();
        match self.remote_submit_produce(
            RemoteKind::LinkClaim,
            "link-claim",
            ProduceJob::LinkClaim { token, password },
        ) {
            SubmitResult::Flight(tok) => {
                self.produce_ctx.insert(
                    tok,
                    ProduceCtx::LinkClaim {
                        state: Box::new(state),
                        open,
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                let mut state = state;
                state.error = f.into_string();
                self.share_code_dialog = Some(state);
            }
        }
    }

    /// The claim's landing (async P3): on success the
    /// package goes through the import pipeline and the
    /// branch's own success line speaks (the dialog stays
    /// closed, as the sync flow left it); on failure the
    /// dialog is restored with the error in its seat.
    pub(super) fn finish_link_claim(
        &mut self,
        mut state: ShareCodeState,
        open: bool,
        report: &Value,
    ) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            state.error = crate::error_text::humanize_error_text(e);
            self.share_code_dialog = Some(state);
            return;
        }
        let title = s(report, "title");
        let path = std::path::PathBuf::from(s(report, "path"));
        // Q8：无文件路径不再报「已保存」假成功，弹窗带
        // 错误回来可重试。
        if path.as_os_str().is_empty() {
            state.error = "获取分享失败：服务器未返回分享文件，请重试".into();
            self.share_code_dialog = Some(state);
            return;
        }
        let folder_id = self.content.folder_filter.clone();
        self.import_ppt_path(path, folder_id, None);
        self.msg = if open {
            format!("「{title}」已获取，正在导入，导入后可在内容墙打开")
        } else {
            format!("「{title}」已保存到我的库")
        };
    }



    /// Claim a share's server snapshot into my library
    /// (share architecture, 2026-12-15): the package as
    /// it stands on the server, sharer offline or source
    /// gone makes no difference; it lands through the
    /// import pipeline as an own copy.
    pub(super) fn claim_share_snapshot(&mut self, share_id: &str, title: &str) {
        if !self.require_org_online("保存快照到我的库") {
            return;
        }
        if self.importing.is_some() {
            self.msg = "正在导入，请稍候…".into();
            return;
        }
        match self.remote_submit_produce(
            RemoteKind::LinkClaim,
            "share-snapshot-claim",
            ProduceJob::ShareSnapshotClaim {
                share_id: share_id.to_string(),
            },
        ) {
            SubmitResult::Flight(tok) => {
                self.produce_ctx.insert(
                    tok,
                    ProduceCtx::SnapshotClaim {
                        title: title.to_string(),
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("保存快照失败：{}", f.into_string());
            }
        }
    }

    pub(super) fn finish_snapshot_claim(&mut self, title: &str, report: &Value) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            self.msg = format!("保存快照失败：{e}");
            return;
        }
        // A product snapshot already landed as this
        // library's own product with every material
        // kind (product snapshot line), its PPT
        // references rebuilt onto local objects
        // (cross-library snapshot line): the merged deck
        // beside it imports only as salvage when some
        // materials still do not open here (an old
        // multi-PPT manifest, a missing blob) — a whole
        // landing must not duplicate the deck into the
        // content wall under ids nothing references. A
        // product with no PPT material has no deck leg.
        let path = s(report, "path");
        let product_id = s(report, "product_id");
        let material_issues = report
            .get("material_issues")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        // Q8：既无文件也无产品落地，不报假成功。
        let landed_nothing = path.is_empty() && product_id.is_empty();
        if !path.is_empty()
            && (product_id.is_empty() || material_issues > 0)
        {
            let folder_id = self.content.folder_filter.clone();
            self.import_ppt_path(
                std::path::PathBuf::from(path),
                folder_id,
                None,
            );
        }
        if landed_nothing {
            self.msg = "保存快照失败：服务器未返回快照内容，请重试".into();
        } else if product_id.is_empty() {
            self.msg = format!("「{title}」快照已保存到我的库");
        } else {
            self.products.stale = true;
            self.msg = if material_issues > 0 {
                format!(
                    "「{title}」产品快照已保存到我的库，但有 {material_issues} 个材料在本机打不开（合并演示已另行导入，可在产品详情查看）"
                )
            } else {
                format!("「{title}」产品快照已保存到我的库（全部材料）")
            };
        }
    }

    /// The PPTX bytes behind the 链接 share form: local
    /// assembly first (a deck in the local library), the
    /// server's export as the fallback — the acquisition
    /// half of export_showroom_pptx without its save-dialog
    /// landing. Local assembly passes include_notes = true:
    /// the artifact is the unified notes-carrying PPTX the
    /// external-open doors hand out (user ruling
    /// 2026-11-30; the false this used to pass silently
    /// dropped the notes on the local path only).
    ///
    /// P4 twin note: this synchronous acquisition family
    /// has a worker twin in produce.rs (acquire_subject
    /// and its *_w helpers), audited leg-for-leg
    /// equivalent at P4 (2026-12-03) — the only
    /// differences are the transport seat and the twin's
    /// added title return. The craft both seats share
    /// (local-first verdict, payload extraction, split /
    /// assemble) lives in share_bytes.rs since converge
    /// batch 6; what remains per seat is the transport
    /// leg itself. The sync seat remains for the callers
    /// that consume bytes inline (the LAN share form, the
    /// present family, the view slots).
    fn share_link_bytes(&mut self, item_id: &str) -> Result<Vec<u8>, String> {
        if let Some((bytes, _)) = local_first(
            self.local
                .as_ref()
                .and_then(|local| local.assemble_showroom_in_language(item_id, true, &self.presentation_language(item_id))),
            "本地组装分享稿件失败，回退服务端导出",
        ) {
            return Ok(bytes);
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(json!({ "language": self.presentation_language(item_id), "kind": "personal", "include_notes": true })),
        )?;
        server_export_bytes(&v, "服务端导出未返回文件内容")
    }

    /// The PPTX bytes behind the link form for a temporary
    /// page sequence (user ruling 2026-11-30): every page
    /// is split out of its version's deck — acquired
    /// exactly the way load_unit_version_deck acquires it
    /// (the local assembly when the version is in this
    /// library, the REST fragment otherwise) — and the
    /// singles are assembled in sequence order with their
    /// speaker notes written back. Nothing is registered
    /// or persisted: the sequence exists only as this
    /// call's artifact — the share dialog's file, or the
    /// deck-bar views' in-process deck (BarViewTarget::Pages
    /// opens the same bytes; pub(super) for that caller).
    pub(super) fn share_pages_bytes(&mut self, pages: &[ShowroomPage]) -> Result<Vec<u8>, String> {
        pages_deck_bytes(pages, |version_id| {
            self.canon_version_deck_bytes(version_id)
        })
    }

    /// A canonical product material's deck bytes (line
    /// SR2-b): the LocalStore assembly from core's
    /// canonical export snapshot when this library holds
    /// the target, else the server's material export of
    /// the same snapshot — one byte source
    /// (canon_export_material) whichever seat assembles
    /// it. The twin seat (produce.rs) carries the same
    /// leg.
    pub(crate) fn share_canonical_material_bytes(
        &mut self,
        product_id: &str,
        material_id: &str,
        ref_kind: &str,
        ref_id: &str,
    ) -> Result<Vec<u8>, String> {
        self.share_canonical_material_bytes_lang(
            product_id,
            material_id,
            ref_kind,
            ref_id,
            None,
        )
    }

    /// The same acquisition at one requested presentation
    /// language (verify 5619ac56): whichever seat assembles
    /// — this library or the server export — resolves the
    /// material in that language, so a switched product
    /// face plays the language it stands in instead of the
    /// standing presentation.
    pub(crate) fn share_canonical_material_bytes_lang(
        &mut self,
        product_id: &str,
        material_id: &str,
        ref_kind: &str,
        ref_id: &str,
        language: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        if let Some((bytes, _)) = local_first(
            self.local.as_ref().and_then(|local| {
                local.assemble_product_material_deck_lang(ref_kind, ref_id, language)
            }),
            "本地组装 canonical 材料失败，回退服务端导出",
        ) {
            return Ok(bytes);
        }
        let v = self.call(
            "POST",
            &format!("/v1/products/{product_id}/materials/{material_id}/export"),
            Some(json!({ "language": language })),
        )?;
        server_export_bytes(&v, "服务端导出未返回文件内容")
    }

    /// The bytes behind the link form for a canonical
    /// index subject (line SR3-d): the LocalStore assembly
    /// from core's canonical export snapshot when this
    /// library holds the index, else the server's index
    /// export of the same snapshot — one byte source
    /// (canon_export_material via product_material_export)
    /// whichever seat assembles it. The twin seat
    /// (produce.rs) carries the same leg. Crate-visible
    /// since line WC: the bottom bar's export seat on the
    /// index face spends this same acquisition — one byte
    /// source for share and export alike.
    pub(crate) fn share_module_index_bytes(&mut self, index_id: &str) -> Result<Vec<u8>, String> {
        if let Some((bytes, _)) = local_first(
            self.local.as_ref().and_then(|local| {
                local.assemble_product_material_deck("module_index", index_id)
            }),
            "本地组装 canonical 索引失败，回退服务端导出",
        ) {
            return Ok(bytes);
        }
        let v = self.call(
            "POST",
            &format!("/v1/module-indexes/{index_id}/export"),
            Some(json!({})),
        )?;
        server_export_bytes(&v, "服务端导出未返回文件内容")
    }

    /// The bytes behind the link form (and the
    /// external-open doors) for a product subject: every PPT
    /// material of the product, in material order, acquired
    /// through its canonical leg
    /// (share_canonical_material_bytes), split
    /// into single pages and assembled into one deck — the
    /// share_pages_bytes craft applied across materials. PDF
    /// and link materials do not enter the artifact (the link
    /// form's artifact is an importable deck file, as for
    /// every subject); the product entity itself, materials
    /// list included, travels the server forms by reference.
    fn share_product_bytes(&mut self, product_id: &str) -> Result<Vec<u8>, String> {
        let detail = self.call_work("GET", &format!("/v1/products/{product_id}"), None)?;
        let materials = detail["materials"].as_array().cloned().unwrap_or_default();
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for m in &materials {
            if s(m, "kind") != "ppt" {
                continue;
            }
            let bytes = match s(m, "ref_kind").as_str() {
                // Canonical materials (line SR2-b): their
                // pages enter the product deck from the
                // canonical export snapshot — before this
                // leg they were silently skipped and the
                // product shared short.
                "module_index" | "module_version" | "showroom" => self.share_canonical_material_bytes(
                    product_id,
                    &s(m, "id"),
                    &s(m, "ref_kind"),
                    &s(m, "ref_id"),
                )?,
                _ => continue,
            };
            singles.extend(material_singles(&bytes)?);
        }
        finish_product_deck(&singles)
    }

    pub(super) fn open_pull_dialog(&mut self, item: &Value, share_id: Option<String>) {
        if !self.require_org_online("保存到我的库") {
            return;
        }
        if !self.need_identity("保存到我的库") {
            return;
        }
        let item_kind = share_id.as_ref().map_or_else(
            || "showroom".to_string(),
            |_| item["item_kind"].as_str().unwrap_or("showroom").to_string(),
        );
        let item_id = if share_id.is_some() {
            s(item, "item_id")
        } else {
            s(item, "id")
        };
        let mut folders = self
            .library_refs
            .iter()
            .map(|entry| s(entry, "folder"))
            .filter(|folder| !folder.is_empty())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        folders.sort();
        let folder = folders
            .first()
            .cloned()
            .unwrap_or_else(|| "默认目录".into());
        let meta = if share_id.is_some() {
            format!("来自 {} 的分享 · 保存后正式进库", s(item, "from_name"))
        } else {
            format!("维护人 {}", s(item, "submitted_by"))
        };
        self.pull_dialog = Some(PullDialogState {
            share_id,
            item_kind,
            item_id,
            title: s(item, "title"),
            meta,
            folder,
            new_folder: String::new(),
            folders,
        });
    }

    fn pull_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.pull_dialog.take() else {
            return;
        };
        let mut submit = false;
        let subtitle = format!("{} · {} · 引用，跟随来源更新", state.title, state.meta);
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("pull-into-library"),
                tr("保存到我的库"),
                ChromeIcon::Download,
            )
            .subtitle(&subtitle)
            .width(520.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("选择“我的哪个目录”"));
                ui.add_space(6.0);
                let mut folders = state.folders.clone();
                if !folders.iter().any(|folder| folder == &state.folder) {
                    folders.push(state.folder.clone());
                }
                for folder in folders {
                    if super::modal_kit::choice_row(ui, &folder, "", state.folder == folder) {
                        state.folder = folder;
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(10.0);
                super::modal_kit::section_label(ui, tr("或输入新目录"));
                ui.add_space(6.0);
                ui.add_sized(
                    [ui.available_width(), 34.0],
                    egui::TextEdit::singleline(&mut state.new_folder)
                        .hint_text(tr("新目录名称"))
                        .margin(egui::vec2(10.0, 7.0)),
                );
                submit = super::modal_kit::footer(ui, tr("保存到这个目录"), true);
            },
        );
        if dialog.should_close() {
            return;
        }
        if submit {
            // Execution-point re-check (audit issue 4), same as
            // the share dialog: confirm-time, not open-time. On a
            // failed check the dialog stays open with its draft
            // intact.
            if !self.require_org_online("保存到我的库") {
                self.pull_dialog = Some(state);
                return;
            }
            let folder = if state.new_folder.trim().is_empty() {
                state.folder.clone()
            } else {
                state.new_folder.trim().to_string()
            };
            // Async P2-C: the POST rides the TM; the dialog
            // closes on the gesture as it closed on the
            // synchronous call's return, and the landing
            // speaks the verdict (see `OrgShape::PullSave`).
            let ctx = OrgWriteCtx::new("library:save")
                .refresh(OrgRefresh::All)
                .err_prefix("保存失败：")
                .shape(OrgShape::PullSave {
                    folder: folder.clone(),
                });
            let _ = match &state.share_id {
                Some(share_id) => self.org_write_submit(
                    OrgChannel::Rest,
                    "POST",
                    format!("/v1/shares/{share_id}/accept"),
                    Some(json!({ "folder": folder })),
                    ctx,
                ),
                None => self.org_write_submit(
                    OrgChannel::Rest,
                    "POST",
                    "/v1/library".to_string(),
                    Some(json!({
                        "item_kind": state.item_kind,
                        "item_id": state.item_id,
                        "folder": folder,
                    })),
                    ctx,
                ),
            };
            return;
        }
        self.pull_dialog = Some(state);
    }
}

/// Async P3: what a dialog-shaped flight carries home. The
/// share-code resolve, the push dialog's two open reads and
/// the add-server name probe park their dialog state (or
/// construction inputs) here; the landing
/// (`on_dialog_landed`) runs each seat's tail verbatim.
pub(super) enum DialogCtx {
    /// The share-code / true-link resolve: the dialog state,
    /// which channel arm, and the code/token (the LAN
    /// fallback at the landing still needs it).
    ShareResolve {
        state: ShareCodeState,
        token_arm: bool,
        key: String,
    },
    /// The add-server name probe: which call site's fallback
    /// chain the landed name (or failure) feeds.
    ServerName { site: NameProbeSite },
}

/// The fetch_server_name call sites (async P3): only the
/// add-server form's fetch-name button converts — the
/// other four sites need the name inline inside the login
/// sequence, the connection-activation flow or the
/// startup probe (all C-class, kept synchronous; see this
/// line's REPORT).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum NameProbeSite {
    /// session.rs `fetch_add_server_name`: the settings
    /// form's 「获取服务器名称」 button — the landed name (or
    /// the failure) fills the form's name field / message.
    AddConn,
}

impl App {
    /// The dialog flights' landing (async P3): run the
    /// waiting seat's tail with the flight's outcome.
    pub(super) fn on_dialog_landed(
        &mut self,
        kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<DialogCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        match ctx {
            DialogCtx::ShareResolve {
                state,
                token_arm,
                key,
            } => {
                let (resolved, server_error) = match outcome {
                    Ok(resp) => (Some(resp["share"].clone()), String::new()),
                    Err(f) => (None, f.into_string()),
                };
                if token_arm {
                    self.finish_resolve_token(state, resolved, server_error, &key);
                } else {
                    self.finish_resolve_code(state, resolved, server_error, &key);
                }
            }
            DialogCtx::ServerName { site } => {
                self.finish_server_name(site, outcome);
            }
        }
        let _ = kind;
    }

    /// Submit the share resolve's server leg (async P3):
    /// a plain REST POST on a chain flight (no local
    /// dispatch — the sync seat was `self.call`, REST
    /// direct). The dialog state rides DialogCtx; the
    /// both-absent refusal runs the tail with the refusal as
    /// the server error, exactly the sync seat's posture
    /// when the call could not go out.
    fn submit_share_resolve(
        &mut self,
        state: ShareCodeState,
        token_arm: bool,
        key: String,
    ) {
        let password = state.password.trim().to_string();
        let (path, body) = if token_arm {
            (
                "/v1/link-shares/resolve",
                json!({ "token": key, "password": password }),
            )
        } else {
            (
                "/v1/shares/resolve",
                json!({ "code": key, "password": password }),
            )
        };
        match self.remote_submit_chain(
            RemoteKind::ShareResolve,
            "share-resolve",
            CallReq::Rest {
                method: "POST".to_string(),
                path: path.to_string(),
                body: Some(body),
            },
        ) {
            SubmitResult::Flight(tok) => {
                self.dialog_ctx.insert(
                    tok,
                    DialogCtx::ShareResolve {
                        state,
                        token_arm,
                        key,
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                let e = f.into_string();
                if token_arm {
                    self.finish_resolve_token(state, None, e, &key);
                } else {
                    self.finish_resolve_code(state, None, e, &key);
                }
            }
        }
    }

    /// The code channel's post-server tail (the sync arm,
    /// verbatim): the LAN answers when the server did not,
    /// and the error seat picks its text by reachability.
    fn finish_resolve_code(
        &mut self,
        mut state: ShareCodeState,
        mut resolved: Option<Value>,
        server_error: String,
        code: &str,
    ) {
        if resolved.is_none() && self.lan_share_on {
            if let Some(offer) = super::lan_share::lan_resolve_code(
                code,
                std::time::Duration::from_millis(1500),
            ) {
                let c = s(&offer, "code");
                resolved = Some(lan_resolved_item(&offer, &c, ""));
            }
        }
        match resolved {
            Some(item) => {
                state.resolved = Some(item);
                state.link_resolved = None;
                state.link_token.clear();
                state.error.clear();
            }
            None => {
                state.resolved = None;
                state.error = if self.org_online() {
                    server_error
                } else if self.lan_share_on {
                    super::lan_share::LAN_NOT_FOUND_MSG.into()
                } else {
                    "无法解析：服务器未连接，局域网分享未开启".into()
                };
            }
        }
        self.share_code_dialog = Some(state);
    }

    /// The true-link channel's post-server tail (the sync
    /// arm, verbatim).
    fn finish_resolve_token(
        &mut self,
        mut state: ShareCodeState,
        link_resolved: Option<Value>,
        server_error: String,
        token: &str,
    ) {
        if let Some(item) = link_resolved {
            state.link_token = token.to_string();
            state.link_resolved = Some(item);
            state.resolved = None;
            state.error.clear();
        } else if self.lan_share_on {
            let locator = super::lan_share::lan_locator_of(token);
            match super::lan_share::lan_resolve_link(
                &locator,
                std::time::Duration::from_millis(1500),
            ) {
                Some(offer) => {
                    state.resolved = Some(lan_resolved_item(
                        &offer,
                        &locator,
                        token,
                    ));
                    state.link_resolved = None;
                    state.link_token.clear();
                    state.error.clear();
                }
                None => {
                    state.link_resolved = None;
                    state.link_token.clear();
                    state.error = if self.org_online() {
                        server_error
                    } else {
                        super::lan_share::LAN_NOT_FOUND_MSG.into()
                    };
                }
            }
        } else {
            state.link_resolved = None;
            state.link_token.clear();
            state.error = if server_error.is_empty() {
                "无法解析：服务器未连接，局域网分享未开启".into()
            } else {
                server_error
            };
        }
        self.share_code_dialog = Some(state);
    }

    /// The contacts re-read's landing (async P3): apply the
    /// sync seat's assignment to the open share dialog
    /// (verbatim — the list, then the target re-pick). A
    /// dialog that closed meanwhile drops the landing.
    pub(super) fn on_contacts_reread_landed(&mut self, ev: RemoteEvent) {
        let Ok(response) = ev.outcome else { return };
        let Some(state) = self.share_dialog.as_mut() else {
            return;
        };
        state.contacts = response["users"].as_array().cloned().unwrap_or_default();
        if !state
            .contacts
            .iter()
            .any(|user| s(user, "id") == state.target)
        {
            state.target = state
                .contacts
                .iter()
                .find(|user| s(user, "id") != self.my_id)
                .map(|user| s(user, "id"))
                .unwrap_or_default();
        }
    }
}
