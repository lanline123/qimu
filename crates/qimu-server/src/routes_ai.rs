use super::*;

// ---------------- AI translation (§3.13) ----------------

use qimu_core::translate::{GlossaryPair, Translator};

pub(crate) fn load_glossary(store: &qimu_core::store::Store) -> Vec<GlossaryPair> {
    store
        .get_setting("glossary")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub(crate) async fn get_glossary(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!({ "pairs": load_glossary(&store) })))
}

#[derive(Deserialize)]
pub(crate) struct GlossaryReq {
    pairs: Vec<GlossaryPair>,
}

pub(crate) async fn put_glossary(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GlossaryReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "glossary",
            &serde_json::to_string(&req.pairs).unwrap_or_default(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_ai_settings(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
    let p = get("ai_provider");
    Ok(Json(json!({
        "provider": if p.is_empty() { "stub".to_string() } else { p },
        "endpoint": get("ai_endpoint"),
        "model": get("ai_model"),
        "has_key": !get("ai_api_key").is_empty(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct AiSettingsReq {
    provider: String,
    endpoint: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
}

pub(crate) async fn put_ai_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<AiSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting("ai_provider", &req.provider)
        .map_err(bad)?;
    if let Some(e) = &req.endpoint {
        store.set_setting("ai_endpoint", e).map_err(bad)?;
    }
    if let Some(m) = &req.model {
        store.set_setting("ai_model", m).map_err(bad)?;
    }
    if let Some(k) = &req.api_key {
        store.set_setting("ai_api_key", k).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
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
/// and does not fit a server process; the adapter layer is the part
/// that replaces our provider code.)
pub(crate) struct OpenAiCompat {
    endpoint: String, // base URL, e.g. https://api.openai.com
    api_key: String,
    model: String,
}

impl OpenAiCompat {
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
            .with_param("temperature", json!(0.2));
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

#[derive(Deserialize)]
pub(crate) struct TranslateReq {
    version_id: String,
    target_lang: String,
}

/// Map a `languages` setting entry to the rendition language code.
/// The setting is edited as display names （中文 / 英语 / 日语）; entries
/// that already are codes pass through unchanged.
pub(crate) fn lang_code_of(raw: &str) -> String {
    // The preset names carry real codes (language module D2,
    // user ruling 2026-12-01); a custom name is its own code.
    // The client's mirror of this table lives in
    // qimu-client content_detail.rs — keep the two in step.
    match raw.trim() {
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

/// The server's configured content languages as rendition codes —
/// the only legal translation targets.
pub(crate) fn load_language_codes(store: &qimu_core::store::Store) -> Vec<String> {
    let raw = store
        .get_setting("languages")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
    let mut codes: Vec<String> = Vec::new();
    for name in &raw {
        let code = lang_code_of(name);
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// Everything a translation run needs, loaded and validated up front
/// (capability, language whitelist, provider construction), so the
/// synchronous endpoint and the background job endpoint share one
/// pipeline.
pub(crate) struct TranslatePrep {
    unit_id: String,
    src_version: qimu_core::store::VersionRec,
    src_rendition: qimu_core::store::RenditionRec,
    frag_bytes: Vec<u8>,
    glossary: Vec<GlossaryPair>,
    translator: Box<dyn Translator + Send>,
    provider_name: String,
    target_lang: String,
    author: String,
}

pub(crate) fn prepare_translate(
    st: &St,
    user: &UserRec,
    unit_id: &str,
    req: &TranslateReq,
) -> Result<TranslatePrep, (StatusCode, Json<Value>)> {
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(unit_id).map_err(|_| not_found())?
    };
    need_cap(st, user, &unit.group_id, "publish")?;
    let (src_version, src_rendition, frag_bytes, glossary, provider_cfg, codes) = {
        let store = st.store.lock().unwrap();
        let v = store
            .get_version(&req.version_id)
            .map_err(|_| not_found())?;
        let r = store.get_rendition(&v.rendition_id).map_err(bad)?;
        if r.unit_id != unit_id {
            return Err(bad("版本不属于该内容块"));
        }
        let bytes = store.version_fragment_bytes(&v).map_err(bad)?;
        let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
        (
            v,
            r,
            bytes,
            load_glossary(&store),
            (
                get("ai_provider"),
                get("ai_endpoint"),
                get("ai_model"),
                get("ai_api_key"),
            ),
            load_language_codes(&store),
        )
    };
    let target_lang = lang_code_of(&req.target_lang);
    if !codes.contains(&target_lang) {
        return Err(bad(format!(
            "目标语言「{}」不在内容语言清单中（当前清单：{}），请先在设置中维护内容语言",
            req.target_lang,
            codes.join("、")
        )));
    }
    let (provider_raw, endpoint, model, api_key) = provider_cfg;
    let translator: Box<dyn Translator + Send> = match provider_raw.as_str() {
        "openai-compat" => {
            if endpoint.is_empty() || api_key.is_empty() || model.is_empty() {
                return Err(bad("AI 翻译未配置完整（endpoint / model / api_key），请先在设置中配置，或使用 stub 提供方"));
            }
            Box::new(OpenAiCompat {
                endpoint,
                api_key,
                model,
            })
        }
        "" | "stub" => Box::new(qimu_core::translate::StubTranslator),
        other => {
            return Err(bad(format!(
                "未知的 AI 提供方「{other}」，请在设置中选择 stub 或 openai-compat"
            )))
        }
    };
    Ok(TranslatePrep {
        unit_id: unit_id.to_string(),
        src_version,
        src_rendition,
        frag_bytes,
        glossary,
        translator,
        provider_name: if provider_raw.is_empty() {
            "stub".to_string()
        } else {
            provider_raw
        },
        target_lang,
        author: user.display_name.clone(),
    })
}

/// Run a prepared translation: chunked slide-run translation with
/// glossary enforcement, speaker scripts alongside, then the target
/// rendition + DRAFT 1.0.0 + `ai` page bindings. Progress is reported
/// as (done, total) over slide runs + non-empty scripts combined.
pub(crate) fn run_translate(
    st: &St,
    prep: TranslatePrep,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Value, (StatusCode, Json<Value>)> {
    let pkg = Package::load(&prep.frag_bytes).map_err(bad)?;
    let src_scripts: Vec<String> = prep.src_version.scripts.clone();
    let non_empty: Vec<String> = src_scripts
        .iter()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .collect();
    let pkg_total = qimu_core::translate::count_translatable_runs(&pkg).map_err(bad)?;
    let grand_total = pkg_total + non_empty.len();
    let (mut new_pkg, run_count, mut gloss) = {
        let mut cb = |d: usize, _t: usize| on_progress(d, grand_total);
        qimu_core::translate::translate_package_chunked(
            &pkg,
            prep.translator.as_ref(),
            &prep.target_lang,
            &prep.glossary,
            &mut cb,
        )
        .map_err(bad)?
    };
    // translate the speaker scripts too, and write them into the notes
    let mut translated_scripts = src_scripts.clone();
    if !non_empty.is_empty() {
        let (out, rep) = {
            let mut cb = |d: usize, _t: usize| on_progress(pkg_total + d, grand_total);
            qimu_core::translate::translate_texts_chunked(
                prep.translator.as_ref(),
                &non_empty,
                &prep.target_lang,
                &prep.glossary,
                &mut cb,
            )
            .map_err(bad)?
        };
        gloss.merge(rep);
        let mut it = out.into_iter();
        for s in translated_scripts.iter_mut() {
            if !s.trim().is_empty() {
                *s = it.next().unwrap_or_default();
            }
        }
        for (i, s) in translated_scripts.iter().enumerate() {
            if !s.is_empty() {
                qimu_core::pptx::set_notes_text(&mut new_pkg, i, s);
            }
        }
    }
    let new_bytes = new_pkg.to_bytes().map_err(bad)?;
    let store = st.store.lock().unwrap();
    let rend = store
        .get_or_create_rendition(&prep.unit_id, &prep.src_rendition.form, &prep.target_lang)
        .map_err(bad)?;
    let version = store
        .insert_version(
            &rend.id,
            SemVer::new(1, 0, 0),
            prep.src_version.basis_revision,
            &prep.author,
            &format!(
                "AI 翻译草稿（待校对）· 源 {} v{} · {} 个文本run",
                prep.src_rendition.lang, prep.src_version.semver, run_count
            ),
            &new_bytes,
            "draft",
        )
        .map_err(bad)?;
    for i in 0..prep.src_version.page_count {
        let _ = store.add_page_binding(
            &prep.unit_id,
            &prep.src_version.id,
            i,
            &version.id,
            i,
            "ai",
            &prep.author,
        );
    }
    Ok(json!({
        "version": version,
        "rendition_id": rend.id,
        "provider": prep.provider_name,
        "translated_runs": run_count,
        "glossary": {
            "checked": gloss.checked,
            "repaired": gloss.repaired,
            "unresolved": gloss.unresolved,
        },
    }))
}

/// Translate one version into a target language: creates (or reuses)
/// the target rendition and publishes a DRAFT 1.0.0 whose provenance
/// is recorded in the note and in `ai` page bindings (§3.13/§3.15).
pub(crate) async fn translate_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TranslateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let prep = prepare_translate(&st, &user, &id, &req)?;
    let result = run_translate(&st, prep, &mut |_, _| {})?;
    Ok(Json(result))
}

/// One background translation job, polled by the client for progress.
pub(crate) struct TranslateJobRec {
    owner: String,
    state: String, // running | succeeded | failed
    done: usize,
    total: usize,
    error: Option<String>,
    result: Option<Value>,
}

pub(crate) async fn start_translate_job(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TranslateReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let prep = prepare_translate(&st, &user, &id, &req)?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let job_id = format!("tj-{millis}-{seq}");
    {
        let mut jobs = st.translate_jobs.lock().unwrap();
        // Concurrency gate (audit M8): a translation job polls a
        // provider for up to ~20 minutes; unbounded fan-out from
        // one client could occupy the host. At most 4 run at
        // once across the whole server.
        let running = jobs.values().filter(|j| j.state == "running").count();
        if running >= 4 {
            return Err(err(
                StatusCode::TOO_MANY_REQUESTS,
                "翻译任务繁忙，请稍后再试",
            ));
        }
        // Keep only a bounded tail of finished jobs for polling clients.
        if jobs.len() > 50 {
            jobs.retain(|_, j| j.state == "running");
        }
        jobs.insert(
            job_id.clone(),
            TranslateJobRec {
                owner: user.id.clone(),
                state: "running".into(),
                done: 0,
                total: 0,
                error: None,
                result: None,
            },
        );
    }
    let st2 = st.clone();
    let jid = job_id.clone();
    tokio::task::spawn_blocking(move || {
        let st3 = st2.clone();
        let jid2 = jid.clone();
        let mut cb = move |done: usize, total: usize| {
            if let Ok(mut jobs) = st3.translate_jobs.lock() {
                if let Some(j) = jobs.get_mut(&jid2) {
                    j.done = done;
                    j.total = total;
                }
            }
        };
        let outcome = run_translate(&st2, prep, &mut cb);
        if let Ok(mut jobs) = st2.translate_jobs.lock() {
            if let Some(j) = jobs.get_mut(&jid) {
                match outcome {
                    Ok(v) => {
                        j.state = "succeeded".into();
                        j.done = j.total;
                        j.result = Some(v);
                    }
                    Err((_, body)) => {
                        j.state = "failed".into();
                        j.error = Some(
                            body.0
                                .get("error")
                                .and_then(|e| e.as_str())
                                .unwrap_or("翻译失败")
                                .to_string(),
                        );
                    }
                }
            }
        }
    });
    Ok(Json(json!({ "job_id": job_id, "state": "running" })))
}

pub(crate) async fn get_translate_job(
    State(st): State<St>,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let jobs = st.translate_jobs.lock().unwrap();
    let j = jobs.get(&job_id).ok_or_else(not_found)?;
    if j.owner != user.id && user.role != "super" {
        return Err(forbidden());
    }
    Ok(Json(json!({
        "job_id": job_id,
        "state": j.state,
        "done": j.done,
        "total": j.total,
        "error": j.error,
        "result": j.result,
    })))
}

/// Non-privileged AI configuration signal for clients: which provider
/// is effective and whether a real one is fully configured. Never
/// returns the endpoint or the key (those stay behind the super-only
/// settings endpoint).
pub(crate) async fn get_ai_status(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
    let p = get("ai_provider");
    let provider = if p.is_empty() { "stub".to_string() } else { p };
    let configured = provider == "openai-compat"
        && !get("ai_endpoint").is_empty()
        && !get("ai_model").is_empty()
        && !get("ai_api_key").is_empty();
    Ok(Json(json!({
        "provider": provider,
        "configured": configured,
        "model": get("ai_model"),
    })))
}

pub(crate) async fn get_cache_policy(State(st): State<St>) -> Api<Value> {
    // Anonymous-readable (user ruling 2026-11-23): the value is a
    // device policy (allowed / mode / max_mb) the client applies to its
    // local offline cache; it carries no user data. Writing it
    // stays super-only (put_cache_policy below).
    let store = st.store.lock().unwrap();
    let raw = store.get_setting("cache_policy").map_err(bad)?;
    let mut policy: Value = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({ "allowed": true, "mode": "allow", "max_mb": 500 }));
    if policy.get("mode").and_then(|v| v.as_str()).is_none() {
        let allowed = policy
            .get("allowed")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        policy["mode"] = json!(if allowed { "allow" } else { "forbid" });
    }
    Ok(Json(policy))
}

#[derive(Deserialize)]
pub(crate) struct CachePolicyReq {
    allowed: bool,
    #[serde(default)]
    mode: Option<String>,
    max_mb: i64,
}

pub(crate) async fn put_cache_policy(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CachePolicyReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    // Range check (audit L4): clients execute this policy
    // against their local disks; a negative or absurd cap must
    // not land in the setting.
    if !(0..=102_400).contains(&req.max_mb) {
        return Err(bad("缓存上限超出允许范围（0–102400 MB）"));
    }
    let mode = match req.mode.as_deref() {
        Some("allow" | "manual" | "forbid") => req.mode.clone().unwrap(),
        Some(other) => return Err(bad(format!("未知缓存模式：{other}"))),
        None => {
            if req.allowed {
                "allow".to_string()
            } else {
                "forbid".to_string()
            }
        }
    };
    let effective_allowed = req.allowed && mode != "forbid";
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "cache_policy",
            &json!({
                "allowed": effective_allowed,
                "mode": mode,
                "max_mb": req.max_mb
            })
            .to_string(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Pending-submission retention (user ruling 2026-11-25, item
/// 11): how many days a staged package waits for review before
/// the sweep expires it, plus global self-maintenance policy
/// switches (`self_maint_enabled`, `default_publish_mode`,
/// `minor_edit_mode`). Super-only on both sides.
pub(crate) async fn get_submission_settings(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let days = store.submission_pending_ttl_days().map_err(bad)?;
    let self_maint_enabled = store
        .get_setting("self_maint_enabled")
        .ok()
        .flatten()
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true);
    let default_publish_mode = store
        .get_setting("default_publish_mode")
        .ok()
        .flatten()
        .filter(|v| v == "auto" || v == "review")
        .unwrap_or_else(|| "review".to_string());
    let minor_edit_mode = store
        .get_setting("minor_edit_mode")
        .ok()
        .flatten()
        .filter(|v| v == "direct" || v == "follow")
        .unwrap_or_else(|| "follow".to_string());
    Ok(Json(json!({
        "pending_ttl_days": days,
        "self_maint_enabled": self_maint_enabled,
        "default_publish_mode": default_publish_mode,
        "minor_edit_mode": minor_edit_mode,
    })))
}

#[derive(Deserialize)]
pub(crate) struct SubmissionSettingsReq {
    pending_ttl_days: i64,
    #[serde(default)]
    self_maint_enabled: Option<bool>,
    #[serde(default)]
    default_publish_mode: Option<String>,
    #[serde(default)]
    minor_edit_mode: Option<String>,
}

pub(crate) async fn put_submission_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<SubmissionSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    // Range check (same discipline as cache-policy): 0 is the
    // deliberate "never expire" escape hatch; the ceiling keeps
    // a typo from silently disabling the sweep for a century.
    if !(0..=3650).contains(&req.pending_ttl_days) {
        return Err(bad(
            "待审保留天数超出允许范围（0–3650 天，0 表示永不过期）",
        ));
    }
    if let Some(m) = req.default_publish_mode.as_deref() {
        if !matches!(m, "review" | "auto") {
            return Err(bad(format!("未知公开方式：{m}")));
        }
    }
    if let Some(m) = req.minor_edit_mode.as_deref() {
        if !matches!(m, "follow" | "direct") {
            return Err(bad(format!("未知非实质修改策略：{m}")));
        }
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            Store::SUBMISSION_TTL_KEY,
            &req.pending_ttl_days.to_string(),
        )
        .map_err(bad)?;
    if let Some(enabled) = req.self_maint_enabled {
        store
            .set_setting("self_maint_enabled", if enabled { "true" } else { "false" })
            .map_err(bad)?;
    }
    if let Some(m) = &req.default_publish_mode {
        store.set_setting("default_publish_mode", m).map_err(bad)?;
    }
    if let Some(m) = &req.minor_edit_mode {
        store.set_setting("minor_edit_mode", m).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// Enterprise subscription gates (enterprise phase 1): two
/// gates must both pass for a feature to take effect — the
/// subscription itself (`ent_subscribed`) and the per-feature
/// toggle in the `ent_features` JSON object; the effective value
/// is the AND of the two. The registry below is the single
/// server-side truth for enterprise feature keys: PUT validation
/// and the status signal both follow it, so a new enterprise
/// feature starts by adding one row here.
pub(crate) const ENT_FEATURES: &[(&str, &str)] = &[("migration", "本地迁移"), ("products", "产品下发")];

pub(crate) fn enterprise_gates(store: &Store) -> (bool, serde_json::Map<String, Value>) {
    let subscribed = store
        .get_setting("ent_subscribed")
        .ok()
        .flatten()
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);
    let features = store
        .get_setting("ent_features")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    (subscribed, features)
}

pub(crate) fn enterprise_effective(store: &Store) -> (bool, serde_json::Map<String, Value>) {
    let (subscribed, raw) = enterprise_gates(store);
    let mut effective = serde_json::Map::new();
    for (key, _label) in ENT_FEATURES {
        let on = raw.get(*key).and_then(|v| v.as_bool()).unwrap_or(false);
        effective.insert(key.to_string(), json!(subscribed && on));
    }
    (subscribed, effective)
}

pub(crate) async fn get_enterprise_settings(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let (subscribed, raw) = enterprise_gates(&store);
    let mut features = serde_json::Map::new();
    for (key, _label) in ENT_FEATURES {
        let on = raw.get(*key).and_then(|v| v.as_bool()).unwrap_or(false);
        features.insert(key.to_string(), json!(on));
    }
    let expires_ms = store
        .get_setting("ent_expires_ms")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|v| *v > 0);
    Ok(Json(json!({
        "subscribed": subscribed,
        "features": Value::Object(features),
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
pub(crate) struct EnterpriseSettingsReq {
    subscribed: bool,
    #[serde(default)]
    features: serde_json::Map<String, Value>,
}

pub(crate) async fn put_enterprise_settings(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<EnterpriseSettingsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let mut features = serde_json::Map::new();
    for (key, value) in &req.features {
        if !ENT_FEATURES.iter().any(|(k, _)| k == key) {
            return Err(bad(format!("未知企业功能：{key}")));
        }
        let Some(on) = value.as_bool() else {
            return Err(bad(format!("企业功能开关必须是布尔值：{key}")));
        };
        features.insert(key.clone(), json!(on));
    }
    let store = st.store.lock().unwrap();
    store
        .set_setting(
            "ent_subscribed",
            if req.subscribed { "true" } else { "false" },
        )
        .map_err(bad)?;
    store
        .set_setting("ent_features", &Value::Object(features).to_string())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Non-privileged enterprise signal for clients (same shape as
/// get_ai_status): any valid session — named, guest, or the
/// standalone owner mapping — may read it; it returns only the
/// effective booleans, never the raw settings behind them.
pub(crate) async fn get_enterprise_status(
    State(st): State<St>,
    headers: HeaderMap,
) -> Api<Value> {
    if session_user(&st, &headers)?.is_none()
        && !has_guest_session(&st, &headers)
        && standalone_owner(&st, &headers).is_none()
    {
        return Err(err(StatusCode::UNAUTHORIZED, "未登录"));
    }
    let store = st.store.lock().unwrap();
    let (subscribed, effective) = enterprise_effective(&store);
    Ok(Json(json!({
        "subscribed": subscribed,
        "features": Value::Object(effective),
    })))
}

/// ----------------------------------------------------------------
/// Enterprise local migration, phase 2: the relay itself (design
/// §4). The server is a pure in-memory rendezvous — the session
/// registry and a two-chunk window per session live in AppState,
/// payload bytes are never written to disk, and a server restart
/// simply ends every in-flight migration (both sides then re-run
/// with the want-diff skipping what already landed). Every
/// endpoint re-checks, per request: a named session (`auth`), the
/// two enterprise gates, session participation, and expiry. The
/// store lock is only ever taken briefly for the gate read —
/// never on the payload path.
/// ----------------------------------------------------------------

/// Pre-connect link lifetime (design D3): the secret may connect
/// once, within 30 minutes of the link being made.
pub(crate) const MIG_LINK_TTL_MS: i64 = 30 * 60 * 1000;
/// Post-connect transfer grace (design D3): two hours, held open
/// by heartbeats; past it the session expires for both sides.
pub(crate) const MIG_TRANSFER_TTL_MS: i64 = 2 * 60 * 60 * 1000;
/// A side counts as online while its last heartbeat is fresher
/// than this (design §4.4: 20 s heartbeat, 60 s lost threshold).
pub(crate) const MIG_PEER_LOST_MS: i64 = 60 * 1000;
/// Rendezvous window (design §4.5): at most this many delivered-
/// but-not-yet-acked chunks sit in server memory per session —
/// the bound is also the backpressure: the source's PUT waits
/// while the window is full.
pub(crate) const MIG_WINDOW: usize = 2;
/// Chunk payload cap (design §4.5: 4 MiB of raw bytes per chunk).
pub(crate) const MIG_CHUNK_MAX: usize = 4 * 1024 * 1024;
/// Wrong-secret tolerance before a session is voided (§7).
pub(crate) const MIG_SECRET_FAIL_MAX: u32 = 5;
/// Terminal sessions stay readable this long so both sides can
/// learn the outcome; then they are swept lazily.
pub(crate) const MIG_TOMBSTONE_MS: i64 = 10 * 60 * 1000;

pub(crate) struct MigRt {
    /// Only the SHA-256 of the link secret is ever held (§4.2).
    secret_hash: String,
    source_id: String,
    source_name: String,
    target_id: Option<String>,
    target_name: Option<String>,
    /// offered → connected → transferring → done | cancelled |
    /// failed | expired (the last four are terminal).
    state: String,
    created_ms: i64,
    /// Connect-by deadline (created + MIG_LINK_TTL_MS).
    expires_ms: i64,
    /// Transfer deadline (connect + MIG_TRANSFER_TTL_MS); 0
    /// until connected.
    deadline_ms: i64,
    s_seen_ms: i64,
    t_seen_ms: i64,
    secret_fails: u32,
    manifest: Option<Value>,
    want: Option<Vec<String>>,
    want_total_bytes: u64,
    acked_bytes: u64,
    acked_chunks: u64,
    put_chunks: std::collections::HashSet<u64>,
    finished_ms: i64,
    /// The rendezvous window: seq → bytes, at most MIG_WINDOW.
    chunks: HashMap<u64, Vec<u8>>,
}

pub(crate) struct MigHub {
    pub(crate) sessions: Mutex<HashMap<String, MigRt>>,
    /// One shared wakeup for all chunk waiters; a spurious wake
    /// just re-checks state, which is cheap at LAN scale.
    pub(crate) notify: tokio::sync::Notify,
}

pub(crate) fn mig_terminal(rt: &MigRt) -> bool {
    rt.finished_ms > 0
}

/// Lazy expiry (design §4.2/§4.4): an offered session past its
/// link TTL, or a live session past its transfer deadline, flips
/// to expired the next time anyone touches it.
pub(crate) fn mig_touch(rt: &mut MigRt, now: i64) {
    if mig_terminal(rt) {
        return;
    }
    let expired = match rt.state.as_str() {
        "offered" => now > rt.expires_ms,
        "connected" | "transferring" => rt.deadline_ms > 0 && now > rt.deadline_ms,
        _ => false,
    };
    if expired {
        rt.state = "expired".to_string();
        rt.finished_ms = now;
        rt.chunks.clear();
    }
}

/// The two enterprise gates, re-read from settings on every
/// migration request (§2.3/§4.5): an admin closing either gate
/// mid-transfer cuts the session at the very next call.
pub(crate) fn mig_gate(st: &St) -> Result<(), (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let (_subscribed, effective) = enterprise_effective(&store);
    let on = effective
        .get("migration")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if on {
        Ok(())
    } else {
        Err(err(
            StatusCode::FORBIDDEN,
            "服务器未开启本地迁移功能（需企业订阅与「本地迁移」开关同时开启）",
        ))
    }
}

/// Participation check: Ok(true) for the source, Ok(false) for
/// the target. Non-participants get a plain 404 — the registry
/// does not confirm a session exists to anyone else.
pub(crate) fn mig_require(rt: &MigRt, user_id: &str) -> Result<bool, (StatusCode, Json<Value>)> {
    if rt.source_id == user_id {
        return Ok(true);
    }
    if rt.target_id.as_deref() == Some(user_id) {
        return Ok(false);
    }
    Err(not_found())
}

pub(crate) fn mig_total_chunks(rt: &MigRt) -> u64 {
    let (Some(manifest), Some(want)) = (&rt.manifest, &rt.want) else {
        return 0;
    };
    let Some(blobs) = manifest.get("blobs").and_then(|b| b.as_array()) else {
        return 0;
    };
    let mut total = 0u64;
    for hash in want {
        if let Some(b) = blobs
            .iter()
            .find(|b| b.get("hash").and_then(|v| v.as_str()) == Some(hash.as_str()))
        {
            total += b.get("chunks").and_then(|v| v.as_u64()).unwrap_or(0);
        }
    }
    total
}

/// The status payload both participants poll (design §4.3/§4.4):
/// state, peer liveness, the manifest and want list, and ack
/// progress — everything the two panels render from.
pub(crate) fn mig_view(rt: &MigRt, id: &str, user_id: &str, now: i64) -> Value {
    let is_source = rt.source_id == user_id;
    let (peer_seen, peer_name) = if is_source {
        (rt.t_seen_ms, rt.target_name.clone().unwrap_or_default())
    } else {
        (rt.s_seen_ms, rt.source_name.clone())
    };
    json!({
        "session_id": id,
        "state": rt.state,
        "role": if is_source { "source" } else { "target" },
        "peer_online": peer_seen > 0 && now - peer_seen <= MIG_PEER_LOST_MS,
        "peer_name": peer_name,
        "expires_ms": rt.expires_ms,
        "deadline_ms": rt.deadline_ms,
        "manifest": rt.manifest.clone(),
        "want": rt.want.clone(),
        "want_total_bytes": rt.want_total_bytes,
        "acked_bytes": rt.acked_bytes,
        "acked_chunks": rt.acked_chunks,
        "put_chunks": rt.put_chunks.len(),
        "total_chunks": mig_total_chunks(rt),
    })
}

pub(crate) async fn mig_create_session(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    for rt in sessions.values_mut() {
        mig_touch(rt, now);
    }
    sessions.retain(|_, rt| !(mig_terminal(rt) && now - rt.finished_ms > MIG_TOMBSTONE_MS));
    // One live session per account (design §7 abuse bound).
    if sessions
        .values()
        .any(|rt| rt.source_id == user.id && !mig_terminal(rt))
    {
        return Err(bad("已有一个进行中的迁移会话，请先完成或取消它"));
    }
    let id = qimu_core::auth::new_id("mig");
    let secret = qimu_core::auth::new_token();
    let rt = MigRt {
        secret_hash: qimu_core::store::sha256_hex(secret.as_bytes()),
        source_id: user.id.clone(),
        source_name: user.display_name.clone(),
        target_id: None,
        target_name: None,
        state: "offered".to_string(),
        created_ms: now,
        expires_ms: now + MIG_LINK_TTL_MS,
        deadline_ms: 0,
        s_seen_ms: now,
        t_seen_ms: 0,
        secret_fails: 0,
        manifest: None,
        want: None,
        want_total_bytes: 0,
        acked_bytes: 0,
        acked_chunks: 0,
        put_chunks: std::collections::HashSet::new(),
        finished_ms: 0,
        chunks: HashMap::new(),
    };
    let expires_ms = rt.expires_ms;
    sessions.insert(id.clone(), rt);
    eprintln!(
        "[qimu-server] migration session {id} offered by {} ({})",
        user.username, user.id
    );
    Ok(Json(json!({
        "session_id": id,
        "secret": secret,
        "expires_ms": expires_ms,
    })))
}

#[derive(Deserialize)]
pub(crate) struct MigConnectReq {
    secret: String,
}

pub(crate) async fn mig_connect(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigConnectReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if rt.state == "expired" {
        return Err(bad("迁移链接已过期，请在源机重新生成"));
    }
    if rt.state != "offered" {
        // Idempotent re-connect by the already-bound target (the
        // secret is single-use for *binding*, not for resuming).
        if rt.target_id.as_deref() == Some(user.id.as_str()) {
            return Ok(Json(mig_view(rt, &id, &user.id, now)));
        }
        return Err(bad("该迁移链接已被使用"));
    }
    // Same-account only (design D2): the link alone never suffices
    // — the receiver must be signed in as the source's account.
    // Checked before the secret, so a foreign account learns
    // nothing about the secret and cannot burn its attempts.
    if rt.source_id != user.id {
        return Err(err(
            StatusCode::FORBIDDEN,
            "迁移只能由发起迁移的同一账号接收，请切换到源机使用的账号登录",
        ));
    }
    if qimu_core::store::sha256_hex(req.secret.as_bytes()) != rt.secret_hash {
        rt.secret_fails += 1;
        if rt.secret_fails >= MIG_SECRET_FAIL_MAX {
            rt.state = "failed".to_string();
            rt.finished_ms = now;
            rt.chunks.clear();
            return Err(bad("链接密钥多次错误，会话已作废，请在源机重新生成"));
        }
        return Err(bad("链接密钥不正确，请核对链接是否完整"));
    }
    rt.target_id = Some(user.id.clone());
    rt.target_name = Some(user.display_name.clone());
    rt.state = "connected".to_string();
    rt.deadline_ms = now + MIG_TRANSFER_TTL_MS;
    rt.t_seen_ms = now;
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

pub(crate) async fn mig_status(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    mig_require(rt, &user.id)?;
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

pub(crate) async fn mig_heartbeat(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        rt.s_seen_ms = now;
    } else {
        rt.t_seen_ms = now;
    }
    Ok(Json(mig_view(rt, &id, &user.id, now)))
}

#[derive(Deserialize)]
pub(crate) struct MigManifestReq {
    manifest: Value,
}

pub(crate) async fn mig_manifest(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigManifestReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if !mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    if rt.state != "connected" {
        return Err(bad("当前状态不能提交迁移清单"));
    }
    if req.manifest.get("blobs").and_then(|b| b.as_array()).is_none() {
        return Err(bad("迁移清单格式不正确"));
    }
    rt.manifest = Some(req.manifest);
    rt.s_seen_ms = now;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MigWantReq {
    hashes: Vec<String>,
}

pub(crate) async fn mig_want(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigWantReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    if rt.state != "connected" {
        return Err(bad("当前状态不能提交缺失清单"));
    }
    let Some(manifest) = rt.manifest.clone() else {
        return Err(bad("源机尚未提交迁移清单"));
    };
    let blobs = manifest
        .get("blobs")
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default();
    let mut total: u64 = 0;
    for hash in &req.hashes {
        let Some(b) = blobs
            .iter()
            .find(|b| b.get("hash").and_then(|v| v.as_str()) == Some(hash.as_str()))
        else {
            return Err(bad(format!("缺失清单含未知内容：{hash}")));
        };
        total += b.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    }
    rt.want = Some(req.hashes);
    rt.want_total_bytes = total;
    rt.state = "transferring".to_string();
    rt.t_seen_ms = now;
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true, "want_total_bytes": total })))
}

pub(crate) async fn mig_put_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u64)>,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    if body.len() > MIG_CHUNK_MAX {
        return Err(bad("分片超过 4 MiB 上限"));
    }
    let want_sha = headers
        .get("x-chunk-sha256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if want_sha.is_empty() || qimu_core::store::sha256_hex(&body) != want_sha {
        return Err(bad("分片校验和不匹配"));
    }
    // Rendezvous: the PUT completes once the chunk sits in the
    // window; while the window is full it waits (backpressure),
    // bounded so a stalled receiver surfaces as a retryable 503
    // instead of a hung request.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(50);
    loop {
        let notified = st.migration.notify.notified();
        tokio::pin!(notified);
        {
            let now = qimu_core::auth::now_ms();
            let mut sessions = st.migration.sessions.lock().unwrap();
            let Some(rt) = sessions.get_mut(&id) else {
                return Err(not_found());
            };
            mig_touch(rt, now);
            if !mig_require(rt, &user.id)? {
                return Err(forbidden());
            }
            if rt.state != "transferring" {
                return Err(bad("会话不在传输状态"));
            }
            rt.s_seen_ms = now;
            if rt.chunks.contains_key(&seq) || rt.put_chunks.contains(&seq) {
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
            if rt.chunks.len() < MIG_WINDOW {
                rt.chunks.insert(seq, body.to_vec());
                rt.put_chunks.insert(seq);
                drop(sessions);
                st.migration.notify.notify_waiters();
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(err(
                StatusCode::SERVICE_UNAVAILABLE,
                "中继窗口忙，请重试该分片",
            ));
        }
        if !notified.as_mut().enable() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), notified).await;
        }
    }
}

pub(crate) async fn mig_get_chunk(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, seq)): Path<(String, u64)>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    use axum::response::IntoResponse;
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    // Long poll: hold the request until the chunk lands in the
    // window, the session ends, or the poll budget runs out (204
    // — the receiver simply polls again).
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let notified = st.migration.notify.notified();
        tokio::pin!(notified);
        {
            let now = qimu_core::auth::now_ms();
            let mut sessions = st.migration.sessions.lock().unwrap();
            let Some(rt) = sessions.get_mut(&id) else {
                return Err(not_found());
            };
            mig_touch(rt, now);
            if mig_require(rt, &user.id)? {
                return Err(forbidden());
            }
            if rt.state != "transferring" {
                return Err(bad("会话不在传输状态"));
            }
            rt.t_seen_ms = now;
            if let Some(bytes) = rt.chunks.get(&seq) {
                let bytes = bytes.clone();
                let sha = qimu_core::store::sha256_hex(&bytes);
                return Ok((
                    [
                        (
                            axum::http::header::CONTENT_TYPE,
                            "application/octet-stream".to_string(),
                        ),
                        (
                            axum::http::HeaderName::from_static("x-chunk-sha256"),
                            sha,
                        ),
                    ],
                    bytes,
                )
                    .into_response());
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if !notified.as_mut().enable() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), notified).await;
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct MigAckReq {
    seq: u64,
}

pub(crate) async fn mig_ack(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigAckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    if mig_require(rt, &user.id)? {
        return Err(forbidden());
    }
    // Idempotent: acking an unknown seq is a no-op, so a retried
    // ack after a dropped response cannot double-count.
    if let Some(bytes) = rt.chunks.remove(&req.seq) {
        rt.acked_bytes += bytes.len() as u64;
        rt.acked_chunks += 1;
    }
    rt.t_seen_ms = now;
    let acked_bytes = rt.acked_bytes;
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true, "acked_bytes": acked_bytes })))
}

#[derive(Deserialize)]
pub(crate) struct MigFinishReq {
    outcome: String,
}

pub(crate) async fn mig_finish(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MigFinishReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    mig_gate(&st)?;
    let now = qimu_core::auth::now_ms();
    let mut sessions = st.migration.sessions.lock().unwrap();
    let Some(rt) = sessions.get_mut(&id) else {
        return Err(not_found());
    };
    mig_touch(rt, now);
    mig_require(rt, &user.id)?;
    if !mig_terminal(rt) {
        rt.state = match req.outcome.as_str() {
            "done" => "done".to_string(),
            "cancelled" => "cancelled".to_string(),
            _ => "failed".to_string(),
        };
        rt.finished_ms = now;
        rt.chunks.clear();
        eprintln!(
            "[qimu-server] migration session {id} finished: {} (acked {} bytes)",
            rt.state, rt.acked_bytes
        );
    }
    drop(sessions);
    st.migration.notify.notify_waiters();
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let last_at_ms = store
        .get_setting("last_backup_ms")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let last_path = store
        .get_setting("last_backup_path")
        .ok()
        .flatten()
        .unwrap_or_default();
    let last_files = store
        .get_setting("last_backup_files")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    Ok(Json(json!({
        "host_name": machine_name(),
        "data_dir": st.data_dir.display().to_string(),
        "last_at_ms": last_at_ms,
        "last_path": last_path,
        "last_files": last_files,
    })))
}

pub(crate) async fn post_admin_backup(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let ts = qimu_core::auth::now_ms();
    let dest = st.data_dir.join("backups").join(format!("backup-{ts}"));
    let store = st.store.lock().unwrap();
    let files = store.backup_to(&dest).map_err(bad)?;
    let path_str = dest.display().to_string();
    let _ = store.set_setting("last_backup_ms", &ts.to_string());
    let _ = store.set_setting("last_backup_path", &path_str);
    let _ = store.set_setting("last_backup_files", &files.to_string());
    Ok(Json(json!({
        "ok": true,
        "host_name": machine_name(),
        "at_ms": ts,
        "path": path_str,
        "files": files,
    })))
}

