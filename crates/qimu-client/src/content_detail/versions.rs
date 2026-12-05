use super::*;

// 版本/形态只读模型：detail 载荷的版本行、页访问器与语言助手。

#[derive(Clone)]
pub(crate) struct UnitVersion {
    pub rendition_id: String,
    pub form: String,
    pub lang: String,
    pub version: Value,
}

impl UnitVersion {
    fn label(&self) -> String {
        format!(
            "{} · {} · v{}",
            self.form,
            self.lang,
            s(&self.version, "semver")
        )
    }
}

/// One rendition of the detail payload, governance fields
/// included: the numbered versions in payload (semver) order,
/// the unnumbered working draft riding its own field, the
/// user-arranged line order, and the version-use marker.
#[derive(Clone)]
pub(crate) struct RendRow {
    pub(crate) rendition_id: String,
    pub(crate) form: String,
    pub(crate) lang: String,
    pub(crate) versions: Vec<Value>,
    pub(crate) working: Option<Value>,
    pub(crate) latest: Option<Value>,
    pub(crate) line_order: Vec<String>,
    pub(crate) use_sel: Option<String>,
}

pub(crate) fn rendition_rows(detail: &Value) -> Vec<RendRow> {
    detail
        .get("renditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            let rendition = row.get("rendition").cloned().unwrap_or(Value::Null);
            RendRow {
                rendition_id: s(&rendition, "id"),
                form: s(&rendition, "form"),
                lang: s(&rendition, "lang"),
                versions: row
                    .get("versions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                working: row
                    .get("working")
                    .filter(|w| w.is_object())
                    .cloned(),
                latest: row
                    .get("latest")
                    .filter(|w| w.is_object())
                    .cloned(),
                line_order: row
                    .get("line_order")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                use_sel: row
                    .get("use_sel")
                    .and_then(Value::as_str)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string),
            }
        })
        .collect()
}

/// The version of one rendition row that is IN USE, by
/// the three-key derivation (user ruling 2026-12-03),
/// lexicographic over the row's PUBLISHED versions:
/// ① language first — the highest-priority language
/// present among the `normal` versions wins (priority =
/// `order_codes`, the global language list's order; a
/// version's language is its effective one,
/// `version_own_lang` — the core's `binding_lang_of`
/// caliber);
/// ② the user's explicit use marker (`use_sel`, set by
/// the line's use button) — but only when it names a
/// published version OF that top language (ruling 甲: a
/// marker naming another language's version does not
/// reach across languages; the marker itself is never
/// rewritten, and it takes effect when its language
/// becomes the row's top language);
/// ③ the highest number — the payload's order is
/// semver-descending, so the first `normal` version of
/// the top language is its head (with no effective
/// marker, a newer same-language publication is followed
/// automatically — the standing behavior, preserved
/// within a language).
/// None when the row has nothing published. A marker
/// naming no version of the row (stale), or a version
/// that is not currently published (a draft, a recalled
/// version), counts as no marker — the #30 cover's
/// standing gate, now the one caliber on every face.
pub(crate) fn row_using_version(row: &RendRow, order_codes: &[String]) -> Option<Value> {
    let eff = |v: &Value| lang_code_of(&version_own_lang(v, &row.lang));
    let rank = |code: &str| {
        order_codes
            .iter()
            .position(|c| c == code)
            .unwrap_or(usize::MAX)
    };
    let mut top: Option<(usize, String)> = None;
    for v in row.versions.iter().filter(|v| s(v, "status") == "normal") {
        let code = eff(v);
        let r = rank(&code);
        if top.as_ref().is_none_or(|(tr, _)| r < *tr) {
            top = Some((r, code));
        }
    }
    let (_, top_code) = top?;
    // Keys ② and ③ are the top language's group
    // representative — one function, so the segctl landing
    // and the in-use derivation can never drift apart.
    row_lang_group_rep(row, &top_code)
}

/// The version of a whole MODULE that is IN USE (user
/// ruling 2026-12-05 16:06): the three-key derivation of
/// row_using_version, lifted from the rendition row to
/// the module — in-use is module-global and unique,
/// however many language lines the module holds:
/// ① the highest-priority language present among ALL
/// rows' published versions; ② any row's use marker
/// naming a published version of that language (the
/// marker is per-row storage, but the pick it names is
/// the module's one in-use version); ③ the highest
/// number among that language's published versions
/// across the rows (payload order is per-row, so the
/// number decides, the newer row on a tie). None when
/// the module has nothing published.
pub(crate) fn unit_using_version(rows: &[RendRow], order_codes: &[String]) -> Option<Value> {
    let rank = |code: &str| {
        order_codes
            .iter()
            .position(|c| c == code)
            .unwrap_or(usize::MAX)
    };
    let mut top: Option<(usize, String)> = None;
    for row in rows {
        for v in row.versions.iter().filter(|v| s(v, "status") == "normal") {
            let code = lang_code_of(&version_own_lang(v, &row.lang));
            let r = rank(&code);
            if top.as_ref().is_none_or(|(tr, _)| r < *tr) {
                top = Some((r, code));
            }
        }
    }
    let (_, top_code) = top?;
    for row in rows {
        if let Some(sel) = &row.use_sel {
            if let Some(v) = row.versions.iter().find(|v| {
                s(v, "id") == *sel
                    && s(v, "status") == "normal"
                    && lang_code_of(&version_own_lang(v, &row.lang)) == top_code
            }) {
                return Some(v.clone());
            }
        }
    }
    let parse = |v: &Value| {
        qimu_core::semver::SemVer::parse(&s(v, "semver"))
            .unwrap_or(qimu_core::semver::SemVer::new(0, 0, 0))
    };
    let mut best: Option<&Value> = None;
    for row in rows {
        for v in row.versions.iter().filter(|v| {
            s(v, "status") == "normal"
                && lang_code_of(&version_own_lang(v, &row.lang)) == top_code
        }) {
            let wins = match best {
                None => true,
                Some(b) => {
                    parse(v).cmp(&parse(b)).then_with(|| {
                        i(v, "created_ms").cmp(&i(b, "created_ms"))
                    }) == std::cmp::Ordering::Greater
                }
            };
            if wins {
                best = Some(v);
            }
        }
    }
    best.cloned()
}

/// The version the #101 page wall shows for one rendition
/// row (user ruling 2026-12-01: the wall follows the
/// version IN USE in the version line, not the newest):
/// the working draft while one exists — it is the edit
/// head, and a governed wall edit (drag, paste) lands in
/// it, so the wall must follow it or the edit would read
/// as lost — else the in-use version (row_using_version),
/// else the latest version, the last resort for a line
/// with nothing published and no draft.
pub(crate) fn row_shown_version(row: &RendRow, order_codes: &[String]) -> Option<Value> {
    row.working
        .clone()
        .or_else(|| row_using_version(row, order_codes))
        .or_else(|| row.latest.clone())
}

/// row_shown_version under a language-group pin (the
/// segctl landing, see UnitState::wall_lang_pin): the
/// pinned version when it belongs to the row — except that
/// a working draft of the PINNED language still wins, as
/// that group's own edit head (the standing rule that a
/// governed wall edit must never read as lost applies
/// within the group being viewed). A pin naming no version
/// of the row lapses to the plain chain.
pub(crate) fn row_shown_version_pinned(
    row: &RendRow,
    pin: Option<&str>,
    order_codes: &[String],
) -> Option<Value> {
    if let Some(pin_id) = pin {
        if let Some(pinned) = row
            .working
            .iter()
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == pin_id)
        {
            if let Some(w) = &row.working {
                if s(w, "id") != pin_id
                    && lang_code_of(&version_own_lang(w, &row.lang))
                        == lang_code_of(&version_own_lang(pinned, &row.lang))
                {
                    return Some(w.clone());
                }
            }
            return Some(pinned.clone());
        }
    }
    row_shown_version(row, order_codes)
}

/// The frame's language-group pin for the shown
/// derivation.
pub(super) fn wall_lang_pin_of(st: &UnitState) -> Option<&str> {
    st.wall_lang_pin.as_deref()
}

/// The version the #101 page wall shows: the selected
/// rendition's row_shown_version — unit_101_body's
/// derivation, shared with the paste landing so the two can
/// never disagree about which sequence a paste enters.
pub(crate) fn unit_wall_shown_version(st: &UnitState, order_codes: &[String]) -> Option<Value> {
    let rows = rendition_rows(&st.detail);
    let row = st
        .selected_rendition
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
        .or_else(|| rows.first())?;
    row_shown_version_pinned(row, wall_lang_pin_of(st), order_codes)
}

/// The language the unit detail currently SHOWS
/// (names-by-language, user ruling 2026-12-04): the shown
/// version's own language, derived exactly as the body
/// derives its shown version (unit_wall_shown_version's
/// chain), the row's birth language standing in while the
/// version's stamp is empty. Empty when the payload
/// carries no version at all — callers then resolve and
/// rename without a language context.
pub(crate) fn unit_shown_lang(st: &UnitState, order_codes: &[String]) -> String {
    let rows = rendition_rows(&st.detail);
    let Some(row) = st
        .selected_rendition
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
        .or_else(|| rows.first())
    else {
        return String::new();
    };
    match row_shown_version_pinned(row, wall_lang_pin_of(st), order_codes) {
        Some(v) => version_own_lang(&v, &row.lang),
        None => row.lang.clone(),
    }
}

/// The history line's display order for one rendition. When
/// the user has arranged the line (any version carries a
/// line_pos), the payload's `line_order` rules as-is. Otherwise
/// the standing ruling applies: drafts first (stable), then
/// the payload's semver order.
pub(crate) fn display_versions(row: &RendRow) -> Vec<Value> {
    let arranged = row
        .versions
        .iter()
        .any(|v| v.get("line_pos").is_some_and(|x| !x.is_null()));
    if arranged {
        let mut out: Vec<Value> = row
            .line_order
            .iter()
            .filter_map(|id| row.versions.iter().find(|v| s(v, "id") == *id).cloned())
            .collect();
        for v in &row.versions {
            if !out.iter().any(|o| s(o, "id") == s(v, "id")) {
                out.push(v.clone());
            }
        }
        out
    } else {
        let mut out: Vec<Value> = row
            .versions
            .iter()
            .filter(|v| s(v, "status") == "draft")
            .cloned()
            .collect();
        out.extend(
            row.versions
                .iter()
                .filter(|v| s(v, "status") != "draft")
                .cloned(),
        );
        out
    }
}

pub(crate) fn unit_versions(detail: &Value) -> Vec<UnitVersion> {
    rendition_rows(detail)
        .into_iter()
        .flat_map(|row| {
            row.versions
                .into_iter()
                .map(|version| {
                    // The version's OWN language (per-version
                    // model, user ruling 2026-12-03); the
                    // row's birth language stands in while the
                    // version's stamp is empty.
                    let lang = version_own_lang(&version, &row.lang);
                    UnitVersion {
                        rendition_id: row.rendition_id.clone(),
                        form: row.form.clone(),
                        lang,
                        version,
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A version's own language in raw stored form: the
/// version's stamped `lang` (language lives on the version,
/// user ruling 2026-12-03), the owning row's birth language
/// standing in while the stamp is empty (the fallback chain
/// of the per-version model). Callers that compare languages
/// normalize with `lang_code_of`.
pub(super) fn version_own_lang(version: &Value, row_lang: &str) -> String {
    let own = s(version, "lang");
    if own.is_empty() {
        row_lang.to_string()
    } else {
        own
    }
}

/// The language (code form) of one version in a unit detail
/// payload — the version's OWN language: every page of that
/// version carries it (language marking lives on the
/// version, user ruling 2026-12-03). An unset language is
/// Chinese by the standing default. None when the payload
/// does not carry the version at all: the merge-by-language
/// split (user ruling 2026-12-02) is only ever decided on a
/// positively-known language, so an unresolved version
/// falls through to the standing merge path, which speaks
/// for itself.
pub(crate) fn detail_version_lang(detail: &Value, version_id: &str) -> Option<String> {
    let rows = rendition_rows(detail);
    for row in &rows {
        let hit = row
            .working
            .iter()
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == version_id);
        if let Some(version) = hit {
            let code = lang_code_of(&version_own_lang(version, &row.lang));
            return Some(if code.is_empty() {
                "zh".to_string()
            } else {
                code
            });
        }
    }
    None
}

/// The representative version of one language group inside
/// a row (per-version language model): the row's use-marked
/// version when it belongs to the group AND is published,
/// else the group's first published (normal) version in
/// payload order. None when the group holds no published
/// version. This is the per-group half of the three-key
/// derivation (row_using_version is exactly this rep for
/// the row's top-priority language); the marker gate —
/// published only — is the one caliber on every face
/// since the three-key ruling (2026-12-03), the same gate
/// the #30 cover always had.
pub(super) fn row_lang_group_rep(row: &RendRow, code: &str) -> Option<Value> {
    let in_group = |v: &Value| {
        lang_code_of(&version_own_lang(v, &row.lang)) == code
    };
    if let Some(sel) = &row.use_sel {
        if let Some(v) = row.versions.iter().find(|v| {
            s(v, "id") == *sel && in_group(v) && s(v, "status") == "normal"
        }) {
            return Some(v.clone());
        }
    }
    row.versions
        .iter()
        .find(|v| in_group(v) && s(v, "status") == "normal")
        .cloned()
}

/// Whether a row holds any version — the working draft
/// included — of a language (per-version language model).
pub(super) fn row_has_lang(row: &RendRow, code: &str) -> bool {
    row.working
        .iter()
        .chain(row.versions.iter())
        .any(|v| lang_code_of(&version_own_lang(v, &row.lang)) == code)
}

/// The page entity ids of one version in a unit detail
/// payload, in sequence order; None when the payload does
/// not carry the version.
pub(crate) fn detail_version_page_ids(detail: &Value, version_id: &str) -> Option<Vec<String>> {
    let rows = rendition_rows(detail);
    for row in &rows {
        if let Some(w) = &row.working {
            if s(w, "id") == version_id {
                return Some(version_page_ids(w));
            }
        }
        for v in &row.versions {
            if s(v, "id") == version_id {
                return Some(version_page_ids(v));
            }
        }
    }
    None
}

/// The version a version seam's bindings anchor to (the
/// merge-by-language split at a seam): the seam birth's own
/// base resolution (paste_into_unit_version_seam, kept in
/// step) — the version displayed at the seat; at the tail
/// seat, where the birth's base is None, the line's last
/// displayed version is the seam's neighbour and anchors.
pub(crate) fn seam_anchor_version(
    detail: &Value,
    rendition_id: &str,
    seat: usize,
) -> Option<(String, Vec<String>)> {
    let rows = rendition_rows(detail);
    let row = rows.iter().find(|r| r.rendition_id == rendition_id)?;
    let versions = display_versions(row);
    if versions.is_empty() {
        return None;
    }
    let seat = seat.min(versions.len());
    let base = versions.get(seat).or_else(|| versions.last())?;
    Some((s(base, "id"), version_page_ids(base)))
}

/// Where a deferred cut's language-split bindings anchor
/// (user ruling 2026-12-02): the base version of a pinned
/// version seam, or one named version (the selected version
/// card / the shown version of the page landing).
pub(crate) enum CutBindAnchor {
    Seam { rendition_id: String, seat: usize },
    Version { version_id: String },
}

/// What a copy gesture's language split leaves for the
/// standing paste landing (user ruling 2026-12-02
/// 23:28): the fragment indices that still land through
/// the standing path (the anchor language's own pages),
/// and the spoken line for the pages that bound instead.
/// `halt` marks a spoken total failure (no binding could
/// be written): the gesture stops there, exactly like a
/// refused cut split — nothing pastes, and nothing merges
/// into the page wall in silence either.
pub(crate) struct CopySplitRest {
    pub(super) same_indices: Vec<usize>,
    pub(super) note: String,
    pub(super) halt: bool,
}

/// Resolve which rendition version is active for the bottom-bar play /
/// view actions when #101 is open:
/// - selected working card -> `row.working.or(row.latest)`
/// - selected numbered card -> that version in the active rendition
/// - default (wall head) -> the row's SHOWN version
///   (row_shown_version: the working draft, else the
///   version IN USE by the three-key derivation, else
///   the latest) — the default used to read the latest
///   outright, which diverged from the wall whenever a
///   use marker pinned an older version or the priority
///   crowned another language (the #31 in-use check,
///   user ruling 2026-12-05 16:06); the explicit
///   selection branches above stay, as deliberate
///   inspection of a named card.
/// Returns `(version_obj, show_version_tag_in_title)`.
pub(crate) fn resolve_unit_bar_version(
    st: &UnitState,
    order_codes: &[String],
) -> Option<(UnitVersion, bool)> {
    let rows = rendition_rows(&st.detail);
    let row = st
        .selected_rendition
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
        .or_else(|| rows.first())?;
    let latest_id = row.latest.as_ref().map(|v| s(v, "id")).unwrap_or_default();
    let (version, non_latest) = if st.selected_working_card {
        let v = row.working.clone().or_else(|| row.latest.clone())?;
        let differs = row.working.is_some() && s(&v, "id") != latest_id;
        (v, differs)
    } else if let Some(vid) = &st.selected_version {
        let v = row
            .working
            .iter()
            .chain(row.versions.iter())
            .find(|v| s(v, "id") == *vid)
            .cloned()
            .or_else(|| row.working.clone())
            .or_else(|| row.latest.clone())?;
        let differs = s(&v, "id") != latest_id;
        (v, differs)
    } else {
        let v = row_shown_version(row, order_codes)?;
        let differs = s(&v, "id") != latest_id;
        (v, differs)
    };
    // The version's OWN language (per-version model, user
    // ruling 2026-12-03); the row's birth language stands in
    // while the version's stamp is empty.
    let lang = version_own_lang(&version, &row.lang);
    Some((
        UnitVersion {
            rendition_id: row.rendition_id.clone(),
            form: row.form.clone(),
            lang,
            version,
        },
        non_latest,
    ))
}

/// The #101 share resolution (user ruling 2026-11-30):
/// a selected page shares that page of the wall's SHOWN
/// version — the selected rendition's row_shown_version,
/// the version st.selected_page indexes (unit_101_body's
/// shown version; a version-card pick clears the page
/// selection, so the two never disagree) — and with no
/// page selected the share takes the bar version whole:
/// resolve_unit_bar_version's pick (a selected history
/// card when one is picked, else the working head),
/// with its non-latest flag for the caller's title.
pub(crate) fn resolve_unit_share(
    st: &UnitState,
    order_codes: &[String],
) -> Option<(Value, Option<usize>, bool)> {
    if let Some(slot) = st.selected_page {
        let rows = rendition_rows(&st.detail);
        let row = st
            .selected_rendition
            .as_ref()
            .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
            .or_else(|| rows.first())?;
        let shown = row_shown_version(row, order_codes)?;
        if slot < i(&shown, "page_count").max(0) as usize {
            return Some((shown, Some(slot), false));
        }
    }
    let (t, non_latest) = resolve_unit_bar_version(st, order_codes)?;
    Some((t.version, None, non_latest))
}

/// Resolve the selected history version (or live working draft) as a
/// delete target for the bottom-bar trash button.
pub(crate) fn selected_version_delete_target(st: &UnitState) -> Option<(String, String)> {
    let rows = rendition_rows(&st.detail);
    let row = st
        .selected_rendition
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
        .or_else(|| rows.first())?;
    if st.selected_working_card {
        let w = row.working.as_ref()?;
        let id = s(w, "id");
        if id.is_empty() {
            return None;
        }
        return Some((id, "未定号草稿".to_string()));
    }
    let vid = st.selected_version.as_ref()?;
    let ver = row
        .working
        .iter()
        .chain(row.versions.iter())
        .find(|v| s(v, "id") == *vid)?;
    let label = if s(ver, "status") == "working" || s(ver, "semver").is_empty() {
        "未定号草稿".to_string()
    } else {
        format!("v{}", s(ver, "semver"))
    };
    Some((vid.clone(), label))
}

/// The rendition's working head as the payload assembly
/// resolved it (core latest_version): the first version that
/// is neither recalled, rejected nor the working draft.
pub(crate) fn latest_version(row: &Value) -> Option<Value> {
    row.get("versions")
        .and_then(Value::as_array)?
        .iter()
        .find(|version| {
            !matches!(
                s(version, "status").as_str(),
                "recalled" | "rejected" | "working"
            )
        })
        .or_else(|| row.get("versions").and_then(Value::as_array)?.first())
        .cloned()
}

pub(crate) fn page_title(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| format!("第 {} 页", slot + 1))
}

/// The page's one-line content summary (the prototype's `d`,
/// carried on the version's page rows since the R3 data line).
/// Empty for pages imported before the field existed — callers
/// present that as the prototype's empty state, never a
/// stand-in text.
pub(crate) fn page_desc(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "desc"))
        .unwrap_or_default()
}

/// The page entity id at a slot of a version row — the
/// pending-cut ghost-wash query is entity-keyed (watchfix
/// 2026-12-02): slots move on reorder, entity ids do not.
/// Empty when the slot has no page row.
pub(crate) fn page_id_at(version: &Value, slot: usize) -> String {
    version
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| pages.get(slot))
        .map(|page| s(page, "id"))
        .unwrap_or_default()
}

/// Cap a desc for a single-line painted slot (bind candidate,
/// #406 badge): the data keeps the full line; only the painted
/// copy is cut, with an ellipsis marking the cut.
pub(crate) fn desc_line(desc: &str, max_chars: usize) -> String {
    if desc.chars().count() <= max_chars {
        return desc.to_string();
    }
    let cut: String = desc.chars().take(max_chars).collect();
    format!("{}…", cut.trim_end())
}

/// The light view's bind head names the target language
/// (prototype .lb-bind-head: 英语）, not its code.
/// i18n wiring boundary: only the preset system names
/// below are UI text and go through `tr`; the fallback arm
/// renders an unrecognized code (custom language names are
/// their own code) as data, exactly as before.
pub(crate) fn lang_display_name(code: &str) -> String {
    match code {
        "en" => tr("英语").to_string(),
        "zh" => tr("中文").to_string(),
        "ja" => tr("日语").to_string(),
        "bi" => tr("双语").to_string(),
        other => other.to_uppercase(),
    }
}

/// The rendition code a content-language NAME addresses
/// (language module D2, user ruling 2026-12-01): the preset
/// names carry real codes, any custom name is its own code —
/// the same table the server's `lang_code_of`
/// (qimu-server routes_ai.rs) and the local dispatcher's
/// languages route use, kept in step by hand. The settings
/// list stores names; codes are always derived, never stored.
/// Language priority resolution (user ruling 2026-12-02):
/// given the global language list's codes IN LIST ORDER and
/// the languages one block / page owns (raw stored strings,
/// normalized here), the first listed language the owner
/// actually has — list position 1 is the primary language,
/// and display selection everywhere walks the list from the
/// top. None when the owner holds none of the listed
/// languages: callers then keep their standing default (the
/// lead rendition / the page's own language).
pub(crate) fn resolve_priority_lang(order_codes: &[String], owned: &[String]) -> Option<String> {
    let owned_codes: Vec<String> = owned.iter().map(|l| lang_code_of(l)).collect();
    order_codes
        .iter()
        .find(|code| owned_codes.iter().any(|o| o == *code))
        .cloned()
}

pub(crate) fn lang_code_of(name: &str) -> String {
    match name.trim() {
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

pub(crate) fn page_note(version: &Value, slot: usize) -> String {
    version
        .get("scripts")
        .and_then(Value::as_array)
        .and_then(|scripts| scripts.get(slot))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

