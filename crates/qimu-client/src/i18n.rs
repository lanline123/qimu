//! 多语言域：嵌入目录（locales/*.tsv）、init_i18n 初始化与 tr 查表。

use super::*;




/// IconPark action icons (James 2026-11-15: icon-only actions on the
/// showroom deck header). Official SVGs from github.com/bytedance/IconPark
/// (Apache-2.0), re-themed to IconPark's outline style and pre-rendered
/// to PNG.
/// craft-i18n (storytold/craft-libs, MIT OR Apache-2.0): source-keyed
/// localization. The client's source language is Chinese; lookups fall
/// back to the source string, so unrouted or untranslated text renders
/// exactly as before. The app chrome (top bar, login, settings
/// navigation) is routed through `tr()`; QIMU_LOCALE selects the locale
/// ("en" → en-US catalog, anything else → zh-Hans source). Page bodies
/// migrate incrementally — the source-keyed design makes that safe.
pub(super) static I18N_EMBEDDED: [(&str, &str, &str); 2] = [
    ("zh-hans", "", include_str!("../locales/zh-hans.tsv")),
    ("en-us", "", include_str!("../locales/en-us.tsv")),
];
pub(super) static I18N: std::sync::OnceLock<craft_i18n::I18n> = std::sync::OnceLock::new();
pub(super) fn init_i18n() {
    I18N.get_or_init(|| {
        let (i18n, problems) = craft_i18n::I18n::new(&I18N_EMBEDDED, &["zh-hans", "en-us"]);
        for problem in problems {
            eprintln!("i18n: {problem}");
        }
        i18n
    });
    let settings = client_settings();
    // Audit2 X14: the in-app language choice wins; QIMU_LOCALE is
    // only the default for a profile that has never chosen (an env
    // var set machine-wide used to override the user's own pick on
    // every single launch). Below the env override, a profile that
    // has never chosen follows the OS user language (user ruling
    // 2026-12-01: first launch follows the system language): an
    // English system opens in English; anything else — zh, other
    // languages with no catalog, or no readable system language —
    // opens in the Chinese source UI.
    let chosen = s(&settings, "locale");
    let locale = if !chosen.is_empty() {
        chosen
    } else {
        match std::env::var("QIMU_LOCALE") {
            Ok(env_locale) if !env_locale.is_empty() => env_locale,
            _ => system_locale_name().unwrap_or_default(),
        }
    };
    ENGLISH_UI.set(locale.to_ascii_lowercase().starts_with("en"));
    LIGHT_THEME.set(settings["theme"] == "light");
}

/// The OS user's default locale as a BCP-47 name ("en-US",
/// "zh-CN", "ja-JP", …), via Win32 `GetUserDefaultLocaleName`.
/// windows-sys sits in the dependency graph only transitively
/// (through the winit fork), so naming it from here would take a
/// Cargo.toml + Cargo.lock change; the call is instead declared
/// directly against kernel32, which every Windows binary links.
/// `None` when the call fails, and on every non-Windows build —
/// callers fall back to the Chinese source UI.
#[cfg(windows)]
fn system_locale_name() -> Option<String> {
    extern "system" {
        fn GetUserDefaultLocaleName(lpLocaleName: *mut u16, cchLocaleName: i32) -> i32;
    }
    // LOCALE_NAME_MAX_LENGTH (85) bounds every name the API
    // returns, so a fixed buffer of that size never truncates.
    let mut buf = [0u16; 85];
    let written = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if written <= 0 {
        return None;
    }
    // The returned count includes the terminating NUL.
    let len = (written as usize).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

#[cfg(not(windows))]
fn system_locale_name() -> Option<String> {
    None
}

/// Translate a UI string through the embedded catalogs.
pub(super) fn tr(source: &str) -> &str {
    let Some(i18n) = I18N.get() else {
        return source;
    };
    let code = if ENGLISH_UI.get() { "en-us" } else { "zh-hans" };
    i18n.from_code(code)
        .map_or(source, |lang| i18n.t(lang, source))
}

/// Catalog integrity + source-scan gates (i18n test batch
/// 2026-12-23, user item 5: 中英文界面验收的自动化部分).
///
/// The catalogs are source-keyed TSV (context, source,
/// translation). Before this batch the zh catalog held only
/// 819 of the en catalog's 1993 keys — harmless at runtime
/// (a missing zh entry falls back to the Chinese source),
/// but it made a missing key undetectable on the zh side,
/// and 16 tr() literals had no English entry at all, so
/// they rendered Chinese in the English UI. The zh catalog
/// now carries an identity row for every en key, and these
/// tests keep the two key sets aligned, the placeholders
/// in step, and every tr() literal covered.
///
/// The hardcoded-Chinese scan is a ratchet, not a zero
/// gate: 3090 occurrences of CJK string literals bypass
/// tr() today — format! templates, error text, label
/// tables routed dynamically, data comparisons. Routing
/// them all is a migration of its own; the baseline
/// below only forbids growth. When a batch routes more
/// strings through tr(), lower it. The baseline's
/// composition against its first measurement is recorded
/// on the constant itself.
#[cfg(test)]
mod catalog_tests {
    use super::I18N_EMBEDDED;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    /// Hardcoded-CJK occurrences allowed in src/ (tests.rs
    /// and *_tests.rs files and #[cfg(test)] modules
    /// excluded). Measured 2026-12-23; lower as strings
    /// move behind tr().
    ///
    /// Composition against the first baseline (3092,
    /// measured on 6ee55c80 plus this batch's wall.rs
    /// routing, before a9985a5b/a98a254c landed on main):
    /// +16 net from a9985a5b/a98a254c (local_env.rs +17;
    /// settings, library_discovery and workspace_controls
    /// +11; lang.rs, sidebar.rs and workspace.rs -12),
    /// -1 for canon_presentation_tests.rs, now excluded
    /// with the other *_tests.rs files, and -2 for the
    /// pre-existing library_discovery error strings routed
    /// through tr() alongside this recount. This batch's
    /// own additions do not enter the baseline: its 3 new
    /// library_discovery error strings are routed through
    /// tr(), and fault_tests.rs (4 occurrences) is a test
    /// file, excluded above. 3092 + 16 - 1 - 2 = 3105.
    /// 65ee4981/92165bde/de09250c then added 15 net
    /// hardcoded literals (3120); the audit batch routed
    /// 30 occurrences (those batches' UI text plus its
    /// own) through tr(), so 3120 - 30 = 3090.
    const HARDCODED_CJK_BASELINE: usize = 3090;

    type Row = (String, String, String); // context, source, translation

    fn catalog(code: &str) -> Vec<Row> {
        let tsv = I18N_EMBEDDED
            .iter()
            .find(|(c, _, _)| *c == code)
            .unwrap_or_else(|| panic!("no embedded catalog {code}"))
            .2;
        let mut rows = Vec::new();
        for (index, line) in tsv.lines().enumerate() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "{code} line {}: expected context/source/translation, got {line:?}",
                index + 1
            );
            rows.push((
                cols[0].to_string(),
                cols[1].to_string(),
                cols[2].to_string(),
            ));
        }
        rows
    }

    fn key_set(rows: &[Row]) -> BTreeSet<(String, String)> {
        rows.iter()
            .map(|(c, s, _)| (c.clone(), s.clone()))
            .collect()
    }

    fn is_cjk(ch: char) -> bool {
        matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
    }

    /// The `{name}` placeholders of a string as a sorted
    /// multiset, so a translation may reorder them but may
    /// not drop, add or rename one.
    fn placeholders(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else {
                break;
            };
            found.push(rest[open..open + close + 1].to_string());
            rest = &rest[open + close + 1..];
        }
        found.sort();
        found
    }

    #[test]
    fn catalogs_share_one_key_set_without_duplicates() {
        let en = catalog("en-us");
        let zh = catalog("zh-hans");
        for (code, rows) in [("en-us", &en), ("zh-hans", &zh)] {
            assert_eq!(
                key_set(rows).len(),
                rows.len(),
                "{code}: duplicate (context, source) keys"
            );
            for (_, source, translation) in rows {
                assert!(!source.is_empty(), "{code}: empty source");
                assert!(
                    !translation.trim().is_empty(),
                    "{code}: empty translation for {source:?}"
                );
                // A source with a tab or newline can never be
                // a TSV key; the tr() literal would silently
                // fall back to Chinese in the English UI.
                assert!(
                    !source.contains(['\t', '\n']),
                    "{code}: unrepresentable source {source:?}"
                );
            }
        }
        let en_keys = key_set(&en);
        let zh_keys = key_set(&zh);
        let en_only: Vec<_> = en_keys.difference(&zh_keys).take(10).collect();
        let zh_only: Vec<_> = zh_keys.difference(&en_keys).take(10).collect();
        assert!(
            en_only.is_empty() && zh_only.is_empty(),
            "catalog key sets drifted: en-only {en_only:?}, zh-only {zh_only:?} \
             (add the identity row to zh-hans.tsv / the translation to en-us.tsv)"
        );
    }

    #[test]
    fn placeholders_match_source_in_both_catalogs() {
        for code in ["en-us", "zh-hans"] {
            for (_, source, translation) in catalog(code) {
                assert_eq!(
                    placeholders(&source),
                    placeholders(&translation),
                    "{code}: placeholder mismatch for {source:?} -> {translation:?}"
                );
            }
        }
    }

    #[test]
    fn english_carries_no_chinese_and_chinese_is_identity() {
        for (context, source, translation) in catalog("en-us") {
            if context == "@id" {
                continue; // language.name names the language itself
            }
            assert!(
                !translation.chars().any(is_cjk),
                "en-us: untranslated (CJK) translation for {source:?}: {translation:?}"
            );
        }
        for (context, source, translation) in catalog("zh-hans") {
            if context == "@id" {
                continue;
            }
            assert_eq!(
                source, translation,
                "zh-hans: source language is Chinese, rows are identity"
            );
        }
    }

    // ---- source scan -------------------------------------
    // A small lexical scan of src/**/*.rs: comments are
    // blanked (string- and raw-string-aware), string
    // literals are collected, #[cfg(test)] modules and
    // tests.rs / *_tests.rs files are excluded. It is
    // deliberately not a parser; the counts it produces
    // are the baseline's
    // definition, so keep the algorithm stable.

    fn strip_comments(src: &[char]) -> Vec<char> {
        let mut out = src.to_vec();
        let n = src.len();
        let mut i = 0;
        while i < n {
            if src[i] == '/' && i + 1 < n && src[i + 1] == '/' {
                let mut j = i;
                while j < n && src[j] != '\n' {
                    out[j] = ' ';
                    j += 1;
                }
                i = j;
            } else if src[i] == '/' && i + 1 < n && src[i + 1] == '*' {
                let mut depth = 1usize;
                let mut j = i + 2;
                while j < n && depth > 0 {
                    if src[j] == '/' && j + 1 < n && src[j + 1] == '*' {
                        depth += 1;
                        j += 2;
                    } else if src[j] == '*' && j + 1 < n && src[j + 1] == '/' {
                        depth -= 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
                for slot in out.iter_mut().take(j).skip(i) {
                    if *slot != '\n' {
                        *slot = ' ';
                    }
                }
                i = j;
            } else if src[i] == '"' {
                i = skip_quoted(src, i);
            } else if let Some(end) = raw_string_end(src, i) {
                i = end;
            } else {
                i += 1;
            }
        }
        out
    }

    /// Index just past the closing quote of the string
    /// starting at `start` (src[start] == '"').
    fn skip_quoted(src: &[char], start: usize) -> usize {
        let mut j = start + 1;
        while j < src.len() {
            if src[j] == '\\' {
                j += 2;
                continue;
            }
            if src[j] == '"' {
                return j + 1;
            }
            j += 1;
        }
        src.len()
    }

    /// If a raw string r#*"..."#* starts at `start`, the
    /// index just past it and the content span.
    fn raw_string_span(src: &[char], start: usize) -> Option<(usize, usize, usize)> {
        if src[start] != 'r' {
            return None;
        }
        let mut j = start + 1;
        while j < src.len() && src[j] == '#' {
            j += 1;
        }
        if j >= src.len() || src[j] != '"' {
            return None;
        }
        let hashes = j - start - 1;
        let content_start = j + 1;
        let mut k = content_start;
        while k < src.len() {
            if src[k] == '"'
                && (0..hashes).all(|h| k + 1 + h < src.len() && src[k + 1 + h] == '#')
            {
                return Some((content_start, k, k + 1 + hashes));
            }
            k += 1;
        }
        None
    }

    fn raw_string_end(src: &[char], start: usize) -> Option<usize> {
        raw_string_span(src, start).map(|(_, _, end)| end)
    }

    fn unescape(body: &[char]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < body.len() {
            if body[i] != '\\' {
                out.push(body[i]);
                i += 1;
                continue;
            }
            if i + 1 >= body.len() {
                out.push('\\');
                break;
            }
            let esc = body[i + 1];
            if esc == 'u' && i + 2 < body.len() && body[i + 2] == '{' {
                if let Some(close) = body[i + 3..].iter().position(|c| *c == '}') {
                    let hex: String = body[i + 3..i + 3 + close]
                        .iter()
                        .filter(|c| **c != '_')
                        .collect();
                    if let Some(ch) =
                        u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                    {
                        out.push(ch);
                    }
                    i = i + 3 + close + 1;
                    continue;
                }
            }
            out.push(match esc {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '0' => '\0',
                other => other,
            });
            i += 2;
        }
        out
    }

    /// (start index, value) of every string literal.
    fn literals(src: &[char]) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        let mut i = 0;
        while i < src.len() {
            if let Some((from, to, end)) = raw_string_span(src, i) {
                found.push((i, src[from..to].iter().collect()));
                i = end;
            } else if src[i] == '"' {
                let end = skip_quoted(src, i);
                let body_end = end.saturating_sub(1).max(i + 1);
                found.push((i, unescape(&src[i + 1..body_end])));
                i = end;
            } else {
                i += 1;
            }
        }
        found
    }

    fn test_spans(src: &[char]) -> Vec<(usize, usize)> {
        let marker: Vec<char> = "#[cfg(test)]".chars().collect();
        let mut spans = Vec::new();
        let mut i = 0;
        while i + marker.len() <= src.len() {
            if src[i..i + marker.len()] == marker[..] {
                if let Some(open) = src[i..].iter().position(|c| *c == '{') {
                    let mut depth = 0usize;
                    let mut j = i + open;
                    while j < src.len() {
                        if src[j] == '{' {
                            depth += 1;
                        } else if src[j] == '}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    spans.push((i, j));
                }
            }
            i += 1;
        }
        spans
    }

    /// Whether the literal at `start` is the direct
    /// argument of a tr( call.
    fn is_tr_literal(src: &[char], start: usize) -> bool {
        let mut i = start;
        while i > 0 && matches!(src[i - 1], ' ' | '\t' | '\r' | '\n') {
            i -= 1;
        }
        if i == 0 || src[i - 1] != '(' {
            return false;
        }
        i -= 1;
        while i > 0 && matches!(src[i - 1], ' ' | '\t' | '\r' | '\n') {
            i -= 1;
        }
        if i < 2 || src[i - 2] != 't' || src[i - 1] != 'r' {
            return false;
        }
        !(i >= 3 && (src[i - 3].is_alphanumeric() || src[i - 3] == '_'))
    }

    struct Scan {
        tr_literals: BTreeSet<String>,
        hardcoded: Vec<(String, usize, String)>, // file, line, value
    }

    fn scan_sources() -> Scan {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&root, &mut files);
        files.sort();
        let mut scan = Scan {
            tr_literals: BTreeSet::new(),
            hardcoded: Vec::new(),
        };
        for file in files {
            // External #[cfg(test)] modules live in
            // tests.rs / *_tests.rs files; their literals
            // are test fixtures and assertions, not UI
            // text, so they never enter the ratchet.
            if file.file_name().is_some_and(|name| {
                name == "tests.rs"
                    || name.to_str().is_some_and(|n| n.ends_with("_tests.rs"))
            }) {
                continue;
            }
            let text = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
            let stripped = strip_comments(&text.chars().collect::<Vec<_>>());
            let spans = test_spans(&stripped);
            let rel = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .display()
                .to_string();
            for (start, value) in literals(&stripped) {
                if spans.iter().any(|(a, b)| *a <= start && start <= *b) {
                    continue;
                }
                if is_tr_literal(&stripped, start) {
                    scan.tr_literals.insert(value);
                } else if value.chars().any(is_cjk) {
                    let line = stripped[..start].iter().filter(|c| **c == '\n').count() + 1;
                    scan.hardcoded.push((rel.clone(), line, value));
                }
            }
        }
        scan
    }

    fn collect_rs(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_tr_literal_has_a_catalog_entry() {
        let scan = scan_sources();
        for code in ["en-us", "zh-hans"] {
            let sources: BTreeSet<String> =
                catalog(code).into_iter().map(|(_, s, _)| s).collect();
            let missing: Vec<_> = scan.tr_literals.difference(&sources).collect();
            assert!(
                missing.is_empty(),
                "{code}: tr() literals with no catalog entry \
                 (they render Chinese in the English UI): {missing:?}"
            );
        }
    }

    #[test]
    fn hardcoded_chinese_does_not_grow() {
        let scan = scan_sources();
        let by_file: BTreeMap<&str, usize> = scan
            .hardcoded
            .iter()
            .fold(BTreeMap::new(), |mut acc, (file, _, _)| {
                *acc.entry(file.as_str()).or_default() += 1;
                acc
            });
        assert!(
            scan.hardcoded.len() <= HARDCODED_CJK_BASELINE,
            "hardcoded CJK literals grew: {} > baseline {HARDCODED_CJK_BASELINE}; \
             route new UI text through tr() (per-file counts: {by_file:?})",
            scan.hardcoded.len()
        );
    }
}
