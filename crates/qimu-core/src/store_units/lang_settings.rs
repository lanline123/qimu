//! Language SETTINGS access (neutral home, phase-6 line R0):
//! the configured content-language list, the single global
//! content-language preference and the base-language order —
//! the three independent language systems of the 2026-12-06
//! language spec, read by the canonical resolver
//! (module_model.rs) as much as by the old model. Split out
//! of `store_units/lang.rs`, whose remaining body is the old
//! version-language machinery (USE_SEL markers, explicit
//! language mounts, per-version relabel, page language
//! moves). Methods are byte-identical; no call site changes.

use super::*;

impl Store {
    // ---------------- language marking (user ruling 2026-12-01) ----------------

    /// The configured content-language codes: the `languages`
    /// setting stores display names (["中文", "英语", "日语"] by
    /// default); rendition `lang` values are codes, normalized
    /// with the same table the import path uses (import.rs's
    /// file-private `lang_code_of`, mirrored here the way the
    /// server keeps its own copy in routes_ai.rs). This list is
    /// the ONLY legal target set for language marking — the
    /// same list #105's language modules are built from.
    pub(crate) fn configured_lang_codes(&self) -> Vec<String> {
        let raw = self
            .get_setting("languages")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
        let mut codes: Vec<String> = Vec::new();
        for name in &raw {
            let code = match name.trim() {
                "中文" | "简体中文" => "zh".to_string(),
                "英语" | "英文" => "en".to_string(),
                "日语" | "日文" => "ja".to_string(),
                other => other.to_string(),
            };
            if !code.is_empty() && !codes.contains(&code) {
                codes.push(code);
            }
        }
        codes
    }

    /// The CONTENT-LANGUAGE PREFERENCE (language spec
    /// 2026-12-06 §二.2, line L1): the ONE global statement
    /// of which language the user wants content presented
    /// in. It is a single-value setting of its own
    /// (`content_language`, one code). Before line L1 the
    /// preference was DEFINED as the content list's head,
    /// so a toolbar pick had to reorder the whole list
    /// (the "promotion" the spec forbids: the list's order
    /// also feeds the old model's presentation derivations,
    /// so one pick silently re-ranked them all). The stored
    /// preference, verbatim: None when no pick was ever
    /// written to this library.
    pub fn content_language_preference(&self) -> Option<String> {
        let raw = self.get_setting("content_language").ok().flatten()?;
        let code = crate::store::lang_code_of(raw.trim());
        if code.is_empty() {
            None
        } else {
            Some(code)
        }
    }

    /// The effective content-language preference: the
    /// stored preference when one stands; before the first
    /// write, the content list's head — the very value the
    /// preference was defined to be before it became its
    /// own setting, so an upgraded library presents exactly
    /// what it presented before. An initial value, not a
    /// live binding: a later list reorder does NOT move an
    /// already-written preference, and the read never
    /// writes anything back.
    pub fn content_language(&self) -> String {
        if let Some(code) = self.content_language_preference() {
            return code;
        }
        self.configured_lang_codes()
            .into_iter()
            .next()
            .unwrap_or_default()
    }

    /// Write the content-language preference (the toolbar
    /// Swap pick and the settings card's 设为偏好 land
    /// here, through the settings content-language route).
    /// The write touches the `content_language` setting
    /// ONLY — never the content list's order, never the
    /// base-language table: the three language systems
    /// stay independent (spec §二). The code is normalized
    /// with the shared table; an empty code is refused. A
    /// code outside the content list is stored as picked:
    /// the preference is the user's statement and stands
    /// even if the list later loses the language
    /// (resolution falls back per version; the pick itself
    /// is never rewritten by a fallback).
    pub fn set_content_language(&self, code: &str) -> SResult<String> {
        let code = crate::store::lang_code_of(code.trim());
        if code.is_empty() {
            return Err("内容语言偏好不能为空".into());
        }
        self.set_setting("content_language", &code)?;
        Ok(code)
    }

    /// The stored base-language order, verbatim (codes):
    /// the `base_languages` setting, a JSON list written
    /// only by `set_base_lang_order` / `sync_base_languages`.
    /// None when the setting was never written (a library
    /// predating the base table) or does not parse.
    fn stored_base_lang_order(&self) -> Option<Vec<String>> {
        let raw = self.get_setting("base_languages").ok().flatten()?;
        let parsed: Vec<String> = serde_json::from_str(&raw).ok()?;
        let mut out: Vec<String> = Vec::new();
        for c in &parsed {
            let code = crate::store::lang_code_of(c);
            if !code.is_empty() && !out.contains(&code) {
                out.push(code);
            }
        }
        Some(out)
    }

    /// The BASE-LANGUAGE order (基准语言独立排序， user
    /// ruling 2026-12-05 01:37): a ranking SEPARATE from
    /// the content-language priority (`configured_lang_codes`),
    /// stored under its own setting, untouched by the
    /// toolbar preference pick and by content-list reorders.
    /// It governs ONE
    /// thing: which member of an entry's explicit binding
    /// set is the set's base version — the fallback an
    /// entry presents (with the missing-translation mark)
    /// when the set holds no member in the presentation
    /// language. It never feeds the in-use three-key
    /// derivation. The read is self-completing: the stored
    /// order first, then any configured content language
    /// the stored table does not name yet, in the content
    /// list's own standing order — so a language that
    /// entered the content list through any door reads as
    /// the table's last rank even before a sync persists
    /// it there. The completion is a read-side convenience
    /// only and writes nothing; and the order it completes
    /// from is the list's standing order, NOT the
    /// content-language preference — since line L1 the
    /// preference is a separate single-value setting
    /// (`content_language`) that this read never consults,
    /// and no preference write ever reorders the content
    /// list or this table.
    pub fn base_lang_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(stored) = self.stored_base_lang_order() {
            for c in stored {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        for c in self.configured_lang_codes() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    /// Store the base-language order (the settings card's
    /// drag save): codes only, deduplicated, in the given
    /// order. The list is the ranking and nothing else —
    /// membership in the content list is neither required
    /// nor checked here (a language removed from the
    /// content list keeps its rank harmlessly; the read
    /// side only ever ranks set members, which are real
    /// versions' languages).
    pub fn set_base_lang_order(&self, codes: &[String]) -> SResult<()> {
        let mut clean: Vec<String> = Vec::new();
        for c in codes {
            let code = crate::store::lang_code_of(c);
            if !code.is_empty() && !clean.contains(&code) {
                clean.push(code);
            }
        }
        self.set_setting(
            "base_languages",
            &serde_json::to_string(&clean).unwrap_or_default(),
        )
    }

    /// Bring the stored base table up to date with the
    /// content-language list (新语言自动入表， user ruling
    /// 2026-12-05 01:37): every configured language the
    /// stored table lacks is appended at its END — the
    /// lowest base rank, never disturbing the order the
    /// user arranged — and the appended codes are returned
    /// so the caller can raise the one merged notice. A
    /// library with no stored table yet gets its initial
    /// table generated from the content list's standing
    /// order (the ruling's initial value) and reports NOTHING
    /// appended: the initial build is not a round of new
    /// languages. Idempotent.
    pub fn sync_base_languages(&self) -> SResult<Vec<String>> {
        let merged = self.base_lang_order();
        match self.stored_base_lang_order() {
            None => {
                self.set_base_lang_order(&merged)?;
                Ok(Vec::new())
            }
            Some(stored) => {
                let appended: Vec<String> = merged
                    .iter()
                    .filter(|c| !stored.contains(c))
                    .cloned()
                    .collect();
                if merged != stored {
                    self.set_base_lang_order(&merged)?;
                }
                Ok(appended)
            }
        }
    }
}

#[cfg(test)]
mod base_lang_order_tests {
    use super::*;

    fn temp_store(tag: &str) -> (Store, std::path::PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-base-lang-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    /// The settings base-language card's write must land in
    /// the very setting the resolver reads: the
    /// `base_languages` key holding a JSON list of codes,
    /// and `base_lang_order` must hand the written order
    /// back untouched (line P acceptance: write an order,
    /// read the same order back).
    #[test]
    fn base_lang_order_round_trips_through_the_setting() {
        let (store, root) = temp_store("roundtrip");
        let want: Vec<String> = vec!["en".into(), "zh".into(), "ja".into()];
        store.set_base_lang_order(&want).unwrap();
        let raw = store
            .get_setting("base_languages")
            .unwrap()
            .expect("the write landed in the base_languages setting");
        assert_eq!(raw, "[\"en\",\"zh\",\"ja\"]");
        assert_eq!(store.base_lang_order(), want);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A write normalizes display names to codes and
    /// deduplicates; the read side then completes the
    /// order with configured languages the table does not
    /// name (the default content list's ja here) — the
    /// stored value itself stays exactly what was written.
    #[test]
    fn base_lang_order_write_normalizes_and_read_completes() {
        let (store, root) = temp_store("normalize");
        store
            .set_base_lang_order(&["\u{82f1}\u{8bed}".into(), "en".into(), "zh".into()])
            .unwrap();
        let raw = store
            .get_setting("base_languages")
            .unwrap()
            .expect("the write landed in the base_languages setting");
        assert_eq!(raw, "[\"en\",\"zh\"]");
        assert_eq!(store.base_lang_order(), vec!["en", "zh", "ja"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Line L1: before any pick is written, the effective
    /// preference is the content list's head (the value the
    /// preference was defined to be) and the stored
    /// preference is absent.
    #[test]
    fn content_language_defaults_to_the_list_head() {
        let (store, root) = temp_store("pref-default");
        assert_eq!(store.content_language_preference(), None);
        assert_eq!(store.content_language(), "zh");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Line L1 initialization: a library whose content
    /// list was reordered under the old definition (its
    /// head is 英语） presents that head as its preference
    /// until a pick is written to the new key — the
    /// upgrade does not change what anyone sees.
    #[test]
    fn content_language_initializes_from_an_existing_list_head() {
        let (store, root) = temp_store("pref-init");
        store
            .set_setting("languages", "[\"英语\",\"中文\",\"日语\"]")
            .unwrap();
        assert_eq!(store.content_language_preference(), None);
        assert_eq!(store.content_language(), "en");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The preference write lands in its own setting ONLY:
    /// after it, the content list and the base table are
    /// byte-for-byte what they were. This is the promotion
    /// regression test — a toolbar pick used to rewrite
    /// the whole list order.
    #[test]
    fn content_language_write_touches_neither_list_nor_base_table() {
        let (store, root) = temp_store("pref-write");
        let list_before = store.get_setting("languages").unwrap();
        let base_before = store.get_setting("base_languages").unwrap();
        let stored = store.set_content_language("英语").unwrap();
        assert_eq!(stored, "en");
        assert_eq!(
            store.get_setting("content_language").unwrap(),
            Some("en".to_string())
        );
        assert_eq!(
            store.content_language_preference(),
            Some("en".to_string())
        );
        assert_eq!(store.content_language(), "en");
        assert_eq!(store.get_setting("languages").unwrap(), list_before);
        assert_eq!(store.get_setting("base_languages").unwrap(), base_before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An empty pick is refused and leaves no trace; and
    /// the base order's read completion follows the content
    /// list's standing order and does NOT move when the
    /// preference is written (the G-03 decoupling, pinned).
    #[test]
    fn content_language_rejects_empty_and_base_tail_ignores_the_preference() {
        let (store, root) = temp_store("pref-g03");
        assert!(store.set_content_language("").is_err());
        assert_eq!(store.content_language_preference(), None);
        store
            .set_setting("languages", "[\"英语\",\"中文\",\"日语\"]")
            .unwrap();
        store.set_base_lang_order(&["zh".into()]).unwrap();
        assert_eq!(store.base_lang_order(), vec!["zh", "en", "ja"]);
        store.set_content_language("ja").unwrap();
        assert_eq!(store.base_lang_order(), vec!["zh", "en", "ja"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
