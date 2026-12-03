use super::*;

// ----------------------------------------------------------------
// #101 模块详情 — 页面绑定簇. Split from content_detail.rs
// (structure audit §4): the bind panel and candidates, the
// binding request / apply / restore / delete operations, the
// missing marks, and the bind language helpers.
// ----------------------------------------------------------------

#[derive(Clone)]
pub(super) struct PageBindingPick {
    pub from_version_id: String,
    pub from_slot: i64,
    pub to_version_id: String,
    pub target_lang: String,
}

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

/// The representative version of one language line for
/// the block-level positional derivation (block-pair
/// display line, user ruling 2026-12-03): the client
/// mirror of the representative choice in the core's
/// `block_positional_counterpart` — a PUBLISHED version
/// of the block in that language, the one carrying the
/// stage version's own number when the line has it
/// (bound counterparts share a number), else the line's
/// latest published version (number, then creation,
/// newest first — the core's `block_versions` order).
/// A version's language is its effective one (its own
/// stamp, else its rendition's birth language, else
/// Chinese — the core's `binding_lang_of` caliber, the
/// same fallback `binding_targets` applies). None when
/// the block holds no published version in the language.
pub(super) fn positional_rep(
    detail: &Value,
    stage: &Value,
    lang: &str,
) -> Option<Value> {
    let rows = rendition_rows(detail);
    let mut cands: Vec<&Value> = Vec::new();
    for row in &rows {
        for v in &row.versions {
            if s(v, "status") != "normal" {
                continue;
            }
            let mut code = version_lang_code(row, v);
            if code.is_empty() {
                code = "zh".to_string();
            }
            if code == lang {
                cands.push(v);
            }
        }
    }
    cands.sort_by(|a, b| {
        semver_key(&s(b, "semver"))
            .cmp(&semver_key(&s(a, "semver")))
            .then_with(|| i(b, "created_ms").cmp(&i(a, "created_ms")))
            .then_with(|| s(b, "id").cmp(&s(a, "id")))
    });
    // Same number first, as the core resolves it; an
    // unnumbered stage (a working draft) has no number
    // to match, so it takes the line's latest published
    // version directly.
    let stage_semver = s(stage, "semver");
    let same_number = if stage_semver.is_empty() {
        None
    } else {
        let key = semver_key(&stage_semver);
        cands
            .iter()
            .find(|v| semver_key(&s(v, "semver")) == key)
            .copied()
    };
    same_number.or_else(|| cands.first().copied()).cloned()
}

/// The stage slots the block-level positional derivation
/// pairs into a representative version (block-pair
/// display line, user ruling 2026-12-03): a stage page
/// pairs with the representative's page at its own
/// slot — the core's `block_positional_counterpart`
/// slot rule — so the paired slots are the stage's
/// first `rep_page_count` slots; a slot past the
/// representative's page count has no counterpart.
pub(super) fn positional_slots(
    stage: &Value,
    rep: &Value,
) -> std::collections::HashSet<i64> {
    let rep_pages = i(rep, "page_count").max(0);
    let stage_pages = i(stage, "page_count").max(0);
    (0..rep_pages.min(stage_pages)).collect()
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

/// The languages bound to one page (`slot` = Some) or to a
/// whole version's pages (`slot` = None) — the label set of
/// the language-label-follows-bindings ruling (user ruling
/// 2026-12-02): a language shows only when a real binding
/// links this page / version to a page of that language.
/// Both directions of a row count (the same read
/// apply_main_swap makes: after a swap the stored rows run
/// stage-ward); missing-translation marks are not bindings
/// and never contribute. The version's own language is
/// excluded (callers render it first, as the standing own
/// label); the rest keep binding-creation order — the rows
/// arrive in created_ms order from the bindings read.
/// MERGE HOOKUP (batch45, both lines landed): in the
/// FORWARD direction (this page is the anchor the binding
/// is filed from) the language is the row's own
/// attribution (`lang`) when set — a re-bind in #105
/// re-files the row, and the anchor's labels follow the
/// filing; while unset it falls back to the bound page's
/// own (version) language, the pre-attribution read. On
/// the VERSION face a stamp equal to the anchor version's
/// own current language also counts as unset (verlabel
/// round 3: the batch45 backfill froze such stamps before
/// per-version marking existed — see the stamp read in
/// the body). The
/// REVERSE direction (this page is the bound-to end) keeps
/// reading the far anchor's own (version) language — the
/// attribution is the anchor side's filing, not the far
/// page's mark. The VERSION face (slot = None) attributes
/// a row to a version by PAGE ENTITY, not by the version
/// id the row was filed under (verlabel round 2, see
/// page_side_hit): rows never migrate on publish, so id
/// matching showed the labels only on the filing version's
/// card while the page face — reading the shown version —
/// kept them. A version wears a row when either end's
/// page entity sits in its page list; the core digest
/// (Store::bound_langs_by_version) applies the same rule.
/// The page face (Some(slot)) keeps the exact
/// version-id + slot match for its row read. Callers re-sort the set by the global
/// language priority list (sort_langs_by_priority); the
/// core digest (Store::bound_langs_by_version) applies the
/// same forward rule and keeps creation order. The version
/// face also carries the block-level sibling pass (user
/// ruling 2026-12-03 16:45): the languages of the block's
/// other versions, appended after the row-derived ones.
/// The page face carries the block-level positional
/// derivation instead (the #31 page-tag line, user ruling
/// 2026-12-03): the languages whose published
/// representative pairs this page by slot, appended after
/// the row-derived ones under the resolver's missing-mark
/// veto — the same union the #105 status line reads.
pub(super) fn bound_langs_of(
    bindings: &[Value],
    detail: &Value,
    units: &[Value],
    version_id: &str,
    slot: Option<i64>,
) -> Vec<String> {
    let own = version_lang_of(detail, units, version_id).unwrap_or_default();
    // The version face's yardstick (slot = None): this
    // version's page entity list from the frame detail.
    // The page face (Some slot) never reads it — its match
    // below stays version id + slot, exactly as before.
    let page_ids: Option<Vec<String>> = match slot {
        None => detail_version_page_ids(detail, version_id),
        Some(_) => None,
    };
    let mut out: Vec<String> = Vec::new();
    for b in bindings {
        if s(b, "kind") == "missing" || i(b, "to_slot") < 0 {
            continue;
        }
        let (from_hit, to_hit) = match slot {
            Some(sl) => (
                s(b, "from_version_id") == version_id && i(b, "from_slot") == sl,
                s(b, "to_version_id") == version_id && i(b, "to_slot") == sl,
            ),
            None => (
                page_side_hit(b, "from_page_id", "from_version_id", version_id, &page_ids),
                page_side_hit(b, "to_page_id", "to_version_id", version_id, &page_ids),
            ),
        };
        let (far, filed) = if from_hit {
            (s(b, "to_version_id"), s(b, "lang"))
        } else if to_hit {
            (s(b, "from_version_id"), String::new())
        } else {
            continue;
        };
        // verlabel round 3 (version face only): a filed
        // stamp naming the anchor version's OWN current
        // language carries no attribution — the batch45
        // backfill stamped stock rows from the target
        // rendition's birth language before per-version
        // marking existed and never re-checked, so a row
        // bound before its far version was marked keeps a
        // stamp frozen at the anchor's language and reads
        // as a same-language row forever. Read such a stamp
        // as unstamped and resolve the far version's
        // current language live. Stamps naming any other
        // language — including a deliberate #105 rebind
        // attribution — are read exactly as filed, and the
        // page face (Some slot) keeps the plain filed read.
        // A stamp frozen at the own language contributes
        // nothing today (the exclusion below drops it), so
        // this can only add labels, never remove one.
        let stamp_counts = !filed.is_empty()
            && !(slot.is_none() && lang_code_of(&filed) == lang_code_of(&own));
        let lang = if stamp_counts {
            filed
        } else {
            let Some(lang) = version_lang_of(detail, units, &far) else {
                continue;
            };
            lang
        };
        // The exclusion / dedupe compare language CODES:
        // the attribution is stored as a code while a
        // rendition's lang may still carry a display name —
        // compared raw, the same language in two forms
        // would wear two labels (or its own label twice).
        if lang_code_of(&lang) != lang_code_of(&own)
            && !out.iter().any(|l| lang_code_of(l) == lang_code_of(&lang))
        {
            out.push(lang);
        }
    }
    // Block-level positional derivation (page face; the
    // #31 page-tag line, user ruling 2026-12-03): the row
    // read above names only the languages a stored row
    // ties to this exact page, but under the
    // block-counterpart model a page also stands paired
    // with the same-slot page of the block's published
    // representative in each other language the block
    // holds — the derivation the #105 status line reads
    // (positional_rep / positional_slots), so a block
    // joined by the #30 drag routes wears its counterpart
    // languages on the page cards without anyone first
    // writing rows in #105. The resolver's missing-mark
    // veto is mirrored exactly as the status line mirrors
    // it: a page marked missing toward a language earns
    // no derived label in it — the switch reads the page
    // as missing there and the #105 count skips it too,
    // so the three reads must not disagree. Display only:
    // no row is written and nothing is stored.
    if let Some(sl) = slot {
        let rows = rendition_rows(detail);
        let stage = rows.iter().find_map(|row| {
            row.working
                .iter()
                .chain(row.latest.iter())
                .chain(row.versions.iter())
                .find(|v| s(v, "id") == version_id)
                .map(|v| (row, v.clone()))
        });
        if let Some((stage_row, stage)) = stage {
            // The exclusion yardstick: the row read's own
            // language, or — when that resolution came
            // back empty — the stage's effective language
            // under the derivation's own caliber (stamp,
            // else the row's birth language, else Chinese,
            // the standing default binding_targets and
            // positional_rep apply).
            let mut own_code = lang_code_of(&own);
            if own_code.is_empty() {
                own_code = version_lang_code(stage_row, &stage);
                if own_code.is_empty() {
                    own_code = "zh".to_string();
                }
            }
            // The block's language lines, in first-
            // appearance order, under the same effective-
            // language caliber positional_rep matches by.
            let mut codes: Vec<String> = Vec::new();
            for row in &rows {
                for v in row
                    .working
                    .iter()
                    .chain(row.latest.iter())
                    .chain(row.versions.iter())
                {
                    let mut code = version_lang_code(row, v);
                    if code.is_empty() {
                        code = "zh".to_string();
                    }
                    if code != own_code && !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
            for code in codes {
                let Some(rep) = positional_rep(detail, &stage, &code) else {
                    continue;
                };
                if !positional_slots(&stage, &rep).contains(&sl) {
                    continue;
                }
                // The missing-mark veto, mirrored from
                // the #105 status line: a mark filed from
                // this version at this slot, attributed to
                // this language, removes the slot from the
                // derived set for that language.
                let vetoed = bindings.iter().any(|b| {
                    s(b, "kind") == "missing"
                        && s(b, "from_version_id") == version_id
                        && i(b, "from_slot") == sl
                        && lang_code_of(&binding_group_lang(b, "")) == code
                });
                if vetoed {
                    continue;
                }
                if !out.iter().any(|l| lang_code_of(l) == code) {
                    out.push(code);
                }
            }
        }
    }
    // Block-level sibling languages (block-pair line,
    // user ruling 2026-12-03 16:45), version face only:
    // under the block-counterpart model the versions of
    // one block are counterparts of each other, so the
    // version also wears the languages of the block's
    // OTHER versions — a language line the block itself
    // holds needs no binding row to stand on this
    // version's card. The page face (Some slot) is not
    // served by this pass: it takes its block-level share
    // from the positional derivation above, which pairs
    // pages by slot instead of crediting every language
    // of the block to every page. The core
    // digest (Store::bound_langs_by_version) applies the
    // same pass, so the two reads keep naming the same
    // sets. Languages resolve frame-locally off the
    // detail's rendition rows (working / latest /
    // numbered), the walk version_lang_of makes.
    if slot.is_none() {
        let mut seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        seen.insert(version_id.to_string());
        for row in rendition_rows(detail) {
            for v in row
                .working
                .iter()
                .chain(row.latest.iter())
                .chain(row.versions.iter())
            {
                let vid = s(v, "id");
                if vid.is_empty() || !seen.insert(vid) {
                    continue;
                }
                let lang = version_lang_raw(&row, v);
                if !lang.is_empty()
                    && lang_code_of(&lang) != lang_code_of(&own)
                    && !out
                        .iter()
                        .any(|l| lang_code_of(l) == lang_code_of(&lang))
                {
                    out.push(lang);
                }
            }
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
    // Bind panel (SPEC §5, bindPanelHtml @2751): --panel fill,
    // 1px --line border, radius 6, 14px padding, directly below
    // the wall. Title, a segctl language switch whose labels
    // carry the bind status, the candidate grid (targetPagesFor
    // = the target rendition's latest version's pages), and the
    // action row. Candidate click follows tryPageBind: the
    // already-bound candidate only reports; an occupied one
    // goes through the move-confirm overlay; otherwise it binds
    // — and the panel stays OPEN until the bind actually lands
    // (it closes inside apply_page_binding, SPEC §5). When the
    // page is marked missing for the language, the candidate
    // area is replaced by the missing banner. When the target
    // language has NO version yet, the candidates are generated
    // from the source pages in the prototype's own form
    // (targetPagesFor's no-target branch) — but a client
    // binding must address a real target version, so clicking
    // one only reports that; see the REPORT （差 15).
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
        let page_count = i(&shown.version, "page_count").max(0) as usize;
        if panel.page >= page_count {
            st.bind_panel = None;
            return;
        }
        let pi = panel.page;
        let lang = panel.lang.clone();
        let target = targets.iter().find(|t| t.lang == lang).cloned();
        let cur_state = target.as_ref().map(|t| {
            page_bind_state(&st.bindings, &version_id, pi, &s(&t.version, "id"))
        });
        let is_missing = matches!(cur_state, Some(PageBindState::Missing(_)));
        ui.add_space(12.0);
        egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "第 {} 页「{}」· 绑定其他语言的对应页",
                        pi + 1,
                        page_title(&shown.version, pi)
                    ))
                    .size(15.0)
                    .strong(),
                );
                ui.add_space(10.0);
                // .segctl: --panel2 container, 2px inset, buttons
                // 26px tall; the selected one steps to --panel3.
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
                                    Some(t) => match page_bind_state(
                                        &st.bindings,
                                        &version_id,
                                        pi,
                                        &s(&t.version, "id"),
                                    ) {
                                        PageBindState::Bound(b) => {
                                            format!(" · 已绑第 {} 页", i(&b, "to_slot") + 1)
                                        }
                                        PageBindState::Missing(_) => " · 缺译".to_string(),
                                        PageBindState::Unbound => String::new(),
                                    },
                                    None => String::new(),
                                };
                                let active = *code == lang;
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
                if is_missing {
                    ui.add_space(10.0);
                    egui::Frame::NONE
                        .fill(CHIP_ORANGE_BG)
                        .stroke(egui::Stroke::new(
                            1.0,
                            palette_color(CHIP_ORANGE_FG),
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin {
                            left: 12,
                            right: 12,
                            top: 10,
                            bottom: 10,
                        })
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("已标缺译 / 无对应页")
                                    .size(13.0)
                                    .strong(),
                            );
                        });
                } else {
                    // Candidate grid: .bind-cands (prototype
                    // @687), repeat(auto-fill, minmax(170px, 1fr)),
                    // gap 8 — column count derived from the width
                    // with the same minmax semantics, rows laid
                    // out explicitly, card height following
                    // the wrapped text （差 28).
                    let saved_spacing = ui.spacing().item_spacing;
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    let avail_w = ui.available_width();
                    let cols = (((avail_w + 8.0) / (170.0 + 8.0)).floor() as usize).max(1);
                    let card_w = (avail_w - (cols - 1) as f32 * 8.0) / cols as f32;
                    ui.add_space(10.0);
                    match &target {
                        Some(t) => {
                            let target_id = s(&t.version, "id");
                            let cand_pages = i(&t.version, "page_count").max(0) as usize;
                            for row_start in (0..cand_pages).step_by(cols) {
                                ui.horizontal(|ui| {
                                    for ci in row_start..(row_start + cols).min(cand_pages) {
                                        self.bind_candidate_ui(
                                            ui, st, shown, t, &target_id, pi, ci, card_w,
                                            acts,
                                        );
                                    }
                                });
                            }
                        }
                        None => {
                            // No version in this language yet:
                            // the prototype generates candidates
                            // from the SOURCE pages. They render
                            // in the same form; a click reports
                            // the honest state, because a client
                            // binding must address a real target
                            // version （差 15, REPORT).
                            for row_start in (0..page_count).step_by(cols) {
                                ui.horizontal(|ui| {
                                    for ci in row_start..(row_start + cols).min(page_count) {
                                        // Same .bind-cand form as the
                                        // real candidates, height
                                        // following the wrapped text
                                        // （差 28).
                                        let painter = ui.painter().clone();
                                        let wrap_w = (card_w - 20.0).max(40.0);
                                        let g1 = painter.layout(
                                            format!(
                                                "第 {} 页 · {}",
                                                ci + 1,
                                                page_title(&shown.version, ci)
                                            ),
                                            egui::FontId::new(
                                                13.0,
                                                egui::FontFamily::Proportional,
                                            ),
                                            palette_color(TEXT_MAIN),
                                            wrap_w,
                                        );
                                        let g2 = painter.layout(
                                            page_desc(&shown.version, ci),
                                            egui::FontId::new(
                                                11.5,
                                                egui::FontFamily::Proportional,
                                            ),
                                            palette_color(TEXT_FAINT),
                                            wrap_w,
                                        );
                                        let card_h =
                                            9.0 + g1.size().y + 3.0 + g2.size().y + 9.0;
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(card_w, card_h),
                                            egui::Sense::click(),
                                        );
                                        let (fill, stroke) = if resp.hovered() {
                                            (
                                                palette_color(PANEL_BG),
                                                egui::Stroke::new(1.5, ACCENT),
                                            )
                                        } else {
                                            (
                                                palette_color(PANEL_BG),
                                                egui::Stroke::new(1.5, palette_color(LINE_34)),
                                            )
                                        };
                                        painter.rect_filled(rect, 6.0, fill);
                                        painter.rect_stroke(
                                            rect,
                                            6.0,
                                            stroke,
                                            egui::StrokeKind::Inside,
                                        );
                                        let g1_h = g1.size().y;
                                        painter.galley(
                                            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0),
                                            g1,
                                            palette_color(TEXT_MAIN),
                                        );
                                        painter.galley(
                                            egui::pos2(
                                                rect.min.x + 10.0,
                                                rect.min.y + 9.0 + g1_h + 3.0,
                                            ),
                                            g2,
                                            palette_color(TEXT_FAINT),
                                        );
                                        if resp.clicked() {
                                            self.msg = format!(
                                                "尚无{}版本，暂时没有可绑定的对应页。",
                                                lang_display_name(&lang)
                                            );
                                        }
                                    }
                                });
                            }
                        }
                    }
                    ui.spacing_mut().item_spacing = saved_spacing;
                }
                // .bind-acts: the row under the candidates.
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if let Some(PageBindState::Bound(b)) = &cur_state {
                        if btn_default(ui, &format!("解绑{}", lang_display_name(&lang)))
                            .clicked()
                        {
                            acts.push(DetailAct::Unbind {
                                binding_id: s(b, "id"),
                                ok_msg: format!(
                                    "已解绑：第 {} 页 · {}",
                                    pi + 1,
                                    lang_display_name(&lang)
                                ),
                            });
                        }
                    }
                    if is_missing {
                        if btn_default(ui, "取消缺译标记").clicked() {
                            if let Some(PageBindState::Missing(b)) = &cur_state {
                                acts.push(DetailAct::Unbind {
                                    binding_id: s(b, "id"),
                                    ok_msg: format!(
                                        "已取消缺译标记（第 {} 页）。",
                                        pi + 1
                                    ),
                                });
                            }
                        }
                    } else if let Some(t) = &target {
                        if btn_default(ui, "标缺译 / 无对应页").clicked() {
                            acts.push(DetailAct::MarkMissing {
                                from_version_id: version_id.clone(),
                                from_slot: pi as i64,
                                to_version_id: s(&t.version, "id"),
                            });
                        }
                    }
                    if btn_default(ui, "收起").clicked() {
                        st.bind_panel = None;
                    }
                });
            });
    }

    /// One real candidate card of the bind panel (the target
    /// rendition's latest version's pages): current binding in
    /// accent on accent-soft, occupation noted on the second
    /// line — whose text is the candidate page's own 说明，
    /// falling back to the SOURCE page's 说明 when the target
    /// page has none (prototype targetPagesFor: cp.d || p.d).
    #[allow(clippy::too_many_arguments)]
    fn bind_candidate_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &UnitState,
        shown: &UnitVersion,
        target: &UnitVersion,
        target_id: &str,
        pi: usize,
        ci: usize,
        card_w: f32,
        acts: &mut Vec<DetailAct>,
    ) {
        let cand = PageBindingRequest {
            unit_id: st.unit_id.clone(),
            from_version_id: s(&shown.version, "id"),
            from_slot: pi as i64,
            to_version_id: target_id.to_string(),
            to_slot: ci as i64,
        };
        let is_cur = exact_binding(&st.bindings, &cand).is_some();
        let owner = occupied_binding(&st.bindings, &cand).map(|b| i(&b, "from_slot"));
        // .bind-cand: 2px --line border (the current one accent
        // on accent-soft), radius 6, 9/10 padding, two lines —
        // and the card's height FOLLOWS the wrapped text
        // (DIFFERENCES 差 28): both lines are laid out with
        // wrapping at the inner width and the card is as tall
        // as they need, never a fixed 58 with overflow.
        let painter = ui.painter().clone();
        let wrap_w = (card_w - 20.0).max(40.0);
        let line1 = format!("第 {} 页 · {}", ci + 1, page_title(&target.version, ci));
        let g1 = painter.layout(
            line1,
            egui::FontId::new(13.0, egui::FontFamily::Proportional),
            palette_color(TEXT_MAIN),
            wrap_w,
        );
        let cand_desc = page_desc(&target.version, ci);
        let mut line2 = if cand_desc.is_empty() {
            page_desc(&shown.version, ci)
        } else {
            cand_desc
        };
        if is_cur {
            line2.push_str(" · 当前绑定");
        } else if let Some(owner_slot) = owner {
            line2.push_str(&format!(
                " · 已绑在中文第 {} 页，点选将移动绑定",
                owner_slot + 1
            ));
        }
        let g2 = painter.layout(
            line2,
            egui::FontId::new(11.5, egui::FontFamily::Proportional),
            palette_color(TEXT_FAINT),
            wrap_w,
        );
        let card_h = 9.0 + g1.size().y + 3.0 + g2.size().y + 9.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());
        let hovered = resp.hovered();
        let (fill, stroke) = if is_cur {
            (SEL_BG, egui::Stroke::new(1.5, ACCENT))
        } else if hovered {
            (palette_color(PANEL_BG), egui::Stroke::new(1.5, ACCENT))
        } else {
            (
                palette_color(PANEL_BG),
                egui::Stroke::new(1.5, palette_color(LINE_34)),
            )
        };
        painter.rect_filled(rect, 6.0, fill);
        painter.rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
        let g1_h = g1.size().y;
        painter.galley(
            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0),
            g1,
            palette_color(TEXT_MAIN),
        );
        painter.galley(
            egui::pos2(rect.min.x + 10.0, rect.min.y + 9.0 + g1_h + 3.0),
            g2,
            palette_color(TEXT_FAINT),
        );
        if resp.clicked() {
            if is_cur {
                self.msg = format!(
                    "第 {} 页已经绑在{}第 {} 页上了。",
                    pi + 1,
                    lang_display_name(&target.lang),
                    ci + 1
                );
            } else {
                // The panel is NOT closed here: it closes when
                // the bind lands (apply_page_binding) or when
                // the user 收起s it — an occupied candidate's
                // confirm overlay must find it still open
                // underneath (SPEC §5).
                acts.push(DetailAct::Bind(cand));
            }
        }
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
                st.bind_pick = None;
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
    fn positional_rep_prefers_the_stage_versions_own_number() {
        // The block-pair display mirror of the core's
        // representative choice: same number first, else
        // the line's latest published version; drafts and
        // recalled versions never represent a line.
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [
                {"id": "v-zh", "status": "normal", "semver": "1.0.0", "page_count": 3}
            ]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en-11", "status": "normal", "semver": "1.1.0", "page_count": 2},
                {"id": "v-en-10", "status": "normal", "semver": "1.0.0", "page_count": 4},
                {"id": "v-en-draft", "status": "draft", "semver": "", "page_count": 9}
            ]}
        ]});
        let stage = json!({"id": "v-zh", "semver": "1.0.0", "page_count": 3});
        let rep = positional_rep(&detail, &stage, "en").unwrap();
        assert_eq!(s(&rep, "id"), "v-en-10");
        // Slots pair positionally, capped by the
        // representative's page count.
        let slots = positional_slots(&stage, &rep);
        assert_eq!(slots.len(), 3);
        assert!(slots.contains(&0) && slots.contains(&2));
        // A stage whose number the line does not carry
        // takes the line's latest published version.
        let stage2 = json!({"id": "v-zh", "semver": "2.0.0", "page_count": 3});
        let rep2 = positional_rep(&detail, &stage2, "en").unwrap();
        assert_eq!(s(&rep2, "id"), "v-en-11");
        assert_eq!(positional_slots(&stage2, &rep2).len(), 2);
        // No published version in the language: no rep.
        assert!(positional_rep(&detail, &stage, "ja").is_none());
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

    // The #31 page-tag line's fixture: a Chinese block
    // whose English line arrived by the #30 absorb route —
    // born into the block as a published version keeping
    // its source number (2.0.0, not the stage's 1.0.0),
    // with NO page_bindings row anywhere. A Japanese line
    // holding only a draft stands by as the no-rep case.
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
    fn page_face_labels_derive_from_the_block_without_any_row() {
        // No #105 click has happened, so the bindings read
        // is empty — yet every stage page inside the
        // representative's reach wears the English label,
        // because the positional derivation pairs it by
        // slot. The draft-only Japanese line earns nothing:
        // it has no published representative.
        let detail = absorbed_block_detail();
        for slot in 0..3 {
            let langs = bound_langs_of(&[], &detail, &[], "v-zh", Some(slot));
            assert!(
                langs.iter().any(|l| lang_code_of(l) == "en"),
                "slot {slot} should wear the derived English label: {langs:?}"
            );
            assert!(
                !langs.iter().any(|l| lang_code_of(l) == "ja"),
                "slot {slot} must not wear a draft-only line's label: {langs:?}"
            );
        }
        // The version face is untouched by the page-face
        // derivation: it still reads its sibling pass.
        let face = bound_langs_of(&[], &detail, &[], "v-zh", None);
        assert!(face.iter().any(|l| lang_code_of(l) == "en"));
    }

    #[test]
    fn page_face_derivation_stops_at_the_representatives_last_page() {
        // The representative holds fewer pages than the
        // stage: slots past its page count have no
        // counterpart and wear no derived label.
        let detail = json!({"renditions": [
            {"rendition": {"id": "r-zh", "lang": "zh"}, "versions": [
                {"id": "v-zh", "status": "normal", "semver": "1.0.0", "page_count": 4}
            ]},
            {"rendition": {"id": "r-en", "lang": "en"}, "versions": [
                {"id": "v-en", "status": "normal", "semver": "1.0.0", "page_count": 2}
            ]}
        ]});
        for slot in 0..2 {
            let langs = bound_langs_of(&[], &detail, &[], "v-zh", Some(slot));
            assert!(
                langs.iter().any(|l| lang_code_of(l) == "en"),
                "slot {slot} pairs into the representative: {langs:?}"
            );
        }
        for slot in 2..4 {
            let langs = bound_langs_of(&[], &detail, &[], "v-zh", Some(slot));
            assert!(
                !langs.iter().any(|l| lang_code_of(l) == "en"),
                "slot {slot} is past the representative: {langs:?}"
            );
        }
    }

    #[test]
    fn page_face_missing_mark_vetoes_the_derived_label() {
        // Page 2 (slot 1) is marked missing toward English:
        // the switch reads it as missing there and the #105
        // count skips it, so the derived label must not
        // appear on that page either — while the unmarked
        // pages keep theirs.
        let detail = absorbed_block_detail();
        let bindings = vec![json!({
            "id": "m",
            "from_version_id": "v-zh",
            "from_slot": 1,
            "to_version_id": "v-en",
            "to_slot": -1,
            "kind": "missing",
            "lang": "en"
        })];
        let marked = bound_langs_of(&bindings, &detail, &[], "v-zh", Some(1));
        assert!(
            !marked.iter().any(|l| lang_code_of(l) == "en"),
            "the marked page wears no derived label: {marked:?}"
        );
        let plain = bound_langs_of(&bindings, &detail, &[], "v-zh", Some(0));
        assert!(
            plain.iter().any(|l| lang_code_of(l) == "en"),
            "the unmarked page keeps its derived label: {plain:?}"
        );
    }

    #[test]
    fn page_face_row_and_derivation_do_not_double_a_label() {
        // An explicit row (the #105 click) and the
        // derivation name the same language for the same
        // page: the label set still holds it exactly once.
        let detail = absorbed_block_detail();
        let bindings = vec![json!({
            "id": "b",
            "from_version_id": "v-zh",
            "from_slot": 0,
            "to_version_id": "v-en",
            "to_slot": 0,
            "lang": "en"
        })];
        let langs = bound_langs_of(&bindings, &detail, &[], "v-zh", Some(0));
        assert_eq!(
            langs.iter().filter(|l| lang_code_of(l) == "en").count(),
            1,
            "row + derivation must not double the label: {langs:?}"
        );
    }
}
