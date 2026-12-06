//! 页槽文本与语言名小助手（中性安家，六阶段 R0）：页标题/描述/
//! 页 id/讲稿的按槽读取、描述截断、语言显示名、语言名→代码
//! 归一（客户端表）与语言优先级解析。原住 content_detail/
//! versions.rs 的尾段，与 detail 载荷的版本行适配层无关，
//! 被墙面/光面/演示等多面共用，故抽出。函数本体逐字不变。

use super::*;

pub(crate) fn page_title(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| format!("第 {} 页", slot + 1))
}

/// The page's one-line content summary (the prototype's `d`,
/// carried on the version's page rows since the R3 data line).
/// Empty for pages imported before the field existed — callers
/// present that as the prototype's empty state, never a
/// stand-in text.
pub(crate) fn page_desc(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "desc"))
        .unwrap_or_default()
}

/// The page entity id at a slot of a version row — the
/// pending-cut ghost-wash query is entity-keyed (watchfix
/// 2026-12-02): slots move on reorder, entity ids do not.
/// Empty when the slot has no page row.
pub(crate) fn page_id_at(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "id"))
        .unwrap_or_default()
}

/// Cap a desc for a single-line painted slot (bind candidate,
/// #406 badge): the data keeps the full line; only the painted
/// copy is cut, with an ellipsis marking the cut.
pub(crate) fn desc_line(desc: &str, max_chars: usize) -> String {
    if desc.chars().count() <= max_chars {
        return desc.to_string();
    }
    let cut: String = desc.chars().take(max_chars).collect();
    format!("{}…", cut.trim_end())
}

/// The light view's bind head names the target language
/// (prototype .lb-bind-head: 英语）, not its code.
/// i18n wiring boundary: only the preset system names
/// below are UI text and go through `tr`; the fallback arm
/// renders an unrecognized code (custom language names are
/// their own code) as data, exactly as before.
pub(crate) fn lang_display_name(code: &str) -> String {
    match code {
        "en" => tr("英语").to_string(),
        "zh" => tr("中文").to_string(),
        "ja" => tr("日语").to_string(),
        "bi" => tr("双语").to_string(),
        other => other.to_uppercase(),
    }
}

/// The rendition code a content-language NAME addresses
/// (language module D2, user ruling 2026-12-01): the preset
/// names carry real codes, any custom name is its own code —
/// the same table the server's `lang_code_of`
/// (qimu-server routes_ai.rs) and the local dispatcher's
/// languages route use, kept in step by hand. The settings
/// list stores names; codes are always derived, never stored.
/// Language priority resolution (user ruling 2026-12-02):
/// given the global language list's codes IN LIST ORDER and
/// the languages one block / page owns (raw stored strings,
/// normalized here), the first listed language the owner
/// actually has — list position 1 is the primary language,
/// and display selection everywhere walks the list from the
/// top. None when the owner holds none of the listed
/// languages: callers then keep their standing default (the
/// lead rendition / the page's own language).
pub(crate) fn resolve_priority_lang(order_codes: &[String], owned: &[String]) -> Option<String> {
    let owned_codes: Vec<String> = owned.iter().map(|l| lang_code_of(l)).collect();
    order_codes
        .iter()
        .find(|code| owned_codes.iter().any(|o| o == *code))
        .cloned()
}

pub(crate) fn lang_code_of(name: &str) -> String {
    match name.trim() {
        "中文" | "简体中文" => "zh".to_string(),
        "英语" | "英文" => "en".to_string(),
        "日语" | "日文" => "ja".to_string(),
        "法语" => "fr".to_string(),
        "德语" => "de".to_string(),
        "韩语" => "ko".to_string(),
        "西班牙语" => "es".to_string(),
        "葡萄牙语" => "pt".to_string(),
        "俄语" => "ru".to_string(),
        "阿拉伯语" => "ar".to_string(),
        "越南语" => "vi".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn page_note(version: &Value, slot: usize) -> String {
    version
        .get("scripts")
        .and_then(Value::as_array)
        .and_then(|scripts| scripts.get(slot))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

