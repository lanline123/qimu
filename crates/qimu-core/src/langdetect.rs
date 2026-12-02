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
const MIN_LETTERS: u32 = 10;

/// The winning family's minimum share of the counted letters
/// (60%): a plurality is not enough — the page must be clearly
/// OF one language, not merely leaning toward it.
fn dominates(part: u32, total: u32) -> bool {
    part * 5 >= total * 3
}

/// Detect one page's language from its full visible text.
/// Returns a rendition language code ("zh" | "en" | "ja" |
/// "ko"), or None when the page carries too little text or no
/// script family dominates — the caller then keeps the
/// standing import default for the page.
pub fn detect_page_language(text: &str) -> Option<&'static str> {
    let (mut kana, mut hangul, mut han, mut latin) = (0u32, 0u32, 0u32, 0u32);
    for ch in text.chars() {
        match ch {
            // Hiragana, katakana, and the halfwidth katakana
            // block some decks carry.
            '\u{3040}'..='\u{30ff}' | '\u{ff66}'..='\u{ff9d}' => kana += 1,
            // Hangul syllables plus the jamo blocks.
            '\u{ac00}'..='\u{d7a3}' | '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' => {
                hangul += 1
            }
            // CJK unified ideographs (ext A + the main block).
            '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' => han += 1,
            // ASCII letters and the Latin-1 / Extended-A letter
            // ranges (é, ü, ł … all read as the Latin family).
            'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{ff}' | '\u{100}'..='\u{17f}' => {
                if ch.is_alphabetic() {
                    latin += 1;
                }
            }
            _ => {}
        }
    }
    let total = kana + hangul + han + latin;
    if total < MIN_LETTERS {
        return None;
    }
    // Japanese first: kana in force (≥2 — a single stray kana
    // proves nothing) with the kana+kanji family dominant and
    // hangul negligible. A Chinese page has no kana at all, so
    // it can never land here.
    if kana >= 2 && dominates(kana + han, total) && hangul * 10 <= total {
        return Some("ja");
    }
    if dominates(hangul, total) {
        return Some("ko");
    }
    if dominates(han, total) {
        return Some("zh");
    }
    if dominates(latin, total) {
        return Some("en");
    }
    None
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
    }
}
