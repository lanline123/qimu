//! Cross-language numeric consistency check （数字一致性检查，
//! B/C fine-split line C, 2026-12-19) — 我方新增.
//!
//! Given the plain text of two pages that are supposed to say
//! the same thing in two languages (a source page and its
//! translation, however the caller paired them), extract the
//! facts a translation must never silently change — model
//! numbers, prices, power, dimensions, voltage, dates and
//! unit quantities — normalize each fact across languages and
//! unit systems (1.5 kW = 1500 W = 1.5 千瓦， ¥1.2万 = CNY
//! 12000, 2026年12月19日 = Dec 19, 2026, WH-2000 = WH2000),
//! and report every fact that changed, went missing, or
//! appeared from nowhere.
//!
//! Report-only by construction: this module takes `&str` and
//! returns a report; it has no store handle and no write path,
//! so it can never auto-edit either page. The caller (the
//! translation-link table, once it lands) decides what to do
//! with the differences; until then the check runs on any two
//! page texts handed to [`compare_texts`].
//!
//! Known limits, all in the safe direction (a false diff in
//! the report, never a silent pass on a real change): ranges
//! like `100-200V` read as a bare 100 plus 200 V; `¥` reads
//! as CNY (write JPY/日元 for yen); a date with a day never
//! matches the same month without one.

use serde::{Deserialize, Serialize};

/// The fact families a translation must preserve. The first
/// six are the named seats; `Quantity` is every other
/// number-with-unit (capacity, current, mass, time, percent…)
/// plus bare numbers, which still have to survive translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FactKind {
    Model,
    Price,
    Power,
    Dimension,
    Voltage,
    Date,
    Quantity,
}

impl FactKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            FactKind::Model => "型号",
            FactKind::Price => "价格",
            FactKind::Power => "功率",
            FactKind::Dimension => "尺寸",
            FactKind::Voltage => "电压",
            FactKind::Date => "日期",
            FactKind::Quantity => "数量/单位",
        }
    }

    fn order(self) -> usize {
        match self {
            FactKind::Model => 0,
            FactKind::Price => 1,
            FactKind::Power => 2,
            FactKind::Dimension => 3,
            FactKind::Voltage => 4,
            FactKind::Date => 5,
            FactKind::Quantity => 6,
        }
    }
}

/// One extracted fact. `raw` is the text as written on the
/// page, `normalized` the cross-language form it was compared
/// in, `value`/`values` the numeric form in the canonical
/// `unit` (W, V, mm, CNY…), `context` a short window of the
/// surrounding page text so a human can find it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub kind: FactKind,
    pub raw: String,
    pub normalized: String,
    pub value: Option<f64>,
    /// Dimension pairs/triples （长×宽×高） carry their legs here
    /// (canonical mm when a unit was written); empty otherwise.
    pub values: Vec<f64>,
    pub unit: String,
    pub context: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    /// Present on both sides, different value.
    Changed,
    /// On the source page, nowhere on the target page.
    Missing,
    /// On the target page, nowhere on the source page.
    Extra,
}

impl DiffKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            DiffKind::Changed => "数值不一致",
            DiffKind::Missing => "译文缺失",
            DiffKind::Extra => "译文多出",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NumDiff {
    pub kind: FactKind,
    pub diff: DiffKind,
    pub source: Option<Fact>,
    pub target: Option<Fact>,
}

/// The whole verdict for one pair of pages. `matched` counts
/// facts found equal on both sides; `diffs` is everything
/// else, grouped by fact family. Nothing in here edits
/// anything — it is a report for a human.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NumCheckReport {
    pub matched: usize,
    pub source_total: usize,
    pub target_total: usize,
    pub diffs: Vec<NumDiff>,
}

impl NumCheckReport {
    pub fn is_clean(&self) -> bool {
        self.diffs.is_empty()
    }

    pub fn summary_zh(&self) -> String {
        if self.is_clean() {
            format!(
                "数字一致：源页 {} 项、译页 {} 项，全部对上",
                self.source_total, self.target_total
            )
        } else {
            format!(
                "发现 {} 处数字差异（源页 {} 项、译页 {} 项、{} 项一致）",
                self.diffs.len(),
                self.source_total,
                self.target_total,
                self.matched
            )
        }
    }

    /// The report as plain text, for copying out of the UI or
    /// logging. Labels name the two pages in the caller's own
    /// words (version + language, page number…).
    pub fn to_text_zh(&self, source_label: &str, target_label: &str) -> String {
        let mut out = format!(
            "数字一致性检查：{source_label} ↔ {target_label}\n{}\n",
            self.summary_zh()
        );
        for d in &self.diffs {
            out.push_str(&format!("\n{} {}", d.kind.label_zh(), d.diff.label_zh()));
            if let Some(s) = &d.source {
                out.push_str(&format!(
                    "\n 源：{}（{}）…{}…",
                    s.raw, s.normalized, s.context
                ));
            }
            if let Some(t) = &d.target {
                out.push_str(&format!(
                    "\n 译：{}（{}）…{}…",
                    t.raw, t.normalized, t.context
                ));
            }
        }
        out.push('\n');
        out
    }
}

/// Check two page texts against each other. This is the seat
/// the translation-link table will call per linked page pair;
/// until it lands, any two texts can be handed in directly.
pub fn compare_texts(source: &str, target: &str) -> NumCheckReport {
    compare_facts(&extract_facts(source), &extract_facts(target))
}

/// Multiset comparison: duplicates count (two 2000 W on the
/// source need two on the target). Facts pair up inside their
/// (family, canonical unit) group — exact normalized match
/// first, then numeric closeness (unit conversion rounding);
/// whatever is left pairs off as Changed, and the remainder
/// is Missing/Extra.
pub fn compare_facts(source: &[Fact], target: &[Fact]) -> NumCheckReport {
    let mut used = vec![false; target.len()];
    let mut matched = 0usize;
    let mut source_left: Vec<&Fact> = Vec::new();
    for s in source {
        let hit = target
            .iter()
            .enumerate()
            .find(|(i, t)| !used[*i] && facts_equal(s, t))
            .map(|(i, _)| i);
        match hit {
            Some(i) => {
                used[i] = true;
                matched += 1;
            }
            None => source_left.push(s),
        }
    }
    let mut target_left: Vec<&Fact> = target
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .map(|(_, t)| t)
        .collect();

    // Pair leftovers inside the same group as Changed so the
    // report reads "2000 W → 2500 W" instead of two orphans.
    let mut diffs: Vec<NumDiff> = Vec::new();
    let mut source_orphans: Vec<&Fact> = Vec::new();
    for s in source_left {
        let pos = target_left
            .iter()
            .position(|t| t.kind == s.kind && t.unit == s.unit);
        match pos {
            Some(p) => {
                let t = target_left.remove(p);
                diffs.push(NumDiff {
                    kind: s.kind,
                    diff: DiffKind::Changed,
                    source: Some(s.clone()),
                    target: Some(t.clone()),
                });
            }
            None => source_orphans.push(s),
        }
    }
    for s in source_orphans {
        diffs.push(NumDiff {
            kind: s.kind,
            diff: DiffKind::Missing,
            source: Some(s.clone()),
            target: None,
        });
    }
    for t in target_left {
        diffs.push(NumDiff {
            kind: t.kind,
            diff: DiffKind::Extra,
            source: None,
            target: Some(t.clone()),
        });
    }
    diffs.sort_by_key(|d| {
        (
            d.kind.order(),
            match d.diff {
                DiffKind::Changed => 0,
                DiffKind::Missing => 1,
                DiffKind::Extra => 2,
            },
        )
    });
    NumCheckReport {
        matched,
        source_total: source.len(),
        target_total: target.len(),
        diffs,
    }
}

fn close(a: f64, b: f64) -> bool {
    // 0.1% relative: unit-conversion rounding (6.6 ft ≈ 2 m is
    // 0.58% off and rightly reports), never a real spec change.
    (a - b).abs() <= 1e-9 + 0.001 * a.abs().max(b.abs())
}

fn facts_equal(a: &Fact, b: &Fact) -> bool {
    if a.kind != b.kind || a.unit != b.unit {
        return false;
    }
    if !a.values.is_empty() || !b.values.is_empty() {
        return a.values.len() == b.values.len()
            && a.values.iter().zip(&b.values).all(|(x, y)| close(*x, *y));
    }
    match (a.value, b.value) {
        (Some(x), Some(y)) => close(x, y),
        _ => a.normalized == b.normalized,
    }
}

// ------------------------------------------------------------
// Extraction. One pass per family over a char vec, each pass
// marking the spans it consumed so no number is counted twice
// (a date's year is not also a bare number, a model's digits
// are not also a quantity). Pass order: dates, dimension
// pairs/triples, prices, percent prefix, unit quantities,
// Chinese-numeral quantities, models, bare numbers.
// ------------------------------------------------------------

struct Scanner {
    /// Original chars (for raw/context) …
    orig: Vec<char>,
    /// … and the scanning copy with fullwidth forms folded
    /// to ASCII (digits, letters — ２０００Ｗ scans as 2000W —
    /// and punctuation). Same length, same indices.
    chars: Vec<char>,
    consumed: Vec<bool>,
    facts: Vec<(usize, Fact)>,
}

impl Scanner {
    fn new(text: &str) -> Self {
        let orig: Vec<char> = text.chars().collect();
        let chars = orig
            .iter()
            .map(|&c| match c {
                // The whole fullwidth ASCII block （！–～):
                // digits, letters and punctuation alike, so
                // ２０００Ｗ / ＷＨ－２０００ scan as 2000W / WH-2000.
                '！'..='～' => {
                    char::from_u32(c as u32 - '！' as u32 + '!' as u32).unwrap_or(c)
                }
                '　' => ' ',
                '–' => '-',
                _ => c,
            })
            .collect();
        let n = orig.len();
        Scanner {
            orig,
            chars,
            consumed: vec![false; n],
            facts: Vec::new(),
        }
    }

    fn slice(&self, a: usize, b: usize) -> String {
        self.orig[a..b].iter().collect()
    }

    fn context(&self, a: usize, b: usize) -> String {
        let lo = a.saturating_sub(18);
        let hi = (b + 18).min(self.orig.len());
        self.orig[lo..hi]
            .iter()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn free(&self, a: usize, b: usize) -> bool {
        (a..b).all(|i| !self.consumed[i])
    }

    fn push(
        &mut self,
        start: usize,
        end: usize,
        kind: FactKind,
        normalized: String,
        value: Option<f64>,
        values: Vec<f64>,
        unit: &str,
    ) {
        for i in start..end {
            self.consumed[i] = true;
        }
        let fact = Fact {
            kind,
            raw: self.slice(start, end).trim().to_string(),
            normalized,
            value,
            values,
            unit: unit.to_string(),
            context: self.context(start, end),
        };
        self.facts.push((start, fact));
    }

    /// Does `word` stand at `i`? ASCII words of ≤3 letters
    /// match case-sensitively (m ≠ M, in ≠ IN-as-word); longer
    /// words and CJK match case-insensitively. A word ending
    /// in an ASCII letter must not run into another letter
    /// (5min is minutes, not 5 m + in…).
    fn word_at(&self, i: usize, word: &str) -> Option<usize> {
        self.word_at_inner(i, word, false)
    }

    /// Month names match case-insensitively at any length:
    /// `Dec` / `dec` / `DEC` are the same month, unlike the
    /// ≤3-letter units above where case carries meaning.
    fn word_at_ci(&self, i: usize, word: &str) -> Option<usize> {
        self.word_at_inner(i, word, true)
    }

    fn word_at_inner(&self, i: usize, word: &str, force_insensitive: bool) -> Option<usize> {
        let w: Vec<char> = word.chars().collect();
        if w.len() > self.chars.len().saturating_sub(i) {
            return None;
        }
        let insensitive = force_insensitive || w.len() > 3 || w.iter().any(|c| !c.is_ascii());
        for (k, wc) in w.iter().enumerate() {
            let c = self.chars[i + k];
            let ok = if insensitive {
                c.eq_ignore_ascii_case(wc)
            } else {
                c == *wc
            };
            if !ok {
                return None;
            }
        }
        let end = i + w.len();
        if w.last().is_some_and(|c| c.is_ascii_alphabetic())
            && self.chars.get(end).is_some_and(|c| c.is_ascii_alphabetic())
        {
            return None;
        }
        Some(end)
    }

    fn skip_spaces(&self, mut i: usize) -> usize {
        while self
            .chars
            .get(i)
            .is_some_and(|c| *c == ' ' || *c == '\u{00a0}')
        {
            i += 1;
        }
        i
    }
}

/// Parse an Arabic number at `i`: `1200`, `1,200` (thousands),
/// `1,5` (decimal comma), `1.5`, `.5`, optional leading `-`.
/// Returns (value, end). A trailing `.`/`,` is never eaten.
fn parse_number(chars: &[char], i: usize) -> Option<(f64, usize)> {
    let mut j = i;
    let neg = chars.get(j) == Some(&'-') && chars.get(j + 1).is_some_and(|c| c.is_ascii_digit());
    if neg {
        j += 1;
    }
    let start = j;
    let mut text = String::new();
    while chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
        text.push(chars[j]);
        j += 1;
    }
    if text.is_empty() {
        // ".5" form
        if chars.get(j) == Some(&'.') && chars.get(j + 1).is_some_and(|c| c.is_ascii_digit()) {
            text.push_str("0.");
            j += 1;
            while chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
                text.push(chars[j]);
                j += 1;
            }
        } else {
            return None;
        }
    } else {
        loop {
            match chars.get(j) {
                Some(',') => {
                    let mut k = j + 1;
                    while chars.get(k).is_some_and(|c| c.is_ascii_digit()) {
                        k += 1;
                    }
                    let group = k - (j + 1);
                    if group == 3 && !text.contains('.') {
                        // thousands separator: 1,200 / 1,200,000
                        for c in &chars[j + 1..k] {
                            text.push(*c);
                        }
                        j = k;
                    } else if (1..=2).contains(&group) && !text.contains('.') {
                        // decimal comma: 1,5 kW
                        text.push('.');
                        for c in &chars[j + 1..k] {
                            text.push(*c);
                        }
                        j = k;
                        break;
                    } else {
                        break;
                    }
                }
                Some('.')
                    if chars.get(j + 1).is_some_and(|c| c.is_ascii_digit())
                        && !text.contains('.') =>
                {
                    text.push('.');
                    j += 1;
                    while chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
                        text.push(chars[j]);
                        j += 1;
                    }
                    break;
                }
                _ => break,
            }
        }
    }
    let _ = start;
    let v: f64 = text.parse().ok()?;
    Some((if neg { -v } else { v }, j))
}

/// A magnitude suffix right after a number: 万/亿 （中文） and,
/// where the caller allows, k/M. Returns (factor, end).
fn magnitude(chars: &[char], i: usize, latin: bool) -> (f64, usize) {
    match chars.get(i) {
        Some('万') => (1e4, i + 1),
        Some('亿') => (1e8, i + 1),
        Some('k') | Some('K') if latin => (1e3, i + 1),
        Some('M') if latin => (1e6, i + 1),
        _ => (1.0, i),
    }
}

fn fmt_value(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// (spelling, family, canonical unit, factor, offset) —
/// value_canonical = value * factor + offset (°F needs the
/// offset). Matched longest-spelling-first at runtime.
const UNITS: &[(&str, FactKind, &str, f64, f64)] = &[
    // energy before power so 千瓦时 never reads as 千瓦
    ("千瓦时", FactKind::Quantity, "kWh", 1.0, 0.0),
    ("度电", FactKind::Quantity, "kWh", 1.0, 0.0),
    ("kWh", FactKind::Quantity, "kWh", 1.0, 0.0),
    ("kwh", FactKind::Quantity, "kWh", 1.0, 0.0),
    ("瓦时", FactKind::Quantity, "kWh", 0.001, 0.0),
    ("Wh", FactKind::Quantity, "kWh", 0.001, 0.0),
    // power
    ("兆瓦", FactKind::Power, "W", 1e6, 0.0),
    ("MW", FactKind::Power, "W", 1e6, 0.0),
    ("千瓦", FactKind::Power, "W", 1000.0, 0.0),
    ("kW", FactKind::Power, "W", 1000.0, 0.0),
    ("KW", FactKind::Power, "W", 1000.0, 0.0),
    ("kw", FactKind::Power, "W", 1000.0, 0.0),
    ("马力", FactKind::Power, "W", 745.699872, 0.0),
    ("hp", FactKind::Power, "W", 745.699872, 0.0),
    ("瓦特", FactKind::Power, "W", 1.0, 0.0),
    ("watts", FactKind::Power, "W", 1.0, 0.0),
    ("watt", FactKind::Power, "W", 1.0, 0.0),
    ("瓦", FactKind::Power, "W", 1.0, 0.0),
    ("W", FactKind::Power, "W", 1.0, 0.0),
    ("w", FactKind::Power, "W", 1.0, 0.0),
    // voltage
    ("千伏", FactKind::Voltage, "V", 1000.0, 0.0),
    ("kV", FactKind::Voltage, "V", 1000.0, 0.0),
    ("KV", FactKind::Voltage, "V", 1000.0, 0.0),
    ("kv", FactKind::Voltage, "V", 1000.0, 0.0),
    ("毫伏", FactKind::Voltage, "V", 0.001, 0.0),
    ("mV", FactKind::Voltage, "V", 0.001, 0.0),
    ("伏特", FactKind::Voltage, "V", 1.0, 0.0),
    ("volts", FactKind::Voltage, "V", 1.0, 0.0),
    ("volt", FactKind::Voltage, "V", 1.0, 0.0),
    ("伏", FactKind::Voltage, "V", 1.0, 0.0),
    ("V", FactKind::Voltage, "V", 1.0, 0.0),
    ("v", FactKind::Voltage, "V", 1.0, 0.0),
    // dimension (canonical mm)
    ("千米", FactKind::Dimension, "mm", 1e6, 0.0),
    ("公里", FactKind::Dimension, "mm", 1e6, 0.0),
    ("km", FactKind::Dimension, "mm", 1e6, 0.0),
    ("厘米", FactKind::Dimension, "mm", 10.0, 0.0),
    ("公分", FactKind::Dimension, "mm", 10.0, 0.0),
    ("cm", FactKind::Dimension, "mm", 10.0, 0.0),
    ("毫米", FactKind::Dimension, "mm", 1.0, 0.0),
    ("mm", FactKind::Dimension, "mm", 1.0, 0.0),
    ("英寸", FactKind::Dimension, "mm", 25.4, 0.0),
    ("inches", FactKind::Dimension, "mm", 25.4, 0.0),
    ("inch", FactKind::Dimension, "mm", 25.4, 0.0),
    // no bare "in": the English preposition outnumbers the inch
    ("英尺", FactKind::Dimension, "mm", 304.8, 0.0),
    ("feet", FactKind::Dimension, "mm", 304.8, 0.0),
    ("foot", FactKind::Dimension, "mm", 304.8, 0.0),
    ("ft", FactKind::Dimension, "mm", 304.8, 0.0),
    ("meters", FactKind::Dimension, "mm", 1000.0, 0.0),
    ("metres", FactKind::Dimension, "mm", 1000.0, 0.0),
    ("meter", FactKind::Dimension, "mm", 1000.0, 0.0),
    ("metre", FactKind::Dimension, "mm", 1000.0, 0.0),
    ("米", FactKind::Dimension, "mm", 1000.0, 0.0),
    ("m", FactKind::Dimension, "mm", 1000.0, 0.0),
    // capacity / current
    ("毫安时", FactKind::Quantity, "Ah", 0.001, 0.0),
    ("mAh", FactKind::Quantity, "Ah", 0.001, 0.0),
    ("mah", FactKind::Quantity, "Ah", 0.001, 0.0),
    ("安时", FactKind::Quantity, "Ah", 1.0, 0.0),
    ("Ah", FactKind::Quantity, "Ah", 1.0, 0.0),
    ("ah", FactKind::Quantity, "Ah", 1.0, 0.0),
    ("毫安", FactKind::Quantity, "A", 0.001, 0.0),
    ("mA", FactKind::Quantity, "A", 0.001, 0.0),
    ("安培", FactKind::Quantity, "A", 1.0, 0.0),
    ("amps", FactKind::Quantity, "A", 1.0, 0.0),
    ("amp", FactKind::Quantity, "A", 1.0, 0.0),
    ("安", FactKind::Quantity, "A", 1.0, 0.0),
    ("A", FactKind::Quantity, "A", 1.0, 0.0),
    // frequency
    ("GHz", FactKind::Quantity, "Hz", 1e9, 0.0),
    ("MHz", FactKind::Quantity, "Hz", 1e6, 0.0),
    ("kHz", FactKind::Quantity, "Hz", 1000.0, 0.0),
    ("赫兹", FactKind::Quantity, "Hz", 1.0, 0.0),
    ("Hz", FactKind::Quantity, "Hz", 1.0, 0.0),
    ("hz", FactKind::Quantity, "Hz", 1.0, 0.0),
    // mass (canonical kg)
    ("tonnes", FactKind::Quantity, "kg", 1000.0, 0.0),
    ("tonne", FactKind::Quantity, "kg", 1000.0, 0.0),
    ("tons", FactKind::Quantity, "kg", 1000.0, 0.0),
    ("ton", FactKind::Quantity, "kg", 1000.0, 0.0),
    ("吨", FactKind::Quantity, "kg", 1000.0, 0.0),
    ("千克", FactKind::Quantity, "kg", 1.0, 0.0),
    ("公斤", FactKind::Quantity, "kg", 1.0, 0.0),
    ("kg", FactKind::Quantity, "kg", 1.0, 0.0),
    ("磅", FactKind::Quantity, "kg", 0.45359237, 0.0),
    ("lb", FactKind::Quantity, "kg", 0.45359237, 0.0),
    ("克", FactKind::Quantity, "kg", 0.001, 0.0),
    ("g", FactKind::Quantity, "kg", 0.001, 0.0),
    // volume (canonical L)
    ("毫升", FactKind::Quantity, "L", 0.001, 0.0),
    ("mL", FactKind::Quantity, "L", 0.001, 0.0),
    ("ml", FactKind::Quantity, "L", 0.001, 0.0),
    ("升", FactKind::Quantity, "L", 1.0, 0.0),
    ("L", FactKind::Quantity, "L", 1.0, 0.0),
    ("l", FactKind::Quantity, "L", 1.0, 0.0),
    // temperature (canonical °C)
    ("摄氏度", FactKind::Quantity, "°C", 1.0, 0.0),
    ("华氏度", FactKind::Quantity, "°C", 5.0 / 9.0, -160.0 / 9.0),
    ("°C", FactKind::Quantity, "°C", 1.0, 0.0),
    ("℃", FactKind::Quantity, "°C", 1.0, 0.0),
    ("°F", FactKind::Quantity, "°C", 5.0 / 9.0, -160.0 / 9.0),
    ("℉", FactKind::Quantity, "°C", 5.0 / 9.0, -160.0 / 9.0),
    // percent / pressure / speed / energy / torque
    ("percent", FactKind::Quantity, "%", 1.0, 0.0),
    ("%", FactKind::Quantity, "%", 1.0, 0.0),
    ("MPa", FactKind::Quantity, "Pa", 1e6, 0.0),
    ("kPa", FactKind::Quantity, "Pa", 1000.0, 0.0),
    ("Pa", FactKind::Quantity, "Pa", 1.0, 0.0),
    ("bar", FactKind::Quantity, "Pa", 100000.0, 0.0),
    ("转/分", FactKind::Quantity, "rpm", 1.0, 0.0),
    ("rpm", FactKind::Quantity, "rpm", 1.0, 0.0),
    ("MJ", FactKind::Quantity, "J", 1e6, 0.0),
    ("kJ", FactKind::Quantity, "J", 1000.0, 0.0),
    ("焦耳", FactKind::Quantity, "J", 1.0, 0.0),
    ("J", FactKind::Quantity, "J", 1.0, 0.0),
    ("N·m", FactKind::Quantity, "N·m", 1.0, 0.0),
    ("牛米", FactKind::Quantity, "N·m", 1.0, 0.0),
    // time
    ("years", FactKind::Quantity, "year", 1.0, 0.0),
    ("year", FactKind::Quantity, "year", 1.0, 0.0),
    ("yrs", FactKind::Quantity, "year", 1.0, 0.0),
    ("yr", FactKind::Quantity, "year", 1.0, 0.0),
    ("年", FactKind::Quantity, "year", 1.0, 0.0),
    ("months", FactKind::Quantity, "month", 1.0, 0.0),
    ("month", FactKind::Quantity, "month", 1.0, 0.0),
    ("个月", FactKind::Quantity, "month", 1.0, 0.0),
    ("月", FactKind::Quantity, "month", 1.0, 0.0),
    ("days", FactKind::Quantity, "day", 1.0, 0.0),
    ("day", FactKind::Quantity, "day", 1.0, 0.0),
    ("天", FactKind::Quantity, "day", 1.0, 0.0),
    ("hours", FactKind::Quantity, "hour", 1.0, 0.0),
    ("hour", FactKind::Quantity, "hour", 1.0, 0.0),
    ("hrs", FactKind::Quantity, "hour", 1.0, 0.0),
    ("hr", FactKind::Quantity, "hour", 1.0, 0.0),
    ("小时", FactKind::Quantity, "hour", 1.0, 0.0),
    ("h", FactKind::Quantity, "hour", 1.0, 0.0),
    ("minutes", FactKind::Quantity, "minute", 1.0, 0.0),
    ("minute", FactKind::Quantity, "minute", 1.0, 0.0),
    ("mins", FactKind::Quantity, "minute", 1.0, 0.0),
    ("min", FactKind::Quantity, "minute", 1.0, 0.0),
    ("分钟", FactKind::Quantity, "minute", 1.0, 0.0),
    ("seconds", FactKind::Quantity, "second", 1.0, 0.0),
    ("second", FactKind::Quantity, "second", 1.0, 0.0),
    ("secs", FactKind::Quantity, "second", 1.0, 0.0),
    ("sec", FactKind::Quantity, "second", 1.0, 0.0),
    ("秒", FactKind::Quantity, "second", 1.0, 0.0),
];

/// (spelling, canonical currency). ¥/元 read as CNY — see the
/// module note; yen must be spelled JPY/日元 to read as JPY.
const CURRENCIES: &[(&str, &str)] = &[
    ("人民币", "CNY"),
    ("美元", "USD"),
    ("欧元", "EUR"),
    ("英镑", "GBP"),
    ("日元", "JPY"),
    ("港元", "HKD"),
    ("韩元", "KRW"),
    ("dollars", "USD"),
    ("dollar", "USD"),
    ("euros", "EUR"),
    ("euro", "EUR"),
    ("yuan", "CNY"),
    ("CNY", "CNY"),
    ("RMB", "CNY"),
    ("USD", "USD"),
    ("EUR", "EUR"),
    ("GBP", "GBP"),
    ("JPY", "JPY"),
    ("HKD", "HKD"),
    ("KRW", "KRW"),
    ("元", "CNY"),
    ("¥", "CNY"),
    ("￥", "CNY"),
    ("$", "USD"),
    ("€", "EUR"),
    ("£", "GBP"),
    ("₹", "INR"),
    ("₽", "RUB"),
];

const MONTHS: &[(&str, u32)] = &[
    ("january", 1),
    ("february", 2),
    ("march", 3),
    ("april", 4),
    ("may", 5),
    ("june", 6),
    ("july", 7),
    ("august", 8),
    ("september", 9),
    ("october", 10),
    ("november", 11),
    ("december", 12),
    ("sept", 9),
    ("jan", 1),
    ("feb", 2),
    ("mar", 3),
    ("apr", 4),
    ("jun", 6),
    ("jul", 7),
    ("aug", 8),
    ("sep", 9),
    ("oct", 10),
    ("nov", 11),
    ("dec", 12),
];

/// Extract every checkable fact from one page's plain text
/// (e.g. `crate::text::slide_full_text` output), in page order.
pub fn extract_facts(text: &str) -> Vec<Fact> {
    let mut sc = Scanner::new(text);
    extract_dates(&mut sc);
    extract_dimension_groups(&mut sc);
    extract_prices(&mut sc);
    extract_percent_prefix(&mut sc);
    extract_quantities(&mut sc);
    extract_chinese_quantities(&mut sc);
    extract_models(&mut sc);
    extract_bare_numbers(&mut sc);
    sc.facts.sort_by_key(|(start, _)| *start);
    sc.facts.into_iter().map(|(_, f)| f).collect()
}

fn digits_at(chars: &[char], i: usize, max: usize) -> Option<(u32, usize)> {
    let mut j = i;
    let mut v: u32 = 0;
    while j < chars.len() && j - i < max && chars[j].is_ascii_digit() {
        v = v * 10 + (chars[j] as u32 - '0' as u32);
        j += 1;
    }
    if j == i {
        None
    } else {
        Some((v, j))
    }
}

fn valid_ymd(y: u32, m: u32, d: u32) -> bool {
    (1900..=2100).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

fn extract_dates(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut i = 0;
    while i < n {
        if sc.consumed[i] {
            i += 1;
            continue;
        }
        // YYYY[-/.]M[-/.]D and YYYY年M月[D日]
        if sc.chars[i].is_ascii_digit()
            && !sc
                .chars
                .get(i.wrapping_sub(1))
                .is_some_and(|c| c.is_ascii_digit())
        {
            if let Some((y, j)) = digits_at(&sc.chars, i, 4) {
                if j - i == 4 && (1900..=2100).contains(&y) {
                    // separator form
                    if matches!(sc.chars.get(j), Some('-' | '/' | '.')) {
                        let sep = sc.chars[j];
                        if let Some((m, k)) = digits_at(&sc.chars, j + 1, 2) {
                            if sc.chars.get(k) == Some(&sep) {
                                if let Some((d, e)) = digits_at(&sc.chars, k + 1, 2) {
                                    if valid_ymd(y, m, d) && sc.free(i, e) {
                                        sc.push(
                                            i,
                                            e,
                                            FactKind::Date,
                                            format!("{y:04}-{m:02}-{d:02}"),
                                            None,
                                            Vec::new(),
                                            "",
                                        );
                                        i = e;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    // Chinese form
                    if sc.chars.get(j) == Some(&'年') {
                        if let Some((m, k)) = digits_at(&sc.chars, j + 1, 2) {
                            if sc.chars.get(k) == Some(&'月') && (1..=12).contains(&m) {
                                let mut e = k + 1;
                                let mut norm = format!("{y:04}-{m:02}");
                                if let Some((d, e2)) = digits_at(&sc.chars, e, 2) {
                                    if sc.chars.get(e2) == Some(&'日') && valid_ymd(y, m, d) {
                                        e = e2 + 1;
                                        norm = format!("{y:04}-{m:02}-{d:02}");
                                    }
                                }
                                if sc.free(i, e) {
                                    sc.push(i, e, FactKind::Date, norm, None, Vec::new(), "");
                                    i = e;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
            // M月D日 (no year)
            if let Some((m, j)) = digits_at(&sc.chars, i, 2) {
                if sc.chars.get(j) == Some(&'月') && (1..=12).contains(&m) {
                    if let Some((d, k)) = digits_at(&sc.chars, j + 1, 2) {
                        if sc.chars.get(k) == Some(&'日') && (1..=31).contains(&d) {
                            let e = k + 1;
                            if sc.free(i, e) {
                                sc.push(
                                    i,
                                    e,
                                    FactKind::Date,
                                    format!("--{m:02}-{d:02}"),
                                    None,
                                    Vec::new(),
                                    "",
                                );
                                i = e;
                                continue;
                            }
                        }
                    }
                }
            }
            // D Month YYYY
            if let Some((d, j)) = digits_at(&sc.chars, i, 2) {
                let k = sc.skip_spaces(j);
                if k > j && (1..=31).contains(&d) {
                    let mut done = false;
                    for (name, m) in MONTHS {
                        if let Some(e1) = sc.word_at_ci(k, name) {
                            let k2 = sc.skip_spaces(e1);
                            if let Some((y, e)) = digits_at(&sc.chars, k2, 4) {
                                if e - k2 == 4 && valid_ymd(y, *m, d) && sc.free(i, e) {
                                    sc.push(
                                        i,
                                        e,
                                        FactKind::Date,
                                        format!("{y:04}-{m:02}-{d:02}"),
                                        None,
                                        Vec::new(),
                                        "",
                                    );
                                    i = e;
                                    done = true;
                                    break;
                                }
                            }
                        }
                    }
                    // `i` now sits at the date's end, which may be
                    // the end of the text — never index by it here.
                    if done {
                        continue;
                    }
                }
            }
        }
        // Month D[,] YYYY / Month YYYY
        if sc.chars[i].is_ascii_alphabetic()
            && !sc
                .chars
                .get(i.wrapping_sub(1))
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            let mut done = false;
            for (name, m) in MONTHS {
                let Some(e1) = sc.word_at_ci(i, name) else {
                    continue;
                };
                let k = sc.skip_spaces(e1);
                if k == e1 {
                    continue;
                }
                // Month D, YYYY
                if let Some((d, j)) = digits_at(&sc.chars, k, 2) {
                    let mut k2 = j;
                    if sc.chars.get(k2) == Some(&',') {
                        k2 += 1;
                    }
                    let k2 = sc.skip_spaces(k2);
                    if let Some((y, e)) = digits_at(&sc.chars, k2, 4) {
                        if e - k2 == 4 && valid_ymd(y, *m, d) && sc.free(i, e) {
                            sc.push(
                                i,
                                e,
                                FactKind::Date,
                                format!("{y:04}-{m:02}-{d:02}"),
                                None,
                                Vec::new(),
                                "",
                            );
                            i = e;
                            done = true;
                            break;
                        }
                    }
                }
                // Month YYYY
                if let Some((y, e)) = digits_at(&sc.chars, k, 4) {
                    if e - k == 4 && (1900..=2100).contains(&y) && sc.free(i, e) {
                        sc.push(
                            i,
                            e,
                            FactKind::Date,
                            format!("{y:04}-{m:02}"),
                            None,
                            Vec::new(),
                            "",
                        );
                        i = e;
                        done = true;
                        break;
                    }
                }
            }
            if done {
                continue;
            }
        }
        i += 1;
    }
}

/// Dimension pairs/triples: `1200×800×600mm`, `47.2 x 31.5 in`,
/// `1920×1080`. Legs convert to mm when a unit is written.
fn extract_dimension_groups(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut i = 0;
    while i < n {
        if sc.consumed[i]
            || !sc.chars[i].is_ascii_digit()
            || sc
                .chars
                .get(i.wrapping_sub(1))
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            i += 1;
            continue;
        }
        let Some((first, mut j)) = parse_number(&sc.chars, i) else {
            i += 1;
            continue;
        };
        let mut legs = vec![first];
        let mut end = j;
        loop {
            let k = sc.skip_spaces(j);
            if !matches!(sc.chars.get(k), Some('×' | 'x' | 'X' | '*')) {
                break;
            }
            // An 'x' glued to letters is a model, not a separator.
            let k2 = sc.skip_spaces(k + 1);
            match parse_number(&sc.chars, k2) {
                Some((v, e)) if sc.chars.get(k2).is_some_and(|c| c.is_ascii_digit()) => {
                    legs.push(v);
                    j = e;
                    end = e;
                    if legs.len() >= 4 {
                        break;
                    }
                }
                _ => break,
            }
        }
        if legs.len() < 2 {
            i += 1;
            continue;
        }
        // Optional dimension unit after the last leg.
        let k = sc.skip_spaces(end);
        let mut factor = 1.0;
        let mut unit = "×n";
        let mut e = end;
        let mut units: Vec<_> = UNITS
            .iter()
            .filter(|u| u.1 == FactKind::Dimension)
            .collect();
        units.sort_by_key(|u| std::cmp::Reverse(u.0.chars().count()));
        for u in units {
            if let Some(e2) = sc.word_at(k, u.0) {
                factor = u.3;
                unit = "mm×n";
                e = e2;
                break;
            }
        }
        if sc.free(i, e) {
            let values: Vec<f64> = legs.iter().map(|v| v * factor).collect();
            let norm = values
                .iter()
                .map(|v| fmt_value(*v))
                .collect::<Vec<_>>()
                .join("×");
            let norm = if unit == "mm×n" {
                format!("{norm} mm")
            } else {
                norm
            };
            sc.push(i, e, FactKind::Dimension, norm, None, values, unit);
            i = e;
        } else {
            i += 1;
        }
    }
}

fn extract_prices(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut currencies: Vec<_> = CURRENCIES.iter().collect();
    currencies.sort_by_key(|c| std::cmp::Reverse(c.0.chars().count()));
    let mut i = 0;
    while i < n {
        if sc.consumed[i] {
            i += 1;
            continue;
        }
        // Currency before the number: ¥1.2万 / USD 12k / $1,200
        let mut done = false;
        for (spelling, code) in &currencies {
            let Some(e1) = sc.word_at(i, spelling) else {
                continue;
            };
            let k = sc.skip_spaces(e1);
            if let Some((v, e2)) = parse_number(&sc.chars, k) {
                let (mag, e) = magnitude(&sc.chars, e2, true);
                if sc.free(i, e) {
                    let value = v * mag;
                    sc.push(
                        i,
                        e,
                        FactKind::Price,
                        format!("{code} {}", fmt_value(value)),
                        Some(value),
                        Vec::new(),
                        code,
                    );
                    i = e;
                    done = true;
                }
            }
            break;
        }
        if done {
            continue;
        }
        // Number before the currency: 12000元 / 1.2万元 / 100 USD
        if sc.chars[i].is_ascii_digit()
            && !sc
                .chars
                .get(i.wrapping_sub(1))
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            if let Some((v, e1)) = parse_number(&sc.chars, i) {
                let (mag, e2) = magnitude(&sc.chars, e1, false);
                let k = sc.skip_spaces(e2);
                for (spelling, code) in &currencies {
                    if let Some(e) = sc.word_at(k, spelling) {
                        if sc.free(i, e) {
                            let value = v * mag;
                            sc.push(
                                i,
                                e,
                                FactKind::Price,
                                format!("{code} {}", fmt_value(value)),
                                Some(value),
                                Vec::new(),
                                code,
                            );
                            i = e;
                            done = true;
                        }
                        break;
                    }
                }
            }
        }
        if !done {
            i += 1;
        }
    }
}

/// 百分之九十五 / 百分之95 — percent written prefix-style.
fn extract_percent_prefix(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut i = 0;
    while i + 3 <= n {
        if !sc.consumed[i] && sc.word_at(i, "百分之").is_some() {
            let k = i + 3;
            let parsed = parse_number(&sc.chars, k).or_else(|| parse_chinese_number(&sc.chars, k));
            if let Some((v, e)) = parsed {
                if sc.free(i, e) {
                    sc.push(
                        i,
                        e,
                        FactKind::Quantity,
                        format!("{} %", fmt_value(v)),
                        Some(v),
                        Vec::new(),
                        "%",
                    );
                    i = e;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn extract_quantities(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut units: Vec<_> = UNITS.iter().collect();
    units.sort_by_key(|u| std::cmp::Reverse(u.0.chars().count()));
    let mut i = 0;
    while i < n {
        if sc.consumed[i]
||!(sc.chars[i].is_ascii_digit()
|| (sc.chars[i] == '-'
&& sc.chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())))
// A number glued to a letter is a model's innards
// (WH2000), not a quantity — models take it later.
|| sc
.chars
.get(i.wrapping_sub(1))
.is_some_and(|c| c.is_ascii_alphabetic())
        {
            i += 1;
            continue;
        }
        let Some((v, e1)) = parse_number(&sc.chars, i) else {
            i += 1;
            continue;
        };
        let (mag, e2) = magnitude(&sc.chars, e1, false);
        let mut k = sc.skip_spaces(e2);
        // Hyphenated unit adjectives: 3-year warranty, 48-volt.
        if sc.chars.get(k) == Some(&'-')
            && sc.chars.get(k + 1).is_some_and(|c| c.is_ascii_alphabetic())
        {
            k += 1;
        }
        let mut done = false;
        for u in &units {
            if let Some(e) = sc.word_at(k, u.0) {
                if sc.free(i, e) {
                    let value = v * mag * u.3 + u.4;
                    sc.push(
                        i,
                        e,
                        u.1,
                        format!("{} {}", fmt_value(value), u.2),
                        Some(value),
                        Vec::new(),
                        u.2,
                    );
                    i = e;
                    done = true;
                }
                break;
            }
        }
        if done {
            continue;
        }
        // Magnitude with no unit （年产1.2万台）: the scaled bare
        // number, so "12,000 units" on the other side matches.
        if mag != 1.0 && sc.free(i, e2) {
            let value = v * mag;
            sc.push(
                i,
                e2,
                FactKind::Quantity,
                fmt_value(value),
                Some(value),
                Vec::new(),
                "",
            );
            i = e2;
            continue;
        }
        i += 1;
    }
}

/// Chinese-numeral quantities: 三年质保， 五千瓦， 三万台. Only
/// fires when a known unit (or 元/台/套） follows immediately,
/// so 一些/一般 never become facts.
fn extract_chinese_quantities(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut units: Vec<_> = UNITS
        .iter()
        .filter(|u| u.0.chars().any(|c| !c.is_ascii()))
        .collect();
    units.sort_by_key(|u| std::cmp::Reverse(u.0.chars().count()));
    let mut i = 0;
    while i < n {
        if sc.consumed[i] || !is_chinese_numeral(sc.chars[i]) {
            i += 1;
            continue;
        }
        let Some((v, e1)) = parse_chinese_number(&sc.chars, i) else {
            i += 1;
            continue;
        };
        let mut done = false;
        // Price: 三万元 (the 万 is inside the numeral parse).
        if sc.chars.get(e1) == Some(&'元') && sc.free(i, e1 + 1) {
            sc.push(
                i,
                e1 + 1,
                FactKind::Price,
                format!("CNY {}", fmt_value(v)),
                Some(v),
                Vec::new(),
                "CNY",
            );
            i = e1 + 1;
            continue;
        }
        for u in &units {
            if let Some(e) = sc.word_at(e1, u.0) {
                if sc.free(i, e) {
                    let value = v * u.3 + u.4;
                    sc.push(
                        i,
                        e,
                        u.1,
                        format!("{} {}", fmt_value(value), u.2),
                        Some(value),
                        Vec::new(),
                        u.2,
                    );
                    i = e;
                    done = true;
                }
                break;
            }
        }
        if done {
            continue;
        }
        // Count words: 三万台 = 30000 bare.
        if matches!(sc.chars.get(e1), Some('台' | '套' | '件')) && sc.free(i, e1 + 1) {
            sc.push(
                i,
                e1 + 1,
                FactKind::Quantity,
                fmt_value(v),
                Some(v),
                Vec::new(),
                "",
            );
            i = e1 + 1;
            continue;
        }
        i += 1;
    }
}

fn is_chinese_numeral(c: char) -> bool {
    matches!(
        c,
        '零' | '一'
            | '二'
            | '两'
            | '三'
            | '四'
            | '五'
            | '六'
            | '七'
            | '八'
            | '九'
            | '十'
            | '百'
            | '千'
            | '万'
            | '亿'
    )
}

/// Parse a Chinese numeral （三万五千， 一点五， 十二） at `i`.
fn parse_chinese_number(chars: &[char], i: usize) -> Option<(f64, usize)> {
    fn digit(c: char) -> Option<f64> {
        Some(match c {
            '零' => 0.0,
            '一' => 1.0,
            '二' | '两' => 2.0,
            '三' => 3.0,
            '四' => 4.0,
            '五' => 5.0,
            '六' => 6.0,
            '七' => 7.0,
            '八' => 8.0,
            '九' => 9.0,
            _ => return None,
        })
    }
    let mut j = i;
    let mut total = 0.0f64; // completed 万/亿 sections
    let mut section = 0.0f64; // current <万 section
    let mut pending: Option<f64> = None; // digit awaiting its unit
    let mut any = false;
    while let Some(&c) = chars.get(j) {
        if let Some(d) = digit(c) {
            pending = Some(d);
            any = true;
            j += 1;
        } else if matches!(c, '十' | '百' | '千') {
            let unit = match c {
                '十' => 10.0,
                '百' => 100.0,
                _ => 1000.0,
            };
            section += pending.take().unwrap_or(1.0) * unit;
            any = true;
            j += 1;
        } else if matches!(c, '万' | '亿') {
            let unit = if c == '万' { 1e4 } else { 1e8 };
            let base = section + pending.take().unwrap_or(0.0);
            total += if base == 0.0 { unit } else { base * unit };
            section = 0.0;
            any = true;
            j += 1;
        } else if c == '点' {
            // Decimal tail: 一点五 = 1.5
            let mut frac = 0.0;
            let mut scale = 0.1;
            let mut k = j + 1;
            while let Some(d) = chars.get(k).and_then(|c| digit(*c)) {
                frac += d * scale;
                scale /= 10.0;
                k += 1;
            }
            if k == j + 1 {
                break;
            }
            let value = total + section + pending.take().unwrap_or(0.0) + frac;
            return Some((value, k));
        } else {
            break;
        }
    }
    if !any {
        return None;
    }
    Some((total + section + pending.unwrap_or(0.0), j))
}

/// Model numbers: alphanumeric tokens mixing letters and
/// digits (WH-2000Pro, LFP280, X1). Separators fold away for
/// comparison (WH-2000 = WH2000); case folds too.
fn extract_models(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut i = 0;
    while i < n {
        if sc.consumed[i] || !sc.chars[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n {
            let c = sc.chars[j];
            if c.is_ascii_alphanumeric() {
                j += 1;
            } else if matches!(c, '-' | '_' | '.' | '/')
                && sc
                    .chars
                    .get(j + 1)
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                && j > i
            {
                j += 1;
            } else {
                break;
            }
        }
        let token: Vec<char> = sc.chars[i..j].to_vec();
        let letters = token.iter().filter(|c| c.is_ascii_alphabetic()).count();
        let digits = token.iter().filter(|c| c.is_ascii_digit()).count();
        if letters >= 1 && digits >= 1 && letters + digits >= 2 && sc.free(i, j) {
            let normalized: String = token
                .iter()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_uppercase();
            sc.push(i, j, FactKind::Model, normalized, None, Vec::new(), "");
        }
        i = j.max(i + 1);
    }
}

/// Whatever numbers remain: bare counts, chapter numbers,
/// years without a date around them. They still have to
/// survive translation, so they report like everything else.
fn extract_bare_numbers(sc: &mut Scanner) {
    let n = sc.chars.len();
    let mut i = 0;
    while i < n {
        if sc.consumed[i]
            || !sc.chars[i].is_ascii_digit()
            || sc
                .chars
                .get(i.wrapping_sub(1))
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '.')
        {
            i += 1;
            continue;
        }
        match parse_number(&sc.chars, i) {
            Some((v, e)) if sc.free(i, e) => {
                sc.push(
                    i,
                    e,
                    FactKind::Quantity,
                    fmt_value(v),
                    Some(v),
                    Vec::new(),
                    "",
                );
                i = e;
            }
            _ => i += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(src: &str, dst: &str) -> bool {
        compare_texts(src, dst).is_clean()
    }

    #[test]
    fn power_units_convert_across_languages() {
        assert!(clean("额定功率 1.5kW", "Rated power 1500 W"));
        assert!(clean("功率五千瓦", "Power 5 kW"));
        assert!(clean("1,5 kW", "1500瓦"));
        assert!(!clean("额定功率 2000W", "Rated power 2500 W"));
    }

    #[test]
    fn voltage_and_capacity() {
        assert!(clean(
            "电压 48V，容量 280Ah",
            "Voltage 48 V, capacity 280000 mAh"
        ));
        assert!(clean("高压 1.5kV", "1.5 千伏"));
        assert!(!clean("电压 48V", "Voltage 51.2 V"));
    }

    #[test]
    fn price_magnitudes_and_currencies() {
        assert!(clean("售价 ¥1.2万", "Price CNY 12,000"));
        assert!(clean("售价三万元", "Price 30000 yuan"));
        assert!(clean("$12k", "USD 12000"));
        assert!(!clean("售价 ¥12000", "Price $12000"));
        assert!(!clean("售价 ¥1.2万", "Price CNY 1.5万"));
    }

    #[test]
    fn dates_in_every_written_form() {
        assert!(clean("发布于2026年12月19日", "Released Dec 19, 2026"));
        assert!(clean("2026年12月19日", "19 Dec 2026"));
        assert!(clean("2026-12-19", "19 December 2026"));
        assert!(clean("2026/12/19", "2026.12.19"));
        assert!(clean("2026年12月", "December 2026"));
        // D Month YYYY running to the very end of the text (and
        // a second one after it) must not index past the end.
        assert!(clean(
            "2026年12月19日至2026年12月20日",
            "19 Dec 2026 to 20 Dec 2026"
        ));
        assert!(!clean("2026年12月19日", "Dec 20, 2026"));
    }

    #[test]
    fn dimensions_triples_and_singles() {
        assert!(clean("尺寸 1200×800×600mm", "Size 120×80×60 cm"));
        assert!(clean("长 2.54cm", "Length 1 inch"));
        assert!(clean("分辨率 1920×1080", "Resolution 1920x1080"));
        assert!(!clean("尺寸 1200×800×600mm", "Size 1200×800×650 mm"));
    }

    #[test]
    fn model_numbers_fold_separators_and_case() {
        assert!(clean("型号 WH-2000Pro", "Model wh2000pro"));
        assert!(clean("LFP280 电芯", "LFP-280 cells"));
        assert!(!clean("型号 WH-2000", "Model WH-2500"));
    }

    #[test]
    fn quantities_percent_time_temperature_mass() {
        assert!(clean("效率百分之九十五", "Efficiency 95%"));
        assert!(clean("质保三年", "3-year warranty"));
        assert!(clean("工作温度 -10°C 至 55°C", "Operating -10°C to 55°C"));
        assert!(clean("32°F", "0°C"));
        assert!(clean("重量 1.2吨", "Weight 1200 kg"));
        assert!(clean("年产三万台", "30,000 units a year"));
    }

    #[test]
    fn changed_missing_extra_are_named() {
        let r = compare_texts("功率 2000W 电压 48V", "Power 2500 W");
        assert_eq!(r.diffs.len(), 2);
        assert!(r.diffs.iter().any(|d| d.kind == FactKind::Power
            && d.diff == DiffKind::Changed
            && d.source.as_ref().unwrap().raw.contains("2000")
            && d.target.as_ref().unwrap().raw.contains("2500")));
        assert!(r
            .diffs
            .iter()
            .any(|d| d.kind == FactKind::Voltage && d.diff == DiffKind::Missing));
        let r2 = compare_texts("功率 2000W", "Power 2000 W, 48 V");
        assert!(r2
            .diffs
            .iter()
            .any(|d| d.diff == DiffKind::Extra && d.kind == FactKind::Voltage));
    }

    #[test]
    fn duplicates_count_as_multiset() {
        assert!(clean("2000W 与 2000W", "2000 W and 2000 W"));
        assert!(!clean("2000W 与 2000W", "one 2000 W"));
    }

    #[test]
    fn fullwidth_and_thousands_separators() {
        assert!(clean("功率２０００Ｗ", "Power 2,000 W"));
        assert!(clean("型号ＷＨ－２０００", "Model WH-2000"));
        assert!(clean("价格 1,200,000元", "CNY 1200000"));
    }

    #[test]
    fn bare_numbers_and_context_ride_along() {
        let facts = extract_facts("第 3 章 共 12 页");
        assert_eq!(facts.len(), 2);
        assert!(facts[0].context.contains("第 3 章"));
        assert!(!clean("共 12 页", "13 pages in total"));
    }

    #[test]
    fn report_text_names_both_pages() {
        let r = compare_texts("电压 48V", "Voltage 51.2 V");
        let text = r.to_text_zh("中文版 第3页", "English p.3");
        assert!(text.contains("中文版 第3页"));
        assert!(text.contains("电压"));
        assert!(text.contains("数值不一致"));
        assert!(!r.is_clean());
        assert!(compare_texts("48V", "48 V")
            .summary_zh()
            .contains("数字一致"));
    }

    #[test]
    fn empty_and_numberless_pages_are_clean() {
        assert!(clean("", ""));
        assert!(clean("欢迎参观", "Welcome"));
    }
}
