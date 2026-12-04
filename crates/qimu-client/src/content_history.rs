use super::*;
use crate::content_bind::cross_bound_lang_codes;
use crate::content_detail::page_id_at;
use crate::content_detail::row_using_version;

// ----------------------------------------------------------------
// #101 模块详情 — 历史版本墙簇. Split from content_detail.rs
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
    /// Language codes bound to a version from OUTSIDE this
    /// block (cross-unit rows), per numbered version —
    /// attributed by page entity like the label sets (see
    /// the construction in unit_history_line_ui).
    /// hist_lang_state consults this only when no in-block
    /// language group exists for the language: the partner
    /// is real but lives in another block, so the chip
    /// reads as bound ("linked"), never as a missing
    /// translation.
    cross_langs: Vec<(String, Vec<String>)>,
    mounts: Vec<Value>,
    /// Review marks on this module's versions (user ruling
    /// 2026-12-04): (version id, source) pairs parsed from
    /// the detail payload's `review_marks` map — `machine`
    /// renders 「机翻」, `manual` renders 「需复核」.
    review_marks: Vec<(String, String)>,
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

/// One card's sort keys on the mixed version wall, in
/// the wall's display order: exactly the keys
/// unit_history_ui's flat sort compares (drafts first —
/// drafts carry no number since the 2026-12-03 ruling and
/// stand ahead of every numbered card, ordered among
/// themselves by the chain below — then SemVer newest
/// first, then the version's own language in global
/// priority order, then creation time newest first, then
/// id). Built once per frame alongside the flat sequence
/// and handed to the drag resolver, so a seam drop can
/// compute where a renumbered card would land under the
/// very order the wall renders.
#[derive(Clone)]
struct HistFlatNum {
    id: String,
    semver: qimu_core::semver::SemVer,
    lang_idx: usize,
    created_ms: i64,
    draft: bool,
}

/// The wall comparator over flat entries — the same key
/// chain as unit_history_ui's sort_by, shared so the
/// renumber simulation below can never drift from the
/// rendered order. The draft rank leads: an unnumbered
/// draft precedes every numbered card (working cards are
/// pushed ahead of the whole sequence separately, so the
/// wall reads working / drafts / published-by-number).
fn hist_flat_cmp(a: &HistFlatNum, b: &HistFlatNum) -> std::cmp::Ordering {
    b.draft
        .cmp(&a.draft)
        .then_with(|| b.semver.cmp(&a.semver))
        .then_with(|| a.lang_idx.cmp(&b.lang_idx))
        .then_with(|| b.created_ms.cmp(&a.created_ms))
        .then_with(|| a.id.cmp(&b.id))
}

/// Whether the dragged card (by key) is a draft row of
/// `versions` — the seam gates' shared test in
/// hist_drag_resolve. The working card is not a draft for
/// this purpose: its edge drop is the 定号插入， a
/// different landing that stays open.
fn drag_is_draft(drag_key: &str, versions: &[Value]) -> bool {
    drag_key != "working"
        && versions
            .iter()
            .find(|v| s(v, "id") == drag_key)
            .map(|v| s(v, "status") == "draft")
            .unwrap_or(false)
}

/// Pick the new version number for a seam-drop
/// reposition (user ruling 2026-12-03 11:00, superseding
/// the 甲 ruling of 10:58): the dragged numbered card
/// dropped on a same-line card's edge band — the wall's
/// seam seat — takes a NEW number that lands it exactly
/// at the drop slot in the flat wall order; its content
/// and identity do not change. `flat` is the displayed
/// numbered sequence (wall order, dragged card included),
/// `slot` the insertion index into the sequence WITHOUT
/// the dragged card, and `line_numbers` the numbers
/// already taken inside the dragged card's own rendition
/// (core's renumber validation frees a number per
/// rendition only, so a candidate colliding there is
/// skipped, never pushed). Candidate order: a number
/// strictly between the two neighbours, stepped up from
/// the lower neighbour (patch, then minor, then major —
/// the next small number above it); the neighbours' own
/// numbers, which can still land the slot exactly through
/// the tie-break chain; then the nearest feasible number
/// outside the slot (stepped above the upper neighbour,
/// then below the lower one). Every candidate is proven
/// by simulating the wall sort with the dragged card
/// renumbered; the first exact landing wins, else the
/// closest landing that actually moves the card. None =
/// no legal number exists — the caller refuses with a
/// toast and nothing is written.
fn hist_renumber_pick(
    flat: &[HistFlatNum],
    drag_id: &str,
    slot: usize,
    line_numbers: &std::collections::HashSet<qimu_core::semver::SemVer>,
) -> Option<qimu_core::semver::SemVer> {
    use qimu_core::semver::{Increment, SemVer};
    let drag = flat.iter().find(|e| e.id == drag_id)?;
    let cur = flat.iter().position(|e| e.id == drag_id)?;
    let rest: Vec<HistFlatNum> = flat
        .iter()
        .filter(|e| e.id != drag_id)
        .cloned()
        .collect();
    if slot > rest.len() {
        return None;
    }
    let upper = if slot > 0 { Some(rest[slot - 1].semver) } else { None };
    let lower = rest.get(slot).map(|e| e.semver);
    let mut candidates: Vec<SemVer> = Vec::new();
    match (upper, lower) {
        (Some(p), Some(sv)) => {
            for inc in [Increment::Patch, Increment::Minor, Increment::Major] {
                let cand = sv.bumped(inc);
                if cand < p {
                    candidates.push(cand);
                }
            }
            candidates.push(sv);
            candidates.push(p);
            for inc in [Increment::Patch, Increment::Minor, Increment::Major] {
                candidates.push(p.bumped(inc));
            }
            if sv.patch > 0 {
                candidates.push(SemVer::new(sv.major, sv.minor, sv.patch - 1));
            }
            if sv.minor > 0 {
                candidates.push(SemVer::new(sv.major, sv.minor - 1, 0));
            }
            if sv.major > 0 {
                candidates.push(SemVer::new(sv.major - 1, 0, 0));
            }
        }
        (None, Some(sv)) => {
            // The front slot: any number above the wall's
            // current maximum lands first; the smallest
            // step is preferred.
            for inc in [Increment::Patch, Increment::Minor, Increment::Major] {
                candidates.push(sv.bumped(inc));
            }
        }
        (Some(p), None) => {
            // The end slot: a number below the wall's
            // current minimum, stepped down from it.
            if p.patch > 0 {
                candidates.push(SemVer::new(p.major, p.minor, p.patch - 1));
            }
            if p.minor > 0 {
                candidates.push(SemVer::new(p.major, p.minor - 1, 0));
            }
            if p.major > 0 {
                candidates.push(SemVer::new(p.major - 1, 0, 0));
            }
        }
        (None, None) => return None,
    }
    let mut tried: Vec<SemVer> = Vec::new();
    let mut best: Option<(usize, SemVer)> = None;
    for cand in candidates {
        if cand == drag.semver
            || line_numbers.contains(&cand)
            || tried.contains(&cand)
        {
            continue;
        }
        tried.push(cand);
        // Simulate the wall sort with the dragged card
        // renumbered: its other keys (own language,
        // creation time, id) do not change.
        let mut sim: Vec<HistFlatNum> = rest.clone();
        let mut moved = drag.clone();
        moved.semver = cand;
        sim.push(moved);
        sim.sort_by(|a, b| hist_flat_cmp(a, b));
        let landing = sim.iter().position(|e| e.id == drag_id)?;
        if landing == slot {
            return Some(cand);
        }
        if landing != cur {
            let dist = landing.abs_diff(slot);
            if best.is_none_or(|(d, _)| dist < d) {
                best = Some((dist, cand));
            }
        }
    }
    best.map(|(_, cand)| cand)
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
                // The marked representative must be a
                // PUBLISHED version of the group — the
                // three-key derivation's marker gate (user
                // ruling 2026-12-03), the same gate
                // row_lang_group_rep applies; an ungated
                // match here let a marker on a draft or a
                // recalled version speak for the group.
                representative = versions
                    .iter()
                    .find(|v| {
                        s(v, "id") == use_sel
                            && in_group(v)
                            && s(v, "status") == "normal"
                    })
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
        // No version of that language lives in this block.
        // A cross-unit binding still makes the language
        // bound — the partner sits in another block, outside
        // this derivation's reach — so the chip reads as
        // bound ("linked"), never as a missing translation.
        let code = lang_code_of(lang);
        let linked = ctx
            .cross_langs
            .iter()
            .find(|(id, _)| id == &vid)
            .is_some_and(|(_, codes)| codes.iter().any(|c| c == &code));
        return if linked { "linked" } else { "missing" };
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
    // #406 at that page, a numbered card's same-line edge
    // drop renumbers it into that seat (user ruling
    // 2026-12-03 11:00), the working card's edge drop is
    // the 定号插入， and a card dropped on another card's
    // centre (or on any card of another line) runs the
    // version-card drop. Head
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
        // Version-wall mixed display (user ruling
        // 2026-12-03 10:49, superseding the same day's
        // (form x version language) group presentation of
        // batch53 / line C): the wall is ONE flat sequence
        // of cards — the working drafts first (the standing
        // convention), then every numbered version of every
        // rendition mixed together, sorted by version
        // number alone, newest first (the core SemVer
        // ordering); a tie on a number breaks by the
        // version's OWN language in global priority order,
        // then by creation time, newest first. No language
        // groups, no group headers. The segctl's choice no
        // longer gates this face (it still drives the page
        // wall above and the group a block opens on), and
        // the bind session renders this face unchanged
        // (user ruling 2026-12-03): its version cards are
        // the session's second hop — a double-click dives
        // into the card's thumbnails face.
        let priority_order = self.lang_priority_codes();
        let hidden = self.hist_collapsed_versions(st, &rows, &priority_order);
        // The per-line machinery state, built once per
        // rendition row: the line's context plus its
        // DISPLAY order (display_versions). The render
        // sequence below is the flat one; the resolvers
        // keep speaking display order — seam seats index
        // it, and the paste side re-derives the same
        // order — because every resolver works off the
        // card rects, never off the render sequence, so
        // the two orders never have to agree. The one
        // exception is the seam reposition's number pick,
        // which is computed against the flat sequence's
        // own sort keys (flat_nums below): a renumber
        // lands in the RENDERED order, not the display
        // order.
        let lines: Vec<(HistCtx, Vec<Value>)> = rows
            .iter()
            .map(|row| {
                let ctx = self.hist_line_ctx(st, row);
                let versions = display_versions(&ctx.row);
                (ctx, versions)
            })
            .collect();
        // The selected line's working-card bookkeeping
        // (the old per-line render's, on the selected
        // rendition): a selected line with no working
        // draft cannot keep a working selection lit.
        if let Some((ctx, _)) = lines
            .iter()
            .find(|(ctx, _)| ctx.row.rendition_id == selected.rendition_id)
        {
            if ctx.row.working.is_none() {
                st.selected_working_card = false;
                // The visual source follows the functional
                // flag: a working card that no longer exists
                // cannot stay lit, nor light up again if one
                // reappears.
                if matches!(st.visual_sel, Some(UnitVisualSel::WorkingCard)) {
                    st.visual_sel = None;
                }
            }
        }
        // Whole-card right-click layers, one per line over
        // the PREVIOUS frame's rects (see hist_mark_layer).
        for (ctx, versions) in &lines {
            self.hist_mark_layer(ui, st, ctx, &rows, versions, acts);
        }
        // The flat card sequence: (line index, card key,
        // the version object of a version card). Working
        // cards first in rendition order; the remaining
        // cards then sort by the ruling's key chain —
        // drafts (unnumbered since 2026-12-03) ahead of the
        // published cards, published by number.
        // Binding-collapsed versions file no card (see
        // hist_collapsed_versions).
        let mut flat: Vec<(usize, String, Option<Value>)> = Vec::new();
        for (idx, (ctx, _)) in lines.iter().enumerate() {
            if let Some(w) = &ctx.row.working {
                if !hidden.contains(&s(w, "id")) {
                    flat.push((idx, "working".to_string(), None));
                }
            }
        }
        let mut numbered: Vec<(usize, Value)> = Vec::new();
        for (idx, (ctx, _)) in lines.iter().enumerate() {
            for v in &ctx.row.versions {
                if !hidden.contains(&s(v, "id")) {
                    numbered.push((idx, v.clone()));
                }
            }
        }
        numbered.sort_by(|(ia, a), (ib, b)| {
            let semver = |v: &Value| {
                qimu_core::semver::SemVer::parse(&s(v, "semver"))
                    .unwrap_or(qimu_core::semver::SemVer::new(0, 0, 0))
            };
            let lang_idx = |idx: usize, v: &Value| {
                let code = lang_code_of(&hist_version_lang(v, &rows[idx].lang));
                priority_order
                    .iter()
                    .position(|c| c == &code)
                    .unwrap_or(usize::MAX)
            };
            // Drafts first (they carry no number since
            // 2026-12-03): the draft rank leads the chain,
            // exactly as in hist_flat_cmp.
            let draft = |v: &Value| s(v, "status") == "draft";
            draft(b)
                .cmp(&draft(a))
                .then_with(|| semver(b).cmp(&semver(a)))
                .then_with(|| lang_idx(*ia, a).cmp(&lang_idx(*ib, b)))
                .then_with(|| i(b, "created_ms").cmp(&i(a, "created_ms")))
                .then_with(|| s(a, "id").cmp(&s(b, "id")))
        });
        // The flat sequence's sort keys, kept in display
        // order for the drag resolver: a seam drop
        // renumbers the dragged card, and the new number
        // is proven against these very keys (see
        // hist_renumber_pick). Built with the same key
        // derivations as the sort above.
        let flat_nums: Vec<HistFlatNum> = numbered
            .iter()
            .map(|(idx, v)| HistFlatNum {
                id: s(v, "id"),
                semver: qimu_core::semver::SemVer::parse(&s(v, "semver"))
                    .unwrap_or(qimu_core::semver::SemVer::new(0, 0, 0)),
                lang_idx: {
                    let code =
                        lang_code_of(&hist_version_lang(v, &rows[*idx].lang));
                    priority_order
                        .iter()
                        .position(|c| c == &code)
                        .unwrap_or(usize::MAX)
                },
                created_ms: i(v, "created_ms"),
                draft: s(v, "status") == "draft",
            })
            .collect();
        flat.extend(numbered.into_iter().map(|(idx, v)| {
            let id = s(&v, "id");
            (idx, id, Some(v))
        }));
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
        // ONE sticky max across the whole wall: every card is the
        // same height, and the target never shrinks when the
        // draft card leaves (its measured height stays as the
        // floor). 0 = nothing measured yet, so cards render
        // naturally and are measured on this pass.
        let target_h = st
            .hist_card_h
            .values()
            .cloned()
            .fold(0.0f32, f32::max);
        let mut line_rects: Vec<Vec<(String, egui::Rect)>> =
            (0..lines.len()).map(|_| Vec::new()).collect();
        let mut line_hots: Vec<Vec<egui::Rect>> =
            (0..lines.len()).map(|_| Vec::new()).collect();
        let mut line_thumbs: Vec<Vec<egui::Rect>> =
            (0..lines.len()).map(|_| Vec::new()).collect();
        for chunk in flat.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (idx, key, version) in chunk {
                    let (ctx, _) = &lines[*idx];
                    let (rect, hots, thumbs) = if key == "working" {
                        self.hist_working_card_ui(
                            ui, st, ctx, &rows, card_w, target_h, acts,
                        )
                    } else {
                        let version = version.clone().unwrap_or(Value::Null);
                        self.hist_version_card_ui(
                            ui, st, ctx, &rows, &version, card_w, target_h, acts,
                        )
                    };
                    line_rects[*idx].push((key.clone(), rect));
                    line_hots[*idx].extend(hots);
                    line_thumbs[*idx].extend(thumbs);
                }
            });
            ui.add_space(12.0);
        }
        // The face's own gestures resolve per line,
        // unconditionally — the bind session renders this
        // face unchanged (user ruling 2026-12-03): its only
        // addition here is the version cards' double-click
        // dive into their thumbnails face (hist_thumbs_ui).
        for (idx, (ctx, versions)) in lines.iter().enumerate() {
            self.hist_drag_resolve(
                ui,
                st,
                ctx,
                &rows,
                versions,
                &line_rects[idx],
                &line_hots[idx],
                &line_thumbs[idx],
                &flat_nums,
                acts,
            );
            self.hist_seam_resolve(ui, st, ctx, versions, &line_rects[idx]);
            // File this frame's card rects under this line
            // for the next frame's whole-card right-click
            // layer and the cross-line drag bookkeeping.
            if let Some(entry) = st
                .hist_card_rects
                .iter_mut()
                .find(|(rid, _)| rid == &ctx.row.rendition_id)
            {
                entry.1 = line_rects[idx].clone();
            } else {
                st.hist_card_rects
                    .push((ctx.row.rendition_id.clone(), line_rects[idx].clone()));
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
    /// with. Since the fold-consistency ruling of the same
    /// day (17:01), the components also take the
    /// block-level counterpart edges: published versions of
    /// THIS block carrying the same number in different
    /// languages are counterparts by the binding
    /// same-number rule, so a line the dual-route absorb
    /// landed without page binding rows folds with its
    /// same-number siblings exactly as if its pages were
    /// bound. And since the block-pair display line (user
    /// ruling 2026-12-03), the components take the wider
    /// block-level edge as well: ANY two published versions
    /// of this block in different languages are
    /// counterparts, number or no number — the absorb
    /// keeps the SOURCE block's number, which usually
    /// differs from this block's, so the same-number layer
    /// alone left its line unfolded. Returns the version
    /// ids to hide.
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
        // Block-level counterpart edges (user ruling
        // 2026-12-03 17:01): published versions of this
        // block with the same number in different languages
        // are counterparts — the same same-number-first
        // pairing block_positional_counterpart resolves by
        // (the number IS the pairing key here, so no second
        // selection rule is needed). Only published,
        // parseably numbered versions take part: drafts
        // carry no number since the 2026-12-03 ruling and
        // never fold on this layer, and an unparseable
        // number string proves nothing (no 0.0.0 fallback —
        // a real 0.0.0 parses and still counts). Versions
        // of one number in the SAME language get no edge:
        // they are one line's parallel renditions, not
        // counterparts.
        let mut by_number: std::collections::HashMap<
            qimu_core::semver::SemVer,
            Vec<(String, String)>,
        > = std::collections::HashMap::new();
        for row in rows {
            for v in &row.versions {
                if s(v, "status") != "normal" {
                    continue;
                }
                let Ok(num) =
                    qimu_core::semver::SemVer::parse(&s(v, "semver"))
                else {
                    continue;
                };
                let code = lang_code_of(&hist_version_lang(v, &row.lang));
                by_number
                    .entry(num)
                    .or_default()
                    .push((s(v, "id"), code));
            }
        }
        for group in by_number.values() {
            for (i, (id_a, code_a)) in group.iter().enumerate() {
                for (id_b, code_b) in &group[i + 1..] {
                    if code_a == code_b {
                        continue;
                    }
                    joined.insert(id_a.clone());
                    joined.insert(id_b.clone());
                    let (ra, rb) =
                        (uf_find(&mut parent, id_a), uf_find(&mut parent, id_b));
                    if ra != rb {
                        parent.insert(ra, rb);
                    }
                }
            }
        }
        // Block-level language-line edges (block-pair
        // display line, user ruling 2026-12-03): the
        // same-number layer above pairs only versions
        // that share a number, but under the
        // block-counterpart model any two published
        // lines of one block are counterparts — a line
        // the dual-route absorb landed carries the
        // source block's number, usually not this
        // block's, so it folded with nothing. Published
        // versions of this block in different languages
        // therefore join one component here, number or
        // no number; the keeper rule below (the
        // highest-priority language of the component
        // stays) is unchanged. Only published versions
        // take part: drafts carry no number since the
        // 2026-12-03 ruling and are no line's published
        // head, so they never fold on this layer. A
        // version whose language cannot be read defaults
        // to Chinese — the core's `binding_lang_of`
        // caliber — so an unstamped Chinese line never
        // folds against itself.
        let mut published: Vec<(String, String)> = Vec::new();
        for row in rows {
            for v in &row.versions {
                if s(v, "status") != "normal" {
                    continue;
                }
                let mut code = lang_code_of(&hist_version_lang(v, &row.lang));
                if code.is_empty() {
                    code = "zh".to_string();
                }
                published.push((s(v, "id"), code));
            }
        }
        for (i, (id_a, code_a)) in published.iter().enumerate() {
            for (id_b, code_b) in &published[i + 1..] {
                if code_a == code_b {
                    continue;
                }
                joined.insert(id_a.clone());
                joined.insert(id_b.clone());
                let (ra, rb) =
                    (uf_find(&mut parent, id_a), uf_find(&mut parent, id_b));
                if ra != rb {
                    parent.insert(ra, rb);
                }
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


    /// One rendition line's rendering context (the old
    /// per-line render's construction, verbatim): the line's
    /// in-use version and published head, the per-version
    /// bound languages in the card chips' own order, the
    /// edit-lock badges' raw material.
    fn hist_line_ctx(&mut self, st: &UnitState, row: &RendRow) -> HistCtx {
        let head_normal = row
            .versions
            .iter()
            .find(|v| s(v, "status") == "normal")
            .cloned();
        // The line's in-use version — the three-key
        // derivation (user ruling 2026-12-03), the same
        // row_using_version every display face reads: a
        // foreign-language use marker no longer crowns its
        // version here either, and a higher foreign number
        // no longer outranks the top language's head. (The
        // published head above stays its own concept: the
        // chip-state and added-pages reads compare against
        // the semver head, not the in-use version.)
        let priority_order = self.lang_priority_codes();
        let using_id = row_using_version(row, &priority_order).map(|v| s(&v, "id"));
        // Languages per version (user ruling 2026-12-02
        // 22:27, own-language half restored 2026-12-03):
        // the version's OWN language plus every language
        // with a page of this version bound in it
        // (bound_langs_of), the WHOLE set sorted by the
        // global language priority list — the own chip
        // takes its priority seat like any other (label
        // cap ruling 2026-12-03 10:53, see the render loop
        // in hist_version_card_ui). The batch45 narrowing
        // to bindings alone had dropped the own chip the
        // page cards and the #30 cards kept. Since the
        // block-counterpart ruling (2026-12-03 16:45) the
        // set is own ∪ bound ∪ the block's sibling
        // language lines: bound_langs_of's version face
        // names the languages of the block's other
        // versions too, because a sibling line IS this
        // version's counterpart line — batch44's retired
        // all-lines display named lines with no relation
        // to the version, which is not what a sibling
        // line is under the block model.
        // (version id, own language code, bound languages in
        // binding-creation order) per numbered version, plus
        // the cross-unit pairs per version — the raw sets,
        // before the own-language head is laid on below.
        // Both reads attribute rows by PAGE ENTITY
        // (bound_langs_of's version face): a version wears
        // every row whose bound page entity sits in its own
        // page list, whichever version the row was filed
        // under — the seed card, the draft the binding was
        // made on and every successor holding the same
        // pages wear the same labels (verlabel round 2;
        // the round-1 draft-merge into one representative
        // card is retired by this read).
        let lang_sets: Vec<(String, String, Vec<String>)> = row
            .versions
            .iter()
            .map(|v| {
                let vid = s(v, "id");
                // The card's own-language chip reads the
                // VERSION's own language (language-per-
                // version model), not the rendition row's
                // birth language.
                let own_code = lang_code_of(&hist_version_lang(v, &row.lang));
                let langs =
                    bound_langs_of(&st.bindings, &st.detail, &self.units, &vid, None);
                (vid, own_code, langs)
            })
            .collect();
        let cross_langs: Vec<(String, Vec<String>)> = row
            .versions
            .iter()
            .map(|v| {
                let vid = s(v, "id");
                let codes = cross_bound_lang_codes(
                    &st.bindings,
                    &st.detail,
                    &self.units,
                    &st.unit_id,
                    &vid,
                );
                (vid, codes)
            })
            .collect();
        let bound_langs: Vec<(String, Vec<String>)> = lang_sets
            .into_iter()
            .map(|(vid, own_code, mut langs)| {
                if !own_code.is_empty()
                    && !langs.iter().any(|l| lang_code_of(l) == own_code)
                {
                    langs.push(own_code);
                }
                sort_langs_by_priority(&mut langs, &priority_order);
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
            cross_langs,
            mounts: st
                .detail
                .get("lang_mounts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            review_marks: st
                .detail
                .get("review_marks")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(vid, mark)| (vid.clone(), s(mark, "source")))
                        .collect()
                })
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
            row: row.clone(),
        };
        ctx
    }

    /// The whole-card right-click layer of one line (the
    /// old per-line render's, verbatim): the cards are not
    /// widgets — their selection and drags resolve from raw
    /// pointer state in hist_drag_resolve — so the menu
    /// rides an interact layer over each card's
    /// PREVIOUS-frame rect (the hist_card_h measured-height
    /// precedent). The layer therefore sits UNDER the card's
    /// own widgets: buttons and thumbnails keep their
    /// clicks, and the layer only hears the card's
    /// background — head, caption and padding (the
    /// thumbnails carry the same menu in the same
    /// whole-version form, see hist_thumbs_ui). The pick is
    /// the card's own version: language lives on the
    /// version, so a card marks itself — the #31 full-set
    /// relabel, one version at a time. The stored rects
    /// carry their rendition id, one entry per line, and
    /// each line's layer reads only its own entry.
    fn hist_mark_layer(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        rows: &[RendRow],
        versions: &[Value],
        acts: &mut Vec<DetailAct>,
    ) {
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
                        // head's buttons stood taller than
                        // the chips beside them and set the row
                        // height. Pin this row's floor to
                        // VH_TAG_H — height only: text, colours,
                        // radius and widths are untouched.
                        // (VH_TAG_H itself is the #30 chip
                        // height since 2026-12-03, so the pin
                        // follows the chips down.)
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
                        if let Some((_, source)) = ctx
                            .review_marks
                            .iter()
                            .find(|(id, _)| id == &s(&src, "id"))
                        {
                            // Review mark (user ruling
                            // 2026-12-04): the working draft
                            // wears the same reminder chip
                            // as the numbered cards.
                            let label = if source.as_str() == "machine" {
                                tr("机翻")
                            } else {
                                tr("需复核")
                            };
                            vh_badge(ui, label, palette_color(CHIP_VIOLET_FG), CHIP_VIOLET_BG);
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
        // outer ring is painted. Drafts wear the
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
                // Drafts carry no number (user ruling
                // 2026-12-03): the head's big chip takes the
                // working card's own form — 未定号 — instead
                // of a "v" over an empty number; the 草稿
                // badge and the amber dashed frame below
                // stay as they were.
                let semver_label = if is_draft {
                    tr("未定号").to_string()
                } else {
                    format!("v{}", s(version, "semver"))
                };
                let bigver_w = {
                    let g = ui.painter().layout_no_wrap(
                        semver_label.clone(),
                        egui::FontId::new(11.0, egui::FontFamily::Monospace),
                        palette_color(TEXT_MAIN),
                    );
                    g.size().x + 14.0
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
                        if let Some((_, source)) =
                            ctx.review_marks.iter().find(|(id, _)| id == &vid)
                        {
                            // Review mark (user ruling
                            // 2026-12-04): a pure reminder
                            // chip — a machine-born version
                            // reads 「机翻」, a human-marked
                            // one 「需复核」, both on the
                            // violet pair so the reminder
                            // never reads as a state.
                            let label = if source.as_str() == "machine" {
                                tr("机翻")
                            } else {
                                tr("需复核")
                            };
                            v.push((label, palette_color(CHIP_VIOLET_FG), CHIP_VIOLET_BG));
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
                    // Label cap (user ruling 2026-12-03
                    // 10:53): the row shows at most four
                    // chips. Five or more languages render
                    // the first three (priority order) plus
                    // a "…" chip whose tooltip lists the
                    // folded languages' full names; exactly
                    // four shows all four, no ellipsis.
                    let (shown_langs, folded_langs): (&[String], &[String]) =
                        if card_langs.len() > 4 {
                            (&card_langs[..3], &card_langs[3..])
                        } else {
                            (card_langs, &[])
                        };
                    // Chip text wears the language's name
                    // from the global list (user ruling
                    // 2026-12-03), not its code: resolved
                    // here, outside the paint closures, off
                    // the same (code, name) pairs every
                    // language surface reads. The codes
                    // themselves keep driving the set, the
                    // order and the states — only the
                    // painted text changes.
                    let shown_names: Vec<String> = shown_langs
                        .iter()
                        .map(|l| self.lang_list_name(l))
                        .collect();
                    let chip_count =
                        shown_langs.len() + usize::from(!folded_langs.is_empty());
                    let show_langs = !is_draft && !card_langs.is_empty();
                    let badges_w = badges.len() as f32 * 56.0;
                    let langs_w = if show_langs {
                        chip_count as f32 * 36.0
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
                            for (li, lang) in shown_langs.iter().enumerate() {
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
                                    // Mount states in the #30
                                    // chip pairs (tag-style
                                    // alignment 2026-12-03): the
                                    // hues are the states' own
                                    // (blue / orange / neutral),
                                    // worn as chip()'s
                                    // fg-over-soft-bg pairs.
                                    match state {
                                        "synced" => (
                                            palette_color(CHIP_BLUE_BG),
                                            palette_color(ACCENT_DEEP),
                                        ),
                                        "stale" => (
                                            palette_color(CHIP_ORANGE_BG),
                                            palette_color(CHIP_ORANGE_FG),
                                        ),
                                        // Bound across blocks:
                                        // a real binding, but
                                        // the partner lives in
                                        // another block — the
                                        // neutral ink of the
                                        // own chip, not the
                                        // faint missing grey.
                                        "linked" => (
                                            palette_color(PRESSED_BG),
                                            palette_color(TEXT_MAIN),
                                        ),
                                        _ => (
                                            palette_color(CHIP_GRAY_BG),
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
                                        "linked" => craft_i18n::fmt(
                                            tr("{lang} · 已跨块绑定"),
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
                                // the tooltip needs the allocation
                                // Response, which chip()/chip_h
                                // do not return, so the paint
                                // replicates chip()'s construction
                                // exactly (tag-style alignment
                                // 2026-12-03): VH_TAG_H tall like
                                // the bigver chip and the badge,
                                // 11px text, 7px side padding,
                                // radius 4, fill only — no stroke
                                // on any state, so the stale
                                // state's old dashed outline
                                // retires with the frame change
                                // and its orange pair alone
                                // carries the state. The Button
                                // form (10px text, own
                                // padding/min-size arithmetic) sat
                                // visibly taller than the version
                                // chip and read as a different
                                // family.
                                let font =
                                    egui::FontId::new(11.0, egui::FontFamily::Proportional);
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap(shown_names[li].clone(), font, fg);
                                let chip_w = galley.size().x + 14.0;
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(chip_w, VH_TAG_H),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(rect, 4.0, fill);
                                paint_tag_text(ui.painter(), rect, galley, fg);
                                resp.on_hover_text(tip);
                            }
                            if !folded_langs.is_empty() {
                                // The "…" chip (label cap
                                // ruling 2026-12-03 10:53): a
                                // hand-painted chip in the same
                                // head tag family, wearing the
                                // #30 neutral chip pair (gray
                                // fill, weak ink — tag-style
                                // alignment 2026-12-03); its
                                // tooltip lists the folded
                                // languages' full names — the
                                // version's own language
                                // included when it folded.
                                let tip = folded_langs
                                    .iter()
                                    .map(|l| lang_display_name(l))
                                    .collect::<Vec<_>>()
                                    .join("、");
                                let font = egui::FontId::new(
                                    11.0,
                                    egui::FontFamily::Proportional,
                                );
                                let fg = palette_color(CHIP_GRAY_FG);
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap("…".to_string(), font, fg);
                                let chip_w = galley.size().x + 14.0;
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(chip_w, VH_TAG_H),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    rect,
                                    4.0,
                                    palette_color(CHIP_GRAY_BG),
                                );
                                paint_tag_text(ui.painter(), rect, galley, fg);
                                resp.on_hover_text(tip);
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
                                // The dialog's numbering
                                // base: the line's published
                                // head, else 0.0.0 — the
                                // draft's own row carries no
                                // number to fall back to
                                // (drafts are unnumbered
                                // since 2026-12-03), and
                                // core's publish base chain
                                // starts at 0.0.0 on a line
                                // with no numbered row.
                                let base_semver = ctx
                                    .head_normal
                                    .as_ref()
                                    .map(|v| s(v, "semver"))
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or_else(|| "0.0.0".to_string());
                                acts.push(DetailAct::OpenDraftPublish(DraftPublishState {
                                    unit_id: st.unit_id.clone(),
                                    kind: DraftPublishKind::Draft {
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

    /// The .vh-bigver chip: --panel3 fill, radius 4, 11px;
    /// the in-use version's chip is accent-filled.
    /// Its height (VH_TAG_H) is the card head's reference:
    /// the status badge and the language chips match it
    /// exactly (user ruling 2026-11-30), and the label is
    /// ink-centred by paint_tag_text — box centring left the
    /// digits visibly off-centre in the Monospace face.
    /// Also the #101 thumb wall's per-card version tag
    /// (unit_thumbs_ui): the same chip under the same
    /// in-use accent rule, so a version number reads the
    /// same on both surfaces of the page. Geometry follows
    /// the #30 chip() spec since the 2026-12-03 tag-style
    /// alignment (11px text, 7px side padding, radius 4);
    /// the Monospace face stays — tabular figures are its
    /// reason (see below), only the size follows.
    pub(super) fn bigver_chip(&self, ui: &mut egui::Ui, text: &str, accent_fill: bool) {
        // The prototype's bigver uses a monospace numeric stack
        // with tabular figures （差 35): the client's closest
        // face is egui's Monospace family.
        let font = egui::FontId::new(11.0, egui::FontFamily::Monospace);
        let fg = if accent_fill {
            egui::Color32::WHITE
        } else {
            palette_color(TEXT_MAIN)
        };
        let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(galley.size().x + 14.0, VH_TAG_H),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(
            rect,
            4.0,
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
                    if resp.clicked() && st.vh_drag.is_none() {
                        st.selected_working_card = working_card;
                        st.selected_version = select_version_id.clone();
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
                    if resp.double_clicked() && st.vh_drag.is_none() {
                        if matches!(self.pick, Some(PickState::Bind { .. })) {
                            // The bind session's second hop
                            // (user ruling 2026-12-03): the
                            // double-click lands on THIS
                            // version card — the card is
                            // selected through the frame's own
                            // selection fields (the click's
                            // writes above, restated for the
                            // card this thumb belongs to) —
                            // and the block's thumbnails face
                            // opens on the card's version,
                            // where the page-level picks
                            // happen. The bar and the session
                            // ride along: the face renders
                            // under ct_main_body's Unit branch,
                            // which draws the bar over it.
                            // The hop is multi-page only (user
                            // ruling 2026-12-03): a one-page
                            // version has nothing to drill
                            // into — its page is picked on the
                            // thumbnails face reached through
                            // the bottom bar's view button —
                            // and the session never opens the
                            // #105 light from here (the card
                            // press resolver's own manual
                            // double-click carries the same
                            // guard, so the two consumers of
                            // one double-click cannot split:
                            // the light no longer lands on
                            // top of the face this hop opens).
                            if page_count > 1 {
                                st.selected_working_card = working_card;
                                st.selected_version = select_version_id.clone();
                                st.selected_rendition =
                                    Some(s(version, "rendition_id"));
                                st.deck_view = UnitDeckView::Thumbnails;
                            }
                        } else {
                            let v = version.clone();
                            self.open_light(st, &v, p);
                        }
                    }
                    if let Some(card_mark) = card_mark {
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
                    if let Some(mark) = mark {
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
        flat: &[HistFlatNum],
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
        // keeps the standing forms (renumber reposition
        // for a numbered card, user ruling 2026-12-03
        // 11:00; 定号插入 for the working card — and a
        // numbered card's edge over the working card has
        // never been a landing and stays none).
        let drop_is_card = |same_line: bool, trect: &egui::Rect| -> bool {
            if !same_line {
                return true;
            }
            (pos.x - trect.center().x).abs() <= trect.width() * 0.25
        };
        // Drag visuals: a seam at the target card's edge for a
        // renumber reposition; a highlight over the target card for a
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
                } else if tkey != "working" && !drag_is_draft(&drag_key, versions) {
                    // No seam for a draft drag: a draft has
                    // no number to reposition (drafts are
                    // unnumbered since 2026-12-03 and their
                    // wall order is by creation) — the seam
                    // visual stays dark, matching the
                    // settlement below, which lands nothing.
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
                        // A draft's ghost chip takes the
                        // unnumbered form too (drafts carry
                        // no number since 2026-12-03).
                        if status == "draft" {
                            tr("未定号").to_string()
                        } else {
                            format!(
                                "v{}",
                                version.as_ref().map(|v| s(v, "semver")).unwrap_or_default()
                            )
                        },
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
                let chip_font = egui::FontId::new(11.0, egui::FontFamily::Monospace);
                let chip_galley = inner.layout_no_wrap(chip_text, chip_font, chip_fg);
                let chip_rect = egui::Rect::from_min_size(
                    origin,
                    egui::vec2(chip_galley.size().x + 14.0, VH_TAG_H),
                );
                inner.rect_filled(chip_rect, 4.0, alpha(chip_fill));
                paint_tag_text(&inner, chip_rect, chip_galley, chip_fg);
                if let Some((text, fg, bg)) = badge {
                    let font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                    let galley = inner.layout_no_wrap(text.to_string(), font, fg);
                    let badge_rect = egui::Rect::from_min_size(
                        egui::pos2(chip_rect.right() + 6.0, origin.y),
                        egui::vec2(galley.size().x + 14.0, VH_TAG_H),
                    );
                    inner.rect_filled(badge_rect, 4.0, alpha(palette_color(bg)));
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
                    } else if tkey != "working" && !drag_is_draft(&drag_key, versions) {
                        // (A draft card's edge drop lands
                        // nothing: drafts are unnumbered
                        // since 2026-12-03 — no number to
                        // give, and the draft group's order
                        // is by creation. Its CENTRE drop
                        // above still merges / binds, with
                        // formalize-on-involvement.)
                        // Seam reposition (user ruling
                        // 2026-12-03 11:00, superseding the
                        // same morning's 甲 ruling): a
                        // numbered card dropped on a same-line
                        // card's EDGE band — the seam seat —
                        // is not reordered by fiat; it takes
                        // a NEW version number that lands it
                        // at this slot of the flat wall (see
                        // hist_renumber_pick for the number
                        // rules). The slot is the target's
                        // place in the displayed flat
                        // sequence: the edge's left half seats
                        // before the target, the right half
                        // after it. The renumber runs through
                        // the standing governance channel
                        // (DetailAct::RenumberVersion, the
                        // manual renumber's own act), so its
                        // ledger record and messages are the
                        // manual one's. No legal number for
                        // the slot = an honest refusal toast,
                        // and the card stays where it was.
                        let after = pos.x >= trect.center().x;
                        let cur = flat.iter().position(|e| e.id == drag_key);
                        let tpos = flat.iter().position(|e| e.id == tkey);
                        if let (Some(cur), Some(tpos)) = (cur, tpos) {
                            // The target's index in the
                            // sequence without the dragged
                            // card, then the seat beside it.
                            let tpos_rest = tpos - usize::from(cur < tpos);
                            let slot = tpos_rest + usize::from(after);
                            if slot != cur {
                                // The numbers taken inside the
                                // dragged card's own rendition
                                // (its full row set, hidden
                                // cards included): core's
                                // renumber frees a number per
                                // rendition only.
                                let line_numbers: std::collections::HashSet<
                                    qimu_core::semver::SemVer,
                                > = rows
                                    .iter()
                                    .find(|r| r.rendition_id == drag_rid)
                                    .map(|r| {
                                        r.versions
                                            .iter()
                                            .filter(|v| s(v, "id") != drag_key)
                                            .filter_map(|v| {
                                                qimu_core::semver::SemVer::parse(
                                                    &s(v, "semver"),
                                                )
                                                .ok()
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                match hist_renumber_pick(
                                    flat,
                                    &drag_key,
                                    slot,
                                    &line_numbers,
                                ) {
                                    Some(to) => {
                                        let from = versions
                                            .iter()
                                            .find(|v| s(v, "id") == drag_key)
                                            .map(|v| s(v, "semver"))
                                            .unwrap_or_default();
                                        acts.push(DetailAct::RenumberVersion {
                                            version_id: drag_key.clone(),
                                            from,
                                            to: to.to_string(),
                                        });
                                    }
                                    None => {
                                        self.say(tr(
                                            "这个位置没有可用的版本号，版本卡未移动",
                                        ));
                                    }
                                }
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
                            st.visual_sel = Some(if key == "working" {
                                UnitVisualSel::WorkingCard
                            } else {
                                UnitVisualSel::VersionCard(key.clone())
                            });
                            // Double-click: outside a bind
                            // session it opens the #105 light
                            // at page 0 with the card's own
                            // version; inside one it is the
                            // session's second hop (see the
                            // guard in the arm below).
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
                                    if matches!(
                                        self.pick,
                                        Some(PickState::Bind { .. })
                                    ) {
                                        // The bind session owns
                                        // the card double-click
                                        // (user ruling 2026-12-03):
                                        // this resolver's manual
                                        // double-click is the
                                        // second consumer of the
                                        // same gesture the
                                        // thumbnails strip's arm
                                        // reads, and unguarded it
                                        // opened the #105 light
                                        // over the thumbnails
                                        // face the hop had just
                                        // switched to — the light
                                        // had to be closed before
                                        // the face showed. Inside
                                        // the session the gesture
                                        // is the second hop
                                        // itself, multi-page only
                                        // (a one-page version's
                                        // page is picked on the
                                        // thumbnails face reached
                                        // through the bottom
                                        // bar's view button). The
                                        // click resolution above
                                        // already wrote this
                                        // card's selection; only
                                        // the rendition landing
                                        // and the face switch
                                        // remain to write.
                                        if i(&v, "page_count") > 1 {
                                            st.selected_rendition = Some(
                                                ctx.row.rendition_id.clone(),
                                            );
                                            st.deck_view =
                                                UnitDeckView::Thumbnails;
                                        }
                                    } else {
                                        self.open_light(st, &v, 0);
                                    }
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

/// The #101 card head's tag height: the .vh-bigver chip's
/// height is the reference — the status badge and the
/// language chips are exactly this tall, so the head's tags
/// read as one family (user ruling 2026-11-30, widened to
/// every card on the page 2026-12-01). The family's
/// geometry is the #30 wall card's chip() construction
/// (user ruling 2026-12-03: #31 card tags take the #30
/// cards' tag style) — 20px tall, 11px text, 7px side
/// padding, radius 4, no stroke; this constant carries the
/// height so the head rows' Button floors and the drag
/// ghost follow the chips.
pub(super) const VH_TAG_H: f32 = 20.0;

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
/// 2026-11-26): the prototype's `.vh-card-head .badge`.
/// It once wore a local 24px/radius-6/12px form beside the
/// generic `chip`'s plain `.badge` form; since the
/// 2026-12-03 tag-style alignment (#31 card tags take the
/// #30 cards' tag style) the head badge IS the generic
/// chip — same helper, same geometry, callers keep their
/// (fg, bg) pairs.
fn vh_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    chip(ui, text, fg, bg);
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

    // Wall order under the unnumbered-draft model (user
    // ruling 2026-12-03): drafts stand ahead of every
    // numbered card, newest first among themselves; the
    // published cards follow by number, newest first —
    // the chain hist_flat_cmp shares with the wall sort.
    #[test]
    fn wall_order_puts_drafts_first_then_published_by_number() {
        let entry = |id: &str, semver: &str, created_ms: i64, draft: bool| HistFlatNum {
            id: id.to_string(),
            semver: qimu_core::semver::SemVer::parse(semver)
                .unwrap_or(qimu_core::semver::SemVer::new(0, 0, 0)),
            lang_idx: 0,
            created_ms,
            draft,
        };
        let mut wall = vec![
            entry("pub-low", "1.0.0", 500, false),
            entry("draft-old", "", 100, true),
            entry("pub-high", "2.0.0", 400, false),
            entry("draft-new", "", 300, true),
            entry("pub-mid", "1.5.0", 200, false),
        ];
        wall.sort_by(hist_flat_cmp);
        let order: Vec<&str> = wall.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            order,
            vec!["draft-new", "draft-old", "pub-high", "pub-mid", "pub-low"]
        );
    }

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
