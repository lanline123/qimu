//! 错误提示与日志的共享收敛座（质量组 Q8 线，2026-12-19）。
//!
//! 高频失败路径（导入 / 导出组装 / 保存 / 分享 / 组织提交审核 /
//! 登录连接 / 产品材料 / 翻译 / 文件读写 / 迁移）的失败文案
//! 此前大多以 `format!("…失败：{e}")` 把原始错误直接拼进
//! toast：io / zip / serde / ureq 的英文技术原文、OS 错误码、
//! 甚至服务器返回的 HTML 就这样上了用户屏幕，且没有下一步。
//! 逐面改文案会与并行线大面积冲突，也必然漏面；本座收在
//! 两个全站唯一通道上：
//!
//! - 显示：`App::say` 与 toast 落座（`msg` 直赋的 500 余处
//!   同样经 toast 显示）先过 [`humanize_error_text`]——已经
//!   是中文业务文案的原样保留，只把可识别的技术原文换成
//!   「发生了什么 + 下一步怎么办」的中文。
//! - 日志：`startup_log` / `paste_log` / perf 日志落盘前过
//!   [`redact_sensitive`]，密码 / token / 密钥形态的值一律
//!   抹除；被 humanize 换掉的原文（脱敏后）仍进日志定位，
//!   屏幕与日志各取所需。
//!
//! 本模块是纯函数、无状态，测试随 module-model CI 跑。
//! 替换句经 tr() 过词条表（Q8 审计修复：此前替换句恒为
//! 中文，英文界面下错误提示反而变中文）；中文前缀同样
//! 先查词条表，查不到保留原文。

use crate::tr;

/// 抹除文本中敏感值形态：`Bearer <token>`、键值对形式的
/// password / token / api_key / secret / authorization、
/// URL 查询串里的同名参数、以及 `sk-` 形态的 API 密钥。
/// 只抹值、保留键名，日志仍可定位「哪一类凭据出现过」。
pub(crate) fn redact_sensitive(text: &str) -> String {
    // 键值对先行：它能把 `Authorization: Bearer <token>`
    // 整段抹掉；落单的 Bearer 再由 redact_bearer 收尾。
    let mut out = redact_key_values(text);
    out = redact_bearer(&out);
    out = redact_sk_keys(&out);
    out = redact_url_userinfo(&out);
    out = redact_jwt(&out);
    out
}

fn is_secret_value_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '=' | '%')
}

/// `Bearer xxx` → `Bearer ***`（大小写不敏感）。
fn redact_bearer(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut rest_lower = lower.as_str();
    while let Some(pos) = rest_lower.find("bearer ") {
        let after = pos + "bearer ".len();
        let value_len: usize = rest[after..]
            .chars()
            .take_while(|c| is_secret_value_char(*c))
            .map(|c| c.len_utf8())
            .sum();
        if value_len == 0 {
            break;
        }
        out.push_str(&rest[..after]);
        out.push_str("***");
        rest = &rest[after + value_len..];
        rest_lower = &rest_lower[after + value_len..];
    }
    out.push_str(rest);
    out
}

const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "token",
    "access_token",
    "refresh_token",
    "api_key",
    "apikey",
    "api-key",
    "secret",
    "authorization",
    "auth_token",
    "session_token",
    // 中文键名（Q8 审计修复：分享密码/登录密码的中文
    // 键值形态此前整段进日志）。
    "密码",
    "口令",
    "密钥",
];

/// `password=xxx` / `"token": "xxx"` / `token: xxx` 形态：
/// 键名后跟可选引号与 `=`/`:` 分隔符时，抹掉其后的值
/// （引号包裹的值抹到闭引号，裸值抹到空白或分隔符）。
fn redact_key_values(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        let mut matched: Option<usize> = None;
        for key in SECRET_KEYS {
            if lower[i..].starts_with(key) {
                // 键名前必须是词边界，避免误伤普通单词。
                let before_ok = i == 0
                    || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_';
                if before_ok {
                    matched = Some(key.len());
                    break;
                }
            }
        }
        let Some(key_len) = matched else {
            let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            out.push_str(&text[i..i + ch_len]);
            i += ch_len;
            continue;
        };
        // 键名之后：可选引号、空白，再须是 = 或 : 分隔符。
        let mut j = i + key_len;
        while j < text.len() && matches!(bytes[j], b'"' | b'\'' | b' ' | b'\t') {
            j += 1;
        }
        // 分隔符 = / : / 全角：三形。
        let sep_len = if j < text.len() && matches!(bytes[j], b'=' | b':') {
            1
        } else if text[j..].starts_with('：') {
            '：'.len_utf8()
        } else {
            0
        };
        if sep_len == 0 {
            // 不是键值对（如文案里提到 token 一词），原样保留。
            out.push_str(&text[i..i + key_len]);
            i += key_len;
            continue;
        }
        j += sep_len;
        while j < text.len() && matches!(bytes[j], b' ' | b'\t') {
            j += 1;
        }
        out.push_str(&text[i..j]);
        if j < text.len() && matches!(bytes[j], b'"' | b'\'') {
            let quote = bytes[j];
            out.push(quote as char);
            j += 1;
            let start = j;
            while j < text.len() && bytes[j] != quote {
                j += 1;
            }
            if j > start {
                out.push_str("***");
            }
            if j < text.len() {
                out.push(quote as char);
                j += 1;
            }
        } else {
            let start = j;
            while j < text.len() {
                let c = text[j..].chars().next().unwrap_or(' ');
                if is_secret_value_char(c) {
                    j += c.len_utf8();
                } else {
                    break;
                }
            }
            // `Authorization: Bearer <token>`：Bearer 只是
            // 方案名，真正的凭据在它后面，一并抹掉。
            if text[start..j].eq_ignore_ascii_case("bearer") {
                let mut k = j;
                while k < text.len() && matches!(bytes[k], b' ' | b'\t') {
                    k += 1;
                }
                let value_start = k;
                while k < text.len() {
                    let c = text[k..].chars().next().unwrap_or(' ');
                    if is_secret_value_char(c) {
                        k += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if k > value_start {
                    j = k;
                }
            }
            if j > start {
                out.push_str("***");
            }
        }
        i = j;
    }
    out
}

/// `sk-` 开头的长密钥串（OpenAI 形态）整体抹除。
fn redact_sk_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("sk-") {
        let after = pos + 3;
        let value_len: usize = rest[after..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .map(|c| c.len_utf8())
            .sum();
        if value_len < 16 {
            out.push_str(&rest[..after]);
            rest = &rest[after..];
            continue;
        }
        out.push_str(&rest[..pos]);
        out.push_str("sk-***");
        rest = &rest[after + value_len..];
    }
    out.push_str(rest);
    out
}

/// URL userinfo 里的密码：`scheme://user:pass@host` →
/// `scheme://user:***@host`（Q8 审计修复）。
fn redact_url_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("://") {
        let after = pos + 3;
        let authority_end = rest[after..]
            .find(['/', '?', '#', ' ', '\t', '\n', '"', '\''])
            .map(|n| after + n)
            .unwrap_or(rest.len());
        let authority = &rest[after..authority_end];
        if let Some(at) = authority.rfind('@') {
            if let Some(colon) = authority[..at].find(':') {
                out.push_str(&rest[..after + colon + 1]);
                out.push_str("***");
                rest = &rest[after + at..];
                continue;
            }
        }
        out.push_str(&rest[..after]);
        rest = &rest[after..];
    }
    out.push_str(rest);
    out
}

/// JWT 三段式（eyJ…​.…​.…）整体抹除（Q8 审计修复：
/// 会话 token 以裸 JWT 形态出现时此前不脱敏）。
fn redact_jwt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("eyJ") {
        let tail = &rest[pos..];
        let seg = |s: &str| {
            s.chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
                })
                .map(|c| c.len_utf8())
                .sum::<usize>()
        };
        let a = seg(tail);
        let mut total = 0usize;
        if a >= 10 && tail[a..].starts_with('.') {
            let b = seg(&tail[a + 1..]);
            if b >= 10 && tail[a + 1 + b..].starts_with('.') {
                let c = seg(&tail[a + 1 + b + 1..]);
                if c >= 10 {
                    total = a + 1 + b + 1 + c;
                }
            }
        }
        if total == 0 {
            out.push_str(&rest[..pos + 3]);
            rest = &rest[pos + 3..];
            continue;
        }
        out.push_str(&rest[..pos]);
        out.push_str("***");
        rest = &rest[pos + total..];
    }
    out.push_str(rest);
    out
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// 可识别的技术原文 → 中文「发生了什么 + 下一步」。
/// 返回 None 表示这段不是已知技术形态（多半是业务文案）。
fn technical_replacement(lower: &str) -> Option<&'static str> {
    // 顺序即优先级：具体形态在前，宽泛形态在后。
    const RULES: &[(&[&str], &str)] = &[
        (
            &[
                "no space left",
                "disk full",
                "os error 28",
                "enospc",
                "磁盘空间不足",
                "磁盘已满",
            ],
            "磁盘空间不足，请清理磁盘后重试",
        ),
        (
            &[
                "permission denied",
                "access is denied",
                "os error 13",
                "eacces",
                "operation not permitted",
            ],
            "没有权限访问该文件或文件夹，请确认文件未被其他程序占用，或换一个位置重试",
        ),
        (
            &[
                "connection refused",
                "connection reset",
                "connection aborted",
                "timed out",
                "timeout",
                "dns error",
                "failed to lookup",
                "name resolution",
                "network is unreachable",
                "ureq",
                "reqwest",
                "transport error",
                "network error",
                "error sending request",
                "error trying to connect",
            ],
            "服务器不可达，请检查网络连接后重试",
        ),
        (
            &[
                "401 unauthorized",
                "403 forbidden",
                "unauthorized",
                "invalid api key",
                "incorrect api key",
                "authentication failed",
            ],
            "登录已失效或凭据不正确，请重新登录或检查设置后重试",
        ),
        (
            &[
                "500 internal",
                "502 bad gateway",
                "503 service",
                "504 gateway",
                "internal server error",
                "bad gateway",
            ],
            "服务器暂时出错，请稍后重试；若反复出现，请联系管理员",
        ),
        (
            &["database is locked", "database table is locked", "sqlite_busy"],
            "数据库忙，请稍后重试",
        ),
        (
            &["rusqlite", "sqlite", "no such table", "no such column"],
            "本地数据暂时不可用，请重启软件后重试；若反复出现，请联系管理员并提供日志",
        ),
        (
            &[
                "invalid zip",
                "zip archive",
                "not a zip",
                "invalid archive",
                "unexpected eof",
                "corrupt",
                "checksum mismatch",
            ],
            "文件已损坏或不是有效的 PPT 文件，请换一份文件重试",
        ),
        (
            &[
                "no such file",
                "os error 2",
                "file not found",
                "cannot find the file",
                "path not found",
            ],
            "文件不存在或已被移动，请确认文件位置后重试",
        ),
        (
            &["already exists", "os error 17"],
            "目标位置已有同名文件，请改名或换一个位置重试",
        ),
        (
            &[
                "panicked at",
                "stack backtrace",
                "thread 'main'",
                "called `unwrap()`",
                "called `expect()`",
            ],
            "操作意外中断，请重试；若反复出现，请联系管理员并提供日志",
        ),
        (
            &["<!doctype", "<html", "<head", "<body"],
            "服务器返回了无法识别的内容，请稍后重试；若反复出现，请联系管理员",
        ),
        (
            &[
                "serde_json",
                "expected value at line",
                "trailing characters",
                "eof while parsing",
                "invalid type:",
                "missing field",
                "unknown variant",
                "base64",
                "invalid padding",
            ],
            "数据格式异常，请重试；若反复出现，请联系管理员并提供日志",
        ),
        (
            &["os error", "io error", "i/o error"],
            "读写文件时出错，请确认磁盘空间与文件占用情况后重试",
        ),
    ];
    for (needles, replacement) in RULES {
        if needles.iter().any(|n| lower.contains(n)) {
            return Some(replacement);
        }
    }
    None
}

/// 这段尾巴是否像英文技术错误（而非文件名等正常内容）：
/// 无中文、且带 error/failed/:: 等错误形态，或长到不可能是
/// 一句给用户的话。
fn looks_like_raw_technical(tail: &str) -> bool {
    if has_cjk(tail) {
        return false;
    }
    let lower = tail.to_ascii_lowercase();
    if [
        " error", "error:", "error ", " failed", "failure", "exception", "::", "errno",
    ]
        .iter()
        .any(|n| lower.contains(n))
    {
        return true;
    }
    tail.chars().count() > 160
}

/// 显示座的人话化：保留中文业务文案原样；「中文前缀：技术
/// 原文」只换尾巴；整段技术原文换成中文说明。敏感值先抹。
pub(crate) fn humanize_error_text(text: &str) -> String {
    let text = redact_sensitive(text.trim());
    if text.is_empty() {
        return text;
    }
    // 成功文案里夹带 timeout / corrupt 等词（多半是文件名
    // 或标题）不替换：只有失败口吻的中文句、或整段无中文
    // 的原文，才进入技术形态判定。
    let failure_like = !has_cjk(&text)
        || [
            "失败", "错误", "无法", "不能", "异常", "拒绝", "中断", "未返回", "不可达",
            "已失效", "损坏", "不存在",
        ]
        .iter()
        .any(|w| text.contains(w));
    if !failure_like {
        return text;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(replacement) = technical_replacement(&lower) {
        // 有中文前缀（如「导出失败：」）时保留前缀，它说明
        // 是哪一步失败；替换句自带下一步。
        if let Some((prefix, _)) = text.split_once('：') {
            if has_cjk(prefix) && prefix.chars().count() <= 24 {
                return format!("{}：{}", tr(prefix), tr(replacement));
            }
        }
        if has_cjk(&text) && !looks_like_raw_technical(&text) {
            // 中文业务句里仅夹带个别技术词（如已含下一步的
            // 完整说明），不整句替换，避免误伤既有好文案。
            // 但整段无中文的在上面已返回替换句。
            let cjk_ratio = text
                .chars()
                .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
                .count()
                * 3
                >= text.chars().count();
            if cjk_ratio {
                return text;
            }
        }
        return tr(replacement).to_string();
    }
    // 未知技术形态：中文前缀 + 英文错误尾巴，换通用下一步；
    // 文件名等短尾巴（无错误形态）原样保留。
    if let Some((prefix, tail)) = text.split_once('：') {
        if has_cjk(prefix) && looks_like_raw_technical(tail) {
            return format!(
                "{}：{}",
                tr(prefix),
                tr("操作未完成，请重试；若反复出现，请联系管理员并提供日志")
            );
        }
    } else if looks_like_raw_technical(&text) {
        return tr("操作未完成，请重试；若反复出现，请联系管理员并提供日志")
            .to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_bearer_and_key_values() {
        assert_eq!(
            redact_sensitive("Authorization: Bearer abc.def-123 rest"),
            "Authorization: *** rest"
        );
        assert_eq!(
            redact_sensitive(r#"{"password":"hunter2","token":"t-1"}"#),
            r#"{"password":"***","token":"***"}"#
        );
        assert_eq!(
            redact_sensitive("GET /x?token=abc123&ok=1"),
            "GET /x?token=***&ok=1"
        );
        assert_eq!(
            redact_sensitive("api_key=sk-1234567890abcdefghij done"),
            "api_key=*** done"
        );
    }

    #[test]
    fn redaction_keeps_plain_words() {
        // 提到 token 一词不是键值对，不误伤业务文案。
        assert_eq!(redact_sensitive("分享 token 已过期"), "分享 token 已过期");
        assert_eq!(redact_sensitive("已保存"), "已保存");
    }

    #[test]
    fn humanize_keeps_chinese_business_text() {
        assert_eq!(humanize_error_text("已保存"), "已保存");
        assert_eq!(
            humanize_error_text("投稿失败：该演示没有新版内容可投稿"),
            "投稿失败：该演示没有新版内容可投稿"
        );
        assert_eq!(
            humanize_error_text("已跳过非 PPT 文件：a.txt、b.docx"),
            "已跳过非 PPT 文件：a.txt、b.docx"
        );
        // 成功文案里的英文词（文件名）不误伤。
        assert_eq!(
            humanize_error_text("已保存：timeout 报告.pptx"),
            "已保存：timeout 报告.pptx"
        );
    }

    #[test]
    fn humanize_replaces_technical_tail_keeps_prefix() {
        assert_eq!(
            humanize_error_text("保存失败：No space left on device (os error 28)"),
            "保存失败：磁盘空间不足，请清理磁盘后重试"
        );
        assert_eq!(
            humanize_error_text("读取 PPT 失败：Permission denied (os error 13)"),
            "读取 PPT 失败：没有权限访问该文件或文件夹，请确认文件未被其他程序占用，或换一个位置重试"
        );
        assert_eq!(
            humanize_error_text("登录失败：请求失败: Connection refused (os error 111)"),
            "登录失败：服务器不可达，请检查网络连接后重试"
        );
        assert_eq!(
            humanize_error_text("导出失败：invalid Zip archive: corrupt"),
            "导出失败：文件已损坏或不是有效的 PPT 文件，请换一份文件重试"
        );
    }

    #[test]
    fn humanize_whole_raw_and_html() {
        assert_eq!(
            humanize_error_text("<html><body>502 Bad Gateway</body></html>"),
            "服务器暂时出错，请稍后重试；若反复出现，请联系管理员"
        );
        assert_eq!(
            humanize_error_text("thread 'main' panicked at src/x.rs:1: unwrap failed"),
            "操作意外中断，请重试；若反复出现，请联系管理员并提供日志"
        );
        assert_eq!(
            humanize_error_text("翻译失败：some provider exploded with error 42"),
            "翻译失败：操作未完成，请重试；若反复出现，请联系管理员并提供日志"
        );
    }

    #[test]
    fn redacts_chinese_keys_url_userinfo_and_jwt() {
        // Q8 audit fix-forward forms.
        assert_eq!(
            redact_sensitive("分享密码：open-sesame 请勿外传"),
            "分享密码：*** 请勿外传"
        );
        assert_eq!(
            redact_sensitive("GET https://alice:s3cret@host:8730/v1/me"),
            "GET https://alice:***@host:8730/v1/me"
        );
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1c2VyLTEifQ.signature-part-123";
        assert_eq!(redact_sensitive(&format!("session {jwt} end")), "session *** end");
        // Plain mentions stay untouched.
        assert_eq!(redact_sensitive("请输入分享密码"), "请输入分享密码");
        assert_eq!(
            redact_sensitive("https://host:8730/v1/me"),
            "https://host:8730/v1/me"
        );
    }

    #[test]
    fn humanize_redacts_before_display() {
        let out = humanize_error_text("分享失败：token=abc123 已失效");
        assert!(!out.contains("abc123"), "{out}");
    }
}
