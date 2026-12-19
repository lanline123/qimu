//! AI translation pipeline (§3.13): translate a fragment's text runs in
//! place — layout untouched, only <a:t> contents change — producing a
//! DRAFT rendition in the target language. Providers are pluggable: a
//! deterministic stub for development/tests, and an OpenAI-compatible
//! HTTP provider configured in settings (the product's only
//! internet-dependent feature). Glossary pairs are applied by the
//! provider prompt (real provider) or by substitution (stub), and
//! {{placeholders}} must survive translation untouched.
//!
//! Long decks are translated in chunks of at most
//! [`TRANSLATE_CHUNK_RUNS`] strings per provider call (one provider
//! request per chunk, progress reported after each), so a single
//! request never carries a whole deck's text. After every chunk the
//! glossary is *enforced* deterministically (see [`enforce_glossary`]):
//! a prescribed rendering the model dropped is repaired when the term
//! survives untranslated, and counted as unresolved — never silently
//! ignored — when it does not.

use crate::pptx::Package;
use crate::store::{SResult, Store};

/// One glossary pair: source term -> prescribed translation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GlossaryPair {
    pub src: String,
    pub dst: String,
}

/// The AI provider configuration, held in the store's
/// settings table under the four `ai_*` keys — the one
/// read/write form the client's local dispatcher, the
/// server's settings routes and the in-process translation
/// worker share (convergence batch 4, 2026-12-12; each seat
/// hand-rolled the same four keys before). `provider` is
/// normalized on load: an unset key reads as the standing
/// "stub" default, exactly as every seat's payload spelled
/// it. The plaintext key rides this struct only inside the
/// process that owns the store — payloads expose `has_key`
/// alone.
#[derive(Debug, Clone, Default)]
pub struct AiSettings {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
}

/// Why a stored configuration cannot build its translator —
/// the caller's own words render it (the client's seats are
/// localized; core stays language-free).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiProviderError {
    /// openai-compat with an empty endpoint / model / key.
    Incomplete,
    /// A provider name neither seat offers.
    Unknown(String),
}

impl AiSettings {
    pub fn load(store: &Store) -> Self {
        let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
        let provider = get("ai_provider");
        Self {
            provider: if provider.is_empty() {
                "stub".to_string()
            } else {
                provider
            },
            endpoint: get("ai_endpoint"),
            model: get("ai_model"),
            api_key: get("ai_api_key"),
        }
    }

    /// Write the configuration back: the provider always,
    /// the other three only when present — an absent field
    /// keeps the stored value (the key above all: a save
    /// that does not carry it never clears it).
    pub fn save(
        store: &Store,
        provider: &str,
        endpoint: Option<&str>,
        model: Option<&str>,
        api_key: Option<&str>,
    ) -> SResult<()> {
        store.set_setting("ai_provider", provider)?;
        if let Some(e) = endpoint {
            store.set_setting("ai_endpoint", e)?;
        }
        if let Some(m) = model {
            store.set_setting("ai_model", m)?;
        }
        if let Some(k) = api_key {
            store.set_setting("ai_api_key", k)?;
        }
        Ok(())
    }

    pub fn has_key(&self) -> bool {
        !self.api_key.is_empty()
    }

    /// A real provider fully configured — the status
    /// signal's predicate, one form for every seat.
    pub fn configured(&self) -> bool {
        Self::configured_parts(&self.provider, &self.endpoint, &self.model, self.has_key())
    }

    /// The same predicate over loose parts — a settings
    /// form judging its own fields, where the key itself is
    /// only known as set-or-not.
    pub fn configured_parts(provider: &str, endpoint: &str, model: &str, has_key: bool) -> bool {
        provider == "openai-compat" && !endpoint.is_empty() && !model.is_empty() && has_key
    }

    /// Assemble the configured provider: the stub for the
    /// standing default, the OpenAI-compatible client for a
    /// complete real configuration, an honest error
    /// otherwise (never a silent stub fallback for a
    /// half-configured real provider).
    pub fn build_translator(self) -> Result<Box<dyn Translator + Send>, AiProviderError> {
        match self.provider.as_str() {
            "openai-compat" => {
                if self.endpoint.is_empty() || self.api_key.is_empty() || self.model.is_empty() {
                    return Err(AiProviderError::Incomplete);
                }
                Ok(Box::new(OpenAiCompat::new(
                    self.endpoint,
                    self.api_key,
                    self.model,
                )))
            }
            "" | "stub" => Ok(Box::new(StubTranslator)),
            other => Err(AiProviderError::Unknown(other.to_string())),
        }
    }
}

/// The stored glossary pairs (the `glossary` settings key,
/// a JSON array of {src, dst}) — one read form for the
/// client's dispatcher, the server route and the
/// translation worker.
pub fn load_glossary(store: &Store) -> Vec<GlossaryPair> {
    store
        .get_setting("glossary")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_glossary(store: &Store, pairs: &[GlossaryPair]) -> SResult<()> {
    store.set_setting(
        "glossary",
        &serde_json::to_string(pairs).unwrap_or_default(),
    )
}

pub trait Translator {
    /// Translate a batch of strings; output must align 1:1 with input.
    fn translate(
        &self,
        texts: &[String],
        target_lang: &str,
        glossary: &[GlossaryPair],
    ) -> Result<Vec<String>, String>;
}

/// Most strings sent to a provider in one call. Slide runs and speaker
/// scripts are chunked to this size so long decks stay well inside
/// provider context / output limits and progress stays meaningful.
pub const TRANSLATE_CHUNK_RUNS: usize = 40;

/// Outcome of glossary enforcement over a set of translated strings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlossaryReport {
    /// Strings whose source contained a glossary term.
    pub checked: usize,
    /// Translations where the prescribed rendering was missing but the
    /// term survived untranslated and was substituted deterministically.
    pub repaired: usize,
    /// Translations where neither the prescribed rendering nor the
    /// source term survives (the model paraphrased the term away):
    /// counted so callers can surface them for human proofreading.
    pub unresolved: usize,
}

impl GlossaryReport {
    pub fn merge(&mut self, other: GlossaryReport) {
        self.checked += other.checked;
        self.repaired += other.repaired;
        self.unresolved += other.unresolved;
    }
}

/// Enforce the glossary on one translated string. For every pair whose
/// source term appears in the source string, the prescribed rendering
/// must appear in the translation; if the term instead survived
/// untranslated it is substituted in place (deterministic repair),
/// otherwise the miss is counted as unresolved.
pub fn enforce_glossary(
    source: &str,
    translated: &str,
    glossary: &[GlossaryPair],
) -> (String, GlossaryReport) {
    let mut out = translated.to_string();
    let mut rep = GlossaryReport::default();
    for g in glossary {
        if g.src.is_empty() || g.dst.is_empty() || !source.contains(&g.src) {
            continue;
        }
        rep.checked += 1;
        if out.contains(&g.dst) {
            continue;
        }
        if out.contains(&g.src) {
            out = out.replace(&g.src, &g.dst);
            rep.repaired += 1;
        } else {
            rep.unresolved += 1;
        }
    }
    (out, rep)
}

/// Translate a list of strings in chunks of [`TRANSLATE_CHUNK_RUNS`],
/// enforcing the glossary after each chunk and reporting progress as
/// (done, total) after each chunk. Output aligns 1:1 with input.
pub fn translate_texts_chunked(
    translator: &dyn Translator,
    texts: &[String],
    target_lang: &str,
    glossary: &[GlossaryPair],
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<String>, GlossaryReport), String> {
    let total = texts.len();
    let mut out: Vec<String> = Vec::with_capacity(total);
    let mut report = GlossaryReport::default();
    for chunk in texts.chunks(TRANSLATE_CHUNK_RUNS) {
        let part = translator.translate(chunk, target_lang, glossary)?;
        if part.len() != chunk.len() {
            return Err("翻译服务返回的条数与原文不一致".into());
        }
        for (src, dst) in chunk.iter().zip(part.iter()) {
            let (fixed, rep) = enforce_glossary(src, dst, glossary);
            report.merge(rep);
            out.push(fixed);
        }
        on_progress(out.len(), total);
    }
    if total == 0 {
        on_progress(0, 0);
    }
    Ok((out, report))
}

/// Development stub: applies glossary substitutions, then prefixes each
/// string with the target language tag. Deterministic — used until a
/// real provider is configured, and in tests.
pub struct StubTranslator;

impl Translator for StubTranslator {
    fn translate(
        &self,
        texts: &[String],
        target_lang: &str,
        glossary: &[GlossaryPair],
    ) -> Result<Vec<String>, String> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut out = t.clone();
                for g in glossary {
                    if !g.src.is_empty() {
                        out = out.replace(&g.src, &g.dst);
                    }
                }
                if out.trim().is_empty() {
                    out
                } else {
                    format!("[{}] {}", target_lang.to_uppercase(), out)
                }
            })
            .collect())
    }
}

/// OpenAI-compatible chat-completions provider, driven through the
/// craft-ai-integrations adapter layer (storytold/craft-ai-integrations
/// @db30646, MIT OR Apache-2.0; step 4 of design/组件接入台账.md): the
/// provider owns the HTTP call, request shaping and job lifecycle; this
/// struct only maps qimu's settings + translation prompt contract onto
/// its `text.complete` capability. The settings keys and the prompt /
/// JSON-array contract are unchanged from the previous hand-rolled ureq
/// implementation. (The ecosystem's AiClient/ToolDesk orchestration is
/// a desktop-launcher layer — shared store + OS keychain + consent —
/// and does not fit a headless caller; the adapter layer is the part
/// that replaces our provider code.)
///
/// This implementation lived in qimu-server until the AI-translation
/// localization (user ruling 2026-12-04, 甲案）: it now sits beside the
/// pipeline it serves so the client can execute translations in its
/// own process with a locally entered key; the server references this
/// same type for its organization-optional hosted path — one
/// implementation, two callers.
pub struct OpenAiCompat {
    endpoint: String, // base URL, e.g. https://api.openai.com
    api_key: String,
    model: String,
}

impl OpenAiCompat {
    pub fn new(endpoint: String, api_key: String, model: String) -> Self {
        Self {
            endpoint,
            api_key,
            model,
        }
    }

    /// One chat completion over the configured channel — the
    /// shared seat other AI features (smart assemble) reuse
    /// instead of hand-rolling a second provider call.
    pub fn chat_complete(&self, system: &str, user: &str) -> Result<String, String> {
        self.complete(system, user)
    }

    fn complete(&self, system: &str, user: &str) -> Result<String, String> {
        use craft_ai_core::{
            CapabilityId, CapabilitySpec, Features, InputRole, JobState, ModelId, ModelInfo,
            Payload, Provider, Request, SecretString,
        };
        // The configured model may be any OpenAI-compatible id, known to
        // the adapter's catalog or not: declare it as a chat model with
        // the same text.complete spec the catalog builds for known ids.
        let cap = CapabilityId::parse("text.complete").map_err(|e| e.to_string())?;
        let spec = CapabilitySpec::new(cap.clone())
            .accepting(InputRole::Prompt, 64)
            .requiring(InputRole::Prompt)
            .accepting(InputRole::Context, 64)
            .accepting(InputRole::System, 1)
            .with_features(Features {
                streaming: true,
                tools: true,
                structured_output: true,
            });
        let model_id =
            ModelId::new(self.model.clone()).map_err(|e| format!("模型名不合法：{e}"))?;
        let mut info = ModelInfo::new(model_id.clone(), self.model.clone());
        info.capabilities = vec![spec];
        // The settings field holds the service base (e.g.
        // https://api.openai.com); tolerate an admin pasting the
        // /v1-suffixed form instead of failing with /v1/v1 requests.
        let base = self.endpoint.trim().trim_end_matches('/');
        let base = base.strip_suffix("/v1").unwrap_or(base);
        let config = craft_ai_openai::OpenAiConfig::new(format!("{base}/v1"))
            .with_key(SecretString::new(self.api_key.clone()))
            .with_models(vec![info]);
        let provider = craft_ai_openai::OpenAiProvider::new(config)
            .map_err(|e| format!("翻译服务配置不合法：{e}"))?;
        let request = Request::new(cap)
            .with_input(InputRole::System, Payload::text(system))
            .with_input(InputRole::Prompt, Payload::text(user))
            .with_param("temperature", serde_json::json!(0.2));
        let job = provider
            .submit(&model_id, &request)
            .map_err(|e| format!("翻译服务请求失败：{e}"))?;
        // The adapter runs the request on its own worker; poll to a
        // terminal state (its request timeout bounds the wait). Poll
        // events are incremental: a plain chat reply arrives as
        // TextDelta events (a structured one as a JSON output), so the
        // text is accumulated across polls.
        let mut text = String::new();
        for _ in 0..6000 {
            let snap = provider
                .poll(&job)
                .map_err(|e| format!("翻译服务请求失败：{e}"))?;
            for ev in &snap.events {
                match ev {
                    craft_ai_core::Event::TextDelta { text: delta } => text.push_str(delta),
                    craft_ai_core::Event::Output(o) => match &o.payload {
                        Payload::Text { text: t } => text.push_str(t),
                        Payload::Inline { data, .. } => {
                            if let Ok(s) = std::str::from_utf8(data) {
                                text.push_str(s);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            match snap.state {
                JobState::Succeeded => {
                    if text.is_empty() {
                        return Err("翻译服务返回格式异常".into());
                    }
                    return Ok(text);
                }
                JobState::Failed { error } => {
                    return Err(format!("翻译服务请求失败：{error}"));
                }
                JobState::Cancelled => {
                    return Err("翻译服务请求失败：任务被取消".into());
                }
                _ => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
        Err("翻译服务请求失败：等待结果超时".into())
    }
}

impl Translator for OpenAiCompat {
    fn translate(
        &self,
        texts: &[String],
        target_lang: &str,
        glossary: &[GlossaryPair],
    ) -> Result<Vec<String>, String> {
        let gloss = glossary
            .iter()
            .map(|g| format!("{} -> {}", g.src, g.dst))
            .collect::<Vec<_>>()
            .join("; ");
        let system = format!(
            "You translate presentation slide text into {target_lang}. \
             Return ONLY a JSON array of strings with exactly the same length and order as the input array. \
             Preserve {{{{placeholders}}}}, numbers, units and line breaks. \
             Never translate these terms differently: {gloss}. \
             If a string is empty or whitespace, return it unchanged."
        );
        let user = serde_json::to_string(texts).unwrap_or_default();
        let content = self.complete(&system, &user)?;
        let content = content
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        let out: Vec<String> =
            serde_json::from_str(content).map_err(|e| format!("翻译服务未返回 JSON 数组：{e}"))?;
        Ok(out)
    }
}

/// Collect every <a:t> run text of every slide, in deck order.
fn collect_runs(pkg: &Package) -> Result<Vec<(String, String)>, String> {
    // (slide_part, run_text)
    let mut out = Vec::new();
    for s in crate::pptx::slides(pkg)? {
        let xml = pkg.get_text(&s.part)?;
        for t in crate::text::extract_texts(&xml) {
            out.push((s.part.clone(), t));
        }
    }
    Ok(out)
}

/// Decode the XML entities a text node may carry (named,
/// decimal and hex character references). Collection decodes
/// run text through the XML parser, so replacement must
/// compare against the decoded form too (audit L6).
fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| {
                    ent.strip_prefix('#')
                        .and_then(|d| d.parse::<u32>().ok())
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Single-pass occurrence-exact replacement over all non-empty `<a:t>` runs of
/// one slide XML, skipping XML comments and CDATA so indices match `collect_runs`.
/// `expected_and_new` must have one entry `(old_decoded, new_decoded_opt)` for
/// every run in `extract_texts(xml)` where `!text.trim().is_empty()`.
fn replace_slide_runs(xml: &str, expected_and_new: &[(String, Option<String>)]) -> (String, usize) {
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    let mut pos = 0usize;
    let mut run_idx = 0usize;
    let mut applied = 0usize;
    while pos < xml.len() {
        let rem = &xml[pos..];
        if rem.starts_with("<!--") {
            if let Some(end) = rem.find("-->") {
                pos += end + 3;
                continue;
            }
            break;
        }
        if rem.starts_with("<![CDATA[") {
            if let Some(end) = rem.find("]]>") {
                pos += end + 3;
                continue;
            }
            break;
        }
        let Some(off) = rem.find("<a:t") else {
            break;
        };
        let tag_start = pos + off;
        // Handle any earlier comment/CDATA appearing before `<a:t`.
        if let Some(c_off) = rem[..off].find("<!--") {
            pos += c_off;
            continue;
        }
        if let Some(c_off) = rem[..off].find("<![CDATA[") {
            pos += c_off;
            continue;
        }
        let after = &xml[tag_start + 4..];
        match after.chars().next() {
            Some('>') | Some('/') => {}
            Some(c) if c.is_whitespace() => {}
            _ => {
                pos = tag_start + 4;
                continue;
            }
        }
        let Some(gt) = after.find('>') else { break };
        if after.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/') {
            pos = tag_start + 4 + gt + 1;
            continue;
        }
        let inner_start = tag_start + 4 + gt + 1;
        let Some(close) = xml[inner_start..].find("</a:t>") else { break };
        let inner_end = inner_start + close;
        let decoded = xml_unescape(&xml[inner_start..inner_end]);
        // `collect_runs` uses `extract_texts`, which drops completely empty runs
        // and `translate_package_chunked` translates runs with `!t.trim().is_empty()`.
        if !decoded.is_empty() && !decoded.trim().is_empty() {
            if let Some((expected, new_opt)) = expected_and_new.get(run_idx) {
                if *expected == decoded {
                    if let Some(new_text) = new_opt {
                        out.push_str(&xml[cursor..inner_start]);
                        out.push_str(&xml_escape(new_text));
                        cursor = inner_end;
                        applied += 1;
                    }
                    run_idx += 1;
                }
            }
        }
        pos = inner_end + 6;
    }
    out.push_str(&xml[cursor..]);
    (out, applied)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Number of non-empty slide text runs a translation of this package
/// will process (the denominator for progress reporting).
pub fn count_translatable_runs(pkg: &Package) -> Result<usize, String> {
    Ok(collect_runs(pkg)?
        .iter()
        .filter(|(_, t)| !t.trim().is_empty())
        .count())
}

/// Translate all slide text runs of a fragment. Returns the new package
/// and the number of translated runs. Text that is empty or a pure
/// {{placeholder}} is left untouched.
pub fn translate_package(
    pkg: &Package,
    translator: &dyn Translator,
    target_lang: &str,
    glossary: &[GlossaryPair],
) -> Result<(Package, usize), String> {
    let (out, n, _report) =
        translate_package_chunked(pkg, translator, target_lang, glossary, &mut |_, _| {})?;
    Ok((out, n))
}

/// Chunked variant of [`translate_package`]: provider calls are split
/// by [`translate_texts_chunked`], progress is reported per chunk, and
/// the glossary enforcement outcome is returned alongside.
pub fn translate_package_chunked(
    pkg: &Package,
    translator: &dyn Translator,
    target_lang: &str,
    glossary: &[GlossaryPair],
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<(Package, usize, GlossaryReport), String> {
    let runs = collect_runs(pkg)?;
    let translatable: Vec<String> = runs
        .iter()
        .map(|(_, t)| t.clone())
        .filter(|t| !t.trim().is_empty())
        .collect();
    let (translated, report) = translate_texts_chunked(
        translator,
        &translatable,
        target_lang,
        glossary,
        on_progress,
    )?;
    let mut out = pkg.clone();
    let mut idx = 0usize;
    let mut total_expected_changes = 0usize;
    // Group ALL non-empty runs per slide in document order so unchanged runs keep
    // later duplicate runs aligned and earlier replacements never collide.
    let mut by_slide: std::collections::BTreeMap<String, Vec<(String, Option<String>)>> =
        Default::default();
    for (part, text) in &runs {
        if text.trim().is_empty() {
            continue;
        }
        let new = translated[idx].clone();
        idx += 1;
        let rep = if new != *text {
            total_expected_changes += 1;
            Some(new)
        } else {
            None
        };
        by_slide
            .entry(part.clone())
            .or_default()
            .push((text.clone(), rep));
    }
    let mut applied_changes = 0usize;
    for (part, expected_and_new) in &by_slide {
        if !expected_and_new.iter().any(|(_, r)| r.is_some()) {
            continue;
        }
        let xml = out.get_text(part)?;
        let (next, applied) = replace_slide_runs(&xml, expected_and_new);
        applied_changes += applied;
        if applied > 0 {
            out.parts.insert(part.clone(), next.into_bytes());
        }
    }
    let failed = total_expected_changes.saturating_sub(applied_changes);
    if failed > 0 {
        eprintln!("translate: {failed} run replacement(s) could not be applied");
    }
    Ok((out, idx - failed, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_applies_glossary_and_prefix() {
        let t = StubTranslator;
        let g = vec![GlossaryPair {
            src: "Redwood".into(),
            dst: "红木".into(),
        }];
        let out = t
            .translate(&["Visit Redwood".into(), "  ".into()], "zh", &g)
            .unwrap();
        assert_eq!(out[0], "[ZH] Visit 红木");
        assert_eq!(out[1], "  ");
    }

    #[test]
    fn enforce_repairs_untranslated_term_and_counts_unresolved() {
        let g = vec![
            GlossaryPair {
                src: "华东".into(),
                dst: "EastChina".into(),
            },
            GlossaryPair {
                src: "渠道".into(),
                dst: "Channel".into(),
            },
        ];
        // term survived untranslated -> deterministic repair
        let (out, rep) = enforce_glossary("华东市场", "华东 market", &g);
        assert_eq!(out, "EastChina market");
        assert_eq!(rep.checked, 1);
        assert_eq!(rep.repaired, 1);
        assert_eq!(rep.unresolved, 0);
        // prescribed rendering already present -> clean
        let (out, rep) = enforce_glossary("华东市场", "EastChina market", &g);
        assert_eq!(out, "EastChina market");
        assert_eq!(rep.checked, 1);
        assert_eq!(rep.repaired + rep.unresolved, 0);
        // term paraphrased away entirely -> unresolved, text untouched
        let (out, rep) = enforce_glossary("销售渠道", "sales network", &g);
        assert_eq!(out, "sales network");
        assert_eq!(rep.checked, 1);
        assert_eq!(rep.unresolved, 1);
    }

    #[test]
    fn chunked_translation_reports_progress_per_chunk() {
        struct Echo;
        impl Translator for Echo {
            fn translate(
                &self,
                texts: &[String],
                target_lang: &str,
                _glossary: &[GlossaryPair],
            ) -> Result<Vec<String>, String> {
                Ok(texts
                    .iter()
                    .map(|t| format!("{}:{}", target_lang, t))
                    .collect())
            }
        }
        let texts: Vec<String> = (0..(TRANSLATE_CHUNK_RUNS + 5))
            .map(|n| format!("t{n}"))
            .collect();
        let mut seen: Vec<(usize, usize)> = Vec::new();
        let (out, rep) =
            translate_texts_chunked(&Echo, &texts, "en", &[], &mut |d, t| seen.push((d, t)))
                .unwrap();
        assert_eq!(out.len(), texts.len());
        assert_eq!(out[0], "en:t0");
        assert_eq!(
            seen,
            vec![
                (TRANSLATE_CHUNK_RUNS, texts.len()),
                (texts.len(), texts.len())
            ]
        );
        assert_eq!(rep, GlossaryReport::default());
    }

    #[test]
    fn duplicate_and_unchanged_runs_replace_in_exact_order() {
        let xml = r#"<p:sld><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Hello</a:t></a:r><a:r><a:t>Hello</a:t></a:r><a:r><a:t>Target</a:t></a:r></a:p></p:txBody></p:sp></p:cSld></p:sld>"#;
        let (out, applied) = replace_slide_runs(
            xml,
            &[
                ("Hello".into(), None),
                ("Hello".into(), Some("Target".into())),
                ("Target".into(), Some("Final".into())),
            ],
        );
        assert_eq!(applied, 2);
        assert!(out.contains("<a:t>Hello</a:t></a:r><a:r><a:t>Target</a:t></a:r><a:r><a:t>Final</a:t>"));
    }
}
