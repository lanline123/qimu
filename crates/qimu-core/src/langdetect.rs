//! Per-page language detection for the import channel (user
//! ruling 2026-12-02): when a deck is imported, each NEW page's
//! language is detected from its visible text and marked on the
//! rendition it lands in, instead of every page silently taking
//! the import default (Chinese).
//!
//! The detector is a pure, deterministic function of the page's
//! already-extracted full text (`crate::text::slide_full_text`,
//! read in the import open pass — detection never re-parses the
//! package). No AI, no network, no locale data: it counts
//! letters by Unicode script family and lets an overwhelming
//! family win.
//!
//! Script families (letters only — digits, punctuation and
//! whitespace never count):
//! - kana (hiragana / katakana): the Japanese tell. Chinese
//!   text never contains kana, so kana present in force means
//!   the kanji around it are read as Japanese, not Chinese.
//! - hangul: Korean.
//! - han (CJK unified ideographs): Chinese — unless kana
//!   shares the page (the Japanese case above).
//! - latin: English. Latin-script languages are NOT told apart
//!   (French / German / Spanish all read as "en" here): the
//!   content-language list's Latin entry is English, and a
//!   finer split is deliberately out of scope.
//!
//! Conservatism is the design point — the ruling's
//! "宁可不标，不许标错": a page needs at least MIN_LETTERS counted
//! letters, and the winning family must hold at least 60% of
//! them. A text-less page (a full-bleed image, a diagram) and
//! a genuinely mixed page both come back None — undetected —
//! and the caller leaves the standing default in place.

/// Minimum counted letters before any verdict is allowed:
/// below this a stray foreign word (a brand name in a title)
/// could outvote the page's real language.
const MIN_LETTERS: u64 = 10;

/// The winning family's minimum share of the counted letters
/// (60%): a plurality is not enough — the page must be clearly
/// OF one language, not merely leaning toward it.
fn dominates(part: u64, total: u64) -> bool {
    part * 5 >= total * 3
}

/// Detect one page's language from its full visible text.
/// Returns a rendition language code ("zh" | "en" | "ja" |
/// "ko"), or None when the page carries too little text or no
/// script family dominates — the caller then keeps the
/// standing import default for the page.
pub fn detect_page_language(text: &str) -> Option<&'static str> {
    let (mut kana, mut hangul, mut han, mut latin, mut other) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut words = 0usize;
    let mut prose_words = 0usize;
    for token in text.split_whitespace() {
        // URL/email fragments, file paths, IDs and model numbers often
        // account for most of the Latin characters on a short Chinese slide.
        // Still count any Chinese label attached to the same token.
        let lower = token.to_ascii_lowercase();
        let technical = lower.contains("://") || lower.contains("www.")
            || token.contains('@') || token.contains('\\')
            || token.chars().any(|ch| ch.is_ascii_digit());
        for ch in token.chars().filter(|c| c.is_alphabetic()) {
            match ch {
                // Exclude Japanese punctuation, interpuncts and vowel marks.
                '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}'
                | '\u{ff66}'..='\u{ff6f}' | '\u{ff71}'..='\u{ff9d}' => kana += 1,
                '\u{ac00}'..='\u{d7a3}' | '\u{1100}'..='\u{11ff}'
                | '\u{3130}'..='\u{318f}' => hangul += 1,
                '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
                | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}' => han += 1,
                _ if is_latin(ch) => {
                    if !technical { latin += 1; }
                }
                _ => other += 1,
            }
        }
        if !technical {
            for word in token.split(|ch| !is_latin(ch)) {
                if word.chars().count() < 2 { continue; }
                words += 1;
                if word.chars().any(char::is_lowercase) { prose_words += 1; }
            }
        }
    }
    let total = kana + hangul + han + latin + other;
    if total < MIN_LETTERS { return None; }
    // A quoted Japanese term on a Chinese page is weak evidence.
    if kana >= 3 && kana * 8 >= kana + han && dominates(kana + han, total)
        && hangul * 10 <= total
    {
        return Some("ja");
    }
    if dominates(hangul, total) { return Some("ko"); }
    if dominates(han, total) {
        // Kanji-heavy Japanese: kana is present in force
        // (>= 2; a single quoted kana stays Chinese, see the
        // tests) but below the ja gate's share, so the kanji
        // around it cannot be read as Chinese with any
        // confidence. No verdict beats a wrong zh -- the
        // caller falls back to standing facts / the default.
        return if kana >= 2 { None } else { Some("zh") };
    }
    // English letters are counted individually, while each Han character
    // can represent a word. Require actual prose on mixed-script pages.
    if dominates(latin, total) && words >= 2
        && (han + kana + hangul == 0 || (prose_words >= 3 && latin >= 4 * (han + kana + hangul)))
    {
        return Some("en");
    }
    None
}

fn is_latin(ch: char) -> bool {
    matches!(ch, 'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{24f}'
        | '\u{ff21}'..='\u{ff3a}' | '\u{ff41}'..='\u{ff5a}') && ch.is_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::detect_page_language;

    #[test]
    fn plain_verdicts() {
        assert_eq!(
            detect_page_language("新製品のご案内：売上レポートと今後の計画について説明します"),
            Some("ja")
        );
        assert_eq!(
            detect_page_language("이것은 한국어 슬라이드입니다 전체 내용을 설명합니다"),
            Some("ko")
        );
        assert_eq!(
            detect_page_language("这是中文幻灯片的正文内容，介绍整体方案与实施计划"),
            Some("zh")
        );
        assert_eq!(
            detect_page_language("This is an English slide describing the whole plan"),
            Some("en")
        );
    }

    #[test]
    fn mixed_slide_noise_does_not_change_chinese_to_another_language() {
        for text in [
            "企业介绍 https://www.example.com/technology contact@example.com",
            "产品方案 AI GPU CPU SSD NVIDIA RTX4090",
            "公司概况 ・ 核心产品 ・ 研发体系 ・ 服务能力",
            "项目介绍 Product Overview",
            "这是中文产品介绍页面，只有一个日文品牌名テスト，其余文字都是中文",
        ] {
            assert!(matches!(detect_page_language(text), Some("zh") | None), "{text}");
        }
        assert_eq!(detect_page_language("SuperLongBrandName"), None);
    }

    #[test]
    fn conservative_none() {
        // Too little text.
        assert_eq!(detect_page_language("売上レポート"), None);
        assert_eq!(detect_page_language(""), None);
        assert_eq!(detect_page_language("12345 !!! ???"), None);
        // Genuinely mixed: no family reaches 60%.
        assert_eq!(
            detect_page_language("这是中文内容说明文字部分 English word list"),
            None
        );
        // A Chinese page quoting one Japanese word: a single
        // stray kana never flips the verdict — the page is
        // Chinese and reads as Chinese.
        assert_eq!(
            detect_page_language("这是中文页面，引用了一个日语词「の」，其余都是中文内容说明"),
            Some("zh")
        );
        // Kanji-heavy Japanese whose kana share misses the
        // ja gate: no verdict, never a confident zh.
        assert_eq!(
            detect_page_language("売上実績報告資料経営会議用参考資料です"),
            None
        );
        // Short English over a Chinese footer: neither side
        // earns a verdict (the import recheck then decides
        // from standing facts instead of defaulting to zh).
        assert_eq!(
            detect_page_language("Product Overview 公司概况与核心产品介绍说明"),
            None
        );
    }
}
