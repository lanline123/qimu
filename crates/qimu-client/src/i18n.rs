//! 多语言域：嵌入目录（locales/*.tsv）、init_i18n 初始化与 tr 查表。

use super::*;




/// IconPark action icons (James 2026-11-15: icon-only actions on the
/// showroom deck header). Official SVGs from github.com/bytedance/IconPark
/// (Apache-2.0), re-themed to IconPark's outline style and pre-rendered
/// to PNG — provenance and icon names in assets/icons/README.md.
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
    // every single launch).
    let chosen = s(&settings, "locale");
    let locale = if !chosen.is_empty() {
        chosen
    } else {
        std::env::var("QIMU_LOCALE").unwrap_or_default()
    };
    ENGLISH_UI.set(locale.to_ascii_lowercase().starts_with("en"));
    LIGHT_THEME.set(settings["theme"] == "light");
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
