//! AI 翻译服务（中性安家，六阶段 R0）：工具栏翻译座位与批量
//! 翻译 machinery。它是现行工具栏功能的实现而非 #31 旧面残骸，
//! 原住 content_detail/translate.rs，现整文件迁此；实现与行为
//! 逐字不变。

use super::*;

// ------------------------------------------------------------
// AI 翻译 — the toolbar seat and the batch machinery behind
// it (entry convergence, user rulings 2026-12-04 15:56 /
// 20:45 / 20:48).
//
// Whereabouts history: the trigger used to be a row inside
// the #31 module detail (the 甲案 localization line restored
// it there after the #101 rebuild had deleted the original
// caller). The convergence retires that row: the ONE entry
// is now an icon button in the top toolbar, standing on
// every page next to the Swap seat. The SELECTION decides
// the objects — a selected module translates itself; a
// selected index / deck / product translates the modules
// its references resolve to. The granularity is one version
// per module throughout: for a directly selected module,
// the in-use version (the very version the #30 card's cover
// shows — the three-key derivation); for a container, the
// version each entry actually resolves to (a locked entry's
// pinned version, a follow-latest entry's current one).
// The target language is NOT read off the Swap seat: the
// button opens a language menu (the global content-language
// list) and the pick names this run's target. A version
// that lacks the target language translates straight away;
// a version that already HAS it (the standing counterpart
// read — bound_langs_by_version, explicit bindings only
// since the rows-only caliber of 2026-12-05) is held
// back and asked about in ONE confirmation dialog for
// the whole batch.
//
// Execution is the 甲案 local pipeline, unchanged: this
// process's own AI settings build a qimu-core provider, the
// core chunked pipeline translates the version's fragment +
// scripts, and the draft lands in the local library. The
// organization server is never knocked; a module that does
// not stand in the local library is refused with the 甲案
// wording (server objects materialize locally first).
// Canonical (new-foundation) versions share the provider
// pipeline and the result shape, but land through the
// canonical channel (line UT): the source version's
// presented language group is translated page by page and
// lands as a new draft version in the same module, born
// with the machine review mark.
// ------------------------------------------------------------

/// One per-version translation job: the unit, the ONE
/// source version the granularity rule picked, the name the
/// dialogs and summaries call it by, and this run's target
/// language (its list name — the worker derives the code
/// and validates it against the library's own list, exactly
/// as the retired #31 row's runs did).
#[derive(Clone)]
pub(crate) struct TranslateJob {
    pub unit_id: String,
    pub version_id: String,
    pub unit_name: String,
    pub target_name: String,
}

/// The classification of one toolbar pick, computed by the
/// prep worker against the local library: the versions that
/// lack the target language (they start at once), the ones
/// that already have it (they wait for the one confirmation
/// dialog), and the tallies the final summary reports —
/// versions already standing in the target language (nothing
/// to do) and targets that do not stand in the local library
/// at all (refused, 甲案 wording).
pub(crate) struct TranslatePlan {
    pub missing: Vec<TranslateJob>,
    pub existing: Vec<TranslateJob>,
    pub same_lang: usize,
    pub refused: usize,
    pub target_name: String,
}

/// The selection, in container terms, as the click collected
/// it: direct module versions are already resolved (the
/// shown / in-use picks only the UI can see), while indexes
/// and products travel as ids — their reference resolution
/// runs on the prep worker against the local library, the
/// same assemblies the faces themselves read.
#[derive(Default)]
struct TranslateAsk {
    /// (unit id, version id, display name)
    direct: Vec<(String, String, String)>,
    /// (index id, branch)
    indexes: Vec<(String, String)>,
    /// (version id, unit display name) out of deck payloads
    /// the client already holds (an open deck, wall items).
    version_refs: Vec<(String, String)>,
    products: Vec<String>,
}

impl TranslateAsk {
    fn is_empty(&self) -> bool {
        self.direct.is_empty()
            && self.indexes.is_empty()
            && self.version_refs.is_empty()
            && self.products.is_empty()
    }
}

/// A standing toolbar-initiated batch: the queued jobs plus
/// the running tallies the completion summary speaks. Jobs
/// run one at a time through the standing worker channel —
/// `translating` names the job in flight, and each Done
/// either kicks the next job or finishes the batch.
pub(crate) struct TranslateBatch {
    queue: std::collections::VecDeque<TranslateJob>,
    current: Option<TranslateJob>,
    target_name: String,
    ok: usize,
    runs: i64,
    stub: bool,
    repaired: i64,
    unresolved: i64,
    errs: Vec<(String, String)>,
    refused: usize,
    same_lang: usize,
    done_units: Vec<String>,
}

impl TranslateBatch {
    fn new(target_name: String) -> Self {
        Self {
            queue: std::collections::VecDeque::new(),
            current: None,
            target_name,
            ok: 0,
            runs: 0,
            stub: false,
            repaired: 0,
            unresolved: 0,
            errs: Vec::new(),
            refused: 0,
            same_lang: 0,
            done_units: Vec::new(),
        }
    }
}

impl App {
    /// The toolbar's AI-translation seat (user ruling
    /// 2026-12-04): one icon button standing next to the
    /// Swap seat on every page the toolbar renders. No
    /// selection → the face shows, greyed, with the reason
    /// on hover (the toolbar's standing three-state rule).
    /// A pick in its language menu starts the run — the
    /// menu is the global content-language list, and the
    /// picked language is THIS run's target only; nothing
    /// is read off the Swap seat's state. While a batch is
    /// in flight the seat wears the active face and its
    /// hover carries the progress readout.
    pub(crate) fn translate_toolbar_seat(
        &mut self,
        ui: &mut egui::Ui,
        icons: ChromeIcons,
    ) {
        if self.translate_prepping
            || self.translating.is_some()
            || self.translate_batch.is_some()
        {
            let tip = match &self.translating {
                Some((_, done, total)) if *total > 0 => craft_i18n::fmt(
                    tr("翻译中… {done}/{total}"),
                    &[
                        ("done", &done.to_string()),
                        ("total", &total.to_string()),
                    ],
                ),
                _ => tr("翻译中…").to_string(),
            };
            // The in-flight face is the ACTIVE face (accent
            // fill + white glyph): `enabled` stays true here
            // on purpose — the shared helper folds it into
            // `.selected(enabled && selected)`, so passing
            // false would force the greyed face back. The
            // seat is still non-responsive while a batch
            // runs: this branch returns right after drawing
            // and the response is dropped, so no click can
            // open the menu.
            icons.tool_with_tip(
                ui,
                ChromeIcon::Globe,
                "AI 翻译",
                tip.as_str(),
                true,
                true,
                true,
            );
            return;
        }
        let (enabled, tip) = self.translate_seat_state();
        if !enabled {
            icons.tool_with_tip(
                ui,
                ChromeIcon::Globe,
                "AI 翻译",
                tip,
                false,
                false,
                true,
            );
            return;
        }
        let resp = icons.tool(ui, ChromeIcon::Globe, "AI 翻译", true, false, true);
        let mut pick: Option<(String, String)> = None;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(156.0);
            // The menu offers targets only: when every
            // version the selection would translate already
            // stands in ONE language, that language is not
            // a target — the old #31 row's own rule (its
            // list was the language list minus the shown
            // version's language). A mixed selection keeps
            // the full list; a version picked into its own
            // language is still caught by the prep's
            // same-language count for that version.
            // Resolved inside the popup so the candidate
            // walk runs only while the menu is open.
            let srcs = self.translate_source_codes();
            for (code, name) in self.content_language_pairs() {
                if srcs.len() == 1 && srcs[0] == code {
                    continue;
                }
                if ui.button(name.clone()).clicked() {
                    pick = Some((code.clone(), name.clone()));
                    ui.close();
                }
            }
        });
        if let Some((code, name)) = pick {
            self.begin_translate_selection(code, name);
        }
    }

    /// The source languages of the versions the current
    /// selection would translate, in first-seen order —
    /// the toolbar menu's filter input, resolved through
    /// the same candidate collection the prep worker runs
    /// (direct versions, container entries, product
    /// materials). A version the library does not hold
    /// contributes nothing: the prep refuses it in any
    /// case, so it cannot make the filter hide a target
    /// some translatable version still needs. Empty when
    /// the local library is not open or nothing resolves.
    fn translate_source_codes(&self) -> Vec<String> {
        let Some(local) = self.local.clone() else {
            return Vec::new();
        };
        let (cands, _) =
            collect_translate_candidates(&local, self.collect_translate_ask());
        let store = local.store.lock().unwrap();
        let mut codes: Vec<String> = Vec::new();
        for (_, vid, _) in &cands {
            let Ok(v) = store.get_version(vid) else {
                // A canonical candidate (line UT): its
                // source language is the group the version
                // presents — the same resolution the prep
                // classifies by, so menu and prep agree.
                if let Some(code) = canonical_source_language(&store, vid) {
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
                continue;
            };
            let code = {
                let own = lang_code_of(&v.lang);
                if own.is_empty() {
                    store
                        .get_rendition(&v.rendition_id)
                        .map(|r| lang_code_of(&r.lang))
                        .unwrap_or_default()
                } else {
                    own
                }
            };
            if !code.is_empty() && !codes.contains(&code) {
                codes.push(code);
            }
        }
        codes
    }

    /// Why the seat cannot start a run, when it cannot —
    /// the gates in their reading order: a one-language
    /// list leaves nothing to translate INTO; a detail
    /// standing in its language-switched view is read-only
    /// for writes (the standing carve-outs do not include
    /// translation); and with no selection anywhere there
    /// is no object.
    fn translate_seat_state(&self) -> (bool, &'static str) {
        if self.content_language_pairs().len() < 2 {
            return (false, "内容语言清单中暂无其他语言");
        }
        let switched = match self.page {
            Page::Index => false,
            Page::Showroom => matches!(
                self.showroom.stack.top(),
                SrFrame::Deck(d) if d.view_lang.is_some()
            ),
            Page::Products => matches!(
                self.products.stack.top(),
                ProductsFrame::Detail(d) if d.view_lang.is_some()
            ),
            _ => false,
        };
        if switched {
            return (false, "语言切换查看中，请先切回原文");
        }
        if !self.translate_selection_present() {
            return (false, "先选择要翻译的对象");
        }
        (true, "")
    }

    /// Whether the current page carries a selection the
    /// seat can act on — the cheap presence half of
    /// `collect_translate_ask`, mirroring the deck bar's
    /// target resolution face by face: an open detail is
    /// its own object; a wall answers with its effective
    /// selection (multi set, else the anchor card).
    fn translate_selection_present(&self) -> bool {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(_) => true,
                ContentFrame::Wall(_) => {
                    !self.wall_bar_targets().is_empty()
                        || (self.content.module_selected_id.is_some()
                            && !self.content.cache_open)
                }
            },
            Page::Index => {
                self.index.canonical_selected_id.is_some()
                    && self.index.canonical_history.is_none()
                    && !self.index.canonical_pins_open
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(_) => true,
                SrFrame::Wall => !self.showroom.targets().is_empty(),
            },
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(_) => true,
                ProductsFrame::Wall => {
                    !self.products.multi.is_empty() || self.products.selected.is_some()
                }
            },
            _ => false,
        }
    }

    /// Collect the current selection as a TranslateAsk.
    /// Direct module versions resolve HERE, from the
    /// payloads on screen — the #31 frame's shown version,
    /// and for wall cards the cover pair (`wall_cover_row`:
    /// the same three-key in-use derivation the card face
    /// itself runs, so the translated version is the very
    /// version the card shows; a draft-only block falls
    /// back to its working draft, the version its detail
    /// would show). Containers travel as ids or as the
    /// version references their held payloads already
    /// carry; the prep worker resolves the rest.
    fn collect_translate_ask(&self) -> TranslateAsk {
        let mut ask = TranslateAsk::default();
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    if let Some(cu) = &st.canonical {
                        // A canonical #31 frame (line UB,
                        // gap G-U1): the module translates at
                        // the version the face has on show —
                        // the frame's own selected version.
                        if let Some(vid) = &cu.selected_version {
                            ask.direct.push((
                                st.unit_id.clone(),
                                vid.clone(),
                                s(&cu.module, "name"),
                            ));
                        }
                    } else {
                        let prio = self.lang_priority_codes();
                        if let Some(shown) =
                            crate::content_detail::unit_wall_shown_version(st, &prio)
                        {
                            let vid = s(&shown, "id");
                            if !vid.is_empty() {
                                let unit =
                                    st.detail.get("unit").cloned().unwrap_or(json!({}));
                                ask.direct.push((
                                    st.unit_id.clone(),
                                    vid,
                                    self.obj_name(&unit, "name", None),
                                ));
                            }
                        }
                    }
                }
                ContentFrame::Wall(_) => {
                    let prio = self.lang_priority_codes();
                    for uid in self.wall_bar_targets() {
                        let Some(item) = self.units.iter().find(|it| {
                            it.get("unit")
                                .map(|u| s(u, "id") == uid)
                                .unwrap_or(false)
                        }) else {
                            continue;
                        };
                        let name = self.obj_name(&item["unit"], "name", None);
                        let rends = item
                            .get("renditions")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if let Some((_, v)) = wall_cover_row(&prio, &rends) {
                            let vid = s(&v, "id");
                            if !vid.is_empty() {
                                ask.direct.push((uid, vid, name));
                                continue;
                            }
                        }
                        // A draft-only block: its working
                        // draft is the version on show.
                        for row in &rends {
                            if let Some(w) = row.get("working") {
                                let vid = s(w, "id");
                                if !vid.is_empty() {
                                    ask.direct
                                        .push((uid.clone(), vid, name.clone()));
                                    break;
                                }
                            }
                        }
                    }
                    // The canonical #30 workspace's own
                    // selection (line UB, gap G-U1): the
                    // module selected in the workspace list,
                    // at the version its card face resolves.
                    if !self.content.cache_open {
                        if let Some(mid) = self.content.module_selected_id.clone() {
                            if let Some((vid, name)) =
                                self.canonical_module_seat_target(&mid)
                            {
                                ask.direct.push((mid, vid, name));
                            }
                        }
                    }
                }
            },
            Page::Index => {
                // The canonical index face (line UB, gap
                // G-U1): the active entry's resolved version,
                // or the whole open index's.
                for target in self.canonical_seat_targets() {
                    ask.direct.push(target);
                }
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(st) => {
                    push_entry_refs(&mut ask.version_refs, &st.item);
                }
                SrFrame::Wall => {
                    for id in self.showroom.targets() {
                        if let Some(item) = self.translate_find_showroom_item(&id) {
                            push_entry_refs(&mut ask.version_refs, &item);
                        }
                    }
                }
            },
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(st) => {
                    ask.products.push(st.product_id.clone());
                }
                ProductsFrame::Wall => {
                    if !self.products.multi.is_empty() {
                        ask.products.extend(self.products.multi.iter().cloned());
                    } else if let Some(sel) = &self.products.selected {
                        ask.products.push(sel.clone());
                    }
                }
            },
            _ => {}
        }
        ask
    }

    /// Find one showroom item payload among the lists the
    /// client already holds — the merged walls' entries
    /// first (their selection ids are the merged rows' own),
    /// then the plain local / live lists. The item's
    /// resolved entries are what a deck selection translates
    /// by; an item found nowhere contributes nothing (the
    /// prep plan then reports what it could not resolve).
    fn translate_find_showroom_item(&self, id: &str) -> Option<Value> {
        let hit = |e: &Value| Self::sr_entry_sel_id(e) == id || s(e, "id") == id;
        if let Some(e) = self.uni_entries().into_iter().find(|e| hit(e)) {
            return Some(e);
        }
        if let Some(e) = self.all_zone_entries().into_iter().find(|e| hit(e)) {
            return Some(e);
        }
        if let Some(e) = self.local_showroom.iter().find(|e| hit(e)) {
            return Some(e.clone());
        }
        if let Some(e) = self.showroom_live.iter().find(|e| hit(e)) {
            return Some(e.clone());
        }
        None
    }

    /// A language-menu pick landed: classify the selection
    /// on the prep worker, then let the plan drive — the
    /// missing versions start at once, the ones already
    /// holding the language wait for the one confirmation.
    pub(crate) fn begin_translate_selection(
        &mut self,
        target_code: String,
        target_name: String,
    ) {
        if self.translating.is_some()
            || self.translate_batch.is_some()
            || self.translate_prepping
        {
            self.say(tr("已有翻译正在进行，请稍候"));
            return;
        }
        let Some(local) = self.local.clone() else {
            self.say(tr("本地库未打开，无法本地翻译"));
            return;
        };
        let ask = self.collect_translate_ask();
        if ask.is_empty() {
            self.say(tr("先选择要翻译的对象"));
            return;
        }
        let tx = self.translate_tx.clone();
        let gen = self.translate_gen;
        self.translate_prepping = true;
        std::thread::spawn(move || {
            let plan = run_translate_prep(&local, ask, &target_code, target_name);
            let _ = tx.send(TranslateEvent::Prep(gen, plan));
        });
    }

    /// Land one prep plan: start the missing versions'
    /// batch immediately, and raise the ONE confirmation
    /// for the versions that already hold the language
    /// (its affirmative answer joins the same batch). When
    /// nothing can start and nothing needs asking, say why
    /// — a refusal (not in the local library) outranks the
    /// already-in-language note.
    pub(crate) fn apply_translate_plan(&mut self, plan: TranslatePlan) {
        let TranslatePlan {
            missing,
            existing,
            same_lang,
            refused,
            target_name,
        } = plan;
        if !missing.is_empty() {
            let mut batch = TranslateBatch::new(target_name.clone());
            batch.refused = refused;
            batch.same_lang = same_lang;
            batch.queue = missing.into();
            self.translate_batch = Some(batch);
            self.kick_translate_batch();
        }
        if !existing.is_empty() {
            // The tallies ride along for the batch the
            // affirmative answer may have to start itself.
            self.translate_prep_notes = Some((refused, same_lang));
            let names: Vec<String> = existing
                .iter()
                .map(|j| j.unit_name.clone())
                .filter(|n| !n.is_empty())
                .collect();
            let shown: Vec<String> = names
                .iter()
                .take(4)
                .map(|n| format!("《{n}》"))
                .collect();
            let mut body = format!(
                "{}：{}",
                tr("以下模块已有目标语言版本"),
                shown.join("、")
            );
            if names.len() > shown.len() {
                body += &craft_i18n::fmt(
                    tr("等 {n} 个模块"),
                    &[("n", &names.len().to_string())],
                );
            }
            body += &format!(
                "\n{}",
                tr("重新翻译将再生成一份译文草稿，已有版本不会被改动。")
            );
            self.overlays.push(Overlay::Confirm(ConfirmState {
                title: tr("这些模块已有目标语言版本").into(),
                body,
                confirm_label: tr("继续翻译").into(),
                danger: false,
                action: ConfirmAction::TranslateExisting(existing),
            }));
            return;
        }
        if self.translate_batch.is_none() {
            if refused > 0 {
                self.say(tr(
                    "该模块不在本地库中：本地翻译只处理本地对象，服务器对象请先保存到本地",
                ));
            } else if same_lang > 0 {
                self.say(craft_i18n::fmt(
                    tr("所选版本已是{lang}，无需翻译"),
                    &[("lang", &target_name)],
                ));
            } else {
                self.say(tr("未找到可翻译的版本"));
            }
        }
    }

    /// The confirmation's affirmative answer: the held-back
    /// jobs join the standing batch (or start one, carrying
    /// the prep tallies the dialog was raised over).
    pub(crate) fn enqueue_translate_existing(&mut self, jobs: Vec<TranslateJob>) {
        if jobs.is_empty() {
            return;
        }
        if self.translate_batch.is_none() {
            let target_name = jobs
                .first()
                .map(|j| j.target_name.clone())
                .unwrap_or_default();
            let mut batch = TranslateBatch::new(target_name);
            if let Some((refused, same_lang)) =
                self.translate_prep_notes.take()
            {
                batch.refused = refused;
                batch.same_lang = same_lang;
            }
            self.translate_batch = Some(batch);
        }
        if let Some(batch) = &mut self.translate_batch {
            batch.queue.extend(jobs);
        }
        self.kick_translate_batch();
    }

    /// Start the batch's next job, if none is in flight.
    /// The spawn is the retired #31 row's own: one worker
    /// thread per version, results riding the standing
    /// TranslateEvent channel under the standing generation.
    fn kick_translate_batch(&mut self) {
        if self.translating.is_some() {
            return;
        }
        let Some(local) = self.local.clone() else {
            return;
        };
        let job = match &mut self.translate_batch {
            Some(batch) => {
                let job = batch.queue.pop_front();
                if let Some(job) = &job {
                    batch.current = Some(job.clone());
                }
                job
            }
            None => None,
        };
        let Some(job) = job else {
            return;
        };
        let unit_id = job.unit_id.clone();
        let version_id = job.version_id.clone();
        let target = job.target_name.clone();
        let tx = self.translate_tx.clone();
        let gen = self.translate_gen;
        self.translating = Some((unit_id.clone(), 0, 0));
        std::thread::spawn(move || {
            let res =
                run_local_translate(&local, &unit_id, &version_id, &target, &tx, gen);
            let _ = tx.send(TranslateEvent::Done(gen, res));
        });
    }

    /// One worker result landed (the main-loop drain hands
    /// it here with the in-flight marker already taken).
    /// Inside a batch the result is recorded and the next
    /// job kicked — or, the queue drained, the batch's one
    /// summary spoken. Outside a batch this is the standing
    /// single-run landing, verbatim.
    pub(crate) fn on_translate_done(
        &mut self,
        res: Result<Value, String>,
        finished: Option<(String, usize, usize)>,
    ) {
        if self.translate_batch.is_some() {
            let current = self.translate_batch.as_mut().and_then(|b| b.current.take());
            match res {
                Ok(v) => {
                    if let Some(b) = &mut self.translate_batch {
                        b.ok += 1;
                        b.runs += i(&v, "translated_runs");
                        if s(&v, "provider") == "stub" {
                            b.stub = true;
                        }
                        let gloss = v.get("glossary");
                        let gget = |k: &str| {
                            gloss
                                .and_then(|g| g.get(k))
                                .and_then(|x| x.as_i64())
                                .unwrap_or(0)
                        };
                        b.repaired += gget("repaired");
                        b.unresolved += gget("unresolved");
                        if let Some(job) = &current {
                            b.done_units.push(job.unit_id.clone());
                        }
                    }
                }
                Err(e) => {
                    if let Some(b) = &mut self.translate_batch {
                        let name = current
                            .as_ref()
                            .map(|j| j.unit_name.clone())
                            .unwrap_or_default();
                        b.errs.push((name, e));
                    }
                }
            }
            let more = self
                .translate_batch
                .as_ref()
                .map(|b| !b.queue.is_empty())
                .unwrap_or(false);
            if more {
                self.kick_translate_batch();
            } else {
                self.finish_translate_batch();
            }
            return;
        }
        match res {
            Ok(v) => {
                let runs = i(&v, "translated_runs");
                let gloss = v.get("glossary");
                let gget = |k: &str| {
                    gloss
                        .and_then(|g| g.get(k))
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0)
                };
                let mut m = if s(&v, "provider") == "stub" {
                    format!("已生成 stub 占位草稿（{runs} 个文本；未配置真实 AI，仅供流程预览，待校对）")
                } else {
                    format!("译文草稿已生成（{runs} 个文本，待校对）")
                };
                if gget("repaired") > 0 {
                    m += &format!("；术语已强制修正 {} 处", gget("repaired"));
                }
                if gget("unresolved") > 0 {
                    m += &format!("；术语未命中 {} 处，请人工校对", gget("unresolved"));
                }
                if let Some((uid, _, _)) = finished {
                    // Reload in place ONLY when the
                    // translated block's detail frame is
                    // the one on screen (audit H1): from
                    // anywhere else, navigating there
                    // would pop the frame the user is on
                    // and silently discard its unsaved
                    // drafts. The translation is saved
                    // server-side; opening the block
                    // later reads it fresh.
                    let on_frame = matches!(
                        self.content.stack.top(),
                        ContentFrame::Unit(st) if st.unit_id == uid
                    );
                    if on_frame {
                        self.say(m);
                        self.reload_unit_detail(&uid);
                    } else {
                        self.say(format!(
                            "{m}（译文已写入该模块，打开时即为最新）"
                        ));
                    }
                } else {
                    self.say(m);
                }
            }
            Err(e) => self.say(format!("翻译失败：{e}")),
        }
    }

    /// The batch drained: speak ONE summary (generated
    /// drafts, glossary tallies, failures, and the prep
    /// tallies the summary owes), and reload the open
    /// module detail when its module was among the
    /// translated — the batch form of the single-run
    /// landing's in-place reload.
    fn finish_translate_batch(&mut self) {
        let Some(b) = self.translate_batch.take() else {
            return;
        };
        let mut parts: Vec<String> = Vec::new();
        if b.ok > 0 {
            if b.stub {
                parts.push(craft_i18n::fmt(
                    tr("已生成 {n} 份 stub 占位草稿（未配置真实 AI，仅供流程预览，待校对）"),
                    &[("n", &b.ok.to_string())],
                ));
            } else {
                parts.push(craft_i18n::fmt(
                    tr("译文草稿已生成 {n} 份（共 {runs} 个文本，待校对）"),
                    &[
                        ("n", &b.ok.to_string()),
                        ("runs", &b.runs.to_string()),
                    ],
                ));
            }
        }
        if b.repaired > 0 {
            parts.push(craft_i18n::fmt(
                tr("术语已强制修正 {n} 处"),
                &[("n", &b.repaired.to_string())],
            ));
        }
        if b.unresolved > 0 {
            parts.push(craft_i18n::fmt(
                tr("术语未命中 {n} 处，请人工校对"),
                &[("n", &b.unresolved.to_string())],
            ));
        }
        if !b.errs.is_empty() {
            let (name, err) = &b.errs[0];
            parts.push(craft_i18n::fmt(
                tr("{n} 个模块翻译失败（{name}：{err}）"),
                &[
                    ("n", &b.errs.len().to_string()),
                    ("name", name),
                    ("err", err),
                ],
            ));
        }
        if b.refused > 0 {
            parts.push(craft_i18n::fmt(
                tr("另有 {n} 个模块不在本地库中，已跳过"),
                &[("n", &b.refused.to_string())],
            ));
        }
        let m = if parts.is_empty() {
            craft_i18n::fmt(
                tr("所选版本已是{lang}，无需翻译"),
                &[("lang", &b.target_name)],
            )
        } else {
            parts.join("；")
        };
        self.say(m);
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if b.done_units.iter().any(|u| u == &st.unit_id) {
                let uid = st.unit_id.clone();
                self.reload_unit_detail(&uid);
            }
        }
    }
}

/// Flatten one payload's resolved entries into version
/// references: (version id, the entry's unit display name).
/// One row shape everywhere — deck items, index details.
/// A canon-anchored payload carries its references as
/// canonical entries instead (line UB, gap G-U1): each
/// entry's resolved version id, the version its reference
/// resolves to — the same target the deck face presents.
fn push_entry_refs(refs: &mut Vec<(String, String)>, payload: &Value) {
    if let Some(rows) = payload["resolved_entries"].as_array() {
        for row in rows {
            let vid = s(&row["resolved"], "id");
            if !vid.is_empty() {
                refs.push((vid, s(row, "unit_name")));
            }
        }
    }
    if let Some(rows) = payload["canon_entries"].as_array() {
        for row in rows {
            let vid = s(row, "version_id");
            if !vid.is_empty() {
                refs.push((vid, String::new()));
            }
        }
    }
}

/// The prep worker's candidate-side twin of
/// `push_entry_refs`: the rows a container resolution adds
/// carry no unit hint — the classification resolves the
/// unit from the version itself.
fn push_cand_refs(
    cands: &mut Vec<(String, String, String)>,
    payload: &Value,
) {
    let mut refs: Vec<(String, String)> = Vec::new();
    push_entry_refs(&mut refs, payload);
    for (vid, name) in refs {
        cands.push((String::new(), vid, name));
    }
}

/// Resolve an ask into its candidate versions — one per
/// version id, however many containers named it — against
/// the local library (index details through the library's
/// own assemblies; products contribute no candidates —
/// their materials' translation targets are retired,
/// line R7b — but a product this library does not hold
/// counts as refused). The prep worker and the toolbar
/// menu's source-language filter share this one
/// resolution, so the two can never disagree about what
/// the selection would translate. Returns the candidates
/// and the refusal count.
fn collect_translate_candidates(
    local: &crate::local_store::LocalStore,
    ask: TranslateAsk,
) -> (Vec<(String, String, String)>, usize) {
    let mut cands: Vec<(String, String, String)> = Vec::new();
    let mut refused = 0usize;
    for (uid, vid, name) in &ask.direct {
        cands.push((uid.clone(), vid.clone(), name.clone()));
    }
    for (vid, name) in &ask.version_refs {
        cands.push((String::new(), vid.clone(), name.clone()));
    }
    for (index_id, branch) in &ask.indexes {
        match local.index_detail(index_id, branch) {
            Some(detail) => push_cand_refs(&mut cands, &detail),
            None => refused += 1,
        }
    }
    // Products contribute no candidates: their legacy
    // deck / index materials' translation targets are
    // retired (line R7b), and canonical materials are
    // translated from their own faces (the module /
    // index selections above), never through the
    // product container. A product this library does
    // not hold still counts as refused.
    for pid in &ask.products {
        let held = {
            let store = local.store.lock().unwrap();
            store.get_product(pid).is_ok()
        };
        if !held {
            refused += 1;
        }
    }
    // One job per version, however many containers named it.
    let mut seen: Vec<String> = Vec::new();
    cands.retain(|(_, vid, _)| {
        if seen.iter().any(|x| x == vid) {
            false
        } else {
            seen.push(vid.clone());
            true
        }
    });
    (cands, refused)
}

/// The prep worker: classify each candidate against the
/// target language under one store lock. A candidate whose
/// version does not stand in this library is refused
/// (server-held — materialize first, the 甲案 rule); one
/// already standing in the target language counts as
/// same-language; one whose bound-language digest names
/// the target counts as existing; the rest are missing
/// and translate straight away. A candidate naming a
/// canonical module version classifies by the same rules
/// against the canonical model (line UT, see
/// `classify_canonical_candidate`): the presented language
/// group is its source, and a group already standing in
/// the target makes it existing.
fn run_translate_prep(
    local: &crate::local_store::LocalStore,
    ask: TranslateAsk,
    target_code: &str,
    target_name: String,
) -> TranslatePlan {
    let (cands, refused) = collect_translate_candidates(local, ask);
    let mut plan = TranslatePlan {
        missing: Vec::new(),
        existing: Vec::new(),
        same_lang: 0,
        refused,
        target_name: target_name.clone(),
    };
    let store = local.store.lock().unwrap();
    let mut bound_cache: std::collections::HashMap<
        String,
        Vec<(String, Vec<String>)>,
    > = std::collections::HashMap::new();
    for (hint, vid, name) in cands {
        let Ok(v) = store.get_version(&vid) else {
            // Not a legacy version: a canonical module
            // version classifies against the canonical
            // model instead (line UT) and enters the same
            // queues — only a version NEITHER model holds
            // is a refusal.
            match classify_canonical_candidate(
                &store,
                &vid,
                &name,
                target_code,
                &target_name,
            ) {
                CanonicalClass::Missing(job) => plan.missing.push(job),
                CanonicalClass::Existing(job) => plan.existing.push(job),
                CanonicalClass::SameLang => plan.same_lang += 1,
                CanonicalClass::Refused => plan.refused += 1,
            }
            continue;
        };
        let Ok(rend) = store.get_rendition(&v.rendition_id) else {
            plan.refused += 1;
            continue;
        };
        let uid = if !hint.is_empty() {
            hint.clone()
        } else {
            rend.unit_id.clone()
        };
        let Ok(unit) = store.get_unit(&uid) else {
            plan.refused += 1;
            continue;
        };
        let name = if name.is_empty() {
            unit.name.clone()
        } else {
            name
        };
        let src_code = {
            let own = lang_code_of(&v.lang);
            if own.is_empty() {
                lang_code_of(&rend.lang)
            } else {
                own
            }
        };
        if src_code == target_code {
            plan.same_lang += 1;
            continue;
        }
        let bound = bound_cache
            .entry(uid.clone())
            .or_insert_with(|| {
                store.bound_langs_by_version(&uid).unwrap_or_default()
            });
        let has = bound.iter().any(|(id, langs)| {
            id == &vid && langs.iter().any(|c| lang_code_of(c) == target_code)
        });
        let job = TranslateJob {
            unit_id: uid,
            version_id: vid,
            unit_name: name,
            target_name: target_name.clone(),
        };
        if has {
            plan.existing.push(job);
        } else {
            plan.missing.push(job);
        }
    }
    plan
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
    // A canonical (new-foundation) version does not stand
    // in the legacy store at all: it lands through the
    // canonical channel (line UT), which shares this
    // worker's provider pipeline and result shape.
    let canonical = {
        let store = local.store.lock().unwrap();
        store.get_version(version_id).is_err()
            && matches!(store.get_module_version(version_id), Ok(Some(_)))
    };
    if canonical {
        return run_local_translate_canonical(local, unit_id, version_id, target_raw, tx, gen);
    }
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
    // No pairing rows are written at a translation's
    // birth (version-set model, user ruling 2026-12-05
    // 15:56): the retired loop filed one positional "ai"
    // row per page, but rows no longer define membership
    // anywhere. The draft joins the source's set only
    // when it formalizes through the matched channel
    // (taking the set's number); until then it stands as
    // its own unnumbered draft, and its provenance lives
    // in its note above.
    // Review mark (user ruling 2026-12-04): a version born
    // from AI translation carries the machine mark from
    // birth — the pure reminder bit the 人工复核 seat later
    // clears once a human has reviewed the version.
    // Do not swallow persistence failures: remove the draft
    // so callers never receive a successful, unmarked translation.
    if let Err(mark_err) = store.set_review_mark(&version.id, "machine") {
        if let Err(cleanup_err) = store.delete_version(&version.id) {
            return Err(craft_i18n::fmt(
                tr("译文草稿已生成，但机翻标记写入失败（{mark_err}），且清理草稿失败（{cleanup_err}）"),
                &[
                    ("mark_err", &mark_err.to_string()),
                    ("cleanup_err", &cleanup_err.to_string()),
                ],
            ));
        }
        return Err(craft_i18n::fmt(
            tr("机翻标记写入失败，已回滚译文草稿：{mark_err}"),
            &[("mark_err", &mark_err.to_string())],
        ));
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

/// The presented language of a canonical module version:
/// the group the global content-language preference
/// resolves to (the base-language order as fallback), else
/// the version's first group. This is the group the
/// canonical faces present for the version, so it is the
/// group a translation of "the version on show" translates
/// FROM — the prep's classification, the toolbar menu's
/// source filter and the canonical worker share this one
/// resolution and cannot disagree.
fn canonical_source_language(store: &qimu_core::store::Store, version_id: &str) -> Option<String> {
    let langs = store.list_module_languages(version_id).ok()?;
    if langs.is_empty() {
        return None;
    }
    if let Ok(Some(lc)) =
        store.resolve_module_language_with_fallback(version_id, &store.content_language(), None)
    {
        return Some(lc.language);
    }
    langs.first().map(|lc| lc.language.clone())
}

/// How one canonical candidate classifies against the
/// target language (line UT): the canonical twin of the
/// legacy prep rules — the presented group is the source,
/// a version already holding a group in the target waits
/// for the one confirmation, and only a version held by
/// neither model is a refusal.
enum CanonicalClass {
    Missing(TranslateJob),
    Existing(TranslateJob),
    SameLang,
    Refused,
}

fn classify_canonical_candidate(
    store: &qimu_core::store::Store,
    version_id: &str,
    name_hint: &str,
    target_code: &str,
    target_name: &str,
) -> CanonicalClass {
    let Ok(Some(mv)) = store.get_module_version(version_id) else {
        return CanonicalClass::Refused;
    };
    let Ok(langs) = store.list_module_languages(version_id) else {
        return CanonicalClass::Refused;
    };
    let name = if !name_hint.is_empty() {
        name_hint.to_string()
    } else {
        store
            .get_module_record(&mv.module_id)
            .ok()
            .flatten()
            .map(|m| m.name)
            .unwrap_or_default()
    };
    let job = TranslateJob {
        unit_id: mv.module_id.clone(),
        version_id: version_id.to_string(),
        unit_name: name,
        target_name: target_name.to_string(),
    };
    if langs.is_empty() {
        // Nothing to translate FROM: the job still runs,
        // so the batch summary names the failure instead
        // of the candidate vanishing into a tally.
        return CanonicalClass::Missing(job);
    }
    let target_code = target_code.trim().to_ascii_lowercase();
    if canonical_source_language(store, version_id).as_deref() == Some(target_code.as_str()) {
        return CanonicalClass::SameLang;
    }
    if langs.iter().any(|lc| lc.language == target_code) {
        return CanonicalClass::Existing(job);
    }
    CanonicalClass::Missing(job)
}

/// Remove a just-landed canonical translation draft after
/// a landing failure: the draft goes to the recycle bin
/// and is purged from it, so no unmarked or half-landed
/// translation draft survives anywhere — the canonical
/// form of the legacy worker's delete-the-draft rollback.
/// Returns the cleanup error, when there was one.
fn rollback_canonical_translation_draft(
    store: &mut qimu_core::store::Store,
    draft_id: &str,
) -> Option<String> {
    if let Err(e) = store.delete_module_version(draft_id) {
        return Some(e);
    }
    if let Err(e) = store.purge_module_version(draft_id) {
        return Some(e);
    }
    None
}

/// The canonical translation landing (line UT): translate
/// one module version's presented language group into the
/// target language and land it as a NEW DRAFT version in
/// the same module carrying the target language group —
/// the canonical form of the legacy pipeline's
/// new-rendition draft (ruling 2026-12-04: a missing
/// language translates straight into a fresh draft; a
/// language the version already holds retranslates into
/// another draft after the one confirmation; standing
/// versions are never modified). Pages translate one by
/// one: slide runs through the core chunked pipeline, the
/// speaker notes alongside them and back into the page
/// package (notes are part of the page's content
/// identity), and each translated page is born as a new
/// page entity through the canonical content-write chain,
/// its fingerprint recomputed from the very bytes landed.
/// A page that cannot be translated fails the whole job
/// before anything lands — no half-finished draft is ever
/// reported as success. The draft is born with the
/// machine review mark; a mark failure rolls the whole
/// draft back, exactly as the legacy landing does.
fn run_local_translate_canonical(
    local: &crate::local_store::LocalStore,
    unit_id: &str,
    version_id: &str,
    target_raw: &str,
    tx: &std::sync::mpsc::Sender<TranslateEvent>,
    gen: u64,
) -> Result<Value, String> {
    use qimu_core::pptx::Package;
    use qimu_core::translate::{GlossaryPair, OpenAiCompat, StubTranslator, Translator};
    // One lock takes the snapshot: the source version, its
    // presented group's pages with their content bytes,
    // and the provider configuration + language whitelist
    // the legacy worker reads — the two landings share the
    // local AI channel and its settings verbatim.
    let (module_id, src_lang, pages, glossary, provider_cfg, codes) = {
        let store = local.store.lock().unwrap();
        let mv = store
            .get_module_version(version_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| tr("源版本不在本地库中").to_string())?;
        if !unit_id.is_empty() && mv.module_id != unit_id {
            return Err(tr("版本不属于该模块").into());
        }
        let src_lang = canonical_source_language(&store, version_id)
            .ok_or_else(|| tr("源版本没有可翻译的语言内容").to_string())?;
        let page_rows = store
            .list_module_pages(version_id, &src_lang)
            .map_err(|e| e.to_string())?;
        let mut pages: Vec<(qimu_core::module_model::Page, Vec<u8>)> = Vec::new();
        for page in page_rows {
            let bytes = store
                .get_module_page_content(&page.id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| {
                    craft_i18n::fmt(
                        tr("页面「{title}」没有可读的内容包，无法翻译"),
                        &[("title", &page.title)],
                    )
                })?;
            pages.push((page, bytes));
        }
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
            mv.module_id.clone(),
            src_lang,
            pages,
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
    if target_lang == src_lang {
        return Err(craft_i18n::fmt(
            tr("所选版本已是{lang}，无需翻译"),
            &[("lang", &target_raw.to_string())],
        ));
    }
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

    // Prepare every page before translating any: each page
    // package must be the single-slide package the
    // canonical content chain writes, and the progress
    // denominator is the whole job's run count.
    let mut prepared: Vec<(Package, usize, String)> = Vec::new();
    let mut grand_total = 0usize;
    for (page, bytes) in &pages {
        let pkg = Package::load(bytes)?;
        let slides = qimu_core::pptx::slides(&pkg).map_err(|e| e.to_string())?;
        if slides.len() != 1 {
            return Err(craft_i18n::fmt(
                tr("页面「{title}」的内容包不是单页包，无法翻译"),
                &[("title", &page.title)],
            ));
        }
        let n = qimu_core::translate::count_translatable_runs(&pkg)?;
        grand_total += n;
        if !page.notes_text.trim().is_empty() {
            grand_total += 1;
        }
        prepared.push((pkg, n, page.notes_text.clone()));
    }

    struct TranslatedPage {
        bytes: Vec<u8>,
        fingerprint: String,
        title: String,
        description: String,
        notes_text: String,
    }
    let mut translated: Vec<TranslatedPage> = Vec::new();
    let mut total_runs = 0usize;
    let mut gloss = qimu_core::translate::GlossaryReport::default();
    let mut base = 0usize;
    for (idx, (pkg, pkg_runs, notes)) in prepared.into_iter().enumerate() {
        let (mut new_pkg, run_count, rep) = {
            let mut cb = |d: usize, _t: usize| {
                let _ = tx.send(TranslateEvent::Progress(gen, base + d, grand_total));
            };
            qimu_core::translate::translate_package_chunked(
                &pkg,
                translator.as_ref(),
                &target_lang,
                &glossary,
                &mut cb,
            )?
        };
        gloss.merge(rep);
        total_runs += run_count;
        base += pkg_runs;
        // Translate the speaker notes too, and write them
        // into the package (the legacy run's own
        // discipline): the notes are part of the page's
        // content identity, so the new entity's package
        // must carry them for its fingerprint to describe
        // them.
        let mut notes_text = String::new();
        let mut notes_in_package = true;
        if !notes.trim().is_empty() {
            let (out, rep) = {
                let mut cb = |d: usize, _t: usize| {
                    let _ = tx.send(TranslateEvent::Progress(gen, base + d, grand_total));
                };
                qimu_core::translate::translate_texts_chunked(
                    translator.as_ref(),
                    std::slice::from_ref(&notes),
                    &target_lang,
                    &glossary,
                    &mut cb,
                )?
            };
            gloss.merge(rep);
            notes_text = out.into_iter().next().unwrap_or_default();
            notes_in_package =
                qimu_core::pptx::set_notes_text_or_create(&mut new_pkg, 0, &notes_text);
            base += 1;
        }
        let new_bytes = new_pkg.to_bytes()?;
        // The fingerprint and the card metadata are taken
        // from the very bytes being landed (the content
        // chain's discipline): when the notes could not be
        // written into the package, the fingerprint stays
        // blank — pending recompute, never a value that
        // describes other content.
        let check = Package::load(&new_bytes)?;
        let check_slides = qimu_core::pptx::slides(&check).map_err(|e| e.to_string())?;
        if check_slides.len() != 1 {
            return Err(tr("译文页面包页数异常，已放弃整单翻译").into());
        }
        let fingerprint = if notes_in_package {
            check_slides[0].fingerprint.clone()
        } else {
            String::new()
        };
        let xml = check.get_text(&check_slides[0].part)?;
        let mut title = qimu_core::text::slide_title(&xml);
        if title.is_empty() {
            title = pages[idx].0.title.clone();
        }
        let mut description = qimu_core::text::slide_desc(&xml);
        if description.is_empty() {
            description = pages[idx].0.description.clone();
        }
        translated.push(TranslatedPage {
            bytes: new_bytes,
            fingerprint,
            title,
            description,
            notes_text,
        });
    }

    // Land in one lock: a new draft version in the source's
    // own module, carrying only the target language group,
    // its pages in the source group's order.
    let mut store = local.store.lock().unwrap();
    let draft = store.create_module_version(
        &module_id,
        qimu_core::module_model::VersionKind::Draft,
        None,
    )?;
    let landed = (|| -> Result<(), String> {
        for page in &translated {
            store.append_module_page_content_with_notes(
                &draft.id,
                &target_lang,
                &page.bytes,
                &page.fingerprint,
                &page.title,
                &page.description,
                &page.notes_text,
            )?;
        }
        Ok(())
    })();
    if let Err(land_err) = landed {
        let _ = rollback_canonical_translation_draft(&mut store, &draft.id);
        return Err(land_err);
    }
    // Review mark (user ruling 2026-12-04): a version born
    // from AI translation carries the machine mark from
    // birth — the pure reminder bit the 人工复核 seat later
    // clears once a human has reviewed the version.
    // Do not swallow persistence failures: remove the draft
    // so callers never receive a successful, unmarked translation.
    if let Err(mark_err) = store.set_review_mark(&draft.id, "machine") {
        if let Some(cleanup_err) = rollback_canonical_translation_draft(&mut store, &draft.id) {
            return Err(craft_i18n::fmt(
                tr("译文草稿已生成，但机翻标记写入失败（{mark_err}），且清理草稿失败（{cleanup_err}）"),
                &[
                    ("mark_err", &mark_err.to_string()),
                    ("cleanup_err", &cleanup_err.to_string()),
                ],
            ));
        }
        return Err(craft_i18n::fmt(
            tr("机翻标记写入失败，已回滚译文草稿：{mark_err}"),
            &[("mark_err", &mark_err.to_string())],
        ));
    }
    Ok(json!({
        "version": draft,
        "provider": provider_name,
        "translated_runs": total_runs,
        "glossary": {
            "checked": gloss.checked,
            "repaired": gloss.repaired,
            "unresolved": gloss.unresolved,
        },
    }))
}
