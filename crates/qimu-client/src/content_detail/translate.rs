use super::*;

// ------------------------------------------------------------
// AI 翻译（生成草稿）— the trigger seat, restored with the
// AI-translation localization (user ruling 2026-12-04, 甲案）.
//
// Whereabouts history: the old #101 page carried this zone
// as its only caller of the server's translate-jobs
// endpoint; the rebuild2 rework removed the zone with the
// page and left the trigger homeless (rebuild2 REPORT §四
// named it 待裁决）. The localization settles the question
// by moving the EXECUTION, not just the button: a run now
// happens entirely in this process — the local library's
// own AI settings (settings → AI 翻译 → 本地卡） build a
// qimu-core provider, the core chunked pipeline translates
// the shown version's fragment + scripts, and the draft
// lands in the local library through the same Store
// primitives the server's run_translate uses. The
// organization server is never knocked; server-held
// objects are not this seat's business (they keep the
// server-hosted path, or materialize locally first under
// the 改前建副本 rule).
//
// Progress and completion ride the standing TranslateEvent
// channel: the drain in main.rs speaks the result and
// reloads this frame in place when it is the one on
// screen — the payload shape is the server endpoint's, so
// that landing needed no changes at all.
// ------------------------------------------------------------

impl App {
    /// The translate row under the thumbnails wall: a
    /// target-language picker (the local content-language
    /// list minus the shown version's own language) and the
    /// generate button; while a run for this block is in
    /// flight the row shows its progress instead.
    pub(crate) fn unit_translate_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        shown: &UnitVersion,
    ) {
        let src_code = lang_code_of(&shown.lang);
        let options: Vec<(String, String)> = self
            .lang_options
            .iter()
            .filter(|(code, _)| *code != src_code)
            .cloned()
            .collect();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("AI 翻译")).strong().size(16.0));
            if let Some((uid, done, total)) = &self.translating {
                if *uid == st.unit_id {
                    ui.label(
                        egui::RichText::new(craft_i18n::fmt(
                            tr("翻译中… {done}/{total}"),
                            &[("done", &done.to_string()), ("total", &total.to_string())],
                        ))
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                    return;
                }
            }
            if options.is_empty() {
                ui.label(
                    egui::RichText::new(tr("内容语言清单里暂无其他语言（在设置 → 内容语言维护）"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                return;
            }
            if st.translate_to.is_empty()
                || !options
                    .iter()
                    .any(|(_, name)| name == &st.translate_to)
            {
                st.translate_to = options[0].1.clone();
            }
            egui::ComboBox::from_id_salt("unit_translate_to")
                .selected_text(st.translate_to.clone())
                .show_ui(ui, |ui| {
                    for (_, name) in &options {
                        ui.selectable_value(&mut st.translate_to, name.clone(), name.as_str());
                    }
                });
            if btn_primary(ui, tr("生成译文草稿")).clicked() {
                self.start_local_translate(st, shown);
            }
            ui.label(
                egui::RichText::new(tr("在本机执行，使用设置 → AI 翻译的本地配置"))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
        });
    }

    /// Spawn the local translation worker for the shown
    /// version. All validation that needs the store happens
    /// on the worker (it answers through the Done event);
    /// the seats checked here are the ones only the UI can
    /// see — a run already in flight, no local library, no
    /// target picked.
    fn start_local_translate(&mut self, st: &UnitState, shown: &UnitVersion) {
        if self.translating.is_some() {
            self.say(tr("已有翻译正在进行，请稍候"));
            return;
        }
        let Some(local) = self.local.clone() else {
            self.say(tr("本地库未打开，无法本地翻译"));
            return;
        };
        if st.translate_to.is_empty() {
            self.say(tr("先选择目标语言"));
            return;
        }
        let unit_id = st.unit_id.clone();
        let version_id = s(&shown.version, "id");
        let target = st.translate_to.clone();
        let tx = self.translate_tx.clone();
        let gen = self.translate_gen;
        self.translating = Some((unit_id.clone(), 0, 0));
        std::thread::spawn(move || {
            let res = run_local_translate(&local, &unit_id, &version_id, &target, &tx, gen);
            let _ = tx.send(TranslateEvent::Done(gen, res));
        });
    }
}

/// The worker body: the server's prepare + run pair
/// (qimu-server routes_ai) re-homed onto the local library.
/// One lock takes the prep snapshot (source version +
/// fragment bytes + glossary + provider configuration +
/// language whitelist), the translation itself runs
/// unlocked against the provider, and a second lock lands
/// the draft. The result payload is the server endpoint's
/// shape verbatim, so the standing drain in main.rs speaks
/// it unchanged.
fn run_local_translate(
    local: &crate::local_store::LocalStore,
    unit_id: &str,
    version_id: &str,
    target_raw: &str,
    tx: &std::sync::mpsc::Sender<TranslateEvent>,
    gen: u64,
) -> Result<Value, String> {
    use qimu_core::pptx::Package;
    use qimu_core::translate::{
        GlossaryPair, OpenAiCompat, StubTranslator, Translator,
    };
    let (src_version, src_rendition, frag_bytes, glossary, provider_cfg, codes) = {
        let store = local.store.lock().unwrap();
        store
            .get_unit(unit_id)
            .map_err(|_| tr("该模块不在本地库中：本地翻译只处理本地对象，服务器对象请先保存到本地").to_string())?;
        let v = store
            .get_version(version_id)
            .map_err(|_| tr("源版本不在本地库中").to_string())?;
        let r = store.get_rendition(&v.rendition_id)?;
        if r.unit_id != unit_id {
            return Err(tr("版本不属于该内容块").into());
        }
        let bytes = store.version_fragment_bytes(&v)?;
        let get = |k: &str| store.get_setting(k).ok().flatten().unwrap_or_default();
        let glossary: Vec<GlossaryPair> = store
            .get_setting("glossary")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // The target whitelist is THIS library's own
        // language list (localization 口径）: the same names
        // the local dispatcher's languages arm serves, with
        // the same default.
        let names: Vec<String> = store
            .get_setting("languages")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
        let mut codes: Vec<String> = Vec::new();
        for name in &names {
            let code = lang_code_of(name);
            if !code.is_empty() && !codes.contains(&code) {
                codes.push(code);
            }
        }
        (
            v,
            r,
            bytes,
            glossary,
            (
                get("ai_provider"),
                get("ai_endpoint"),
                get("ai_model"),
                get("ai_api_key"),
            ),
            codes,
        )
    };
    let target_lang = lang_code_of(target_raw);
    if !codes.contains(&target_lang) {
        return Err(craft_i18n::fmt(
            tr("目标语言「{target}」不在内容语言清单中（当前清单：{list}），请先在设置中维护内容语言"),
            &[
                ("target", &target_raw.to_string()),
                ("list", &codes.join("、")),
            ],
        ));
    }
    let (provider_raw, endpoint, model, api_key) = provider_cfg;
    let translator: Box<dyn Translator + Send> = match provider_raw.as_str() {
        "openai-compat" => {
            if endpoint.is_empty() || api_key.is_empty() || model.is_empty() {
                return Err(tr("本地 AI 翻译未配置完整（endpoint / model / api_key），请先在设置 → AI 翻译的本地卡中配置，或使用 stub 提供方").into());
            }
            Box::new(OpenAiCompat::new(endpoint, api_key, model))
        }
        "" | "stub" => Box::new(StubTranslator),
        other => {
            return Err(craft_i18n::fmt(
                tr("未知的 AI 提供方「{provider}」，请在设置中选择 stub 或 openai-compat"),
                &[("provider", &other.to_string())],
            ))
        }
    };
    let provider_name = if provider_raw.is_empty() {
        "stub".to_string()
    } else {
        provider_raw
    };
    let author = local.owner.display_name.clone();

    let pkg = Package::load(&frag_bytes)?;
    let src_scripts: Vec<String> = src_version.scripts.clone();
    let non_empty: Vec<String> = src_scripts
        .iter()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .collect();
    let pkg_total = qimu_core::translate::count_translatable_runs(&pkg)?;
    let grand_total = pkg_total + non_empty.len();
    let (mut new_pkg, run_count, mut gloss) = {
        let mut cb = |d: usize, _t: usize| {
            let _ = tx.send(TranslateEvent::Progress(gen, d, grand_total));
        };
        qimu_core::translate::translate_package_chunked(
            &pkg,
            translator.as_ref(),
            &target_lang,
            &glossary,
            &mut cb,
        )?
    };
    // Translate the speaker scripts too, and write them
    // into the notes (the server run's own discipline).
    let mut translated_scripts = src_scripts.clone();
    if !non_empty.is_empty() {
        let (out, rep) = {
            let mut cb = |d: usize, _t: usize| {
                let _ = tx.send(TranslateEvent::Progress(gen, pkg_total + d, grand_total));
            };
            qimu_core::translate::translate_texts_chunked(
                translator.as_ref(),
                &non_empty,
                &target_lang,
                &glossary,
                &mut cb,
            )?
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
    let new_bytes = new_pkg.to_bytes()?;
    let store = local.store.lock().unwrap();
    let rend = store.get_or_create_rendition(unit_id, &src_rendition.form, &target_lang)?;
    let version = store.insert_version(
        &rend.id,
        qimu_core::semver::SemVer::new(1, 0, 0),
        src_version.basis_revision,
        &author,
        &craft_i18n::fmt(
            tr("AI 翻译草稿（待校对）· 源 {lang} v{ver} · {count} 个文本run"),
            &[
                ("lang", &src_rendition.lang),
                ("ver", &src_version.semver.to_string()),
                ("count", &run_count.to_string()),
            ],
        ),
        &new_bytes,
        "draft",
    )?;
    for i in 0..src_version.page_count {
        let _ = store.add_page_binding(
            unit_id,
            &src_version.id,
            i,
            &version.id,
            i,
            "ai",
            &author,
        );
    }
    Ok(json!({
        "version": version,
        "rendition_id": rend.id,
        "provider": provider_name,
        "translated_runs": run_count,
        "glossary": {
            "checked": gloss.checked,
            "repaired": gloss.repaired,
            "unresolved": gloss.unresolved,
        },
    }))
}
