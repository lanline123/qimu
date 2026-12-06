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

/// The site-wide language display name (user ruling
/// 2026-12-07 01:16): a language wears its NAME, never
/// its code, and the name is localized by the UI
/// language — the Chinese UI reads 中文 / 英语 / 法语…,
/// the English UI reads Chinese / English / French….
/// This is the ONE helper every face calls for a painted
/// language (the card tag rows, the #105 light view, the
/// language menus); storage, resolution and the fallback
/// chain keep carrying the code — only the painted name
/// changes. The stored value is first derived to its
/// code (`lang_code_of`: a stored NAME derives to its
/// code, a regional tag reduces to its primary subtag),
/// then the name table answers in the UI language. A
/// code the table does not know falls back to the
/// stored string itself: a custom language's name IS
/// its own code, so it renders as its own name, and
/// only a bare unknown code renders as the code itself.
pub(crate) fn lang_display_name(code: &str) -> String {
    let raw = code.trim();
    let derived = lang_code_of(raw);
    let lowered = derived.to_ascii_lowercase();
    let primary = lowered
        .split(|c| c == '-' || c == '_')
        .next()
        .unwrap_or_default();
    // (中文名, English name) for each language code.
    let names: Option<(&str, &str)> = match primary {
        "zh" => Some(("中文", "Chinese")),
        "en" => Some(("英语", "English")),
        "ja" => Some(("日语", "Japanese")),
        "fr" => Some(("法语", "French")),
        "de" => Some(("德语", "German")),
        "ko" => Some(("韩语", "Korean")),
        "es" => Some(("西班牙语", "Spanish")),
        "pt" => Some(("葡萄牙语", "Portuguese")),
        "ru" => Some(("俄语", "Russian")),
        "ar" => Some(("阿拉伯语", "Arabic")),
        "vi" => Some(("越南语", "Vietnamese")),
        "it" => Some(("意大利语", "Italian")),
        "th" => Some(("泰语", "Thai")),
        "id" => Some(("印度尼西亚语", "Indonesian")),
        "ms" => Some(("马来语", "Malay")),
        "nl" => Some(("荷兰语", "Dutch")),
        "pl" => Some(("波兰语", "Polish")),
        "tr" => Some(("土耳其语", "Turkish")),
        "hi" => Some(("印地语", "Hindi")),
        "uk" => Some(("乌克兰语", "Ukrainian")),
        "sv" => Some(("瑞典语", "Swedish")),
        "da" => Some(("丹麦语", "Danish")),
        "fi" => Some(("芬兰语", "Finnish")),
        "no" | "nb" => Some(("挪威语", "Norwegian")),
        "el" => Some(("希腊语", "Greek")),
        "cs" => Some(("捷克语", "Czech")),
        "hu" => Some(("匈牙利语", "Hungarian")),
        "ro" => Some(("罗马尼亚语", "Romanian")),
        "fa" => Some(("波斯语", "Persian")),
        "he" => Some(("希伯来语", "Hebrew")),
        "ur" => Some(("乌尔都语", "Urdu")),
        "bn" => Some(("孟加拉语", "Bengali")),
        "ta" => Some(("泰米尔语", "Tamil")),
        "te" => Some(("泰卢固语", "Telugu")),
        "sw" => Some(("斯瓦希里语", "Swahili")),
        "tl" => Some(("菲律宾语", "Filipino")),
        "lo" => Some(("老挝语", "Lao")),
        "km" => Some(("高棉语", "Khmer")),
        "my" => Some(("缅甸语", "Burmese")),
        "yue" => Some(("粤语", "Cantonese")),
        "mn" => Some(("蒙古语", "Mongolian")),
        "bo" => Some(("藏语", "Tibetan")),
        "ug" => Some(("维吾尔语", "Uyghur")),
        "kk" => Some(("哈萨克语", "Kazakh")),
        "bi" => Some(("双语", "Bilingual")),
        _ => None,
    };
    match names {
        Some((zh_name, en_name)) => {
            if ENGLISH_UI.get() {
                en_name.to_string()
            } else {
                zh_name.to_string()
            }
        }
        None => raw.to_string(),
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

