//! 参数变更影响报告与绑定自动发现（我方新增，2026-12-19
//! B/C 批 C 线第二切片：参数影响）。
//!
//! 分工：参数实体与绑定登记在兄线（store_params /
//! params_ui，已落地 main）；本模块只做两件只读的事，
//! 入参是普通结构体（字段与兄线 ParamRec 对齐），检出
//! 逻辑独立成模块、独立可测；影响报告另附该参数已
//! 登记的绑定清单（接真表 list_param_bindings）——
//! 已登记位置即使文本扫描没命中也必须出现在清单里：
//!
//! 1. 变更影响报告 `param_change_impact`：参数改值后，
//!    检出仍含旧值的页面与 Word/Excel 材料，给出定位
//!    清单（页 ID/标题/所属模块版本/命中字段/原文片段；
//!    材料 ID/标题/类别/文件内定位/原文片段）。
//! 2. 自动发现 `suggest_param_bindings`：按「值+单位」
//!    匹配给出建议绑定的候选清单。建议只是建议——每条
//!    候选 `requires_manual_confirm` 恒为 true，本模块
//!    从不自动登记绑定，人工确认后由兄线的绑定登记面
//!    落表。
//!
//! Office 材料只检测、不改写：docx/xlsx 按 OPC 包只读
//! 解出文本（document/header/footer/footnotes、
//! sharedStrings/worksheets）做匹配，绝不回写文件；
//! 报告恒带 `office_notice` 明示「需人工改原件」，UI
//! 展示报告时必须原样呈现这句。旧格式 .doc/.xls 是
//! 二进制格式、本模块不解析——计入
//! `office_unreadable` 并列明材料，绝不静默漏报成
//! 「无影响」。
//!
//! 页面检出面：标题 / 描述 / 讲稿（持久化文本）+ 页
//! 正文（content_hash 单页包的文本 run 拼接——值与
//! 单位常被拆在相邻 run 里，拼接后才能按值+单位
//! 命中）。正文包读不出的页计入 `body_unreadable`，
//! 分母（扫了多少页/多少材料）恒在报告里，不给
//! 无分母的「已检出」。
//!
//! 匹配口径：
//! - 数值型旧值按数值相等匹配（215 = 215.0 = 215.00，
//!   千分位逗号与全角数字归一），且不命中更长数字的
//!   一部分（215 不命中 2150 / 1215 / 215.5）。
//! - 单位非空时，「值+单位」命中要求单位紧跟值之后
//!   （中间可有空格，单位大小写不敏感，且单位后不
//!   能再跟 ASCII 字母数字——V 不命中 VA；汉字紧贴
//!   不算标识符的一部分，容量215kWh / 215kWh容量
//!   都命中，边界口径与 numcheck 一致）。只有值、单位
//!   不相邻的命中降为 `value_only` 一档单列：影响
//!   报告收录（可能仍是旧值），自动发现不建议绑定
//!   （证据不足，防误绑）。
//! - 非数值旧值（如 IP65）按子串匹配，左右须为非
//!   ASCII 字母数字边界（防护IP65等级命中、XIP65Y
//!   不命中）；单位规则同上。

use crate::store::{db_err, SResult, Store};
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// UI 必须明示的 Office 口径：只检测、不自动改文件。
pub const PARAM_OFFICE_NOTICE: &str =
    "Word/Excel 材料只检测定位、本软件不会自动改写 Office 文件；参数变更后请按清单人工修改原件。";

/// 一次参数变更（字段与兄线 ParamRec 对齐；实体未
/// 落地时调用方也可直接构造）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamChange {
    pub param_id: String,
    pub name: String,
    pub old_value: String,
    pub old_unit: String,
    pub new_value: String,
    pub new_unit: String,
    /// 所属产品；None = 全局参数（材料面扫全部产品）。
    pub product_id: Option<String>,
}

/// 一处命中。`tier` = "value_unit"（值+单位相邻，
/// 强证据）| "value_only"（只有值，弱证据）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamHit {
    pub tier: String,
    /// 命中字段：page 侧 title/description/notes/body；
    /// material 侧 title/body/office（文件内文本）。
    pub field: String,
    /// 原文片段（命中处前后各约 24 字），供人工核对与
    /// 绑定锚点登记。
    pub snippet: String,
    /// 命中的原文写法（如 "215.0 kWh"）。
    pub matched_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamPageImpact {
    pub page_id: String,
    pub page_title: String,
    /// 该页一个活引用的归属（正式版优先）；无活引用
    /// 时为空串——页仍在清单里（孤立页同样含旧值）。
    pub module_name: String,
    pub version_label: String,
    pub language: String,
    pub hits: Vec<ParamHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamMaterialImpact {
    pub material_id: String,
    pub material_title: String,
    pub product_id: String,
    /// "word" | "excel" | "other"。
    pub material_kind: String,
    /// 文件内定位（如 word/document.xml、
    /// xl/worksheets/sheet1.xml）；标题/正文命中时为
    /// "材料标题" / "材料正文"。
    pub locator: String,
    pub hits: Vec<ParamHit>,
    /// 恒为 false：本软件从不自动改写 Office 文件。
    pub auto_modified: bool,
    /// 恒为 "manual_edit_original"：人工改原件。
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamImpactReport {
    pub param_id: String,
    pub name: String,
    pub old_value: String,
    pub old_unit: String,
    pub new_value: String,
    pub new_unit: String,
    /// 旧值与新值（含单位）实际相同：无变更，清单为空
    /// 且不扫描——改了个寂寞不该报一页影响。
    pub unchanged: bool,
    /// 该参数已登记的绑定（真表 param_bindings）：已知
    /// 位置清单，与下方文本检出互补——登记了但扫描没
    /// 命中的位置同样要人工处理。
    pub registered_bindings: Vec<crate::store_params::ParamBindingRec>,
    pub pages: Vec<ParamPageImpact>,
    pub materials: Vec<ParamMaterialImpact>,
    /// 分母：实际扫描的页数 / 材料数。
    pub scanned_pages: usize,
    pub scanned_materials: usize,
    /// 正文包读不出的页（只扫了标题/描述/讲稿）。
    pub body_unreadable: usize,
    /// Word/Excel 材料中文件读不出或旧格式不解析的
    /// 材料标题清单——这些材料没有结论，不等于无影响。
    pub office_unreadable: Vec<String>,
    pub office_notice: String,
}

/// 一条建议绑定候选。人工确认前只是建议。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamBindingSuggestion {
    /// "page" | "material"。
    pub kind: String,
    pub page_id: String,
    pub page_title: String,
    pub material_id: String,
    pub material_title: String,
    /// "word" | "excel" | "other"（page 类为空串）。
    pub material_kind: String,
    /// 建议锚点/定位：page 类为原文片段，material 类
    /// 为文件内定位 + 片段。
    pub anchor_text: String,
    pub locator: String,
    /// 恒为 true：必须人工确认后才登记绑定。
    pub requires_manual_confirm: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamBindingSuggestions {
    pub value: String,
    pub unit: String,
    pub suggestions: Vec<ParamBindingSuggestion>,
    pub scanned_pages: usize,
    pub scanned_materials: usize,
    pub body_unreadable: usize,
    pub office_unreadable: Vec<String>,
    pub office_notice: String,
}

/// 材料类别归一：直调兄线 store_params 的同一函数，
/// 不留第二份口径。
pub fn param_material_kind_of(kind: &str, title: &str, path: &str) -> &'static str {
    crate::store_params::material_kind_of(kind, title, path)
}

// ---------- 匹配内核（纯函数，独立可测） ----------

/// 全角数字/小数点/逗号/空格归一为半角，逐字 1:1，
/// 归一后与原文同长，位置可直接回原文取片段。
fn normalize_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '．' => '.',
            '，' => ',',
            '　' | '\u{00a0}' => ' ',
            _ => c,
        })
        .collect()
}

fn parse_number(raw: &str) -> Option<f64> {
    let cleaned: String = normalize_chars(raw.trim())
        .into_iter()
        .filter(|c| *c != ',' && *c != ' ')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn numbers_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// 单位是否紧跟在 `end` 之后（跳过空格，大小写不
/// 敏感，单位后不得再跟字母数字）。返回单位结束
/// 位置（char 下标）。
fn unit_follows(chars: &[char], end: usize, unit: &[char]) -> Option<usize> {
    if unit.is_empty() {
        return Some(end);
    }
    let mut i = end;
    while i < chars.len() && chars[i] == ' ' {
        i += 1;
    }
    if i + unit.len() > chars.len() {
        return None;
    }
    for (k, u) in unit.iter().enumerate() {
        if !chars[i + k].eq_ignore_ascii_case(u) {
            return None;
        }
    }
    let after = i + unit.len();
    if after < chars.len() && chars[after].is_ascii_alphanumeric() {
        return None;
    }
    Some(after)
}

fn snippet_of(original: &[char], start: usize, end: usize) -> String {
    let lo = start.saturating_sub(24);
    let hi = (end + 24).min(original.len());
    let mut s = String::new();
    if lo > 0 {
        s.push('…');
    }
    s.extend(&original[lo..hi]);
    if hi < original.len() {
        s.push('…');
    }
    s.replace(['\n', '\r', '\t'], " ")
}

/// 在一段文本里找旧值命中。`require_unit` 为真时只
/// 收「值+单位」档（自动发现用）；为假时两档都收
/// （影响报告用）。单位为空时值命中即强档。
pub fn find_param_hits(
    text: &str,
    value: &str,
    unit: &str,
    field: &str,
    require_unit: bool,
) -> Vec<ParamHit> {
    let original: Vec<char> = text.chars().collect();
    let chars = normalize_chars(text);
    let unit_chars: Vec<char> = normalize_chars(unit.trim());
    let mut hits = Vec::new();
    let mut push = |start: usize, value_end: usize, hits: &mut Vec<ParamHit>| {
        match unit_follows(&chars, value_end, &unit_chars) {
            Some(end) => hits.push(ParamHit {
                tier: "value_unit".to_string(),
                field: field.to_string(),
                snippet: snippet_of(&original, start, end),
                matched_text: original[start..end].iter().collect(),
            }),
            None => {
                if !require_unit && !unit_chars.is_empty() {
                    hits.push(ParamHit {
                        tier: "value_only".to_string(),
                        field: field.to_string(),
                        snippet: snippet_of(&original, start, value_end),
                        matched_text: original[start..value_end].iter().collect(),
                    });
                }
            }
        }
    };

    if let Some(target) = parse_number(value) {
        // 数值扫描：逐个切出数字 token（含千分位逗号、
        // 小数、负号），数值相等才算命中——token 切分
        // 本身保证不命中更长数字的一部分。
        let mut i = 0;
        while i < chars.len() {
            let starts = chars[i].is_ascii_digit()
                || (chars[i] == '-'
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_digit()
                    && (i == 0 || !chars[i - 1].is_ascii_alphanumeric()));
            if !starts {
                i += 1;
                continue;
            }
            let start = i;
            if chars[i] == '-' {
                i += 1;
            }
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (chars[i] == ','
                        && i + 1 < chars.len()
                        && chars[i + 1].is_ascii_digit()))
            {
                i += 1;
            }
            if i < chars.len()
                && chars[i] == '.'
                && i + 1 < chars.len()
                && chars[i + 1].is_ascii_digit()
            {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            // token 前若紧跟 ASCII 字母数字（如 IP65 的 65、
            // A215），是标识符的一部分，不是参数值。
            if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
                continue;
            }
            let token: String = chars[start..i].iter().collect();
            if let Some(found) = parse_number(&token) {
                if numbers_equal(found, target) {
                    push(start, i, &mut hits);
                }
            }
        }
    } else {
        // 非数值旧值：子串匹配 + 字母数字边界。
        let needle: Vec<char> = normalize_chars(value.trim());
        if needle.is_empty() || needle.len() > chars.len() {
            return hits;
        }
        let mut i = 0;
        while i + needle.len() <= chars.len() {
            let matched = needle
                .iter()
                .enumerate()
                .all(|(k, n)| chars[i + k].eq_ignore_ascii_case(n));
            if matched {
                let before_ok = i == 0 || !chars[i - 1].is_ascii_alphanumeric();
                let after = i + needle.len();
                let after_ok = after >= chars.len() || !chars[after].is_ascii_alphanumeric();
                if before_ok && after_ok {
                    push(i, after, &mut hits);
                    i = after;
                    continue;
                }
            }
            i += 1;
        }
    }
    hits
}

// ---------- Office 文本只读抽取 ----------

/// 从一段 OOXML 里抽全部文本节点（w:t / a:t / t 同
/// 本地名 t），以空格拼接——值与单位被拆在相邻
/// run/cell 时拼接后仍可按值+单位命中。
fn xml_text(xml: &str) -> String {
    match crate::pptx::parse_xml(xml, "office part") {
        Ok(root) => root
            .find_all(craft_xml::Local("t"))
            .map(|el| el.text().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        Err(_) => String::new(),
    }
}

/// Excel 数值单元格的值在 <v> 里（sharedStrings 只
/// 存字符串）；把 <v> 文本一并抽出，数值旧值才检
/// 得到。定位到 sheet part，单元格坐标不硬凑。
fn xml_cell_values(xml: &str) -> String {
    match crate::pptx::parse_xml(xml, "office part") {
        Ok(root) => root
            .find_all(craft_xml::Local("v"))
            .map(|el| el.text().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        Err(_) => String::new(),
    }
}

/// 读一个 Word/Excel 材料的文本面：(定位, 文本) 列表。
/// Err = 文件读不出/旧格式不解析（调用方列入
/// office_unreadable，不静默）。
fn office_texts(
    store: &Store,
    kind: &str,
    title: &str,
    path: &str,
) -> Result<Vec<(String, String)>, String> {
    let lower = format!("{title} {path}").to_lowercase();
    if (lower.contains(".doc") && !lower.contains(".docx"))
        || (lower.contains(".xls") && !lower.contains(".xlsx"))
    {
        return Err("旧格式 .doc/.xls 不解析".to_string());
    }
    let bytes = match crate::store_misc::product_material_blob_ref(path) {
        Some((hash, _name)) => store.file_get(&hash)?,
        None => {
            if path.trim().is_empty() {
                return Err("材料无文件路径".to_string());
            }
            std::fs::read(path).map_err(|e| e.to_string())?
        }
    };
    let pkg = crate::pptx::Package::load(&bytes)?;
    let mut out = Vec::new();
    for (part, raw) in &pkg.parts {
        let wanted = if kind == "word" {
            part == "word/document.xml"
                || part.starts_with("word/header")
                || part.starts_with("word/footer")
                || part == "word/footnotes.xml"
                || part == "word/endnotes.xml"
        } else {
            part == "xl/sharedStrings.xml"
                || (part.starts_with("xl/worksheets/") && part.ends_with(".xml"))
        };
        if !wanted {
            continue;
        }
        let xml = String::from_utf8_lossy(raw);
        let mut text = xml_text(&xml);
        if kind == "excel" && part.starts_with("xl/worksheets/") {
            let values = xml_cell_values(&xml);
            if !values.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&values);
            }
        }
        if !text.trim().is_empty() {
            out.push((part.clone(), text));
        }
    }
    if out.is_empty() {
        return Err("Office 包内无可读文本部件".to_string());
    }
    Ok(out)
}

// ---------- 扫描面 ----------

struct ScanOutcome {
    pages: Vec<ParamPageImpact>,
    materials: Vec<ParamMaterialImpact>,
    scanned_pages: usize,
    scanned_materials: usize,
    body_unreadable: usize,
    office_unreadable: Vec<String>,
}

fn scan(
    store: &Store,
    value: &str,
    unit: &str,
    product_id: Option<&str>,
    require_unit: bool,
) -> SResult<ScanOutcome> {
    // 页面面：全部页实体（页不按产品分属）。
    let mut stmt = store
        .conn
        .prepare(
            "SELECT p.id, p.title, p.description, p.content_hash, \
                    COALESCE(c.notes_text, '') \
             FROM module_pages p \
             LEFT JOIN module_page_contents c ON c.page_id = p.id \
             ORDER BY p.updated_ms DESC, p.id",
        )
        .map_err(db_err)?;
    let page_rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    drop(stmt);

    let mut pages = Vec::new();
    let mut body_unreadable = 0usize;
    for (page_id, title, description, content_hash, notes) in &page_rows {
        let mut hits = Vec::new();
        hits.extend(find_param_hits(title, value, unit, "title", require_unit));
        hits.extend(find_param_hits(
            description,
            value,
            unit,
            "description",
            require_unit,
        ));
        hits.extend(find_param_hits(notes, value, unit, "notes", require_unit));
        if content_hash.trim().is_empty() {
            body_unreadable += 1;
        } else {
            match store
                .file_get(content_hash)
                .and_then(|bytes| crate::pptx::Package::load(&bytes))
                .and_then(|pkg| crate::pptx::slide_text_runs(&pkg, 0))
            {
                Ok(runs) => {
                    let body = runs.join(" ");
                    hits.extend(find_param_hits(&body, value, unit, "body", require_unit));
                }
                Err(_) => body_unreadable += 1,
            }
        }
        if hits.is_empty() {
            continue;
        }
        // 活引用归属（正式版优先，与搜索面同口径）；
        // 无活引用不丢页，归属留空明示。
        let anchor = store.conn.query_row(
            "SELECT m.name, v.kind, v.number, lc.language \
             FROM module_page_references r \
             JOIN module_page_groups g ON g.id = r.group_id \
             JOIN module_language_contents lc ON lc.id = g.language_content_id \
             JOIN module_versions v ON v.id = lc.version_id \
             JOIN modules m ON m.id = v.module_id \
             WHERE r.page_id = ?1 \
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c \
                               WHERE c.version_id = v.id) \
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t \
                               WHERE t.version_id = v.id) \
             ORDER BY (v.kind = 'formal') DESC, v.created_ms DESC, r.position ASC \
             LIMIT 1",
            params![page_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        );
        let (module_name, version_label, language) = match anchor {
            Ok((name, kind, number, lang)) => {
                let label = if kind == "formal" {
                    format!("v{}", number.unwrap_or_default())
                } else {
                    "草稿".to_string()
                };
                (name, label, lang)
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                (String::new(), String::new(), String::new())
            }
            Err(e) => return Err(db_err(e)),
        };
        pages.push(ParamPageImpact {
            page_id: page_id.clone(),
            page_title: title.clone(),
            module_name,
            version_label,
            language,
            hits,
        });
    }

    // 材料面：参数所属产品的材料；全局参数扫全部。
    let mut stmt = store
        .conn
        .prepare(
            "SELECT id, product_id, kind, title, path, body FROM product_materials \
             WHERE (?1 IS NULL OR product_id = ?1) \
             ORDER BY product_id, sort, created_ms, id",
        )
        .map_err(db_err)?;
    let material_rows = stmt
        .query_map(params![product_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    drop(stmt);

    let mut materials = Vec::new();
    let mut office_unreadable = Vec::new();
    for (material_id, mat_product_id, kind, title, path, body) in &material_rows {
        let material_kind = param_material_kind_of(kind, title, path);
        let mut by_locator: Vec<(String, Vec<ParamHit>)> = Vec::new();
        let title_hits = find_param_hits(title, value, unit, "title", require_unit);
        if !title_hits.is_empty() {
            by_locator.push(("材料标题".to_string(), title_hits));
        }
        let body_hits = find_param_hits(body, value, unit, "body", require_unit);
        if !body_hits.is_empty() {
            by_locator.push(("材料正文".to_string(), body_hits));
        }
        if material_kind == "word" || material_kind == "excel" {
            match office_texts(store, material_kind, title, path) {
                Ok(texts) => {
                    for (locator, text) in texts {
                        let hits =
                            find_param_hits(&text, value, unit, "office", require_unit);
                        if !hits.is_empty() {
                            by_locator.push((locator, hits));
                        }
                    }
                }
                Err(_) => office_unreadable.push(title.clone()),
            }
        }
        for (locator, hits) in by_locator {
            materials.push(ParamMaterialImpact {
                material_id: material_id.clone(),
                material_title: title.clone(),
                product_id: mat_product_id.clone(),
                material_kind: material_kind.to_string(),
                locator,
                hits,
                auto_modified: false,
                action: "manual_edit_original".to_string(),
            });
        }
    }

    Ok(ScanOutcome {
        pages,
        materials,
        scanned_pages: page_rows.len(),
        scanned_materials: material_rows.len(),
        body_unreadable,
        office_unreadable,
    })
}

impl Store {
    /// 参数变更影响报告：旧值（含单位）在哪里还留着。
    /// 只检测、只定位，绝不改页面、绝不改 Office 文件。
    pub fn param_change_impact(&self, change: &ParamChange) -> SResult<ParamImpactReport> {
        if change.old_value.trim().is_empty() {
            return Err("旧参数值不能为空".into());
        }
        let same_value = match (
            parse_number(&change.old_value),
            parse_number(&change.new_value),
        ) {
            (Some(a), Some(b)) => numbers_equal(a, b),
            _ => change.old_value.trim() == change.new_value.trim(),
        };
        let unchanged = same_value
            && change.old_unit.trim().eq_ignore_ascii_case(change.new_unit.trim());
        let registered_bindings = if change.param_id.trim().is_empty() {
            Vec::new()
        } else {
            self.list_param_bindings(&change.param_id)?
        };
        if unchanged {
            return Ok(ParamImpactReport {
                param_id: change.param_id.clone(),
                name: change.name.clone(),
                old_value: change.old_value.clone(),
                old_unit: change.old_unit.clone(),
                new_value: change.new_value.clone(),
                new_unit: change.new_unit.clone(),
                unchanged: true,
                registered_bindings,
                pages: Vec::new(),
                materials: Vec::new(),
                scanned_pages: 0,
                scanned_materials: 0,
                body_unreadable: 0,
                office_unreadable: Vec::new(),
                office_notice: PARAM_OFFICE_NOTICE.to_string(),
            });
        }
        let outcome = scan(
            self,
            &change.old_value,
            &change.old_unit,
            change.product_id.as_deref(),
            false,
        )?;
        Ok(ParamImpactReport {
            param_id: change.param_id.clone(),
            name: change.name.clone(),
            old_value: change.old_value.clone(),
            old_unit: change.old_unit.clone(),
            new_value: change.new_value.clone(),
            new_unit: change.new_unit.clone(),
            unchanged: false,
            registered_bindings,
            pages: outcome.pages,
            materials: outcome.materials,
            scanned_pages: outcome.scanned_pages,
            scanned_materials: outcome.scanned_materials,
            body_unreadable: outcome.body_unreadable,
            office_unreadable: outcome.office_unreadable,
            office_notice: PARAM_OFFICE_NOTICE.to_string(),
        })
    }

    /// 自动发现：按「值+单位」匹配建议绑定的候选。
    /// 只建议、不登记——人工确认后走兄线绑定登记面。
    pub fn suggest_param_bindings(
        &self,
        value: &str,
        unit: &str,
        product_id: Option<&str>,
    ) -> SResult<ParamBindingSuggestions> {
        if value.trim().is_empty() {
            return Err("参数值不能为空".into());
        }
        let outcome = scan(self, value, unit, product_id, true)?;
        let mut suggestions = Vec::new();
        for page in &outcome.pages {
            for hit in &page.hits {
                suggestions.push(ParamBindingSuggestion {
                    kind: "page".to_string(),
                    page_id: page.page_id.clone(),
                    page_title: page.page_title.clone(),
                    material_id: String::new(),
                    material_title: String::new(),
                    material_kind: String::new(),
                    anchor_text: hit.snippet.clone(),
                    locator: String::new(),
                    requires_manual_confirm: true,
                });
            }
        }
        for material in &outcome.materials {
            for hit in &material.hits {
                suggestions.push(ParamBindingSuggestion {
                    kind: "material".to_string(),
                    page_id: String::new(),
                    page_title: String::new(),
                    material_id: material.material_id.clone(),
                    material_title: material.material_title.clone(),
                    material_kind: material.material_kind.clone(),
                    anchor_text: hit.snippet.clone(),
                    locator: material.locator.clone(),
                    requires_manual_confirm: true,
                });
            }
        }
        Ok(ParamBindingSuggestions {
            value: value.to_string(),
            unit: unit.to_string(),
            suggestions,
            scanned_pages: outcome.scanned_pages,
            scanned_materials: outcome.scanned_materials,
            body_unreadable: outcome.body_unreadable,
            office_unreadable: outcome.office_unreadable,
            office_notice: PARAM_OFFICE_NOTICE.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, std::path::PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-param-impact-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    #[test]
    fn numeric_match_variants_and_boundaries() {
        // 写法变体都命中强档。
        for text in [
            "容量 215 kWh",
            "容量215kWh",
            "容量 215.0 kWh",
            "容量 215.00 KWH",
            "容量 ２１５ kWh",
            "215kWh容量",
        ] {
            let hits = find_param_hits(text, "215", "kWh", "body", true);
            assert_eq!(hits.len(), 1, "{text}");
            assert_eq!(hits[0].tier, "value_unit");
        }
        // 千分位。
        assert_eq!(
            find_param_hits("功率 1,000 kW", "1000", "kW", "body", true).len(),
            1
        );
        // 更长数字的一部分不命中。
        for text in ["2150 kWh", "1215 kWh", "215.5 kWh", "A215 kWh"] {
            assert!(
                find_param_hits(text, "215", "kWh", "body", false).is_empty(),
                "{text}"
            );
        }
        // 单位不相邻：影响报告收弱档，自动发现不收。
        let weak = find_param_hits("容量 215，单位 kWh", "215", "kWh", "body", false);
        assert_eq!(weak.len(), 1);
        assert_eq!(weak[0].tier, "value_only");
        assert!(find_param_hits("容量 215，单位 kWh", "215", "kWh", "body", true).is_empty());
        // 单位后跟字母不算单位命中（V 不命中 VA），降弱档。
        let va = find_param_hits("视在功率 400 VA", "400", "V", "body", false);
        assert_eq!(va.len(), 1);
        assert_eq!(va[0].tier, "value_only");
        // 无单位参数：值命中即强档。
        let bare = find_param_hits("防护 IP65 等级", "IP65", "", "body", true);
        assert_eq!(bare.len(), 1);
        assert_eq!(bare[0].tier, "value_unit");
        // 非数值边界：XIP65Y 不命中，汉字紧贴命中。
        assert!(find_param_hits("XIP65Y", "IP65", "", "body", false).is_empty());
        assert_eq!(
            find_param_hits("防护IP65等级", "IP65", "", "body", true).len(),
            1
        );
    }

    #[test]
    fn impact_report_pages_materials_and_office_readonly() {
        let (store, root) = store();
        let product = store
            .create_product("储能柜", "", "personal", "owner", None)
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO module_pages(id, title, description) VALUES \
                 ('page-1', '规格页 215 kWh', ''), \
                 ('page-2', '外观页', '新容量 232 kWh')",
                [],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO module_page_contents(page_id, notes_text) \
                 VALUES('page-2', '讲稿仍写 215 kWh 待改')",
                [],
            )
            .unwrap();

        // Word 材料：docx 包内 document.xml 含旧值。
        let mut docx = crate::pptx::Package {
            parts: Default::default(),
        };
        docx.parts.insert(
            "word/document.xml".to_string(),
            "<w:document xmlns:w=\"urn:x\"><w:body><w:p><w:r><w:t>额定容量 215</w:t></w:r><w:r><w:t>kWh</w:t></w:r></w:p></w:body></w:document>"
                .as_bytes()
                .to_vec(),
        );
        let docx_hash = store.file_put(&docx.to_bytes().unwrap()).unwrap();
        store
            .add_product_material(
                &product.id,
                "word",
                "规格书.docx",
                "",
                "",
                &crate::store_misc::product_material_blob_path(&docx_hash, "规格书.docx"),
                "",
            )
            .unwrap();
        // Excel 材料：数值单元格 215 + sharedStrings 单位。
        let mut xlsx = crate::pptx::Package {
            parts: Default::default(),
        };
        xlsx.parts.insert(
            "xl/worksheets/sheet1.xml".to_string(),
            "<worksheet><sheetData><row><c><v>215</v></c></row></sheetData></worksheet>"
                .as_bytes()
                .to_vec(),
        );
        xlsx.parts.insert(
            "xl/sharedStrings.xml".to_string(),
            "<sst><si><t>容量 215 kWh</t></si></sst>".as_bytes().to_vec(),
        );
        let xlsx_hash = store.file_put(&xlsx.to_bytes().unwrap()).unwrap();
        store
            .add_product_material(
                &product.id,
                "file",
                "报价表.xlsx",
                "",
                "",
                &crate::store_misc::product_material_blob_path(&xlsx_hash, "报价表.xlsx"),
                "",
            )
            .unwrap();
        // 旧格式材料：字节已上传成 blob（文件材料统一
        // blob 形），.doc 旧格式不解析、必须列入 unreadable。
        let doc_hash = store.file_put(b"legacy-doc-bytes").unwrap();
        store
            .add_product_material(
                &product.id,
                "word",
                "旧规格.doc",
                "",
                "",
                &crate::store_misc::product_material_blob_path(
                    &doc_hash,
                    "旧规格.doc",
                ),
                "",
            )
            .unwrap();

        let change = ParamChange {
            param_id: "prm-1".to_string(),
            name: "容量".to_string(),
            old_value: "215".to_string(),
            old_unit: "kWh".to_string(),
            new_value: "232".to_string(),
            new_unit: "kWh".to_string(),
            product_id: Some(product.id.clone()),
        };
        let report = store.param_change_impact(&change).unwrap();
        assert!(!report.unchanged);
        assert_eq!(report.scanned_pages, 2);
        assert_eq!(report.scanned_materials, 3);
        // 两页都含旧值（标题一处、讲稿一处），新值不算。
        assert_eq!(report.pages.len(), 2);
        assert!(report.pages.iter().all(|p| p
            .hits
            .iter()
            .all(|h| h.tier == "value_unit")));
        // Word 一处定位、Excel 两处定位（sheet 数值弱档
        // + sharedStrings 强档）。
        let word: Vec<_> = report
            .materials
            .iter()
            .filter(|m| m.material_kind == "word")
            .collect();
        assert_eq!(word.len(), 1);
        assert_eq!(word[0].locator, "word/document.xml");
        assert!(!word[0].auto_modified);
        assert_eq!(word[0].action, "manual_edit_original");
        let excel: Vec<_> = report
            .materials
            .iter()
            .filter(|m| m.material_kind == "excel")
            .collect();
        assert_eq!(excel.len(), 2);
        assert_eq!(report.office_unreadable, vec!["旧规格.doc".to_string()]);
        assert!(report.office_notice.contains("不会自动改写"));

        // 未变更（215 -> 215.0 同单位）：不扫描、无清单。
        let same = ParamChange {
            new_value: "215.0".to_string(),
            ..change.clone()
        };
        let report = store.param_change_impact(&same).unwrap();
        assert!(report.unchanged);
        assert!(report.pages.is_empty() && report.materials.is_empty());
        assert_eq!(report.scanned_pages, 0);

        // 自动发现：只建议值+单位强档，恒需人工确认，
        // 且不登记任何绑定（本模块无写面）。
        let found = store
            .suggest_param_bindings("215", "kWh", Some(&product.id))
            .unwrap();
        assert!(found
            .suggestions
            .iter()
            .all(|s| s.requires_manual_confirm));
        assert!(found.suggestions.iter().any(|s| s.kind == "page"));
        assert!(found
            .suggestions
            .iter()
            .any(|s| s.kind == "material" && s.material_kind == "word"));
        // Excel 数值单元格只有值无单位相邻，不建议绑定。
        assert!(!found
            .suggestions
            .iter()
            .any(|s| s.locator == "xl/worksheets/sheet1.xml"));

        // 接真表：已登记绑定进影响报告（即使扫描面另有
        // 检出，登记位置不丢）。
        let param = store
            .create_param("容量", "232", "kWh", Some(&product.id), "代广富")
            .unwrap();
        store
            .create_param_page_binding(&param.id, "page-1", "规格页 215 kWh", "", "代广富")
            .unwrap();
        let real_change = ParamChange {
            param_id: param.id.clone(),
            ..change.clone()
        };
        let report = store.param_change_impact(&real_change).unwrap();
        assert_eq!(report.registered_bindings.len(), 1);
        assert_eq!(report.registered_bindings[0].page_id, "page-1");

        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
