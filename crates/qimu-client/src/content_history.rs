use super::*;
use crate::content_detail::{page_id_at, row_using_version};

// ----------------------------------------------------------------
// #101 内容块详情 — 历史版本墙簇. Split from content_detail.rs
// (structure audit §4): unit_history_ui, the working / numbered
// version cards, the history thumbnail strip and drag resolve,
// plus the vh_* paint helpers the cards share.
// ----------------------------------------------------------------

/// Pages of `version` whose entity ids do not occur in
/// `head` — the prototype's 新增 count for a draft publish.
fn added_pages(version: &Value, head: Option<&Value>) -> usize {
    let Some(head) = head else {
        return i(version, "page_count").max(0) as usize;
    };
    let head_ids: Vec<String> = head
        .get("pages")
        .and_then(Value::as_array)
        .map(|pages| pages.iter().map(|p| s(p, "id")).collect())
        .unwrap_or_default();
    version
        .get("pages")
        .and_then(Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .filter(|p| !head_ids.contains(&s(p, "id")))
                .count()
        })
        .unwrap_or_else(|| i(version, "page_count").max(0) as usize)
}

/// The #31 bind pick's target strip, resolved per frame
/// (user ruling 2026-12-01): the module language's latest
/// published version — bindings address published
/// versions, the module candidates' own rule — with every
/// page's state against the pick's binding snapshot:
/// (bound, occupied) per slot, plus the pick's effective
/// selection for the washes.
#[derive(Clone)]
pub(super) struct Bind31Strip {
    pub target_version_id: String,
    pub page_ids: Vec<String>,
    pub states: Vec<(bool, bool)>,
    pub selected: Vec<String>,
}

/// A candidate press on a numbered history thumbnail
/// (history drag-add, user supplement 2026-12-01): the
/// source version + slot and the shared long-press gate,
/// with the grab point and thumb size for the ghost.
/// DORMANT since the 2026-12-02 press-ownership ruling
/// (thumbnails on the version face carry no drag of
/// their own): nothing arms it any more; the type and
/// the UnitState fields hang on it are kept only until
/// a cleanup pass reaps them together with the
/// DetailAct::InsertDraggedPages variant.
#[derive(Clone)]
pub(super) struct HistAddPress {
    pub version_id: String,
    pub slot: usize,
    pub gate: LongPressGate,
    pub grab: egui::Vec2,
    pub size: egui::Vec2,
}

/// Shared context for one history line's rendering.
/// Right-click language marking (user rulings 2026-12-01
/// and 2026-12-03): the line a card's version belongs to.
/// The WORKING card's strip carries one in page-selection
/// form (its pages hold the #31 page selection — a subset
/// migrates; a full set would be the draft's own relabel,
/// which the run side refuses under decision point 4);
/// numbered cards' strips and every card's background
/// layer carry one in whole-version form (their pages are
/// inert snapshots — the card marks its own version).
/// `form` / `rows` fed the collision pre-check of the
/// pre-per-version model; that model has no collisions,
/// and the fields ride along until the wall's next rework.
#[derive(Clone)]
struct HistMarkCtx {
    rendition_id: String,
    form: String,
    lang: String,
    rows: Vec<RendRow>,
    /// The face's super-admin flag, carried so the shared
    /// card menu can gate its 修订版本号 item on exactly the
    /// card head 改号 button's terms.
    is_super: bool,
}

struct HistCtx {
    row: RendRow,
    /// The version the line is using (USE_SEL ?? the current
    /// published head).
    using_id: Option<String>,
    /// The current published head version (first normal in
    /// payload order), for 新增 counts and derivations.
    head_normal: Option<Value>,
    /// Languages per numbered version (user ruling
    /// 2026-12-02, own-language half restored 2026-12-03):
    /// the version's own language first, then the languages
    /// its pages are bound to, in global priority order.
    /// These are the ONLY languages whose chips a card
    /// renders (see bound_langs_of).
    bound_langs: Vec<(String, Vec<String>)>,
    mounts: Vec<Value>,
    is_super: bool,
    my_name: String,
    /// Version ids a live edit lock names as its opened
    /// version (phase 2, the 「编辑中」 badge): both lock key
    /// shapes record the opened version on the row, so one
    /// list serves every numbered card.
    editing_versions: Vec<String>,
    /// Rendition ids whose one working-draft slot a live
    /// `work:` lock writes through: their working card
    /// wears the badge too — the draft is where the other
    /// window's saves will land.
    editing_work: Vec<String>,
}

/// A version's own language (language-per-version model,
/// user ruling 2026-12-03): since line A the version object
/// carries its own `lang`; an empty stamp falls back to
/// the containing rendition row's birth language.
fn hist_version_lang(version: &Value, row_lang: &str) -> String {
    let own = s(version, "lang");
    if own.is_empty() {
        row_lang.to_string()
    } else {
        own
    }
}

/// One history language's resolved state for one version:
/// an explicit mount wins; otherwise the derivation of
/// SPEC §10.7 (target language basis vs this version).
fn hist_lang_state(ctx: &HistCtx, detail: &Value, version: &Value, lang: &str) -> &'static str {
    let vid = s(version, "id");
    for m in &ctx.mounts {
        if s(m, "version_id") == vid && s(m, "lang") == lang {
            return match s(m, "state").as_str() {
                "synced" => "synced",
                "stale" => "stale",
                _ => "missing",
            };
        }
    }
    // Language-group target (language-per-version model):
    // the target is no longer a rendition LINE born with
    // the target language, but the group of versions across
    // the whole block whose OWN lang is the target language
    // (this version itself excluded — the group may live in
    // this version's own rendition). The group's
    // representative — an in-use version where one is
    // marked, else the latest published (normal) version —
    // is what this version's basis is compared against.
    let target_code = lang_code_of(lang);
    let mut representative: Option<Value> = None;
    let mut fallback: Option<Value> = None;
    if let Some(arr) = detail.get("renditions").and_then(Value::as_array) {
        for row in arr {
            let row_lang = s(&row["rendition"], "lang");
            let Some(versions) = row.get("versions").and_then(Value::as_array) else {
                continue;
            };
            let in_group = |v: &Value| {
                s(v, "id") != vid
                    && lang_code_of(&hist_version_lang(v, &row_lang)) == target_code
            };
            let use_sel = row.get("use_sel").and_then(Value::as_str).unwrap_or("");
            if representative.is_none() && !use_sel.is_empty() {
                representative = versions
                    .iter()
                    .find(|v| s(v, "id") == use_sel && in_group(v))
                    .cloned();
            }
            if fallback.is_none() {
                fallback = versions
                    .iter()
                    .find(|v| s(v, "status") == "normal" && in_group(v))
                    .cloned();
            }
        }
    }
    let Some(target_latest) = representative.or(fallback) else {
        return "missing";
    };
    let is_current = ctx
        .head_normal
        .as_ref()
        .is_some_and(|h| s(h, "id") == vid);
    if !is_current {
        return "missing";
    }
    if i(&target_latest, "basis_revision") >= i(version, "basis_revision") {
        "synced"
    } else {
        "stale"
    }
}

impl App {
    /// The live page-edit lock rows behind the version
    /// cards' 「编辑中」 badge (phase 2), through the App
    /// cache: read at most once per few seconds, so the
    /// history face's per-frame render never calls per
    /// frame, and another window's lock shows up (and
    /// clears) within the cadence. The dispatch list arm
    /// already filters to rows that still stand; a failed
    /// read (no local library — the locks are a
    /// local-library face) reads as no locks.
    fn edit_locks_cached(&mut self) -> Vec<Value> {
        let stale = self.edit_lock_cache.as_ref().map_or(true, |(at, _)| {
            at.elapsed() >= std::time::Duration::from_secs(3)
        });
        if stale {
            let locks = self
                .call_work("GET", "/v1/edit-locks", None)
                .ok()
                .and_then(|r| r.get("locks").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            self.edit_lock_cache = Some((std::time::Instant::now(), locks));
        }
        self.edit_lock_cache
            .as_ref()
            .map(|(_, locks)| locks.clone())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------
    // History (SPEC §7, histHtmlForBlk @2555): EVERY language
    // line of the block (version-wall full display, user
    // ruling 2026-12-03) — per line, the unnumbered
    // working-draft card always first, then the numbered
    // cards in display order, minus the binding-collapsed
    // ones. Card anatomy follows the final cascade
    // (SPEC §10.2); interactions follow §10.10 as amended
    // by the user's rulings: a card click only SELECTS
    // (accent border + ring; the wall never follows — the
    // bottom bar opens the selection), a thumbnail click
    // selects the thumbnail, a thumbnail double-click opens
    // #406 at that page, a card drag reorders its line, the
    // working card's edge drop is the 定号插入， and a card
    // dropped on another card's centre (or on any card of
    // another line) runs the version-card drop. Head
    // segments hide under width pressure in the prototype's
    // order (languages first, then badges).
    // ------------------------------------------------------------
    pub(super) fn unit_history_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        acts: &mut Vec<DetailAct>,
    ) {
        ui.add_space(20.0);
        // Section title (16px strong, plain line box) + the
        // standard section gap add_space(10) below it — the
        // settings section_title construction. A RichText
        // line_height does not create this distance (the
        // layouter centers the glyphs in the taller line box);
        // the 2026-12-01 line-height attempt is replaced by
        // this direct spacing.
        ui.label(egui::RichText::new(tr("版本管理")).strong().size(16.0));
        ui.add_space(10.0);
        let rows = rendition_rows(&st.detail);
        if rows.is_empty() {
            return;
        }
        let selected = rows
            .iter()
            .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
            .or_else(|| rows.first())
            .cloned()
            .unwrap();
        // Version-wall full display (user ruling
        // 2026-12-03): the wall renders EVERY language
        // group at all times, grouped by (form × version
        // language) in global language priority order —
        // the segctl's group choice no longer gates this
        // face (it still drives the page wall above and
        // the group a block opens on). While the bind31
        // pick owns the face it keeps the old single-line
        // form: the pick's target strip is the selected
        // line's working card, and the other lines would
        // only add drop targets the pick cannot use.
        let priority_order = self.lang_priority_codes();
        // Language-group display (language-per-version
        // model, design B13): each rendition row is split
        // into per-language sub-rows — the versions (and
        // the working draft, whose lang follows its seed
        // version) whose OWN language is the group's — and
        // the sub-rows of one group render under one group
        // header. The rendition survives only as the
        // container the cards' machinery keys on.
        let mut groups: Vec<(String, String, Vec<RendRow>)> = Vec::new();
        for row in &rows {
            let mut langs: Vec<String> = Vec::new();
            if let Some(w) = &row.working {
                let l = hist_version_lang(w, &row.lang);
                if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                    langs.push(l);
                }
            }
            for v in &row.versions {
                let l = hist_version_lang(v, &row.lang);
                if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                    langs.push(l);
                }
            }
            for lang in langs {
                let code = lang_code_of(&lang);
                let mut sub = row.clone();
                sub.lang = lang.clone();
                sub.versions.retain(|v| {
                    lang_code_of(&hist_version_lang(v, &row.lang)) == code
                });
                sub.working = row.working.clone().filter(|w| {
                    lang_code_of(&hist_version_lang(w, &row.lang)) == code
                });
                sub.latest = sub
                    .versions
                    .iter()
                    .find(|v| s(v, "status") == "normal")
                    .cloned()
                    .or_else(|| {
                        row.latest.clone().filter(|l| {
                            sub.versions.iter().any(|v| s(v, "id") == s(l, "id"))
                        })
                    });
                sub.use_sel = row
                    .use_sel
                    .clone()
                    .filter(|id| sub.versions.iter().any(|v| &s(v, "id") == id));
                sub.line_order.retain(|id| {
                    sub.versions.iter().any(|v| &s(v, "id") == id)
                        || sub
                            .working
                            .as_ref()
                            .is_some_and(|w| &s(w, "id") == id)
                });
                match groups
                    .iter_mut()
                    .find(|(f, l, _)| f == &row.form && lang_code_of(l) == code)
                {
                    Some((_, _, subs)) => subs.push(sub),
                    None => groups.push((row.form.clone(), lang, vec![sub])),
                }
            }
        }
        groups.sort_by_key(|(_, lang, _)| {
            priority_order
                .iter()
                .position(|c| c == &lang_code_of(lang))
                .unwrap_or(usize::MAX)
        });
        let selected_lang = row_using_version(&selected)
            .map(|v| hist_version_lang(&v, &selected.lang))
            .unwrap_or_else(|| selected.lang.clone());
        let hidden = self.hist_collapsed_versions(st, &rows, &priority_order);
        let strip = self.bind31_strip_for(st, &rows);
        st.bind31_target_rects.clear();
        let has_strip = strip.is_some();
        st.bind31_strip = strip;
        if has_strip {
            self.unit_history_line_ui(ui, st, acts, &rows, selected, &hidden, true);
            return;
        }
        let multi = groups.len() > 1;
        for (n, (_, lang, subs)) in groups.into_iter().enumerate() {
            if multi {
                if n > 0 {
                    ui.add_space(18.0);
                }
                ui.label(
                    egui::RichText::new(lang_display_name(&lang))
                        .size(13.0)
                        .strong(),
                );
                ui.add_space(6.0);
            }
            for (m, sub) in subs.into_iter().enumerate() {
                if m > 0 {
                    ui.add_space(12.0);
                }
                let line_selected = sub.rendition_id == selected.rendition_id
                    && lang_code_of(&sub.lang) == lang_code_of(&selected_lang);
                self.unit_history_line_ui(ui, st, acts, &rows, sub, &hidden, line_selected);
            }
        }
    }

    /// The binding-collapse set of the version wall (user
    /// ruling 2026-12-03): versions joined by page bindings
    /// — either direction, version-level connected
    /// components over the same edges bound_langs_of reads
    /// (missing-translation marks are not bindings) — form
    /// a group, and inside a group only the versions of the
    /// group's highest-priority language stay on the wall;
    /// the rest are display-collapsed (their data and
    /// bindings are untouched, and unbinding brings them
    /// back). Versions bound only to versions of OTHER
    /// blocks keep all their local cards: an outside end
    /// cannot collapse a card it does not share the wall
    /// with. Returns the version ids to hide.
    fn hist_collapsed_versions(
        &self,
        st: &UnitState,
        rows: &[RendRow],
        priority_order: &[String],
    ) -> std::collections::HashSet<String> {
        let mut lang_idx: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for row in rows {
            // Collapse keys on each version's OWN language
            // (language-per-version model): two versions of
            // one rendition can sit in different language
            // groups since line A, so the row's birth
            // language no longer speaks for its versions.
            let idx_of = |v: &Value| {
                priority_order
                    .iter()
                    .position(|c| {
                        c == &lang_code_of(&hist_version_lang(v, &row.lang))
                    })
                    .unwrap_or(usize::MAX)
            };
            if let Some(w) = &row.working {
                let idx = idx_of(w);
                lang_idx.insert(s(w, "id"), idx);
            }
            for v in &row.versions {
                let idx = idx_of(v);
                lang_idx.insert(s(v, "id"), idx);
            }
        }
        let mut parent: std::collections::HashMap<String, String> = lang_idx
            .keys()
            .map(|id| (id.clone(), id.clone()))
            .collect();
        fn uf_find(
            parent: &mut std::collections::HashMap<String, String>,
            x: &str,
        ) -> String {
            let mut root = x.to_string();
            while parent.get(&root).is_some_and(|p| p != &root) {
                root = parent[&root].clone();
            }
            let mut cur = x.to_string();
            while parent.get(&cur).is_some_and(|p| p != &root) {
                let next = parent[&cur].clone();
                parent.insert(cur, root.clone());
                cur = next;
            }
            root
        }
        let mut joined: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for b in &st.bindings {
            if s(b, "kind") == "missing" || i(b, "to_slot") < 0 {
                continue;
            }
            let (f, t) = (s(b, "from_version_id"), s(b, "to_version_id"));
            if f.is_empty()
                || t.is_empty()
                || f == t
                || !lang_idx.contains_key(&f)
                || !lang_idx.contains_key(&t)
            {
                continue;
            }
            joined.insert(f.clone());
            joined.insert(t.clone());
            let (rf, rt) = (uf_find(&mut parent, &f), uf_find(&mut parent, &t));
            if rf != rt {
                parent.insert(rf, rt);
            }
        }
        let mut group_min: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for id in &joined {
            let root = uf_find(&mut parent, id);
            let idx = lang_idx[id];
            let e = group_min.entry(root).or_insert(usize::MAX);
            if idx < *e {
                *e = idx;
            }
        }
        let mut hidden = std::collections::HashSet::new();
        for id in &joined {
            let root = uf_find(&mut parent, id);
            if lang_idx[id] > group_min[&root] {
                hidden.insert(id.clone());
            }
        }
        hidden
    }

    /// ONE language line of the version wall: its working
    /// card first, then the numbered cards in display
    /// order, minus the binding-collapsed ones (see
    /// hist_collapsed_versions). `line_selected` marks the
    /// segctl's line — the bind31 strip, the working-card
    /// selection bookkeeping and the paste seams belong to
    /// it; every line renders its cards and takes part in
    /// drag resolution, so a version card can be dragged
    /// onto any visible card of any line.
    #[allow(clippy::too_many_arguments)]
    fn unit_history_line_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        acts: &mut Vec<DetailAct>,
        rows: &[RendRow],
        row: RendRow,
        hidden: &std::collections::HashSet<String>,
        line_selected: bool,
    ) {
        let head_normal = row
            .versions
            .iter()
            .find(|v| s(v, "status") == "normal")
            .cloned();
        let using_id = row
            .use_sel
            .clone()
            .or_else(|| head_normal.as_ref().map(|v| s(v, "id")));
        // Languages per version (user ruling 2026-12-02
        // 22:27, own-language half restored 2026-12-03):
        // the version's OWN language first, then every
        // language with a page of this version bound in it
        // (bound_langs_of) in global priority order. The
        // batch45 narrowing to bindings alone had dropped
        // the own chip the page cards and the #30 cards
        // kept — the set is own ∪ bound, NOT the block's
        // other language lines (batch44's all-lines display
        // stays retired: a language with no binding to this
        // version wears no chip on it).
        let priority_order = self.lang_priority_codes();
        let bound_langs: Vec<(String, Vec<String>)> = row
            .versions
            .iter()
            .map(|v| {
                let vid = s(v, "id");
                // The card's own-language chip reads the
                // VERSION's own language (language-per-
                // version model), not the rendition row's
                // birth language.
                let own_code = lang_code_of(&hist_version_lang(v, &row.lang));
                let mut langs =
                    bound_langs_of(&st.bindings, &st.detail, &self.units, &vid, None);
                sort_langs_by_priority(&mut langs, &priority_order);
                if !own_code.is_empty()
                    && !langs.iter().any(|l| lang_code_of(l) == own_code)
                {
                    langs.insert(0, own_code.clone());
                }
                (vid, langs)
            })
            .collect();
        // Page edit lock badges (phase 2): which versions
        // a live lock names, and which renditions' working
        // slots one writes through.
        let locks = self.edit_locks_cached();
        let editing_versions: Vec<String> = locks
            .iter()
            .map(|l| s(l, "version_id"))
            .filter(|v| !v.is_empty())
            .collect();
        let editing_work: Vec<String> = locks
            .iter()
            .filter(|l| s(l, "lock_key").starts_with("work:"))
            .map(|l| s(l, "rendition_id"))
            .filter(|v| !v.is_empty())
            .collect();
        let ctx = HistCtx {
            using_id,
            head_normal,
            bound_langs,
            mounts: st
                .detail
                .get("lang_mounts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            is_super: self.role() == "super",
            my_name: self
                .user
                .as_ref()
                .and_then(|u| u.get("display_name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            editing_versions,
            editing_work,
            row,
        };
        // Bind31 (user ruling 2026-12-01): the pick's
        // target strip was resolved once by
        // unit_history_ui into the frame scratch — the
        // thumbs below read their state from it — and the
        // hint says how the face works while the pick owns
        // it. The strip lives on the selected line only.
        let has_strip = st.bind31_strip.is_some();
        if has_strip {
            ui.label(
                egui::RichText::new(tr("点选目标版本的页完成绑定，或把页拖到顶部当前页缩略图上"))
                    .size(12.5)
                    .color(palette_color(ACCENT_DEEP)),
            );
            ui.add_space(6.0);
        }
        if line_selected && ctx.row.working.is_none() {
            st.selected_working_card = false;
            // The visual source follows the functional
            // flag: a working card that no longer exists
            // cannot stay lit, nor light up again if one
            // reappears.
            if matches!(st.visual_sel, Some(UnitVisualSel::WorkingCard)) {
                st.visual_sel = None;
            }
        }
        let versions = display_versions(&ctx.row);
        // Whole-card right-click language marking (user
        // ruling 2026-12-01, the version-card extension of
        // the page marking): the cards are not widgets —
        // their selection and drags resolve from raw
        // pointer state in hist_drag_resolve — so the menu
        // rides an interact layer over each card's
        // PREVIOUS-frame rect (the hist_card_h
        // measured-height precedent), created here, before
        // this frame's cards are drawn. The layer therefore
        // sits UNDER the card's own widgets: buttons and
        // thumbnails keep their clicks, and the layer only
        // hears the card's background — head, caption and
        // padding (the thumbnails carry the same menu in
        // the same whole-version form, see hist_thumbs_ui).
        // The pick is the card's own version: language lives
        // on the version, so a card marks itself — the #31
        // full-set relabel, one version at a time.
        // The stored rects carry their rendition id, one
        // entry per line (version-wall full display), and
        // each line's render reads only its own entry.
        if let Some(rects) = st
            .hist_card_rects
            .iter()
            .find(|(rid, _)| rid == &ctx.row.rendition_id)
            .map(|(_, rects)| rects.clone())
            .filter(|_| st.bind31_strip.is_none())
        {
            {
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: rows.to_vec(),
                    is_super: ctx.is_super,
                };
                for (key, rect) in rects {
                    let version = if key == "working" {
                        ctx.row.working.clone()
                    } else {
                        versions.iter().find(|v| s(v, "id") == key).cloned()
                    };
                    let Some(version) = version else { continue };
                    let resp = ui.interact(
                        rect,
                        egui::Id::unique(("hist_card_mark", &st.unit_id, &key)),
                        egui::Sense::click(),
                    );
                    if resp.secondary_clicked() {
                        // A right-click selects the card
                        // first (the Explorer discipline
                        // the wall and the page menus
                        // follow), with the thumb click's
                        // own selection writes.
                        st.selected_working_card = key == "working";
                        st.selected_version = Some(s(&version, "id"));
                        st.bind_pick = None;
                        st.selected_page = None;
                        // Cross-face single activation (user
                        // ruling 2026-12-02): this selection
                        // also retires the page face's single
                        // selection — a standing page
                        // multi-selection (page_sel non-empty)
                        // is exempt, per the ruling's premise.
                        // Both seam pins retire with the
                        // click in the same gate
                        // (seam/selection mutual exclusion).
                        if st.page_sel.is_empty() {
                            st.page_anchor = None;
                            st.pinned_seam = None;
                            st.seam_press = None;
                            st.vh_pinned_seam = None;
                            st.vh_seam_press = None;
                        }
                        st.visual_sel = if key == "working" {
                            Some(UnitVisualSel::WorkingCard)
                        } else {
                            Some(UnitVisualSel::VersionCard(key.clone()))
                        };
                    }
                    let version_id = s(&version, "id");
                    resp.context_menu(|ui| {
                        self.hist_line_mark_menu(
                            ui,
                            &mark_ctx,
                            &version_id,
                            &version,
                            acts,
                            st,
                        );
                    });
                }
            }
        }
        // The line's VISIBLE cards (binding collapse, user
        // ruling 2026-12-03): a collapsed version renders
        // no card and files no rect — every resolver below
        // works off the rects, so a hidden card is neither
        // clickable nor a drop target, while its data and
        // bindings stand untouched.
        let working_id = ctx.row.working.as_ref().map(|w| s(w, "id"));
        let mut keys: Vec<String> = if ctx.row.working.is_some()
            && !working_id.as_ref().is_some_and(|id| hidden.contains(id))
        {
            vec!["working".to_string()]
        } else {
            Vec::new()
        };
        keys.extend(
            versions
                .iter()
                .map(|v| s(v, "id"))
                .filter(|id| !hidden.contains(id)),
        );
        // Geometry (user ruling 2026-11-30): the version
        // cards take the #6 width standard — showroom_columns
        // at the 280 minimum — replacing the prototype
        // grid's repeat(auto-fill, minmax(248px, 1fr)) with
        // its 300px cap and the <=640px full-width rule; a
        // single full-width column now falls out of the
        // shared formula on its own at narrow widths.
        let (cols, card_w) = showroom_columns(ui, 280.0);
        // H2 (visual pass 2026-11-26): measured heights are
        // only valid at the card width they were taken at.
        if (card_w - st.hist_card_w).abs() > 0.5 {
            st.hist_card_h.clear();
            st.hist_card_w = card_w;
        }
        // Uniform card height (user ruling 2026-11-27): the
        // prototype's .vh-list is align-items:stretch, but a
        // per-row max re-lays-out every card whenever the row
        // composition changes — publishing the draft removes its
        // card and the remaining cards jump to a new height. Use
        // ONE sticky max across the whole line: every card is the
        // same height, and the target never shrinks when the
        // draft card leaves (its measured height stays as the
        // floor). 0 = nothing measured yet, so cards render
        // naturally and are measured on this pass.
        let target_h = st
            .hist_card_h
            .values()
            .cloned()
            .fold(0.0f32, f32::max);
        let mut card_rects: Vec<(String, egui::Rect)> = Vec::new();
        let mut hot_rects: Vec<egui::Rect> = Vec::new();
        // Every card's thumbnail rects, collected apart
        // from the hot rects: a press on the thumbnail
        // strip belongs to the CARD (user ruling
        // 2026-12-02), so the drag resolve must tell
        // thumbs apart from the cards' other interactive
        // children.
        let mut thumb_rects: Vec<egui::Rect> = Vec::new();
        for row_start in (0..keys.len()).step_by(cols) {
            let row_keys = &keys[row_start..(row_start + cols).min(keys.len())];
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for key in row_keys {
                    let (rect, hots, thumbs) = if key == "working" {
                        self.hist_working_card_ui(ui, st, &ctx, &rows, card_w, target_h, acts)
                    } else {
                        let version = versions
                            .iter()
                            .find(|v| s(v, "id") == *key)
                            .cloned()
                            .unwrap_or(Value::Null);
                        self.hist_version_card_ui(
                            ui,
                            st,
                            &ctx,
                            &rows,
                            &version,
                            card_w,
                            target_h,
                            acts,
                        )
                    };
                    card_rects.push((key.clone(), rect));
                    hot_rects.extend(hots);
                    thumb_rects.extend(thumbs);
                }
            });
            ui.add_space(12.0);
        }
        if st.bind31_strip.is_some() {
            // The pick owns the face's gestures: the card
            // drag stands down, and any press state is
            // cleared so none can leak past the pick.
            st.vh_press = None;
            st.vh_drag = None;
            st.vh_drag_rid = None;
            st.wp_press = None;
            st.wp_drag = None;
            st.hist_add_press = None;
            st.hist_add_drag = None;
            // The version seam's presses stand down with
            // them (the pin itself survives the pick — it is
            // a paste target, not a gesture).
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        } else {
            self.hist_drag_resolve(ui, st, &ctx, rows, &versions, &card_rects, &hot_rects, &thumb_rects, acts);
            self.hist_seam_resolve(ui, st, &ctx, &versions, &card_rects);
        }
        // File this frame's card rects under this line for
        // the next frame's whole-card right-click layer
        // and the cross-line drag bookkeeping (see above).
        if let Some(entry) = st
            .hist_card_rects
            .iter_mut()
            .find(|(rid, _)| rid == &ctx.row.rendition_id)
        {
            entry.1 = card_rects;
        } else {
            st.hist_card_rects
                .push((ctx.row.rendition_id.clone(), card_rects));
        }
    }

    /// The menu body the version cards' right-click
    /// surfaces share: the per-version language marking
    /// (user rulings 2026-12-01 and 2026-12-03) — identical
    /// in form and list to the page menus, 「标记语言」 over
    /// mark_lang_options(), the CARD VERSION's own current
    /// language ticked and disabled — plus, on the card head
    /// 改号 button's gate, a direct 「修订版本号」 item
    /// (user ruling 2026-12-02).
    /// The pick names the card's version with its FULL
    /// page set as both the pick and the whole, so
    /// DetailAct::MarkLangPages takes its full-set branch:
    /// only THIS version's language changes (language lives
    /// on the version; sibling cards of the same rendition
    /// stand untouched, and no same-language sibling can
    /// collide with the mark), and the relabel lands on the
    /// undo stack like the wall's. The working-draft card
    /// gets no marking group at all: its language follows
    /// the version it was seeded from (decision point 4).
    fn hist_line_mark_menu(
        &self,
        ui: &mut egui::Ui,
        mark: &HistMarkCtx,
        version_id: &str,
        version: &Value,
        acts: &mut Vec<DetailAct>,
        st: &mut UnitState,
    ) {
        // 修订版本号 (user ruling 2026-12-02): the governance
        // renumber the card head's 改号 button performs,
        // riding the card's right-click menu as a direct
        // item. The gate mirrors the button's exactly —
        // super only, and never a numbered draft (its
        // number is settled at publish) or a recalled
        // version; the working card's semver is empty, so
        // it never qualifies. The pick only arms the head's
        // inline editor (renum_edit / renum_focus); the
        // submit path from there — DetailAct::RenumberVersion
        // → the local renumber arm → the recorded core
        // renumber with its version_renumbers ledger — is
        // the button's own, unchanged.
        let status = s(version, "status");
        if mark.is_super
            && !s(version, "semver").is_empty()
            && status != "draft"
            && status != "recalled"
        {
            if ui.button(tr("修订版本号")).clicked() {
                st.renum_edit =
                    Some((version_id.to_string(), s(version, "semver")));
                st.renum_focus = true;
                ui.close();
            }
        }
        // The working-draft card wears no live marking
        // group (decision point 4, user ruling 2026-12-03):
        // its language follows its source version — the menu
        // explains instead of offering languages.
        if s(version, "status") == "working" {
            ui.add_enabled(
                false,
                egui::Button::new("未定号草稿的语言跟随来源版本"),
            );
            return;
        }
        let mark_options = self.mark_lang_options();
        // The tick and the act's from-language read THIS
        // VERSION's own language (per-version model): its
        // stamped lang, the line's language standing in
        // while the stamp is empty, as a code; an unset
        // language is Chinese by the standing default.
        let ver_code = {
            let own = s(version, "lang");
            let raw = if own.is_empty() {
                mark.lang.clone()
            } else {
                own
            };
            let c = lang_code_of(&raw);
            if c.is_empty() {
                "zh".to_string()
            } else {
                c
            }
        };
        ui.menu_button(tr("标记语言"), |ui| {
            ui.set_min_width(140.0);
            for (code, label) in &mark_options {
                let current = ver_code == *code;
                let text = if current {
                    format!("✓ {label}")
                } else {
                    label.clone()
                };
                if ui
                    .add_enabled(!current, egui::Button::new(text))
                    .clicked()
                {
                    let all_page_ids: Vec<String> = version
                        .get("pages")
                        .and_then(|ps| ps.as_array())
                        .map(|ps| {
                            ps.iter()
                                .map(|pg| s(pg, "id"))
                                .filter(|x| !x.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    acts.push(DetailAct::MarkLangPages {
                        version_id: version_id.to_string(),
                        rendition_id: mark.rendition_id.clone(),
                        page_ids: all_page_ids.clone(),
                        all_page_ids,
                        cur_lang: ver_code.clone(),
                        lang: code.clone(),
                    });
                    ui.close();
                }
            }
        });
    }

    /// The unnumbered working-draft card. It exists only while
    /// the rendition has a real working row; publishing opens the
    /// version-type dialog instead of expanding the card.
    #[allow(clippy::too_many_arguments)]
    fn hist_working_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        all_rows: &[RendRow],
        card_w: f32,
        target_h: f32,
        acts: &mut Vec<DetailAct>,
    ) -> (egui::Rect, Vec<egui::Rect>, Vec<egui::Rect>) {
        let mut hots: Vec<egui::Rect> = Vec::new();
        let mut thumbs: Vec<egui::Rect> = Vec::new();
        // H2: pad to the line's uniform stretch target by the
        // amount this card's natural height falls short of it.
        let own_natural = st.hist_card_h.get("working").copied().unwrap_or(0.0);
        let pad = (target_h - own_natural).max(0.0);
        let Some(src) = ctx.row.working.clone() else {
            return (egui::Rect::NOTHING, hots, Vec::new());
        };
        let added = added_pages(&src, ctx.head_normal.as_ref());
        let base_semver = ctx
            .head_normal
            .as_ref()
            .map(|v| s(v, "semver"))
            .or_else(|| {
                ctx.row
                    .versions
                    .iter()
                    .find(|v| s(v, "status") != "working")
                    .map(|v| s(v, "semver"))
            })
            .unwrap_or_default();
        let selected = matches!(&st.visual_sel, Some(UnitVisualSel::WorkingCard));
        let inner_w = (card_w - 22.0).max(160.0);
        // Card border (user ruling 2026-11-27, superseding
        // 2026-11-26): a constant 1.5px in every state — the
        // selected card changes the frame's COLOUR only, and
        // no outer ring is painted. The unnumbered working
        // card is never dashed (the prototype's .newver is
        // solid; dashes belong to numbered drafts / rejected).
        let frame_resp = egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(
                1.5,
                if selected {
                    ACCENT
                } else {
                    palette_color(LINE_34)
                },
            ))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 2.0);
                        // Tag-height unification (user ruling
                        // 2026-12-02): every tag in the card
                        // stands at the version chip's height.
                        // The hand-painted chips allocate
                        // VH_TAG_H exactly, but an egui Button's
                        // height is floored by the theme at
                        // interact_size.y (28 app-wide), so the
                        // head's buttons stood 4px taller than
                        // the chips beside them and set the row
                        // height. Pin this row's floor to
                        // VH_TAG_H — height only: text, colours,
                        // radius and widths are untouched.
                        ui.spacing_mut().interact_size.y = VH_TAG_H;
                        self.bigver_chip(ui, tr("未定号"), false);
                        vh_badge(ui, tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG);
                        if ctx.editing_versions.iter().any(|id| id == &s(&src, "id"))
                            || ctx
                                .editing_work
                                .iter()
                                .any(|r| r == &ctx.row.rendition_id)
                        {
                            // 「编辑中」 (phase 2): this draft
                            // is open in an editor, or it is
                            // the working slot a published
                            // version's editor writes through.
                            vh_badge(ui, tr("编辑中"), palette_color(ACCENT), CHIP_BLUE_BG);
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let pub_resp = vh_btn_primary(ui, tr("发布"));
                                hots.push(pub_resp.rect);
                                if pub_resp.clicked() {
                                    acts.push(DetailAct::OpenDraftPublish(DraftPublishState {
                                        unit_id: st.unit_id.clone(),
                                        kind: DraftPublishKind::Working {
                                            working_id: Some(s(&src, "id")),
                                            rendition_id: ctx.row.rendition_id.clone(),
                                            head_id: ctx
                                                .row
                                                .latest
                                                .as_ref()
                                                .map(|v| s(v, "id"))
                                                .unwrap_or_default(),
                                            head_is_draft: ctx
                                                .row
                                                .latest
                                                .as_ref()
                                                .is_some_and(|v| s(v, "status") == "draft"),
                                            added,
                                        },
                                        base_semver: base_semver.clone(),
                                        bump: 1,
                                        note: String::new(),
                                        focus: true,
                                    }));
                                }
                            },
                        );
                    });
                // Thumbs: the working page set.
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: all_rows.to_vec(),
                    is_super: ctx.is_super,
                };
                self.hist_thumbs_ui(
                    ui,
                    st,
                    &src,
                    &s(&src, "id"),
                    inner_w,
                    true,
                    ctx.row.working.as_ref().map(|w| s(w, "id")),
                    &mut thumbs,
                    acts,
                    Some(&mark_ctx),
                    None,
                );
                ui.add_space(8.0);
                let meta = if ctx.my_name.is_empty() {
                    tr("刚刚 · 我").to_string()
                } else {
                    craft_i18n::fmt(
                        tr("刚刚 · 我（{name}）"),
                        &[("name", &ctx.my_name)],
                    )
                };
                vh_caption_line(ui, &meta, palette_color(TEXT_FAINT));
                ui.add_space(2.0);
                vh_caption_line(ui, tr("未定号草稿"), palette_color(TEXT_FAINT));
                // H2: absorb the stretch pad at the card's
                // foot — the box grows, the content stays
                // top-aligned (flex stretch semantics).
                if pad > 0.0 {
                    ui.add_space(pad);
                }
                });
            });
        st.hist_card_h.insert(
            "working".to_string(),
            frame_resp.response.rect.height() - pad,
        );
        (frame_resp.response.rect, hots, thumbs)
    }

    /// One numbered history card (SPEC §10.2/§10.9).
    #[allow(clippy::too_many_arguments)]
    fn hist_version_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        all_rows: &[RendRow],
        version: &Value,
        card_w: f32,
        target_h: f32,
        acts: &mut Vec<DetailAct>,
    ) -> (egui::Rect, Vec<egui::Rect>, Vec<egui::Rect>) {
        let mut hots: Vec<egui::Rect> = Vec::new();
        let mut thumbs: Vec<egui::Rect> = Vec::new();
        let vid = s(version, "id");
        let status = s(version, "status");
        let is_draft = status == "draft";
        let is_rejected = status == "rejected";
        let is_recalled = status == "recalled";
        let is_using = ctx.using_id.as_deref() == Some(vid.as_str());
        // The visual selection is a single source, so the
        // old mirror guard (a numbered card mirroring the
        // working card must not light alongside it) is
        // subsumed: the working card and its mirror can
        // never be the visual selection at the same time.
        let selected = matches!(
            &st.visual_sel,
            Some(UnitVisualSel::VersionCard(id)) if id == &vid
        );
        let inner_w = (card_w - 22.0).max(160.0);
        // H2: the stretch pad for this card (see the working
        // card's note).
        let own_natural = st.hist_card_h.get(&vid).copied().unwrap_or(0.0);
        let pad = (target_h - own_natural).max(0.0);
        // Card border (user ruling 2026-11-27, superseding
        // 2026-11-26): a constant 1.5px in every state; a
        // state may change the border's COLOUR only, and no
        // outer ring is painted. Numbered drafts wear the
        // prototype's amber DASHED frame (.draftv) and
        // rejected cards the rose dashed frame (.pubrej):
        // a dashed card's frame stroke stays transparent at
        // the same 1.5 width (identical geometry) and the
        // dashes are painted over the rect below; a selected
        // dashed card's dashes turn accent, like the solid
        // cards' colour-only selection.
        let dashed = is_draft || is_rejected;
        let stroke = egui::Stroke::new(
            1.5,
            if dashed {
                egui::Color32::TRANSPARENT
            } else if selected {
                ACCENT
            } else {
                palette_color(LINE_34)
            },
        );
        let frame_resp = egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    // ---- head (one line, segments hide under
                // pressure: languages first, then badges) ----
                let editing_renum = st
                    .renum_edit
                    .as_ref()
                    .is_some_and(|(id, _)| *id == vid);
                let semver_label = format!("v{}", s(version, "semver"));
                let bigver_w = {
                    let g = ui.painter().layout_no_wrap(
                        semver_label.clone(),
                        egui::FontId::new(12.0, egui::FontFamily::Monospace),
                        palette_color(TEXT_MAIN),
                    );
                    g.size().x + 16.0
                };
                let right_w = {
                    let mut w = 0.0f32;
                    if ctx.is_super && !is_draft && !is_recalled {
                        w += 48.0;
                    }
                    if is_draft {
                        w += 118.0 + 48.0 + 6.0;
                    } else if !is_recalled && !is_rejected {
                        w += 48.0;
                    }
                    if ctx.is_super && !is_draft && !is_recalled && !is_rejected {
                        w += 6.0;
                    }
                    w
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().button_padding = egui::vec2(10.0, 2.0);
                    // Tag-height unification (user ruling
                    // 2026-12-02): pin this row's Button height
                    // floor to VH_TAG_H — see the working card
                    // head's note. The renumber TextEdit in
                    // this row takes the same floor while it
                    // stands in for the chip.
                    ui.spacing_mut().interact_size.y = VH_TAG_H;
                    if editing_renum {
                        if let Some((_, text)) = &mut st.renum_edit {
                            let resp = ui.add(
                                egui::TextEdit::singleline(text).desired_width(92.0),
                            );
                            hots.push(resp.rect);
                            if st.renum_focus {
                                resp.request_focus();
                                st.renum_focus = false;
                            }
                            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                            if esc {
                                st.renum_edit = None;
                            } else if resp.lost_focus() {
                                if let Some((_, t)) = st.renum_edit.take() {
                                    let to = t.trim().trim_start_matches('v').to_string();
                                    let from = s(version, "semver");
                                    if !to.is_empty() && to != from {
                                        acts.push(DetailAct::RenumberVersion {
                                            version_id: vid.clone(),
                                            from,
                                            to,
                                        });
                                    }
                                }
                            }
                        }
                    } else {
                        // Accent follows the IN-USE version
                        // (user ruling 2026-12-01), not the
                        // latest published one — a deliberate
                        // deviation from the prototype's
                        // .vh-card.cur (latest) rule, aligned
                        // with the thumbnail wall's in-use
                        // accent (shown_tag_accent).
                        self.bigver_chip(ui, &semver_label, is_using);
                    }
                    // Width budget for the hide ladder using actual chip & button sizes.
                    // Multi-page marker (user ruling 2026-12-01):
                    // the card's thumbnail strip runs one thumb
                    // per row, so a multi-page version reads as
                    // a long strip with nothing saying why —
                    // versions with more than one page wear an
                    // accent-filled 「{n} 页」 badge in the head
                    // tag family. Accent fill, not the amber
                    // pair: amber in this row already means
                    // draft / stale, and a multi-page draft
                    // would stack two amber chips side by side;
                    // the row's other accent fills (the in-use
                    // bigver chip, a synced language chip) carry
                    // version numbers and language codes, never
                    // a page count, so the badge stays
                    // unambiguous. Single-page versions wear
                    // nothing.
                    let page_count = i(version, "page_count").max(0) as usize;
                    let multi_label = (page_count > 1).then(|| {
                        craft_i18n::fmt(tr("{n} 页"), &[("n", &page_count.to_string())])
                    });
                    let badges: Vec<(&str, egui::Color32, egui::Color32)> = {
                        let mut v = Vec::new();
                        if is_draft {
                            v.push((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG));
                        }
                        if is_rejected {
                            v.push((tr("未通过"), palette_color(ROSE), ROSE_SOFT_BG));
                        }
                        if is_recalled {
                            v.push((tr("已撤回"), palette_color(ROSE), ROSE_SOFT_BG));
                        }
                        if ctx.editing_versions.iter().any(|id| id == &vid) {
                            // 「编辑中」 (phase 2): a live edit
                            // lock names this version — it is
                            // open in an editor (this window's
                            // own session counts: the badge
                            // states a fact, not a warning).
                            // The blue chip pair, distinct
                            // from amber draft and rose
                            // rejected / recalled.
                            v.push((tr("编辑中"), palette_color(ACCENT), CHIP_BLUE_BG));
                        }
                        if let Some(label) = &multi_label {
                            v.push((label.as_str(), egui::Color32::WHITE, ACCENT));
                        }
                        v
                    };
                    // The card's languages (user ruling
                    // 2026-12-02 22:27, own half restored
                    // 2026-12-03): the chip row shows the
                    // version's own language plus the
                    // languages with a page of THIS version
                    // bound in them. The chips themselves
                    // are the standing mount-state chips and
                    // their states are unchanged; this set
                    // decides WHICH languages appear at all.
                    let card_langs: &[String] = ctx
                        .bound_langs
                        .iter()
                        .find(|(id, _)| id == &vid)
                        .map(|(_, langs)| langs.as_slice())
                        .unwrap_or(&[]);
                    let show_langs = !is_draft && !card_langs.is_empty();
                    let badges_w = badges.len() as f32 * 56.0;
                    let langs_w = if show_langs {
                        card_langs.len() as f32 * 36.0
                    } else {
                        0.0
                    };
                    let head_left_w = if editing_renum { 96.0 } else { bigver_w };
                    let gap_pad = if right_w > 0.0 { 12.0 } else { 4.0 };
                    let hide_langs = head_left_w + badges_w + langs_w + right_w + gap_pad > inner_w;
                    let hide_badges = hide_langs && (head_left_w + badges_w + right_w + gap_pad > inner_w);
                    if !hide_badges {
                        for (text, fg, bg) in &badges {
                            vh_badge(ui, text, *fg, *bg);
                        }
                    }
                    if show_langs && !hide_langs {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for lang in card_langs {
                                // The version's OWN language
                                // (restored 2026-12-03): it is
                                // not a mount — hist_lang_state
                                // only ever derives states for
                                // OTHER languages and would call
                                // this one "missing" — so the
                                // chip wears the neutral ink of
                                // the head's own tags and says
                                // what it is. Bound languages
                                // keep the standing mount-state
                                // treatment below, untouched.
                                let own = lang_code_of(lang)
                                    == lang_code_of(&ctx.row.lang);
                                let state = hist_lang_state(ctx, &st.detail, version, lang);
                                let (fill, fg) = if own {
                                    (
                                        palette_color(PRESSED_BG),
                                        palette_color(TEXT_MAIN),
                                    )
                                } else {
                                    match state {
                                        "synced" => (ACCENT, egui::Color32::WHITE),
                                        "stale" => (
                                            egui::Color32::TRANSPARENT,
                                            palette_color(CHIP_ORANGE_FG),
                                        ),
                                        _ => (
                                            palette_color(HOVER_BG),
                                            palette_color(TEXT_FAINT),
                                        ),
                                    }
                                };
                                // Display-only language labels
                                // (user ruling 2026-12-01): the
                                // chip states the mount state and
                                // nothing more — no click, no
                                // action wording in the tooltip.
                                // The mount toggle that used to
                                // live on this click is gone
                                // with it; the ruling is recorded
                                // in the line's REPORT (the data
                                // layer's set_lang_mount API
                                // remains, UI-less).
                                let tip = if own {
                                    craft_i18n::fmt(
                                        tr("{lang} · 本版语言"),
                                        &[("lang", &lang_display_name(lang))],
                                    )
                                } else {
                                    match state {
                                        "synced" => craft_i18n::fmt(
                                            tr("{lang} · 已挂译文到该版"),
                                            &[("lang", &lang_display_name(lang))],
                                        ),
                                        "stale" => craft_i18n::fmt(
                                            tr("{lang} · 译文落后于该版"),
                                            &[("lang", &lang_display_name(lang))],
                                        ),
                                        _ => craft_i18n::fmt(
                                            tr("{lang} · 该版未挂译文"),
                                            &[("lang", &lang_display_name(lang))],
                                        ),
                                    }
                                };
                                // A hand-painted chip in the head
                                // tag family (user ruling
                                // 2026-11-30), not an egui Button:
                                // exactly VH_TAG_H tall like the
                                // bigver chip and the badge, 12px
                                // text, 8px side padding, ink-
                                // centred paint. The Button form
                                // (10px text, own padding/min-size
                                // arithmetic) sat visibly taller
                                // than the version chip and read
                                // as a different family.
                                let font =
                                    egui::FontId::new(12.0, egui::FontFamily::Proportional);
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap(lang.to_uppercase(), font, fg);
                                let chip_w = (galley.size().x + 16.0).max(32.0);
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(chip_w, VH_TAG_H),
                                    egui::Sense::hover(),
                                );
                                match state {
                                    "synced" => {
                                        ui.painter().rect_filled(rect, 6.0, fill);
                                    }
                                    "stale" => {}
                                    _ => {
                                        ui.painter().rect_filled(rect, 6.0, fill);
                                        ui.painter().rect_stroke(
                                            rect,
                                            6.0,
                                            egui::Stroke::new(
                                                1.0,
                                                palette_color(FIELD_BORDER),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                }
                                paint_tag_text(ui.painter(), rect, galley, fg);
                                let resp = resp.on_hover_text(tip);
                                if state == "stale" {
                                    dashed_card_border(
                                        ui.painter(),
                                        resp.rect,
                                        6.0,
                                        palette_color(CHIP_ORANGE_FG),
                                        1.0,
                                    );
                                }
                            }
                        });
                    }
                    // Right group: [primary/default actions]
                    // then 改号 at the right edge (added first
                    // in right-to-left order).
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ctx.is_super && !is_draft && !is_recalled {
                            let resp = vh_btn(ui, tr("改号"));
                            hots.push(resp.rect);
                            if resp.clicked() {
                                st.renum_edit =
                                    Some((vid.clone(), s(version, "semver")));
                                st.renum_focus = true;
                            }
                        }
                        if is_draft {
                            let drop_resp = vh_btn(ui, tr("放弃"));
                            hots.push(drop_resp.rect);
                            if drop_resp.clicked() {
                                acts.push(DetailAct::DropVersion(vid.clone()));
                            }
                            let pub_resp = vh_btn_primary(ui, tr("发布为最新版本"));
                            hots.push(pub_resp.rect);
                            if pub_resp.clicked() {
                                let added =
                                    added_pages(version, ctx.head_normal.as_ref());
                                let base_semver = ctx
                                    .head_normal
                                    .as_ref()
                                    .map(|v| s(v, "semver"))
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or_else(|| s(version, "semver"));
                                acts.push(DetailAct::OpenDraftPublish(DraftPublishState {
                                    unit_id: st.unit_id.clone(),
                                    kind: DraftPublishKind::Numbered {
                                        version_id: vid.clone(),
                                        added,
                                    },
                                    base_semver,
                                    bump: 1,
                                    note: String::new(),
                                    focus: true,
                                }));
                            }
                        } else if !is_recalled && !is_rejected {
                            if is_using {
                                let resp = vh_btn_primary(ui, tr("使用"));
                                hots.push(resp.rect);
                                if resp.clicked() {
                                    acts.push(DetailAct::UseSel {
                                        rendition_id: ctx.row.rendition_id.clone(),
                                        version_id: None,
                                        semver: String::new(),
                                    });
                                }
                            } else {
                                let resp = vh_btn(ui, tr("选用"));
                                hots.push(resp.rect);
                                if resp.clicked() {
                                    acts.push(DetailAct::UseSel {
                                        rendition_id: ctx.row.rendition_id.clone(),
                                        version_id: Some(vid.clone()),
                                        semver: s(version, "semver"),
                                    });
                                }
                            }
                        }
                    });
                });
                // ---- thumbs ----
                // The numbered card's strip carries the
                // per-version marking context (its pages are
                // inert snapshots — no page form, see
                // hist_thumbs_ui).
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: all_rows.to_vec(),
                    is_super: ctx.is_super,
                };
                self.hist_thumbs_ui(
                    ui,
                    st,
                    version,
                    &vid,
                    inner_w,
                    false,
                    Some(vid.clone()),
                    &mut thumbs,
                    acts,
                    None,
                    Some(&mark_ctx),
                );
                // ---- caption ----
                ui.add_space(8.0);
                vh_caption_line(
                    ui,
                    &format!(
                        "{} · {}",
                        fmt_time(i(version, "created_ms")),
                        s(version, "author")
                    ),
                    palette_color(TEXT_FAINT),
                );
                // Always reserve the second caption line (the draft
                // card's reference height), even when the version
                // carries no revision note.
                ui.add_space(2.0);
                vh_caption_line(ui, &s(version, "note"), palette_color(TEXT_FAINT));
                if is_rejected && !s(version, "pub_reason").is_empty() {
                    ui.add_space(2.0);
                    vh_caption_line(
                        ui,
                        &craft_i18n::fmt(
                            tr("未通过理由：{r}（{by} · {t}）"),
                            &[
                                ("r", &s(version, "pub_reason")),
                                ("by", &s(version, "pub_by")),
                                ("t", &fmt_time(i(version, "pub_at"))),
                            ],
                        ),
                        palette_color(ROSE),
                    );
                }
                // H2: absorb the stretch pad at the foot.
                if pad > 0.0 {
                    ui.add_space(pad);
                }
                });
            });
        if dashed {
            let dash_color = if selected {
                ACCENT
            } else if is_draft {
                palette_color(CHIP_ORANGE_FG)
            } else {
                palette_color(ROSE)
            };
            dashed_card_border(
                ui.painter(),
                frame_resp.response.rect,
                6.0,
                dash_color,
                1.5,
            );
        }
        st.hist_card_h
            .insert(vid, frame_resp.response.rect.height() - pad);
        (frame_resp.response.rect, hots, thumbs)
    }

    /// The .vh-bigver chip: --panel3 fill, radius 6, 12px
    /// medium; the in-use version's chip is accent-filled.
    /// Its height (VH_TAG_H) is the card head's reference:
    /// the status badge and the language chips match it
    /// exactly (user ruling 2026-11-30), and the label is
    /// ink-centred by paint_tag_text — box centring left the
    /// digits visibly off-centre in the Monospace face.
    /// Also the #101 thumb wall's per-card version tag
    /// (unit_thumbs_ui): the same chip under the same
    /// in-use accent rule, so a version number reads the
    /// same on both surfaces of the page.
    pub(super) fn bigver_chip(&self, ui: &mut egui::Ui, text: &str, accent_fill: bool) {
        // The prototype's bigver uses a monospace numeric stack
        // with tabular figures （差 35): the client's closest
        // face is egui's Monospace family.
        let font = egui::FontId::new(12.0, egui::FontFamily::Monospace);
        let fg = if accent_fill {
            egui::Color32::WHITE
        } else {
            palette_color(TEXT_MAIN)
        };
        let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(galley.size().x + 16.0, VH_TAG_H),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(
            rect,
            6.0,
            if accent_fill {
                ACCENT
            } else {
                palette_color(PRESSED_BG)
            },
        );
        paint_tag_text(ui.painter(), rect, galley, fg);
    }

    /// A history card's thumbnail strip (.vh-thumbs): the
    /// prototype's flex-wrap row — thumbs flex at a 120px
    /// floor and wrap (H1, visual pass 2026-11-26) — and a
    /// foot line under each (desc left, version right; the
    /// working card's foot is 草稿 alone). There is NO page
    /// pill over the thumb (H3): the prototype's {i} / {n}
    /// is slide-art text, and over a real rendered thumbnail
    /// the prototype form carries nothing — the black chip
    /// that stood here is removed; the fraction survives in
    /// the no-thumbnail art placeholder's eyebrow (T2). A
    /// single click selects the thumbnail and its card; a
    /// double-click opens #406 at that page. On the WORKING
    /// card the click also notes the page in the #31
    /// multi-selection (the wall model — Ctrl toggles,
    /// Shift ranges) — a state write only: the strip paints
    /// no selection wash of its own (display decoupling,
    /// user ruling 2026-12-02); numbered cards' pages stay inert
    /// snapshots for clicks — their only gesture is the
    /// right-click per-version language marking menu
    /// (card_mark). No thumbnail on this face carries a
    /// drag of its own (user ruling 2026-12-02): the
    /// thumbs' rects are collected apart from the hot
    /// rects so a long press on the strip arms the
    /// containing CARD's drag in hist_drag_resolve.
    #[allow(clippy::too_many_arguments)]
    fn hist_thumbs_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        version: &Value,
        thumb_version_id: &str,
        inner_w: f32,
        working_card: bool,
        select_version_id: Option<String>,
        thumb_rects: &mut Vec<egui::Rect>,
        acts: &mut Vec<DetailAct>,
        mark: Option<&HistMarkCtx>,
        card_mark: Option<&HistMarkCtx>,
    ) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 {
            return;
        }
        ui.add_space(9.0);
        // H1, re-based (user ruling 2026-11-30): the strip
        // lives inside a version card, so the #6 rule is
        // folded into the card's inner width — the same
        // formula (280 minimum; the strip's own 6 gap kept)
        // decides how many fit per row, and every thumb in
        // the strip takes that one width (the #6 wall's
        // equal-columns output), replacing the >=120px fit
        // and the old flex-grow that stretched a wrapped
        // lone thumb across the row.
        let per_row = (((inner_w + 6.0) / (280.0 + 6.0)).floor() as usize)
            .max(1)
            .min(page_count);
        let thumb_w = (inner_w - 6.0 * (per_row as f32 - 1.0)) / per_row as f32;
        for row_start in (0..page_count).step_by(per_row) {
            if row_start > 0 {
                ui.add_space(6.0);
            }
            let row_end = (row_start + per_row).min(page_count);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for p in row_start..row_end {
                    // No per-thumb frame and no outline in
                    // ANY state (user rulings 2026-11-30, both
                    // rounds): a version card's thumbnails
                    // wear square corners and NO border of
                    // their own — resting, hovered or picked,
                    // the flat art painter fills the whole
                    // thumb slot (thumb_w directly; the old
                    // -3 compensated the dropped frame's
                    // 2 x 1.5 stroke in the layout) and draws
                    // no line around it. A click still picks
                    // the CONTAINING card (the selection
                    // fields below); the thumbnail itself
                    // carries no border marker in any state,
                    // and no selection wash either — the
                    // strip's display is decoupled from the
                    // page face's selection (user ruling
                    // 2026-12-02); the only wash left here
                    // is the pending-cut ghost, an action
                    // state rather than a selection state.
                    let resp = self.thumb_response_art_flat(
                        ui,
                        thumb_version_id,
                        p,
                        thumb_w.max(60.0),
                        false,
                        &format!("{} / {}", p + 1, page_count),
                        &page_title(version, p),
                    );
                    if working_card {
                        // Display decoupling (user ruling
                        // 2026-12-02): the strip does NOT wear
                        // the page face's selection wash. The
                        // click below still records the page
                        // in the shared selection (bottom-bar
                        // page ops, the mark menu and the
                        // share resolution address it), but
                        // this face paints no selection state
                        // of its own — a page picked on the
                        // wall must not light the card's
                        // thumbnails, and vice versa.
                        if self.pending_cut_covers(thumb_version_id, &page_id_at(version, p)) {
                            // Deferred cut (phase 2): the
                            // same ghost wash the page wall
                            // wears — this face's state
                            // vocabulary is washes, never
                            // outlines.
                            let bg = palette_color(PANEL_BG);
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 150),
                            );
                        }
                    }
                    // Bind31 target strip (user ruling
                    // 2026-12-01): this card's pages are the
                    // pick face — state washes (fill, never
                    // an outline: the strip's own rule), the
                    // rect collection the drag resolve reads,
                    // click-pick collection into the frame
                    // scratch, and the drag press. Bound /
                    // occupied pages are inert invalid
                    // targets. On any other card — and on
                    // every card when no pick is live — the
                    // strip keeps its normal behaviour below.
                    let b31_state = st.bind31_strip.as_ref().and_then(|strip| {
                        if thumb_version_id == strip.target_version_id {
                            strip.states.get(p).copied()
                        } else {
                            None
                        }
                    });
                    let b31_here = st.bind31_strip.is_some();
                    if let Some((bound, occupied)) = b31_state {
                        st.bind31_target_rects.push((p, resp.rect));
                        let picked = st.bind31_strip.as_ref().is_some_and(|strip| {
                            strip
                                .page_ids
                                .get(p)
                                .is_some_and(|id| strip.selected.contains(id))
                        });
                        if picked {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    64,
                                ),
                            );
                        } else if bound {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    36,
                                ),
                            );
                        } else if occupied {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(110, 110, 110, 70),
                            );
                        }
                        if !bound && !occupied {
                            // While a bind drag is armed the
                            // release belongs to the drop, not
                            // to the click (the page wall's
                            // rule for its own drags).
                            let drag_armed = matches!(
                                &self.pick,
                                Some(PickState::Bind31 { press: Some(pr), .. })
                                    if pr.gate.armed
                            );
                            if resp.clicked() && !drag_armed {
                                st.bind31_clicks
                                    .push((p, ui.input(|i| i.modifiers)));
                            }
                            if ui.input(|i| i.pointer.primary_pressed()) {
                                if let Some(origin) =
                                    ui.input(|i| i.pointer.press_origin())
                                {
                                    if resp.rect.contains(origin) {
                                        if let Some(PickState::Bind31 {
                                            press, ..
                                        }) = &mut self.pick
                                        {
                                            if press.is_none() {
                                                let now = ui.input(|i| i.time);
                                                *press = Some(Bind31Press {
                                                    source:
                                                        Bind31DragSource::TargetSlot(p),
                                                    gate: LongPressGate::start(
                                                        now, origin,
                                                    ),
                                                    grab: origin - resp.rect.min,
                                                    size: resp.rect.size(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if resp.clicked() && !b31_here && st.vh_drag.is_none() {
                        st.selected_working_card = working_card;
                        st.selected_version = select_version_id.clone();
                        st.bind_pick = None;
                        if working_card {
                            // The working card's pages carry
                            // the #31 multi-selection (the
                            // wall model); a plain/Ctrl click
                            // also moves selected_page, so
                            // the paste seam and the page ops
                            // address the clicked page. While
                            // a card drag is armed the release
                            // belongs to the drop, not the
                            // click (the entry guard above).
                            let mods = ui.input(|i| i.modifiers);
                            unit_page_note_click(st, p, mods.ctrl, mods.shift);
                            if !mods.shift {
                                st.selected_page = Some(p);
                            }
                            // Seam/selection mutual
                            // exclusion (user ruling
                            // 2026-12-02): this click's
                            // selection retires both seam
                            // pins, unless a page
                            // multi-selection stands
                            // (exempt).
                            if st.page_sel.is_empty() {
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                        } else {
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // is exempt. Both seam pins
                            // retire with the click in the
                            // same gate (seam/selection
                            // mutual exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                        }
                        st.visual_sel = if working_card {
                            Some(UnitVisualSel::WorkingCard)
                        } else {
                            select_version_id.clone().map(UnitVisualSel::VersionCard)
                        };
                    }
                    if resp.double_clicked() && !b31_here && st.vh_drag.is_none() {
                        let v = version.clone();
                        self.open_light(st, &v, p);
                    }
                    if let Some(card_mark) = card_mark.filter(|_| !b31_here) {
                        // Right-click language marking on a
                        // NUMBERED card (user rulings
                        // 2026-12-01 and 2026-12-03): its
                        // pages are inert snapshots — there
                        // is no page selection to mark — so
                        // the menu rides the thumb (the card's
                        // main surface) in whole-version form:
                        // a secondary click first selects the
                        // card (the primary click's own
                        // writes), and the pick relabels THIS
                        // version alone.
                        if resp.secondary_clicked() {
                            st.selected_working_card = false;
                            st.selected_version = select_version_id.clone();
                            st.bind_pick = None;
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // is exempt. Both seam pins
                            // retire with the click in the
                            // same gate (seam/selection
                            // mutual exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                            st.visual_sel = select_version_id
                                .clone()
                                .map(UnitVisualSel::VersionCard);
                        }
                        resp.context_menu(|ui| {
                            self.hist_line_mark_menu(
                                ui,
                                card_mark,
                                thumb_version_id,
                                version,
                                acts,
                                st,
                            );
                        });
                    }
                    if let Some(mark) = mark.filter(|_| !b31_here) {
                        // Right-click language marking (user
                        // rulings 2026-12-01 and 2026-12-03),
                        // working card only: a secondary click
                        // on an unselected page single-selects
                        // it first (the click branch's selection
                        // fields, plain form); the menu marks
                        // the working version's effective page
                        // selection — a subset migrates; a full
                        // set would relabel the draft itself,
                        // which the run side refuses (the
                        // draft's language follows its source
                        // version, decision point 4).
                        if resp.secondary_clicked() && !unit_page_is_selected(st, p) {
                            st.selected_working_card = true;
                            st.selected_version = select_version_id.clone();
                            st.bind_pick = None;
                            unit_page_note_click(st, p, false, false);
                            st.selected_page = Some(p);
                            st.visual_sel = Some(UnitVisualSel::WorkingCard);
                            // Seam/selection mutual
                            // exclusion (user ruling
                            // 2026-12-02): the converge is
                            // a plain single select, so
                            // both seam pins retire with
                            // it.
                            st.pinned_seam = None;
                            st.seam_press = None;
                            st.vh_pinned_seam = None;
                            st.vh_seam_press = None;
                        }
                        let mark_options = self.mark_lang_options();
                        let mark_targets = unit_page_targets(st, page_count);
                        // The tick and the act's from-language
                        // read the WORKING VERSION's own
                        // language (per-version model, user
                        // ruling 2026-12-03): its stamped
                        // lang, the line's language standing
                        // in while the stamp is empty, as a
                        // code; an unset language is Chinese
                        // by the standing default. (A full-set
                        // pick on the working version is the
                        // draft's own relabel — the run side
                        // refuses it under decision point 4; a
                        // subset still migrates its pages.)
                        let ver_code = {
                            let own = s(version, "lang");
                            let raw = if own.is_empty() {
                                mark.lang.clone()
                            } else {
                                own
                            };
                            let c = lang_code_of(&raw);
                            if c.is_empty() {
                                "zh".to_string()
                            } else {
                                c
                            }
                        };
                        resp.context_menu(|ui| {
                            ui.menu_button(tr("标记语言"), |ui| {
                                ui.set_min_width(140.0);
                                for (code, label) in &mark_options {
                                    let current = ver_code == *code;
                                    let text = if current {
                                        format!("✓ {label}")
                                    } else {
                                        label.clone()
                                    };
                                    if ui
                                        .add_enabled(!current, egui::Button::new(text))
                                        .clicked()
                                    {
                                        let page_ids: Vec<String> = mark_targets
                                            .iter()
                                            .filter_map(|&t| {
                                                version
                                                    .get("pages")
                                                    .and_then(|ps| ps.get(t))
                                                    .map(|pg| s(pg, "id"))
                                            })
                                            .filter(|x| !x.is_empty())
                                            .collect();
                                        let all_page_ids: Vec<String> = version
                                            .get("pages")
                                            .and_then(|ps| ps.as_array())
                                            .map(|ps| {
                                                ps.iter()
                                                    .map(|pg| s(pg, "id"))
                                                    .filter(|x| !x.is_empty())
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        if !page_ids.is_empty() {
                                            acts.push(DetailAct::MarkLangPages {
                                                version_id: thumb_version_id
                                                    .to_string(),
                                                rendition_id: mark
                                                    .rendition_id
                                                    .clone(),
                                                page_ids,
                                                all_page_ids,
                                                cur_lang: ver_code.clone(),
                                                lang: code.clone(),
                                            });
                                        }
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                    thumb_rects.push(resp.rect);
                }
            });
        }
    }

    /// The Bind31 target strip for this frame, when the
    /// pick is live on this unit: the module language's
    /// line, its latest published version (payload order's
    /// first normal — the head the face itself derives),
    /// and every page's state against the pick's binding
    /// snapshot. The target follows the LANGUAGE, not the
    /// shown line: entering the pick switched the frame's
    /// line to it, but the strip does not depend on that.
    fn bind31_strip_for(&self, st: &UnitState, rows: &[RendRow]) -> Option<Bind31Strip> {
        let Some(PickState::Bind31 {
            light,
            lang,
            anchor,
            selected,
            bindings,
            ..
        }) = &self.pick
        else {
            return None;
        };
        if light.unit_id != st.unit_id {
            return None;
        }
        // The strip's target is the target LANGUAGE GROUP's
        // representative (language-per-version model): the
        // first published version whose OWN language is the
        // pick's language, wherever it lives — a rendition
        // born with another language can host it since
        // line A.
        let version = rows.iter().find_map(|r| {
            r.versions.iter().find(|v| {
                s(v, "status") == "normal"
                    && lang_code_of(&hist_version_lang(v, &r.lang)) == lang_code_of(lang)
            })
        })?;
        let version_id = s(version, "id");
        let page_rows = version
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut page_ids = Vec::new();
        let mut states = Vec::new();
        for (slot, page) in page_rows.iter().enumerate() {
            let page_id = s(page, "id");
            page_ids.push(if page_id.is_empty() {
                format!("{version_id}#{slot}")
            } else {
                page_id
            });
            let request = PageBindingRequest {
                unit_id: light.unit_id.clone(),
                from_version_id: s(&light.version, "id"),
                from_slot: light.slot as i64,
                to_version_id: version_id.clone(),
                to_slot: slot as i64,
            };
            states.push((
                exact_binding(bindings, &request).is_some(),
                occupied_binding(bindings, &request).is_some(),
            ));
        }
        let effective: Vec<String> = if selected.is_empty() {
            anchor.iter().cloned().collect()
        } else {
            selected.clone()
        };
        Some(Bind31Strip {
            target_version_id: version_id,
            page_ids,
            states,
            selected: effective,
        })
    }

    /// Click-to-pin seam on the VERSION wall (user ruling
    /// 2026-12-02): the page wall's seam state machine
    /// (content_detail.rs) carried onto the numbered cards —
    /// a clean click in a card gap pins the seat, and a paste
    /// landing while the pin stands births a NEW version at
    /// that seat (paste_into_unit_version_seam). The seats
    /// index the DISPLAYED numbered line (display_versions
    /// order): seat i sits before display card i, and the
    /// trailing seat sits behind the oldest card. The working
    /// card takes no seat (it is not part of the numbered
    /// line) but counts as card ground for the blank rule.
    /// The bands are the grid's own 12px gaps, built from
    /// THIS frame's card rects (the cards are not widgets —
    /// the hist_card_rects precedent, without the one-frame
    /// lag: this resolver runs after the cards draw).
    /// Release rules mirror the page wall and the index
    /// detail seam: Esc releases the seam only (the
    /// app-level back key stands down for it —
    /// esc_interaction_active), a clean blank click inside
    /// the card row's extent releases it, an arming card
    /// drag retires it (the drag's own seam takes over the
    /// gesture), and a paste consumes it. A card click that
    /// produces a selection also releases it — seam and
    /// selection are mutually exclusive on both faces (user
    /// ruling 2026-12-02, the #30 discipline; the earlier
    /// coexistence note here is superseded). Pinning here
    /// releases the page wall's pin (one paste pin per
    /// detail page, last pin wins).
    fn hist_seam_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        versions: &[Value],
        card_rects: &[(String, egui::Rect)],
    ) {
        // The numbered cards in display order, this frame's
        // rects (card_rects also carries the working card).
        // Seats index the line's FULL display order: a
        // binding-collapsed version carries no rect and
        // takes no band, but the seats around it keep their
        // full-order numbers, so a paste lands where the
        // pin says in the line's own indexing.
        let numbered: Vec<(usize, egui::Rect)> = versions
            .iter()
            .enumerate()
            .filter_map(|(idx, v)| {
                card_rects
                    .iter()
                    .find(|(k, _)| k == &s(v, "id"))
                    .map(|(_, r)| (idx, *r))
            })
            .collect();
        // Pin validity: only the line the pin names judges
        // it (every line's resolver runs on the full-display
        // wall) — the seat must still exist, and the line
        // must be non-empty.
        if let Some((rid, seat)) = &st.vh_pinned_seam {
            if *rid == ctx.row.rendition_id
                && (*seat > versions.len() || versions.is_empty())
            {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        if ui.ctx().memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        if st.vh_drag.is_some() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        if numbered.is_empty() {
            return;
        }
        let mut bands: Vec<(egui::Rect, usize)> = Vec::new();
        for (seat, r) in &numbered {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top()),
                    egui::pos2(r.left(), r.bottom()),
                ),
                *seat,
            ));
        }
        if let Some((_, r)) = numbered.last() {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.right(), r.top()),
                    egui::pos2(r.right() + 12.0, r.bottom()),
                ),
                versions.len(),
            ));
        }
        let seam_at = |p: egui::Pos2| {
            bands
                .iter()
                .find(|(r, _)| r.contains(p))
                .map(|(_, seat)| *seat)
        };
        let on_card = |p: egui::Pos2| card_rects.iter().any(|(_, r)| r.contains(p));
        // Blank ground: inside the card rows' extent (every
        // card rect padded by the grid's own spacing) but on
        // no card and in no seam band.
        let blank_at = |p: egui::Pos2| {
            !on_card(p)
                && seam_at(p).is_none()
                && card_rects
                    .iter()
                    .any(|(_, r)| r.expand(12.0).contains(p))
        };
        let paint_seat = |ui: &egui::Ui, seat: usize, stroke: egui::Stroke| {
            let painter = ui.painter();
            if let Some((_, r)) = numbered.iter().find(|(idx, _)| *idx == seat) {
                let x = r.left() - 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            } else if let Some((_, r)) = numbered.last() {
                let x = r.right() + 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            }
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if ui.input(|i| i.pointer.primary_pressed()) {
            // Only a press THIS line's geometry claims is
            // recorded: with every line's resolver running,
            // an unconditional write would let the next line
            // erase this line's press with its own None.
            if let Some(x) =
                pointer.and_then(|p| seam_at(p).map(|seat| (p, seat)))
            {
                st.vh_seam_press = Some(x);
            }
            if let Some(p) = pointer.filter(|p| blank_at(*p)) {
                st.vh_blank_press = Some(p);
            }
        }
        if ui.input(|i| i.pointer.primary_released()) {
            // Only the line whose band holds the press
            // origin consumes it (the drag resolver's press
            // ownership, one resolver over).
            if let Some((origin, seat)) = st.vh_seam_press {
                if seam_at(origin) == Some(seat) {
                    st.vh_seam_press = None;
                    let still = pointer.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && seam_at(p) == Some(seat)
                    });
                    if still {
                        st.vh_pinned_seam =
                            Some((ctx.row.rendition_id.clone(), seat));
                        // One paste pin per detail page: this
                        // pin releases the page wall's.
                        st.pinned_seam = None;
                        st.seam_press = None;
                        // Cross-face single activation (user
                        // ruling 2026-12-02): the pin is a
                        // version-face activation — it also
                        // retires the page face's single
                        // selection AND the version face's
                        // own selection (seam/selection
                        // mutual exclusion: a pin clears
                        // every selection), unless a page
                        // multi-selection stands (exempt).
                        if st.page_sel.is_empty() {
                            st.selected_page = None;
                            st.page_anchor = None;
                            st.selected_version = None;
                            st.selected_working_card = false;
                        }
                    }
                }
            }
            if let Some(origin) = st.vh_blank_press {
                if blank_at(origin) {
                    st.vh_blank_press = None;
                    let still = pointer.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL && blank_at(p)
                    });
                    if still {
                        st.vh_pinned_seam = None;
                    }
                }
            }
        }
        if let Some(p) = pointer {
            if let Some(seat) = seam_at(p) {
                let pinned_here = matches!(
                    &st.vh_pinned_seam,
                    Some((rid, s)) if *rid == ctx.row.rendition_id && *s == seat
                );
                if !pinned_here {
                    paint_seat(
                        ui,
                        seat,
                        egui::Stroke::new(2.0, palette_color(TEXT_WEAK)),
                    );
                }
            }
        }
        if let Some((rid, seat)) = &st.vh_pinned_seam {
            // Only the pin's own line paints it — every
            // line's resolver runs on the full-display wall.
            if *rid == ctx.row.rendition_id {
                let seat = *seat;
                paint_seat(ui, seat, egui::Stroke::new(2.5, ACCENT));
            }
        }
    }

    /// History card pointer resolution: background clicks
    /// select, background double-clicks open #406 at page 0,
    /// and drags reorder the line (numbered cards), number
    /// the working draft in (working card dropped on a
    /// version card's edge), or run the version-card drop
    /// (a card dropped on another card's CENTRE, or on any
    /// card of another language line — user ruling
    /// 2026-12-03: the whole source version runs through
    /// the page-level language split). Presses that start
    /// on a card's interactive children (its hot rects)
    /// never arm anything here — except the thumbnail
    /// strip: a thumb press belongs to the CARD (user
    /// ruling 2026-12-02: version cards drag whole, the
    /// thumbnails inside them never drag on their own), so
    /// thumbs are collected apart in thumb_rects and arm
    /// the card like card ground. A drag arms through the
    /// shared long-press gate (2026-11-30 convergence
    /// ruling); a press released before the gate arms,
    /// still on its own card and clear of the hot rects, is
    /// the click that selects — a short press ON a thumb
    /// keeps the thumb's own click instead (its response
    /// handles it in hist_thumbs_ui), so the release-select
    /// below keeps its hot-rect gate unchanged.
    ///
    /// Full-display coordination (user ruling 2026-12-03):
    /// this resolver runs once per rendered line. A press
    /// belongs to the line whose card was pressed (VhPress
    /// carries its rendition id) and only that line's
    /// resolver arms or clicks it. A drag belongs to its
    /// home line (st.vh_drag_rid): the resolver of the line
    /// whose cards contain the release point owns the drop,
    /// whichever line that is; the home line's resolver
    /// cancels a drag released over no card of any line
    /// (the other lines' previous-frame rects answer
    /// whether the pointer is over a card at all).
    #[allow(clippy::too_many_arguments)]
    fn hist_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        rows: &[RendRow],
        versions: &[Value],
        card_rects: &[(String, egui::Rect)],
        hot_rects: &[egui::Rect],
        thumb_rects: &[egui::Rect],
        acts: &mut Vec<DetailAct>,
    ) {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            st.vh_press = None;
            st.vh_drag = None;
            st.vh_drag_rid = None;
        }
        let Some(pos) = pointer else {
            if !primary_down {
                st.vh_press = None;
                st.vh_drag = None;
                st.vh_drag_rid = None;
            }
            return;
        };
        let in_hot = |p: egui::Pos2| hot_rects.iter().any(|r| r.contains(p));
        let in_thumb = |p: egui::Pos2| thumb_rects.iter().any(|r| r.contains(p));
        // Card ground is the card rect minus its hot
        // children — plus the thumbnail strip, which the
        // 2026-12-02 ruling gives back to the card.
        if primary_pressed && st.vh_drag.is_none() && (!in_hot(pos) || in_thumb(pos)) {
            if let Some((key, _)) = card_rects.iter().find(|(_, r)| r.contains(pos)) {
                let now = ui.input(|i| i.time);
                st.vh_press = Some(VhPress {
                    key: key.clone(),
                    rid: ctx.row.rendition_id.clone(),
                    gate: LongPressGate::start(now, pos),
                });
            }
        }
        if primary_down && st.vh_drag.is_none() {
            let mut cancel = false;
            let mut arm = None;
            if let Some(press) = &mut st.vh_press {
                // Only the pressed card's own line advances
                // its gate (the gate is stateful — a second
                // resolver must not consume its Arm step).
                if press.rid == ctx.row.rendition_id {
                    match press.gate.update(ui.ctx()) {
                        LongPressStep::Keep => {}
                        LongPressStep::Cancel => cancel = true,
                        LongPressStep::Arm => {
                            arm = Some((press.key.clone(), press.rid.clone()))
                        }
                    }
                }
            }
            if cancel {
                st.vh_press = None;
            }
            if let Some((key, rid)) = arm {
                st.vh_drag = Some(key);
                st.vh_drag_rid = Some(rid);
            }
        }
        // What a release at the pointer would do — shared
        // by the target highlight below and the release
        // itself, so the card framed here is the drop that
        // lands. The version-card drop (user ruling
        // 2026-12-03) takes a card's CENTRE half, and any
        // card of another line whole; a same-line EDGE
        // keeps the standing forms (reorder for a numbered
        // card, 定号插入 for the working card — and a
        // numbered card's edge over the working card has
        // never been a landing and stays none).
        let drop_is_card = |same_line: bool, trect: &egui::Rect| -> bool {
            if !same_line {
                return true;
            }
            (pos.x - trect.center().x).abs() <= trect.width() * 0.25
        };
        // Drag visuals: a seam at the target card's edge for a
        // line reorder; a highlight over the target card for a
        // 定号插入 (the prototype's .dragover form); a dashed
        // accent frame for a version-card drop (the page
        // drag's version-face ink, one face over).
        if let Some(drag_key) = st.vh_drag.clone() {
            let same_line =
                st.vh_drag_rid.as_deref() == Some(ctx.row.rendition_id.as_str());
            let target = card_rects
                .iter()
                .find(|(k, r)| !(same_line && *k == drag_key) && r.contains(pos));
            if let Some((tkey, trect)) = target {
                if drop_is_card(same_line, trect) {
                    let r = trect.shrink(0.5);
                    let stroke = egui::Stroke::new(1.0, ACCENT);
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                        ui.painter().add(shape);
                    }
                    let _ = tkey;
                } else if drag_key == "working" {
                    ui.painter()
                        .rect_filled(*trect, 6.0, palette_color(CHIP_ORANGE_BG));
                    dashed_card_border(
                        ui.painter(),
                        *trect,
                        6.0,
                        palette_color(CHIP_ORANGE_FG),
                        1.0,
                    );
                    let _ = tkey;
                } else if tkey != "working" {
                    let before = pos.x < trect.center().x;
                    let x = if before { trect.left() - 6.0 } else { trect.right() + 6.0 };
                    ui.painter().line_segment(
                        [egui::pos2(x, trect.top()), egui::pos2(x, trect.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                }
            }
            // The ghost is the SOURCE line's to paint — its
            // own card rects and version rows are the ones
            // that know the dragged card; every other line
            // paints only its target highlight above.
            if same_line {
            // The dragged card's ghost follows the pointer: the
            // WHOLE card lifts, not a version chip (user ruling
            // 2026-11-30). The ghost is the source card's own
            // size, anchored at the grab point inside the card
            // (the press start), so it does not jump when the
            // drag arms; its body is painted in the #101 page
            // ghost's idiom — content at alpha 205 under a
            // 1.5px accent stroke — in the card's own makeup:
            // panel fill, the head's tag row (bigver chip +
            // status badge) and the thumbnail strip at
            // hist_thumbs_ui's geometry. The head's interactive
            // furniture (language chips, action buttons) is not
            // painted: a ghost carries the card's identity, not
            // its controls.
            if let Some((_, drect)) = card_rects.iter().find(|(k, _)| *k == drag_key) {
                let grab = st
                    .vh_press
                    .as_ref()
                    .filter(|p| p.key == drag_key)
                    .map(|p| p.gate.origin - drect.min)
                    .unwrap_or_else(|| egui::vec2(30.0, 14.0));
                let ghost = egui::Rect::from_min_size(pos - grab, drect.size());
                // The ghost paints on the Foreground layer,
                // not the body's painter: the body painter is
                // clipped to the detail area and sits under
                // the fixed sidebar in paint order, so a drag
                // carried over the sidebar lost its ghost
                // there (user report 2026-12-02; the page
                // wall's ghost takes the same layer for the
                // same reason). The drop-target highlight
                // above stays on the body painter — it only
                // ever shows over the body.
                let ghost_painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("version_drag_ghost"),
                ));
                let alpha = |c: egui::Color32| {
                    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 205)
                };
                ghost_painter.rect_filled(ghost, 6.0, alpha(palette_color(PANEL_BG)));
                // The dragged card's version row (the working
                // card reads its pages from the working row).
                let version = if drag_key == "working" {
                    ctx.row.working.clone()
                } else {
                    versions.iter().find(|v| s(v, "id") == drag_key).cloned()
                };
                let inner = ghost_painter.with_clip_rect(ghost.shrink(1.0));
                let inner_w = (ghost.width() - 22.0).max(160.0);
                let origin = ghost.min + egui::vec2(11.0, 11.0);
                // Head tag row: the bigver chip and the status
                // badge, in the head's own forms (VH_TAG_H tall,
                // ink-centred text).
                let (chip_text, chip_fill, chip_fg, badge) = if drag_key == "working" {
                    (
                        tr("未定号").to_string(),
                        palette_color(PRESSED_BG),
                        palette_color(TEXT_MAIN),
                        Some((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG)),
                    )
                } else {
                    let status = version.as_ref().map(|v| s(v, "status")).unwrap_or_default();
                    // Same in-use accent rule as the card
                    // itself (user ruling 2026-12-01): the
                    // ghost's bigver chip fills only when the
                    // dragged version is the one in use.
                    let is_using = ctx.using_id.as_deref() == Some(drag_key.as_str());
                    let badge = match status.as_str() {
                        "draft" => Some((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG)),
                        "rejected" => Some((tr("未通过"), palette_color(ROSE), ROSE_SOFT_BG)),
                        "recalled" => Some((tr("已撤回"), palette_color(ROSE), ROSE_SOFT_BG)),
                        _ => None,
                    };
                    (
                        format!(
                            "v{}",
                            version.as_ref().map(|v| s(v, "semver")).unwrap_or_default()
                        ),
                        if is_using {
                            ACCENT
                        } else {
                            palette_color(PRESSED_BG)
                        },
                        if is_using {
                            egui::Color32::WHITE
                        } else {
                            palette_color(TEXT_MAIN)
                        },
                        badge,
                    )
                };
                let chip_font = egui::FontId::new(12.0, egui::FontFamily::Monospace);
                let chip_galley = inner.layout_no_wrap(chip_text, chip_font, chip_fg);
                let chip_rect = egui::Rect::from_min_size(
                    origin,
                    egui::vec2(chip_galley.size().x + 16.0, VH_TAG_H),
                );
                inner.rect_filled(chip_rect, 6.0, alpha(chip_fill));
                paint_tag_text(&inner, chip_rect, chip_galley, chip_fg);
                if let Some((text, fg, bg)) = badge {
                    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
                    let galley = inner.layout_no_wrap(text.to_string(), font, fg);
                    let badge_rect = egui::Rect::from_min_size(
                        egui::pos2(chip_rect.right() + 6.0, origin.y),
                        egui::vec2(galley.size().x + 16.0, VH_TAG_H),
                    );
                    inner.rect_filled(badge_rect, 6.0, alpha(palette_color(bg)));
                    paint_tag_text(&inner, badge_rect, galley, fg);
                }
                // Thumbnail strip at the card's own geometry:
                // the strip's column math, textures at the page
                // ghost's alpha 205, clipped at the card's foot.
                if let Some(v) = version.as_ref() {
                    let page_count = i(v, "page_count").max(0) as usize;
                    if page_count > 0 {
                        let thumb_vid = s(v, "id");
                        let per_row = (((inner_w + 6.0) / (280.0 + 6.0)).floor() as usize)
                            .max(1)
                            .min(page_count);
                        let thumb_w = (inner_w - 6.0 * (per_row as f32 - 1.0)) / per_row as f32;
                        let mut y = origin.y + VH_TAG_H + 9.0;
                        for row_start in (0..page_count).step_by(per_row) {
                            let row_end = (row_start + per_row).min(page_count);
                            let img_w = (thumb_w - 3.0).max(60.0);
                            let img_h = img_w * 9.0 / 16.0;
                            for (n, p) in (row_start..row_end).enumerate() {
                                let trect = egui::Rect::from_min_size(
                                    egui::pos2(
                                        origin.x + n as f32 * (thumb_w + 6.0) + 1.5,
                                        y + 1.5,
                                    ),
                                    egui::vec2(img_w, img_h),
                                );
                                if let Some(tex) = self.thumb(&thumb_vid, p) {
                                    inner.image(
                                        tex.id(),
                                        trect,
                                        egui::Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                                    );
                                } else {
                                    inner.rect_filled(trect, 0.0, alpha(palette_color(HOVER_BG)));
                                }
                            }
                            y += img_h + 3.0 + 6.0;
                        }
                    }
                }
                // The frame goes over the body's edge: a solid
                // accent stroke, or the dashed form for a
                // numbered draft / rejected card in the card
                // border's own status colour — amber for a
                // draft, rose for a rejected card (user ruling
                // 2026-11-30: the ghost's dashes take the
                // card's own colour, not the accent).
                let dash_color = if drag_key == "working" {
                    None
                } else {
                    version.as_ref().and_then(|v| match s(v, "status").as_str() {
                        "draft" => Some(palette_color(CHIP_ORANGE_FG)),
                        "rejected" => Some(palette_color(ROSE)),
                        _ => None,
                    })
                };
                if let Some(color) = dash_color {
                    dashed_card_border(&ghost_painter, ghost, 6.0, color, 1.5);
                } else {
                    ghost_painter.rect_stroke(
                        ghost,
                        6.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            }
        }
        if primary_released {
            if st.vh_drag.is_some() {
                let drag_key = st.vh_drag.clone().unwrap_or_default();
                let drag_rid = st.vh_drag_rid.clone().unwrap_or_default();
                let same_line = drag_rid == ctx.row.rendition_id;
                let target = card_rects
                    .iter()
                    .find(|(k, r)| !(same_line && *k == drag_key) && r.contains(pos))
                    .cloned();
                if let Some((tkey, trect)) = target {
                    // This line holds the drop card: the drop
                    // is ours to land, whichever line the
                    // drag came from.
                    st.vh_drag = None;
                    st.vh_drag_rid = None;
                    st.vh_press = None;
                    if !same_line || drop_is_card(same_line, &trect) {
                        // The version-card drop (user ruling
                        // 2026-12-03): any card of another
                        // line, or the centre of a card of
                        // this line. The ids resolve through
                        // the block's rows — a "working" key
                        // names its own line's working row.
                        let source_id = if drag_key == "working" {
                            rows.iter()
                                .find(|r| r.rendition_id == drag_rid)
                                .and_then(|r| r.working.as_ref())
                                .map(|w| s(w, "id"))
                        } else {
                            Some(drag_key.clone())
                        };
                        let target_id = if tkey == "working" {
                            ctx.row.working.as_ref().map(|w| s(w, "id"))
                        } else {
                            Some(tkey.clone())
                        };
                        if let (Some(source_id), Some(target_id)) =
                            (source_id, target_id)
                        {
                            if source_id != target_id {
                                acts.push(DetailAct::VersionCardDrop {
                                    source_version_id: source_id,
                                    target_version_id: target_id,
                                });
                            }
                        }
                    } else if drag_key == "working" {
                        if tkey != "working" {
                            let base = versions
                                .iter()
                                .find(|v| s(v, "id") == tkey);
                            if let Some(base) = base {
                                acts.push(DetailAct::InsertWorkingAt {
                                    working_id: ctx
                                        .row
                                        .working
                                        .as_ref()
                                        .map(|w| s(w, "id")),
                                    rendition_id: ctx.row.rendition_id.clone(),
                                    base_version_id: tkey.clone(),
                                    base_semver: s(base, "semver"),
                                });
                            }
                        }
                    } else if tkey != "working" {
                        // Line reorder over the display order
                        // (numbered cards only).
                        let mut order: Vec<String> =
                            versions.iter().map(|v| s(v, "id")).collect();
                        if let (Some(from), Some(tpos)) = (
                            order.iter().position(|id| *id == drag_key),
                            order.iter().position(|id| *id == tkey),
                        ) {
                            let moved = order.remove(from);
                            let after = pos.x >= trect.center().x;
                            let mut at = tpos;
                            if from < tpos {
                                at = tpos - 1 + if after { 1 } else { 0 };
                            } else if after {
                                at = tpos + 1;
                            }
                            at = at.min(order.len());
                            order.insert(at, moved);
                            let changed = order
                                .iter()
                                .enumerate()
                                .any(|(n, id)| versions.get(n).is_none_or(|v| s(v, "id") != *id));
                            if changed {
                                acts.push(DetailAct::ReorderLine {
                                    rendition_id: ctx.row.rendition_id.clone(),
                                    version_ids: order,
                                });
                            }
                        }
                    }
                    // (A numbered card's edge over the working
                    // card lands nothing, as before.)
                    return;
                }
                if same_line {
                    // No card of this line took the drop: if
                    // the pointer is over another line's card
                    // (previous-frame rects), that line's
                    // resolver owns the drop and this one
                    // stands down; over no card at all, the
                    // drag cancels here, in its home line.
                    let over_other = st.hist_card_rects.iter().any(|(rid, rects)| {
                        rid != &drag_rid && rects.iter().any(|(_, r)| r.contains(pos))
                    });
                    if !over_other {
                        st.vh_drag = None;
                        st.vh_drag_rid = None;
                        st.vh_press = None;
                    }
                }
                // Another line's drag, released away from
                // this line's cards, is not ours to resolve.
                return;
            }
            if let Some(press) = st.vh_press.take() {
                if press.rid != ctx.row.rendition_id {
                    // Another line's press: only its own
                    // line's resolver may click it — hand it
                    // back untouched.
                    st.vh_press = Some(press);
                } else {
                let key = press.key;
                if press.gate.origin.distance(pos) <= FOLDER_PRESS_MOVE_TOLERANCE {
                    if let Some((_, rect)) =
                        card_rects.iter().find(|(k, _)| *k == key)
                    {
                        if rect.contains(pos) && !in_hot(pos) {
                            // Select: the version this card stands for
                            // (working card keeps its own selection flag
                            // so mirror-state never double-highlights latest).
                            if key == "working" {
                                st.selected_working_card = true;
                                st.selected_version =
                                    ctx.row.working.as_ref().map(|w| s(w, "id"));
                            } else {
                                st.selected_working_card = false;
                                st.selected_version = Some(key.clone());
                            }
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // (page_sel non-empty) is exempt,
                            // per the ruling's premise.
                            // Both seam pins retire with
                            // the click in the same gate
                            // (seam/selection mutual
                            // exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                            st.bind_pick = None;
                            st.visual_sel = Some(if key == "working" {
                                UnitVisualSel::WorkingCard
                            } else {
                                UnitVisualSel::VersionCard(key.clone())
                            });
                            // Double-click opens #406 at page 0
                            // with the card's own version.
                            let now = ui.input(|i| i.time);
                            let dbl = st
                                .vh_last_click
                                .as_ref()
                                .is_some_and(|(rid, k, t)| {
                                    *rid == ctx.row.rendition_id
                                        && *k == key
                                        && now - *t < 0.4
                                });
                            if dbl {
                                let version = if key == "working" {
                                    ctx.row
                                        .working
                                        .clone()
                                        .or_else(|| ctx.row.latest.clone())
                                } else {
                                    versions
                                        .iter()
                                        .find(|v| s(v, "id") == key)
                                        .cloned()
                                };
                                if let Some(v) = version {
                                    self.open_light(st, &v, 0);
                                }
                                st.vh_last_click = None;
                            } else {
                                st.vh_last_click = Some((
                                    ctx.row.rendition_id.clone(),
                                    key.clone(),
                                    now,
                                ));
                            }
                        }
                    }
                }
                }
            }
        }
        if !primary_down && st.vh_drag.is_none() {
            // A press that never armed and never released inside
            // (scroll, window loss) dies quietly.
            if pointer.is_none() {
                st.vh_press = None;
            }
        }
    }
}

/// The #101 card head's tag height (user ruling 2026-11-30):
/// the .vh-bigver chip's 24px is the reference — the status
/// badge and the language chips are exactly this tall, so
/// the head's three tags read as one family (same height,
/// same radius 6, same 12px text, same 8px side padding,
/// same ink-centred paint). Widened to every card on the
/// page (user ruling 2026-12-01): the thumb wall's language
/// chip and the kid cards' chip in content_detail.rs take
/// this height too, through chip_h.
pub(super) const VH_TAG_H: f32 = 24.0;

/// Paint a laid-out tag label centred in `rect` by its INK
/// bounds (the galley's mesh bounds), not by the galley box.
/// The box carries the font's full line height (ascent +
/// descent + line gap), whose centre is not the ink's
/// centre, so box centring left the version digits visibly
/// off-centre — worst in the Monospace face (user report
/// 2026-11-30). Ink centring is font-independent; a galley
/// without mesh falls back to box centring.
fn paint_tag_text(
    painter: &egui::Painter,
    rect: egui::Rect,
    galley: std::sync::Arc<egui::Galley>,
    fg: egui::Color32,
) {
    let ink = galley.mesh_bounds;
    let pos = if ink.is_positive() {
        egui::pos2(
            rect.center().x - ink.center().x,
            rect.center().y - ink.center().y,
        )
    } else {
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        )
    };
    painter.galley(pos, galley, fg);
}

/// The history card head's badge form (H4, visual pass
/// 2026-11-26): the prototype's `.vh-card-head .badge` over
/// the final `.badge` cascade — 24px tall, radius 6, 12px
/// text. Side padding is 8px since the 2026-11-30 family
/// unification (the prototype's 0/10 yields to the user's
/// one-family ruling; the bigver chip's 0/8 is the shared
/// value). The generic `chip` is the plain `.badge` form
/// (20px, 11px) and stays untouched for its other surfaces;
/// this head form is local to #101.
fn vh_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 16.0, VH_TAG_H),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 6.0, palette_color(bg));
    paint_tag_text(ui.painter(), rect, galley, fg);
}

/// One history-card caption line at the card's 11.5px faint
/// weight. The line is allocated at a FIXED line height, so the
/// caption block has the same height on every card — the draft
/// card's two-line caption (time · author, then 未定号草稿) is
/// the reference (user ruling 2026-11-27: the card labels'
/// heights were inconsistent). The number of wrapped lines is
/// taken from the laid-out galley so long revision notes still
/// reserve their own lines.
fn vh_caption_line(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let w = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), font, color, w);
    let lines = galley.lines().count().max(1);
    let line_h = 15.5;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(w, line_h * lines as f32),
        egui::Sense::hover(),
    );
    ui.painter().galley(rect.min, galley, color);
}

/// Hand-drawn dashed rounded-rect border (H5, visual pass
/// 2026-11-26): the prototype's draftv / pubrej history
/// cards carry a DASHED border (amber / rose). egui frame
/// strokes cannot dash, so a dashed card's frame keeps a
/// transparent stroke of the SAME width (identical
/// geometry) and the dashes are painted over its rect
/// afterwards — dashed_rule's segment technique carried
/// around a rounded path (5px on, 3.5px off). `width` is
/// the border width: history cards pass 1.5 (user ruling
/// 2026-11-27: card borders are a constant 1.5px in every
/// state); the chip / picking / drag-over outlines that
/// also use this helper keep their 1.0.
pub(super) fn dashed_card_border(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    color: egui::Color32,
    width: f32,
) {
    let rect = rect.shrink(width * 0.5);
    let rad = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let (min, max) = (rect.min, rect.max);
    let mut path: Vec<egui::Pos2> = Vec::new();
    // Clockwise from the top edge's left end: straight,
    // corner arc, straight, … closing back at the start.
    path.push(egui::pos2(min.x + rad, min.y));
    path.push(egui::pos2(max.x - rad, min.y));
    let corners = [
        (
            egui::pos2(max.x - rad, min.y + rad),
            -std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(max.x - rad, max.y - rad), 0.0),
        (
            egui::pos2(min.x + rad, max.y - rad),
            std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(min.x + rad, min.y + rad), std::f32::consts::PI),
    ];
    let straights = [
        egui::pos2(max.x, max.y - rad),
        egui::pos2(min.x + rad, max.y),
        egui::pos2(min.x, min.y + rad),
        egui::pos2(min.x + rad, min.y),
    ];
    for (idx, (c, a0)) in corners.iter().enumerate() {
        for k in 1..=6 {
            let a = a0 + (k as f32) * (std::f32::consts::FRAC_PI_2 / 6.0);
            path.push(*c + egui::vec2(rad * a.cos(), rad * a.sin()));
        }
        path.push(straights[idx]);
    }
    let stroke = egui::Stroke::new(width, color);
    let period = 8.5f32;
    let mut phase = 0.0f32;
    for w in 0..path.len() {
        let a = path[w];
        let b = path[(w + 1) % path.len()];
        let seg = b - a;
        let len = seg.length();
        if len <= 0.0 {
            continue;
        }
        let dir = seg / len;
        let mut t = 0.0f32;
        while t < len {
            let cyc = (phase + t) % period;
            let step = if cyc < 5.0 {
                (5.0 - cyc).min(len - t)
            } else {
                (period - cyc).min(len - t)
            };
            if cyc < 5.0 && step > 0.0 {
                painter.line_segment([a + dir * t, a + dir * (t + step)], stroke);
            }
            t += step.max(0.01);
        }
        phase = (phase + len) % period;
    }
}

/// The history card head's button form (prototype: .btn at the
/// card-head size — min-height 24, 12px text, 0/10 padding).
/// The label carries .strong: the prototype's .btn weight is
/// 600 (final cascade) and strong is the client's standing
/// approximation for that tier (G1, visual pass 2026-11-26).
fn vh_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        )
        .fill(palette_color(HOVER_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 24.0)),
    )
}

fn vh_btn_primary(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.0)
                .strong()
                .color(egui::Color32::WHITE),
        )
        .fill(ACCENT)
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 24.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_card_stacks_head_thumbs_caption_vertically() {
        let ctx = egui::Context::default();
        let mut card_rect = egui::Rect::NOTHING;
        let mut head_rect = egui::Rect::NOTHING;
        let mut thumbs_rect = egui::Rect::NOTHING;
        let mut caption_rect = egui::Rect::NOTHING;
        let card_w = 280.0f32;
        let inner_w = card_w - 22.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            },
            |ctx_ui| {
                egui::CentralPanel::default().show(ctx_ui, |ui| {
                    ui.horizontal_top(|ui| {
                        card_rect = egui::Frame::NONE
                            .stroke(egui::Stroke::new(1.0, egui::Color32::GRAY))
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_w);
                                    head_rect = ui
                                        .horizontal(|ui| {
                                            ui.label("v1.0.0");
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let _ = ui.button("使用");
                                                },
                                            );
                                        })
                                        .response
                                        .rect;
                                    ui.add_space(9.0);
                                    thumbs_rect = ui
                                        .horizontal(|ui| {
                                            ui.allocate_exact_size(
                                                egui::vec2(inner_w, inner_w * 9.0 / 16.0),
                                                egui::Sense::hover(),
                                            );
                                        })
                                        .response
                                        .rect;
                                    ui.add_space(8.0);
                                    caption_rect = ui.label("2026-11-26 · 超级管理员").rect;
                                });
                            })
                            .response
                            .rect;
                    });
                });
            },
        );
        out.textures_delta.clear();
        assert!(card_rect.width() <= card_w + 1.0, "card_rect={card_rect:?}");
        assert!(
            head_rect.max.y < thumbs_rect.min.y,
            "head={head_rect:?}, thumbs={thumbs_rect:?}"
        );
        assert!(
            thumbs_rect.max.y < caption_rect.min.y,
            "thumbs={thumbs_rect:?}, caption={caption_rect:?}"
        );
    }
}
