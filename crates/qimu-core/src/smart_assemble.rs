//! AI 快速组装 (B/C 批 C 线, 我方新增 2026-12-19).
//!
//! 组装口径: AI 只从候选模块里选、只编排顺序, 永不编造页面;
//! 每个选中模块带可见理由; 生成的是普通本地索引 (条目保持最新),
//! 生成后人工照常可改。无 AI 渠道 / 未登录 / AI 调用失败时降级
//! 关键词检索组装, 并在计划里明示降级原因。未登录零服务器访问
//! 不变: 候选只读本地库, AI 调用只发生在用户显式点击且已登录
//! 且渠道已配置时 (调用方传 `allow_ai`)。

use crate::module_model::{commit_index_entries, create_index, ModuleIndexEntry};
use crate::store::{SResult, Store};
use crate::translate::AiSettings;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VisitBrief {
    pub customer: String,
    pub industry: String,
    pub focus: String,
    /// 拜访时长 (分钟); 0 = 未填, 按 30 分钟估页数预算。
    pub minutes: u32,
    /// 期望语言; 空 = 不限, 取模块已有语言。
    pub language: String,
}

impl VisitBrief {
    /// 页数预算: 按约 2 分钟一页估, 夹在 3..=40 页。
    pub fn page_budget(&self) -> usize {
        let m = if self.minutes == 0 { 30 } else { self.minutes };
        ((m / 2) as usize).clamp(3, 40)
    }
    fn query_text(&self) -> String {
        format!("{} {} {}", self.customer, self.industry, self.focus)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembleCandidate {
    pub module_id: String,
    pub module_name: String,
    pub description: String,
    /// 锚点版本: 该模块一个活动正式版 (条目保持最新, 解析走既有链)。
    pub version_id: String,
    pub language: String,
    pub page_count: usize,
    /// 页标题拼接, 检索面。
    pub titles: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssemblePick {
    pub module_id: String,
    pub module_name: String,
    pub version_id: String,
    pub language: String,
    pub page_count: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssemblePlan {
    pub picks: Vec<AssemblePick>,
    pub total_pages: usize,
    /// true = 关键词降级组装 (非 AI 选中)。
    pub degraded: bool,
    /// 降级 / 说明文案, 界面必须明示。
    pub notice: String,
}

/// 候选 = 本地库里有活动正式版、该版有语言组且组内有页的模块。
/// 已进回收站的模块/版本、被合并消耗的版本一律不进候选。
/// (组织内容库候选是后续切片: 本切片只读本地库, 不发服务器请求。)
pub fn collect_candidates(store: &Store, language: &str) -> SResult<Vec<AssembleCandidate>> {
    let lang = language.trim().to_ascii_lowercase();
    let mut stmt = store
        .conn
        .prepare(
            "SELECT m.id, m.name, m.description, v.id, lc.language, v.created_ms, \
                    COUNT(r.id), COALESCE(GROUP_CONCAT(p.title, ' '), '') \
             FROM modules m \
             JOIN module_versions v ON v.module_id = m.id AND v.kind = 'formal' \
             JOIN module_language_contents lc ON lc.version_id = v.id \
             JOIN module_page_groups g ON g.language_content_id = lc.id \
             JOIN module_page_references r ON r.group_id = g.id \
             JOIN module_pages p ON p.id = r.page_id \
             WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id = m.id) \
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id = v.id) \
               AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id = v.id) \
             GROUP BY m.id, v.id, lc.language \
             ORDER BY m.name, v.created_ms DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    // 每模块一行: 期望语言优先, 其次最新正式版。
    let mut out: Vec<AssembleCandidate> = Vec::new();
    for (mid, name, desc, vid, language, _created, pages, titles) in rows {
        let cand = AssembleCandidate {
            module_id: mid,
            module_name: name,
            description: desc,
            version_id: vid,
            language,
            page_count: pages.max(0) as usize,
            titles,
        };
        match out.iter_mut().find(|c| c.module_id == cand.module_id) {
            None => out.push(cand),
            Some(existing) => {
                if !lang.is_empty() && existing.language != lang && cand.language == lang {
                    *existing = cand;
                }
            }
        }
    }
    Ok(out)
}

/// 检索词: ASCII 词 + CJK 二元组 (无分词库时的确定性近似)。
fn query_terms(text: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut ascii = String::new();
    let mut cjk: Vec<char> = Vec::new();
    let flush_ascii = |ascii: &mut String, terms: &mut Vec<String>| {
        if ascii.len() >= 2 {
            terms.push(ascii.to_ascii_lowercase());
        }
        ascii.clear();
    };
    let flush_cjk = |cjk: &mut Vec<char>, terms: &mut Vec<String>| {
        if cjk.len() == 1 {
            terms.push(cjk[0].to_string());
        }
        for w in cjk.windows(2) {
            terms.push(w.iter().collect());
        }
        cjk.clear();
    };
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk, &mut terms);
            ascii.push(ch);
        } else if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            flush_ascii(&mut ascii, &mut terms);
            cjk.push(ch);
        } else {
            flush_ascii(&mut ascii, &mut terms);
            flush_cjk(&mut cjk, &mut terms);
        }
    }
    flush_ascii(&mut ascii, &mut terms);
    flush_cjk(&mut cjk, &mut terms);
    terms.sort();
    terms.dedup();
    terms
}

fn score_candidate(c: &AssembleCandidate, terms: &[String]) -> (i64, Vec<String>) {
    let name = c.module_name.to_ascii_lowercase();
    let desc = c.description.to_ascii_lowercase();
    let titles = c.titles.to_ascii_lowercase();
    let mut score = 0i64;
    let mut hits = Vec::new();
    for t in terms {
        let mut hit = false;
        if name.contains(t.as_str()) {
            score += 5;
            hit = true;
        }
        if desc.contains(t.as_str()) {
            score += 3;
            hit = true;
        }
        if titles.contains(t.as_str()) {
            score += 2;
            hit = true;
        }
        if hit {
            hits.push(t.clone());
        }
    }
    (score, hits)
}

fn budget_picks(
    mut scored: Vec<(i64, String, AssembleCandidate)>,
    budget: usize,
) -> Vec<AssemblePick> {
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.module_name.cmp(&b.2.module_name)));
    let mut picks = Vec::new();
    let mut total = 0usize;
    for (_score, reason, c) in scored {
        if !picks.is_empty() && total + c.page_count > budget {
            continue;
        }
        total += c.page_count;
        picks.push(AssemblePick {
            module_id: c.module_id,
            module_name: c.module_name,
            version_id: c.version_id,
            language: c.language,
            page_count: c.page_count,
            reason,
        });
        if total >= budget {
            break;
        }
    }
    picks
}

/// 关键词降级组装: 确定性检索, 理由 = 命中的词。
pub fn keyword_plan(
    candidates: &[AssembleCandidate],
    brief: &VisitBrief,
    notice: &str,
) -> AssemblePlan {
    let terms = query_terms(&brief.query_text());
    let scored: Vec<(i64, String, AssembleCandidate)> = candidates
        .iter()
        .filter_map(|c| {
            let (score, hits) = score_candidate(c, &terms);
            if score <= 0 {
                None
            } else {
                Some((
                    score,
                    format!("关键词命中「{}」", hits.join("、")),
                    c.clone(),
                ))
            }
        })
        .collect();
    let picks = budget_picks(scored, brief.page_budget());
    let total_pages = picks.iter().map(|p| p.page_count).sum();
    AssemblePlan {
        picks,
        total_pages,
        degraded: true,
        notice: notice.to_string(),
    }
}

/// AI 提示词: 只给候选清单, 要求只回候选 id 的 JSON 数组。
pub fn ai_prompt(candidates: &[AssembleCandidate], brief: &VisitBrief) -> (String, String) {
    let system = "你是演示组装助手。只能从给定的候选模块中挑选并编排顺序, \
                  绝不编造模块或页面。只输出 JSON 数组, 每项 {\"module_id\":\"...\",\"reason\":\"选中理由\"}, \
                  按演示顺序排列, 不要输出其他文字。"
        .to_string();
    let list: Vec<serde_json::Value> = candidates
        .iter()
        .map(|c| {
            serde_json::json!({
                "module_id": c.module_id,
                "name": c.module_name,
                "description": c.description,
                "page_count": c.page_count,
                "titles": c.titles.chars().take(300).collect::<String>(),
            })
        })
        .collect();
    let user = format!(
        "拜访需求: 客户={} 行业={} 重点={} 时长={}分钟 页数预算约{}页。\n候选模块: {}",
        brief.customer,
        brief.industry,
        brief.focus,
        brief.minutes,
        brief.page_budget(),
        serde_json::Value::Array(list)
    );
    (system, user)
}

/// 解析 AI 回复: 只认候选 id, 编造/重复的 id 一律丢弃。
pub fn parse_ai_plan(
    text: &str,
    candidates: &[AssembleCandidate],
    brief: &VisitBrief,
) -> Result<AssemblePlan, String> {
    let start = text.find('[').ok_or("AI 回复里没有 JSON 数组")?;
    let end = text.rfind(']').ok_or("AI 回复里没有 JSON 数组")?;
    if end < start {
        return Err("AI 回复里没有 JSON 数组".into());
    }
    let value: serde_json::Value =
        serde_json::from_str(&text[start..=end]).map_err(|e| format!("AI 回复解析失败: {e}"))?;
    let arr = value.as_array().ok_or("AI 回复不是数组")?;
    let mut picks: Vec<AssemblePick> = Vec::new();
    let mut total = 0usize;
    for item in arr {
        let Some(mid) = item.get("module_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if picks.iter().any(|p| p.module_id == mid) {
            continue;
        }
        // 编造的 id 不在候选里 -> 丢弃, 永不落地。
        let Some(c) = candidates.iter().find(|c| c.module_id == mid) else {
            continue;
        };
        if !picks.is_empty() && total + c.page_count > brief.page_budget() {
            continue;
        }
        total += c.page_count;
        let reason = item
            .get("reason")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "AI 选中".to_string());
        picks.push(AssemblePick {
            module_id: c.module_id.clone(),
            module_name: c.module_name.clone(),
            version_id: c.version_id.clone(),
            language: c.language.clone(),
            page_count: c.page_count,
            reason,
        });
    }
    if picks.is_empty() {
        return Err("AI 没有选中任何候选模块".into());
    }
    Ok(AssemblePlan {
        total_pages: total,
        picks,
        degraded: false,
        notice: "AI 从候选模块中选中编排, 未编造页面; 生成后可人工调整。".into(),
    })
}

/// 组装入口: `allow_ai` 为真且渠道已配置才调 AI (显式动作);
/// 其余一律关键词降级并明示原因。AI 失败也降级, 不静默。
pub fn assemble_plan(
    settings: &AiSettings,
    candidates: &[AssembleCandidate],
    brief: &VisitBrief,
    allow_ai: bool,
) -> AssemblePlan {
    if candidates.is_empty() {
        return AssemblePlan {
            picks: Vec::new(),
            total_pages: 0,
            degraded: true,
            notice: "本地库里还没有可组装的模块 (需要有正式版且含页面的模块)。".into(),
        };
    }
    if !allow_ai {
        return keyword_plan(
            candidates,
            brief,
            "未登录或未启用 AI: 已降级为关键词检索组装。",
        );
    }
    if !settings.configured() {
        return keyword_plan(
            candidates,
            brief,
            "未配置 AI 渠道: 已降级为关键词检索组装 (在设置里配置 AI 渠道后可用 AI 组装)。",
        );
    }
    let (system, user) = ai_prompt(candidates, brief);
    let provider = crate::translate::OpenAiCompat::new(
        settings.endpoint.clone(),
        settings.api_key.clone(),
        settings.model.clone(),
    );
    match provider
        .chat_complete(&system, &user)
        .and_then(|text| parse_ai_plan(&text, candidates, brief))
    {
        Ok(plan) => plan,
        Err(e) => keyword_plan(
            candidates,
            brief,
            &format!("AI 组装失败 ({e}): 已降级为关键词检索组装。"),
        ),
    }
}

/// 把计划落地为普通本地索引草稿: 条目保持最新, 理由写进条目
/// 载荷备查; 之后的人工编辑走既有索引面, 无特殊状态。
pub fn create_index_from_plan(
    store: &mut Store,
    name: &str,
    plan: &AssemblePlan,
) -> SResult<String> {
    if plan.picks.is_empty() {
        return Err("计划为空, 没有可生成的模块".into());
    }
    let name = if name.trim().is_empty() {
        "AI 组装演示"
    } else {
        name.trim()
    };
    let index_id = create_index(&mut store.conn, name).map_err(|e| e.to_string())?;
    let entries: Vec<ModuleIndexEntry> = plan
        .picks
        .iter()
        .map(|p| ModuleIndexEntry {
            version_id: p.version_id.clone(),
            language: p.language.clone(),
            policy_json: "{\"mode\":\"latest\"}".into(),
            entry_json: serde_json::json!({
                "smart_reason": p.reason,
                "smart_degraded": plan.degraded,
            })
            .to_string(),
        })
        .collect();
    commit_index_entries(
        &mut store.conn,
        &index_id,
        "main",
        "smart-assemble",
        "AI 快速组装生成 (可人工调整)",
        &entries,
    )
    .map_err(|e| e.to_string())?;
    Ok(index_id)
}
