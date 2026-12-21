//! Content health check (line C, 我方新增): a READ-ONLY report
//! over the local library. Nothing here writes, repairs,
//! resolves-and-rewrites, or deletes: every finding names the
//! object a face can jump to, and the human decides.
//!
//! The six categories and their exact calibers (the model has
//! no expiry field on modules, so "过期" is defined on the
//! references that can actually go stale):
//! - Expired: a fixed (non follow-latest) entry on an index
//!   branch head pinned to a formal version while its module
//!   has a newer active formal version; plus shares / link
//!   shares whose stored expiry has passed (when those tables
//!   exist in this store).
//! - DuplicateModule: active modules sharing a normalized
//!   name, or (under different names) an identical page
//!   fingerprint multiset on their latest formal version.
//! - ProductMissing: a product with no materials, a product
//!   material whose canonical target (module_index /
//!   module_version) no longer exists, or a product cover
//!   naming a version that no longer exists. An empty cover
//!   is the standing placeholder and is NOT a finding.
//! - LanguageStale: a language an earlier active formal
//!   version carried that the latest active formal version
//!   no longer carries, or a language group on the latest
//!   formal version holding zero pages.
//! - BrokenReference: stored references that no longer land
//!   on live stock — index head entries naming a missing /
//!   trashed module or a missing / trashed / consumed /
//!   foreign-module version, a module in-use pin naming a
//!   version that is not its active formal version, and pin
//!   board rows naming a missing module or version. (Read-time
//!   resolution already falls back for these; the report is
//!   where the stored breakage becomes visible.)
//! - Unmaintained: a module / index / product whose last
//!   activity is older than the configured threshold
//!   (default 180 days). Module activity is the newest of
//!   module creation, any version creation, and any page
//!   content update inside its versions; index activity is
//!   the newest commit (or creation); product activity is
//!   updated_ms (or creation).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::module_model::entry_policy_is_latest;
use crate::semver::SemVer;

pub const HEALTH_DEFAULT_STALE_DAYS: i64 = 180;
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthConfig {
    /// 长期无人维护 threshold in days; clamped to 1..=3650.
    pub stale_days: i64,
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self { stale_days: HEALTH_DEFAULT_STALE_DAYS }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCategory {
    Expired,
    DuplicateModule,
    ProductMissing,
    LanguageStale,
    BrokenReference,
    Unmaintained,
}

impl HealthCategory {
    pub const ALL: [HealthCategory; 6] = [
        HealthCategory::Expired,
        HealthCategory::DuplicateModule,
        HealthCategory::ProductMissing,
        HealthCategory::LanguageStale,
        HealthCategory::BrokenReference,
        HealthCategory::Unmaintained,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HealthCategory::Expired => "过期",
            HealthCategory::DuplicateModule => "重复模块",
            HealthCategory::ProductMissing => "产品缺失",
            HealthCategory::LanguageStale => "语言未更新",
            HealthCategory::BrokenReference => "引用失效",
            HealthCategory::Unmaintained => "长期无人维护",
        }
    }
}

/// Where a finding's 定位 jump lands. `None` is for findings
/// with no live object to open (an expired share); the face
/// shows the row without a jump button rather than faking one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthTargetKind {
    Module,
    Index,
    Product,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthItem {
    pub category: HealthCategory,
    /// Machine-stable finding code (e.g. "fixed_entry_behind").
    pub code: String,
    pub title: String,
    pub detail: String,
    pub target_kind: HealthTargetKind,
    pub target_id: String,
    pub target_name: String,
    /// Whole days since the relevant moment, when the finding
    /// is age-shaped (expired share, unmaintained).
    pub age_days: Option<i64>,
    pub at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCounts {
    pub expired: usize,
    pub duplicate_module: usize,
    pub product_missing: usize,
    pub language_stale: usize,
    pub broken_reference: usize,
    pub unmaintained: usize,
}

impl HealthCounts {
    pub fn total(&self) -> usize {
        self.expired
            + self.duplicate_module
            + self.product_missing
            + self.language_stale
            + self.broken_reference
            + self.unmaintained
    }
    pub fn of(&self, category: HealthCategory) -> usize {
        match category {
            HealthCategory::Expired => self.expired,
            HealthCategory::DuplicateModule => self.duplicate_module,
            HealthCategory::ProductMissing => self.product_missing,
            HealthCategory::LanguageStale => self.language_stale,
            HealthCategory::BrokenReference => self.broken_reference,
            HealthCategory::Unmaintained => self.unmaintained,
        }
    }
}

/// The denominator: what was actually scanned, so an empty
/// report reads as "checked N, found 0", never as silence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthScanned {
    pub modules: usize,
    pub indexes: usize,
    pub products: usize,
    pub index_entries: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthReport {
    pub generated_ms: i64,
    pub stale_days: i64,
    pub scanned: HealthScanned,
    pub counts: HealthCounts,
    pub items: Vec<HealthItem>,
}

struct ModuleRow {
    id: String,
    name: String,
    created_ms: i64,
    pinned: Option<String>,
    trashed: bool,
}

struct VersionRow {
    id: String,
    module_id: String,
    formal: bool,
    number: Option<String>,
    created_ms: i64,
    trashed: bool,
    consumed: bool,
}

impl VersionRow {
    fn active(&self) -> bool {
        !self.trashed && !self.consumed
    }
    fn active_formal(&self) -> bool {
        self.formal && self.active()
    }
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get(0),
    )
}

fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn version_key(v: &VersionRow) -> (Option<SemVer>, i64) {
    (
        v.number.as_deref().and_then(SemVer::parse_lenient),
        v.created_ms,
    )
}

/// Run the whole check against one store connection. Pure
/// read: SELECTs only.
pub fn content_health_report(
    conn: &Connection,
    config: HealthConfig,
    now_ms: i64,
) -> rusqlite::Result<HealthReport> {
    let stale_days = config.stale_days.clamp(1, 3650);
    let mut items: Vec<HealthItem> = Vec::new();

    // ---- load stock -------------------------------------------------
    let mut modules: Vec<ModuleRow> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT m.id,m.name,m.created_ms,m.pinned_in_use_version_id,
                    EXISTS(SELECT 1 FROM module_trash t WHERE t.module_id=m.id)
             FROM modules m ORDER BY m.created_ms,m.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ModuleRow {
                id: r.get(0)?,
                name: r.get(1)?,
                created_ms: r.get(2)?,
                pinned: r.get(3)?,
                trashed: r.get(4)?,
            })
        })?;
        for row in rows {
            modules.push(row?);
        }
    }
    let module_by_id: HashMap<&str, &ModuleRow> =
        modules.iter().map(|m| (m.id.as_str(), m)).collect();
    let active_modules: Vec<&ModuleRow> = modules.iter().filter(|m| !m.trashed).collect();

    let mut versions: Vec<VersionRow> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,
                    EXISTS(SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id),
                    EXISTS(SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
             FROM module_versions v ORDER BY v.created_ms,v.id",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind: String = r.get(2)?;
            Ok(VersionRow {
                id: r.get(0)?,
                module_id: r.get(1)?,
                formal: kind == "formal",
                number: r.get(3)?,
                created_ms: r.get(4)?,
                trashed: r.get(5)?,
                consumed: r.get(6)?,
            })
        })?;
        for row in rows {
            versions.push(row?);
        }
    }
    let version_by_id: HashMap<&str, &VersionRow> =
        versions.iter().map(|v| (v.id.as_str(), v)).collect();
    let mut versions_of: HashMap<&str, Vec<&VersionRow>> = HashMap::new();
    for v in &versions {
        versions_of.entry(v.module_id.as_str()).or_default().push(v);
    }
    let latest_formal: HashMap<&str, &VersionRow> = active_modules
        .iter()
        .filter_map(|m| {
            versions_of
                .get(m.id.as_str())
                .and_then(|vs| {
                    vs.iter()
                        .filter(|v| v.active_formal())
                        .max_by(|a, b| version_key(a).cmp(&version_key(b)))
                        .copied()
                })
                .map(|v| (m.id.as_str(), v))
        })
        .collect();

    // Language groups per version: language -> page count.
    let mut langs_of: HashMap<String, BTreeMap<String, i64>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT lc.version_id,lc.language,COUNT(pr.id)
             FROM module_language_contents lc
             LEFT JOIN module_page_groups g ON g.language_content_id=lc.id
             LEFT JOIN module_page_references pr ON pr.group_id=g.id
             GROUP BY lc.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        for row in rows {
            let (vid, lang, pages) = row?;
            langs_of.entry(vid).or_default().insert(lang, pages);
        }
    }

    // Page fingerprints per version (duplicate-content signal)
    // and last page-content activity per module.
    let mut fingerprints_of: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT lc.version_id,pc.fingerprint
             FROM module_language_contents lc
             JOIN module_page_groups g ON g.language_content_id=lc.id
             JOIN module_page_references pr ON pr.group_id=g.id
             JOIN module_page_contents pc ON pc.page_id=pr.page_id
             WHERE pc.fingerprint<>''",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (vid, fp) = row?;
            fingerprints_of.entry(vid).or_default().push(fp);
        }
        for fps in fingerprints_of.values_mut() {
            fps.sort();
        }
    }
    let mut module_activity: HashMap<String, i64> = HashMap::new();
    for m in &active_modules {
        module_activity.insert(m.id.clone(), m.created_ms);
    }
    for v in &versions {
        if let Some(at) = module_activity.get_mut(&v.module_id) {
            *at = (*at).max(v.created_ms);
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT v.module_id,MAX(pc.updated_ms)
             FROM module_versions v
             JOIN module_language_contents lc ON lc.version_id=v.id
             JOIN module_page_groups g ON g.language_content_id=lc.id
             JOIN module_page_references pr ON pr.group_id=g.id
             JOIN module_page_contents pc ON pc.page_id=pr.page_id
             GROUP BY v.module_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
        })?;
        for row in rows {
            let (mid, at) = row?;
            if let (Some(slot), Some(at)) = (module_activity.get_mut(&mid), at) {
                *slot = (*slot).max(at);
            }
        }
    }

    // Indexes + branch-head entries.
    let mut indexes: Vec<(String, String, i64)> = Vec::new();
    {
        let mut stmt =
            conn.prepare(
                "SELECT id,name,created_ms FROM module_indexes
                 WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                                   WHERE t.index_id=module_indexes.id)
                 ORDER BY created_ms,id",
            )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        for row in rows {
            indexes.push(row?);
        }
    }
    let index_by_id: HashMap<&str, &(String, String, i64)> =
        indexes.iter().map(|i| (i.0.as_str(), i)).collect();
    struct EntryRow {
        index_id: String,
        position: i64,
        module_id: String,
        version_id: String,
        policy_json: String,
    }
    let mut head_entries: Vec<EntryRow> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT c.index_id,e.position,e.module_id,e.version_id,e.policy_json
             FROM module_index_branches b
             JOIN module_index_commits c ON c.id=b.head_commit_id
             JOIN module_index_entries e ON e.commit_id=c.id
             WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                               WHERE t.index_id=c.index_id)
             ORDER BY c.index_id,e.position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(EntryRow {
                index_id: r.get(0)?,
                position: r.get(1)?,
                module_id: r.get(2)?,
                version_id: r.get(3)?,
                policy_json: r.get(4)?,
            })
        })?;
        for row in rows {
            head_entries.push(row?);
        }
    }

    let push = |items: &mut Vec<HealthItem>,
                category: HealthCategory,
                code: &str,
                title: String,
                detail: String,
                kind: HealthTargetKind,
                id: &str,
                name: &str,
                age_days: Option<i64>,
                at_ms: Option<i64>| {
        items.push(HealthItem {
            category,
            code: code.to_string(),
            title,
            detail,
            target_kind: kind,
            target_id: id.to_string(),
            target_name: name.to_string(),
            age_days,
            at_ms,
        });
    };

    // ---- 过期 + 引用失效 (index head entries) ----------------------
    for e in &head_entries {
        let (index_name, _) = index_by_id
            .get(e.index_id.as_str())
            .map(|i| (i.1.clone(), i.2))
            .unwrap_or_default();
        let module = module_by_id.get(e.module_id.as_str()).copied();
        let version = version_by_id.get(e.version_id.as_str()).copied();
        let broken = |items: &mut Vec<HealthItem>, detail: String| {
            push(
                items,
                HealthCategory::BrokenReference,
                "index_entry_broken",
                format!("索引「{index_name}」第 {} 条引用失效", e.position + 1),
                detail,
                HealthTargetKind::Index,
                &e.index_id,
                &index_name,
                None,
                None,
            );
        };
        match (module, version) {
            (None, _) => broken(
                &mut items,
                format!("条目命名的模块 {} 已不存在", e.module_id),
            ),
            (Some(m), _) if m.trashed => broken(
                &mut items,
                format!("条目命名的模块「{}」已在回收站", m.name),
            ),
            (Some(_), None) => broken(
                &mut items,
                format!("条目命名的版本 {} 已不存在", e.version_id),
            ),
            (Some(m), Some(v)) if v.module_id != m.id => broken(
                &mut items,
                format!("条目命名的版本不属于模块「{}」", m.name),
            ),
            (Some(m), Some(v)) if v.trashed => broken(
                &mut items,
                format!("条目命名的版本（模块「{}」）已在回收站", m.name),
            ),
            (Some(m), Some(v)) if v.consumed => broken(
                &mut items,
                format!("条目命名的版本（模块「{}」）已被合并消耗", m.name),
            ),
            (Some(m), Some(v)) => {
                // 过期: fixed entry behind the module's latest.
                if !entry_policy_is_latest(&e.policy_json) && v.active_formal() {
                    if let Some(latest) = latest_formal.get(m.id.as_str()) {
                        if latest.id != v.id
                            && version_key(latest) > version_key(v)
                        {
                            push(
                                &mut items,
                                HealthCategory::Expired,
                                "fixed_entry_behind",
                                format!(
                                    "索引「{index_name}」第 {} 条钉在旧版",
                                    e.position + 1
                                ),
                                format!(
                                    "模块「{}」钉住 v{}，已有更新的正式版 v{}",
                                    m.name,
                                    v.number.as_deref().unwrap_or("?"),
                                    latest.number.as_deref().unwrap_or("?"),
                                ),
                                HealthTargetKind::Index,
                                &e.index_id,
                                &index_name,
                                None,
                                None,
                            );
                        }
                    }
                }
            }
        }
    }

    // In-use pins that no longer land on an active formal
    // version of their own module.
    for m in &active_modules {
        if let Some(pin) = &m.pinned {
            let ok = version_by_id
                .get(pin.as_str())
                .map(|v| v.module_id == m.id && v.active_formal())
                .unwrap_or(false);
            if !ok {
                push(
                    &mut items,
                    HealthCategory::BrokenReference,
                    "in_use_pin_broken",
                    format!("模块「{}」的在用版本钉失效", m.name),
                    "钉住的版本已不存在、已进回收站、已被合并消耗或不属于本模块".into(),
                    HealthTargetKind::Module,
                    &m.id,
                    &m.name,
                    None,
                    None,
                );
            }
        }
    }

    // Pin board rows naming missing stock.
    {
        let mut stmt = conn.prepare(
            "SELECT index_id,position,module_id,version_id
             FROM module_index_pins
             WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t
                               WHERE t.index_id=module_index_pins.index_id)
             ORDER BY index_id,position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (index_id, position, module_id, version_id) = row?;
            if !module_by_id.contains_key(module_id.as_str())
                || !version_by_id.contains_key(version_id.as_str())
            {
                let index_name = index_by_id
                    .get(index_id.as_str())
                    .map(|i| i.1.clone())
                    .unwrap_or_default();
                push(
                    &mut items,
                    HealthCategory::BrokenReference,
                    "pin_board_broken",
                    format!("索引「{index_name}」发布钉板第 {} 条失效", position + 1),
                    "钉板命名的模块或版本已不存在".into(),
                    HealthTargetKind::Index,
                    &index_id,
                    &index_name,
                    None,
                    None,
                );
            }
        }
    }

    // Expired shares (only when this store carries them).
    for (table, title_col) in [("shares", "title"), ("link_shares", "title")] {
        if table_exists(conn, table)? {
            let sql = format!(
                "SELECT {title_col},expires_ms FROM {table} WHERE expires_ms>0 AND expires_ms<?1 ORDER BY expires_ms"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([now_ms], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (title, expires_ms) = row?;
                push(
                    &mut items,
                    HealthCategory::Expired,
                    "share_expired",
                    format!("分享「{title}」已过期"),
                    "分享的有效期已过，接收方将无法再打开".into(),
                    HealthTargetKind::None,
                    "",
                    &title,
                    Some(((now_ms - expires_ms) / DAY_MS).max(0)),
                    Some(expires_ms),
                );
            }
        }
    }

    // ---- 重复模块 ---------------------------------------------------
    let mut by_name: BTreeMap<String, Vec<&ModuleRow>> = BTreeMap::new();
    for m in &active_modules {
        let key = normalize_name(&m.name);
        if !key.is_empty() {
            by_name.entry(key).or_default().push(m);
        }
    }
    let mut name_dup_ids: HashSet<&str> = HashSet::new();
    for group in by_name.values().filter(|g| g.len() > 1) {
        for m in group {
            name_dup_ids.insert(m.id.as_str());
            let others: Vec<&str> = group
                .iter()
                .filter(|o| o.id != m.id)
                .map(|o| o.name.as_str())
                .collect();
            push(
                &mut items,
                HealthCategory::DuplicateModule,
                "duplicate_name",
                format!("模块「{}」重名", m.name),
                format!("另有 {} 个同名模块：{}", others.len(), others.join("、")),
                HealthTargetKind::Module,
                &m.id,
                &m.name,
                None,
                None,
            );
        }
    }
    // Identical content under different names.
    let mut by_content: BTreeMap<Vec<String>, Vec<&ModuleRow>> = BTreeMap::new();
    for m in &active_modules {
        if name_dup_ids.contains(m.id.as_str()) {
            continue;
        }
        if let Some(latest) = latest_formal.get(m.id.as_str()) {
            if let Some(fps) = fingerprints_of.get(&latest.id) {
                if !fps.is_empty() {
                    by_content.entry(fps.clone()).or_default().push(m);
                }
            }
        }
    }
    for (fps, group) in by_content.iter().filter(|(_, g)| g.len() > 1) {
        for m in group {
            let others: Vec<&str> = group
                .iter()
                .filter(|o| o.id != m.id)
                .map(|o| o.name.as_str())
                .collect();
            push(
                &mut items,
                HealthCategory::DuplicateModule,
                "duplicate_content",
                format!("模块「{}」与他模块内容相同", m.name),
                format!(
                    "最新正式版 {} 页指纹与「{}」完全一致",
                    fps.len(),
                    others.join("、")
                ),
                HealthTargetKind::Module,
                &m.id,
                &m.name,
                None,
                None,
            );
        }
    }

    // ---- 语言未更新 -------------------------------------------------
    for m in &active_modules {
        let Some(latest) = latest_formal.get(m.id.as_str()) else {
            continue;
        };
        let latest_langs = langs_of.get(&latest.id).cloned().unwrap_or_default();
        let mut earlier_langs: BTreeSet<String> = BTreeSet::new();
        if let Some(vs) = versions_of.get(m.id.as_str()) {
            for v in vs.iter().filter(|v| v.active_formal() && v.id != latest.id) {
                if version_key(v) < version_key(latest) {
                    if let Some(langs) = langs_of.get(&v.id) {
                        earlier_langs.extend(langs.keys().cloned());
                    }
                }
            }
        }
        for lang in earlier_langs.iter().filter(|l| !latest_langs.contains_key(*l)) {
            push(
                &mut items,
                HealthCategory::LanguageStale,
                "language_missing_in_latest",
                format!("模块「{}」最新版缺 {lang} 语言", m.name),
                format!(
                    "旧正式版有 {lang}，最新正式版 v{} 没有，该语言未跟上新版",
                    latest.number.as_deref().unwrap_or("?")
                ),
                HealthTargetKind::Module,
                &m.id,
                &m.name,
                None,
                None,
            );
        }
        for (lang, pages) in &latest_langs {
            if *pages == 0 {
                push(
                    &mut items,
                    HealthCategory::LanguageStale,
                    "language_group_empty",
                    format!("模块「{}」的 {lang} 语言组为空", m.name),
                    format!(
                        "最新正式版 v{} 的 {lang} 组没有任何页面",
                        latest.number.as_deref().unwrap_or("?")
                    ),
                    HealthTargetKind::Module,
                    &m.id,
                    &m.name,
                    None,
                    None,
                );
            }
        }
    }

    // ---- 产品缺失 ---------------------------------------------------
    let mut product_count = 0usize;
    let mut product_activity: Vec<(String, String, i64)> = Vec::new();
    if table_exists(conn, "products")? {
        let mut products: Vec<(String, String, String, i64, i64)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id,name,cover_ref,created_ms,updated_ms FROM products ORDER BY created_ms,id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                products.push(row?);
            }
        }
        product_count = products.len();
        let mut material_count: HashMap<String, i64> = HashMap::new();
        let mut materials: Vec<(String, String, String, String)> = Vec::new();
        if table_exists(conn, "product_materials")? {
            let mut stmt = conn.prepare(
                "SELECT product_id,title,ref_kind,ref_id FROM product_materials ORDER BY product_id,sort,created_ms",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let row = row?;
                *material_count.entry(row.0.clone()).or_default() += 1;
                materials.push(row);
            }
        }
        let product_name: HashMap<&str, &str> =
            products.iter().map(|p| (p.0.as_str(), p.1.as_str())).collect();
        for (pid, name, cover_ref, created_ms, updated_ms) in &products {
            product_activity.push((
                pid.clone(),
                name.clone(),
                if *updated_ms > 0 { *updated_ms } else { *created_ms },
            ));
            if material_count.get(pid).copied().unwrap_or(0) == 0 {
                push(
                    &mut items,
                    HealthCategory::ProductMissing,
                    "product_empty",
                    format!("产品「{name}」没有任何材料"),
                    "产品已建但材料为空，展示时无内容可看".into(),
                    HealthTargetKind::Product,
                    pid,
                    name,
                    None,
                    None,
                );
            }
            if !cover_ref.is_empty()
                && !cover_ref.starts_with("img:")
                && !version_by_id.contains_key(cover_ref.as_str())
            {
                push(
                    &mut items,
                    HealthCategory::ProductMissing,
                    "product_cover_missing",
                    format!("产品「{name}」封面版本已不存在"),
                    "封面命名的版本已被删除，封面将回退为占位图".into(),
                    HealthTargetKind::Product,
                    pid,
                    name,
                    None,
                    None,
                );
            }
        }
        for (pid, title, ref_kind, ref_id) in &materials {
            let missing = match ref_kind.as_str() {
                "module_index" => !index_by_id.contains_key(ref_id.as_str()),
                "module_version" => !version_by_id.contains_key(ref_id.as_str()),
                _ => false,
            };
            if missing {
                let name = product_name.get(pid.as_str()).copied().unwrap_or("");
                push(
                    &mut items,
                    HealthCategory::ProductMissing,
                    "product_material_missing",
                    format!("产品「{name}」的材料目标已不存在"),
                    format!(
                        "材料「{}」命名的{}已被删除",
                        if title.is_empty() { "未命名材料" } else { title },
                        if ref_kind == "module_index" { "索引" } else { "版本" },
                    ),
                    HealthTargetKind::Product,
                    pid,
                    name,
                    None,
                    None,
                );
            }
        }
    }

    // ---- 长期无人维护 ------------------------------------------------
    let threshold_ms = stale_days * DAY_MS;
    let mut stale = |items: &mut Vec<HealthItem>,
                     kind: HealthTargetKind,
                     id: &str,
                     name: &str,
                     label: &str,
                     last_ms: i64| {
        if last_ms > 0 && now_ms - last_ms > threshold_ms {
            push(
                items,
                HealthCategory::Unmaintained,
                "unmaintained",
                format!("{label}「{name}」长期无人维护"),
                format!(
                    "已 {} 天没有更新（阈值 {stale_days} 天）",
                    (now_ms - last_ms) / DAY_MS
                ),
                kind,
                id,
                name,
                Some((now_ms - last_ms) / DAY_MS),
                Some(last_ms),
            );
        }
    };
    for m in &active_modules {
        let last = module_activity.get(&m.id).copied().unwrap_or(m.created_ms);
        stale(&mut items, HealthTargetKind::Module, &m.id, &m.name, "模块", last);
    }
    {
        let mut last_commit: HashMap<String, i64> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT index_id,MAX(created_ms) FROM module_index_commits GROUP BY index_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
        })?;
        for row in rows {
            let (id, at) = row?;
            if let Some(at) = at {
                last_commit.insert(id, at);
            }
        }
        for (id, name, created_ms) in &indexes {
            let last = last_commit.get(id).copied().unwrap_or(*created_ms).max(*created_ms);
            stale(&mut items, HealthTargetKind::Index, id, name, "索引", last);
        }
    }
    for (id, name, last) in &product_activity {
        stale(&mut items, HealthTargetKind::Product, id, name, "产品", *last);
    }

    // Stable presentation order: category order, then title.
    let rank = |c: HealthCategory| match c {
        HealthCategory::Expired => 0,
        HealthCategory::DuplicateModule => 1,
        HealthCategory::ProductMissing => 2,
        HealthCategory::LanguageStale => 3,
        HealthCategory::BrokenReference => 4,
        HealthCategory::Unmaintained => 5,
    };
    items.sort_by(|a, b| {
        rank(a.category)
            .cmp(&rank(b.category))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });

    let mut counts = HealthCounts::default();
    for item in &items {
        match item.category {
            HealthCategory::Expired => counts.expired += 1,
            HealthCategory::DuplicateModule => counts.duplicate_module += 1,
            HealthCategory::ProductMissing => counts.product_missing += 1,
            HealthCategory::LanguageStale => counts.language_stale += 1,
            HealthCategory::BrokenReference => counts.broken_reference += 1,
            HealthCategory::Unmaintained => counts.unmaintained += 1,
        }
    }

    Ok(HealthReport {
        generated_ms: now_ms,
        stale_days,
        scanned: HealthScanned {
            modules: active_modules.len(),
            indexes: indexes.len(),
            products: product_count,
            index_entries: head_entries.len(),
        },
        counts,
        items,
    })
}

impl crate::store::Store {
    /// The read-only content health report over this store
    /// (line C). Local library only by construction: the
    /// caller holds the local Store; nothing is fetched.
    pub fn content_health_report(
        &self,
        config: HealthConfig,
        now_ms: i64,
    ) -> Result<HealthReport, String> {
        content_health_report(&self.conn, config, now_ms)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    const NOW: i64 = 1_800_000_000_000;

    fn fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::module_model::install(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE products(id TEXT PRIMARY KEY, name TEXT NOT NULL, cover_ref TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE product_materials(id TEXT PRIMARY KEY, product_id TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', ref_kind TEXT NOT NULL DEFAULT '', ref_id TEXT NOT NULL DEFAULT '', sort INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE shares(id TEXT PRIMARY KEY, title TEXT NOT NULL, expires_ms INTEGER NOT NULL DEFAULT 0);",
        )
        .unwrap();
        conn
    }

    fn module(conn: &Connection, id: &str, name: &str, created_ms: i64) {
        conn.execute(
            "INSERT INTO modules(id,name,description,created_ms) VALUES(?1,?2,'',?3)",
            params![id, name, created_ms],
        )
        .unwrap();
    }

    fn formal(conn: &Connection, id: &str, module_id: &str, number: &str, created_ms: i64) {
        conn.execute(
            "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position)
             VALUES(?1,?2,'formal',?3,?4,0)",
            params![id, module_id, number, created_ms],
        )
        .unwrap();
    }

    fn lang_group(conn: &Connection, version_id: &str, language: &str, pages: &[&str]) {
        let lc = format!("lc-{version_id}-{language}");
        let g = format!("g-{version_id}-{language}");
        conn.execute(
            "INSERT INTO module_language_contents(id,version_id,language) VALUES(?1,?2,?3)",
            params![lc, version_id, language],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_page_groups(id,language_content_id) VALUES(?1,?2)",
            params![g, lc],
        )
        .unwrap();
        for (i, fp) in pages.iter().enumerate() {
            let page = format!("p-{version_id}-{language}-{i}");
            conn.execute(
                "INSERT OR IGNORE INTO module_pages(id,created_ms,updated_ms) VALUES(?1,?2,?2)",
                params![page, NOW],
            )
            .unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO module_page_contents(page_id,fingerprint,updated_ms)
                 VALUES(?1,?2,?3)",
                params![page, fp, NOW],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO module_page_references(id,group_id,page_id,position)
                 VALUES(?1,?2,?3,?4)",
                params![format!("r-{page}"), g, page, i as i64],
            )
            .unwrap();
        }
    }

    fn index_with_entry(
        conn: &Connection,
        index_id: &str,
        module_id: &str,
        version_id: &str,
        policy: &str,
    ) {
        conn.execute(
            "INSERT INTO module_indexes(id,name,created_ms) VALUES(?1,?2,?3)",
            params![index_id, format!("索引{index_id}"), NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_index_commits(id,index_id,branch,author,message,created_ms)
             VALUES(?1,?2,'main','','',?3)",
            params![format!("c-{index_id}"), index_id, NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms)
             VALUES(?1,'main',?2,?3)",
            params![index_id, format!("c-{index_id}"), NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
             VALUES(?1,0,?2,?3,'zh',?4,'{}')",
            params![format!("c-{index_id}"), module_id, version_id, policy],
        )
        .unwrap();
    }

    fn codes(report: &HealthReport, category: HealthCategory) -> Vec<&str> {
        report
            .items
            .iter()
            .filter(|i| i.category == category)
            .map(|i| i.code.as_str())
            .collect()
    }

    #[test]
    fn empty_library_reports_zero_with_denominator() {
        let conn = fixture();
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        assert_eq!(report.stale_days, 180);
        assert_eq!(report.counts.total(), 0);
        assert_eq!(report.scanned.modules, 0);
    }

    #[test]
    fn expired_fixed_entry_and_share() {
        let conn = fixture();
        module(&conn, "m1", "甲", NOW);
        formal(&conn, "v1", "m1", "1.0.0", NOW);
        formal(&conn, "v2", "m1", "2.0.0", NOW);
        index_with_entry(&conn, "i1", "m1", "v1", "{\"mode\":\"locked\"}");
        // A follow-latest entry on the same module is not expired.
        index_with_entry(&conn, "i2", "m1", "v1", "{\"mode\":\"latest\"}");
        conn.execute(
            "INSERT INTO shares(id,title,expires_ms) VALUES('s1','旧分享',?1)",
            params![NOW - DAY_MS],
        )
        .unwrap();
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        let found = codes(&report, HealthCategory::Expired);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.contains(&"fixed_entry_behind"), "{found:?}");
        assert!(found.contains(&"share_expired"), "{found:?}");
        let fixed = report
            .items
            .iter()
            .find(|i| i.code == "fixed_entry_behind")
            .unwrap();
        assert_eq!(fixed.target_kind, HealthTargetKind::Index);
        assert_eq!(fixed.target_id, "i1");
    }

    #[test]
    fn duplicate_name_and_content() {
        let conn = fixture();
        module(&conn, "m1", "同名", NOW);
        module(&conn, "m2", " 同名 ", NOW);
        formal(&conn, "v1", "m1", "1.0.0", NOW);
        formal(&conn, "v2", "m2", "1.0.0", NOW);
        module(&conn, "m3", "丙", NOW);
        module(&conn, "m4", "丁", NOW);
        formal(&conn, "v3", "m3", "1.0.0", NOW);
        formal(&conn, "v4", "m4", "1.0.0", NOW);
        lang_group(&conn, "v3", "zh", &["fp-a", "fp-b"]);
        lang_group(&conn, "v4", "zh", &["fp-b", "fp-a"]);
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        let dup = codes(&report, HealthCategory::DuplicateModule);
        assert_eq!(dup.iter().filter(|c| **c == "duplicate_name").count(), 2);
        assert_eq!(dup.iter().filter(|c| **c == "duplicate_content").count(), 2);
    }

    #[test]
    fn product_missing_empty_material_and_cover() {
        let conn = fixture();
        conn.execute(
            "INSERT INTO products(id,name,cover_ref,created_ms,updated_ms) VALUES
             ('p1','空产品','',?1,?1),('p2','缺材料','gone-version',?1,?1)",
            params![NOW],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO product_materials(id,product_id,kind,title,ref_kind,ref_id)
             VALUES('mat1','p2','ppt','材料甲','module_index','gone-index')",
            [],
        )
        .unwrap();
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        let found = codes(&report, HealthCategory::ProductMissing);
        assert!(found.contains(&"product_empty"), "{found:?}");
        assert!(found.contains(&"product_material_missing"), "{found:?}");
        assert!(found.contains(&"product_cover_missing"), "{found:?}");
        assert_eq!(report.scanned.products, 2);
    }

    #[test]
    fn language_missing_in_latest_and_empty_group() {
        let conn = fixture();
        module(&conn, "m1", "甲", NOW);
        formal(&conn, "v1", "m1", "1.0.0", NOW);
        formal(&conn, "v2", "m1", "2.0.0", NOW);
        lang_group(&conn, "v1", "zh", &["fp-a"]);
        lang_group(&conn, "v1", "en", &["fp-b"]);
        lang_group(&conn, "v2", "zh", &["fp-c"]);
        lang_group(&conn, "v2", "ja", &[]);
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        let found = codes(&report, HealthCategory::LanguageStale);
        assert!(found.contains(&"language_missing_in_latest"), "{found:?}");
        assert!(found.contains(&"language_group_empty"), "{found:?}");
    }

    #[test]
    fn broken_references_entry_pin_and_board() {
        let conn = fixture();
        module(&conn, "m1", "甲", NOW);
        formal(&conn, "v1", "m1", "1.0.0", NOW);
        conn.execute(
            "UPDATE modules SET pinned_in_use_version_id='gone' WHERE id='m1'",
            [],
        )
        .unwrap();
        index_with_entry(&conn, "i1", "m1", "gone-version", "{\"mode\":\"locked\"}");
        conn.execute(
            "INSERT INTO module_index_pins(index_id,commit_id,position,entry_id,module_id,version_id,created_ms)
             VALUES('i1','c-i1',0,'e1','gone-module','v1',?1)",
            params![NOW],
        )
        .unwrap();
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        let found = codes(&report, HealthCategory::BrokenReference);
        assert!(found.contains(&"index_entry_broken"), "{found:?}");
        assert!(found.contains(&"in_use_pin_broken"), "{found:?}");
        assert!(found.contains(&"pin_board_broken"), "{found:?}");
    }

    #[test]
    fn unmaintained_threshold_is_configurable() {
        let conn = fixture();
        let old = NOW - 200 * DAY_MS;
        module(&conn, "m1", "旧模块", old);
        formal(&conn, "v1", "m1", "1.0.0", old);
        let report = content_health_report(&conn, HealthConfig::default(), NOW).unwrap();
        assert_eq!(codes(&report, HealthCategory::Unmaintained), ["unmaintained"]);
        assert_eq!(report.items[0].age_days, Some(200));
        // A wider threshold clears it; the report is read-only,
        // so re-running with another config just re-reads.
        let wide = content_health_report(
            &conn,
            HealthConfig { stale_days: 365 },
            NOW,
        )
        .unwrap();
        assert_eq!(wide.counts.unmaintained, 0);
        assert_eq!(wide.stale_days, 365);
    }
}
