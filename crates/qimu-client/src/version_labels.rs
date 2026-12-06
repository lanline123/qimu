//! 版本集标签与语言目标派生（线 R1 从 content_bind.rs 迁入）：
//! 旧 page-bindings 模型退役后仍存活的纯派生——版本所属模块
//! （version_owner）、跨单元行判定（is_cross_binding，回收站
//! Undo 链的只读判定）、每语言代表版本（binding_targets，
//! #105 语言模块与舞台切换的数据源）、版本集已绑语言标签
//! （bound_langs_of / cross_bound_lang_codes，集成员按同号判定、
//! 不读任何绑定行）与语言优先级排序。绑定行本身的读写、面板
//! 与选页会话已随 content_bind.rs / content_drawer.rs 删除。

use super::*;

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
