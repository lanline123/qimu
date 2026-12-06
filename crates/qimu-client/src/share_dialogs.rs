use super::*;
use qimu_core::model::IndexEntry;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShareMode {
    Person,
    Department,
    Group,
    Link,
    /// LAN direct share (user ruling 2026-11-30): no
    /// server — the offer lives on this machine and a
    /// same-subnet peer saves it while this client runs
    /// with the feature on (see lan_share.rs).
    Lan,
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
        /// The unit this sequence is exactly one block of
        /// (a single-block #6 wall selection): the server
        /// forms can share that unit by reference. A
        /// sequence spanning anything else has no referent.
        unit_id: Option<String>,
    },
    Index {
        title: String,
        meta: String,
        index_id: String,
        branch: String,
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
    Version {
        title: String,
        meta: String,
        /// The unit the version belongs to: the server
        /// forms share the unit by reference (the share
        /// follows the unit, not this one version).
        unit_id: String,
        version: Value,
        only_page: Option<usize>,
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
            ShareSubject::Item(_) => Some("showroom"),
            ShareSubject::Index { .. } => Some("index"),
            ShareSubject::ModuleIndex { .. } => Some("module_index"),
            ShareSubject::Version { only_page, .. } => {
                only_page.is_none().then_some("unit")
            }
            ShareSubject::Pages { unit_id, .. } => unit_id.as_ref().map(|_| "unit"),
            ShareSubject::Product { .. } => Some("product"),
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
    resolved: Option<Value>,
    error: String,
    /// A resolved true-link summary (token channel), kept
    /// apart from `resolved`: its save/open claims a
    /// package download instead of a library reference.
    link_resolved: Option<Value>,
    /// The token behind `link_resolved`, for the claim.
    link_token: String,
}

pub(super) struct ShareSentState {
    code: String,
    valid_days: i64,
    group: bool,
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
        "assembly" => "组装",
        "unit" | "version" => "模块",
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
        "expires_ms": 0,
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

pub(super) struct PushDialogState {
    index_id: String,
    title: String,
    published_version: Option<String>,
    published_tag_id: Option<String>,
    pinned_versions: Vec<(IndexEntry, String)>,
    rows: Vec<(String, Option<String>, String)>,
    initial: bool,
    note: String,
    /// Showroom folders as (id, full path), tree-ordered — the
    /// 「发布到」picker. Empty when the showroom tree has no folder
    /// yet, which is a legitimate state: the item lands unfiled.
    folders: Vec<(String, String)>,
    /// Chosen folder id ("" = unfiled).
    folder_id: String,
    /// New-folder name being typed in the dialog.
    new_folder: String,
    /// The caller's custom groups as (id, name) — the 群组 tier.
    groups: Vec<(String, String)>,
    /// 「同时公开到组织」 — off means the pre-scope behavior
    /// (source group / explicit shares only).
    public: bool,
    /// `org_public` | `parent_org` | `dept_sub` | `dept` | `group:<id>`.
    scope: String,
    /// Dialog-local failure (folder creation, mostly) shown inline
    /// rather than in the status bar, which the modal covers.
    error: Option<String>,
}

/// Flatten the showroom folder tree into (id, "父 / 子") pairs in
/// tree order, so the 「发布到」picker can show full paths without the
/// dialog having to build a widget tree of its own.
fn showroom_folders_flat(folders: &[Value]) -> Vec<(String, String)> {
    fn walk(folder: &Value, all: &[Value], prefix: &str, out: &mut Vec<(String, String)>) {
        let name = s(folder, "name");
        let id = s(folder, "id");
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix} / {name}")
        };
        out.push((id.clone(), path.clone()));
        for child in all
            .iter()
            .filter(|c| c["parent_id"].as_str() == Some(id.as_str()))
        {
            walk(child, all, &path, out);
        }
    }
    let mut out = Vec::new();
    for root in folders
        .iter()
        .filter(|f| f["parent_id"].as_str().is_none_or(str::is_empty))
    {
        walk(root, folders, "", &mut out);
    }
    // A folder whose parent was deleted — or any row the walk could
    // not reach — still has to be pickable instead of silently
    // vanishing from the list.
    for f in folders {
        let id = s(f, "id");
        if !out.iter().any(|(oid, _)| *oid == id) {
            out.push((id, s(f, "name")));
        }
    }
    out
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

fn resolved_version(rows: &[Value]) -> Vec<(String, String, String)> {
    let mut occurrences = BTreeMap::<String, usize>::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let entry = &row["entry"];
        let base = format!("{}:{}", s(entry, "unit_id"), s(entry, "rendition_id"));
        let occurrence = occurrences.entry(base.clone()).or_default();
        let key = format!("{base}#{occurrence}");
        *occurrence += 1;
        out.push((
            key,
            row["unit_name"]
                .as_str()
                .unwrap_or("未命名条目")
                .to_string(),
            row["resolved"]["semver"].as_str().unwrap_or("").to_string(),
        ));
    }
    out
}

pub(super) fn preview_pins(rows: &[Value]) -> Result<Vec<(IndexEntry, String)>, String> {
    rows.iter()
        .map(|row| {
            let entry = serde_json::from_value(row["entry"].clone())
                .map_err(|_| "推送摘要缺少模块条目".to_string())?;
            let version = s(&row["resolved"], "id");
            if version.is_empty() {
                return Err("模块尚无已发布版本，请先发布后再推送".into());
            }
            Ok((entry, version))
        })
        .collect()
}

impl App {
    pub(super) fn share_dialogs_ui(&mut self, ctx: &egui::Context) {
        self.share_dialog_ui(ctx);
        self.pull_dialog_ui(ctx);
        self.push_dialog_ui(ctx);
        self.share_code_dialog_ui(ctx);
        self.share_sent_dialog_ui(ctx);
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
        let server_ready = self.org_online() && !self.anon_active();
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
        let mut copy_lan_link = false;
        let mut want_link_gen = false;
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
                    &["个人", "部门", "群组", "链接", "局域网"],
                    match state.mode {
                        ShareMode::Person => 0,
                        ShareMode::Department => 1,
                        ShareMode::Group => 2,
                        ShareMode::Link => 3,
                        ShareMode::Lan => 4,
                    },
                    SegStyle::Soft,
                ) {
                    state.mode = match view {
                        0 => ShareMode::Person,
                        1 => ShareMode::Department,
                        2 => ShareMode::Group,
                        3 => ShareMode::Link,
                        _ => ShareMode::Lan,
                    };
                }
                if state.mode != previous_mode {
                    state.target.clear();
                    state.search.clear();
                    state.reload_contacts = state.mode == ShareMode::Person;
                }
                // The 链接 form generates its artifact after the
                // modal, in the same deferred slot as the contacts
                // reload: generation may assemble the deck and call
                // the server fallback, neither of which belongs in
                // the modal closure.
                want_link_gen = state.mode == ShareMode::Link
                    && state.link.is_empty()
                    && state.link_error.is_empty();
                if state.subject.server_share_kind().is_none()
                    && state.mode != ShareMode::Link
                    && state.mode != ShareMode::Lan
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
                                    let matched = state.contacts.iter().find(|c| {
                                        s(c, "display_name") == *name || s(c, "username") == *name
                                    });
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
                            .max_height(210.0)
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
                            .max_height(220.0)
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
                            .max_height(220.0)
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
                                if ui
                                    .selectable_label(state.valid_days == days, tr(label))
                                    .clicked()
                                {
                                    state.valid_days = days;
                                }
                            }
                        });
                        ui.label(
                            egui::RichText::new(tr("到期后，群组成员将看不到这份分享。"))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    ShareMode::Link => {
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
                                        // The header follows the
                                        // channel the generated
                                        // link actually rides
                                        // (true-link ruling
                                        // 2026-11-30): a token
                                        // link when a named
                                        // session produced one,
                                        // the local file
                                        // otherwise.
                                        let token_link = state.link.starts_with("qimu://");
                                        ui.label(
                                            egui::RichText::new(tr(if token_link {
                                                "分享链接"
                                            } else {
                                                "本地分享文件"
                                            }))
                                            .strong()
                                            .size(13.5)
                                            .color(palette_color(TEXT_MAIN)),
                                        );
                                        ui.label(
                                            egui::RichText::new(tr(if token_link {
                                                "把链接发给同事，对方在演示厅「粘贴链接 / 分享码」获取即可保存或打开，30 天内有效。"
                                            } else {
                                                "无需登录，把文件发给同事后导入即可打开。"
                                            }))
                                            .size(11.5)
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                if !state.link.is_empty() {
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
                                } else if !state.link_error.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "分享文件生成失败：{}",
                                            state.link_error
                                        ))
                                        .size(12.0)
                                        .color(palette_color(ROSE)),
                                    );
                                    if ui.button(tr("重新生成")).clicked() {
                                        state.link_error.clear();
                                    }
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(tr("正在生成分享链接…"));
                                    });
                                }
                            });
                    }
                    ShareMode::Lan => {
                        // LAN direct share (user ruling
                        // 2026-11-30): generation is never
                        // gated — the offer registers on this
                        // machine either way; the gate sits
                        // at the receiver's save, which needs
                        // this client running with the
                        // feature on (lan_share.rs).
                        if state.lan_code.is_empty() {
                            ui.label(
                                egui::RichText::new(tr(
                                    "同一局域网内、没有服务器也能分享。生成后把分享码或链接告诉同事，对方在演示厅「输入分享码」里输入即可加入待保存。",
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            if !self.lan_share_on {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(tr(
                                        "你已在设置中关闭局域网分享：仍可生成，但对方现在无法保存；你在设置里开启后，对方即可保存。",
                                    ))
                                    .size(11.5)
                                    .color(palette_color(CHIP_ORANGE_FG)),
                                );
                            }
                            if !state.lan_error.is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(state.lan_error.clone())
                                        .size(12.0)
                                        .color(palette_color(ROSE)),
                                );
                            }
                        } else {
                            super::modal_kit::section_label(ui, tr("分享码"));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format_share_code(&state.lan_code))
                                        .strong()
                                        .size(22.0)
                                        .color(palette_color(TEXT_MAIN)),
                                );
                                ui.add_space(10.0);
                                if ui.button(tr("复制分享码")).clicked() {
                                    copy_lan_code = true;
                                }
                            });
                            ui.add_space(10.0);
                            super::modal_kit::section_label(ui, tr("分享链接"));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                let mut shown = state.lan_link.clone();
                                ui.add_sized(
                                    [ui.available_width() - 92.0, 30.0],
                                    egui::TextEdit::singleline(&mut shown),
                                );
                                if ui.button(tr("复制链接")).clicked() {
                                    copy_lan_link = true;
                                }
                            });
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(tr(
                                    "对方保存前，请保持启幕运行且局域网分享开启。",
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                }
                if state.mode != ShareMode::Link {
                    ui.add_space(14.0);
                    super::modal_kit::section_label(ui, tr("附言（可选）"));
                    ui.add_space(6.0);
                    ui.add_sized(
                        [ui.available_width(), 74.0],
                        egui::TextEdit::multiline(&mut state.note)
                            .hint_text(tr("给收件人补充说明"))
                            .margin(egui::vec2(10.0, 8.0)),
                    );
                }
                let can_send = if state.mode == ShareMode::Link {
                    !state.link.is_empty()
                } else if state.mode == ShareMode::Lan {
                    // Generation is never gated (user
                    // ruling 2026-11-30); the gate sits at
                    // the receiver's save.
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
                        tr("复制链接")
                    } else if state.mode == ShareMode::Lan {
                        if state.lan_code.is_empty() {
                            tr("生成局域网分享")
                        } else {
                            tr("完成")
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
        if copy_lan_link {
            ctx.copy_text(state.lan_link.clone());
            self.msg = "链接已复制".into();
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
        if want_link_gen {
            // Async P3: generation may park the state on a
            // production flight — the dialog then closes and
            // the landing restores it with the link filled.
            match self.generate_share_link(state) {
                Some(s) => state = s,
                None => return,
            }
        }
        if submit {
            // The 链接 form's send button copies the link and
            // closes (prototype shareDlg: shareOk in link mode
            // is doShareLink). No server round-trip and no gate:
            // the artifact was generated locally.
            if state.mode == ShareMode::Link {
                ctx.copy_text(state.link.clone());
                self.msg = "链接已复制".into();
                return;
            }
            // The 局域网 form: the first submit generates
            // and registers the offer, then re-opens the
            // dialog on the generated code/link; the
            // second (完成） just closes. No server, no
            // identity gate — the offer lives on this
            // machine (lan_share.rs).
            if state.mode == ShareMode::Lan {
                if state.lan_code.is_empty() {
                    self.generate_lan_share(&mut state);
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
                // Same as Link: the 局域网 form returned in
                // its own submit branch above — its offer is
                // registered locally (lan_share.rs) and never
                // reaches this server POST.
                ShareMode::Lan => unreachable!(),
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
                })),
                OrgWriteCtx::new("share:create")
                    .err_prefix("分享失败：")
                    .shape(OrgShape::ShareCreate {
                        valid_days: state.valid_days,
                        group: state.mode == ShareMode::Group,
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
    pub(super) fn share_created_landed(&mut self, response: &Value, valid_days: i64, group: bool) {
        let code = s(response, "code");
        if code.is_empty() {
            self.msg = "分享已发送".into();
        } else {
            self.share_sent_dialog = Some(ShareSentState {
                code,
                valid_days,
                group,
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
                                        tr("对方在线时可保存").to_string()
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
            if let Some(item) = state.resolved.clone() {
                if s(&item, "item_kind") == "lan" {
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
            if let Some(item) = state.resolved.clone() {
                if s(&item, "item_kind") == "lan" {
                    // The footer's 加入待保存 for a LAN
                    // share: metadata lands in 待保存；
                    // the content moves at save time.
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
                self.open_index_detail_as(&item_id, "main".to_string());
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
                if state.group && state.valid_days > 0 {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "有效期 {} 天，到期后群组成员将看不到这份分享。",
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
            ShareSubject::Index {
                index_id, branch, ..
            } => self.share_index_bytes(index_id, branch),
            ShareSubject::ModuleIndex { index_id, .. } => {
                self.share_module_index_bytes(index_id)
            }
            ShareSubject::Version {
                version, only_page, ..
            } => self.share_version_bytes(version, *only_page),
            ShareSubject::Product { product_id, .. } => self.share_product_bytes(product_id),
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
            ShareSubject::Index { .. } => "索引",
            ShareSubject::ModuleIndex { .. } => "索引",
            ShareSubject::Version { .. } => "模块",
            ShareSubject::Product { .. } => "产品",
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
        let job = ProduceJob::ShareAcquire {
            subject: state.subject.clone(),
            upload: true,
            named,
            title: state.title.clone(),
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
            state.link_error = e.to_string();
            self.share_dialog = Some(state);
            return;
        }
        let bytes = report
            .get("bytes_b64")
            .and_then(|v| v.as_str())
            .and_then(|d| b64d(d).ok())
            .unwrap_or_default();
        let dir = cache_dir().join("share");
        let file_name = format!("{}.pptx", sanitize_file_stem(&state.title));
        let path = dir.join(&file_name);
        if let Err(e) = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, &bytes))
        {
            state.link_error = format!("写入失败：{e}");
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
            state.link = file_link;
            state.link_note = format!("上传服务器失败（{error}），已生成本地文件链接。");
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
        match self.remote_submit_produce(
            RemoteKind::LinkClaim,
            "link-claim",
            ProduceJob::LinkClaim { token },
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
            state.error = e.to_string();
            self.share_code_dialog = Some(state);
            return;
        }
        let title = s(report, "title");
        let path = std::path::PathBuf::from(s(report, "path"));
        let folder_id = self.content.folder_filter.clone();
        self.import_ppt_path(path, folder_id, None);
        self.msg = if open {
            format!("「{title}」已获取，正在导入，导入后可在内容墙打开")
        } else {
            format!("「{title}」已保存到我的库")
        };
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
    /// (share_link_bytes / share_pages_bytes /
    /// share_index_bytes / share_version_bytes /
    /// share_product_bytes, over present/hosted.rs's
    /// load_unit_version_deck) has a worker twin in
    /// produce.rs (acquire_subject and its *_w helpers),
    /// audited leg-for-leg equivalent at P4 (2026-12-03) —
    /// the only differences are the transport seat and the
    /// twin's added title return. The sync seat remains for
    /// the callers that consume bytes inline (the LAN share
    /// form, the present family, the view slots). Any
    /// change to acquisition semantics must land in BOTH
    /// seats in the same change.
    fn share_link_bytes(&mut self, item_id: &str) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(item_id, true) {
                Some(Ok((bytes, _page_count))) => return Ok(bytes),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装分享稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(json!({ "kind": "personal" })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
        b64d(data)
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
        if pages.is_empty() {
            return Err("没有可分享的页面".into());
        }
        let mut decks: std::collections::HashMap<String, qimu_core::pptx::Package> =
            std::collections::HashMap::new();
        let mut singles = Vec::with_capacity(pages.len());
        for page in pages {
            if !decks.contains_key(&page.version_id) {
                let version = json!({ "id": page.version_id });
                let (bytes, _) = self.load_unit_version_deck(&version)?;
                let pkg = qimu_core::pptx::Package::load(&bytes)
                    .map_err(|e| format!("无法读取模块版本：{e}"))?;
                decks.insert(page.version_id.clone(), pkg);
            }
            let full = decks.get(&page.version_id).expect("version deck loaded");
            let single = qimu_core::pptx::split_one(full, page.slot)
                .map_err(|e| format!("无法提取第 {} 页：{e}", page.slot + 1))?;
            singles.push(single);
        }
        let mut assembled = qimu_core::assemble::assemble(&singles)?;
        for (slot, page) in pages.iter().enumerate() {
            if !page.note.is_empty() {
                qimu_core::pptx::set_notes_text(&mut assembled, slot, &page.note);
            }
        }
        assembled.to_bytes().map_err(|e| format!("{e}"))
    }

    /// The PPTX bytes behind the link form for a whole
    /// index subject: present_index_id_views' acquisition
    /// without opening a view — the local library
    /// assembles in-process, an organization-side index
    /// takes the REST export (notes included, kind
    /// "personal", the export the views open).
    fn share_index_bytes(&mut self, index_id: &str, branch: &str) -> Result<Vec<u8>, String> {
        let local_outcome = self
            .local
            .as_ref()
            .and_then(|l| l.assemble_index_deck(index_id, branch));
        match local_outcome {
            Some(Ok((bytes, _))) => Ok(bytes),
            Some(Err(e)) => Err(e),
            None => {
                let resp = self
                    .call_work(
                        "POST",
                        &format!("/v1/indexes/{index_id}/export"),
                        Some(json!({
                            "branch": branch,
                            "kind": "personal",
                            "include_notes": true,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                let data = resp
                    .get("data_base64")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| "导出响应缺少稿件数据".to_string())?;
                b64d(data).map_err(|_| "导出数据损坏".to_string())
            }
        }
    }

    /// The PPTX bytes behind the link form for a
    /// content-block version subject: the version's whole
    /// deck via load_unit_version_deck, or the one
    /// selected page split out of it —
    /// present_unit_version_impl's acquisition, minus
    /// the views.
    fn share_version_bytes(
        &mut self,
        version: &Value,
        only_page: Option<usize>,
    ) -> Result<Vec<u8>, String> {
        let (bytes, _) = self.load_unit_version_deck(version)?;
        match only_page {
            None => Ok(bytes),
            Some(page) => {
                let pkg = qimu_core::pptx::Package::load(&bytes)
                    .map_err(|e| format!("无法读取单页：{e}"))?;
                let single = qimu_core::pptx::split_one(&pkg, page)
                    .map_err(|e| format!("无法提取第 {} 页：{e}", page + 1))?;
                single.to_bytes().map_err(|e| format!("{e}"))
            }
        }
    }

    /// A canonical product material's deck bytes (line
    /// SR2-b): the LocalStore assembly from core's
    /// canonical export snapshot when this library holds
    /// the target, else the server's material export of
    /// the same snapshot — one byte source
    /// (canon_export_material) whichever seat assembles
    /// it. The twin seat (produce.rs) carries the same
    /// leg.
    fn share_canonical_material_bytes(
        &mut self,
        product_id: &str,
        material_id: &str,
        ref_kind: &str,
        ref_id: &str,
    ) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_product_material_deck(ref_kind, ref_id) {
                Some(Ok((bytes, _))) => return Ok(bytes),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装 canonical 材料失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/products/{product_id}/materials/{material_id}/export"),
            Some(json!({})),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
        b64d(data)
    }

    /// The bytes behind the link form for a canonical
    /// index subject (line SR3-d): the LocalStore assembly
    /// from core's canonical export snapshot when this
    /// library holds the index, else the server's index
    /// export of the same snapshot — one byte source
    /// (canon_export_material via product_material_export)
    /// whichever seat assembles it. The twin seat
    /// (produce.rs) carries the same leg.
    fn share_module_index_bytes(&mut self, index_id: &str) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_product_material_deck("module_index", index_id) {
                Some(Ok((bytes, _))) => return Ok(bytes),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装 canonical 索引失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/module-indexes/{index_id}/export"),
            Some(json!({})),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
        b64d(data)
    }

    /// The bytes behind the link form (and the
    /// external-open doors) for a product subject: every PPT
    /// material of the product, in material order, acquired
    /// the way its own kind's link form acquires it (deck ->
    /// share_link_bytes, index -> share_index_bytes,
    /// canonical -> share_canonical_material_bytes), split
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
                "deck" => self.share_link_bytes(&s(m, "ref_id"))?,
                "index" => self.share_index_bytes(&s(m, "ref_id"), "main")?,
                // Canonical materials (line SR2-b): their
                // pages enter the product deck from the
                // canonical export snapshot — before this
                // leg they were silently skipped and the
                // product shared short.
                "module_index" | "module_version" => self.share_canonical_material_bytes(
                    product_id,
                    &s(m, "id"),
                    &s(m, "ref_kind"),
                    &s(m, "ref_id"),
                )?,
                _ => continue,
            };
            let pkg = qimu_core::pptx::Package::load(&bytes)
                .map_err(|e| format!("无法读取材料稿件：{e}"))?;
            let count = qimu_core::pptx::slides(&pkg)
                .map_err(|e| format!("无法读取材料稿件：{e}"))?
                .len();
            for slot in 0..count {
                singles.push(
                    qimu_core::pptx::split_one(&pkg, slot)
                        .map_err(|e| format!("无法提取材料第 {} 页：{e}", slot + 1))?,
                );
            }
        }
        if singles.is_empty() {
            return Err("产品暂无可分享的 PPT 材料，请先添加演示或索引".into());
        }
        let assembled = qimu_core::assemble::assemble(&singles)?;
        assembled.to_bytes().map_err(|e| format!("{e}"))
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
            match &state.share_id {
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
            }
            return;
        }
        self.pull_dialog = Some(state);
    }

    pub(super) fn open_push_dialog(&mut self, id: &str, title: &str) {
        if !self.require_org_online("申请公开") {
            return;
        }
        if !self.need_identity("申请公开") {
            return;
        }
        let branch = match self.index.stack.top() {
            IndexFrame::Detail(state) => state.branch.clone(),
            _ => "main".into(),
        };
        // Async P3: the two open reads ride TM flights; the
        // construction computation runs in
        // `finish_push_preview` / `finish_push_dialog` with
        // the sync seats' wording.
        match self.remote_submit_work_get(
            RemoteKind::PushOpen,
            &format!("push:{id}"),
            format!(
                "/v1/indexes/{id}/push-preview?branch={}",
                query_component(&branch)
            ),
        ) {
            SubmitResult::Flight(tok) => {
                self.dialog_ctx.insert(
                    tok,
                    DialogCtx::PushPreview {
                        id: id.to_string(),
                        title: title.to_string(),
                        branch,
                    },
                );
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("读取推送摘要失败：{}", f.into_string());
            }
        }
    }

    /// The publish dialog (发布到演示). Two decisions live here and
    /// nowhere else: which showroom folder the item is filed under, and
    /// — when 「同时公开到组织」 is on — how wide the audience is
    /// (§7.8 tiers, plus self-built groups). Both ride with the
    /// submission so approval cannot silently re-file or re-scope it.
    fn push_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.push_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut create_folder = false;
        let can_publish = state.published_tag_id.is_some();
        let subtitle = format!("{} · {}", state.title, tr("条目级内容随发布版上架"));
        let folder_label = state
            .folders
            .iter()
            .find(|(id, _)| *id == state.folder_id)
            .map(|(_, path)| path.clone())
            .unwrap_or_else(|| tr("未分类（演示厅根）").to_string());

        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("push-index-check"),
                tr("发布到演示"),
                ChromeIcon::Push,
            )
            .subtitle(&subtitle)
            .width(600.0),
            |ui| {
                // ── Where it lands ──
                super::modal_kit::section_label(ui, tr("发布到文件夹"));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("push-folder")
                        .width(270.0)
                        .selected_text(folder_label.clone())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut state.folder_id,
                                String::new(),
                                tr("未分类（演示厅根）"),
                            );
                            for (id, path) in &state.folders {
                                ui.selectable_value(&mut state.folder_id, id.clone(), path);
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut state.new_folder)
                            .hint_text(tr("新建文件夹"))
                            .desired_width(140.0),
                    );
                    if ui
                        .add_enabled(
                            !state.new_folder.trim().is_empty(),
                            egui::Button::new(tr("新建并选用")),
                        )
                        .clicked()
                    {
                        create_folder = true;
                    }
                });
                if state.folders.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("演示厅还没有文件夹，可直接新建一个。"))
                            .size(11.5)
                            .color(palette_color(TEXT_FAINT)),
                    );
                }
                if let Some(err) = &state.error {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(err)
                            .size(12.0)
                            .color(palette_color(BADGE_BAD_FG)),
                    );
                }

                ui.add_space(12.0);

                // ── How wide ──
                super::modal_kit::section_label(ui, tr("同时公开到组织"));
                ui.add_space(4.0);
                ui.checkbox(&mut state.public, tr("发布后立即向组织公开（否则仅来源分组与收到分享的人可见）"));
                ui.add_space(6.0);
                if state.public {
                    for (value, title, hint) in [
                        (
                            "org_public",
                            "全公司",
                            "公司全体成员可见，游客亦可浏览",
                        ),
                        (
                            "parent_org",
                            "上级组织",
                            "本人所在部门的上级节点及其子部门",
                        ),
                        (
                            "dept_sub",
                            "本部门及子部门",
                            "本人所在部门与下级部门",
                        ),
                        ("dept", "仅本部门", "只给本人所在部门的直属成员"),
                    ] {
                        if super::modal_kit::choice_row(
                            ui,
                            tr(title),
                            tr(hint),
                            state.scope == value,
                        ) {
                            state.scope = value.to_string();
                        }
                    }
                    if !state.groups.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(tr("或指定群组"))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            let group_label = state
                                .scope
                                .strip_prefix(qimu_core::store::SCOPE_GROUP_PREFIX)
                                .and_then(|gid| {
                                    state
                                        .groups
                                        .iter()
                                        .find(|(id, _)| id == gid)
                                        .map(|(_, name)| name.clone())
                                })
                                .unwrap_or_else(|| tr("选择群组").to_string());
                            egui::ComboBox::from_id_salt("push-scope-group")
                                .width(200.0)
                                .selected_text(group_label)
                                .show_ui(ui, |ui| {
                                    for (id, name) in &state.groups {
                                        ui.selectable_value(
                                            &mut state.scope,
                                            format!("{}{}", qimu_core::store::SCOPE_GROUP_PREFIX, id),
                                            name,
                                        );
                                    }
                                });
                        });
                    }
                } else {
                    ui.label(
                        egui::RichText::new(tr(
                            "不公开：条目仍在演示厅，但只有来源内容分组内的成员与收到你分享的人看得到。",
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                }

                ui.add_space(12.0);

                // ── What changed since the last push ──
                if state.published_version.is_none() {
                    ui.label(
                        egui::RichText::new(tr("尚未发布索引版本，请先发布后再推送。"))
                            .color(palette_color(ROSE)),
                    );
                } else if state.rows.is_empty() {
                    ui.label(
                        egui::RichText::new(tr("模块版本没有变化 · 将按当前发布版重新推送。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                } else {
                    super::modal_kit::section_label(
                        ui,
                        if state.initial {
                            tr("初次上架 · 全部条目")
                        } else {
                            tr("自上次发布以来的变化")
                        },
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("push-change-rows")
                        .max_height(150.0)
                        // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (title, from, to) in &state.rows {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(title).size(12.5));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(match from {
                                                    Some(from) => {
                                                        format!("{from} → {to}")
                                                    }
                                                    None => {
                                                        format!("{} {to}", tr("初次纳入"))
                                                    }
                                                })
                                                .size(11.5)
                                                .color(palette_color(TEXT_WEAK)),
                                            );
                                        },
                                    );
                                });
                            }
                        });
                }

                ui.add_space(10.0);
                super::modal_kit::section_label(ui, tr("发布说明"));
                ui.add_space(4.0);
                ui.add_sized(
                    [ui.available_width(), 58.0],
                    egui::TextEdit::multiline(&mut state.note).hint_text(tr("本次发布说明")),
                );

                ui.add_space(10.0);
                submit = super::modal_kit::footer(
                    ui,
                    tr("确认发布到演示"),
                    // Async P2-B: while a submission for this
                    // index is in flight, a reopened dialog's
                    // confirm stays locked — the in-flight
                    // landing speaks the verdict for both.
                    can_publish
                        && state.error.is_none()
                        && !self.index_submit_pending(&state.index_id),
                );
            },
        );

        if dialog.should_close() {
            return;
        }
        if create_folder {
            let name = state.new_folder.trim().to_string();
            // Async P2-C: the creation rides the TM work
            // lane; the dialog stays open and the landing
            // writes back into it (the new folder selected,
            // the name cleared, the folder rows re-read —
            // see `push_dialog_folder_created`), or parks
            // the failure in the dialog's inline error.
            self.org_write_submit(
                OrgChannel::WorkAny,
                "POST",
                "/v1/folders".to_string(),
                Some(json!({ "name": name, "scope": "showroom" })),
                OrgWriteCtx::new("folders:showroom").shape(OrgShape::PushFolderCreate {
                    index_id: state.index_id.clone(),
                }),
            );
            self.push_dialog = Some(state);
            return;
        }
        if submit {
            let scope = if state.public {
                state.scope.clone()
            } else {
                "private".to_string()
            };
            let folder = (!state.folder_id.is_empty()).then_some(state.folder_id.as_str());
            self.push_index_to_showroom(
                &state.index_id,
                &state.title,
                state.published_tag_id.as_deref().unwrap_or_default(),
                &state.pinned_versions,
                state.note.trim(),
                folder,
                &scope,
            );
            return;
        }
        self.push_dialog = Some(state);
    }

    /// The push dialog's folder-creation landing (async
    /// P2-C): the created folder becomes the dialog's
    /// selection and the name editor clears — written back
    /// only while the dialog for the same index is still
    /// open; a dialog the user closed meanwhile lets the
    /// landing die quietly (the folder exists server-side
    /// either way and the next open reads it fresh).
    pub(super) fn push_dialog_folder_created(&mut self, index_id: &str, v: &Value) {
        if let Some(state) = self
            .push_dialog
            .as_mut()
            .filter(|state| state.index_id == index_id)
        {
            state.folder_id = s(v, "id");
            state.new_folder.clear();
            state.error = None;
        }
    }

    /// The folder creation's failure landing: the
    /// synchronous seat parked the failure in the dialog's
    /// inline error (the modal covers the status bar), and
    /// so does the fill-in.
    pub(super) fn push_dialog_folder_failed(&mut self, index_id: &str, error: &str) {
        if let Some(state) = self
            .push_dialog
            .as_mut()
            .filter(|state| state.index_id == index_id)
        {
            state.error = Some(format!("新建文件夹失败：{error}"));
        }
    }

    /// The folder-list re-read landing after a creation
    /// (async P2-C): replace the open dialog's folder rows
    /// with the re-read tree, flattened exactly as the
    /// dialog's open built them.
    pub(super) fn push_dialog_folders_refreshed(&mut self, v: &Value) {
        if let Some(state) = self.push_dialog.as_mut() {
            state.folders = showroom_folders_flat(
                v["folders"].as_array().map(Vec::as_slice).unwrap_or_default(),
            );
        }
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
    /// The push dialog's first open read (the preview GET).
    PushPreview {
        id: String,
        title: String,
        branch: String,
    },
    /// The push dialog's second open read (the folders GET):
    /// the preview response after its local backfills, plus
    /// the computed rows — the construction inputs.
    PushFolders {
        id: String,
        title: String,
        response: Value,
        pinned_versions: Vec<(IndexEntry, String)>,
        rows: Vec<(String, Option<String>, String)>,
        initial: bool,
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
            DialogCtx::PushPreview { id, title, branch } => {
                let _ = branch;
                match outcome {
                    Err(f) => {
                        self.msg =
                            format!("读取推送摘要失败：{}", f.into_string());
                    }
                    Ok(response) => {
                        self.finish_push_preview(&id, &title, response);
                    }
                }
            }
            DialogCtx::PushFolders {
                id,
                title,
                response,
                pinned_versions,
                rows,
                initial,
            } => {
                let folders = match outcome {
                    Ok(v) => showroom_folders_flat(
                        v["folders"].as_array().map(Vec::as_slice).unwrap_or_default(),
                    ),
                    Err(_) => Vec::new(),
                };
                self.finish_push_dialog(
                    &id, &title, response, pinned_versions, rows, initial, folders,
                );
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
        let (path, body) = if token_arm {
            ("/v1/link-shares/resolve", json!({ "token": key }))
        } else {
            ("/v1/shares/resolve", json!({ "code": key }))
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

    /// The push preview's landing (async P3): the sync
    /// open_push_dialog computation after its GET — the
    /// previous-entries backfills and the pin/row
    /// computation, verbatim — then the folders read rides
    /// its own flight (its failure seat is an empty folder
    /// list, exactly like the sync Err(_) arm).
    fn finish_push_preview(&mut self, id: &str, title: &str, mut response: Value) {
        if response["previous_entries"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            if let Some(previous) = self
                .showroom_live
                .iter()
                .find(|item| s(item, "source_index_id") == id)
            {
                response["previous_entries"] = previous["resolved_entries"].clone();
            }
        }
        if response["previous_entries"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            // F8: a local index that landed through the P3 chain
            // is named by its SUBMISSION's landed ids — the
            // entry's source_index_id is the server-minted index,
            // never the local id the lookup above tries — so the
            // summary showed 「初次上架」 forever. Resolve through
            // my landed submission for this source instead, then
            // take that entry's pinned rows.
            let landed_item_id = self
                .my_submissions
                .iter()
                .find(|sub| {
                    s(sub, "source_index_id") == id
                        && s(sub, "state") == "landed"
                        && !s(sub, "landed_showroom_id").is_empty()
                })
                .map(|sub| s(sub, "landed_showroom_id"));
            if let Some(item_id) = landed_item_id {
                if let Some(previous) = self
                    .showroom_live
                    .iter()
                    .find(|item| s(item, "id") == item_id)
                {
                    response["previous_entries"] =
                        previous["resolved_entries"].clone();
                }
            }
        }
        let current_rows = response["current_entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let pinned_versions = match preview_pins(current_rows) {
            Ok(pins) => pins,
            Err(error) => {
                self.msg = error;
                return;
            }
        };
        let current = resolved_version(current_rows);
        let previous = resolved_version(
            response["previous_entries"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let initial = previous.is_empty();
        let previous_versions = previous
            .iter()
            .map(|(key, _, version)| (key.as_str(), version.as_str()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let rows = current
            .iter()
            .filter(|(key, _, version)| {
                initial
                    || previous_versions
                        .get(key.as_str())
                        .is_none_or(|old| *old != version)
            })
            .map(|(key, title, version)| {
                (
                    title.clone(),
                    previous_versions
                        .get(key.as_str())
                        .map(|old| (*old).to_string()),
                    version.clone(),
                )
            })
            .collect();
        let ctx = DialogCtx::PushFolders {
            id: id.to_string(),
            title: title.to_string(),
            response,
            pinned_versions,
            rows,
            initial,
        };
        match self.remote_submit_work_get(
            RemoteKind::PushOpen,
            &format!("push-folders:{id}"),
            "/v1/folders?scope=showroom".to_string(),
        ) {
            SubmitResult::Flight(tok) => {
                self.dialog_ctx.insert(tok, ctx);
            }
            SubmitResult::Refused(_) | SubmitResult::Gated(_) => {
                // The sync seat's folders Err(_) arm: an
                // empty folder list, the dialog still opens.
                if let DialogCtx::PushFolders {
                    id,
                    title,
                    response,
                    pinned_versions,
                    rows,
                    initial,
                } = ctx
                {
                    self.finish_push_dialog(
                        &id,
                        &title,
                        response,
                        pinned_versions,
                        rows,
                        initial,
                        Vec::new(),
                    );
                }
            }
        }
    }

    /// The push dialog's construction (the sync seat's tail,
    /// verbatim).
    fn finish_push_dialog(
        &mut self,
        id: &str,
        title: &str,
        response: Value,
        pinned_versions: Vec<(IndexEntry, String)>,
        rows: Vec<(String, Option<String>, String)>,
        initial: bool,
        folders: Vec<(String, String)>,
    ) {
        let groups: Vec<(String, String)> = self
            .my_teams
            .iter()
            .map(|g| (s(g, "id"), s(g, "name")))
            .filter(|(id, _)| !id.is_empty())
            .collect();
        self.push_dialog = Some(PushDialogState {
            index_id: id.to_string(),
            title: title.to_string(),
            published_version: response["published_version"].as_str().map(str::to_owned),
            published_tag_id: response["published_tag_id"].as_str().map(str::to_owned),
            pinned_versions,
            rows,
            initial,
            note: String::new(),
            folders,
            folder_id: String::new(),
            new_folder: String::new(),
            groups,
            // Pushing to the showroom has always meant org-wide since
            // the scope column existed; the switch starts on so the
            // dialog's default is the behavior it replaces.
            public: true,
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            error: None,
        });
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
