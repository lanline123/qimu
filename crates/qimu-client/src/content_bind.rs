use super::*;

// ----------------------------------------------------------------
// #101 模块详情 — 页面绑定簇. Split from content_detail.rs
// (structure audit §4): the bind panel and candidates, the
// binding request / apply / restore / delete operations, the
// missing marks, and the bind language helpers.
// ----------------------------------------------------------------

#[derive(Clone)]
pub(super) struct PageBindingRequest {
    pub unit_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub to_slot: i64,
}

/// A cross-unit bind request (#105 drawer, phase 2 plan A):
/// like PageBindingRequest, but the target version belongs to
/// another unit and the target page is named by entity id
/// (`to_page_id`, the core's verification key). `to_lang` /
/// `to_unit_name` ride along for the completion message and
/// the bound-card source line — display data the same-unit
/// path resolves from the frame detail, which a foreign
/// target has no frame for.
#[derive(Clone)]
pub(super) struct CrossBindingRequest {
    pub unit_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub to_slot: i64,
    pub to_page_id: String,
    pub to_lang: String,
    pub to_unit_name: String,
}

/// Which unit owns a version, per the library list the client
/// already holds (`App::units`, unit_json rows): returns
/// (unit id, unit name, the version's own language, the
/// rendition row). The language is the version's own (language
/// lives on the version, user ruling 2026-12-03), the
/// rendition's birth language standing in while the version's
/// stamp is empty. The row rides along because cross-target
/// resolution needs the rendition's current shown version for
/// relocation. The search covers each rendition's versions,
/// its working draft and its `latest` payload, so it works
/// for both list shapes (the local face fills versions; the
/// REST list fills only latest/working).
pub(super) fn version_owner(
    units: &[Value],
    version_id: &str,
) -> Option<(String, String, String, Value)> {
    if version_id.is_empty() {
        return None;
    }
    for row in units {
        let unit = row.get("unit")?;
        let unit_id = s(unit, "id");
        let unit_name = s(unit, "name");
        let renditions = row
            .get("renditions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for rrow in renditions {
            let birth_lang = s(&rrow["rendition"], "lang");
            let mut candidates: Vec<&Value> = Vec::new();
            if let Some(versions) = rrow.get("versions").and_then(Value::as_array) {
                candidates.extend(versions.iter());
            }
            if let Some(working) = rrow.get("working") {
                if working.is_object() {
                    candidates.push(working);
                }
            }
            if let Some(latest) = rrow.get("latest") {
                if latest.is_object() {
                    candidates.push(latest);
                }
            }
            if let Some(hit) = candidates.iter().find(|v| s(v, "id") == version_id) {
                let own = s(hit, "lang");
                let lang = if own.is_empty() { birth_lang } else { own };
                return Some((unit_id, unit_name, lang, rrow));
            }
        }
    }
    None
}

/// A version's own language in raw stored form, read off a
/// detail payload row: the version's stamped `lang` (language
/// lives on the version, user ruling 2026-12-03), the row's
/// birth language standing in while the stamp is empty (the
/// fallback chain of the per-version model). Callers that
/// compare languages normalize with `lang_code_of`.
fn version_lang_raw(row: &RendRow, version: &Value) -> String {
    let own = s(version, "lang");
    if own.is_empty() {
        row.lang.clone()
    } else {
        own
    }
}

/// `version_lang_raw` as a language code; empty when neither
/// the version nor its row carries a language.
fn version_lang_code(row: &RendRow, version: &Value) -> String {
    lang_code_of(&version_lang_raw(row, version))
}

/// Whether a binding row is a cross-unit row for the #105
/// sidebar: a real page binding (never a missing mark) whose
/// target version is owned by a unit OTHER than the anchor's.
/// Rows whose target owner cannot be found in the library
/// list are NOT classified cross — they keep the baseline
/// disposition (not rendered by the light), never the cross
/// section's clear-row action.
pub(super) fn is_cross_binding(units: &[Value], anchor_unit_id: &str, binding: &Value) -> bool {
    if s(binding, "kind") == "missing" {
        return false;
    }
    match version_owner(units, &s(binding, "to_version_id")) {
        Some((owner, _, _, _)) => owner != anchor_unit_id,
        None => false,
    }
}

/// The read-side fate of one cross-unit binding row (plan A
/// §3.5): the snapshot (to_version_id, to_slot) still names
/// the bound page entity, or the entity was re-located by id
/// in the target rendition's current shown version, or it is
/// gone (page deleted / unit deleted) and the row should
/// render grey with a clear-row action — never auto-deleted.
#[derive(Clone)]
pub(super) enum CrossTarget {
    Live {
        version: Value,
        slot: usize,
        unit_id: String,
        unit_name: String,
        lang: String,
    },
    Gone {
        unit_name: String,
        lang: String,
    },
}

/// The bind panel's open state (prototype `bindPanel{key, pi,
/// lang}`): which page of the shown version it serves, and which
/// target language its candidate list currently shows. Lives on
/// the frame's state so a detail reload (every bind action
/// reloads) keeps the panel where the user left it.
#[derive(Clone)]
pub(super) struct BindPanelState {
    pub page: usize,
    pub lang: String,
}

/// The bind panel / #105 target set: ONE target per OTHER
/// language the block holds (per-version language model, user
/// ruling 2026-12-03) — the block's numbered versions grouped
/// by their own language, the source version's own language
/// group excluded, each group represented by one version: the
/// row's use-marked version when it belongs to the group, else
/// the group's first published (normal) version in payload
/// order, else its first standing version (a draft — the
/// pre-model `latest_version` fallback's spirit). The target's
/// `lang` is the representative version's own language and its
/// `rendition_id` the row that version sits in, so a group may
/// span several rendition rows and one row may feed several
/// groups. The sort keeps the standing quirk (en first, then
/// by language string).
pub(super) fn binding_targets(detail: &Value, from_version_id: &str) -> Vec<UnitVersion> {
    let rows = rendition_rows(detail);
    let src_code = rows.iter().find_map(|row| {
        row.working
            .iter()
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == from_version_id)
            .map(|v| version_lang_code(row, v))
    });
    // Language groups in first-appearance order; members keep
    // (row index, version) in payload order.
    let mut groups: Vec<(String, Vec<(usize, Value)>)> = Vec::new();
    for (ri, row) in rows.iter().enumerate() {
        for v in &row.versions {
            let mut code = version_lang_code(row, v);
            if code.is_empty() {
                // An unset language is Chinese by the standing
                // default (detail_version_lang's rule).
                code = "zh".to_string();
            }
            match groups.iter_mut().find(|(c, _)| *c == code) {
                Some((_, members)) => members.push((ri, v.clone())),
                None => groups.push((code, vec![(ri, v.clone())])),
            }
        }
    }
    let mut targets: Vec<UnitVersion> = Vec::new();
    for (code, members) in &groups {
        if src_code.as_deref() == Some(code.as_str()) {
            continue;
        }
        let rep = members
            .iter()
            .find(|(ri, v)| {
                // The marked representative must be a
                // PUBLISHED version of the group — the
                // three-key derivation's marker gate (user
                // ruling 2026-12-03), the same gate
                // row_lang_group_rep applies; the fallbacks
                // below still reach drafts when the group
                // has nothing published.
                rows[*ri].use_sel.as_deref() == Some(s(v, "id").as_str())
                    && s(v, "status") == "normal"
            })
            .or_else(|| {
                members
                    .iter()
                    .find(|(_, v)| s(v, "status") == "normal")
            })
            .or_else(|| {
                members.iter().find(|(_, v)| {
                    !matches!(
                        s(v, "status").as_str(),
                        "recalled" | "rejected" | "working"
                    )
                })
            })
            .or_else(|| members.first());
        let Some((ri, version)) = rep else {
            continue;
        };
        let row = &rows[*ri];
        targets.push(UnitVersion {
            rendition_id: row.rendition_id.clone(),
            form: row.form.clone(),
            lang: version_lang_raw(row, version),
            version: version.clone(),
        });
    }
    targets.sort_by_key(|target| (target.lang != "en", target.lang.clone()));
    targets
}


pub(super) fn exact_binding(bindings: &[Value], request: &PageBindingRequest) -> Option<Value> {
    bindings
        .iter()
        .find(|binding| {
            s(binding, "from_version_id") == request.from_version_id
                && i(binding, "from_slot") == request.from_slot
                && s(binding, "to_version_id") == request.to_version_id
                && i(binding, "to_slot") == request.to_slot
                && s(binding, "kind") != "missing"
        })
        .cloned()
}

/// A binding row's effective language group in #105 (user
/// ruling 2026-12-02): the row's own attribution
/// (`lang`) when set — grouping reads the attribution,
/// never the bound page's mark — and `fallback` (the bound
/// page's own language, resolved by the caller) while the
/// attribution is unset (rows written before the field
/// existed). Re-binding rewrites the attribution alone; no
/// page mark ever moves with it.
pub(super) fn binding_group_lang(binding: &Value, fallback: &str) -> String {
    let own = s(binding, "lang");
    if own.is_empty() {
        fallback.to_string()
    } else {
        own
    }
}

pub(super) fn occupied_binding(bindings: &[Value], request: &PageBindingRequest) -> Option<Value> {
    bindings
        .iter()
        .find(|binding| {
            s(binding, "from_version_id") != request.from_version_id
                && s(binding, "to_version_id") == request.to_version_id
                && i(binding, "to_slot") == request.to_slot
                && s(binding, "kind") != "missing"
        })
        .cloned()
}

/// One page's bind state for one target language, read off the
/// frame's binding rows (prototype bindsOf[pi][lang]): a real
/// page binding, a missing-translation mark (kind = "missing",
/// to_slot = -1 — see Store::add_page_binding), or nothing.
pub(super) enum PageBindState {
    Bound(Value),
    Missing(Value),
    Unbound,
}

pub(super) fn page_bind_state(
    bindings: &[Value],
    from_version_id: &str,
    slot: usize,
    target_version_id: &str,
) -> PageBindState {
    let mut missing = None;
    for binding in bindings {
        if s(binding, "from_version_id") != from_version_id
            || i(binding, "from_slot") != slot as i64
            || s(binding, "to_version_id") != target_version_id
        {
            continue;
        }
        if s(binding, "kind") == "missing" {
            missing = Some(binding.clone());
        } else if i(binding, "to_slot") >= 0 {
            return PageBindState::Bound(binding.clone());
        }
    }
    match missing {
        Some(binding) => PageBindState::Missing(binding),
        None => PageBindState::Unbound,
    }
}

/// The language of a version, resolved frame-locally: the
/// version's own stamped language first (language lives on
/// the version, user ruling 2026-12-03; its row's birth
/// language stands in while the stamp is empty) in the frame
/// detail's rendition rows (their working / latest / numbered
/// versions — the same-unit case), then the library list the
/// client already holds (a cross-unit binding end, via
/// version_owner, which resolves the same way).
fn version_lang_of(detail: &Value, units: &[Value], version_id: &str) -> Option<String> {
    for row in rendition_rows(detail) {
        let hit = row
            .working
            .iter()
            .chain(row.latest.iter())
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == version_id);
        if let Some(version) = hit {
            let lang = version_lang_raw(&row, version);
            if !lang.is_empty() {
                return Some(lang);
            }
        }
    }
    version_owner(units, version_id)
        .map(|(_, _, lang, _)| lang)
        .filter(|l| !l.is_empty())
}

/// The page entity ids a version holds, read off the frame
/// detail — the same rendition-row walk version_lang_of
/// makes (working / latest / numbered versions). None when
/// the version is not in this frame's detail at all: the
/// entity read cannot speak for such a version and its
/// callers fall back to the version-id attribution
/// wholesale.
fn detail_version_page_ids(detail: &Value, version_id: &str) -> Option<Vec<String>> {
    for row in rendition_rows(detail) {
        let hit = row
            .working
            .iter()
            .chain(row.latest.iter())
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == version_id);
        if let Some(version) = hit {
            let ids = version
                .get("pages")
                .and_then(Value::as_array)
                .map(|pages| {
                    pages
                        .iter()
                        .map(|p| s(p, "id"))
                        .filter(|id| !id.is_empty())
                        .collect::<Vec<String>>()
                })
                .unwrap_or_default();
            return Some(ids);
        }
    }
    None
}

/// One end of a binding row against one version, for the
/// version face's page-entity attribution (verlabel round
/// 2): a row is filed under the anchor version of its
/// filing moment and never migrates when a successor
/// version is published, so version-id matching lost the
/// labels on every seed and successor card. The row
/// carries both ends' page entities; the end hits when
/// its entity sits in the version's own page list — the
/// label follows the page across publishes. The fallbacks
/// keep the pre-entity read for exactly what the entity
/// read cannot speak for: an end whose row carries no
/// page id (the bound page could not be resolved when the
/// row was written or backfilled), and a version the
/// frame detail does not carry (page_ids is None) — both
/// attribute by the filed version id, as before.
fn page_side_hit(
    b: &Value,
    page_key: &str,
    version_key: &str,
    version_id: &str,
    page_ids: &Option<Vec<String>>,
) -> bool {
    let Some(ids) = page_ids else {
        return s(b, version_key) == version_id;
    };
    let page_id = s(b, page_key);
    if page_id.is_empty() {
        s(b, version_key) == version_id
    } else {
        ids.iter().any(|id| id == &page_id)
    }
}

/// The languages bound to one version — the label set
/// of the version-set model (user ruling 2026-12-05
/// 15:56): a language shows when another version of the
/// same module carries the SAME NUMBER as this one —
/// set membership is the number, and the set is the
/// binding. The members' own languages (each version's
/// stamped language, its row's birth language standing
/// in — `version_lang_raw`) are read off the frame
/// detail's rendition rows, the version's own language
/// excluded, each named once. An unnumbered version (a
/// draft) belongs to no set and wears no labels.
/// Page-binding rows play no part: they stopped
/// defining membership when the set model landed, so
/// the `bindings` argument is accepted only to keep
/// the call sites' shape (they already hold the rows
/// for the borrowing layer) and is never read; the
/// `slot` argument is likewise vestigial — the page
/// face and the version face are the same face now,
/// because membership is per-version, not per-page.
/// Callers re-sort the set by the global language
/// priority list (sort_langs_by_priority); the core
/// digest (Store::bound_langs_by_version) applies the
/// same number rule.
pub(super) fn bound_langs_of(
    _bindings: &[Value],
    detail: &Value,
    _units: &[Value],
    version_id: &str,
    _slot: Option<i64>,
) -> Vec<String> {
    let mut own_semver = String::new();
    let mut own_lang = String::new();
    let mut members: Vec<(String, String)> = Vec::new();
    for row in rendition_rows(detail) {
        for v in row
            .working
            .iter()
            .chain(row.latest.iter())
            .chain(row.versions.iter())
        {
            let lang = version_lang_raw(&row, v);
            if s(v, "id") == version_id {
                own_semver = s(v, "semver");
                own_lang = lang.clone();
            }
            members.push((s(v, "semver"), lang));
        }
    }
    if own_semver.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for (semver, lang) in members {
        if semver == own_semver
            && !lang.is_empty()
            && lang_code_of(&lang) != lang_code_of(&own_lang)
            && !out.iter().any(|l| lang_code_of(l) == lang_code_of(&lang))
        {
            out.push(lang);
        }
    }
    out
}

/// The language CODES one version is bound to through rows
/// whose far end belongs to a DIFFERENT unit than `unit_id`
/// (cross-unit bindings, whether the row is filed under this
/// unit or under the far one — the bindings read is the
/// related one). The walk mirrors bound_langs_of exactly —
/// same row filter, same forward-attribution /
/// reverse-resolution language read — and keeps only the
/// pairs whose far version's owner (version_owner over the
/// library list) is some other unit. A far version the list
/// cannot place proves nothing and is left out: the caller
/// (the version wall's mount-state derivation) reads
/// membership as "bound, with the partner outside this
/// block", and an unprovable partner must not lift a chip
/// out of the missing state. The attribution is the same
/// page-entity read as bound_langs_of's version face
/// (verlabel round 2): the evidence must cover exactly
/// the versions the label set covers, or a cured card
/// would wear its cross-unit chip in the missing gray.
pub(super) fn cross_bound_lang_codes(
    bindings: &[Value],
    detail: &Value,
    units: &[Value],
    unit_id: &str,
    version_id: &str,
) -> Vec<String> {
    let own = version_lang_of(detail, units, version_id).unwrap_or_default();
    let page_ids = detail_version_page_ids(detail, version_id);
    let mut out: Vec<String> = Vec::new();
    for b in bindings {
        if s(b, "kind") == "missing" || i(b, "to_slot") < 0 {
            continue;
        }
        let (far, filed) = if page_side_hit(
            b,
            "from_page_id",
            "from_version_id",
            version_id,
            &page_ids,
        ) {
            (s(b, "to_version_id"), s(b, "lang"))
        } else if page_side_hit(
            b,
            "to_page_id",
            "to_version_id",
            version_id,
            &page_ids,
        ) {
            (s(b, "from_version_id"), String::new())
        } else {
            continue;
        };
        // The same verlabel round 3 stamp read as
        // bound_langs_of's version face (this walk is its
        // mirror and has no page face): a stamp frozen at
        // the anchor's own current language counts as
        // unstamped, so the evidence covers exactly the
        // versions the label set covers.
        let lang = if !filed.is_empty() && lang_code_of(&filed) != lang_code_of(&own) {
            filed
        } else {
            let Some(lang) = version_lang_of(detail, units, &far) else {
                continue;
            };
            lang
        };
        let code = lang_code_of(&lang);
        if code.is_empty() || code == lang_code_of(&own) {
            continue;
        }
        let Some((owner, _, _, _)) = version_owner(units, &far) else {
            continue;
        };
        if owner != unit_id && !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

/// Re-order a bound-language set by the global language
/// priority list (the language-priority line's ordered
/// list, read through App::lang_priority_codes): languages
/// on the list come first in list order, unlisted ones
/// keep their relative order at the back. Stable, and the
/// stored strings are untouched — only their sequence
/// changes (batch45 merge hookup of the label line's
/// ordering read point).
pub(super) fn sort_langs_by_priority(langs: &mut Vec<String>, order: &[String]) {
    langs.sort_by_key(|l| {
        let code = lang_code_of(l);
        order.iter().position(|c| c == &code).unwrap_or(usize::MAX)
    });
}

impl App {

    /// The prototype's bind language set for the thumb bar and
    /// the panel (bindLangs @2730): the content languages minus
    /// the shown rendition's own language, plus 双语 — always the
    /// full set, whether a version in that language exists or not
    /// (audit R5). The client's language list comes from the
    /// server settings (lang_options); the zh/en/ja fallback
    /// mirrors the translate picker when it has not loaded.
    pub(super) fn bind_lang_codes(&self, shown_lang: &str, targets: &[UnitVersion]) -> Vec<String> {
        let mut codes: Vec<String> = Vec::new();
        let mut push = |codes: &mut Vec<String>, code: &str| {
            if code != shown_lang && !codes.iter().any(|c| c == code) {
                codes.push(code.to_string());
            }
        };
        if self.lang_options.is_empty() {
            for code in ["zh", "en", "ja"] {
                push(&mut codes, code);
            }
        } else {
            for (code, _) in &self.lang_options {
                push(&mut codes, code);
            }
        }
        for target in targets {
            push(&mut codes, &target.lang);
        }
        push(&mut codes, "bi");
        codes
    }

    /// The language-marking list (user ruling 2026-12-01):
    /// the languages the right-click「标记语言」menus and the
    /// import button's「导入为{语言}」menu offer — the global
    /// content-language set, the same list #105's language
    /// modules are built from. It rides the client's ONE
    /// existing read of that set (`lang_options`, filled from
    /// GET /v1/settings/languages on refresh); the zh/en/ja
    /// fallback mirrors bind_lang_codes for a profile whose
    /// list has not loaded. No second store of the list is
    /// introduced: when the local face learns to answer the
    /// languages route, this list fills in locally too, with
    /// no change here.
    pub(super) fn mark_lang_options(&self) -> Vec<(String, String)> {
        if !self.lang_options.is_empty() {
            return self.lang_options.clone();
        }
        ["zh", "en", "ja"]
            .iter()
            .map(|code| (code.to_string(), lang_display_name(code)))
            .collect()
    }

    /// The display name of the language a binding addresses,
    /// resolved through the open frame's own detail (the
    /// prototype's bind copy names languages, never codes).
    fn target_lang_name(
        &self,
        unit_id: &str,
        from_version_id: &str,
        to_version_id: &str,
    ) -> String {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                if let Some(t) = binding_targets(&st.detail, from_version_id)
                    .iter()
                    .find(|t| s(&t.version, "id") == to_version_id)
                {
                    return lang_display_name(&t.lang);
                }
            }
        }
        "目标语言".to_string()
    }
}

impl App {
    // ------------------------------------------------------------
    // Bind panel (version-set model, user ruling 2026-12-05
    // 15:56): the old per-page pairing panel is retired. A
    // language binds by VERSION: the selected language's
    // representative version joins the shown version's set
    // whole (same number), and leaves by taking a fresh
    // number. The panel therefore shows one state per
    // language — in the set / not in the set / no version —
    // and one bind or unbind action for the selected
    // language. It no longer offers page candidates, page
    // occupation, move-bind confirmation, or a per-page
    // missing mark: none of those are membership semantics
    // under the set model. The panel state still carries the
    // page it was opened from, but that page no longer
    // chooses a counterpart; the whole version is the unit.
    // ------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    pub(super) fn unit_bind_panel_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        shown: &UnitVersion,
        targets: &[UnitVersion],
        lang_codes: &[String],
        acts: &mut Vec<DetailAct>,
    ) {
        let Some(panel) = st.bind_panel.clone() else {
            return;
        };
        let version_id = s(&shown.version, "id");
        let shown_semver = s(&shown.version, "semver");
        let page_count = i(&shown.version, "page_count").max(0) as usize;
        if panel.page >= page_count {
            st.bind_panel = None;
            return;
        }
        let lang = panel.lang.clone();
        let target = targets.iter().find(|t| t.lang == lang).cloned();
        let target_semver = target
            .as_ref()
            .map(|t| s(&t.version, "semver"))
            .unwrap_or_default();
        let in_set = !shown_semver.is_empty()
            && !target_semver.is_empty()
            && target_semver == shown_semver;
        ui.add_space(12.0);
        egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                let title = if shown_semver.is_empty() {
                    "当前草稿 · 绑定其他语言版本（整版入集）".to_string()
                } else {
                    format!("版本 {shown_semver} · 绑定其他语言版本（整版入集）")
                };
                ui.label(egui::RichText::new(title).size(15.0).strong());
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "绑定按版本整体入集：目标版本的全部页面就是该语言清单，页数可以不同，不再逐页配对。",
                    )
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(10.0);
                egui::Frame::NONE
                    .fill(palette_color(HOVER_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(SEPARATOR)))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.spacing_mut().button_padding = egui::vec2(12.0, 0.0);
                            for code in lang_codes {
                                let suffix = match targets.iter().find(|t| &t.lang == code) {
                                    Some(t) => {
                                        let semver = s(&t.version, "semver");
                                        if !shown_semver.is_empty()
                                            && !semver.is_empty()
                                            && semver == shown_semver
                                        {
                                            " · 已入集"
                                        } else {
                                            " · 未入集"
                                        }
                                    }
                                    None => " · 无版本",
                                };
                                let active = code == &lang;
                                let btn = egui::Button::new(
                                    egui::RichText::new(format!(
                                        "{}{}",
                                        lang_display_name(code),
                                        suffix
                                    ))
                                    .size(12.5)
                                    .strong()
                                    .color(if active {
                                        palette_color(TEXT_MAIN)
                                    } else {
                                        palette_color(TEXT_WEAK)
                                    }),
                                )
                                .fill(if active {
                                    palette_color(PRESSED_BG)
                                } else {
                                    egui::Color32::TRANSPARENT
                                })
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 26.0));
                                if ui.add(btn).clicked() && !active {
                                    if let Some(p) = &mut st.bind_panel {
                                        p.lang = code.clone();
                                    }
                                }
                            }
                        });
                    });
                ui.add_space(12.0);
                match &target {
                    Some(t) => {
                        let target_pages = i(&t.version, "page_count").max(0);
                        let target_label = if target_semver.is_empty() {
                            "草稿（未定号）".to_string()
                        } else {
                            format!("版本 {target_semver}")
                        };
                        let state = if in_set {
                            "已与当前版本同号入集"
                        } else {
                            "尚未入集"
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · 共 {} 页 · {}",
                                target_label,
                                target_pages,
                                state
                            ))
                            .size(13.5)
                            .strong(),
                        );
                        if s(&t.version, "status") == "draft"
                            || s(&t.version, "status") == "working"
                        {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(
                                    "入集时将先把该草稿转正，并直接采用当前版本的号。",
                                )
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        if shown_semver.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(
                                    "当前版本尚未定号，入集时将先转正定号。",
                                )
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(format!(
                                "尚无{}版本，暂时没有可入集的版本。",
                                lang_display_name(&lang)
                            ))
                            .size(13.5)
                            .strong(),
                        );
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if let Some(t) = &target {
                        let target_id = s(&t.version, "id");
                        if in_set {
                            if btn_default(
                                ui,
                                &format!("解绑{}版本（出集）", lang_display_name(&lang)),
                            )
                            .clicked()
                            {
                                acts.push(DetailAct::UnbindVersionSet {
                                    target_version_id: target_id,
                                });
                            }
                        } else if btn_default(
                            ui,
                            &format!("绑入{}版本（整版入集）", lang_display_name(&lang)),
                        )
                        .clicked()
                        {
                            acts.push(DetailAct::BindVersionSet {
                                target_version_id: target_id,
                                anchor_version_id: version_id.clone(),
                            });
                        }
                    }
                    if btn_default(ui, "收起").clicked() {
                        st.bind_panel = None;
                    }
                });
            });
    }
}

impl App {

    /// Prototype confirm copy (SPEC §10.5): moving a binding
    /// asks first, naming the language, the target page, the
    /// source page it is bound from, and the destination.
    pub(super) fn request_page_binding(&mut self, request: PageBindingRequest, bindings: &[Value]) {
        if exact_binding(bindings, &request).is_some() {
            self.msg = "页面已经绑定".into();
            return;
        }
        if let Some(owner) = occupied_binding(bindings, &request) {
            let lang = self.target_lang_name(
                &request.unit_id,
                &request.from_version_id,
                &request.to_version_id,
            );
            // The prototype's full confirm copy (DIFFERENCES
            // 差 41, verified against the HTML): it names the
            // language, the candidate page and its title, the
            // source page it is bound from, and the destination,
            // and says plainly this is not a silent steal. The
            // source language is the shown rendition's own (the
            // prototype hardcodes 中文 as its source).
            let (cand_title, src_lang) =
                if let ContentFrame::Unit(st) = self.content.stack.top() {
                    let cand = binding_targets(&st.detail, &request.from_version_id)
                        .iter()
                        .find(|t| s(&t.version, "id") == request.to_version_id)
                        .map(|t| page_title(&t.version, request.to_slot.max(0) as usize))
                        .unwrap_or_default();
                    let src = rendition_rows(&st.detail)
                        .iter()
                        .find(|r| {
                            r.versions.iter().any(|v| s(v, "id") == request.from_version_id)
                                || r.working
                                    .as_ref()
                                    .is_some_and(|w| s(w, "id") == request.from_version_id)
                        })
                        .map(|r| lang_display_name(&r.lang))
                        .unwrap_or_else(|| "中文".to_string());
                    (cand, src)
                } else {
                    (String::new(), "中文".to_string())
                };
            self.overlays.push(Overlay::Confirm(ConfirmState {
                title: "移动绑定？".into(),
                body: format!(
                    "{}第 {} 页「{}」已经绑在{}第 {} 页上。继续会把它从{}第 {} 页解开、改绑到{}第 {} 页——不是静默抢绑，请你确认。",
                    lang,
                    request.to_slot + 1,
                    cand_title,
                    src_lang,
                    i(&owner, "from_slot") + 1,
                    src_lang,
                    i(&owner, "from_slot") + 1,
                    src_lang,
                    request.from_slot + 1
                ),
                confirm_label: "移动绑定".into(),
                danger: false,
                action: ConfirmAction::MovePageBinding(request),
            }));
        } else {
            self.apply_page_binding(request);
        }
    }

    pub(super) fn apply_page_binding(&mut self, request: PageBindingRequest) {
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the panel's bind names the source version
        // and its target — a draft on either side formalizes
        // in place BEFORE the row lands, so the binding
        // references the formal versions (publishing keeps
        // the row's id, so the request stays valid) — through
        // the matched channel (binding same-number, user
        // ruling 2026-12-03), so the pair shares one number.
        // A failed formalization refuses the write with the
        // hook's own toast.
        let Some(from_num) = self.formalize_bind_version(
            &request.unit_id,
            &request.from_version_id,
            Some((&request.unit_id, &request.to_version_id)),
            None,
        ) else {
            return;
        };
        let ov = (!from_num.is_empty()).then_some(from_num.as_str());
        if self
            .formalize_bind_version(
                &request.unit_id,
                &request.to_version_id,
                Some((&request.unit_id, &request.from_version_id)),
                ov,
            )
            .is_none()
        {
            return;
        }
        let Ok(bindings) = self.call_work(
            "GET",
            &format!("/v1/units/{}/page-bindings", request.unit_id),
            None,
        ) else {
            return;
        };
        let bindings = bindings["bindings"].as_array().cloned().unwrap_or_default();
        let mut replaced = Vec::new();
        for binding in bindings {
            let same_source_target = s(&binding, "from_version_id") == request.from_version_id
                && i(&binding, "from_slot") == request.from_slot
                && s(&binding, "to_version_id") == request.to_version_id;
            let occupied = s(&binding, "from_version_id") != request.from_version_id
                && s(&binding, "to_version_id") == request.to_version_id
                && i(&binding, "to_slot") == request.to_slot
                && s(&binding, "kind") != "missing";
            if same_source_target || occupied {
                replaced.push(binding);
            }
        }
        let mut removed = Vec::new();
        for binding in &replaced {
            let id = s(binding, "id");
            if let Err(error) = self.call_work(
                "POST",
                &format!("/v1/units/{}/page-bindings/{id}/delete", request.unit_id),
                None,
            ) {
                for binding in &removed {
                    self.restore_page_binding(&request.unit_id, binding);
                }
                self.msg = format!("移动绑定失败：{error}");
                return;
            }
            removed.push(binding.clone());
        }
        let result = self.call_work(
            "POST",
            &format!("/v1/units/{}/page-bindings", request.unit_id),
            Some(json!({
                "from_version_id": request.from_version_id,
                "from_slot": request.from_slot,
                "to_version_id": request.to_version_id,
                "to_slot": request.to_slot,
            })),
        );
        if let Err(error) = result {
            for binding in &removed {
                self.restore_page_binding(&request.unit_id, binding);
            }
            self.msg = format!("绑定失败：{error}");
            return;
        }
        // Prototype success toast + the panel closes (the
        // pick-mode flow ends here; the bind bar returns).
        let lang = self.target_lang_name(
            &request.unit_id,
            &request.from_version_id,
            &request.to_version_id,
        );
        self.msg = format!(
            "已绑定：第 {} 页 · {} ↔ 第 {} 页。",
            request.from_slot + 1,
            lang,
            request.to_slot + 1
        );
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == request.unit_id {
                st.bind_panel = None;
            }
        }
        // Undo (Ctrl+Z, language module D10): the rows this
        // write removed ride along verbatim (the `removed`
        // snapshot above), and the row it added is named by id
        // — read back by exact match, since the POST does not
        // return it. A write that replaced rows is a move-bind
        // (改绑); a plain one a bind. The entry is skipped if
        // the added row cannot be identified.
        if let Ok(rows) = self.fetch_page_bindings(&request.unit_id) {
            if let Some(added) = exact_binding(&rows, &request) {
                let label = if removed.is_empty() {
                    "页面绑定".to_string()
                } else {
                    "移动绑定".to_string()
                };
                self.push_undo(
                    label,
                    UndoAction::PageBindings {
                        unit_id: request.unit_id.clone(),
                        removed,
                        added_ids: vec![s(&added, "id")],
                    },
                );
            }
        }
        self.reload_unit_detail_if_open(&request.unit_id);
        // Bindings reshape the resolved page sequence, so the
        // wall card's page count can move with them.
        self.changed(Change::Units);
    }

    /// One cross-unit bind from the #105 drawer (phase 2,
    /// plan A): the target page lives in ANOTHER unit, named
    /// by entity id so the core can verify it against the
    /// (version, slot) snapshot. Cross binds never displace
    /// existing rows and never ask the occupation question —
    /// a cross target page is a shared reference that may
    /// serve many source pages — so this path is a plain
    /// insert, deliberately NOT routed through
    /// request_page_binding / apply_page_binding (whose
    /// same-source-target replacement and occupation confirm
    /// are same-unit semantics). Returns whether the row
    /// landed; the caller refreshes the light's bindings.
    pub(super) fn apply_cross_page_binding(&mut self, request: &CrossBindingRequest) -> bool {
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the cross bind names the anchor version
        // (this unit) and the target version (its own unit,
        // resolved through the library list) — a draft on
        // either side formalizes in place BEFORE the row
        // lands, through the matched channel (binding
        // same-number, user ruling 2026-12-03), so the pair
        // shares one number. The owner is resolved BEFORE
        // the anchor formalizes so the pair can thread. A
        // failed formalization refuses the write with the
        // hook's own toast.
        let owner = version_owner(&self.units, &request.to_version_id);
        let from_partner = owner
            .as_ref()
            .map(|(u, _, _, _)| (u.as_str(), request.to_version_id.as_str()));
        let Some(from_num) = self.formalize_bind_version(
            &request.unit_id,
            &request.from_version_id,
            from_partner,
            None,
        ) else {
            return false;
        };
        if let Some((to_unit_id, _, _, _)) = &owner {
            let ov = (!from_num.is_empty()).then_some(from_num.as_str());
            if self
                .formalize_bind_version(
                    to_unit_id,
                    &request.to_version_id,
                    Some((&request.unit_id, &request.from_version_id)),
                    ov,
                )
                .is_none()
            {
                return false;
            }
        }
        // Undo (Ctrl+Z, language module D10): snapshot the
        // existing row ids first — the POST does not return
        // the row it minted, and an idempotent no-op insert
        // must not earn an undo entry that would delete a
        // pre-existing row.
        let before_ids: Vec<String> = self
            .fetch_page_bindings(&request.unit_id)
            .map(|rows| rows.iter().map(|b| s(b, "id")).collect())
            .unwrap_or_default();
        let result = self.call_work(
            "POST",
            &format!("/v1/units/{}/page-bindings", request.unit_id),
            Some(json!({
                "from_version_id": request.from_version_id,
                "from_slot": request.from_slot,
                "to_version_id": request.to_version_id,
                "to_slot": request.to_slot,
                "to_page_id": request.to_page_id,
            })),
        );
        match result {
            Ok(_) => {
                self.msg = format!(
                    "已绑定：第 {} 页 · {} ↔ 第 {} 页（{}）。",
                    request.from_slot + 1,
                    lang_display_name(&request.to_lang),
                    request.to_slot + 1,
                    request.to_unit_name
                );
                if let Ok(rows) = self.fetch_page_bindings(&request.unit_id) {
                    if let Some(added) = rows.iter().find(|b| {
                        !before_ids.contains(&s(b, "id"))
                            && s(b, "from_version_id") == request.from_version_id
                            && i(b, "from_slot") == request.from_slot
                            && s(b, "to_version_id") == request.to_version_id
                            && i(b, "to_slot") == request.to_slot
                    }) {
                        let added_id = s(added, "id");
                        self.push_undo(
                            "页面绑定".to_string(),
                            UndoAction::PageBindings {
                                unit_id: request.unit_id.clone(),
                                removed: Vec::new(),
                                added_ids: vec![added_id],
                            },
                        );
                    }
                }
                true
            }
            Err(error) => {
                self.msg = format!("绑定失败：{error}");
                false
            }
        }
    }

    fn restore_page_binding(&mut self, unit_id: &str, binding: &Value) {
        let mut body = json!({
            "from_version_id": s(binding, "from_version_id"),
            "from_slot": i(binding, "from_slot"),
            "to_version_id": s(binding, "to_version_id"),
            "to_slot": i(binding, "to_slot"),
            "kind": s(binding, "kind"),
        });
        // The row's language attribution rides along (merge-
        // by-language foundation): without it a restore would
        // silently re-file the binding under the bound page's
        // own language, losing a rebind.
        if !s(binding, "lang").is_empty() {
            body["lang"] = json!(s(binding, "lang"));
        }
        body["sort"] = json!(i(binding, "sort"));
        let _ = self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings"),
            Some(body),
        );
    }

    /// One #105 binding-maintenance write (user ruling
    /// 2026-12-02): rewrite the language group （换绑） and/or
    /// the module-internal order of existing binding rows, in
    /// place — the rows keep their ids and their page
    /// pairings, and no page's own language mark is touched.
    /// `changes` names (binding id, new group, new sort) with
    /// None for a field that stands. The whole batch is ONE
    /// undo entry (Ctrl+Z, the D10 discipline): the rows'
    /// pre-write images ride verbatim in `removed`, their ids
    /// in `added_ids` — the swap that undoes it deletes those
    /// ids and restores the images through the add door,
    /// whose body now carries the maintenance fields too, so
    /// group and order come back exactly. Returns whether the
    /// write landed; a partial failure rolls the landed rows
    /// back to their pre-write meta before reporting.
    pub(super) fn apply_binding_meta(
        &mut self,
        unit_id: &str,
        changes: &[(String, Option<String>, Option<i64>)],
        label: &str,
    ) -> bool {
        if changes.is_empty() {
            return false;
        }
        let Ok(rows) = self.fetch_page_bindings(unit_id) else {
            self.msg = "读取绑定失败".into();
            return false;
        };
        let mut removed: Vec<Value> = Vec::new();
        for (id, _, _) in changes {
            match rows.iter().find(|b| s(b, "id") == *id) {
                Some(row) => removed.push(row.clone()),
                None => {
                    self.msg = "绑定已不存在，无法完成操作".into();
                    return false;
                }
            }
        }
        let mut landed: Vec<String> = Vec::new();
        for (id, new_lang, sort) in changes {
            let mut body = json!({});
            if let Some(lang) = new_lang {
                body["lang"] = json!(lang);
            }
            if let Some(sort) = sort {
                body["sort"] = json!(sort);
            }
            match self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/page-bindings/{id}/meta"),
                Some(body),
            ) {
                Ok(_) => landed.push(id.clone()),
                Err(error) => {
                    // Roll the landed rows back to their
                    // pre-write meta (best effort, the
                    // swap discipline): group and order are
                    // plain fields, written back verbatim.
                    for row in &removed {
                        if landed.contains(&s(row, "id")) {
                            let _ = self.call_work(
                                "POST",
                                &format!(
                                    "/v1/units/{unit_id}/page-bindings/{}/meta",
                                    s(row, "id")
                                ),
                                Some(json!({
                                    "lang": s(row, "lang"),
                                    "sort": i(row, "sort"),
                                })),
                            );
                        }
                    }
                    self.msg = craft_i18n::fmt(tr("{label}失败：{error}"), &[("label", &tr(label)), ("error", &error)]);
                    return false;
                }
            }
        }
        let added_ids: Vec<String> = changes.iter().map(|(id, _, _)| id.clone()).collect();
        self.push_undo(
            label.to_string(),
            UndoAction::PageBindings {
                unit_id: unit_id.to_string(),
                removed,
                added_ids,
            },
        );
        self.reload_unit_detail_if_open(unit_id);
        self.changed(Change::Units);
        true
    }

    pub(super) fn delete_page_binding(&mut self, unit_id: &str, binding_id: &str) {
        self.delete_page_binding_msg(unit_id, binding_id, "已解除页面绑定");
    }

    pub(super) fn delete_page_binding_msg(&mut self, unit_id: &str, binding_id: &str, ok_msg: &str) {
        // Undo (Ctrl+Z, language module D10): snapshot the row
        // verbatim before it goes — the delete names only its
        // id, and the undo needs the whole row to restore it.
        // A failed read just skips the undo entry; the delete
        // itself proceeds exactly as before.
        let snapshot = self
            .fetch_page_bindings(unit_id)
            .ok()
            .and_then(|rows| rows.iter().find(|b| s(b, "id") == binding_id).cloned());
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings/{binding_id}/delete"),
            None,
        ) {
            Ok(_) => {
                self.msg = ok_msg.into();
                if let Some(row) = snapshot {
                    self.push_undo(
                        "解除页面绑定".to_string(),
                        UndoAction::PageBindings {
                            unit_id: unit_id.to_string(),
                            removed: vec![row],
                            added_ids: Vec::new(),
                        },
                    );
                }
                self.reload_unit_detail_if_open(unit_id);
                // Same reasoning as apply_page_binding: the
                // resolved sequence (and page count) can move.
                self.changed(Change::Units);
            }
            Err(error) => self.msg = format!("解绑失败：{error}"),
        }
    }

    /// Version-set bind from a client face (version-set
    /// model, user ruling 2026-12-05 15:56): the target
    /// version joins the anchor version's set WHOLE. The
    /// anchor formalizes first when it is still a draft;
    /// a draft target then formalizes through the matched
    /// channel, which puts the anchor's number on it —
    /// that number change IS the join. A published target
    /// whose number still differs goes through the core
    /// bind route, which renumbers it onto the anchor's
    /// number and records the move in the renumber ledger.
    /// No page pairing row is written at any step.
    pub(super) fn bind_version_into_set_ui(
        &mut self,
        unit_id: &str,
        target_version_id: &str,
        anchor_version_id: &str,
    ) {
        if target_version_id == anchor_version_id {
            self.msg = "目标版本就是当前版本，无需入集。".into();
            return;
        }
        let Some(anchor_num) =
            self.formalize_bind_version(unit_id, anchor_version_id, None, None)
        else {
            return;
        };
        if anchor_num.is_empty() {
            self.msg = "锚点版本尚未定号，无法绑定入集。".into();
            return;
        }
        let Some(target_num) = self.formalize_bind_version(
            unit_id,
            target_version_id,
            Some((unit_id, anchor_version_id)),
            Some(&anchor_num),
        ) else {
            return;
        };
        if target_num != anchor_num {
            if let Err(error) = self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/versions/{target_version_id}/bind"),
                Some(json!({ "anchor_version_id": anchor_version_id })),
            ) {
                self.msg = format!("入集失败：{error}");
                return;
            }
        }
        let lang = self.target_lang_name(unit_id, anchor_version_id, target_version_id);
        self.msg = format!("已绑定：{lang}版本已整版入集（同号 {anchor_num}）。");
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                st.bind_panel = None;
            }
        }
        self.reload_unit_detail_if_open(unit_id);
        self.changed(Change::Units);
    }

    /// Version-set unbind from a client face: the named
    /// version leaves its set by taking a fresh
    /// module-unique number (core
    /// `unbind_version_from_set`); the set keeps the old
    /// number, and no page pairing row is touched.
    pub(super) fn unbind_version_from_set_ui(&mut self, unit_id: &str, version_id: &str) {
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/versions/{version_id}/unbind"),
            None,
        ) {
            Ok(resp) => {
                let new_num = resp
                    .get("version")
                    .map(|v| s(v, "semver"))
                    .unwrap_or_default();
                self.msg = if new_num.is_empty() {
                    "已解绑：该版本已出集。".into()
                } else {
                    format!("已解绑：该版本已出集，新号 {new_num}。")
                };
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    if st.unit_id == unit_id {
                        st.bind_panel = None;
                    }
                }
                self.reload_unit_detail_if_open(unit_id);
                self.changed(Change::Units);
            }
            Err(error) => self.msg = format!("出集失败：{error}"),
        }
    }

    /// The unit's current binding rows, through the same
    /// call_work channel every binding write uses.
    pub(super) fn fetch_page_bindings(&mut self, unit_id: &str) -> Result<Vec<Value>, String> {
        let v = self.call_work(
            "GET",
            &format!("/v1/units/{unit_id}/page-bindings"),
            None,
        )?;
        Ok(v.get("bindings")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default())
    }

    /// The binding-domain swap the undo stack rides on
    /// (language module D10): delete the rows named by
    /// `delete_ids`, then re-create the rows in `restore`
    /// verbatim (kind included — a restored missing mark keeps
    /// its to_slot = -1). Returns the ids the restores were
    /// minted, read back by tuple match against the post-swap
    /// list, skipping ids that already existed before the
    /// swap. Any failed step aborts with its error; a partial
    /// landing is reported, never hidden.
    pub(super) fn swap_page_bindings(
        &mut self,
        unit_id: &str,
        delete_ids: &[String],
        restore: &[Value],
    ) -> Result<Vec<String>, String> {
        let before = self.fetch_page_bindings(unit_id)?;
        let before_ids: Vec<String> = before.iter().map(|b| s(b, "id")).collect();
        for id in delete_ids {
            self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/page-bindings/{id}/delete"),
                None,
            )?;
        }
        for row in restore {
            let mut body = json!({
                "from_version_id": s(row, "from_version_id"),
                "from_slot": i(row, "from_slot"),
                "to_version_id": s(row, "to_version_id"),
                "to_slot": i(row, "to_slot"),
                "kind": s(row, "kind"),
                // Verbatim means the whole row: the #105
                // maintenance fields (attribution / module
                // order, user ruling 2026-12-02) ride along,
                // so undoing a bind never strips a row's
                // group, and undoing a re-bind restores the
                // group the row had before it.
                "lang": s(row, "lang"),
                "sort": i(row, "sort"),
            });
            // A cross-unit row (phase 2) only re-lands through
            // the cross door: both dispatchers route on a
            // non-empty to_page_id, and the core's cross add
            // refuses same-unit targets — while the core fills
            // to_page_id on same-unit rows too. The field
            // therefore rides only for genuinely cross rows.
            if is_cross_binding(&self.units, unit_id, row) {
                body["to_page_id"] = json!(s(row, "to_page_id"));
            }
            // The row's language attribution rides along, as
            // in restore_page_binding: a swap must re-file the
            // row under the language it was filed under, not
            // the creation default.
            if !s(row, "lang").is_empty() {
                body["lang"] = json!(s(row, "lang"));
            }
            self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/page-bindings"),
                Some(body),
            )?;
        }
        if restore.is_empty() {
            return Ok(Vec::new());
        }
        let after = self.fetch_page_bindings(unit_id)?;
        let mut minted = Vec::new();
        for row in restore {
            if let Some(found) = after.iter().find(|b| {
                !before_ids.contains(&s(b, "id"))
                    && s(b, "from_version_id") == s(row, "from_version_id")
                    && i(b, "from_slot") == i(row, "from_slot")
                    && s(b, "to_version_id") == s(row, "to_version_id")
                    && i(b, "to_slot") == i(row, "to_slot")
                    && s(b, "kind") == s(row, "kind")
            }) {
                minted.push(s(found, "id"));
            }
        }
        Ok(minted)
    }

    /// 标缺译 / 无对应页： replace whatever this page had toward
    /// the target version (a real binding or an older mark) with
    /// one kind = "missing" row (to_slot = -1; core stores it as
    /// the mark, see Store::add_page_binding). Unmarking is just
    /// deleting that row.
    pub(super) fn apply_missing_mark(
        &mut self,
        unit_id: &str,
        from_version_id: &str,
        from_slot: i64,
        to_version_id: &str,
    ) {
        let Ok(bindings) = self.call_work(
            "GET",
            &format!("/v1/units/{unit_id}/page-bindings"),
            None,
        ) else {
            return;
        };
        let rows = bindings["bindings"].as_array().cloned().unwrap_or_default();
        for binding in &rows {
            if s(binding, "from_version_id") == from_version_id
                && i(binding, "from_slot") == from_slot
                && s(binding, "to_version_id") == to_version_id
            {
                let id = s(binding, "id");
                let _ = self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/page-bindings/{id}/delete"),
                    None,
                );
            }
        }
        match self.call_work(
            "POST",
            &format!("/v1/units/{unit_id}/page-bindings"),
            Some(json!({
                "from_version_id": from_version_id,
                "from_slot": from_slot,
                "to_version_id": to_version_id,
                "to_slot": -1,
                "kind": "missing",
            })),
        ) {
            Ok(_) => {
                let lang =
                    self.target_lang_name(unit_id, from_version_id, to_version_id);
                self.msg = format!("已标注缺译：第 {} 页 · {}", from_slot + 1, lang);
                self.reload_unit_detail(unit_id);
                self.changed(Change::Units);
            }
            Err(e) => self.msg = format!("标缺译失败：{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_targets_use_latest_non_recalled_versions() {
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [{"id": "v-zh", "status": "normal"}]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en-old", "status": "recalled"},
                {"id": "v-en-new", "status": "normal"}
            ]}
        ]});
        let targets = binding_targets(&detail, "v-zh");
        assert_eq!(targets.len(), 1);
        assert_eq!(s(&targets[0].version, "id"), "v-en-new");
    }

    #[test]
    fn occupied_binding_requires_a_different_source_page() {
        let request = PageBindingRequest {
            unit_id: "u".into(),
            from_version_id: "v-zh".into(),
            from_slot: 2,
            to_version_id: "v-en".into(),
            to_slot: 1,
        };
        // "Occupied" means another SOURCE VERSION already holds this
        // target page — rebinding a page of the same source version is a
        // move, not a takeover, and must not raise the cross-version
        // confirmation. The row below therefore names a different
        // source version; with the same one the function correctly
        // returns None (which is what this test used to feed it).
        let bindings = vec![json!({
            "id": "b",
            "from_version_id": "v-zh-2",
            "from_slot": 1,
            "to_version_id": "v-en",
            "to_slot": 1
        })];
        assert_eq!(
            s(&occupied_binding(&bindings, &request).unwrap(), "id"),
            "b"
        );
        // Same source version: not an occupation.
        let same_version = vec![json!({
            "id": "b",
            "from_version_id": "v-zh",
            "from_slot": 1,
            "to_version_id": "v-en",
            "to_slot": 1
        })];
        assert!(occupied_binding(&same_version, &request).is_none());
    }

    #[test]
    fn missing_marks_are_not_bindings() {
        // A kind = "missing" row (to_slot = -1) must never read
        // as an exact or occupying binding, and page_bind_state
        // must surface it as the mark it is.
        let bindings = vec![json!({
            "id": "m",
            "from_version_id": "v-zh",
            "from_slot": 0,
            "to_version_id": "v-en",
            "to_slot": -1,
            "kind": "missing"
        })];
        let request = PageBindingRequest {
            unit_id: "u".into(),
            from_version_id: "v-zh".into(),
            from_slot: 0,
            to_version_id: "v-en".into(),
            to_slot: 0,
        };
        assert!(exact_binding(&bindings, &request).is_none());
        assert!(matches!(
            page_bind_state(&bindings, "v-zh", 0, "v-en"),
            PageBindState::Missing(_)
        ));
        // A mark left by a DIFFERENT source version on that same target
        // page: `kind` is the only thing that can rule it out here (the
        // version and slot both match), so this pins the rule that a
        // missing mark never occupies anything.
        let foreign_mark = vec![json!({
            "id": "m2",
            "from_version_id": "v-zh-2",
            "from_slot": 0,
            "to_version_id": "v-en",
            "to_slot": 0,
            "kind": "missing"
        })];
        assert!(occupied_binding(&foreign_mark, &request).is_none());
    }

    // The rows-only label read's fixture (the retired
    // #31 page-tag derivation's old stage): a Chinese
    // block whose English line arrived by the #30 absorb
    // route — born into the block as a published version
    // keeping its source number (2.0.0, not the stage's
    // 1.0.0), with NO page_bindings row anywhere. A
    // Japanese line holding only a draft stands by.
    fn absorbed_block_detail() -> Value {
        json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [
                {"id": "v-zh", "status": "normal", "semver": "1.0.0", "page_count": 3}
            ]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en", "status": "normal", "semver": "2.0.0", "page_count": 3}
            ]},
            {"rendition": {"id": "r-ja", "lang": "ja"}, "versions": [
                {"id": "v-ja-draft", "status": "draft", "semver": "", "page_count": 3}
            ]}
        ]})
    }

    #[test]
    fn labels_come_from_the_set_number_not_rows() {
        // The absorbed fixture (zh 1.0.0, en 2.0.0, ja
        // draft): the English version stands in the block
        // under a DIFFERENT number, so it is in no set
        // with the Chinese version and no face wears a
        // label — and a pairing row changes nothing,
        // because rows no longer label anything.
        let detail = absorbed_block_detail();
        for slot in 0..3 {
            let langs = bound_langs_of(&[], &detail, &[], "v-zh", Some(slot));
            assert!(
                langs.is_empty(),
                "slot {slot} wears no label across numbers: {langs:?}"
            );
        }
        let bindings = vec![json!({
            "id": "b",
            "from_version_id": "v-zh",
            "from_slot": 0,
            "to_version_id": "v-en",
            "to_slot": 0,
            "lang": "en"
        })];
        let face = bound_langs_of(&bindings, &detail, &[], "v-zh", None);
        assert!(
            face.is_empty(),
            "a row alone labels nothing under the set model: {face:?}"
        );
    }

    #[test]
    fn set_member_wears_labels_without_any_row() {
        // zh 1.0.0 + en 1.0.0: same number, one set — both
        // faces wear each other's language with NO row
        // anywhere; the page face and the version face
        // agree, because membership is per-version.
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [
                {"id": "v-zh", "status": "normal", "semver": "1.0.0", "page_count": 4}
            ]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en", "status": "normal", "semver": "1.0.0", "page_count": 2}
            ]}
        ]});
        for slot in 0..4 {
            let langs = bound_langs_of(&[], &detail, &[], "v-zh", Some(slot));
            assert_eq!(
                langs.iter().filter(|l| lang_code_of(l) == "en").count(),
                1,
                "slot {slot} wears the set label exactly once: {langs:?}"
            );
        }
        let back = bound_langs_of(&[], &detail, &[], "v-en", None);
        assert!(
            back.iter().any(|l| lang_code_of(l) == "zh"),
            "the English member wears Chinese back: {back:?}"
        );
    }

    #[test]
    fn formalized_foreign_version_labels_by_its_number() {
        // A Chinese block with several published versions
        // and an English version that formalized taking
        // 1.0.0: only v-zh1 (the 1.0.0 holder) is its set
        // mate — it alone wears the English label, the
        // English version wears Chinese back, and the
        // other Chinese versions wear nothing. No rows
        // are involved at any point.
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [
                {"id": "v-zh1", "status": "normal", "semver": "1.0.0", "page_count": 2},
                {"id": "v-zh2", "status": "normal", "semver": "2.0.0", "page_count": 2},
                {"id": "v-zh3", "status": "normal", "semver": "3.0.0", "page_count": 2}
            ]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en", "status": "normal", "semver": "1.0.0", "page_count": 2}
            ]}
        ]});
        let mate = bound_langs_of(&[], &detail, &[], "v-zh1", None);
        assert!(
            mate.iter().any(|l| lang_code_of(l) == "en"),
            "the number mate wears English: {mate:?}"
        );
        let back = bound_langs_of(&[], &detail, &[], "v-en", None);
        assert!(
            back.iter().any(|l| lang_code_of(l) == "zh"),
            "the English version wears Chinese back: {back:?}"
        );
        for vid in ["v-zh2", "v-zh3"] {
            let face = bound_langs_of(&[], &detail, &[], vid, None);
            assert!(
                face.is_empty(),
                "{vid} stays unlabeled — only the set mate labels: {face:?}"
            );
        }
    }

    #[test]
    fn unnumbered_version_wears_no_labels() {
        // The absorbed fixture's Japanese draft carries no
        // number: it belongs to no set, wears no labels,
        // and lends none.
        let detail = absorbed_block_detail();
        let face = bound_langs_of(&[], &detail, &[], "v-ja-draft", None);
        assert!(
            face.is_empty(),
            "a draft wears no set labels: {face:?}"
        );
        let zh = bound_langs_of(&[], &detail, &[], "v-zh", None);
        assert!(
            !zh.iter().any(|l| lang_code_of(l) == "ja"),
            "the draft lends no label either: {zh:?}"
        );
    }
}
