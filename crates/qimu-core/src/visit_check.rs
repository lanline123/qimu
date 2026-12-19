//! 「准备客户拜访」离线检查 (line C-visit, 我方新增 — no
//! original counterpart): a strictly READ-ONLY readiness
//! audit over the material a user is about to take to a
//! customer, run before leaving the network behind. The
//! check never writes, never repairs and never fetches:
//! it reads the local library exactly as an offline
//! presentation would have to, and reports
//!
//! - 版本最新 — a fixed entry pinned behind the module's
//!   latest active formal version (per requested
//!   language), and a follow-latest entry that somehow
//!   does not land on that latest;
//! - 引用有效 — index / entry / module / version /
//!   material references that no longer resolve to a
//!   live formal version with local page bytes;
//! - 材料齐全本地可开 — product file materials (video /
//!   image / PDF / Word / Excel / 3D and any other file
//!   kind) whose bytes stand locally (blob store or a
//!   readable local path) and whose extension matches
//!   the declared kind; link materials are flagged,
//!   because offline they open nothing;
//! - 语言完整 — the requested language's page group
//!   missing on a resolved version (the presentation
//!   would silently fall back to another language);
//! - 机翻待复核 — version review marks (`machine` 机翻 /
//!   `manual` 需复核) and container marks standing on
//!   anything in the checked set;
//! - 过期撤回 — expired shares / link shares naming a
//!   checked object, a showroom item that is not live
//!   (pending / rejected), and an admin product taken
//!   off the shelf (`status = 'off'`).
//!
//! Every issue carries its location (kind / id / name)
//! so the face can point at the exact card. The summary
//! counts checked objects per kind and issues per
//! category; `all_green` is true only with zero issues,
//! and only then does the summary say the set may go
//! offline. Blocking issues (broken references, missing
//! local bytes, expired/withdrawn, a missing requested
//! language) make `offline_ready` false; warnings
//! (pinned behind latest, review marks, link materials)
//! keep `offline_ready` true but break all-green — the
//! user decides, the check only tells the truth.

use crate::auth::now_ms;
use crate::module_model::{entry_policy_is_latest, VersionKind};
use crate::store::{is_sha256_hex, SResult, Store};
use crate::store_misc::product_material_blob_ref;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What to check. Empty id lists check nothing of that
/// kind; a request with no ids at all is an error, not
/// an all-green (an empty set proves nothing offline).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VisitCheckRequest {
    #[serde(default)]
    pub index_ids: Vec<String>,
    #[serde(default)]
    pub product_ids: Vec<String>,
    #[serde(default)]
    pub showroom_ids: Vec<String>,
    /// The language the visit will present in. `None`
    /// checks language presence only (at least one
    /// non-empty group per version); a named language
    /// must stand on every resolved version.
    #[serde(default)]
    pub language: Option<String>,
    /// The instant expiry is judged at; 0 = now. Tests
    /// pin it; faces leave it 0.
    #[serde(default)]
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisitSeverity {
    Blocking,
    Warning,
}

/// One located problem. `category` is one of
/// `version_latest` / `reference_valid` /
/// `material_file` / `language_complete` /
/// `review_pending` / `expired_withdrawn`; `code` is the
/// machine-stable reason inside the category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisitIssue {
    pub category: String,
    pub severity: VisitSeverity,
    pub code: String,
    pub location_kind: String,
    pub location_id: String,
    pub location_name: String,
    pub detail: String,
}

/// Checked-object denominators plus issue tallies. The
/// per-category fields count issues, not objects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisitCounts {
    pub indexes: usize,
    pub entries: usize,
    pub products: usize,
    pub materials: usize,
    pub showrooms: usize,
    pub versions: usize,
    pub pages: usize,
    pub shares: usize,
    pub blocking: usize,
    pub warning: usize,
    pub version_latest: usize,
    pub reference_valid: usize,
    pub material_file: usize,
    pub language_complete: usize,
    pub review_pending: usize,
    pub expired_withdrawn: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisitCheckReport {
    /// No blocking issue: the set can be presented
    /// offline (warnings may still stand).
    pub offline_ready: bool,
    /// Zero issues of any severity — the only state the
    /// summary calls 可离线 without qualification.
    pub all_green: bool,
    pub language: Option<String>,
    pub counts: VisitCounts,
    pub issues: Vec<VisitIssue>,
    /// One-line verdict for the face, counts included.
    pub summary: String,
}

struct Checker<'a> {
    store: &'a Store,
    language: Option<String>,
    now: i64,
    counts: VisitCounts,
    issues: Vec<VisitIssue>,
    seen_issues: HashSet<String>,
    checked_indexes: HashSet<String>,
    checked_versions: HashSet<String>,
    /// Every object id the expiry sweep judges shares
    /// against (indexes, products, showrooms named or
    /// reached through materials).
    expiry_targets: HashSet<String>,
}

impl<'a> Checker<'a> {
    fn issue(
        &mut self,
        category: &str,
        severity: VisitSeverity,
        code: &str,
        location_kind: &str,
        location_id: &str,
        location_name: &str,
        detail: String,
    ) {
        let key = format!("{category}|{code}|{location_kind}|{location_id}|{detail}");
        if !self.seen_issues.insert(key) {
            return;
        }
        match category {
            "version_latest" => self.counts.version_latest += 1,
            "reference_valid" => self.counts.reference_valid += 1,
            "material_file" => self.counts.material_file += 1,
            "language_complete" => self.counts.language_complete += 1,
            "review_pending" => self.counts.review_pending += 1,
            "expired_withdrawn" => self.counts.expired_withdrawn += 1,
            _ => {}
        }
        match severity {
            VisitSeverity::Blocking => self.counts.blocking += 1,
            VisitSeverity::Warning => self.counts.warning += 1,
        }
        self.issues.push(VisitIssue {
            category: category.to_string(),
            severity,
            code: code.to_string(),
            location_kind: location_kind.to_string(),
            location_id: location_id.to_string(),
            location_name: location_name.to_string(),
            detail,
        });
    }

    fn blob_local(&self, hash: &str) -> bool {
        if !is_sha256_hex(hash) {
            return false;
        }
        std::fs::metadata(self.store.file_path(hash))
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false)
    }

    /// One resolved version, judged once per check run:
    /// live formal standing, language completeness,
    /// local page bytes, review mark. `where_name` is
    /// the human location (index / material) the version
    /// was reached through.
    fn check_version(&mut self, version_id: &str, where_name: &str) {
        if !self.checked_versions.insert(version_id.to_string()) {
            return;
        }
        self.counts.versions += 1;
        let version = match self.store.get_module_version(version_id) {
            Ok(Some(v)) => v,
            _ => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Blocking,
                    "version_missing",
                    "version",
                    version_id,
                    where_name,
                    "引用的版本不在本地库中".to_string(),
                );
                return;
            }
        };
        let module_name = self
            .store
            .get_module_record(&version.module_id)
            .ok()
            .flatten()
            .map(|m| m.name)
            .unwrap_or_else(|| version.module_id.clone());
        let label = match &version.number {
            Some(n) => format!("{module_name} v{n}"),
            None => format!("{module_name}（草稿）"),
        };
        if version.trashed_ms.is_some() {
            self.issue(
                "reference_valid",
                VisitSeverity::Blocking,
                "version_trashed",
                "version",
                version_id,
                &label,
                "版本已进回收站，离线呈现落不到它".to_string(),
            );
            return;
        }
        if version.kind != VersionKind::Formal {
            self.issue(
                "reference_valid",
                VisitSeverity::Blocking,
                "version_draft",
                "version",
                version_id,
                &label,
                "引用落在草稿版本上，不是正式版".to_string(),
            );
        }
        // Language completeness + local page bytes, on
        // the group the visit would actually present.
        let languages = self.store.list_module_languages(version_id).unwrap_or_default();
        let wanted = self.language.clone();
        let present: Vec<String> = languages.iter().map(|l| l.language.clone()).collect();
        let present_lc: Vec<String> =
            present.iter().map(|l| l.trim().to_ascii_lowercase()).collect();
        let group_language = match &wanted {
            Some(lang) => {
                if present_lc.iter().any(|l| l == lang) {
                    Some(lang.clone())
                } else {
                    self.issue(
                        "language_complete",
                        VisitSeverity::Blocking,
                        "language_missing",
                        "version",
                        version_id,
                        &label,
                        format!(
                            "缺少 {lang} 语言组（现有：{}），呈现会回退到其他语言",
                            if present.is_empty() {
                                "无".to_string()
                            } else {
                                present.join("、")
                            }
                        ),
                    );
                    present.first().cloned()
                }
            }
            None => {
                if present.is_empty() {
                    self.issue(
                        "language_complete",
                        VisitSeverity::Blocking,
                        "language_none",
                        "version",
                        version_id,
                        &label,
                        "版本没有任何语言组".to_string(),
                    );
                }
                present.first().cloned()
            }
        };
        if let Some(lang) = group_language {
            let pages = self.store.list_module_pages(version_id, &lang).unwrap_or_default();
            if pages.is_empty() {
                self.issue(
                    "language_complete",
                    VisitSeverity::Blocking,
                    "language_group_empty",
                    "version",
                    version_id,
                    &label,
                    format!("{lang} 语言组没有页面"),
                );
            }
            for page in &pages {
                self.counts.pages += 1;
                if !self.blob_local(&page.content_hash) {
                    self.issue(
                        "reference_valid",
                        VisitSeverity::Blocking,
                        "page_bytes_not_local",
                        "page",
                        &page.id,
                        &label,
                        format!(
                            "页面「{}」的字节不在本地（hash {}），离线打不开",
                            page.title,
                            if page.content_hash.is_empty() {
                                "空".to_string()
                            } else {
                                page.content_hash.chars().take(12).collect()
                            }
                        ),
                    );
                }
            }
        }
        if let Ok(Some(mark)) = self.store.get_review_mark(version_id) {
            let wording = if mark.source == "machine" { "机翻" } else { "需复核" };
            self.issue(
                "review_pending",
                VisitSeverity::Warning,
                if mark.source == "machine" {
                    "machine_translation_pending"
                } else {
                    "manual_review_pending"
                },
                "version",
                version_id,
                &label,
                format!("版本带「{wording}」标记，尚未人工复核"),
            );
        }
    }

    fn check_index(&mut self, index_id: &str) {
        self.expiry_targets.insert(index_id.to_string());
        if !self.checked_indexes.insert(index_id.to_string()) {
            return;
        }
        self.counts.indexes += 1;
        let index = match self.store.get_module_index(index_id) {
            Ok(Some(i)) => i,
            _ => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Blocking,
                    "index_missing",
                    "index",
                    index_id,
                    index_id,
                    "索引不在本地库中".to_string(),
                );
                return;
            }
        };
        if let Ok(Some(_)) = self.store.get_object_review_mark("index", index_id) {
            self.issue(
                "review_pending",
                VisitSeverity::Warning,
                "container_review_pending",
                "index",
                index_id,
                &index.name,
                "索引带「需复核」标记".to_string(),
            );
        }
        let head = self
            .store
            .get_module_index_branch_head(index_id, "main")
            .ok()
            .flatten()
            .or_else(|| {
                self.store
                    .list_module_index_branches(index_id)
                    .ok()
                    .and_then(|bs| bs.into_iter().find_map(|(_, h)| h))
            });
        let Some(commit) = head else {
            self.issue(
                "reference_valid",
                VisitSeverity::Blocking,
                "index_no_head",
                "index",
                index_id,
                &index.name,
                "索引没有可呈现的提交（空索引）".to_string(),
            );
            return;
        };
        let raw = self.store.read_module_index_entries(&commit).unwrap_or_default();
        let resolved = self
            .store
            .read_module_index_entries_resolved_for_language(&commit, self.language.as_deref())
            .unwrap_or_default();
        if resolved.is_empty() {
            self.issue(
                "reference_valid",
                VisitSeverity::Blocking,
                "index_empty",
                "index",
                index_id,
                &index.name,
                "索引没有任何条目".to_string(),
            );
            return;
        }
        for (pos, entry) in resolved.iter().enumerate() {
            self.counts.entries += 1;
            let is_latest = entry_policy_is_latest(&entry.policy_json);
            let stored = raw.get(pos);
            // A fixed entry whose stored target no longer
            // stands as an active formal version has been
            // silently re-aimed by the resolution chain —
            // presentable, but not what was pinned.
            if !is_latest {
                if let Some(stored) = stored {
                    let stored_ok = matches!(
                        self.store.get_module_version(&stored.version_id),
                        Ok(Some(v)) if v.trashed_ms.is_none() && v.kind == VersionKind::Formal
                    );
                    if !stored_ok {
                        self.issue(
                            "reference_valid",
                            VisitSeverity::Warning,
                            "fixed_target_gone",
                            "index_entry",
                            &stored.version_id,
                            &index.name,
                            format!(
                                "第 {} 条钉住的版本已不存在/进回收站/降草稿，呈现已自动转保持最新",
                                pos + 1
                            ),
                        );
                    }
                }
            }
            // Version-latest judgement against the same
            // per-language latest the resolution uses.
            if let Ok(Some(version)) = self.store.get_module_version(&entry.version_id) {
                let latest = match &self.language {
                    Some(lang) => self
                        .store
                        .latest_active_formal_module_version_for_language(
                            &version.module_id,
                            lang,
                        )
                        .ok()
                        .flatten()
                        .map(|r| r.version),
                    None => self
                        .store
                        .latest_active_formal_module_version(&version.module_id)
                        .ok()
                        .flatten(),
                };
                if let Some(latest) = latest {
                    if latest.id != entry.version_id {
                        let module_name = self
                            .store
                            .get_module_record(&version.module_id)
                            .ok()
                            .flatten()
                            .map(|m| m.name)
                            .unwrap_or_else(|| version.module_id.clone());
                        if is_latest {
                            self.issue(
                                "version_latest",
                                VisitSeverity::Blocking,
                                "latest_not_resolved",
                                "index_entry",
                                &entry.version_id,
                                &index.name,
                                format!(
                                    "第 {} 条「{module_name}」保持最新却没落到最新正式版 v{}",
                                    pos + 1,
                                    latest.number.clone().unwrap_or_default()
                                ),
                            );
                        } else {
                            self.issue(
                                "version_latest",
                                VisitSeverity::Warning,
                                "pinned_behind_latest",
                                "index_entry",
                                &entry.version_id,
                                &index.name,
                                format!(
                                    "第 {} 条「{module_name}」钉在 v{}，最新正式版是 v{}",
                                    pos + 1,
                                    version.number.clone().unwrap_or_default(),
                                    latest.number.clone().unwrap_or_default()
                                ),
                            );
                        }
                    }
                }
            }
            self.check_version(&entry.version_id, &index.name);
        }
        // Index attachments ride along offline only when
        // their bytes are local.
        if let Ok(mut stmt) = self.store.conn.prepare(
            "SELECT id, filename, hash FROM attachments WHERE parent_type='index' AND parent_id=?1",
        ) {
            let rows: Vec<(String, String, String)> = stmt
                .query_map(params![index_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .map(|it| it.flatten().collect())
                .unwrap_or_default();
            drop(stmt);
            for (id, filename, hash) in rows {
                self.counts.materials += 1;
                if !self.blob_local(&hash) {
                    self.issue(
                        "material_file",
                        VisitSeverity::Blocking,
                        "attachment_not_local",
                        "attachment",
                        &id,
                        &index.name,
                        format!("附件「{filename}」的字节不在本地，离线打不开"),
                    );
                }
            }
        }
    }

    fn check_product(&mut self, product_id: &str) {
        self.expiry_targets.insert(product_id.to_string());
        self.counts.products += 1;
        let product = match self.store.get_product(product_id) {
            Ok(p) => p,
            Err(_) => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Blocking,
                    "product_missing",
                    "product",
                    product_id,
                    product_id,
                    "产品不在本地库中".to_string(),
                );
                return;
            }
        };
        if product.status == "off" {
            self.issue(
                "expired_withdrawn",
                VisitSeverity::Blocking,
                "product_withdrawn",
                "product",
                product_id,
                &product.name,
                "产品已被管理员下架（撤回）".to_string(),
            );
        }
        if let Ok(Some(_)) = self.store.get_object_review_mark("product", product_id) {
            self.issue(
                "review_pending",
                VisitSeverity::Warning,
                "container_review_pending",
                "product",
                product_id,
                &product.name,
                "产品带「需复核」标记".to_string(),
            );
        }
        if let Some(hash) = product.cover_ref.strip_prefix("img:") {
            if !self.blob_local(hash) {
                self.issue(
                    "material_file",
                    VisitSeverity::Warning,
                    "cover_not_local",
                    "product",
                    product_id,
                    &product.name,
                    "产品封面图不在本地，离线只能显占位".to_string(),
                );
            }
        }
        let materials = self.store.list_product_materials(product_id).unwrap_or_default();
        if materials.is_empty() {
            self.issue(
                "material_file",
                VisitSeverity::Warning,
                "product_no_materials",
                "product",
                product_id,
                &product.name,
                "产品没有任何材料".to_string(),
            );
        }
        for mat in &materials {
            self.counts.materials += 1;
            let name = if mat.title.trim().is_empty() {
                format!("{} / {}", product.name, mat.kind)
            } else {
                format!("{} / {}", product.name, mat.title)
            };
            match mat.kind.as_str() {
                "ppt" => match mat.ref_kind.as_str() {
                    "module_index" => {
                        if matches!(self.store.get_module_index(&mat.ref_id), Ok(Some(_))) {
                            self.check_index(&mat.ref_id);
                        } else {
                            self.issue(
                                "reference_valid",
                                VisitSeverity::Blocking,
                                "material_index_missing",
                                "material",
                                &mat.id,
                                &name,
                                "材料引用的索引不在本地库中".to_string(),
                            );
                        }
                    }
                    "module_version" => {
                        let resolved = self
                            .store
                            .get_resolved_module_version(&mat.ref_id)
                            .ok()
                            .flatten();
                        match resolved {
                            Some(v) => self.check_version(&v.id, &name),
                            None => self.issue(
                                "reference_valid",
                                VisitSeverity::Blocking,
                                "material_version_missing",
                                "material",
                                &mat.id,
                                &name,
                                "材料引用的版本不在本地库中".to_string(),
                            ),
                        }
                    }
                    // Line C-demo materials reference the
                    // published demo itself; the legacy
                    // deck form names the same object.
                    "showroom" | "deck" => {
                        self.check_showroom_ref(&mat.ref_id, &name, &mat.id)
                    }
                    _ => {
                        self.issue(
                            "reference_valid",
                            VisitSeverity::Blocking,
                            "material_ref_unknown",
                            "material",
                            &mat.id,
                            &name,
                            format!("材料引用类型「{}」无法在本地解析", mat.ref_kind),
                        );
                    }
                },
                "link" => {
                    self.issue(
                        "material_file",
                        VisitSeverity::Warning,
                        "link_material_offline",
                        "material",
                        &mat.id,
                        &name,
                        format!("链接材料离线打不开：{}", mat.url),
                    );
                }
                "intro" => {
                    if mat.body.trim().is_empty() {
                        self.issue(
                            "material_file",
                            VisitSeverity::Warning,
                            "intro_empty",
                            "material",
                            &mat.id,
                            &name,
                            "介绍材料正文为空".to_string(),
                        );
                    }
                }
                // File materials: the declared kinds
                // (pdf / video / word / model3d) plus
                // image / excel and anything else carrying
                // a path — all judged the same way: bytes
                // local and openable, extension honest.
                _ => self.check_file_material(mat, &name),
            }
        }
    }

    fn check_file_material(&mut self, mat: &crate::store::ProductMaterialRec, name: &str) {
        let (file_name, local) = match product_material_blob_ref(&mat.path) {
            Some((hash, file_name)) => {
                let ok = self.blob_local(&hash);
                (file_name, ok)
            }
            None => {
                let path = std::path::Path::new(mat.path.trim());
                let ok = !mat.path.trim().is_empty()
                    && std::fs::metadata(path)
                        .map(|m| m.is_file() && m.len() > 0)
                        .unwrap_or(false);
                (mat.path.clone(), ok)
            }
        };
        if mat.path.trim().is_empty() {
            self.issue(
                "material_file",
                VisitSeverity::Blocking,
                "material_no_file",
                "material",
                &mat.id,
                name,
                format!("{} 材料没有文件", mat.kind),
            );
            return;
        }
        if !local {
            self.issue(
                "material_file",
                VisitSeverity::Blocking,
                "material_not_local",
                "material",
                &mat.id,
                name,
                format!("{} 材料「{file_name}」不在本地或为空，离线打不开", mat.kind),
            );
            return;
        }
        let ext = std::path::Path::new(&file_name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let expected: &[&str] = match mat.kind.as_str() {
            "pdf" => &["pdf"],
            "word" => &["doc", "docx", "rtf", "odt"],
            "excel" => &["xls", "xlsx", "csv", "ods"],
            "image" => &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"],
            "video" => &["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"],
            "model3d" => &["glb", "gltf", "obj", "stl", "fbx", "usdz"],
            _ => &[],
        };
        if !expected.is_empty() && !expected.contains(&ext.as_str()) {
            self.issue(
                "material_file",
                VisitSeverity::Warning,
                "material_extension_mismatch",
                "material",
                &mat.id,
                name,
                format!(
                    "{} 材料「{file_name}」扩展名 .{ext} 与类型不符，本地程序可能打不开",
                    mat.kind
                ),
            );
        }
    }

    fn check_showroom_ref(&mut self, showroom_id: &str, where_name: &str, material_id: &str) {
        match self.store.get_showroom(showroom_id) {
            Ok(Some(item)) => {
                if item.state != "live" {
                    self.issue(
                        "expired_withdrawn",
                        VisitSeverity::Blocking,
                        "showroom_not_live",
                        "material",
                        material_id,
                        where_name,
                        format!("材料引用的演示「{}」状态为 {}，未上线/已撤回", item.title, item.state),
                    );
                }
                if let Some(index_id) = &item.canon_index_id {
                    self.check_index(index_id);
                }
            }
            _ => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Blocking,
                    "material_deck_missing",
                    "material",
                    material_id,
                    where_name,
                    "材料引用的演示不在本地库中".to_string(),
                );
            }
        }
    }

    fn check_showroom(&mut self, showroom_id: &str) {
        self.expiry_targets.insert(showroom_id.to_string());
        self.counts.showrooms += 1;
        let item = match self.store.get_showroom(showroom_id) {
            Ok(Some(i)) => i,
            _ => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Blocking,
                    "showroom_missing",
                    "showroom",
                    showroom_id,
                    showroom_id,
                    "演示不在本地库中".to_string(),
                );
                return;
            }
        };
        if item.state != "live" {
            self.issue(
                "expired_withdrawn",
                VisitSeverity::Blocking,
                "showroom_not_live",
                "showroom",
                showroom_id,
                &item.title,
                format!("演示状态为 {}，未上线/已撤回", item.state),
            );
        }
        if let Ok(Some(_)) = self.store.get_object_review_mark("deck", showroom_id) {
            self.issue(
                "review_pending",
                VisitSeverity::Warning,
                "container_review_pending",
                "showroom",
                showroom_id,
                &item.title,
                "演示带「需复核」标记".to_string(),
            );
        }
        match &item.canon_index_id {
            Some(index_id) => self.check_index(index_id),
            None => {
                self.issue(
                    "reference_valid",
                    VisitSeverity::Warning,
                    "showroom_no_canon_anchor",
                    "showroom",
                    showroom_id,
                    &item.title,
                    "演示没有本地索引锚点，无法核对离线内容".to_string(),
                );
            }
        }
    }

    /// Expired shares / link shares naming anything in
    /// the checked set. A withdrawn share's row is
    /// deleted by the withdraw itself, so absence is
    /// not judged here — the withdrawn object's own
    /// state (showroom not live, product off) is.
    fn check_expiry(&mut self) {
        if self.expiry_targets.is_empty() {
            return;
        }
        let mut rows: Vec<(String, String, String, i64)> = Vec::new();
        if let Ok(mut stmt) = self
            .store
            .conn
            .prepare("SELECT id, item_id, title, expires_ms FROM shares")
        {
            let got: Vec<(String, String, String, i64)> = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .map(|it| it.flatten().collect())
                .unwrap_or_default();
            rows.extend(got);
        }
        if let Ok(mut stmt) = self
            .store
            .conn
            .prepare("SELECT token_hash, source_id, title, expires_ms FROM link_shares")
        {
            let got: Vec<(String, String, String, i64)> = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .map(|it| it.flatten().collect())
                .unwrap_or_default();
            rows.extend(got);
        }
        for (id, item_id, title, expires_ms) in rows {
            if !self.expiry_targets.contains(&item_id) {
                continue;
            }
            self.counts.shares += 1;
            if expires_ms > 0 && self.now >= expires_ms {
                self.issue(
                    "expired_withdrawn",
                    VisitSeverity::Blocking,
                    "share_expired",
                    "share",
                    &id,
                    &title,
                    "分享已过期，客户侧打不开".to_string(),
                );
            }
        }
    }
}

impl Store {
    /// The 「准备客户拜访」 offline readiness check.
    /// Read-only: no row, file or setting is written,
    /// whatever the verdict.
    pub fn visit_check(&self, request: &VisitCheckRequest) -> SResult<VisitCheckReport> {
        if request.index_ids.is_empty()
            && request.product_ids.is_empty()
            && request.showroom_ids.is_empty()
        {
            return Err("请先选择要检查的索引、产品或演示".to_string());
        }
        let language = request
            .language
            .as_deref()
            .map(|l| crate::store::lang_code_of(l).trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty());
        let mut checker = Checker {
            store: self,
            language: language.clone(),
            now: if request.now_ms > 0 { request.now_ms } else { now_ms() },
            counts: VisitCounts::default(),
            issues: Vec::new(),
            seen_issues: HashSet::new(),
            checked_indexes: HashSet::new(),
            checked_versions: HashSet::new(),
            expiry_targets: HashSet::new(),
        };
        for id in &request.index_ids {
            checker.check_index(id);
        }
        for id in &request.product_ids {
            checker.check_product(id);
        }
        for id in &request.showroom_ids {
            checker.check_showroom(id);
        }
        checker.check_expiry();

        let counts = checker.counts.clone();
        let all_green = checker.issues.is_empty();
        let offline_ready = counts.blocking == 0;
        let checked = format!(
            "索引 {} · 条目 {} · 产品 {} · 材料 {} · 演示 {} · 版本 {} · 页 {} · 分享 {}",
            counts.indexes,
            counts.entries,
            counts.products,
            counts.materials,
            counts.showrooms,
            counts.versions,
            counts.pages,
            counts.shares
        );
        let summary = if all_green {
            format!("全绿，可离线：{checked}，无任何问题")
        } else if offline_ready {
            format!(
                "可离线，但有 {} 个提醒（阻断 0）：{checked}",
                counts.warning
            )
        } else {
            format!(
                "不可离线：{} 个阻断、{} 个提醒。{checked}",
                counts.blocking, counts.warning
            )
        };
        // Blocking first, then by category, so the face
        // reads the verdict top-down.
        let mut issues = checker.issues;
        issues.sort_by(|a, b| {
            let rank = |s: VisitSeverity| match s {
                VisitSeverity::Blocking => 0,
                VisitSeverity::Warning => 1,
            };
            rank(a.severity)
                .cmp(&rank(b.severity))
                .then_with(|| a.category.cmp(&b.category))
                .then_with(|| a.location_name.cmp(&b.location_name))
        });
        Ok(VisitCheckReport {
            offline_ready,
            all_green,
            language,
            counts,
            issues,
            summary,
        })
    }
}
