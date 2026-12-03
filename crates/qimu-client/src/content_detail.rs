use super::*;

use crate::content_history::{HistAddPress, VH_TAG_H};

// ----------------------------------------------------------------
// #101 模块详情页 — rebuild2 (user order 2026-11-25 21:09/21:22:
// 推倒重构 + 发布治理数据模型一起建). Written field-by-field
// from the extracted spec (~/workspace/qimu-101-spec2/SPEC.md;
// prototype 启幕原型-内容索引页.html, renderDetail @2589) with
// DIFFERENCES.md as the acceptance list; the previous page's
// code served only as the data-wiring reference.
//
// Page skeleton (SPEC §1): header (title + intro + hint +
// status badges) → thumbnails wall (rendition segctl, bind bar,
// bind panel directly after) → embedded blocks → history (the
// unnumbered working-draft card, then ONE line of version
// cards for the shown rendition). The wall always shows the
// rendition's working head (the unnumbered draft when one
// exists, else the latest version); history cards only SELECT
// — the bottom-bar views open the selection (user rulings
// 2026-11-25). The three client-only sections the old page
// carried below the body (AI 翻译 / 逐页讲稿编辑 / 发布新版本）
// are not part of this page; their whereabouts are recorded
// in the rebuild2 REPORT §四.
// ----------------------------------------------------------------

#[derive(Clone)]
pub(super) struct UnitVersion {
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
pub(super) struct RendRow {
    pub(super) rendition_id: String,
    pub(super) form: String,
    pub(super) lang: String,
    pub(super) versions: Vec<Value>,
    pub(super) working: Option<Value>,
    pub(super) latest: Option<Value>,
    pub(super) line_order: Vec<String>,
    pub(super) use_sel: Option<String>,
}

pub(super) fn rendition_rows(detail: &Value) -> Vec<RendRow> {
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
pub(super) fn row_using_version(row: &RendRow, order_codes: &[String]) -> Option<Value> {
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

/// The version the #101 page wall shows for one rendition
/// row (user ruling 2026-12-01: the wall follows the
/// version IN USE in the version line, not the newest):
/// the working draft while one exists — it is the edit
/// head, and a governed wall edit (drag, paste) lands in
/// it, so the wall must follow it or the edit would read
/// as lost — else the in-use version (row_using_version),
/// else the latest version, the last resort for a line
/// with nothing published and no draft.
pub(super) fn row_shown_version(row: &RendRow, order_codes: &[String]) -> Option<Value> {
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
pub(super) fn row_shown_version_pinned(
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
/// derivation: suppressed while a per-page bind pick is
/// live on the frame — the pick pins the wall to its own
/// target line, and the switch stands down for its whole
/// run (the same dormancy the segctl render gate keeps).
fn wall_lang_pin_of(st: &UnitState) -> Option<&str> {
    if st.bind_pick.is_some() {
        None
    } else {
        st.wall_lang_pin.as_deref()
    }
}

/// The version the #101 page wall shows: the selected
/// rendition's row_shown_version — unit_101_body's
/// derivation, shared with the paste landing so the two can
/// never disagree about which sequence a paste enters.
pub(super) fn unit_wall_shown_version(st: &UnitState, order_codes: &[String]) -> Option<Value> {
    let rows = rendition_rows(&st.detail);
    let row = st
        .selected_rendition
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
        .or_else(|| rows.first())?;
    row_shown_version_pinned(row, wall_lang_pin_of(st), order_codes)
}

/// The history line's display order for one rendition. When
/// the user has arranged the line (any version carries a
/// line_pos), the payload's `line_order` rules as-is. Otherwise
/// the standing ruling applies: drafts first (stable), then
/// the payload's semver order.
pub(super) fn display_versions(row: &RendRow) -> Vec<Value> {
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

pub(super) fn unit_versions(detail: &Value) -> Vec<UnitVersion> {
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
fn version_own_lang(version: &Value, row_lang: &str) -> String {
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
pub(super) fn detail_version_lang(detail: &Value, version_id: &str) -> Option<String> {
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
fn row_lang_group_rep(row: &RendRow, code: &str) -> Option<Value> {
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
fn row_has_lang(row: &RendRow, code: &str) -> bool {
    row.working
        .iter()
        .chain(row.versions.iter())
        .any(|v| lang_code_of(&version_own_lang(v, &row.lang)) == code)
}

/// The page entity ids of one version in a unit detail
/// payload, in sequence order; None when the payload does
/// not carry the version.
pub(super) fn detail_version_page_ids(detail: &Value, version_id: &str) -> Option<Vec<String>> {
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
pub(super) fn seam_anchor_version(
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
pub(super) enum CutBindAnchor {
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
pub(super) struct CopySplitRest {
    same_indices: Vec<usize>,
    note: String,
    halt: bool,
}

/// Resolve which rendition version is active for the bottom-bar play /
/// view actions when #101 is open:
/// - selected working card -> `row.working.or(row.latest)`
/// - selected numbered card -> that version in the active rendition
/// - default (wall head) -> `row.working.or(row.latest)`
/// Returns `(version_obj, show_version_tag_in_title)`.
pub(super) fn resolve_unit_bar_version(st: &UnitState) -> Option<(UnitVersion, bool)> {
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
        let v = row.working.clone().or_else(|| row.latest.clone())?;
        let differs = row.working.is_some() && s(&v, "id") != latest_id;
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
pub(super) fn resolve_unit_share(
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
    let (t, non_latest) = resolve_unit_bar_version(st)?;
    Some((t.version, None, non_latest))
}

/// Resolve the selected history version (or live working draft) as a
/// delete target for the bottom-bar trash button.
pub(super) fn selected_version_delete_target(st: &UnitState) -> Option<(String, String)> {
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
pub(super) fn latest_version(row: &Value) -> Option<Value> {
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

pub(super) fn page_title(version: &Value, slot: usize) -> String {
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
pub(super) fn page_desc(version: &Value, slot: usize) -> String {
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
pub(super) fn page_id_at(version: &Value, slot: usize) -> String {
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
pub(super) fn desc_line(desc: &str, max_chars: usize) -> String {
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
pub(super) fn lang_display_name(code: &str) -> String {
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
pub(super) fn resolve_priority_lang(order_codes: &[String], owned: &[String]) -> Option<String> {
    let owned_codes: Vec<String> = owned.iter().map(|l| lang_code_of(l)).collect();
    order_codes
        .iter()
        .find(|code| owned_codes.iter().any(|o| o == *code))
        .cloned()
}

pub(super) fn lang_code_of(name: &str) -> String {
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

pub(super) fn page_note(version: &Value, slot: usize) -> String {
    version
        .get("scripts")
        .and_then(Value::as_array)
        .and_then(|scripts| scripts.get(slot))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Seed the notes view's buffers from the bar version's
/// full scripts array (page_note per slot). Buffers already
/// seeded for this version at this page count are kept: a
/// failed commit leaves them in place, and re-entering the
/// view must show the unsaved text, not the stale array.
pub(super) fn seed_unit_notes(st: &mut UnitState) {
    let Some((uv, _)) = resolve_unit_bar_version(st) else {
        return;
    };
    let vid = s(&uv.version, "id");
    let page_count = i(&uv.version, "page_count").max(0) as usize;
    if st.scripts_for.as_deref() == Some(vid.as_str()) && st.scripts_edit.len() == page_count {
        return;
    }
    st.scripts_edit = (0..page_count)
        .map(|slot| page_note(&uv.version, slot))
        .collect();
    st.scripts_for = Some(vid);
}

/// The notes view's commit payload: the version's FULL
/// scripts array with the edited slots folded in (the
/// standing in-place save shape — a partial array would
/// blank scripts this view never loaded). None when the
/// buffers match the stored array (nothing to save) or the
/// view is not seeded. The middle element is the unfolded
/// base (the detail's stored array, page-count padded):
/// the phase-2 merged save (content_light's
/// put_scripts_merged) diffs folded-vs-base to learn which
/// slots this view actually edited, so it can lay only
/// those over the library's live array.
pub(super) fn unit_notes_payload(
    st: &UnitState,
) -> Option<(String, Vec<Value>, Vec<Value>)> {
    let vid = st.scripts_for.clone()?;
    let version = find_version(&st.detail, &vid)?;
    let mut scripts: Vec<Value> = version
        .get("scripts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let page_count = i(version, "page_count").max(0) as usize;
    if scripts.len() < page_count {
        scripts.resize(page_count, Value::String(String::new()));
    }
    let base = scripts.clone();
    let mut changed = false;
    for (slot, text) in st.scripts_edit.iter().enumerate() {
        if slot >= scripts.len() {
            break;
        }
        if scripts[slot].as_str() != Some(text.as_str()) {
            scripts[slot] = Value::String(text.clone());
            changed = true;
        }
    }
    changed.then_some((vid, base, scripts))
}

/// The text one notes-view row's note box displays (the
/// #212 present_row_shown derivation, converged here by
/// the all-notes ruling, user 2026-12-01): in org mode on
/// the mine track, the personal note — the live mine
/// buffer while one exists, else the stored personal
/// note, else the official buffer as its not-yet-saved
/// base; everywhere else the official buffer itself (the
/// buffers are this view's working state; the stored
/// array they fold into lives in the detail payload).
pub(super) fn unit_note_shown(st: &UnitState, slot: usize, org_on: bool) -> String {
    if org_on {
        if let Some(vid) = st.scripts_for.as_deref() {
            if let Some(t) = st.notes_tracks.get(&(vid.to_string(), slot)) {
                if t.mine {
                    return st
                        .notes_mine_edit
                        .get(&slot)
                        .cloned()
                        .or_else(|| t.my_note.clone())
                        .unwrap_or_else(|| {
                            st.scripts_edit
                                .get(slot)
                                .cloned()
                                .unwrap_or_default()
                        });
                }
            }
        }
    }
    st.scripts_edit.get(slot).cloned().unwrap_or_default()
}

/// Settle one row's personal-track buffer (org dual-track):
/// it files to the local client-settings KV and the row's
/// track state follows. A personal note never rides the
/// official fold (unit_notes_payload folds scripts_edit
/// wholesale), so every commit path settles the mine
/// buffer through here first.
pub(super) fn settle_unit_mine_edit(st: &mut UnitState, slot: usize) {
    let Some(vid) = st.scripts_for.clone() else {
        return;
    };
    if !st
        .notes_tracks
        .get(&(vid.clone(), slot))
        .is_some_and(|t| t.mine)
    {
        return;
    }
    let text = st
        .notes_mine_edit
        .get(&slot)
        .cloned()
        .unwrap_or_default();
    store_my_note(&vid, slot, &text);
    if let Some(t) = st.notes_tracks.get_mut(&(vid, slot)) {
        t.my_note = if text.is_empty() { None } else { Some(text) };
    }
}

/// The formalize bump for a draft of the detail's unit,
/// shared by both draft forms' formalize paths (drafts
/// are unnumbered since 2026-12-03, so one rule serves
/// both): "major" when the rendition line holding the
/// version carries no numbered (published) version yet —
/// the publish then bases on 0.0.0 and lands at 1.0.0,
/// the receiving-birth precedent — else "minor", the
/// publish dialog's default. (The working form's finder
/// used to read the row's version list for emptiness;
/// with drafts unnumbered, "no published row on the
/// line" is the same statement in the new model.)
fn formalize_bump(detail: &Value, version_id: &str) -> &'static str {
    rendition_rows(detail)
        .iter()
        .find(|r| {
            r.working
                .as_ref()
                .is_some_and(|w| s(w, "id") == version_id)
                || r.versions.iter().any(|v| s(v, "id") == version_id)
        })
        .map(|r| {
            if r.versions.iter().any(|v| s(v, "status") == "normal") {
                "minor"
            } else {
                "major"
            }
        })
        .unwrap_or("minor")
}

/// One version object inside a detail payload, wherever it
/// rides: a rendition's numbered versions, its working
/// draft, or its latest pointer (the same version can ride
/// several of these at once).
fn find_version<'a>(detail: &'a Value, vid: &str) -> Option<&'a Value> {
    let rows = detail.get("renditions")?.as_array()?;
    for row in rows {
        if let Some(versions) = row.get("versions").and_then(Value::as_array) {
            if let Some(v) = versions.iter().find(|v| s(v, "id") == vid) {
                return Some(v);
            }
        }
        for key in ["working", "latest"] {
            if let Some(v) = row.get(key).filter(|w| w.is_object()) {
                if s(v, "id") == vid {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Write a saved scripts array back into every occurrence
/// of the version in the detail payload, so the detail the
/// user returns to (and a later notes seeding) reads the
/// saved text without a reload.
pub(super) fn set_version_scripts(detail: &mut Value, vid: &str, scripts: &[Value]) {
    let Some(rows) = detail.get_mut("renditions").and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows.iter_mut() {
        if let Some(versions) = row.get_mut("versions").and_then(Value::as_array_mut) {
            for v in versions.iter_mut() {
                if s(v, "id") == vid {
                    v["scripts"] = Value::Array(scripts.to_vec());
                }
            }
        }
        for key in ["working", "latest"] {
            let hit = row
                .get(key)
                .is_some_and(|v| v.is_object() && s(v, "id") == vid);
            if hit {
                row[key]["scripts"] = Value::Array(scripts.to_vec());
            }
        }
    }
}

/// The client-settings key of one page's personal note
/// (#406 dual-track, user ruling 2026-11-30): personal
/// notes live ONLY in the local client-settings KV — never
/// on the server — keyed by (version, slot).
pub(super) fn my_note_key(version_id: &str, slot: usize) -> String {
    format!("my_note:{version_id}:{slot}")
}

pub(super) fn load_my_note(version_id: &str, slot: usize) -> Option<String> {
    client_settings()
        .get(&my_note_key(version_id, slot))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Store a personal note; an empty text removes the key
/// (the save_client_settings patch semantics: null deletes),
/// which is the ruling's "saving empty deletes the note".
pub(super) fn store_my_note(version_id: &str, slot: usize, text: &str) {
    let mut patch = serde_json::Map::new();
    patch.insert(
        my_note_key(version_id, slot),
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text.to_string())
        },
    );
    save_client_settings(Value::Object(patch));
}

/// Deferred outcomes of one frame's wall/panel/history drawing.
/// The draw closures borrow the thumbnail cache through `self`,
/// so every store-touching follow-up is collected and executed
/// after the section has been drawn.
pub(crate) enum DetailAct {
    Bind(PageBindingRequest),
    Unbind {
        binding_id: String,
        ok_msg: String,
    },
    MarkMissing {
        from_version_id: String,
        from_slot: i64,
        to_version_id: String,
    },
    /// A numbered draft's publish (its card's inline input).
    PublishDraft {
        version_id: String,
        note: String,
        added: usize,
        semver: String,
        bump: String,
    },
    /// The unnumbered working card's publish. `working_id` is
    /// the live working row when one exists; without one the
    /// run side resolves the mirror state (head draft → its
    /// publish path; published head → seed, then publish).
    PublishWorking {
        working_id: Option<String>,
        rendition_id: String,
        head_id: String,
        head_is_draft: bool,
        note: String,
        added: usize,
        bump: String,
    },
    OpenDraftPublish(DraftPublishState),
    /// 定号插入： the working draft dropped onto a version card.
    InsertWorkingAt {
        working_id: Option<String>,
        rendition_id: String,
        base_version_id: String,
        base_semver: String,
    },
    DropVersion(String),
    ReorderPages {
        version_id: String,
        page_ids: Vec<String>,
        /// The page sequence BEFORE the drag (undo, Ctrl+Z):
        /// the reorder's inverse is the same core call with
        /// this sequence, so the act carries it along.
        old_page_ids: Vec<String>,
    },
    /// History drag-add (user supplement 2026-12-01): a
    /// numbered card's page dragged onto the working card's
    /// strip inserts into the working version at the seam
    /// index `at`, through the governed insert channel (the
    /// paste landing's own route — the target here is the
    /// working draft, so the insert files in place).
    InsertDraggedPages {
        target_version_id: String,
        at: usize,
        source_version_id: String,
        source_slot: usize,
    },
    /// Super-admin renumber of a history card's bigver.
    RenumberVersion {
        version_id: String,
        from: String,
        to: String,
    },
    /// Language marking on selected pages (user rulings
    /// 2026-12-01 and 2026-12-03): `page_ids` are the picked
    /// pages of the shown version; when they equal
    /// `all_page_ids` (the shown version's full page set) the
    /// run relabels THAT VERSION — language lives on the
    /// version, and no collision with a same-language sibling
    /// card is possible — otherwise it migrates the subset
    /// into the target language (the receiving version there
    /// carries the language). `cur_lang` is the shown
    /// version's own current language, code form.
    /// `rendition_id` rides along as the version's row
    /// context; the write itself is per-version.
    MarkLangPages {
        version_id: String,
        rendition_id: String,
        page_ids: Vec<String>,
        all_page_ids: Vec<String>,
        cur_lang: String,
        lang: String,
    },
    /// Page-wall context menu （剪切 / 复制 / 删除）: the
    /// bottom-bar buttons' page arms on the card menu —
    /// the run side calls the very machines the bar calls
    /// (deferred-cut registration, page copy, the governed
    /// page delete with its published-version refusal).
    CutPages {
        version_id: String,
        slots: Vec<usize>,
    },
    CopyPages {
        version_id: String,
        slots: Vec<usize>,
    },
    DeletePages {
        version_id: String,
        slots: Vec<usize>,
    },
    /// Page-wall drag dropped on a version card (user
    /// supplement 2026-12-02): the one dragged page moves
    /// into the target version's editable endpoint,
    /// appended at its end. `slot` is the page's wall
    /// slot, for the selection shift the commit leaves.
    PageDropOnVersion {
        version_id: String,
        page_id: String,
        slot: usize,
        target_version_id: String,
    },
    /// Page-wall drag dropped on a version seam band:
    /// the seam births a new version holding only the
    /// dragged page, and the page leaves the source —
    /// the drag form of the seam paste's move completion.
    PageDropOnSeam {
        version_id: String,
        page_id: String,
        slot: usize,
        rendition_id: String,
        seat: usize,
    },
    /// Version card dropped onto another version card
    /// (user ruling 2026-12-03): the source version's
    /// pages run through the standing page-level language
    /// split — same language as the target, they all move
    /// into the target （成组， the source dissolves);
    /// a different language, they bind to the target's
    /// pages in sequence order. A working draft on either
    /// side formalizes in place first （卷入即转正）.
    VersionCardDrop {
        source_version_id: String,
        target_version_id: String,
    },
    /// Version-use marker set / clear (USE_SEL).
    UseSel {
        rendition_id: String,
        version_id: Option<String>,
        semver: String,
    },
    /// One history language chip's cycle (explicit mount).
    LangMount {
        version_id: String,
        lang: String,
        state: &'static str,
        toast: String,
    },
    /// History-card drag: reorder the line and renumber it.
    ReorderLine {
        rendition_id: String,
        version_ids: Vec<String>,
    },
}

/// Fill-in context for one TM-landed content write (async
/// P2-A, DESIGN ~/workspace/qimu-async/DESIGN.md §2/§5-P2):
/// everything a landing handler needs that the synchronous
/// arm used to read off its own stack — the unit the write
/// belongs to and the landing toast's payload fields. One
/// entry lives in `App::content_write_ctx` per in-flight
/// (or lane-queued) leg, keyed by the TM token; an entry
/// naming a unit IS that unit's Pending state — the
/// publish/insert controls lock while any entry names it.
pub(super) struct ContentWriteCtx {
    pub(super) unit_id: String,
    pub(super) started: std::time::Instant,
    /// PublishWorking legs: the publish body and its toast.
    pub(super) note: String,
    pub(super) bump: String,
    pub(super) added: usize,
    /// InsertWorkingAt legs: the insert body and its toast.
    pub(super) base_version_id: String,
    pub(super) base_semver: String,
    /// InsertDraggedPages leg: the insert's target and seat.
    pub(super) target_version_id: String,
    pub(super) at: usize,
}

impl ContentWriteCtx {
    fn new(unit_id: &str) -> Self {
        ContentWriteCtx {
            unit_id: unit_id.to_string(),
            started: std::time::Instant::now(),
            note: String::new(),
            bump: String::new(),
            added: 0,
            base_version_id: String::new(),
            base_semver: String::new(),
            target_version_id: String::new(),
            at: 0,
        }
    }
}

impl App {
    /// Whether a #31 write act on this unit would land on
    /// the server (async P2-A's line): the local library is
    /// open but does NOT hold the unit — its detail was read
    /// through REST — and a connection is active for the TM
    /// to knock with. Everything else keeps the synchronous
    /// path bit-for-bit: held units write locally, and with
    /// no library the standing architecture wall refuses in
    /// the synchronous seat. Only the genuinely remote
    /// landing moves onto the TM write lane.
    fn content_write_is_remote(&self, unit_id: &str) -> bool {
        self.active.is_some()
            && self
                .local
                .as_ref()
                .is_some_and(|l| !l.has_local_unit(unit_id))
    }

    /// A TM content write for this unit is in flight (or
    /// queued on its lane): its publish/insert controls stay
    /// locked until the write lands. An entry older than
    /// every timeout the engine carries is stale — its
    /// event can no longer arrive — and stops locking (the
    /// messages slot's overdue rule, same bound).
    pub(super) fn content_write_pending(&self, unit_id: &str) -> bool {
        self.content_write_ctx.values().any(|c| {
            c.unit_id == unit_id
                && c.started.elapsed() < std::time::Duration::from_secs(150)
        })
    }

    /// Submit one leg of a content write chain on the unit's
    /// TM lane (`unit:{id}` — same-module writes serialize
    /// in submission order, other modules proceed in
    /// parallel). On a submission-point refusal nothing has
    /// queued (writes never wait out a refusal, ruling 7):
    /// the caller speaks the arm's standing failure line
    /// with the refusal's wording.
    fn submit_content_write(
        &mut self,
        kind: RemoteKind,
        ctx: ContentWriteCtx,
        path: String,
        body: Option<Value>,
    ) -> Result<u64, String> {
        let lane = format!("unit:{}", ctx.unit_id);
        match self.remote_submit_work(kind, &lane, "POST", path, body) {
            SubmitResult::Flight(token) => {
                self.content_write_ctx.insert(token, ctx);
                Ok(token)
            }
            SubmitResult::Gated(f) | SubmitResult::Refused(f) => Err(f.into_string()),
        }
    }

    /// PublishWorking, remote landing: the synchronous arm's
    /// chain — mirror publish-draft / seed-then-publish /
    /// direct publish-working — as TM legs on the unit's
    /// lane. The landing handler speaks the arm's exact
    /// toasts; a unit with a write already out refuses the
    /// gesture silently (its controls are locked; the
    /// in-flight write's landing speaks for both).
    fn start_publish_working_remote(
        &mut self,
        unit_id: &str,
        working_id: Option<String>,
        rendition_id: String,
        head_id: String,
        head_is_draft: bool,
        note: String,
        added: usize,
        bump: String,
    ) {
        if self.content_write_pending(unit_id) {
            return;
        }
        let mut ctx = ContentWriteCtx::new(unit_id);
        ctx.note = note.clone();
        ctx.bump = bump.clone();
        ctx.added = added;
        let (kind, path, body, fail_prefix) = match working_id {
            Some(wid) => (
                RemoteKind::ContentPublishWorking,
                format!("/v1/versions/{wid}/publish-working"),
                Some(json!({ "note": note, "bump": bump })),
                "发布草稿失败",
            ),
            None if head_is_draft => (
                RemoteKind::ContentPublishDraftHead,
                format!("/v1/versions/{head_id}/publish-draft"),
                Some(json!({ "note": note, "bump": bump })),
                "发布草稿失败",
            ),
            None => (
                RemoteKind::ContentSeedPublish,
                format!("/v1/renditions/{rendition_id}/seed-working"),
                Some(json!({})),
                "建立未定号草稿失败",
            ),
        };
        if let Err(e) = self.submit_content_write(kind, ctx, path, body) {
            self.msg = format!("{fail_prefix}：{e}");
        }
    }

    /// InsertWorkingAt, remote landing: the synchronous
    /// arm's chain — seed-then-insert / direct insert-at —
    /// as TM legs on the unit's lane, same lock as above.
    fn start_insert_working_at_remote(
        &mut self,
        unit_id: &str,
        working_id: Option<String>,
        rendition_id: String,
        base_version_id: String,
        base_semver: String,
    ) {
        if self.content_write_pending(unit_id) {
            return;
        }
        let mut ctx = ContentWriteCtx::new(unit_id);
        ctx.base_version_id = base_version_id.clone();
        ctx.base_semver = base_semver;
        let (kind, path, body, fail_prefix) = match working_id {
            Some(wid) => (
                RemoteKind::ContentInsertAt,
                format!("/v1/versions/{wid}/insert-at"),
                Some(json!({ "base_version_id": base_version_id })),
                "定号插入失败",
            ),
            None => (
                RemoteKind::ContentSeedInsert,
                format!("/v1/renditions/{rendition_id}/seed-working"),
                Some(json!({})),
                "建立未定号草稿失败",
            ),
        };
        if let Err(e) = self.submit_content_write(kind, ctx, path, body) {
            self.msg = format!("{fail_prefix}：{e}");
        }
    }

    /// The landing refresh for a TM content write: the wall
    /// list re-reads through the standing dirty mark, and
    /// the open detail's snapshot reload is registered with
    /// the frame-point seat (`pending_unit_reload`) instead
    /// of being pulled synchronously here — the fill-in
    /// itself never knocks (async P2-A). A detail the user
    /// has since closed is not reopened by a landing: its
    /// next open reads fresh anyway.
    fn content_write_refresh(&mut self, unit_id: &str) {
        self.changed(Change::Units);
        let open_here = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == unit_id
        );
        if open_here {
            self.pending_unit_reload = Some(unit_id.to_string());
        }
    }

    /// Fill-in for the content write legs (async P2-A): the
    /// code that used to sit after the synchronous calls in
    /// run_detail_act's PublishWorking / InsertWorkingAt /
    /// InsertDraggedPages arms, speaking those arms' exact
    /// toasts. Seed landings submit the chain's second leg
    /// on the same lane before returning, so the unit's
    /// Pending lock never flickers between legs.
    pub(super) fn on_content_write_landed(
        &mut self,
        kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<ContentWriteCtx>,
    ) {
        // A missing context means the identity context was
        // reset under the flight (its landing is void by the
        // generation check's own rule); nothing lands.
        let Some(ctx) = ctx else { return };
        match kind {
            RemoteKind::ContentPublishWorking => match outcome {
                Ok(resp) => {
                    let semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    self.msg = format!("已发布 {}（新增 {} 页）。", semver, ctx.added);
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("发布草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentPublishDraftHead => match outcome {
                Ok(resp) => {
                    let semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    let pages = resp
                        .get("version")
                        .map(|v| i(v, "page_count"))
                        .unwrap_or(0);
                    self.msg = format!(
                        "草稿已发布为正式最新版本 {}（{} 页）。",
                        semver, pages
                    );
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("发布草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentSeedPublish => match outcome {
                Ok(resp) => {
                    let wid = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty());
                    match wid {
                        Some(wid) => {
                            let mut next = ContentWriteCtx::new(&ctx.unit_id);
                            next.note = ctx.note.clone();
                            next.bump = ctx.bump.clone();
                            next.added = ctx.added;
                            let body =
                                Some(json!({ "note": ctx.note, "bump": ctx.bump }));
                            if let Err(e) = self.submit_content_write(
                                RemoteKind::ContentPublishWorking,
                                next,
                                format!("/v1/versions/{wid}/publish-working"),
                                body,
                            ) {
                                self.msg = format!("发布草稿失败：{e}");
                            }
                        }
                        None => self.msg = "建立未定号草稿失败".into(),
                    }
                }
                Err(e) => self.msg = format!("建立未定号草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentSeedInsert => match outcome {
                Ok(resp) => {
                    let wid = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty());
                    match wid {
                        Some(wid) => {
                            let mut next = ContentWriteCtx::new(&ctx.unit_id);
                            next.base_version_id = ctx.base_version_id.clone();
                            next.base_semver = ctx.base_semver.clone();
                            let body = Some(
                                json!({ "base_version_id": ctx.base_version_id }),
                            );
                            if let Err(e) = self.submit_content_write(
                                RemoteKind::ContentInsertAt,
                                next,
                                format!("/v1/versions/{wid}/insert-at"),
                                body,
                            ) {
                                self.msg = format!("定号插入失败：{e}");
                            }
                        }
                        None => self.msg = "建立未定号草稿失败".into(),
                    }
                }
                Err(e) => self.msg = format!("建立未定号草稿失败：{}", e.into_string()),
            },
            RemoteKind::ContentInsertAt => match outcome {
                Ok(resp) => {
                    let new_semver = resp
                        .get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default();
                    let shifts: Vec<String> = resp
                        .get("shifts")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|sh| format!("{} → {}", s(sh, "from"), s(sh, "to")))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.msg = if shifts.is_empty() {
                        format!(
                            "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 落在首位，成为最新版",
                            new_semver, ctx.base_semver
                        )
                    } else {
                        format!(
                            "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 级联顺移：{}",
                            new_semver,
                            ctx.base_semver,
                            shifts.join("、")
                        )
                    };
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("定号插入失败：{}", e.into_string()),
            },
            RemoteKind::ContentInsertDragged => match outcome {
                Ok(resp) => {
                    let held_id = resp
                        .get("version")
                        .map(|v| s(v, "id"))
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| ctx.target_version_id.clone());
                    self.msg = if held_id != ctx.target_version_id {
                        "已插入页面 · 已存入未定号草稿，发布时定号".into()
                    } else {
                        format!("已插入到草稿第 {} 页之前", ctx.at + 1)
                    };
                    self.content_write_refresh(&ctx.unit_id);
                }
                Err(e) => self.msg = format!("插入页面失败：{}", e.into_string()),
            },
            // Not a content-write kind: the drain never
            // routes other kinds here.
            _ => {}
        }
    }
}

impl App {

    /// The open detail for a unit, from memory when the unit's
    /// frame is on top (the acts drain from its draw, so this
    /// is the normal case) — no fetch, so the locality gate
    /// below can read it offline. Falls back to a fresh read
    /// through the standing snapshot seat.
    fn detail_frame_detail(&mut self, unit_id: &str) -> Option<Value> {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                return Some(st.detail.clone());
            }
        }
        self.unit_detail_snapshot(unit_id)
    }

    /// Locality gate for the #31 write acts (the org-copy
    /// rule, user ruling 2026-12-02, extended to #31 by the
    /// language-marking diagnosis 2026-12-03): a detail
    /// opened on a SERVER-owned block must not write the
    /// server original. For the re-keyable acts the gate
    /// materializes the block's deck into a local copy
    /// (org_copy.rs's front door) and re-keys the act onto
    /// the copy — unit, version and rendition ids remapped;
    /// page entity ids are content-derived, identical on
    /// both sides, and are validated against the copy's page
    /// sets rather than translated. A re-keyable act whose
    /// version has no counterpart in the copy fails here
    /// with the honest reason and writes nothing anywhere.
    /// Acts whose machinery cannot be re-keyed — the
    /// binding family (binding rows are not materialized
    /// content), the working-draft acts (a copy holds no
    /// mirror of the server's working draft), and the
    /// drag / clipboard machines (they carry their own
    /// local-store snapshot guards) — pass through with
    /// their standing behavior; the line report catalogues
    /// each of them.
    fn localize_plan(
        &mut self,
        unit_id: &str,
        act: &DetailAct,
    ) -> Result<Option<(Vec<String>, bool)>, String> {
        let Some(local) = self.local.clone() else {
            return Ok(None);
        };
        if local.has_local_unit(unit_id) {
            return Ok(None);
        }
        // The versions the re-keyable variants write; None
        // for any other variant, which passes through
        // untouched (fn doc).
        let required: Option<Vec<String>> = match &act {
            DetailAct::PublishDraft { version_id, .. }
            | DetailAct::DropVersion(version_id)
            | DetailAct::RenumberVersion { version_id, .. }
            | DetailAct::LangMount { version_id, .. }
            | DetailAct::MarkLangPages { version_id, .. }
            | DetailAct::ReorderPages { version_id, .. } => {
                Some(vec![version_id.clone()])
            }
            DetailAct::ReorderLine { version_ids, .. } => {
                Some(version_ids.clone())
            }
            DetailAct::UseSel {
                version_id: Some(vid),
                ..
            } => Some(vec![vid.clone()]),
            DetailAct::UseSel {
                version_id: None,
                rendition_id,
                ..
            } => {
                // No version rides along: the target line's
                // own versions are the resolution candidates
                // (they establish the copy and its unit; the
                // rendition itself pairs by form + lang
                // below).
                let detail = self
                    .detail_frame_detail(unit_id)
                    .ok_or_else(|| {
                        tr("无法读取这个模块的版本线，操作未执行").to_string()
                    })?;
                let mut ids: Vec<String> = Vec::new();
                for row in rendition_rows(&detail) {
                    if row.rendition_id == *rendition_id {
                        ids.extend(row.versions.iter().map(|v| s(v, "id")));
                        if let Some(w) = &row.working {
                            ids.push(s(w, "id"));
                        }
                    }
                }
                ids.retain(|x| !x.is_empty());
                if ids.is_empty() {
                    return Err(tr("这个版本线在本机副本中没有对应版本，操作未执行").to_string());
                }
                Some(ids)
            }
            _ => None,
        };
        let Some(required) = required else {
            return Ok(None);
        };
        // UseSel's clear form writes only the unit + line, so
        // its candidates resolve leniently — one resolved
        // version establishes the copy; the strict map below
        // serves the acts that write specific versions.
        let lenient = matches!(
            act,
            DetailAct::UseSel {
                version_id: None,
                ..
            }
        );
        Ok(Some((required, lenient)))
    }

    /// The synchronous composition (plan → resolve →
    /// finish), kept for the seats whose plan needs no
    /// build; the converted `run_detail_act` drives the
    /// same stages through the TM pipeline (async P3).
    fn localize_detail_act(
        &mut self,
        unit_id: &str,
        act: DetailAct,
    ) -> Result<(String, DetailAct), String> {
        let Some((required, lenient)) =
            self.localize_plan(unit_id, &act)?
        else {
            return Ok((unit_id.to_string(), act));
        };
        let vmap = if lenient {
            self.org_resolve_version_map_lenient(unit_id, &required)?
        } else {
            self.org_resolve_version_map(unit_id, &required)?
        };
        self.localize_finish(unit_id, act, &vmap)
    }

    /// The post-resolution half of the locality gate
    /// (verbatim): re-key the act onto the copy through
    /// the resolved version map.
    pub(super) fn localize_finish(
        &mut self,
        unit_id: &str,
        act: DetailAct,
        vmap: &std::collections::HashMap<String, String>,
    ) -> Result<(String, DetailAct), String> {
        let Some(local) = self.local.clone() else {
            return Ok((unit_id.to_string(), act));
        };
        // The copy's unit: any resolved version names it.
        let local_unit = vmap
            .values()
            .next()
            .and_then(|vid| local.local_unit_of_version(vid))
            .ok_or_else(|| {
                tr("本地副本建立后无法定位模块，操作未执行").to_string()
            })?;
        // The copy's detail, answered by the local arm (the
        // store holds the unit now): rendition pairing and
        // page-set validation read it.
        let local_detail = self
            .call_work("GET", &format!("/v1/units/{local_unit}"), None)
            .map_err(|_| {
                tr("本地副本建立后读取失败，操作未执行").to_string()
            })?;
        // The copy's rendition holding a resolved version.
        let local_rid_of = |local_vid: &str| -> Option<String> {
            rendition_rows(&local_detail).into_iter().find_map(|row| {
                let hit = row.versions.iter().any(|v| s(v, "id") == local_vid)
                    || row
                        .working
                        .as_ref()
                        .is_some_and(|w| s(w, "id") == local_vid)
                    || row
                        .latest
                        .as_ref()
                        .is_some_and(|w| s(w, "id") == local_vid);
                if hit {
                    Some(row.rendition_id)
                } else {
                    None
                }
            })
        };
        // The copy version's page entity ids (content-derived:
        // the same ids the server version carries, if the
        // copy truly holds the same pages).
        let local_page_set = |local_vid: &str| -> Vec<String> {
            find_version(&local_detail, local_vid)
                .and_then(|v| v.get("pages"))
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|p| s(p, "id")).collect())
                .unwrap_or_default()
        };
        let remap_version = |vid: &str| -> Result<String, String> {
            vmap.get(vid).cloned().ok_or_else(|| {
                tr("这个版本在本机副本中没有对应版本，操作未执行").to_string()
            })
        };
        let remap_rendition_of = |vid: &str| -> Result<String, String> {
            let lvid = remap_version(vid)?;
            local_rid_of(&lvid).ok_or_else(|| {
                tr("这个版本线在本机副本中没有对应行，操作未执行").to_string()
            })
        };
        let check_pages = |local_vid: &str,
                           server_ids: &[String]|
         -> Result<(), String> {
            let held = local_page_set(local_vid);
            if server_ids.iter().all(|p| held.contains(p)) {
                Ok(())
            } else {
                Err(tr("本地副本的页面与原件不一致，操作未执行").to_string())
            }
        };
        let act = match act {
            DetailAct::PublishDraft {
                version_id,
                note,
                added,
                semver,
                bump,
            } => DetailAct::PublishDraft {
                version_id: remap_version(&version_id)?,
                note,
                added,
                semver,
                bump,
            },
            DetailAct::DropVersion(version_id) => {
                DetailAct::DropVersion(remap_version(&version_id)?)
            }
            DetailAct::RenumberVersion { version_id, from, to } => {
                DetailAct::RenumberVersion {
                    version_id: remap_version(&version_id)?,
                    from,
                    to,
                }
            }
            DetailAct::LangMount {
                version_id,
                lang,
                state,
                toast,
            } => DetailAct::LangMount {
                version_id: remap_version(&version_id)?,
                lang,
                state,
                toast,
            },
            DetailAct::MarkLangPages {
                version_id,
                rendition_id: _,
                page_ids,
                all_page_ids,
                cur_lang,
                lang,
            } => {
                let lvid = remap_version(&version_id)?;
                check_pages(&lvid, &all_page_ids)?;
                check_pages(&lvid, &page_ids)?;
                DetailAct::MarkLangPages {
                    version_id: lvid,
                    rendition_id: remap_rendition_of(&version_id)?,
                    page_ids,
                    all_page_ids,
                    cur_lang,
                    lang,
                }
            }
            DetailAct::ReorderPages {
                version_id,
                page_ids,
                old_page_ids,
            } => {
                let lvid = remap_version(&version_id)?;
                check_pages(&lvid, &old_page_ids)?;
                check_pages(&lvid, &page_ids)?;
                DetailAct::ReorderPages {
                    version_id: lvid,
                    page_ids,
                    old_page_ids,
                }
            }
            DetailAct::ReorderLine {
                rendition_id,
                version_ids,
            } => {
                let first = version_ids.first().cloned().unwrap_or_default();
                let local_rid = remap_rendition_of(&first)?;
                let mut mapped: Vec<String> = Vec::new();
                for vid in &version_ids {
                    mapped.push(remap_version(vid)?);
                }
                let _ = rendition_id;
                DetailAct::ReorderLine {
                    rendition_id: local_rid,
                    version_ids: mapped,
                }
            }
            DetailAct::UseSel {
                rendition_id: _,
                version_id: Some(vid),
                semver,
            } => DetailAct::UseSel {
                rendition_id: remap_rendition_of(&vid)?,
                version_id: Some(remap_version(&vid)?),
                semver,
            },
            DetailAct::UseSel {
                rendition_id,
                version_id: None,
                semver,
            } => {
                // Pair the line by form + lang: the server
                // row (from the open detail) names them; the
                // copy's row with the same pair is the target.
                let detail = self
                    .detail_frame_detail(unit_id)
                    .ok_or_else(|| {
                        tr("无法读取这个模块的版本线，操作未执行").to_string()
                    })?;
                let server_row = rendition_rows(&detail)
                    .into_iter()
                    .find(|r| r.rendition_id == rendition_id)
                    .ok_or_else(|| {
                        tr("这个版本线在本机副本中没有对应行，操作未执行")
                            .to_string()
                    })?;
                let local_rid = rendition_rows(&local_detail)
                    .into_iter()
                    .find(|r| {
                        r.form == server_row.form && r.lang == server_row.lang
                    })
                    .map(|r| r.rendition_id)
                    .ok_or_else(|| {
                        tr("这个版本线在本机副本中没有对应行，操作未执行")
                            .to_string()
                    })?;
                DetailAct::UseSel {
                    rendition_id: local_rid,
                    version_id: None,
                    semver,
                }
            }
            other => other,
        };
        Ok((local_unit, act))
    }

    pub(crate) fn run_detail_act(&mut self, unit_id: &str, bindings: &[Value], act: DetailAct) {
        // The locality gate (see localize_detail_act): a
        // server-owned block's re-keyable acts run against
        // its materialized local copy — the unit id and the
        // act are re-keyed before any handler sees them, so
        // every write, undo entry and reload below addresses
        // the copy. A gate refusal lands in the same message
        // seat the handlers use.
        // Async P3: the gate's stages drive through the TM
        // pipeline — when the plan needs a build, the act
        // parks as a resolve continuation and the landing
        // finishes the gate (localize_finish) and dispatches;
        // the failure lands in the same message seat.
        let plan = match self.localize_plan(unit_id, &act) {
            Ok(p) => p,
            Err(e) => {
                self.msg = e;
                return;
            }
        };
        match plan {
            None => {
                let (uid2, act2) = match self.localize_detail_act(unit_id, act) {
                    Ok(pair) => pair,
                    Err(e) => {
                        self.msg = e;
                        return;
                    }
                };
                self.dispatch_detail_act(&uid2, bindings, act2);
            }
            Some((required, lenient)) => {
                let job = ResolveJob {
                    unit_id: unit_id.to_string(),
                    mode: if lenient {
                        ResolveMode::Lenient
                    } else {
                        ResolveMode::Strict
                    },
                    pending: required,
                    map: std::collections::HashMap::new(),
                    last_err: None,
                    then: ResolveThen::DetailAct {
                        unit_id: unit_id.to_string(),
                        bindings: bindings.to_vec(),
                        act,
                    },
                };
                self.drive_resolve(job, None);
            }
        }
    }

    /// The act dispatch: everything `run_detail_act` did
    /// after the locality gate, verbatim.
    pub(super) fn dispatch_detail_act(
        &mut self,
        unit_id: &str,
        bindings: &[Value],
        act: DetailAct,
    ) {
        match act {
            DetailAct::Bind(request) => {
                self.request_page_binding(request, bindings);
            }
            DetailAct::Unbind { binding_id, ok_msg } => {
                self.delete_page_binding_msg(unit_id, &binding_id, &ok_msg);
            }
            DetailAct::MarkMissing {
                from_version_id,
                from_slot,
                to_version_id,
            } => {
                self.apply_missing_mark(unit_id, &from_version_id, from_slot, &to_version_id);
            }
            DetailAct::PublishDraft {
                version_id,
                note,
                added,
                semver,
                bump,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/publish-draft"),
                    Some(json!({ "note": note, "bump": bump })),
                ) {
                    Ok(resp) => {
                        let published = resp.get("version").cloned().unwrap_or(Value::Null);
                        let published_semver = s(&published, "semver");
                        let semver = if published_semver.is_empty() {
                            semver
                        } else {
                            published_semver
                        };
                        let pages = i(&published, "page_count");
                        self.msg = format!(
                            "草稿已发布为正式最新版本 {}（{} 页）。",
                            semver, pages
                        );
                        let _ = added;
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("发布草稿失败：{e}"),
                }
            }
            DetailAct::OpenDraftPublish(state) => {
                self.overlays
                    .retain(|overlay| !matches!(overlay, Overlay::DraftPublish(_)));
                self.overlays.push(Overlay::DraftPublish(state));
            }
            DetailAct::PublishWorking {
                working_id,
                rendition_id,
                head_id,
                head_is_draft,
                note,
                added,
                bump,
            } => {
                // Remote landing (async P2-A): a server-owned
                // block's publish chain rides the TM lane;
                // the landing handler speaks this arm's lines.
                if self.content_write_is_remote(unit_id) {
                    self.start_publish_working_remote(
                        unit_id,
                        working_id,
                        rendition_id,
                        head_id,
                        head_is_draft,
                        note,
                        added,
                        bump,
                    );
                    return;
                }
                // Resolve the mirror state first: no working
                // row + a draft head publishes through the
                // draft's own path; no working row + a published
                // head seeds the draft, then publishes it.
                let live_id = match working_id {
                    Some(id) => Some(id),
                    None if head_is_draft => {
                        match self.call_work(
                            "POST",
                            &format!("/v1/versions/{head_id}/publish-draft"),
                            Some(json!({ "note": note, "bump": bump })),
                        ) {
                            Ok(resp) => {
                                // Mirror state: the published thing
                                // IS the draft head, so its own
                                // handler toast applies (@3901).
                                let semver = resp
                                    .get("version")
                                    .map(|v| s(v, "semver"))
                                    .unwrap_or_default();
                                let pages = resp
                                    .get("version")
                                    .map(|v| i(v, "page_count"))
                                    .unwrap_or(0);
                                self.msg = format!(
                                    "草稿已发布为正式最新版本 {}（{} 页）。",
                                    semver, pages
                                );
                                let _ = added;
                                self.reload_unit_detail(unit_id);
                                self.changed(Change::Units);
                                return;
                            }
                            Err(e) => {
                                self.msg = format!("发布草稿失败：{e}");
                                return;
                            }
                        }
                    }
                    None => match self.call_work(
                        "POST",
                        &format!("/v1/renditions/{rendition_id}/seed-working"),
                        Some(json!({})),
                    ) {
                        Ok(resp) => resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty()),
                        Err(e) => {
                            self.msg = format!("建立未定号草稿失败：{e}");
                            return;
                        }
                    },
                };
                let Some(wid) = live_id else {
                    self.msg = "建立未定号草稿失败".into();
                    return;
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{wid}/publish-working"),
                    Some(json!({ "note": note, "bump": bump })),
                ) {
                    Ok(resp) => {
                        let semver = resp
                            .get("version")
                            .map(|v| s(v, "semver"))
                            .unwrap_or_default();
                        self.msg = format!("已发布 {}（新增 {} 页）。", semver, added);
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("发布草稿失败：{e}"),
                }
            }
            DetailAct::InsertWorkingAt {
                working_id,
                rendition_id,
                base_version_id,
                base_semver,
            } => {
                // Remote landing (async P2-A): same routing
                // as PublishWorking above.
                if self.content_write_is_remote(unit_id) {
                    self.start_insert_working_at_remote(
                        unit_id,
                        working_id,
                        rendition_id,
                        base_version_id,
                        base_semver,
                    );
                    return;
                }
                let live_id = match working_id {
                    Some(id) => Some(id),
                    None => match self.call_work(
                        "POST",
                        &format!("/v1/renditions/{rendition_id}/seed-working"),
                        Some(json!({})),
                    ) {
                        Ok(resp) => resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty()),
                        Err(e) => {
                            self.msg = format!("建立未定号草稿失败：{e}");
                            return;
                        }
                    },
                };
                let Some(wid) = live_id else {
                    self.msg = "建立未定号草稿失败".into();
                    return;
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{wid}/insert-at"),
                    Some(json!({ "base_version_id": base_version_id })),
                ) {
                    Ok(resp) => {
                        let new_semver = resp
                            .get("version")
                            .map(|v| s(v, "semver"))
                            .unwrap_or_default();
                        let shifts: Vec<String> = resp
                            .get("shifts")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .map(|sh| {
                                        format!("{} → {}", s(sh, "from"), s(sh, "to"))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.msg = if shifts.is_empty() {
                            format!(
                                "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 落在首位，成为最新版",
                                new_semver, base_semver
                            )
                        } else {
                            format!(
                                "已插入归位：新版定号 {}（以 {} 为基 · 小版本定号）· 级联顺移：{}",
                                new_semver,
                                base_semver,
                                shifts.join("、")
                            )
                        };
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("定号插入失败：{e}"),
                }
            }
            DetailAct::DropVersion(version_id) => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/delete"),
                    None,
                ) {
                    Ok(_) => {
                        self.msg = "草稿已放弃。".into();
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("放弃草稿失败：{e}"),
                }
            }
            DetailAct::ReorderPages {
                version_id,
                page_ids,
                old_page_ids,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/reorder-pages"),
                    Some(json!({ "page_ids": page_ids })),
                ) {
                    Ok(resp) => {
                        // The governed entry may have landed the
                        // order on a freshly seeded working
                        // draft; the undo entry and the toast
                        // address the version that holds it now.
                        let held_id = resp
                            .get("version")
                            .map(|v| s(v, "id"))
                            .filter(|x| !x.is_empty())
                            .unwrap_or_else(|| version_id.clone());
                        self.msg = if held_id != version_id {
                            "页序已调整 · 已存入未定号草稿，发布时定号".into()
                        } else {
                            "草稿页序已更新".into()
                        };
                        self.push_undo(
                            "调整草稿页序".to_string(),
                            UndoAction::ReorderDraft {
                                version_id: held_id,
                                unit_id: unit_id.to_string(),
                                old_page_ids,
                            },
                        );
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("调整页序失败：{e}"),
                }
            }
            DetailAct::InsertDraggedPages {
                target_version_id,
                at,
                source_version_id,
                source_slot,
            } => {
                // Remote landing lock (async P2-A): while a
                // TM write for this unit is out, the gesture
                // stands down — the in-flight write's landing
                // speaks, and the lane keeps the unit's writes
                // in submission order.
                if self.content_write_is_remote(unit_id)
                    && self.content_write_pending(unit_id)
                {
                    return;
                }
                // The dragged page's own fragment, built
                // through the copy channel's pick (split +
                // reassemble of the one page), so the insert
                // entity-izes it to itself by fingerprint —
                // the version gains a reference to the same
                // page, never a content copy.
                let built = self
                    .version_fragment_bytes(&source_version_id)
                    .and_then(|frag| self.clip_pick_pages(&frag, &[source_slot]));
                match built {
                    Ok(bytes) if self.content_write_is_remote(unit_id) => {
                        // Remote landing (async P2-A): the
                        // insert rides the unit's TM lane; the
                        // landing handler speaks this arm's
                        // lines.
                        let mut ctx = ContentWriteCtx::new(unit_id);
                        ctx.target_version_id = target_version_id.clone();
                        ctx.at = at;
                        if let Err(e) = self.submit_content_write(
                            RemoteKind::ContentInsertDragged,
                            ctx,
                            format!("/v1/versions/{target_version_id}/insert-pages"),
                            Some(json!({ "at": at, "data_base64": b64e(&bytes) })),
                        ) {
                            self.msg = format!("插入页面失败：{e}");
                        }
                    }
                    Ok(bytes) => match self.call_work(
                        "POST",
                        &format!("/v1/versions/{target_version_id}/insert-pages"),
                        Some(json!({ "at": at, "data_base64": b64e(&bytes) })),
                    ) {
                        Ok(resp) => {
                            let held_id = resp
                                .get("version")
                                .map(|v| s(v, "id"))
                                .filter(|x| !x.is_empty())
                                .unwrap_or_else(|| target_version_id.clone());
                            self.msg = if held_id != target_version_id {
                                "已插入页面 · 已存入未定号草稿，发布时定号".into()
                            } else {
                                format!("已插入到草稿第 {} 页之前", at + 1)
                            };
                            self.reload_unit_detail(unit_id);
                            self.changed(Change::Units);
                        }
                        Err(e) => self.msg = format!("插入页面失败：{e}"),
                    },
                    Err(e) => self.msg = format!("插入页面失败：{e}"),
                }
            }
            DetailAct::MarkLangPages {
                version_id,
                page_ids,
                all_page_ids,
                cur_lang,
                lang,
                ..
            } => {
                // Language marking inside #31 (user rulings
                // 2026-12-01 and 2026-12-03): the pick IS the
                // shown version's whole page set → the run
                // relabels THAT VERSION through the
                // per-version write port (language lives on
                // the version; no same-language sibling card
                // can collide with it); a proper subset → the
                // pages migrate into the target language (core
                // decides move vs copy by the source version's
                // status and refuses an emptying move).
                let label = lang_display_name(&lang);
                let mut pick_sorted = page_ids.clone();
                pick_sorted.sort();
                let mut all_sorted = all_page_ids.clone();
                all_sorted.sort();
                if pick_sorted == all_sorted {
                    // The working draft wears no marking entry
                    // of its own (decision point 4, user ruling
                    // 2026-12-03): its language follows the
                    // version it was seeded from — mark that
                    // card, or publish the draft first. The
                    // check reads the open detail; when the
                    // version cannot be found there the write
                    // proceeds (the menus only assemble this
                    // act over an open detail).
                    let is_working = self
                        .unit_detail_snapshot(unit_id)
                        .map(|detail| {
                            rendition_rows(&detail).iter().any(|row| {
                                row.working
                                    .as_ref()
                                    .is_some_and(|w| s(w, "id") == version_id)
                            })
                        })
                        .unwrap_or(false);
                    if is_working {
                        self.msg = "未定号草稿的语言跟随其来源版本，请对来源版本卡标记语言（或先发布草稿）。".into();
                    } else if cur_lang == lang {
                        self.msg = format!("所选页已是{label}。");
                    } else {
                        match self.call_work(
                            "POST",
                            &format!("/v1/versions/{version_id}/language"),
                            Some(json!({ "lang": lang })),
                        ) {
                            Ok(_) => {
                                self.push_undo(
                                    format!("标记语言为{label}"),
                                    UndoAction::VersionLang {
                                        entries: vec![VersionLangSnap {
                                            unit_id: unit_id.to_string(),
                                            version_id: version_id.clone(),
                                            from_lang: cur_lang.clone(),
                                            to_lang: lang.clone(),
                                        }],
                                    },
                                );
                                self.msg = format!("已标记为{label}。");
                                self.reload_unit_detail(unit_id);
                                self.changed(Change::Units);
                            }
                            Err(e) => self.msg = format!("标记语言失败：{e}"),
                        }
                    }
                } else {
                    match self.call_work(
                        "POST",
                        &format!("/v1/units/{unit_id}/move-pages-to-language"),
                        Some(json!({
                            "from_version_id": version_id,
                            "page_ids": page_ids,
                            "lang": lang,
                        })),
                    ) {
                        Ok(resp) => {
                            let moved = i(&resp, "moved");
                            let copied = resp
                                .get("copied")
                                .and_then(|x| x.as_bool())
                                .unwrap_or(false);
                            self.msg = if copied {
                                format!(
                                    "已复制 {moved} 页到{label}版本线，原页保留。"
                                )
                            } else {
                                format!("已将 {moved} 页移到{label}版本线。")
                            };
                            self.reload_unit_detail(unit_id);
                            self.changed(Change::Units);
                        }
                        Err(e) => self.msg = format!("标记语言失败：{e}"),
                    }
                }
            }
            DetailAct::RenumberVersion { version_id, from, to } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/versions/{version_id}/renumber"),
                    Some(json!({ "semver": to })),
                ) {
                    Ok(_) => {
                        self.msg = format!(
                            "版本号已从 {} 改为 {}（编号变更记录已留存，版本身份不变）。",
                            from, to
                        );
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("改号失败：{e}"),
                }
            }
            DetailAct::CutPages { version_id, slots } => {
                self.clip_register_pending_cut(unit_id, &version_id, &slots);
            }
            DetailAct::CopyPages { version_id, slots } => {
                let source = self.unit_name(unit_id);
                self.clip_copy_pages(unit_id, &version_id, &slots, &source);
            }
            DetailAct::DeletePages { version_id, slots } => {
                // The bottom-bar page delete, verbatim: a
                // draft / working shown version gives its
                // pages up; a published selection is
                // explained, never fallen through.
                let editable = match self.content.stack.top() {
                    ContentFrame::Unit(st) if st.unit_id == unit_id => {
                        find_version(&st.detail, &version_id)
                            .map(|v| {
                                let status = s(v, "status");
                                status == "draft" || status == "working"
                            })
                            .unwrap_or(false)
                    }
                    _ => false,
                };
                if !editable {
                    self.say("已发布版本的页面不能删除（请在草稿中操作）");
                } else if self.clip_delete_working_pages(unit_id, &version_id, &slots) {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == unit_id {
                            st.page_anchor = None;
                            st.page_sel.clear();
                        }
                    }
                }
            }
            DetailAct::PageDropOnVersion {
                version_id,
                page_id,
                slot,
                target_version_id,
            } => {
                self.drag_move_page_to_version(
                    unit_id,
                    &version_id,
                    &page_id,
                    slot,
                    &target_version_id,
                );
            }
            DetailAct::PageDropOnSeam {
                version_id,
                page_id,
                slot,
                rendition_id,
                seat,
            } => {
                self.drag_move_page_to_seam(
                    unit_id,
                    &version_id,
                    &page_id,
                    slot,
                    &rendition_id,
                    seat,
                );
            }
            DetailAct::VersionCardDrop {
                source_version_id,
                target_version_id,
            } => {
                self.drag_merge_version_card(
                    unit_id,
                    &source_version_id,
                    &target_version_id,
                );
            }
            DetailAct::UseSel {
                rendition_id,
                version_id,
                semver,
            } => {
                let body = match &version_id {
                    Some(vid) => json!({ "rendition_id": rendition_id, "version_id": vid }),
                    None => json!({ "rendition_id": rendition_id }),
                };
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/use-sel"),
                    Some(body),
                ) {
                    Ok(_) => {
                        self.msg = if version_id.is_none() {
                            "已恢复默认使用版。".into()
                        } else {
                            format!("已选用 {}。", semver)
                        };
                        self.reload_unit_detail(unit_id);
                    }
                    Err(e) => self.msg = format!("选用失败：{e}"),
                }
            }
            DetailAct::LangMount {
                version_id,
                lang,
                state,
                toast,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/lang-mount"),
                    Some(json!({
                        "version_id": version_id,
                        "lang": lang,
                        "state": state,
                    })),
                ) {
                    Ok(_) => {
                        self.msg = toast;
                        self.reload_unit_detail(unit_id);
                    }
                    Err(e) => self.msg = format!("更新语言挂载失败：{e}"),
                }
            }
            DetailAct::ReorderLine {
                rendition_id,
                version_ids,
            } => {
                match self.call_work(
                    "POST",
                    &format!("/v1/units/{unit_id}/line-order"),
                    Some(json!({
                        "rendition_id": rendition_id,
                        "version_ids": version_ids,
                    })),
                ) {
                    Ok(_) => {
                        self.msg = "版本排序完成，版本号已同步调整。".into();
                        self.reload_unit_detail(unit_id);
                        self.changed(Change::Units);
                    }
                    Err(e) => self.msg = format!("版本排序失败：{e}"),
                }
            }
        }
    }
}

/// #101 标题行的横向规格（用户 2026-11-30 样式定义，
/// 2026-12-01 随标准标题收编）：标题行左右缘距内容区边缘
/// 各 22px。原是带框标题盒自身样式定义的一部分，2026-12-01
/// 去框后改由 std_title 行同值承接（见 unit_header_ui 外层
/// 的定位 Frame），不借页面 body 的通用内边距凑数：页面
/// body 的 22px 页面边距（PAGE_PAD_L）管的是标题行以下的
/// 正文（缩略图墙 / 版本墙），两条线数值相同、来
/// 源独立，版本墙的左缘线因此不因去框漂移。原型侧 main 的
/// 一条 padding（20px 22px，启幕原型-内容索引页.html:1052）
/// 同管头部与正文，几何与此一致。
pub(super) const UNIT_HEADER_SIDE_INSET: f32 = 22.0;

impl App {
    // ------------------------------------------------------------
    // Header (SPEC §2): the std_title row (user ruling
    // 2026-12-01 — the framed title box is gone): the name at
    // the std_title caliber (double-click inline edit, its
    // own meta_edit channel unchanged), the intro beside it,
    // and the version/policy run + the status badges from
    // the payload (governance data, SPEC §15.1) as the row's
    // right-side elements. The prototype's header carries NO
    // kind tag and NO delete button (D1); the kind tag lives
    // on the wall cards. The policy segment is the version
    // POLICY of the entry this detail was opened through
    // (audit R1, EntryPolicyView); opened through no entry
    // it renders the prototype's default form, 跟随最新.
    // ------------------------------------------------------------
    pub(super) fn unit_header_ui(&mut self, ui: &mut egui::Ui, st: &mut UnitState, unit: &Value) {
        let rows = rendition_rows(&st.detail);
        let active_row = st
            .selected_rendition
            .as_ref()
            .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
            .or_else(|| rows.first());
        let head_ver = active_row
            .and_then(|r| r.latest.clone().or_else(|| r.working.clone()))
            .unwrap_or(Value::Null);
        let missing_lang = active_row
            .is_some_and(|r| r.lang != "zh" && r.latest.is_none() && r.working.is_none());
        // The std_title row's own horizontal spec (its style
        // definition, user ruling 2026-11-30, carried by the
        // row itself since the de-framing, user ruling
        // 2026-12-01): the row's side edges sit 22px from the
        // content area's edges, applied by this positioning
        // frame — the page body's side inset governs only
        // what is below it, and the version wall's left edge
        // line does not move.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: UNIT_HEADER_SIDE_INSET as i8,
                right: UNIT_HEADER_SIDE_INSET as i8,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // HD1 (visual pass 2026-11-26), label alignment
                // superseded in part (user ruling 2026-11-30) and
                // the row restructured (user ruling 2026-12-01):
                // the prototype's head group is a flex row with
                // 12px gaps (renderDetail @2589). egui has no
                // baseline layout; for the 18px TITLE (the
                // std_title caliber) the row's bottom-of-line-box
                // alignment remains the closest faithful form
                // (within ~2px of the shared baseline, where a
                // centered row visibly floated the title's line).
                // The LABELS — the intro and the right-side run +
                // badges — do not ride that bottom alignment:
                // they sit in their own sub-layouts centered
                // vertically in the 28px row.
                // Use a bounded initial row height (28px) instead of `with_layout`
                // over the whole remaining viewport height: `Align::BOTTOM` inside
                // an unbounded `max_rect` places the header at the bottom edge of
                // the window and collapses the ScrollArea below it to 0px height.
                // One line, always (user ruling 2026-11-30):
                // name, intro and the right-side elements share
                // the row and never wrap; tight space is absorbed
                // by ellipsizing in a fixed order — the intro
                // first, the name only when even a dropped intro
                // leaves the row over budget. The inline editors
                // ride the same row: the name field's computed
                // width stands in for the name, the description
                // field's for the intro, so an edit never breaks
                // the line either.
                    let (
                        name_show,
                        intro_render,
                        right_run,
                        badge_texts,
                        intro_w,
                    ) = {
                        let font18 = egui::FontId::new(18.0, egui::FontFamily::Proportional);
                        let font13 = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                        let font11 = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                        let text_w = |t: &str, font: &egui::FontId| -> f32 {
                            ui.painter()
                                .layout_no_wrap(
                                    t.to_string(),
                                    font.clone(),
                                    egui::Color32::WHITE,
                                )
                                .size()
                                .x
                        };
                        let ellipsize =
                            |text: &str, font: &egui::FontId, budget: f32| -> String {
                                if text_w(text, font) <= budget {
                                    return text.to_string();
                                }
                                if text_w("…", font) > budget {
                                    return String::new();
                                }
                                let chars: Vec<char> = text.chars().collect();
                                let (mut lo, mut hi) = (0usize, chars.len());
                                while lo < hi {
                                    let mid = (lo + hi + 1) / 2;
                                    let cand: String =
                                        chars[..mid].iter().collect::<String>() + "…";
                                    if text_w(&cand, font) <= budget {
                                        lo = mid;
                                    } else {
                                        hi = mid - 1;
                                    }
                                }
                                if lo == 0 {
                                    return String::new();
                                }
                                let mut out: String = chars[..lo].iter().collect();
                                out.push('…');
                                out
                            };
                        let row_w = ui.available_width();
                        let name_full = s(unit, "name");
                        let intro_full = s(unit, "description");
                        let editing_name = matches!(&st.meta_edit, Some((MetaField::Name, _)));
                        let editing_desc =
                            matches!(&st.meta_edit, Some((MetaField::Description, _)));
                        // The hint's version and policy segments,
                        // computed once here (they used to be
                        // derived inside the hint row): the
                        // textual " · " joins ride as prefixes,
                        // keyed on what precedes them.
                        let head_semver = s(&head_ver, "semver");
                        let head_ver_label = if !head_semver.is_empty() {
                            Some(format!("当前 v{head_semver}"))
                        } else if s(&head_ver, "status") == "working" {
                            Some("当前 草稿".to_string())
                        } else {
                            None
                        };
                        let policy_text = match &st.entry_policy {
                            Some(EntryPolicyView::Locked { semver }) if !semver.is_empty() => {
                                format!("锁定版本 v{semver}")
                            }
                            Some(EntryPolicyView::Locked { .. }) => "锁定版本".to_string(),
                            _ => "跟随最新".to_string(),
                        };
                        let badge_texts: Vec<(String, bool)> = st
                            .detail
                            .get("status_badges")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|b| {
                                        let t = s(b, "text");
                                        if t.is_empty() {
                                            None
                                        } else {
                                            Some((t, s(b, "kind") == "warn"))
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        // Each badge: its chip width (text at
                        // 11px + 14, the chip() construction)
                        // plus the cluster's 12px item spacing.
                        let badges_w: f32 = badge_texts
                            .iter()
                            .map(|(t, _)| text_w(t, &font11) + 14.0 + 12.0)
                            .sum();
                        // The name slot's width: the inline
                        // editor's own computed width while
                        // renaming (meta_edit_ui's formula), the
                        // name's measured width otherwise — plus
                        // 2px of slack, as the strong face lays
                        // out a touch wider than the regular face
                        // measured here.
                        let name_w = if editing_name {
                            let chars = st
                                .meta_edit
                                .as_ref()
                                .map(|(_, t)| t.chars().count() as f32)
                                .unwrap_or(0.0);
                            (chars * 12.4 + 32.0).clamp(160.0, 560.0)
                        } else {
                            text_w(&name_full, &font18) + 2.0
                        };
                        let intro_slot_w = if editing_desc {
                            let chars = st
                                .meta_edit
                                .as_ref()
                                .map(|(_, t)| t.chars().count() as f32)
                                .unwrap_or(0.0);
                            (chars * 8.0 + 32.0).clamp(120.0, 560.0)
                        } else {
                            text_w(&intro_full, &font13)
                        };
                        // The version + policy segments form
                        // the row's RIGHT run (user ruling
                        // 2026-12-01: they moved to the row's
                        // right side together with the badge
                        // cluster): one string, the " · " join
                        // between the two segments only — no
                        // segment carries a prefix keyed on
                        // the intro any more; the intro is its
                        // own element beside the name.
                        let right_run = match &head_ver_label {
                            Some(v) => format!("{v} · {policy_text}"),
                            None => policy_text.clone(),
                        };
                        let fixed_w = text_w(&right_run, &font13);
                        let mut intro_render: Option<String> =
                            if editing_desc || intro_full.is_empty() {
                                None
                            } else {
                                Some(intro_full.clone())
                            };
                        let mut intro_w = intro_slot_w;
                        // The row's full budget: name + 12 +
                        // intro + (12 when an intro rides) +
                        // the right run + the badges (each
                        // badge's width already carries its
                        // 12px gap, see badges_w above).
                        let mut cluster_w = intro_w
                            + fixed_w
                            + badges_w
                            + if intro_w > 0.0 { 12.0 } else { 0.0 };
                        if name_w + 12.0 + cluster_w > row_w
                            && !editing_desc
                            && !intro_full.is_empty()
                        {
                            // 24 = the name gap (12) plus the
                            // intro's own gap to the right run
                            // (12) in the de-framed row.
                            let budget = row_w - name_w - 24.0 - fixed_w - badges_w;
                            let cut = ellipsize(&intro_full, &font13, budget);
                            if cut.is_empty() {
                                // No room even for an ellipsis:
                                // the intro drops out. The
                                // right run is unaffected — it
                                // no longer keys on the intro.
                                intro_render = None;
                                intro_w = 0.0;
                            } else {
                                intro_w = text_w(&cut, &font13);
                                intro_render = Some(cut);
                            }
                            cluster_w = intro_w
                                + fixed_w
                                + badges_w
                                + if intro_w > 0.0 { 12.0 } else { 0.0 };
                        }
                        let mut name_show = name_full.clone();
                        if name_w + 12.0 + cluster_w > row_w && !editing_name {
                            let budget = row_w - 12.0 - cluster_w;
                            name_show = ellipsize(&name_full, &font18, budget);
                        }
                        (
                            name_show,
                            intro_render,
                            right_run,
                            badge_texts,
                            intro_w,
                        )
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 28.0),
                        egui::Layout::left_to_right(egui::Align::BOTTOM).with_main_wrap(false),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            if matches!(&st.meta_edit, Some((MetaField::Name, _))) {
                                self.meta_edit_ui(ui, st, MetaField::Name);
                            } else {
                                let title = ui.add(
                                    egui::Label::new(std_title_text(&name_show))
                                        .wrap()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text("双击重命名");
                                if title.double_clicked() {
                                    st.meta_edit = Some((MetaField::Name, s(unit, "name")));
                                    st.meta_edit_focus = true;
                                }
                            }
                            // The intro rides beside the name in
                            // its own sub-layout, centered
                            // vertically in the 28px row (the
                            // 2026-11-30 label discipline); only
                            // the title keeps the bottom
                            // alignment. Allocated at the intro's
                            // measured width only — the rest of
                            // the row belongs to the right side.
                            if intro_w > 0.0 {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(intro_w, 28.0),
                                    egui::Layout::left_to_right(egui::Align::Center)
                                        .with_main_wrap(false),
                                    |ui| {
                                        if matches!(
                                            &st.meta_edit,
                                            Some((MetaField::Description, _))
                                        ) {
                                            self.meta_edit_ui(ui, st, MetaField::Description);
                                        } else if let Some(intro_show) = &intro_render {
                                            let intro = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(intro_show.as_str())
                                                        .size(13.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                )
                                                .sense(egui::Sense::click()),
                                            );
                                            if intro.double_clicked() {
                                                st.meta_edit = Some((
                                                    MetaField::Description,
                                                    s(unit, "description"),
                                                ));
                                                st.meta_edit_focus = true;
                                            }
                                        }
                                    },
                                );
                            }
                            // The row's right side (user ruling
                            // 2026-12-01): the version/policy run
                            // and the status badges, the same
                            // right-side caliber as the deck
                            // pages' std_title rows. The badges
                            // go in first in RTL order — the
                            // row's rightmost block — inside a
                            // nested left-to-right row so their
                            // payload order reads unchanged.
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    // Status badges (prototype .h-badges): derived
                                    // server/core-side from the unit's rendition state
                                    // and shipped on the payload — ok badges take the
                                    // info form, warn badges the warn form. The 编辑中
                                    // badge has no state source in the client and is
                                    // not fabricated (REPORT).
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 12.0;
                                        for (text, warn) in &badge_texts {
                                            if *warn {
                                                chip(
                                                    ui,
                                                    text,
                                                    palette_color(CHIP_ORANGE_FG),
                                                    CHIP_ORANGE_BG,
                                                );
                                            } else {
                                                chip(
                                                    ui,
                                                    text,
                                                    palette_color(ACCENT_DEEP),
                                                    CHIP_BLUE_BG,
                                                );
                                            }
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(right_run.as_str())
                                            .size(13.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                },
                            );
                        },
                    );
                if missing_lang {
                    ui.add_space(10.0);
                    egui::Frame::NONE
                        .fill(palette_color(CHIP_ORANGE_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(CHIP_ORANGE_FG)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("缺译 · 此条目尚无对应语言版")
                                    .size(13.0)
                                    .strong(),
                            );
                        });
                }
            });
        // The std_title B segment (the definition's
        // title-to-content distance, user ruling 2026-12-01):
        // the standing item_spacing 5 plus this add_space(15),
        // trailing item_spacing zeroed — the same composition
        // the deck pages carry after their title rows. The
        // bodies below no longer add their own 20 on top (the
        // framed box's 8 + spacing + 20 composite is replaced
        // by exactly this 20); the missing-lang block above
        // keeps its own in-header spacing, as before.
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
    }

    // ------------------------------------------------------------
    // The #101 body, in the prototype's block order: thumbnails
    // (+ bind panel directly after), embedded blocks, history.
    // The wall shows the selected rendition's working head —
    // the unnumbered draft when one exists, else its latest
    // version. A history selection never moves the wall.
    // ------------------------------------------------------------
    /// Ctrl+V landing on the block detail (paste plan §3
    /// #101): the pages land in the DRAFT sequence — the
    /// governed insert channel decides where they actually
    /// file (the shown version in place when it is a draft /
    /// the working draft; a freshly seeded working draft when
    /// the shown version is published), so a paste on a
    /// published version's wall is announced with the reorder
    /// drop's exact words. The seat is the pinned seam, else
    /// just after the selected page, else the end. No undo
    /// entry: the insert is a version-content write like the
    /// governed reorder's own drop, which records none either
    /// (its undo lives in the version history itself).
    /// The paste landing in its whole-fragment form (one
    /// birth at a version seam): every pre-form call site
    /// keeps its exact behavior through this wrapper.
    pub(super) fn paste_into_unit_detail(&mut self, bytes: &[u8]) {
        self.paste_into_unit_detail_form(bytes, false);
    }

    /// The #31 paste landing with the paste FORM the
    /// gesture carries (user supplement 2026-12-02): the
    /// form governs only the version-seam birth — per-page
    /// births one version per pasted page at the seam,
    /// whole births a single version holding them all
    /// (the #30 wall's 逐页成块 / 整组成块 pair, mirrored).
    /// Ctrl+V and the host channel carry per-page (the
    /// standing Ctrl+V rule); the bottom-bar buttons carry
    /// their own form. The page landing below (pages
    /// joining the shown sequence) has no form: a sequence
    /// insert is neither.
    pub(super) fn paste_into_unit_detail_form(&mut self, bytes: &[u8], per_page: bool) {
        // Version-seam landing (user ruling 2026-12-02): a
        // pinned VERSION-wall seam outranks the page landing
        // — the paste births a new version at the seam
        // instead of joining the draft sequence. A pin whose
        // rendition is no longer the displayed line is stale:
        // it drops here and the paste falls through to the
        // normal page landing.
        let vh_seam = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let (rid, seat) = st.vh_pinned_seam.clone()?;
            let rows = rendition_rows(&st.detail);
            // The pin fires only on the line it was pinned
            // on AND that line must be the displayed one
            // (the unit_101_body resolution: the selected
            // rendition, else the first).
            let shown_id = st
                .selected_rendition
                .clone()
                .filter(|id| rows.iter().any(|r| &r.rendition_id == id))
                .or_else(|| rows.first().map(|r| r.rendition_id.clone()))?;
            if rid != shown_id {
                return None;
            }
            Some((st.unit_id.clone(), rid, seat))
        })();
        if let Some((unit_id, rid, seat)) = vh_seam {
            // Copy language split (user ruling 2026-12-02
            // 23:28): different-language pages of an in-app
            // copy bind to the seam base version's pages
            // instead of birthing in this line; the rest
            // birth as they always did. None = not a split
            // case — the birth below is untouched.
            if let Some(rest) = self.copy_bind_split(
                bytes,
                &unit_id,
                &CutBindAnchor::Seam {
                    rendition_id: rid.clone(),
                    seat,
                },
            ) {
                if rest.halt {
                    return;
                }
                if rest.same_indices.is_empty() {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.vh_pinned_seam = None;
                        st.vh_seam_press = None;
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.msg = rest.note;
                    self.reload_unit_detail(&unit_id);
                    self.changed(Change::Units);
                    return;
                }
                let sub = match self.clip_pick_pages(bytes, &rest.same_indices) {
                    Ok(b) => b,
                    Err(e) => {
                        self.msg = format!("粘贴失败：{e}");
                        return;
                    }
                };
                self.paste_birth_at_seam(&sub, unit_id, rid, seat, per_page);
                if !rest.note.is_empty() {
                    self.msg = format!("{} · {}", self.msg, rest.note);
                }
                return;
            }
            self.paste_birth_at_seam(bytes, unit_id, rid, seat, per_page);
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.vh_pinned_seam.is_some() {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        let Some((unit_id, version_id, at)) = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let shown = unit_wall_shown_version(st, &self.lang_priority_codes())?;
            let version_id = s(&shown, "id");
            if version_id.is_empty() {
                return None;
            }
            let page_count = i(&shown, "page_count").max(0) as usize;
            let at = st
                .pinned_seam
                .map(|seat| seat.min(page_count))
                .or_else(|| {
                    st.selected_page.map(|sel| (sel + 1).min(page_count))
                })
                .unwrap_or(page_count);
            Some((st.unit_id.clone(), version_id, at))
        })() else {
            return;
        };
        // Copy language split (user ruling 2026-12-02
        // 23:28): different-language pages of an in-app
        // copy bind to the shown version's pages instead
        // of joining its sequence; the anchor-language
        // pages insert as they always did, through the
        // duplicate guard below on the surviving
        // sub-fragment alone. None = not a split case —
        // the landing below is untouched.
        let mut split_sub: Option<Vec<u8>> = None;
        let mut split_note = String::new();
        if let Some(rest) = self.copy_bind_split(
            bytes,
            &unit_id,
            &CutBindAnchor::Version {
                version_id: version_id.clone(),
            },
        ) {
            if rest.halt {
                return;
            }
            if rest.same_indices.is_empty() {
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    st.pinned_seam = None;
                    st.seam_press = None;
                    st.page_anchor = None;
                    st.page_sel.clear();
                }
                self.msg = rest.note;
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                return;
            }
            match self.clip_pick_pages(bytes, &rest.same_indices) {
                Ok(b) => {
                    split_note = rest.note;
                    split_sub = Some(b);
                }
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            }
        }
        let bytes: &[u8] = split_sub.as_deref().unwrap_or(bytes);
        // Duplicate guard (paste phase 2 item 3): the
        // whole segment already sits in the shown version's
        // page sequence, in order — the insert channel
        // would double it in silence. The shown version is
        // the insert's base (the held draft is seeded from
        // it, or IS it), so its sequence is the one the
        // pages would join. Checked before the seam is
        // consumed, so a refused paste keeps the seam armed
        // for a different fragment.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = (|| {
                    let ContentFrame::Unit(st) = self.content.stack.top() else {
                        return Vec::new();
                    };
                    unit_wall_shown_version(st, &self.lang_priority_codes())
                        .map(|v| version_page_ids(&v))
                        .unwrap_or_default()
                })();
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该模块中（同序），未重复插入",
                        frag.len()
                    );
                    return;
                }
            }
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.pinned_seam = None;
            st.seam_press = None;
            // The insert shifts every slot at and after the
            // landing: the page multi-selection clears with
            // the paste (the entry wall's commit discipline).
            st.page_anchor = None;
            st.page_sel.clear();
        }
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/insert-pages"),
            Some(json!({ "at": at, "data_base64": b64e(bytes) })),
        ) {
            Ok(resp) => {
                let held_id = resp
                    .get("version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| version_id.clone());
                self.msg = if held_id != version_id {
                    "已插入页面 · 已存入未定号草稿，发布时定号".into()
                } else {
                    format!("已插入到草稿第 {} 页之前", at + 1)
                };
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                // 卷入即转正 (user ruling 2026-12-03, both
                // draft forms): the paste named the shown
                // version, and when the pages filed into it
                // DIRECTLY (held_id == version_id) a draft
                // shown version formalizes in place with the
                // pasted pages inside. When the insert rode
                // a seeded draft instead (a published shown
                // version), the seed is a byproduct the
                // gesture never named — it is NOT formalized.
                // A failed formalization speaks through the
                // hook's own toast; the landing stands.
                if held_id == version_id {
                    self.formalize_working_version(&unit_id, &version_id);
                }
            }
            Err(e) => {
                self.msg = format!("插入页面失败：{e}");
            }
        }
        // The copy split's binding line rides the insert's
        // own line (user ruling 2026-12-02 23:28): the two
        // streams are one gesture, so its outcome is spoken
        // whole — on an insert failure the bindings that
        // landed are still reported, never hidden behind
        // the failure.
        if !split_note.is_empty() {
            self.msg = format!("{} · {}", self.msg, split_note);
        }
    }

    /// Birth version(s) at a version seam from a fragment,
    /// in the gesture's form (user supplement 2026-12-02):
    /// whole form — one birth holding every page (the
    /// standing seam landing); per-page form — one birth
    /// per page, each at the next seat down, so the born
    /// versions stand in the fragment's page order (every
    /// birth re-resolves the line, so seat + born keeps
    /// the sequence). Returns how many versions were born;
    /// the single-birth primitive speaks for itself on
    /// self.msg either way, and a multi-birth run replaces
    /// the last birth's line with the run's summary. A
    /// birth's success is read off its own summary line
    /// (the primitive's failure lines never carry it).
    pub(super) fn paste_birth_at_seam(
        &mut self,
        bytes: &[u8],
        unit_id: String,
        rendition_id: String,
        seat: usize,
        per_page: bool,
    ) -> usize {
        let total = qimu_core::pptx::Package::load(bytes)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        if !per_page || total <= 1 {
            self.paste_into_unit_version_seam(bytes, unit_id, rendition_id, seat);
            return if self.msg.contains("已在缝位新建版本") {
                1
            } else {
                0
            };
        }
        let mut born = 0usize;
        for i in 0..total {
            let single = match self.clip_pick_pages(bytes, &[i]) {
                Ok(p) => p,
                Err(_) => break,
            };
            self.paste_into_unit_version_seam(
                &single,
                unit_id.clone(),
                rendition_id.clone(),
                seat + born,
            );
            if self.msg.contains("已在缝位新建版本") {
                born += 1;
            } else {
                break;
            }
        }
        if born > 1 {
            self.msg = format!("已在缝位逐页新建 {born} 个版本");
        }
        born
    }

    /// The version-seam paste landing (user ruling
    /// 2026-12-02): the pasted pages birth a NEW version at
    /// the pinned seat of the displayed rendition line — the
    /// version holds only the pasted pages, born published
    /// with the number the core's insert-at cascade assigns
    /// (the base's minor bump, newer numbers shifting up).
    /// The pin is consumed before the call (the page
    /// landing's discipline: a failed paste leaves no stale
    /// pin armed). The whole step is ONE Ctrl+Z entry: the
    /// pre/post whole-line snapshots ride the undo payload
    /// and the core restores numbers + positions under its
    /// own guards. No duplicate guard: versions share pages
    /// by reference as a matter of course (a seeded draft
    /// copies the head's pages), so the page wall's
    /// same-sequence refusal has no meaning here.
    pub(super) fn paste_into_unit_version_seam(
        &mut self,
        bytes: &[u8],
        unit_id: String,
        rendition_id: String,
        seat: usize,
    ) {
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法在缝位新建版本".into();
            return;
        };
        // Resolve the seam against the CURRENT line: the
        // base is the version displayed immediately older
        // than the seat (None at the tail seat).
        let base_id = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let rows = rendition_rows(&st.detail);
            let row = rows.iter().find(|r| r.rendition_id == rendition_id)?;
            let versions = display_versions(row);
            if versions.is_empty() {
                return None;
            }
            let seat = seat.min(versions.len());
            Some(versions.get(seat).map(|v| s(v, "id")))
        })();
        let Some(base_id) = base_id else {
            self.msg = "版本线已变化，缝位新建版本未执行".into();
            return;
        };
        let pre = local.undo_snapshot_version_line(&rendition_id);
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
        }
        match self.call_work(
            "POST",
            &format!("/v1/renditions/{rendition_id}/insert-version-at"),
            Some(json!({
                "base_version_id": base_id,
                "data_base64": b64e(bytes),
            })),
        ) {
            Ok(resp) => {
                let ver = resp.get("version").cloned().unwrap_or(Value::Null);
                let new_id = s(&ver, "id");
                let semver = s(&ver, "semver");
                let pages = i(&ver, "page_count").max(0);
                let shifts: Vec<(String, String)> = resp
                    .get("shifts")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter().map(|sh| (s(sh, "from"), s(sh, "to"))).collect()
                    })
                    .unwrap_or_default();
                self.msg = if shifts.is_empty() {
                    craft_i18n::fmt(
                        &tr("已在缝位新建版本 {semver}（粘贴 {pages} 页）"),
                        &[("semver", &semver), ("pages", &pages.to_string())],
                    )
                } else {
                    let cascade = shifts
                        .iter()
                        .map(|(f, t)| format!("{f} → {t}"))
                        .collect::<Vec<_>>()
                        .join("、");
                    craft_i18n::fmt(
                        &tr("已在缝位新建版本 {semver}（粘贴 {pages} 页）· 级联顺移：{shifts}"),
                        &[
                            ("semver", &semver),
                            ("pages", &pages.to_string()),
                            ("shifts", &cascade),
                        ],
                    )
                };
                // Undo registration, only with a complete
                // pre-image: the pre snapshot must cover the
                // displayed line (it is the guard image the
                // core checks the post state against).
                if !new_id.is_empty() {
                    if let (Some(pre), Some(post)) = (
                        pre,
                        local.undo_snapshot_version_line(&rendition_id),
                    ) {
                        let covers = (|| {
                            let ContentFrame::Unit(st) = self.content.stack.top()
                            else {
                                return false;
                            };
                            let rows = rendition_rows(&st.detail);
                            let Some(row) = rows
                                .iter()
                                .find(|r| r.rendition_id == rendition_id)
                            else {
                                return false;
                            };
                            display_versions(row).iter().all(|v| {
                                pre.iter().any(|sn| sn.row.id == s(v, "id"))
                            })
                        })();
                        if covers {
                            self.push_undo(
                                format!("缝位新建版本 {semver}"),
                                UndoAction::InsertedVersionAt {
                                    unit_id: unit_id.clone(),
                                    rendition_id: rendition_id.clone(),
                                    new_version_id: new_id,
                                    pre,
                                    post,
                                },
                            );
                        }
                    }
                }
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
            }
            Err(e) => {
                self.msg = format!("新建版本失败：{e}");
            }
        }
    }

    /// A unit's detail payload without navigating: the open
    /// frame's own copy when it shows this unit, else a fresh
    /// read through the work channel.
    fn unit_detail_snapshot(&mut self, unit_id: &str) -> Option<Value> {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                return Some(st.detail.clone());
            }
        }
        self.call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()
    }

    /// The language-split landing shared by the #31 merge
    /// gestures (user ruling 2026-12-02): the incoming pages
    /// do NOT join the target's page wall — each is bound to
    /// a page of the anchor version, paired by sequence
    /// order (incoming page k pairs with anchor page k;
    /// incoming pages past the anchor's end all pair with
    /// its last page — one anchor page may hold many bound
    /// pages). The incoming pages stay in their own block;
    /// nothing is removed anywhere. Rows land through the
    /// plain binding doors (same-unit, or cross with the
    /// page entity named) — deliberately NOT through
    /// apply_page_binding, whose occupation replacement is
    /// #105 / bind-panel semantics: a merge-split binds
    /// additionally, it never steals a page another binding
    /// holds. `pair_offset` is the batch position this
    /// call's first page holds in a wider incoming batch
    /// (a copy split binds per source group; the pairing
    /// counts the whole different-language batch, so a
    /// later group continues where the earlier one left
    /// off); a drag split passes the drop slot so the
    /// binding lands on the page the drop — and its toast —
    /// names, not the first page. Returns (landed,
    /// added_ids): pairs standing at the end (pre-existing
    /// rows count as landed, never as added) and the ids
    /// this call minted.
    fn bind_split_batch(
        &mut self,
        owner_unit_id: &str,
        anchor_version_id: &str,
        anchor_len: usize,
        pair_offset: usize,
        source_unit_id: &str,
        source_version_id: &str,
        source_pages: &[(String, i64)],
    ) -> (usize, Vec<String>) {
        let total = source_pages.len();
        if total == 0 || anchor_len == 0 {
            return (0, Vec::new());
        }
        let before = self.fetch_page_bindings(owner_unit_id).unwrap_or_default();
        let before_ids: Vec<String> = before.iter().map(|b| s(b, "id")).collect();
        let stands = |rows: &[Value], from_slot: i64, to_slot: i64| {
            rows.iter().any(|b| {
                s(b, "from_version_id") == anchor_version_id
                    && i(b, "from_slot") == from_slot
                    && s(b, "to_version_id") == source_version_id
                    && i(b, "to_slot") == to_slot
            })
        };
        let mut landed = 0usize;
        for (k, (page_id, src_slot)) in source_pages.iter().enumerate() {
            let anchor_slot = (pair_offset + k).min(anchor_len - 1) as i64;
            if stands(&before, anchor_slot, *src_slot) {
                landed += 1;
                continue;
            }
            let mut body = json!({
                "from_version_id": anchor_version_id,
                "from_slot": anchor_slot,
                "to_version_id": source_version_id,
                "to_slot": src_slot,
            });
            if source_unit_id != owner_unit_id {
                body["to_page_id"] = json!(page_id);
            }
            if self
                .call_work(
                    "POST",
                    &format!("/v1/units/{owner_unit_id}/page-bindings"),
                    Some(body),
                )
                .is_ok()
            {
                landed += 1;
            }
        }
        if landed == 0 {
            return (0, Vec::new());
        }
        let after = self.fetch_page_bindings(owner_unit_id).unwrap_or_default();
        let mut added_ids: Vec<String> = Vec::new();
        for (k, (_, src_slot)) in source_pages.iter().enumerate() {
            let anchor_slot = (pair_offset + k).min(anchor_len - 1) as i64;
            if let Some(row) = after.iter().find(|b| {
                !before_ids.contains(&s(b, "id"))
                    && s(b, "from_version_id") == anchor_version_id
                    && i(b, "from_slot") == anchor_slot
                    && s(b, "to_version_id") == source_version_id
                    && i(b, "to_slot") == *src_slot
            }) {
                let id = s(row, "id");
                if !added_ids.contains(&id) {
                    added_ids.push(id);
                }
            }
        }
        (landed, added_ids)
    }

    /// One Ctrl+Z entry for a landed split batch (the
    /// standing binding-write undo shape, D10): the undo
    /// drops the minted rows and nothing else — the pages
    /// and both blocks are never touched by it.
    fn push_bind_split_undo(&mut self, owner_unit_id: &str, added_ids: Vec<String>) {
        if added_ids.is_empty() {
            return;
        }
        let n = added_ids.len();
        self.push_undo(
            format!("绑定 {n} 页"),
            UndoAction::PageBindings {
                unit_id: owner_unit_id.to_string(),
                removed: Vec::new(),
                added_ids,
            },
        );
    }

    /// A deferred cut's language-split attempt at one #31
    /// landing (user ruling 2026-12-02). None = not a split
    /// case — the languages match or could not be positively
    /// resolved — and the caller falls through to the
    /// standing merge path untouched. Some(()) = the split
    /// spoke for itself: fully landed (the record is
    /// consumed WITHOUT removing any page — a binding is a
    /// reference, the source block stands untouched), or
    /// refused / partial (the record and the seam pin stand,
    /// exactly like a refused move).
    fn cut_bind_split(
        &mut self,
        cut: &PendingCut,
        open_unit_id: &str,
        anchor: &CutBindAnchor,
    ) -> Option<()> {
        let open_detail = self.unit_detail_snapshot(open_unit_id)?;
        let src_detail = if cut.unit_id == open_unit_id {
            open_detail.clone()
        } else {
            self.unit_detail_snapshot(&cut.unit_id)?
        };
        let src_lang = detail_version_lang(&src_detail, &cut.version_id)?;
        let src_page_ids = detail_version_page_ids(&src_detail, &cut.version_id)?;
        let mut source_pages: Vec<(String, i64)> = Vec::new();
        for pid in &cut.page_ids {
            let slot = src_page_ids.iter().position(|p| p == pid)? as i64;
            source_pages.push((pid.clone(), slot));
        }
        let (anchor_vid, anchor_ids, anchor_lang) = match anchor {
            CutBindAnchor::Seam {
                rendition_id,
                seat,
            } => {
                let (vid, ids) = seam_anchor_version(&open_detail, rendition_id, *seat)?;
                let lang = detail_version_lang(&open_detail, &vid)?;
                (vid, ids, lang)
            }
            CutBindAnchor::Version { version_id } => {
                let ids = detail_version_page_ids(&open_detail, version_id)?;
                let lang = detail_version_lang(&open_detail, version_id)?;
                (version_id.clone(), ids, lang)
            }
        };
        if src_lang == anchor_lang {
            return None;
        }
        if anchor_ids.is_empty() {
            self.say(tr("绑定失败：目标版本没有页面可配对（源页未动，待剪切保留）"));
            return Some(());
        }
        // 卷入即转正 (user ruling 2026-12-03): the cut's
        // binding names the source version and the anchor —
        // a working draft on either side takes its number
        // first, in place, through the matched channel
        // (binding same-number, user ruling 2026-12-03) so
        // the pair shares one number. A failed
        // formalization refuses the split like any refused
        // landing: the record and the source pages stand.
        let Some(src_num) = self.formalize_bind_version(
            &cut.unit_id,
            &cut.version_id,
            Some((open_unit_id, anchor_vid.as_str())),
            None,
        ) else {
            return Some(());
        };
        let ov = (!src_num.is_empty()).then_some(src_num.as_str());
        if self
            .formalize_bind_version(
                open_unit_id,
                &anchor_vid,
                Some((cut.unit_id.as_str(), cut.version_id.as_str())),
                ov,
            )
            .is_none()
        {
            return Some(());
        }
        let total = source_pages.len();
        let (landed, added) = self.bind_split_batch(
            open_unit_id,
            &anchor_vid,
            anchor_ids.len(),
            0,
            &cut.unit_id,
            &cut.version_id,
            &source_pages,
        );
        if landed == 0 {
            self.say(tr("绑定失败：绑定未能写入（源页未动，待剪切保留）"));
            return Some(());
        }
        self.push_bind_split_undo(open_unit_id, added);
        if landed < total {
            self.msg = craft_i18n::fmt(
                tr("已绑定 {landed}/{total} 页（语言不同，按绑定处理）· 剪切未完成：待剪切保留"),
                &[
                    ("landed", &landed.to_string()),
                    ("total", &total.to_string()),
                ],
            );
            self.reload_unit_detail(open_unit_id);
            self.changed(Change::Units);
            return Some(());
        }
        self.clear_pending_cut();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.pinned_seam = None;
            st.seam_press = None;
            st.page_anchor = None;
            st.page_sel.clear();
        }
        self.reload_unit_detail(open_unit_id);
        self.changed(Change::Units);
        self.say(craft_i18n::fmt(
            tr("已将 {total} 页按序绑定（{lang}，语言不同未并入页面）· 源页保留，剪切完成"),
            &[
                ("total", &total.to_string()),
                ("lang", &lang_display_name(&src_lang)),
            ],
        ));
        Some(())
    }

    /// A copy gesture's language split at one #31 landing
    /// (user ruling 2026-12-02 23:28, extending the merge
    /// split to copy-paste). None = not a split case — no
    /// standing copy provenance for this fragment, a
    /// language that could not be positively resolved, an
    /// anchor with no pages to pair with, or every page
    /// already the anchor's language — and the caller runs
    /// the standing paste path on the whole fragment,
    /// untouched. Some(rest) = the split spoke: the
    /// different-language pages are bound (one undo step
    /// for the whole batch, the cut split's shape), and
    /// the caller lands only rest.same_indices through the
    /// standing path — or finishes on the note alone when
    /// none remain. The provenance record is never
    /// consumed (a copy pastes again; the source pages
    /// never move), and a partial bind is reported as it
    /// stands while the anchor-language pages still land.
    fn copy_bind_split(
        &mut self,
        bytes: &[u8],
        open_unit_id: &str,
        anchor: &CutBindAnchor,
    ) -> Option<CopySplitRest> {
        let record = self.clip_copy_source_validate(bytes)?;
        let open_detail = self.unit_detail_snapshot(open_unit_id)?;
        let (anchor_vid, anchor_ids, anchor_lang) = match anchor {
            CutBindAnchor::Seam {
                rendition_id,
                seat,
            } => {
                let (vid, ids) = seam_anchor_version(&open_detail, rendition_id, *seat)?;
                let lang = detail_version_lang(&open_detail, &vid)?;
                (vid, ids, lang)
            }
            CutBindAnchor::Version { version_id } => {
                let ids = detail_version_page_ids(&open_detail, version_id)?;
                let lang = detail_version_lang(&open_detail, version_id)?;
                (version_id.clone(), ids, lang)
            }
        };
        if anchor_ids.is_empty() {
            return None;
        }
        // Every page's source language and slot resolved
        // up front: the split is only ever decided on
        // positively-known languages (the merge split's
        // standing discipline), so any miss retires the
        // whole split, never half of it.
        let mut src_details: Vec<(String, Value)> = Vec::new();
        let mut resolved: Vec<(String, i64)> = Vec::with_capacity(record.pages.len());
        for (page_id, src_unit, src_version) in &record.pages {
            let pos = match src_details.iter().position(|(u, _)| u == src_unit) {
                Some(p) => p,
                None => {
                    let detail = self.unit_detail_snapshot(src_unit)?;
                    src_details.push((src_unit.clone(), detail));
                    src_details.len() - 1
                }
            };
            let detail = &src_details[pos].1;
            let lang = detail_version_lang(detail, src_version)?;
            let ids = detail_version_page_ids(detail, src_version)?;
            let slot = ids.iter().position(|p| p == page_id)? as i64;
            resolved.push((lang, slot));
        }
        let mut same_indices: Vec<usize> = Vec::new();
        // The different-language pages, grouped by source
        // (unit, version) with fragment order kept; the
        // pair offset walks the whole different-language
        // batch, so pairing runs by the batch's sequence
        // order exactly as the cut split pairs its batch.
        let mut groups: Vec<((String, String), Vec<(String, i64)>)> = Vec::new();
        let mut diff_langs: Vec<String> = Vec::new();
        for (idx, ((page_id, src_unit, src_version), (lang, slot))) in
            record.pages.iter().zip(resolved.iter()).enumerate()
        {
            if *lang == anchor_lang {
                same_indices.push(idx);
            } else {
                if !diff_langs.contains(lang) {
                    diff_langs.push(lang.clone());
                }
                let key = (src_unit.clone(), src_version.clone());
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, pages)) => pages.push((page_id.clone(), *slot)),
                    None => groups.push((key, vec![(page_id.clone(), *slot)])),
                }
            }
        }
        if groups.is_empty() {
            return None;
        }
        // 卷入即转正 (user ruling 2026-12-03): the copy's
        // bindings name the anchor and every different-
        // language source version — a working draft on any
        // side takes its number first, in place, through
        // the matched channel (binding same-number, user
        // ruling 2026-12-03): with ONE source group the
        // anchor pairs with that source; with several, the
        // anchor formalizes first and every source then
        // matches the anchor's resulting number, so the
        // whole bound set shares one number. A failed
        // formalization halts the split like a failed bind
        // write (the standing halt shape below): nothing is
        // pasted, the copy itself stands.
        let anchor_partner = if groups.len() == 1 {
            Some((groups[0].0 .0.as_str(), groups[0].0 .1.as_str()))
        } else {
            None
        };
        let Some(anchor_num) = self.formalize_bind_version(
            open_unit_id,
            &anchor_vid,
            anchor_partner,
            None,
        ) else {
            return Some(CopySplitRest {
                same_indices: Vec::new(),
                note: String::new(),
                halt: true,
            });
        };
        for ((src_unit, src_version), _) in &groups {
            let ov = (!anchor_num.is_empty()).then_some(anchor_num.as_str());
            if self
                .formalize_bind_version(
                    src_unit,
                    src_version,
                    Some((open_unit_id, anchor_vid.as_str())),
                    ov,
                )
                .is_none()
            {
                return Some(CopySplitRest {
                    same_indices: Vec::new(),
                    note: String::new(),
                    halt: true,
                });
            }
        }
        let diff_total: usize = groups.iter().map(|(_, p)| p.len()).sum();
        let mut landed = 0usize;
        let mut added_all: Vec<String> = Vec::new();
        let mut pair_offset = 0usize;
        for ((src_unit, src_version), pages) in &groups {
            let (n, added) = self.bind_split_batch(
                open_unit_id,
                &anchor_vid,
                anchor_ids.len(),
                pair_offset,
                src_unit,
                src_version,
                pages,
            );
            landed += n;
            added_all.extend(added);
            pair_offset += pages.len();
        }
        if landed == 0 {
            self.say(tr("绑定失败：绑定未能写入（未粘贴）"));
            return Some(CopySplitRest {
                same_indices: Vec::new(),
                note: String::new(),
                halt: true,
            });
        }
        self.push_bind_split_undo(open_unit_id, added_all);
        let names = diff_langs
            .iter()
            .map(|l| lang_display_name(l))
            .collect::<Vec<_>>()
            .join("、");
        let note = if landed < diff_total {
            craft_i18n::fmt(
                tr("已绑定 {landed}/{total} 页（{names}，语言不同未并入页面）· 源页保留"),
                &[
                    ("landed", &landed.to_string()),
                    ("total", &diff_total.to_string()),
                    ("names", &names),
                ],
            )
        } else {
            craft_i18n::fmt(
                tr("已将 {landed} 页按序绑定（{names}，语言不同未并入页面）· 源页保留"),
                &[("landed", &landed.to_string()), ("names", &names)],
            )
        };
        Some(CopySplitRest {
            same_indices,
            note,
            halt: false,
        })
    }

    /// #31 landing of a deferred cut (stage 3): the cut
    /// pages MOVE into the open block through the core's
    /// atomic move-pages. The landing resolution mirrors
    /// paste_into_unit_detail exactly — a pinned VERSION
    /// seam outranks the page landing; the page landing's
    /// position is the page seam / just after the selected
    /// page / the end — with move semantics at each seat:
    ///
    /// - Version seam: the seam births the cut pages as
    ///   new version(s) in the gesture's form (per-page:
    ///   one version per page; whole: a single version),
    ///   and the cut then completes — the pages leave the
    ///   source endpoint through the governed remove
    ///   channel (user supplement 2026-12-02, superseding
    ///   the stage-3 degrade-to-copy at this seat). The
    ///   move's pre-flight runs before any birth, and the
    ///   removal leg runs only when every birth landed.
    /// - Page landing: the move runs source -> the shown
    ///   line's editable endpoint (the shown draft/working
    ///   version itself, or the working draft a sealed
    ///   shown version seeds — stage-1 contract), at the
    ///   resolved position clamped to the target's length.
    ///   Source and target resolving to the same version
    ///   collapse into the primitive's same-version form.
    ///   A version card selected on the displayed line
    ///   retargets the landing to that version, appended
    ///   at its end (same supplement).
    ///
    /// The record is consumed only when the move has
    /// landed; every refusal keeps it and says the source
    /// pages did not move.
    pub(super) fn move_cut_into_unit_detail(&mut self, cut: PendingCut, per_page: bool) {
        // Version-seam resolution, the copy path's head
        // hook verbatim (keep in step with
        // paste_into_unit_detail): a pin fires only on the
        // displayed line.
        let vh_seam = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let (rid, seat) = st.vh_pinned_seam.clone()?;
            let rows = rendition_rows(&st.detail);
            let shown_id = st
                .selected_rendition
                .clone()
                .filter(|id| rows.iter().any(|r| &r.rendition_id == id))
                .or_else(|| rows.first().map(|r| r.rendition_id.clone()))?;
            if rid != shown_id {
                return None;
            }
            Some((st.unit_id.clone(), rid, seat))
        })();
        if let Some((unit_id, rid, seat)) = vh_seam {
            // Language split (user ruling 2026-12-02): cut
            // pages of another language do not birth versions
            // in this line — they bind to the seam base
            // version's pages instead, and the cut completes
            // as a binding. A None from the split (same
            // language, or the languages could not be
            // positively resolved) falls through to the
            // birth + move below, untouched.
            if self
                .cut_bind_split(
                    &cut,
                    &unit_id,
                    &CutBindAnchor::Seam {
                        rendition_id: rid.clone(),
                        seat,
                    },
                )
                .is_some()
            {
                return;
            }
            // Seam landing of a cut (user supplement
            // 2026-12-02): the seam births the cut pages
            // as new version(s) — per-page or whole, the
            // gesture's form — and the cut then COMPLETES:
            // the pages leave the source endpoint through
            // the governed remove channel, so the gesture
            // is a move, not the copy the stage-3 landing
            // degraded to. The move's pre-flight (endpoint,
            // snapshot, never-empty) runs BEFORE any
            // birth: a refused move births nothing and
            // keeps both the record and the pin. The
            // removal leg runs only when every birth
            // landed; a partial run keeps the record and
            // says the source pages stayed (the born
            // versions stand as copies).
            let eff_src = match self.move_editable_endpoint(&cut.version_id) {
                Ok(v) => v,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
            let (src_before_ids, moved_snaps) =
                match self.cut_move_snapshot(&eff_src, &cut.page_ids) {
                    Ok(pair) => pair,
                    Err(e) => {
                        self.say(format!("移动失败：{e}（源页未动）"));
                        return;
                    }
                };
            if src_before_ids.len() == cut.page_ids.len() {
                self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
                return;
            }
            let Some(bytes) = self.clip_cut_fragment_bytes() else {
                return;
            };
            let total = qimu_core::pptx::Package::load(&bytes)
                .ok()
                .and_then(|p| qimu_core::pptx::slides(&p).ok())
                .map(|v| v.len())
                .unwrap_or(cut.page_ids.len());
            let born =
                self.paste_birth_at_seam(&bytes, unit_id.clone(), rid, seat, per_page);
            if born == 0 {
                // The birth spoke for itself; the record
                // stands and the source is untouched.
                return;
            }
            if born < total {
                self.msg = format!("{} · 剪切未完成：源页未移走，待剪切保留", self.msg);
                return;
            }
            match self.remove_pages_with_undo(
                &cut.unit_id,
                &eff_src,
                src_before_ids,
                moved_snaps,
            ) {
                Ok(()) => {
                    self.clear_pending_cut();
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.msg = format!("{} · 源页已移走，剪切完成", self.msg);
                    self.reload_unit_detail(&unit_id);
                    // 卷入即转正 (user ruling 2026-12-03,
                    // both draft forms): the completed cut
                    // named its source version — a draft
                    // source formalizes in place now that
                    // its pages have left it. (The born
                    // versions are numbered at birth.) A
                    // failed formalization speaks through
                    // the hook's own toast; the landing
                    // stands.
                    self.formalize_working_version(&cut.unit_id, &cut.version_id);
                }
                Err(e) => {
                    self.msg = format!(
                        "{} · 剪切按复制处理：源页保留，待剪切未消费（移除失败：{e}）",
                        self.msg
                    );
                }
            }
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.vh_pinned_seam.is_some() {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        // Page landing position, the copy path's
        // resolution verbatim: the shown version, the
        // pinned page seam else just after the selected
        // page else the end — unless a version card is
        // selected on the displayed line (user supplement
        // 2026-12-02): the card is the gesture's most
        // recent, most specific aim, so the move targets
        // THAT version and appends at its end; the wall's
        // page seam pin yields to the card (and is
        // consumed with the commit, as on every landing).
        let Some((unit_id, _shown_version_id, dst_input, at)) = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let shown = unit_wall_shown_version(st, &self.lang_priority_codes())?;
            let version_id = s(&shown, "id");
            if version_id.is_empty() {
                return None;
            }
            let page_count = i(&shown, "page_count").max(0) as usize;
            let rows = rendition_rows(&st.detail);
            let row = rows
                .iter()
                .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
                .or_else(|| rows.first());
            let card_target: Option<(String, usize)> = (|| {
                let row = row?;
                if st.selected_working_card {
                    return row
                        .working
                        .as_ref()
                        .map(|v| (s(v, "id"), i(v, "page_count").max(0) as usize));
                }
                let vid = st.selected_version.clone()?;
                let v = row
                    .working
                    .iter()
                    .chain(row.versions.iter())
                    .find(|v| s(v, "id") == vid)?;
                Some((vid, i(v, "page_count").max(0) as usize))
            })();
            match card_target {
                Some((target_id, target_len)) => {
                    Some((st.unit_id.clone(), version_id, target_id, target_len))
                }
                None => {
                    let at = st
                        .pinned_seam
                        .map(|seat| seat.min(page_count))
                        .or_else(|| st.selected_page.map(|sel| (sel + 1).min(page_count)))
                        .unwrap_or(page_count);
                    Some((st.unit_id.clone(), version_id.clone(), version_id, at))
                }
            }
        })() else {
            return;
        };
        // Language split (user ruling 2026-12-02): cut
        // pages of another language do not move into the
        // targeted version — they bind to its pages instead,
        // paired by sequence order, and stay in their own
        // block. A None from the split (same language, or
        // the languages could not be positively resolved)
        // falls through to the move below, untouched.
        if self
            .cut_bind_split(
                &cut,
                &unit_id,
                &CutBindAnchor::Version {
                    version_id: dst_input.clone(),
                },
            )
            .is_some()
        {
            return;
        }
        // Effective endpoints (stage-1 contract: the
        // primitive only writes draft / working versions;
        // a sealed endpoint lands on its rendition's
        // working draft).
        let eff_src = match self.move_editable_endpoint(&cut.version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let eff_dst = match self.move_editable_endpoint(&dst_input) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let (src_before_ids, moved_snaps) = match self.cut_move_snapshot(&eff_src, &cut.page_ids) {
            Ok(pair) => pair,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let page_count = cut.page_ids.len();
        if eff_src == eff_dst {
            // Same-version form: dst_pos addresses the
            // sequence AFTER the moved pages leave it
            // (stage-1 contract), so the landing position
            // shifts left by the moved pages that stood
            // before it.
            let moved_before = moved_snaps.iter().filter(|r| r.slot < at).count();
            // The clamp keeps a card-targeted append (its
            // `at` names the CARD's length, which a seeded
            // endpoint's sequence need not share) inside
            // the post-removal sequence.
            let dst_pos = (at - moved_before).min(src_before_ids.len() - page_count);
            // Already standing as one block exactly at
            // the landing: the gesture is satisfied
            // without a write.
            let in_place = moved_snaps
                .iter()
                .enumerate()
                .all(|(i, r)| r.slot == dst_pos + i);
            if in_place {
                self.clear_pending_cut();
                self.say("所选页面已在此处，未移动");
                return;
            }
            let mut dst_after_ids: Vec<String> = src_before_ids
                .iter()
                .filter(|id| !cut.page_ids.contains(id))
                .cloned()
                .collect();
            for (i, pid) in cut.page_ids.iter().enumerate() {
                dst_after_ids.insert(dst_pos + i, pid.clone());
            }
            match self.call_move_pages(&eff_src, &eff_dst, &cut.page_ids, Some(dst_pos)) {
                Ok(_) => {
                    self.push_undo(
                        format!("移动 {page_count} 页"),
                        UndoAction::MovedVersionPages {
                            src_version_id: eff_src.clone(),
                            src_unit_id: cut.unit_id.clone(),
                            src_before_ids: src_before_ids.clone(),
                            moved: moved_snaps,
                            legs: vec![MovedPageLeg {
                                dst_version_id: eff_dst.clone(),
                                dst_unit_id: unit_id.clone(),
                                dst_before_ids: src_before_ids,
                                dst_after_ids,
                                dst_pos,
                                page_ids: cut.page_ids.clone(),
                                dst_created_unit: false,
                            }],
                        },
                    );
                    self.clear_pending_cut();
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.reload_unit_detail(&unit_id);
                    self.changed(Change::Units);
                    // 卷入即转正 (user ruling 2026-12-03,
                    // both draft forms): source and target
                    // are the one named version here — a
                    // draft formalizes in place with the
                    // moved pages inside it, now that the
                    // move has landed. A failure speaks
                    // through the hook's own toast and
                    // suppresses the success line.
                    let src_ok =
                        self.formalize_working_version(&cut.unit_id, &cut.version_id);
                    let dst_ok = self.formalize_working_version(&unit_id, &dst_input);
                    if src_ok && dst_ok {
                        self.say(format!("已移动 {page_count} 页"));
                    }
                }
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                }
            }
            return;
        }
        // Cross-version: the never-empty-source rule,
        // refused before the call.
        if src_before_ids.len() == page_count {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let Some(dst_before_ids) = self
            .local
            .as_ref()
            .and_then(|l| l.redo_snapshot_version_page_ids(&eff_dst))
        else {
            self.say("移动失败：目标版本不在本地库中（源页未动）");
            return;
        };
        let dst_pos = at.min(dst_before_ids.len());
        let mut dst_after_ids = dst_before_ids.clone();
        for (i, pid) in cut.page_ids.iter().enumerate() {
            dst_after_ids.insert(dst_pos + i, pid.clone());
        }
        match self.call_move_pages(&eff_src, &eff_dst, &cut.page_ids, Some(dst_pos)) {
            Ok(resp) => {
                // Anchor the undo to the versions the
                // move's report names (the effective
                // endpoints, echoed back after the write).
                let src_id = resp
                    .get("src_version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| eff_src.clone());
                let dst_id = resp
                    .get("dst_version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| eff_dst.clone());
                self.push_undo(
                    format!("移动 {page_count} 页"),
                    UndoAction::MovedVersionPages {
                        src_version_id: src_id,
                        src_unit_id: cut.unit_id.clone(),
                        src_before_ids,
                        moved: moved_snaps,
                        legs: vec![MovedPageLeg {
                            dst_version_id: dst_id,
                            dst_unit_id: unit_id.clone(),
                            dst_before_ids,
                            dst_after_ids,
                            dst_pos,
                            page_ids: cut.page_ids.clone(),
                            dst_created_unit: false,
                        }],
                    },
                );
                self.clear_pending_cut();
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    st.pinned_seam = None;
                    st.seam_press = None;
                    st.page_anchor = None;
                    st.page_sel.clear();
                }
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                // 卷入即转正 (user ruling 2026-12-03, both
                // draft forms): the move named both versions
                // and has now landed — a draft on either side
                // formalizes in place, AFTER the landing (the
                // fixed order: formalizing first would seed
                // the endpoints and strand the pages outside
                // the versions the gesture named). A failure
                // speaks through the hook's own toast and
                // suppresses the success line; the landing
                // stands and stays undoable.
                let src_ok =
                    self.formalize_working_version(&cut.unit_id, &cut.version_id);
                let dst_ok = self.formalize_working_version(&unit_id, &dst_input);
                if src_ok && dst_ok {
                    if eff_dst != dst_input {
                        self.say(format!(
                            "已移动 {page_count} 页 · 已存入未定号草稿，发布时定号"
                        ));
                    } else {
                        self.say(format!("已移动 {page_count} 页"));
                    }
                }
            }
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
            }
        }
    }

    /// After a page leaves the open block's shown version
    /// through a drag move: the wall's slot-addressed
    /// selections retire or shift down past the removed
    /// slot (the folder drop's tail, verbatim — the
    /// reorder drop's discipline).
    fn shift_wall_selection_after_removal(&mut self, unit_id: &str, slot: usize) {
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                st.page_anchor = None;
                st.page_sel.clear();
                if let Some(sel) = st.selected_page {
                    st.selected_page = match sel.cmp(&slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(sel - 1),
                        std::cmp::Ordering::Less => Some(sel),
                    };
                }
                if let Some(UnitVisualSel::Page(s)) = st.visual_sel {
                    st.visual_sel = match s.cmp(&slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => {
                            Some(UnitVisualSel::Page(s - 1))
                        }
                        std::cmp::Ordering::Less => Some(UnitVisualSel::Page(s)),
                    };
                }
            }
        }
    }

    /// 卷入即转正 (user ruling 2026-12-03): when a drag /
    /// cut / copy gesture is about to trigger a binding or
    /// a grouping that NAMES a version, a draft caught in
    /// the gesture — as the source or as the target — first
    /// formalizes IN PLACE (the same row keeps its id, so
    /// every reference the gesture is about to write stays
    /// valid), and only then does the gesture land. Drafts
    /// the gesture does not touch are never formalized.
    /// BOTH draft forms count (scope ruling 2026-12-03
    /// 10:36): the working draft takes its number through
    /// the standing publish-working channel, and a parked
    /// draft (status "draft") through its own publish-draft
    /// channel. Since the unnumbered-draft ruling
    /// (2026-12-03), BOTH forms are unnumbered, so both
    /// take their number at this publish, by the same bump
    /// (see formalize_bump): there is no preallocated
    /// number left to keep. Returns whether the caller may
    /// proceed: a version that is not a draft needs
    /// nothing and passes; a failed publish refuses the
    /// gesture with its own toast, before anything else
    /// has moved. The formalization itself records NO undo
    /// entry — publishing is not undoable anywhere in this
    /// app, and the gesture's own undo (bindings removal,
    /// the merge inverse) restores page content while the
    /// version keeps the number it took.
    pub(super) fn formalize_working_version(
        &mut self,
        unit_id: &str,
        version_id: &str,
    ) -> bool {
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            // Nothing can be verified — and nothing may be
            // published blind (core would refuse a
            // non-working version anyway). The gesture
            // proceeds unformalized, exactly as it did
            // before this rule existed.
            return true;
        };
        let Some(version) = find_version(&detail, version_id) else {
            return true;
        };
        let status = s(version, "status");
        if status == "draft" {
            // Parked draft: publish-draft WITH the shared
            // formalize bump (the empty note leaves the
            // draft's stored note standing).
            let bump = formalize_bump(&detail, version_id);
            return match self.call_work(
                "POST",
                &format!("/v1/versions/{version_id}/publish-draft"),
                Some(json!({ "note": "", "bump": bump })),
            ) {
                Ok(_) => true,
                Err(e) => {
                    self.say(format!("草稿转正失败：{e}（动作未执行）"));
                    false
                }
            };
        }
        if status != "working" {
            return true;
        }
        let bump = formalize_bump(&detail, version_id);
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/publish-working"),
            Some(json!({ "note": "", "bump": bump })),
        ) {
            Ok(_) => true,
            Err(e) => {
                self.say(format!("草稿转正失败：{e}（动作未执行）"));
                false
            }
        }
    }

    /// Binding same-number (user ruling 2026-12-03): the
    /// binding-involvement sibling of
    /// formalize_working_version. When a BINDING gesture
    /// (never a merge or a move — those keep the standing
    /// helper) catches a draft, the draft formalizes in
    /// place exactly as there, with one difference: a draft
    /// whose binding counterpart already carries a number
    /// takes the COUNTERPART's number verbatim (core's
    /// matched publish) instead of bumping, so the bound
    /// pair shares one number while the binding stands.
    /// Since the unnumbered-draft ruling (2026-12-03) BOTH
    /// draft forms are unnumbered, so the matched path now
    /// serves the parked draft (publish-draft with
    /// match_version_id) exactly as it serves the working
    /// draft; a pair of still-unnumbered drafts resolves
    /// like a pair of working drafts — the side formalized
    /// first bumps, the second matches it. `partner` names
    /// the counterpart version (its unit may differ —
    /// cross-block binding); `partner_number` lets a caller
    /// that has JUST formalized the counterpart within this
    /// same gesture pass the number it took, since the open
    /// frame's cached detail would still show the
    /// counterpart unnumbered. Returns the number the
    /// version carries afterwards ("" when it carries none
    /// — not a draft, or unverifiable), or None when a
    /// publish failed: the failure toast is already spoken
    /// and the gesture must stop, exactly as with
    /// formalize_working_version.
    pub(super) fn formalize_bind_version(
        &mut self,
        unit_id: &str,
        version_id: &str,
        partner: Option<(&str, &str)>,
        partner_number: Option<&str>,
    ) -> Option<String> {
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            // Unverifiable: proceed unformalized, the
            // standing posture (see formalize_working_version).
            return Some(String::new());
        };
        let Some(version) = find_version(&detail, version_id) else {
            return Some(String::new());
        };
        let status = s(version, "status");
        if status != "draft" && status != "working" {
            return Some(s(version, "semver"));
        }
        // Resolve the counterpart's number — the caller's
        // fresh override first, else the counterpart's own
        // row as its store reports it now. Only a PUBLISHED
        // counterpart lends its number: drafts are
        // unnumbered (2026-12-03) and have none to lend, so
        // a still-unnumbered counterpart lends nothing and
        // this draft takes the standing bump — the
        // counterpart, formalized after it in the same
        // gesture, then matches THIS number in turn.
        let match_num: Option<String> = partner_number
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let (p_unit, p_vid) = partner?;
                let p_detail = self.unit_detail_snapshot(p_unit)?;
                let pv = find_version(&p_detail, p_vid)?;
                let pst = s(pv, "status");
                let num = s(pv, "semver");
                if pst == "normal" && !num.is_empty() {
                    Some(num)
                } else {
                    None
                }
            });
        // The draft's own publish channel: publish-draft for
        // the parked form, publish-working for the working
        // form — both accept the matched number the same
        // way since the unnumbered-draft ruling.
        let route = if status == "draft" {
            format!("/v1/versions/{version_id}/publish-draft")
        } else {
            format!("/v1/versions/{version_id}/publish-working")
        };
        if let (Some((_, p_vid)), Some(_)) = (partner, &match_num) {
            return match self.call_work(
                "POST",
                &route,
                Some(json!({ "note": "", "match_version_id": p_vid })),
            ) {
                Ok(resp) => Some(
                    resp.get("version")
                        .map(|v| s(v, "semver"))
                        .unwrap_or_default(),
                ),
                Err(e) => {
                    self.say(format!("草稿转正失败：{e}（动作未执行）"));
                    None
                }
            };
        }
        let bump = formalize_bump(&detail, version_id);
        match self.call_work(
            "POST",
            &route,
            Some(json!({ "note": "", "bump": bump })),
        ) {
            Ok(resp) => Some(
                resp.get("version")
                    .map(|v| s(v, "semver"))
                    .unwrap_or_default(),
            ),
            Err(e) => {
                self.say(format!("草稿转正失败：{e}（动作未执行）"));
                None
            }
        }
    }

    /// Version card dropped onto another version card
    /// (user ruling 2026-12-03): the source version's
    /// pages run through the standing page-level language
    /// split — the merge gestures' own semantics, widened
    /// from one page to the whole version. Different
    /// language: every source page binds to the target's
    /// pages in sequence order (overflow onto the target's
    /// last page, bind_split_batch's caliber) and the
    /// source stands untouched. Same language: every page
    /// moves into the target （成组） and the source
    /// dissolves — see merge_version_card_same_lang. A
    /// working draft on either side formalizes first
    /// （卷入即转正）; an unresolved language on either
    /// side refuses the whole gesture — a card drop never
    /// half-lands on a guess.
    pub(super) fn drag_merge_version_card(
        &mut self,
        unit_id: &str,
        source_version_id: &str,
        target_version_id: &str,
    ) {
        if source_version_id == target_version_id {
            self.say("源版本与目标版本相同，未执行");
            return;
        }
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("并入失败：无法读取模块（源版本未动）");
            return;
        };
        let (Some(src_lang), Some(dst_lang)) = (
            detail_version_lang(&detail, source_version_id),
            detail_version_lang(&detail, target_version_id),
        ) else {
            self.say("并入失败：无法确认版本语言（源版本未动）");
            return;
        };
        if src_lang != dst_lang {
            // Binding involvement: both sides formalize
            // through the matched channel (binding
            // same-number, user ruling 2026-12-03) — the
            // side formalized second takes the first side's
            // resulting number, so the bound pair shares
            // one number whichever side carried one first.
            let Some(src_num) = self.formalize_bind_version(
                unit_id,
                source_version_id,
                Some((unit_id, target_version_id)),
                None,
            ) else {
                return;
            };
            let ov = (!src_num.is_empty()).then_some(src_num.as_str());
            if self
                .formalize_bind_version(
                    unit_id,
                    target_version_id,
                    Some((unit_id, source_version_id)),
                    ov,
                )
                .is_none()
            {
                return;
            }
            let anchor_ids =
                detail_version_page_ids(&detail, target_version_id).unwrap_or_default();
            let src_ids =
                detail_version_page_ids(&detail, source_version_id).unwrap_or_default();
            if anchor_ids.is_empty() {
                self.say("绑定失败：目标版本没有页面可配对（源版本未动）");
                return;
            }
            if src_ids.is_empty() {
                self.say("绑定失败：源版本没有页面可绑定");
                return;
            }
            let source_pages: Vec<(String, i64)> = src_ids
                .iter()
                .enumerate()
                .map(|(idx, pid)| (pid.clone(), idx as i64))
                .collect();
            let total = source_pages.len();
            let (landed, added) = self.bind_split_batch(
                unit_id,
                target_version_id,
                anchor_ids.len(),
                0,
                unit_id,
                source_version_id,
                &source_pages,
            );
            if landed == 0 {
                self.say("绑定失败：绑定未能写入（源版本未动）");
                return;
            }
            self.push_bind_split_undo(unit_id, added);
            self.reload_unit_detail(unit_id);
            self.changed(Change::Units);
            if landed < total {
                self.say(format!(
                    "已绑定 {landed}/{total} 页（{}，语言不同未并入页面）· 源版本保留",
                    lang_display_name(&src_lang)
                ));
            } else {
                self.say(format!(
                    "已将 {total} 页按序绑定（{}，语言不同未并入页面）· 源版本保留",
                    lang_display_name(&src_lang)
                ));
            }
            return;
        }
        // Merge involvement: the standing formalize, one
        // number per side — same-number is a binding-only
        // rule and never reaches a merge.
        if !self.formalize_working_version(unit_id, source_version_id) {
            return;
        }
        if !self.formalize_working_version(unit_id, target_version_id) {
            return;
        }
        self.merge_version_card_same_lang(
            unit_id,
            source_version_id,
            target_version_id,
            &detail,
        );
    }

    /// The same-language half of the version-card drop:
    /// the source version's whole page sequence appends
    /// into the target's editable endpoint (a published
    /// target receives through its seeded working draft —
    /// the standing move governance, never an in-place
    /// rewrite of a published row) through the governed
    /// insert channel, and the source then dissolves
    /// through the standing version delete (its publish
    /// pin guard included). A refused dissolve rolls the
    /// insert back out, so the gesture is atomic-or-
    /// nothing. The undo is ONE MergedVersion entry: the
    /// source's full capture (row + tags + bindings, taken
    /// before the insert) against the endpoint's pre /
    /// post rows — core's undo writes the endpoint back
    /// and resurrects the source exactly (the #30 card
    /// merge's snapshot discipline, one version over).
    fn merge_version_card_same_lang(
        &mut self,
        unit_id: &str,
        source_version_id: &str,
        target_version_id: &str,
        detail: &Value,
    ) {
        // The local snapshots are taken one at a time and
        // owned outright — no store borrow may be held
        // across the &mut self landings between them (the
        // drag_move_page_to_version discipline).
        let snap_full = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version_full(source_version_id));
        let Some((src_row, src_tags, src_bindings)) = snap_full else {
            self.say("并入失败：源版本不在本地库中（源版本未动）");
            return;
        };
        let src_ids =
            detail_version_page_ids(detail, source_version_id).unwrap_or_default();
        if src_ids.is_empty() {
            self.say("并入失败：源版本没有页面可并入");
            return;
        }
        let eff_dst = match self.move_editable_endpoint(target_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("并入失败：{e}（源版本未动）"));
                return;
            }
        };
        if eff_dst == source_version_id {
            self.say("并入失败：目标版本的草稿即来源版本（未执行）");
            return;
        }
        let snap_pre = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(&eff_dst));
        let Some(dst_pre) = snap_pre else {
            self.say("并入失败：目标版本不在本地库中（源版本未动）");
            return;
        };
        let frag = match self.version_fragment_bytes(source_version_id) {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("并入失败：{e}（源版本未动）"));
                return;
            }
        };
        if let Err(e) = self.call_work(
            "POST",
            &format!("/v1/versions/{eff_dst}/insert-pages"),
            Some(json!({
                "at": dst_pre.page_count.max(0) as usize,
                "data_base64": b64e(&frag),
            })),
        ) {
            self.say(format!("并入失败：{e}（源版本未动）"));
            return;
        }
        // The insert landed. From here the gesture must
        // either complete (dissolve + undo entry) or roll
        // the insert back out — never strand a copy.
        let rollback_insert = |app: &mut Self| {
            let _ = app.call_work(
                "POST",
                &format!("/v1/versions/{eff_dst}/remove-pages"),
                Some(json!({ "page_ids": src_ids })),
            );
        };
        let snap_post = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(&eff_dst));
        let Some(dst_post) = snap_post else {
            rollback_insert(self);
            self.say("并入失败：无法记录目标版本状态（源版本未动）");
            return;
        };
        if let Err(e) = self.call_work(
            "POST",
            &format!("/v1/versions/{source_version_id}/delete"),
            None,
        ) {
            rollback_insert(self);
            self.say(format!("并入失败：{e}（源版本未动）"));
            return;
        }
        let n = src_ids.len();
        self.push_undo(
            format!("并入版本（{n} 页）"),
            UndoAction::MergedVersion {
                unit_id: unit_id.to_string(),
                src: src_row,
                src_tags,
                src_bindings,
                dst_pre,
                dst_post,
            },
        );
        self.reload_unit_detail(unit_id);
        self.changed(Change::Units);
        if eff_dst != target_version_id {
            self.say(format!(
                "已将源版本全部 {n} 页并入目标版本的未定号草稿（源版本已消解）"
            ));
        } else {
            self.say(format!("已将源版本全部 {n} 页并入目标版本（源版本已消解）"));
        }
    }

    /// Page-wall drag dropped on a version card (user
    /// supplement 2026-12-02): the one dragged page moves
    /// into the target version — through both versions'
    /// editable endpoints (a published target receives
    /// through its seeded working draft; the page lands
    /// in the draft only), appended at the target's end —
    /// with the folder drop's discipline verbatim:
    /// atomic move or nothing, the never-empty source
    /// refused up front, one MovedVersionPages undo
    /// entry, the wall's selection shifting with the
    /// commit.
    pub(super) fn drag_move_page_to_version(
        &mut self,
        unit_id: &str,
        src_version_id: &str,
        page_id: &str,
        slot: usize,
        target_version_id: &str,
    ) {
        // Language split (user ruling 2026-12-02): a page
        // dropped on a version of ANOTHER language does not
        // move — it binds to that version's pages, paired by
        // sequence order (its own ordinal, clamped to the
        // target's last page), and stays in its own version.
        // An unresolved language on either side refuses the
        // whole gesture (user ruling 2026-12-03 18:51,
        // aligning this path with the version-card drop):
        // a page whose language cannot be confirmed never
        // silently degrades into the plain move below.
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("移动失败：无法读取模块（源页未动）");
            return;
        };
        let (Some(src_lang), Some(dst_lang)) = (
            detail_version_lang(&detail, src_version_id),
            detail_version_lang(&detail, target_version_id),
        ) else {
            self.say("移动失败：无法确认版本语言（源页未动）");
            return;
        };
        if src_lang != dst_lang {
                    let anchor_ids =
                        detail_version_page_ids(&detail, target_version_id)
                            .unwrap_or_default();
                    if anchor_ids.is_empty() {
                        self.say(tr("绑定失败：目标版本没有页面可配对（源页未动）"));
                        return;
                    }
                    // 卷入即转正 (user ruling 2026-12-03):
                    // the binding names both versions, so a
                    // working draft on either side takes its
                    // number first, in place, before the
                    // binding lands — through the matched
                    // channel (binding same-number, user
                    // ruling 2026-12-03), so the pair shares
                    // one number. A failed formalization
                    // stops the gesture with its own toast.
                    let Some(src_num) = self.formalize_bind_version(
                        unit_id,
                        src_version_id,
                        Some((unit_id, target_version_id)),
                        None,
                    ) else {
                        return;
                    };
                    let ov = (!src_num.is_empty()).then_some(src_num.as_str());
                    if self
                        .formalize_bind_version(
                            unit_id,
                            target_version_id,
                            Some((unit_id, src_version_id)),
                            ov,
                        )
                        .is_none()
                    {
                        return;
                    }
                    let anchor_slot = slot.min(anchor_ids.len() - 1);
                    let (landed, added) = self.bind_split_batch(
                        unit_id,
                        target_version_id,
                        anchor_ids.len(),
                        anchor_slot,
                        unit_id,
                        src_version_id,
                        &[(page_id.to_string(), slot as i64)],
                    );
                    if landed == 0 {
                        self.say(tr("绑定失败：绑定未能写入（源页未动）"));
                        return;
                    }
                    self.push_bind_split_undo(unit_id, added);
                    self.reload_unit_detail(unit_id);
                    self.changed(Change::Units);
                    self.say(craft_i18n::fmt(
                        tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页（语言不同，未并入页面）"),
                        &[
                            ("from", &(anchor_slot + 1).to_string()),
                            ("lang", &lang_display_name(&src_lang)),
                            ("to", &(slot + 1).to_string()),
                        ],
                    ));
                    return;
        }
        let page_ids = [page_id.to_string()];
        let eff_src = match self.move_editable_endpoint(src_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let eff_dst = match self.move_editable_endpoint(target_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        if eff_src == eff_dst {
            self.say("页面已在此版本，未移动");
            return;
        }
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, &page_ids) {
                Ok(pair) => pair,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
        if src_before_ids.len() == 1 {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let Some(dst_before_ids) = self
            .local
            .as_ref()
            .and_then(|l| l.redo_snapshot_version_page_ids(&eff_dst))
        else {
            self.say("移动失败：目标版本不在本地库中（源页未动）");
            return;
        };
        let dst_pos = dst_before_ids.len();
        if let Err(e) = self.call_move_pages(&eff_src, &eff_dst, &page_ids, None) {
            self.say(format!("移动失败：{e}（源页未动）"));
            return;
        }
        let mut dst_after_ids = dst_before_ids.clone();
        dst_after_ids.push(page_id.to_string());
        self.push_undo(
            "移动 1 页".to_string(),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src.clone(),
                src_unit_id: unit_id.to_string(),
                src_before_ids,
                moved: moved_snaps,
                legs: vec![MovedPageLeg {
                    dst_version_id: eff_dst.clone(),
                    dst_unit_id: unit_id.to_string(),
                    dst_before_ids,
                    dst_after_ids,
                    dst_pos,
                    page_ids: page_ids.to_vec(),
                    dst_created_unit: false,
                }],
            },
        );
        self.shift_wall_selection_after_removal(unit_id, slot);
        self.reload_unit_detail(unit_id);
        self.changed(Change::Units);
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the move named both versions and the page
        // has now landed — a draft on either side formalizes
        // in place. AFTER the landing, on purpose (the
        // diagnosis' fixed order): formalizing first would
        // turn the version normal, and the editable-endpoint
        // rule would then divert the page into a fresh seed,
        // stranding it outside the very version the gesture
        // grouped it with; the source is symmetric (its page
        // must leave the draft itself, not a seed of its
        // published form). A failed formalization speaks
        // through the hook's own toast and suppresses the
        // success line; the landing itself stands and stays
        // undoable.
        let src_ok = self.formalize_working_version(unit_id, src_version_id);
        let dst_ok = self.formalize_working_version(unit_id, target_version_id);
        if src_ok && dst_ok {
            if eff_dst != target_version_id {
                self.say("已移动 1 页 · 已存入未定号草稿，发布时定号");
            } else {
                self.say("已移动 1 页");
            }
        }
    }

    /// Page-wall drag dropped on a version seam band
    /// (user supplement 2026-12-02): the seam births a
    /// new version holding only the dragged page, and
    /// the page then leaves the source endpoint through
    /// the governed remove channel — the drag form of
    /// the cut seam paste's move completion, with the
    /// same pre-flight (endpoint, snapshot, never-empty)
    /// before any birth and the same honest degrade (a
    /// failed removal leaves the page in the source and
    /// the born version standing as a copy).
    pub(super) fn drag_move_page_to_seam(
        &mut self,
        unit_id: &str,
        src_version_id: &str,
        page_id: &str,
        slot: usize,
        rendition_id: &str,
        seat: usize,
    ) {
        // Language split (user ruling 2026-12-02): a page
        // dropped on a seam of ANOTHER language's line does
        // not birth a version there — it binds to the seam
        // base version's pages instead, paired by sequence
        // order, and stays in its own version. An
        // unresolved language on either side refuses the
        // whole gesture (user ruling 2026-12-03 18:51,
        // aligning this path with the version-card drop):
        // a page whose language cannot be confirmed never
        // silently degrades into the birth + move below.
        let Some(detail) = self.unit_detail_snapshot(unit_id) else {
            self.say("移动失败：无法读取模块（源页未动）");
            return;
        };
        let line_lang = rendition_rows(&detail)
            .iter()
            .find(|r| r.rendition_id == rendition_id)
            .map(|r| {
                let code = lang_code_of(&r.lang);
                if code.is_empty() {
                    "zh".to_string()
                } else {
                    code
                }
            });
        let (Some(src_lang), Some(line_lang)) = (
            detail_version_lang(&detail, src_version_id),
            line_lang,
        ) else {
            self.say("移动失败：无法确认版本语言（源页未动）");
            return;
        };
        if src_lang != line_lang {
                    let anchor = seam_anchor_version(&detail, rendition_id, seat);
                    let Some((anchor_vid, anchor_ids)) = anchor else {
                        self.say(tr("绑定失败：目标版本线没有页面可配对（源页未动）"));
                        return;
                    };
                    if anchor_ids.is_empty() {
                        self.say(tr("绑定失败：目标版本没有页面可配对（源页未动）"));
                        return;
                    }
                    // 卷入即转正 (user ruling 2026-12-03):
                    // the seam bind names the source version
                    // and the anchor — a working draft on
                    // either side takes its number first,
                    // through the matched channel (binding
                    // same-number, user ruling 2026-12-03).
                    let Some(src_num) = self.formalize_bind_version(
                        unit_id,
                        src_version_id,
                        Some((unit_id, anchor_vid.as_str())),
                        None,
                    ) else {
                        return;
                    };
                    let ov = (!src_num.is_empty()).then_some(src_num.as_str());
                    if self
                        .formalize_bind_version(
                            unit_id,
                            &anchor_vid,
                            Some((unit_id, src_version_id)),
                            ov,
                        )
                        .is_none()
                    {
                        return;
                    }
                    let anchor_slot = slot.min(anchor_ids.len() - 1);
                    let (landed, added) = self.bind_split_batch(
                        unit_id,
                        &anchor_vid,
                        anchor_ids.len(),
                        anchor_slot,
                        unit_id,
                        src_version_id,
                        &[(page_id.to_string(), slot as i64)],
                    );
                    if landed == 0 {
                        self.say(tr("绑定失败：绑定未能写入（源页未动）"));
                        return;
                    }
                    self.push_bind_split_undo(unit_id, added);
                    self.reload_unit_detail(unit_id);
                    self.changed(Change::Units);
                    self.say(craft_i18n::fmt(
                        tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页（语言不同，未并入页面）"),
                        &[
                            ("from", &(anchor_slot + 1).to_string()),
                            ("lang", &lang_display_name(&src_lang)),
                            ("to", &(slot + 1).to_string()),
                        ],
                    ));
                    return;
        }
        let page_ids = [page_id.to_string()];
        let eff_src = match self.move_editable_endpoint(src_version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, &page_ids) {
                Ok(pair) => pair,
                Err(e) => {
                    self.say(format!("移动失败：{e}（源页未动）"));
                    return;
                }
            };
        if src_before_ids.len() == 1 {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let Some(snap) = moved_snaps.first() else {
            return;
        };
        let bytes = match b64d(&snap.frag_b64) {
            Ok(b) => b,
            Err(_) => {
                self.say("移动失败：页面片段损坏（源页未动）");
                return;
            }
        };
        let born = self.paste_birth_at_seam(
            &bytes,
            unit_id.to_string(),
            rendition_id.to_string(),
            seat,
            false,
        );
        if born == 0 {
            // The birth spoke for itself; the source is
            // untouched.
            return;
        }
        match self.remove_pages_with_undo(unit_id, &eff_src, src_before_ids, moved_snaps) {
            Ok(()) => {
                self.shift_wall_selection_after_removal(unit_id, slot);
                self.msg = format!("{} · 源页已移走，移动完成", self.msg);
                self.reload_unit_detail(unit_id);
            }
            Err(e) => {
                self.msg = format!(
                    "{} · 源页移除失败（{e}），该页按复制处理",
                    self.msg
                );
            }
        }
        // 卷入即转正 (user ruling 2026-12-03, both draft
        // forms): the gesture named the source version and
        // its page now stands in the born version — a draft
        // source formalizes in place, after the removal leg
        // (formalizing first would seed the endpoint and
        // the page would leave the seed, not the draft).
        // The born version needs nothing (numbered at
        // birth). A failed formalization speaks through the
        // hook's own toast; the landing stands.
        self.formalize_working_version(unit_id, src_version_id);
    }

    pub(super) fn unit_101_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        let rows = rendition_rows(&st.detail);
        let Some(first) = rows.first() else {
            return;
        };
        // (The bind session enters this frame through
        // start_bind31_pick, which lands the frame on the
        // clicked module's line before the frame renders —
        // the entry owns the landing; the body only runs its
        // entry default below.)
        if st
            .selected_rendition
            .as_ref()
            .is_none_or(|id| rows.iter().all(|r| &r.rendition_id != id))
        {
            // Entry default (language priority, user ruling
            // 2026-12-02): land on the highest-priority
            // language this block has — the global list
            // walked in order — not blindly the lead row.
            // This branch only runs when no valid pick is
            // recorded, so a line the user switched to while
            // inside is never overridden; the resolution is
            // the default, the manual pick is the exception.
            // The owned set and the landing are read off the
            // VERSIONS' own languages (per-version model,
            // user ruling 2026-12-03): the hit language lands
            // on the row holding its group representative
            // (use-marked first, else latest published), or
            // any row holding that language when no row has a
            // representative for it.
            let owned: Vec<String> = rows
                .iter()
                .flat_map(|r| {
                    r.working
                        .iter()
                        .chain(r.versions.iter())
                        .map(|v| version_own_lang(v, &r.lang))
                        .collect::<Vec<_>>()
                })
                .collect();
            let resolved = resolve_priority_lang(&self.lang_priority_codes(), &owned)
                .and_then(|code| {
                    rows.iter()
                        .find(|r| row_lang_group_rep(r, &code).is_some())
                        .or_else(|| rows.iter().find(|r| row_has_lang(r, &code)))
                });
            st.selected_rendition = Some(resolved.unwrap_or(first).rendition_id.clone());
            // A re-landing supersedes any earlier switch
            // landing on this frame.
            st.wall_lang_pin = None;
        }
        let selected_id = st.selected_rendition.clone().unwrap_or_default();
        let Some(row) = rows.iter().find(|r| r.rendition_id == selected_id) else {
            return;
        };
        let shown_version = row_shown_version_pinned(
            row,
            wall_lang_pin_of(st),
            &self.lang_priority_codes(),
        );
        let Some(shown_version) = shown_version else {
            return;
        };
        // The shown version's OWN language (per-version
        // model, user ruling 2026-12-03); the row's birth
        // language stands in while the stamp is empty.
        let shown = UnitVersion {
            rendition_id: row.rendition_id.clone(),
            form: row.form.clone(),
            lang: version_own_lang(&shown_version, &row.lang),
            version: shown_version,
        };
        let mut acts: Vec<DetailAct> = Vec::new();
        // No top space of this body's own (user ruling
        // 2026-12-01): the header-to-first-section gap is the
        // std_title B segment (5 + 15) composed once at the end
        // of unit_header_ui. The former add_space(20) here
        // (.dsec margin-top 20, DIFFERENCES 差 25) stacked on
        // top of the framed box's own composite.
        self.unit_thumbs_ui(ui, st, &rows, &shown, &mut acts);
        self.unit_history_ui(ui, st, &mut acts);
        let unit_id = st.unit_id.clone();
        // The bind confirm flow reads the frame's own binding
        // snapshot (the same one the wall rendered from).
        let bindings = st.bindings.clone();
        for act in acts {
            self.run_detail_act(&unit_id, &bindings, act);
        }
    }

    fn unit_thumbs_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        rows: &[RendRow],
        shown: &UnitVersion,
        acts: &mut Vec<DetailAct>,
    ) {
        let version_id = s(&shown.version, "id");
        let page_count = i(&shown.version, "page_count").max(0) as usize;
        // The bind session on this frame (user ruling
        // 2026-12-03): the anchor block's own detail hosts
        // the session's entry frame — its page wall stands
        // down as context (drags and the rendition switch
        // belong to the session's own gestures: the version
        // cards' double-click dive and the thumbnails
        // face's page picks).
        let bind_here: Option<usize> = match &self.pick {
            Some(PickState::Bind { light, .. }) if light.unit_id == st.unit_id => {
                Some(light.slot)
            }
            _ => None,
        };
        // Version tag for every card of the wall (user
        // ruling 2026-12-01): the shown version's number in
        // the version line's bigver chip form, worn at the
        // head of the card's tag row — now that the wall
        // follows the in-use version rather than always the
        // newest, the card itself says which version its
        // pages belong to. Accent-filled while the shown
        // version IS the in-use one (the bigver chip's own
        // accent rule); the working draft wears the working
        // card's label, unfilled.
        let shown_semver = s(&shown.version, "semver");
        let shown_tag_label = if shown_semver.is_empty() {
            tr("未定号").to_string()
        } else {
            format!("v{shown_semver}")
        };
        let order_codes = self.lang_priority_codes();
        let shown_tag_accent = rows
            .iter()
            .find(|r| r.rendition_id == shown.rendition_id)
            .and_then(|r| row_using_version(r, &order_codes))
            .is_some_and(|v| s(&v, "id") == version_id);
        let targets = binding_targets(&st.detail, &version_id);
        let lang_codes = self.bind_lang_codes(&shown.lang, &targets);
        ui.horizontal(|ui| {
            // Section title (16px strong, plain line box): the
            // title-to-grid distance is carried by the explicit
            // add_space(10) after this row — the settings
            // section_title construction. A RichText line_height
            // does NOT create that distance: the egui layouter
            // centers the glyphs in the taller line box, so half
            // the gain lands above the text (the failed
            // 2026-12-01 line-height attempt).
            ui.label(egui::RichText::new("页面缩略图").strong().size(16.0));
            if let Some(pick) = &st.bind_pick {
                ui.label(
                    egui::RichText::new(format!(
                        "为第 {} 页挑{}页——单击缩略图完成绑定",
                        pick.from_slot + 1,
                        pick.target_lang.to_uppercase()
                    ))
                    .color(palette_color(ACCENT_DEEP)),
                );
                if ui.small_button("取消挑选").clicked() {
                    st.bind_pick = None;
                }
            }
            if let Some(anchor_slot) = bind_here {
                ui.label(
                    egui::RichText::new(craft_i18n::fmt(
                        tr("为第 {page} 页绑定——双击下方版本卡进入缩略图选页"),
                        &[("page", (anchor_slot + 1).to_string().as_str())],
                    ))
                    .color(palette_color(ACCENT_DEEP)),
                );
            }
            // Language-group switch: the prototype's segctl
            // form, right-aligned on the section title row.
            // Since the language-per-version ruling
            // (2026-12-03, design decision 2) the switch
            // lists LANGUAGE GROUPS (form × version
            // language), not rendition containers — a
            // rendition can host versions of several
            // languages now. Only shown when the block has
            // several groups. Segment labels carry the
            // language name only (user ruling 2026-12-03:
            // no form prefix). Picking a group lands
            // selected_rendition on the row of the group's
            // representative version (the in-use version
            // where one is marked, else the latest
            // published, else the group's first version) AND
            // pins the wall to that version
            // (wall_lang_pin): the rendition write alone
            // changed nothing the wall shows when both
            // groups live in the same row, because the
            // shown derivation never looked at the picked
            // language (the switch read as dead, user
            // report 2026-12-03). The other internal state
            // keys (draft slots, use marks) are unchanged.
            // During the bind pick the frame's group is
            // pinned to the target language, so the switch
            // stands down.
            let seg_groups: Vec<(String, String, String, String, String)> = {
                // (form, lang code) -> (label, rep rendition
                // id, rep version id, rep is the row's
                // in-use version)
                let mut acc: Vec<(String, String, String, String, String, bool)> = Vec::new();
                for r in rows {
                    let own_of = |v: &Value| -> String {
                        let own = s(v, "lang");
                        if own.is_empty() {
                            r.lang.clone()
                        } else {
                            own
                        }
                    };
                    let mut langs: Vec<String> = Vec::new();
                    if let Some(w) = &r.working {
                        let l = own_of(w);
                        if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                            langs.push(l);
                        }
                    }
                    for v in &r.versions {
                        let l = own_of(v);
                        if !langs.iter().any(|x| lang_code_of(x) == lang_code_of(&l)) {
                            langs.push(l);
                        }
                    }
                    let using = row_using_version(r, &order_codes);
                    for lang in langs {
                        let code = lang_code_of(&lang);
                        let in_group = |v: &Value| lang_code_of(&own_of(v)) == code;
                        let using_rep = using.as_ref().filter(|u| in_group(u));
                        let rep = using_rep
                            .map(|u| (true, s(u, "id")))
                            .or_else(|| {
                                r.versions
                                    .iter()
                                    .find(|v| s(v, "status") == "normal" && in_group(v))
                                    .map(|v| (false, s(v, "id")))
                            })
                            .or_else(|| {
                                r.versions
                                    .iter()
                                    .find(|v| in_group(v))
                                    .map(|v| (false, s(v, "id")))
                            })
                            .or_else(|| {
                                r.working
                                    .as_ref()
                                    .filter(|w| in_group(w))
                                    .map(|w| (false, s(w, "id")))
                            });
                        let Some((is_using, rep_vid)) = rep else {
                            continue;
                        };
                        match acc.iter_mut().find(|(f, c, _, _, _, _)| {
                            f == &r.form && c == &code
                        }) {
                            Some(slot) => {
                                if is_using && !slot.5 {
                                    slot.2 = lang.clone();
                                    slot.3 = r.rendition_id.clone();
                                    slot.4 = rep_vid;
                                    slot.5 = true;
                                }
                            }
                            None => acc.push((
                                r.form.clone(),
                                code,
                                lang,
                                r.rendition_id.clone(),
                                rep_vid,
                                is_using,
                            )),
                        }
                    }
                }
                acc.into_iter()
                    .map(|(form, code, label, rid, rep_vid, _)| (label, rid, form, code, rep_vid))
                    .collect()
            };
            if seg_groups.len() > 1 && bind_here.is_none() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let labels: Vec<String> =
                        seg_groups.iter().map(|(l, _, _, _, _)| l.clone()).collect();
                    let shown_row = rows
                        .iter()
                        .find(|r| r.rendition_id == shown.rendition_id);
                    let shown_lang = {
                        let own = s(&shown.version, "lang");
                        if own.is_empty() {
                            shown_row.map(|r| r.lang.clone()).unwrap_or_default()
                        } else {
                            own
                        }
                    };
                    let shown_form = shown_row.map(|r| r.form.clone()).unwrap_or_default();
                    let shown_code = lang_code_of(&shown_lang);
                    let active = seg_groups
                        .iter()
                        .position(|(_, _, f, c, _)| f == &shown_form && c == &shown_code)
                        .unwrap_or(0);
                    let label_refs: Vec<&str> = labels.iter().map(|l| l.as_str()).collect();
                    if let Some(next) = segmented(ui, &label_refs, active, SegStyle::Soft) {
                        st.selected_rendition = Some(seg_groups[next].1.clone());
                        // Pin the wall to the group's
                        // representative version, or the
                        // switch changes nothing the wall
                        // shows (see the construction note).
                        st.wall_lang_pin = Some(seg_groups[next].4.clone());
                        st.selected_version = None;
                        st.selected_working_card = false;
                        st.selected_page = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                        st.wp_press = None;
                        st.wp_drag = None;
                        // The switch kills the version and
                        // page lights with their functional
                        // fields.
                        st.visual_sel = None;
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.bind_pick = None;
                        st.bind_panel = None;
                        st.thumb_cell_h.clear();
                        st.hist_card_h.clear();
                    }
                });
            }
        });
        // Section gap under the title row: the standard
        // section construction — the ambient item spacing (5)
        // plus this add_space(10), the same 15 the settings
        // section_title leaves under its title. The
        // item-spacing zeroing for the first row's junction
        // below is unchanged; this space rides on top of it
        // via the cursor.
        ui.add_space(10.0);
        let picking = st.bind_pick.is_some() || bind_here.is_some();
        // Wall page drag (user ruling 2026-11-25 21:22): EVERY
        // shown version's wall is draggable — drafts and the
        // working draft reorder in place, a published version's
        // drop lands in the unnumbered working draft through
        // the governed core entry. Only id-less pages (stock
        // that never entity-ized) cannot be addressed, so the
        // drag stays off there. The per-slot rects are collected
        // during the wall's draw and resolved afterwards, the
        // N4 showroom wall's pattern.
        let draggable = !picking
            && page_count >= 2
            && shown
                .version
                .get("pages")
                .and_then(Value::as_array)
                .is_some_and(|pages| {
                    pages.len() == page_count
                        && pages.iter().all(|p| !s(p, "id").is_empty())
                });
        let mut thumb_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut cell_rects: Vec<(usize, egui::Rect)> = Vec::new();
        // T1 (visual pass 2026-11-26): the prototype has NO
        // hint line above the wall — the section title is
        // followed directly by the thumb grid (renderDetail
        // @2597 concatenation). The draft/working drag hint
        // that stood here is removed; the drag itself is
        // unchanged (seam + ghost still teach it in motion).
        // Width standard (user ruling 2026-11-30): this
        // wall's thumbnails follow #6 — the shared
        // showroom_columns rule at the 280 minimum — instead
        // of the prototype grid's own minmax(230px, 1fr)
        // math, so at the same window width a #101 thumb
        // cell is exactly a #6 card wide. The -4 below
        // stays: it is this cell's own frame back-out, not
        // a width rule.
        let (cols, cell_w) = showroom_columns(ui, 280.0);
        let inner_w = (cell_w - 4.0).max(120.0);
        if (inner_w - st.thumb_cell_w).abs() > 0.5 {
            st.thumb_cell_h.clear();
            st.thumb_cell_w = inner_w;
        }
        // The first row is placed with item_spacing.y = 0 (see
        // the title-row comment above); the saved value is
        // restored as soon as the first row is placed, so the
        // junctions between rows keep their normal spacing.
        let saved_spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        for row_start in (0..page_count).step_by(cols) {
            let row_end = (row_start + cols).min(page_count);
            let row_target = (row_start..row_end)
                .filter_map(|slot| st.thumb_cell_h.get(&slot))
                .fold(0.0f32, |a, &h| a.max(h));
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for slot in row_start..row_end {
                    let own_natural = st.thumb_cell_h.get(&slot).copied().unwrap_or(0.0);
                    let pad = (row_target - own_natural).max(0.0);
                    let frame_resp = egui::Frame::NONE
                        .fill(palette_color(PANEL_BG))
                        // Outer .thumb-frame turns accent when selected;
                        // thumb_response_art_framed paints no inner
                        // outline in any state (its hover stroke read
                        // as an unwanted extra border, user report
                        // 2026-11-30), so this frame's stroke is the
                        // only border the tile ever wears.
                        .stroke(egui::Stroke::new(
                            1.5,
                            if matches!(&st.visual_sel, Some(UnitVisualSel::Page(s)) if *s == slot)
                                || unit_page_is_selected(st, slot)
                            {
                                ACCENT
                            } else {
                                palette_color(LINE_34)
                            },
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(0))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(inner_w);
                                let response = self.thumb_response_art_framed(
                                    ui,
                                    &version_id,
                                    slot,
                                    inner_w,
                                    &format!("{} / {}", slot + 1, page_count),
                                    &page_title(&shown.version, slot),
                                );
                                thumb_rects.push((slot, response.rect));
                                if picking {
                                    if response.clicked() {
                                        if let Some(pick) = st.bind_pick.clone() {
                                            acts.push(DetailAct::Bind(PageBindingRequest {
                                                unit_id: st.unit_id.clone(),
                                                from_version_id: pick.from_version_id,
                                                from_slot: pick.from_slot,
                                                to_version_id: pick.to_version_id,
                                                to_slot: slot as i64,
                                            }));
                                            st.bind_pick = None;
                                        }
                                    }
                                } else {
                                    // While a page drag is armed the
                                    // release belongs to the drop, not
                                    // to the click (N4's rule).
                                    if response.clicked() && st.page_drag.is_none() {
                                        let mods = ui.input(|i| i.modifiers);
                                        unit_page_note_click(st, slot, mods.ctrl, mods.shift);
                                        st.selected_page = Some(slot);
                                        st.visual_sel = Some(UnitVisualSel::Page(slot));
                                        // Cross-face single
                                        // activation (user ruling
                                        // 2026-12-02): a page-face
                                        // selection that leaves no
                                        // multi-selection standing
                                        // (page_sel empty after the
                                        // click) retires the
                                        // version face's selection
                                        // and both seam pins
                                        // (seam/selection mutual
                                        // exclusion: a card click
                                        // releases the seams, the
                                        // #30 discipline).
                                        if st.page_sel.is_empty() {
                                            st.selected_version = None;
                                            st.selected_working_card = false;
                                            st.pinned_seam = None;
                                            st.seam_press = None;
                                            st.vh_pinned_seam = None;
                                            st.vh_seam_press = None;
                                        }
                                    }
                                    // While the bind session is
                                    // live the double-click must
                                    // not open the light: its first
                                    // click already landed the
                                    // frame's own selection in the
                                    // click arm above, and opening
                                    // #105 here would eject the
                                    // user from the page pick (the
                                    // version cards' dive guard in
                                    // content_history.rs, same
                                    // PickState test).
                                    if response.double_clicked()
                                        && st.page_drag.is_none()
                                        && !matches!(
                                            self.pick,
                                            Some(PickState::Bind { .. })
                                        )
                                    {
                                        self.open_light(st, &shown.version, slot);
                                    }
                                    // Right-click language marking
                                    // (user rulings 2026-12-01 and
                                    // 2026-12-03): a
                                    // secondary click on an
                                    // unselected tile
                                    // single-selects it first
                                    // (Explorer discipline, same
                                    // as the #30 wall); the menu
                                    // marks the whole effective
                                    // page selection — the full
                                    // set relabels the shown
                                    // VERSION, a subset
                                    // migrates (run_detail_act
                                    // decides by the pick's size).
                                    if response.secondary_clicked()
                                        && !unit_page_is_selected(st, slot)
                                    {
                                        unit_page_note_click(st, slot, false, false);
                                        st.selected_page = Some(slot);
                                        st.visual_sel =
                                            Some(UnitVisualSel::Page(slot));
                                        // Cross-face single
                                        // activation (user ruling
                                        // 2026-12-02): the
                                        // converge is a plain
                                        // single select (the note
                                        // above cleared the set),
                                        // so the version face's
                                        // selection retires with
                                        // it, and both seam pins
                                        // retire with the click
                                        // (seam/selection mutual
                                        // exclusion).
                                        st.selected_version = None;
                                        st.selected_working_card = false;
                                        st.pinned_seam = None;
                                        st.seam_press = None;
                                        st.vh_pinned_seam = None;
                                        st.vh_seam_press = None;
                                    }
                                    let mark_options = self.mark_lang_options();
                                    let mark_targets =
                                        unit_page_targets(st, page_count);
                                    response.context_menu(|ui| {
                                        // Cut / copy / delete
                                        // (user supplement
                                        // 2026-12-02): the
                                        // bottom-bar page
                                        // arms on the card
                                        // menu — the acts
                                        // run the very
                                        // machines the bar
                                        // buttons call, on
                                        // the effective
                                        // page selection.
                                        if ui.button("剪切").clicked() {
                                            acts.push(DetailAct::CutPages {
                                                version_id: version_id.clone(),
                                                slots: mark_targets.clone(),
                                            });
                                            ui.close();
                                        }
                                        if ui.button("复制").clicked() {
                                            acts.push(DetailAct::CopyPages {
                                                version_id: version_id.clone(),
                                                slots: mark_targets.clone(),
                                            });
                                            ui.close();
                                        }
                                        if ui.button("删除").clicked() {
                                            acts.push(DetailAct::DeletePages {
                                                version_id: version_id.clone(),
                                                slots: mark_targets.clone(),
                                            });
                                            ui.close();
                                        }
                                        ui.separator();
                                        ui.menu_button("标记语言", |ui| {
                                            ui.set_min_width(140.0);
                                            for (code, label) in &mark_options {
                                                // The tick and the
                                                // act's from-language
                                                // read the SHOWN
                                                // VERSION's own
                                                // language (per-version
                                                // model, user ruling
                                                // 2026-12-03) — shown.lang
                                                // already carries it,
                                                // normalized to a code
                                                // here; an unset
                                                // language is Chinese
                                                // by the standing
                                                // default.
                                                let shown_code = {
                                                    let c = lang_code_of(&shown.lang);
                                                    if c.is_empty() {
                                                        "zh".to_string()
                                                    } else {
                                                        c
                                                    }
                                                };
                                                let current = shown_code == *code;
                                                let text = if current {
                                                    format!("✓ {label}")
                                                } else {
                                                    label.clone()
                                                };
                                                if ui
                                                    .add_enabled(
                                                        !current,
                                                        egui::Button::new(text),
                                                    )
                                                    .clicked()
                                                {
                                                    let pages = shown
                                                        .version
                                                        .get("pages")
                                                        .and_then(Value::as_array)
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    let page_ids: Vec<String> =
                                                        mark_targets
                                                            .iter()
                                                            .filter_map(|&t| {
                                                                pages
                                                                    .get(t)
                                                                    .map(|p| s(p, "id"))
                                                            })
                                                            .collect();
                                                    let all_page_ids: Vec<String> =
                                                        pages
                                                            .iter()
                                                            .map(|p| s(p, "id"))
                                                            .collect();
                                                    if !page_ids.is_empty() {
                                                        acts.push(
                                                            DetailAct::MarkLangPages {
                                                                version_id: s(
                                                                    &shown.version,
                                                                    "id",
                                                                ),
                                                                rendition_id: shown
                                                                    .rendition_id
                                                                    .clone(),
                                                                page_ids,
                                                                all_page_ids,
                                                                cur_lang: shown_code
                                                                    .clone(),
                                                                lang: code.clone(),
                                                            },
                                                        );
                                                    }
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                                // .tb: 8 top / 10 sides / 10 bottom.
                                // Wrap chips cleanly within inner_w - 20.
                                let tb_w = (inner_w - 20.0).max(20.0);
                                ui.add_space(8.0);
                                egui::Frame::NONE
                                    .inner_margin(egui::Margin::symmetric(10, 0))
                                    .show(ui, |ui| {
                                        ui.set_width(tb_w);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                                            // Tag-height unification
                                            // (user ruling 2026-12-02):
                                            // the bind bar's Button-form
                                            // chips are floored by the
                                            // theme at interact_size.y
                                            // (28 app-wide), taller
                                            // than the version chip's
                                            // VH_TAG_H beside them — pin
                                            // this row's floor to
                                            // VH_TAG_H (height only:
                                            // text, colours, radius and
                                            // widths are untouched).
                                            // VH_TAG_H is the #30 chip
                                            // height (20) since the
                                            // 2026-12-03 tag-style
                                            // alignment, so the pin
                                            // follows the row down.
                                            ui.spacing_mut().interact_size.y = VH_TAG_H;
                                            self.bigver_chip(
                                                ui,
                                                &shown_tag_label,
                                                shown_tag_accent,
                                            );
                                            // Language labels (user
                                            // ruling 2026-12-01, set
                                            // rule 2026-12-02): the
                                            // shown line's own
                                            // language first, then
                                            // one label per language
                                            // actually BOUND to this
                                            // page (bound_langs_of
                                            // over the frame's
                                            // binding rows — a
                                            // language with no page
                                            // bound in it wears no
                                            // label, and unbinding
                                            // takes the label away).
                                            // Plain display chips —
                                            // chip() takes no
                                            // clicks, so the labels
                                            // show the marking /
                                            // binding result and
                                            // never act. They are
                                            // the #30 wall cards'
                                            // own chip() in its gray
                                            // pair (tag-style
                                            // alignment 2026-12-03),
                                            // standing at the same
                                            // 20px as the bigver chip
                                            // beside them.
                                            chip(
                                                ui,
                                                &self.lang_list_name(&shown.lang),
                                                palette_color(CHIP_GRAY_FG),
                                                CHIP_GRAY_BG,
                                            );
                                            let mut bound_here = bound_langs_of(
                                                &st.bindings,
                                                &st.detail,
                                                &self.units,
                                                &version_id,
                                                Some(slot as i64),
                                            );
                                            sort_langs_by_priority(
                                                &mut bound_here,
                                                &self.lang_priority_codes(),
                                            );
                                            for lang in bound_here {
                                                chip(
                                                    ui,
                                                    &self.lang_list_name(&lang),
                                                    palette_color(CHIP_GRAY_FG),
                                                    CHIP_GRAY_BG,
                                                );
                                            }
                                            self.bind_bar_ui(
                                                ui,
                                                st,
                                                shown,
                                                slot,
                                                &targets,
                                                &lang_codes,
                                                acts,
                                                picking,
                                            );
                                        });
                                        let desc = page_desc(&shown.version, slot);
                                        if !desc.is_empty() {
                                            ui.add_space(4.0);
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(desc)
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                ui.add_space(10.0 + pad);
                            });
                        });
                    st.thumb_cell_h
                        .insert(slot, frame_resp.response.rect.height() - pad);
                    cell_rects.push((slot, frame_resp.response.rect));
                    if self.pending_cut_covers(&version_id, &page_id_at(&shown.version, slot)) {
                        // Deferred cut (phase 2): a page
                        // standing in the pending cut wears
                        // a ghost wash over the whole cell —
                        // the version wall's wash vocabulary,
                        // never a border change (the tile's
                        // 1.5px frame rule stands untouched).
                        let bg = palette_color(PANEL_BG);
                        ui.painter().rect_filled(
                            frame_resp.response.rect,
                            6.0,
                            egui::Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 150),
                        );
                    }
                    if st.page_drag == Some(slot) {
                        // Drag source wash (the #30 wall's
                        // "picked up" feedback, the content
                        // wall's own values verbatim): while
                        // this page is the drag, its home cell
                        // wears the app background at gamma
                        // 0.55, so the slot reads as vacated
                        // while the ghost travels — never a
                        // border change.
                        ui.painter().rect_filled(
                            frame_resp.response.rect,
                            6.0,
                            palette_color(APP_BG).gamma_multiply(0.55),
                        );
                    }
                }
            });
            if row_start == 0 {
                ui.spacing_mut().item_spacing.y = saved_spacing_y;
            }
            ui.add_space(12.0);
        }
        // Idempotent restore: also covers page_count == 0,
        // where the loop never ran.
        ui.spacing_mut().item_spacing.y = saved_spacing_y;
        // Page drag resolution (the N4 showroom wall's
        // raw-pointer pattern): the press is tracked against the
        // THUMB rects — a press on the bind bar below a thumb
        // never arms a drag — the shared long-press gate arms
        // it (2026-11-30 convergence ruling; this wall was
        // movement-armed before), the seam paints at the target
        // CELL, the shared drag ghost floats with the
        // pointer, and the drop persists through the governed
        // DetailAct. Escape cancels.
        if draggable {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let primary_down = ui.input(|i| i.pointer.primary_down());
            let primary_released = ui.input(|i| i.pointer.primary_released());
            let now = ui.input(|i| i.time);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                st.page_press = None;
                st.page_drag = None;
            }
            if let Some(pos) = pointer {
                if primary_down && st.page_drag.is_none() {
                    if st.page_press.is_none()
                        && ui.input(|i| i.pointer.primary_pressed())
                    {
                        if let Some(origin) =
                            ui.input(|i| i.pointer.press_origin())
                        {
                            if let Some((idx, rect)) =
                                thumb_rects.iter().find(|(_, r)| r.contains(origin))
                            {
                                st.page_press = Some(PagePress {
                                    slot: *idx,
                                    title: page_title(&shown.version, *idx),
                                    gate: LongPressGate::start(now, origin),
                                    grab: origin - rect.min,
                                    size: rect.size(),
                                });
                            }
                        }
                    }
                    let mut cancel = false;
                    let mut arm = None;
                    if let Some(press) = &mut st.page_press {
                        match press.gate.update(ui.ctx()) {
                            LongPressStep::Keep => {}
                            LongPressStep::Cancel => cancel = true,
                            LongPressStep::Arm => arm = Some(press.slot),
                        }
                    }
                    if cancel {
                        st.page_press = None;
                    }
                    if let Some(slot) = arm {
                        st.page_drag = Some(slot);
                        // The folder-tree landing rides along
                        // from the arm (user ruling 2026-12-02):
                        // the payload names the page by entity,
                        // so the tree can offer its folder rows
                        // as drop targets while the drag is out
                        // of the wall — the CardDrag division of
                        // labour, one payload type per drag.
                        egui::DragAndDrop::set_payload(
                            ui.ctx(),
                            PageFolderDrag {
                                unit_id: st.unit_id.clone(),
                                version_id: version_id.clone(),
                                page_id: page_id_at(&shown.version, slot),
                                slot,
                            },
                        );
                    }
                }
                if let Some(from) = st.page_drag {
                    // Keep the folder-drop payload warm every
                    // frame, the way the content wall keeps
                    // CardDrag warm.
                    egui::DragAndDrop::set_payload(
                        ui.ctx(),
                        PageFolderDrag {
                            unit_id: st.unit_id.clone(),
                            version_id: version_id.clone(),
                            page_id: page_id_at(&shown.version, from),
                            slot: from,
                        },
                    );
                    // A drag that has left the detail body —
                    // the pointer over the sidebar — belongs to
                    // the folder tree: no insertion seam paints
                    // here (the tree's dashed frame is the
                    // affordance there), and the release below
                    // cancels instead of reordering when the
                    // tree did not consume the drop.
                    let over_body = ui.clip_rect().contains(pos);
                    let target = deck_drag_target(&cell_rects, pos);
                    // Version-face drop target under the
                    // pointer (user supplement 2026-12-02):
                    // resolved against the history face's
                    // previous-frame card rects. While one
                    // is lit the wall's own seam stands
                    // down — the release belongs to the
                    // version face, not to a reorder.
                    let vh_drop = vh_drop_at(st, rows, &shown.rendition_id, pos);
                    let painter = ui.painter();
                    // Insertion seam at the target cell: the
                    // shared seam painting (drag.rs's
                    // paint_seam_line_before / _after — the
                    // #30 wall's seam language, 2pt palette
                    // accent, ends inset 2), not a wall-local
                    // line. The target computation above
                    // (deck_drag_target) is unchanged; only
                    // the inks converged.
                    if over_body && vh_drop.is_none() {
                        let clip = ui.clip_rect();
                        if let Some((_, r)) = cell_rects.get(target) {
                            paint_seam_line_before(&painter, *r, clip);
                        } else if let Some((_, r)) = cell_rects.last() {
                            paint_seam_line_after(&painter, *r, clip);
                        }
                    }
                    // The dragged page floats with the pointer:
                    // the shared drag ghost (drag_ghost_rect +
                    // paint_drag_ghost — the #30 wall's own
                    // form: the pressed card's real size and
                    // grip, its title, no count line, this drag
                    // always carrying the one pressed page).
                    // Two local differences from #30 stand,
                    // both forced by this wall's layout: the
                    // ghost paints on the Foreground layer, not
                    // the body's painter — the body painter is
                    // clipped to the detail area and sits under
                    // the fixed sidebar in paint order, so a
                    // drag carried over the sidebar lost its
                    // ghost there (user report 2026-12-02; the
                    // #30 wall's ghost survives the same trip
                    // because its resolve runs after the
                    // sidebar) — and the clamp is the window,
                    // not the body clip, for the same reason:
                    // the ghost must stay whole over the
                    // sidebar. The seam above stays on the body
                    // painter — it only ever shows over the
                    // body.
                    let ghost_painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("page_drag_ghost"),
                    ));
                    if let Some(press) = &st.page_press {
                        let ghost = drag_ghost_rect(
                            pos,
                            press.grab,
                            press.size,
                            ghost_painter.clip_rect(),
                        );
                        paint_drag_ghost_on(&ghost_painter, ghost, &press.title, 1);
                    }
                    // The version-face target's highlight,
                    // on the ghost's own Foreground layer
                    // and over the same previous-frame
                    // rects the release resolves against,
                    // so the card / seam framed here is the
                    // one that receives the drop: the
                    // folder drop's dashed frame over a
                    // card, the seam face's own line at a
                    // seam band (left of its card, right of
                    // the last at the tail seat).
                    if let Some(drop) = &vh_drop {
                        match drop {
                            VhDrop::Card { rect, .. } => {
                                let r = rect.shrink(0.5);
                                let stroke = egui::Stroke::new(1.0, ACCENT);
                                let corners = [
                                    r.left_top(),
                                    r.right_top(),
                                    r.right_bottom(),
                                    r.left_bottom(),
                                    r.left_top(),
                                ];
                                for shape in egui::Shape::dashed_line(
                                    &corners, stroke, 5.0, 4.0,
                                ) {
                                    ghost_painter.add(shape);
                                }
                            }
                            VhDrop::Seam { tail, rect, .. } => {
                                let x = if *tail {
                                    rect.right() + 6.0
                                } else {
                                    rect.left() - 6.0
                                };
                                ghost_painter.line_segment(
                                    [
                                        egui::pos2(x, rect.top()),
                                        egui::pos2(x, rect.bottom()),
                                    ],
                                    egui::Stroke::new(2.5, ACCENT),
                                );
                            }
                        }
                    }
                }
                if primary_released {
                    if let Some(from) = st.page_drag.take() {
                        // Version-face drop (user supplement
                        // 2026-12-02): a release over a
                        // version card or a version seam band
                        // — the same previous-frame
                        // resolution the drag painted — is a
                        // move into the version face, never a
                        // wall reorder.
                        let vh_drop = vh_drop_at(st, rows, &shown.rendition_id, pos);
                        if let Some(drop) = vh_drop {
                            match drop {
                                VhDrop::Card {
                                    version_id: target_version_id,
                                    ..
                                } => {
                                    acts.push(DetailAct::PageDropOnVersion {
                                        version_id: version_id.clone(),
                                        page_id: page_id_at(&shown.version, from),
                                        slot: from,
                                        target_version_id,
                                    });
                                }
                                VhDrop::Seam { seat, .. } => {
                                    acts.push(DetailAct::PageDropOnSeam {
                                        version_id: version_id.clone(),
                                        page_id: page_id_at(&shown.version, from),
                                        slot: from,
                                        rendition_id: shown.rendition_id.clone(),
                                        seat,
                                    });
                                }
                            }
                        } else {
                            // A release outside the detail body
                            // that the folder tree did not consume
                            // (a consumed drop clears page_drag on
                            // the frame itself, so this take comes
                            // back empty) missed every folder: the
                            // gesture cancels. Targeting the drag's
                            // own slot makes the reorder computation
                            // below a no-op, so nothing is pushed.
                            let target = if ui.clip_rect().contains(pos) {
                                deck_drag_target(&cell_rects, pos)
                            } else {
                                from
                            };
                            // Move semantics mirror deck_move_page:
                            // the seam indexes the pre-move sequence.
                            let mut order: Vec<usize> = (0..page_count).collect();
                            if from < order.len() {
                                let moved = order.remove(from);
                                let mut at = target;
                                if at > from {
                                    at -= 1;
                                }
                                at = at.min(order.len());
                                order.insert(at, moved);
                                if order.iter().enumerate().any(|(n, o)| n != *o) {
                                    let pages = shown
                                        .version
                                        .get("pages")
                                        .and_then(Value::as_array)
                                        .cloned()
                                        .unwrap_or_default();
                                    let page_ids: Vec<String> = order
                                        .iter()
                                        .map(|&old| {
                                            pages.get(old).map(|p| s(p, "id")).unwrap_or_default()
                                        })
                                        .collect();
                                    // The pre-drag sequence, for the
                                    // undo entry the run side records.
                                    let old_page_ids: Vec<String> = pages
                                        .iter()
                                        .map(|p| s(p, "id"))
                                        .collect();
                                    st.selected_page = Some(at);
                                    st.visual_sel = Some(UnitVisualSel::Page(at));
                                    // The drop renumbers the slots
                                    // behind it: the page
                                    // multi-selection clears with
                                    // the commit (the entry wall's
                                    // discipline).
                                    st.page_anchor = None;
                                    st.page_sel.clear();
                                    // Cross-face single activation
                                    // (user ruling 2026-12-02): the
                                    // drop commits a fresh single
                                    // page selection, so the version
                                    // face's selection retires.
                                    st.selected_version = None;
                                    st.selected_working_card = false;
                                    // Seam/selection mutual
                                    // exclusion: the version seam
                                    // pin retires with the commit
                                    // (the page pin already
                                    // retired when the drag
                                    // armed).
                                    st.vh_pinned_seam = None;
                                    st.vh_seam_press = None;
                                    // The panel addresses pages of
                                    // the pre-reorder sequence; it
                                    // closes with the drop.
                                    st.bind_panel = None;
                                    acts.push(DetailAct::ReorderPages {
                                        version_id: version_id.clone(),
                                        page_ids,
                                        old_page_ids,
                                    });
                                }
                            }
                        }
                    }
                    st.page_press = None;
                }
            } else if !primary_down {
                st.page_press = None;
                st.page_drag = None;
            }
        }
        // Click-to-pin seam (paste plan §2.2): the page wall's
        // gaps take a clean click the way the content wall's
        // do — the bands are this frame's cell gaps (the grid's
        // own 12px spacing), the seat an insertion index in
        // the shown sequence. Esc retires the pin (the
        // app-level back key stands down for it:
        // esc_interaction_active) — deliberately NOT gated by
        // `draggable`, whose Esc above only serves the drag;
        // an arming page drag retires the pin too, the drag's
        // own seam taking over the gesture. While a bind pick
        // runs, the wall's clicks belong to the pick, so the
        // seam stands down with it.
        if !picking {
            if let Some(seat) = st.pinned_seam {
                if seat > page_count {
                    st.pinned_seam = None;
                }
            }
            if ui.ctx().memory(|m| m.focused().is_none())
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                st.pinned_seam = None;
                st.seam_press = None;
            }
            if st.page_drag.is_some() {
                st.pinned_seam = None;
                st.seam_press = None;
            }
            let mut bands: Vec<(egui::Rect, usize)> = Vec::new();
            for (slot, r) in &cell_rects {
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(r.left() - 12.0, r.top()),
                        egui::pos2(r.left(), r.bottom()),
                    ),
                    *slot,
                ));
            }
            if let Some((_, r)) = cell_rects.last() {
                bands.push((
                    egui::Rect::from_min_max(
                        egui::pos2(r.right(), r.top()),
                        egui::pos2(r.right() + 12.0, r.bottom()),
                    ),
                    page_count,
                ));
            }
            let seam_at = |p: egui::Pos2| {
                bands
                    .iter()
                    .find(|(r, _)| r.contains(p))
                    .map(|(_, seat)| *seat)
            };
            let paint_seat = |ui: &egui::Ui, seat: usize, stroke: egui::Stroke| {
                let painter = ui.painter();
                if let Some((_, r)) = cell_rects.get(seat) {
                    let x = r.left() - 6.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        stroke,
                    );
                } else if let Some((_, r)) = cell_rects.last() {
                    let x = r.right() + 6.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        stroke,
                    );
                }
            };
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if ui.input(|i| i.pointer.primary_pressed()) {
                st.seam_press =
                    pointer.and_then(|p| seam_at(p).map(|seat| (p, seat)));
            }
            if ui.input(|i| i.pointer.primary_released()) {
                if let Some((origin, seat)) = st.seam_press.take() {
                    let still = pointer.is_some_and(|p| {
                        p.distance(origin) <= BLANK_CLICK_TRAVEL
                            && seam_at(p) == Some(seat)
                    });
                    if still {
                        st.pinned_seam = Some(seat);
                        // One paste pin per detail page
                        // (2026-12-02): this pin releases the
                        // version wall's seam pin.
                        st.vh_pinned_seam = None;
                        st.vh_seam_press = None;
                        // Cross-face single activation (user
                        // ruling 2026-12-02): the pin is a
                        // page-face activation — it also
                        // retires the version face's
                        // selection AND the page face's
                        // own selection (seam/selection
                        // mutual exclusion: a pin clears
                        // every selection), unless a page
                        // multi-selection stands (exempt).
                        if st.page_sel.is_empty() {
                            st.selected_version = None;
                            st.selected_working_card = false;
                            st.selected_page = None;
                            st.page_anchor = None;
                        }
                    }
                }
            }
            if let Some(p) = pointer {
                if let Some(seat) = seam_at(p) {
                    if st.pinned_seam != Some(seat) {
                        paint_seat(
                            ui,
                            seat,
                            egui::Stroke::new(2.0, palette_color(TEXT_WEAK)),
                        );
                    }
                }
            }
            if let Some(seat) = st.pinned_seam {
                paint_seat(ui, seat, egui::Stroke::new(2.5, ACCENT));
            }
        }
        // The bind panel renders directly after the wall
        // (prototype @2603 concatenation order) — also while a
        // pick is running (SPEC §4: picking never hides it).
        if st.bind_panel.is_some() {
            self.unit_bind_panel_ui(ui, st, shown, &targets, &lang_codes, acts);
        }
    }

    /// The per-page bind bar (SPEC §4, bindBarHtml @2744):
    /// after the two user rulings of 2026-12-03 below, the
    /// only chips left on it are the Missing ones, in the
    /// .lang-chip form enlarged for the thumb bar
    /// (min-width 32, height 24). (The .bind-open panel-open
    /// pill that followed the chips was removed by user
    /// ruling 2026-12-03; the panel stays reachable through
    /// other entries.)
    /// The chip set was the full content-language set until
    /// the first ruling of 2026-12-03 took the unbound
    /// languages off the card, leaving Bound and Missing.
    /// The second ruling of 2026-12-03 took the Bound chips
    /// off too: as pure display they repeated the tag row's
    /// bound-language labels (bound_langs_of already lists
    /// every language bound to this page), so a bound
    /// language showed its name twice on one card, and the
    /// chip's click-to-unbind was ruled useless — unbinding
    /// lives in the bind panel and #105. A Missing mark is
    /// the one binding state the tag row does NOT show
    /// (bound_langs_of skips kind="missing" rows), so the
    /// Missing chips stay, with their click-to-unmark below
    /// untouched. The Bound arms stand in the colour /
    /// tooltip / click matches below but no longer have a
    /// chip to be rendered or clicked from this bar.
    /// While a pick runs the bar renders but is inert.
    #[allow(clippy::too_many_arguments)]
    fn bind_bar_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        shown: &UnitVersion,
        slot: usize,
        targets: &[UnitVersion],
        lang_codes: &[String],
        acts: &mut Vec<DetailAct>,
        picking: bool,
    ) {
        let version_id = s(&shown.version, "id");
        for lang in lang_codes {
            let target = targets.iter().find(|t| &t.lang == lang);
            let state = target.map(|t| {
                page_bind_state(&st.bindings, &version_id, slot, &s(&t.version, "id"))
            });
            // Only a Missing mark keeps a chip on this bar
            // (user rulings 2026-12-03: the unbound language
            // buttons left the card — the full bindable set
            // lives in the bind panel alone — and the Bound
            // chips left too, repeating the tag row's
            // bound-language labels with a click-to-unbind
            // the user ruled useless). A missing-translation
            // mark is a kind="missing" binding row, read by
            // the same page_bind_state; it is the one
            // binding state the tag row never shows, so its
            // chip stays, with its toggle click below
            // untouched. Bound, Unbound and no-version
            // languages render nothing here.
            if !matches!(&state, Some(PageBindState::Missing(_))) {
                continue;
            }
            // Chip form follows the #30 chip() spec
            // (tag-style alignment 2026-12-03): no stroke
            // on any state — the Missing state's orange
            // pair carries the state on its own. (The
            // Bound arm of the colour match below is
            // unreachable since the 2026-12-03 ruling
            // took the Bound chips off this bar; it
            // stands with the other Bound arms.)
            let (fill, stroke, fg) = match &state {
                Some(PageBindState::Bound(_)) => {
                    (ACCENT, egui::Stroke::NONE, egui::Color32::WHITE)
                }
                Some(PageBindState::Missing(_)) => (
                    CHIP_ORANGE_BG,
                    egui::Stroke::NONE,
                    palette_color(CHIP_ORANGE_FG),
                ),
                _ => (
                    palette_color(CHIP_GRAY_BG),
                    egui::Stroke::NONE,
                    palette_color(TEXT_WEAK),
                ),
            };
            let tip = match &state {
                Some(PageBindState::Bound(b)) => craft_i18n::fmt(
                    tr("{lang} · 已绑定 ↔ 第 {page} 页（点击解绑）"),
                    &[
                        ("lang", &lang_display_name(lang)),
                        ("page", &(i(b, "to_slot") + 1).to_string()),
                    ],
                ),
                Some(PageBindState::Missing(_)) => craft_i18n::fmt(
                    tr("{lang} · 已标缺译（点击取消）"),
                    &[("lang", &lang_display_name(lang))],
                ),
                _ => craft_i18n::fmt(
                    tr("{lang} · 未绑定（点击绑定到第 {page} 页）"),
                    &[
                        ("lang", &lang_display_name(lang)),
                        ("page", &(slot + 1).to_string()),
                    ],
                ),
            };
            // 11px text, radius 4, 20px floor: the #30
            // chip() geometry on a Button body (tag-style
            // alignment 2026-12-03). The strong face and
            // the 32px min width stay — they are the
            // button's own affordance, not the chip spec.
            let chip = egui::Button::new(
                egui::RichText::new(self.lang_list_name(lang)).size(11.0).strong().color(fg),
            )
            .fill(fill)
            .stroke(stroke)
            .corner_radius(4)
            .min_size(egui::vec2(32.0, 20.0));
            if ui.add(chip).on_hover_text(tip).clicked() && !picking {
                match (target, state) {
                    // Unreachable from this bar since the
                    // 2026-12-03 ruling (Bound chips no
                    // longer render here); unbinding is
                    // done in the bind panel and #105.
                    (Some(_), Some(PageBindState::Bound(b))) => {
                        acts.push(DetailAct::Unbind {
                            binding_id: s(&b, "id"),
                            ok_msg: format!(
                                "已解绑：第 {} 页 · {}",
                                slot + 1,
                                lang_display_name(lang)
                            ),
                        });
                    }
                    (Some(_), Some(PageBindState::Missing(b))) => {
                        acts.push(DetailAct::Unbind {
                            binding_id: s(&b, "id"),
                            ok_msg: format!("已取消缺译标记（第 {} 页）。", slot + 1),
                        });
                    }
                    (Some(t), _) if slot < i(&t.version, "page_count").max(0) as usize => {
                        acts.push(DetailAct::Bind(PageBindingRequest {
                            unit_id: st.unit_id.clone(),
                            from_version_id: version_id.clone(),
                            from_slot: slot as i64,
                            to_version_id: s(&t.version, "id"),
                            to_slot: slot as i64,
                        }));
                    }
                    _ => {
                        st.bind_panel = Some(BindPanelState {
                            page: slot,
                            lang: lang.clone(),
                        });
                    }
                }
            }
        }
        // The .bind-open pill that used to sit here was
        // removed by user ruling 2026-12-03 (the 「绑定」
        // button leaves the page thumbnail cards). The bind
        // panel itself is untouched and stays reachable
        // through the chip-click fallback above and the
        // other entries (e.g. #105).
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_does_not_collapse_scroll_area_below() {
        let ctx = egui::Context::default();
        let mut header_rect = egui::Rect::NOTHING;
        let mut scroll_avail = egui::Vec2::ZERO;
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
                    header_rect = ui
                        .allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Layout::left_to_right(egui::Align::BOTTOM).with_main_wrap(true),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "A complete infrastructure framework supporting battery circularity.",
                                        )
                                        .size(20.0)
                                        .strong(),
                                    )
                                    .wrap(),
                                );
                                ui.horizontal(|ui| {
                                    ui.label("当前 v1.0.0 · 跟随最新");
                                });
                            },
                        )
                        .response
                        .rect;
                    scroll_avail = ui.available_size();
                });
            },
        );
        out.textures_delta.clear();
        eprintln!("header_rect={header_rect:?}, scroll_avail={scroll_avail:?}");
        assert!(header_rect.max.y < 140.0, "header_rect={header_rect:?}");
        assert!(scroll_avail.y > 600.0, "scroll_avail={scroll_avail:?}");
    }

    // ---- three-key in-use derivation (user ruling
    // 2026-12-03) ----

    fn uk_ver(id: &str, semver: &str, status: &str, lang: &str) -> Value {
        json!({
            "id": id,
            "semver": semver,
            "status": status,
            "lang": lang,
            "page_count": 1,
        })
    }

    fn uk_row(versions: Vec<Value>, use_sel: Option<&str>) -> RendRow {
        RendRow {
            rendition_id: "r1".to_string(),
            form: "标准版".to_string(),
            lang: "zh".to_string(),
            versions,
            working: None,
            latest: None,
            line_order: Vec::new(),
            use_sel: use_sel.map(str::to_string),
        }
    }

    fn uk_order() -> Vec<String> {
        vec!["zh".to_string(), "en".to_string(), "ja".to_string()]
    }

    // Key ① over key ③: a higher FOREIGN number never
    // displaces the highest-priority language's head.
    #[test]
    fn using_prefers_priority_language_over_foreign_height() {
        let row = uk_row(
            vec![
                uk_ver("en9", "9.0.0", "normal", "en"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
        // The shown derivation follows the same in-use pick.
        let shown = row_shown_version(&row, &uk_order()).expect("shown");
        assert_eq!(s(&shown, "id"), "zh1");
    }

    // Ruling 甲: a marker naming a FOREIGN language's
    // version is inert while another language outranks it;
    // when its language becomes the top one, the marker
    // governs — and inside its language it beats the
    // higher number (key ② over key ③).
    #[test]
    fn using_marker_stays_within_its_language() {
        let row = uk_row(
            vec![
                uk_ver("en9", "9.0.0", "normal", "en"),
                uk_ver("en1", "1.0.0", "normal", "en"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("en1"),
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
        let en_first = vec!["en".to_string(), "zh".to_string(), "ja".to_string()];
        let using = row_using_version(&row, &en_first).expect("published row");
        assert_eq!(s(&using, "id"), "en1");
    }

    // No marker: within one language the derivation
    // follows the newest publication; a marker on a
    // non-published version counts as no marker.
    #[test]
    fn using_follows_newest_within_a_language() {
        let row = uk_row(
            vec![
                uk_ver("zh2", "2.0.0", "normal", "zh"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh2");

        let row = uk_row(
            vec![
                uk_ver("zhd", "5.0.0", "draft", "zh"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("zhd"),
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
    }
}

/// The 31 detail body's active deck view (user ruling
/// 2026-11-30: the views are pages — thumbnails 31.2, notes
/// 31.3, normal 104 — and the page number follows the
/// view). Detail is the block's own face (31); Thumbnails
/// / Notes render natively inside the detail body because
/// the hosted show refuses editor views and the embedded
/// editor's only embeddable entry is hardcoded to the
/// Normal layout (see qimu-101views/DIAGNOSIS.md). Normal
/// has no variant here: a unit target's 普通视图 reroutes
/// to the 大图预览 105 since the 31.1 abolition (the unit
/// view slot itself has been removed).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnitDeckView {
    Detail,
    Thumbnails,
    Notes,
}

/// The one card of the 31 detail page that wears the
/// selection frame (visual selection single source, user
/// ruling 2026-12-01, direction 2): whichever card — page
/// tile, working card or numbered version card — was
/// clicked last. The functional selection fields
/// (selected_version / selected_working_card /
/// selected_page) keep their own semantics and are never
/// cleared by clicks in another zone; only this field
/// decides who is lit, so at most one card is framed at
/// any time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum UnitVisualSel {
    /// The unnumbered working card in the version wall.
    WorkingCard,
    /// A numbered version card, by version id.
    VersionCard(String),
    /// A page tile of the shown (working head) version,
    /// by slot.
    Page(usize),
}

/// A page drag's drop target on the version face,
/// resolved against the history face's PREVIOUS-frame
/// card rects (st.hist_card_rects — the whole-card
/// right-click layer's precedent): a version card, or a
/// version seam band in hist_seam_resolve's own
/// construction (the 12px strip left of each numbered
/// card, the tail strip right of the last). The rect
/// rides along for the drag's highlight paint: for a
/// card it is the card itself; for a seam it is the
/// numbered card the seam line hugs (the last card at
/// the tail seat).
pub(super) enum VhDrop {
    Card {
        version_id: String,
        rect: egui::Rect,
    },
    Seam {
        seat: usize,
        tail: bool,
        rect: egui::Rect,
    },
}

pub(super) fn vh_drop_at(
    st: &UnitState,
    rows: &[RendRow],
    rendition_id: &str,
    pos: egui::Pos2,
) -> Option<VhDrop> {
    // Card first, over EVERY line's rects (version-wall
    // full display, user ruling 2026-12-03): a page drag
    // may land on any language line's card — the landing
    // resolves the language split itself. The seam bands
    // fill the gaps between cards and never overlap one,
    // so the order only matters for the working card,
    // which no seam addresses.
    for (rects_rendition, rects) in &st.hist_card_rects {
        if let Some((key, rect)) = rects.iter().find(|(_, r)| r.contains(pos)) {
            let row = rows.iter().find(|r| &r.rendition_id == rects_rendition)?;
            let version_id = if key == "working" {
                row.working.as_ref().map(|v| s(v, "id"))?
            } else {
                key.clone()
            };
            if version_id.is_empty() {
                return None;
            }
            return Some(VhDrop::Card {
                version_id,
                rect: *rect,
            });
        }
    }
    // Seam bands belong to the SHOWN line only (the page
    // wall's own line): seats index the line's full
    // display order, read off the versions that carry a
    // rect — a binding-collapsed card has none and takes
    // no band, exactly as in hist_seam_resolve.
    let (_, rects) = st
        .hist_card_rects
        .iter()
        .find(|(rid, _)| rid == rendition_id)?;
    let row = rows.iter().find(|r| r.rendition_id == rendition_id)?;
    let versions = display_versions(row);
    let numbered: Vec<(usize, egui::Rect)> = versions
        .iter()
        .enumerate()
        .filter_map(|(idx, v)| {
            rects
                .iter()
                .find(|(k, _)| k == &s(v, "id"))
                .map(|(_, r)| (idx, *r))
        })
        .collect();
    if numbered.is_empty() {
        return None;
    }
    for (seat, r) in &numbered {
        let band = egui::Rect::from_min_max(
            egui::pos2(r.left() - 12.0, r.top()),
            egui::pos2(r.left(), r.bottom()),
        );
        if band.contains(pos) {
            return Some(VhDrop::Seam {
                seat: *seat,
                tail: false,
                rect: *r,
            });
        }
    }
    if let Some((_, r)) = numbered.last() {
        let band = egui::Rect::from_min_max(
            egui::pos2(r.right(), r.top()),
            egui::pos2(r.right() + 12.0, r.bottom()),
        );
        if band.contains(pos) {
            return Some(VhDrop::Seam {
                seat: versions.len(),
                tail: true,
                rect: *r,
            });
        }
    }
    None
}

/// The #31 page faces' effective page targets, mirroring
/// the index entry wall's entry_targets (20.1.1): the
/// multi-selection when it holds anything, else the anchor
/// alone; validated against the version's page count,
/// sorted and deduplicated.
pub(super) fn unit_page_targets(st: &UnitState, page_count: usize) -> Vec<usize> {
    let mut out: Vec<usize> = if st.page_sel.is_empty() {
        st.page_anchor.into_iter().collect()
    } else {
        st.page_sel.clone()
    };
    out.retain(|&slot| slot < page_count);
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether a page slot carries the #31 multi-selection on
/// either face: in the set, or the anchor while the set is
/// empty (entry_is_selected's shape).
pub(super) fn unit_page_is_selected(st: &UnitState, slot: usize) -> bool {
    if st.page_sel.is_empty() {
        st.page_anchor == Some(slot)
    } else {
        st.page_sel.contains(&slot)
    }
}

/// One page-face click under the wall selection model
/// (#6's model, the entry wall's inline semantics): a
/// plain click re-anchors and clears the set, Ctrl toggles
/// the slot in the set and re-anchors, Shift replaces the
/// set with the anchor-to-slot range (Ctrl+Shift appends
/// instead), Shift never moves the anchor, and Shift with
/// no live anchor falls back to a plain click.
pub(super) fn unit_page_note_click(st: &mut UnitState, slot: usize, ctrl: bool, shift: bool) {
    if shift {
        match st.page_anchor {
            Some(anchor) => {
                let (lo, hi) = if anchor <= slot {
                    (anchor, slot)
                } else {
                    (slot, anchor)
                };
                if !ctrl {
                    st.page_sel.clear();
                }
                for s in lo..=hi {
                    if !st.page_sel.contains(&s) {
                        st.page_sel.push(s);
                    }
                }
            }
            None => {
                st.page_sel.clear();
                st.page_anchor = Some(slot);
            }
        }
    } else if ctrl {
        // Seed the set with the anchor's implicit membership
        // before toggling: a plain click leaves the selection
        // in the anchor alone (set empty), and toggling
        // against the bare set dropped that page from the
        // effective selection — a Ctrl+click read as a plain
        // click (user report 2026-12-01; same fix as
        // select.rs).
        if st.page_sel.is_empty() {
            if let Some(a) = st.page_anchor {
                st.page_sel.push(a);
            }
        }
        if let Some(pos) = st.page_sel.iter().position(|&s| s == slot) {
            st.page_sel.remove(pos);
        } else {
            st.page_sel.push(slot);
        }
        // Toggling the last selected page off empties the
        // selection — the anchor goes too, or the
        // unit_page_targets fallback would resurrect it.
        st.page_anchor = if st.page_sel.is_empty() {
            None
        } else {
            Some(slot)
        };
    } else {
        st.page_sel.clear();
        st.page_anchor = Some(slot);
    }
}

/// The #31 reload's two-leg accumulator (async P1-B): the
/// detail and page-bindings reads land independently and
/// apply together, or not at all (content.rs
/// `on_unit_reload_landed`).
pub(super) struct UnitReloadAcc {
    pub(super) detail: Option<Value>,
    pub(super) bindings: Option<Vec<Value>>,
}

pub(super) struct UnitState {
    pub(super) unit_id: String,
    pub(super) detail: Value,
    /// Async P1-B: the open's detail read is still in flight
    /// (the frame was pushed over an empty detail); the
    /// fill-in completes the frame or retires it.
    pub(super) open_in_flight: bool,
    /// Async P1-B: the standing reload's landed legs, if a
    /// reload is in flight.
    pub(super) reload_acc: Option<UnitReloadAcc>,
    /// The entry policy carried in by the opening path (see
    /// EntryPolicyView); survives detail reloads, which mutate
    /// this state in place.
    pub(super) entry_policy: Option<EntryPolicyView>,
    pub(super) publish_bump: usize, // 0 major 1 minor 2 patch
    pub(super) publish_form: String,
    pub(super) publish_lang: String,
    pub(super) publish_note: String,
    pub(super) publish_file: Option<std::path::PathBuf>,
    pub(super) bindings: Vec<Value>,
    pub(super) selected_rendition: Option<String>,
    /// The history version the user clicked in the version list:
    /// the card selection, and the version the bottom-bar views
    /// open (views unification, user ruling 2026-11-25). Since
    /// the rebuild2 page the WALL no longer follows the pick —
    /// the prototype's history cards only select (user ruling
    /// 2026-11-25 21:22, DIFFERENCES 差 4) — the wall always
    /// shows the rendition's working head. Cleared by the
    /// rendition chips; survives detail reloads (reload mutates
    /// the frame in place).
    pub(super) selected_version: Option<String>,
    /// The version the language-group switch (the segctl on
    /// the thumbnails title row) last landed the page wall
    /// on: the picked group's representative version. The
    /// wall's shown derivation honors it over the row's
    /// working/using/latest chain — since language lives on
    /// the version (user ruling 2026-12-03), several groups
    /// can share one rendition row, where writing
    /// selected_rendition alone changes nothing the wall
    /// shows. A working draft OF THE PINNED LANGUAGE still
    /// outranks the pin (it is that group's own edit head).
    /// Cleared when the frame is re-landed (entry default,
    /// bind-pick entry); a pin naming no version of the
    /// shown row simply lapses in the derivation. NOT the
    /// card selection: selected_version keeps its own
    /// meaning and the switch still clears it.
    pub(super) wall_lang_pin: Option<String>,
    /// True when the user selected the unnumbered working card
    /// directly (needed when `row.working` is absent and the
    /// card mirrors `row.latest` so clicking it does not also
    /// highlight the numbered `latest` card).
    pub(super) selected_working_card: bool,
    pub(super) selected_page: Option<usize>,
    /// The visual selection (see UnitVisualSel): the last
    /// card clicked on this page, and the only one framed.
    /// Written alongside the functional selection fields
    /// at every card click (and wherever the frame's page
    /// selection is synced from the light); read by every
    /// card frame painter in their place.
    pub(super) visual_sel: Option<UnitVisualSel>,
    /// #101 wall page drag (mirrors DeckState's N4 fields):
    /// the candidate press (slot + long-press gate) and the
    /// slot being dragged once the gate arms. The governed
    /// reorder entry decides where a drop lands (draft/working
    /// in place, published via the working draft) — the wall
    /// itself is always draggable.
    pub(super) page_press: Option<PagePress>,
    pub(super) page_drag: Option<usize>,
    /// Page multi-selection on #31's two page faces (the
    /// page wall above and the version wall's working
    /// card), mirroring the index entry wall's anchor + set
    /// (20.1.1): the anchor is the last plain/Ctrl-clicked
    /// slot, the set the extra Ctrl/Shift picks, and
    /// unit_page_targets() resolves the pair. The slots
    /// address the shown / working version's page sequence;
    /// any commit that renumbers pages clears both fields.
    pub(super) page_anchor: Option<usize>,
    pub(super) page_sel: Vec<usize>,
    /// Working-card page drag (the version wall's twin of
    /// page_press / page_drag): the candidate press on a
    /// working-card thumbnail and the slot being dragged
    /// once the long-press gate arms. A drop lands through
    /// DetailAct::ReorderPages on the working version.
    pub(super) wp_press: Option<PagePress>,
    pub(super) wp_drag: Option<usize>,
    /// The pinned insertion seam of the page wall (paste plan
    /// §2.2 — the content wall's state machine in this wall's
    /// indexing): a clean click in a cell gap pins the
    /// insertion index a Ctrl+V lands at. One-shot: a paste
    /// consumes it; Esc / an arming page drag / a rendition
    /// switch clears it.
    pub(super) pinned_seam: Option<usize>,
    /// A primary press that landed in a seam band of the page
    /// wall, remembered until the release (the content wall's
    /// seam_press pattern): (press origin, insertion index).
    pub(super) seam_press: Option<(egui::Pos2, usize)>,
    pub(super) bind_pick: Option<PageBindingPick>,
    /// The #101 bind panel's open state (prototype bindPanel):
    /// which page of the shown version it serves, and the target
    /// language its candidates currently show.
    pub(super) bind_panel: Option<BindPanelState>,
    /// Header meta inline edit: (field, draft text) while the
    /// title or the intro is being edited in place.
    pub(super) meta_edit: Option<(MetaField, String)>,
    pub(super) meta_edit_focus: bool,
    /// History renumber inline edit (super admin): (version
    /// id, text) while a card's bigver is being edited.
    pub(super) renum_edit: Option<(String, String)>,
    pub(super) renum_focus: bool,
    /// History card drag (line reorder / draft insert): the
    /// candidate press (the card's key — a version id, or the
    /// working card's key — plus its long-press gate) and the
    /// card being dragged once the gate arms.
    pub(super) vh_press: Option<VhPress>,
    pub(super) vh_drag: Option<String>,
    /// The rendition line the dragged history card belongs
    /// to (version-wall full display, user ruling
    /// 2026-12-03): vh_drag's key alone no longer names a
    /// card once every line is on screen ("working" exists
    /// once per line), so the drag carries its home line —
    /// set when the drag arms, cleared wherever vh_drag is.
    pub(super) vh_drag_rid: Option<String>,
    /// Last history-card background click (rendition id,
    /// card key, time) for the double-click → open #406
    /// rule: the line rides along (full display) so a click
    /// on one line's working card and a click on another
    /// line's working card never read as a double-click.
    pub(super) vh_last_click: Option<(String, String, f64)>,
    /// History card row equalization (visual pass 2026-11-26,
    /// H2): last measured NATURAL outer height per card key
    /// ("working" or a version id) at `hist_card_w` card width.
    /// The prototype's .vh-list is align-items:stretch; egui
    /// has no stretch, so each row pads its cards to the row's
    /// tallest natural height measured on the previous frame
    /// (the FlowMetrics measured-height precedent).
    pub(super) hist_card_h: std::collections::HashMap<String, f32>,
    /// The card width `hist_card_h` was measured at; a width
    /// change invalidates the measurements.
    pub(super) hist_card_w: f32,
    /// Previous-frame history card rects for EVERY line
    /// (version-wall full display, user ruling 2026-12-03):
    /// (rendition id, that line's card rects). The version
    /// cards are not widgets (their clicks resolve from raw
    /// pointer state), so the whole-card right-click marking
    /// layer rides these rects, created before the cards
    /// draw — the hist_card_h previous-frame precedent.
    /// Each line's entry is filed by that line's own
    /// render, so a line switch no longer voids the others.
    pub(super) hist_card_rects: Vec<(String, Vec<(String, egui::Rect)>)>,
    /// The pinned insertion seam of the VERSION wall (user
    /// ruling 2026-12-02 — the page wall's click-to-pin state
    /// machine on the version cards): (rendition id, seat) —
    /// a clean click in a numbered card's gap band pins the
    /// seat a paste lands at by birthing a NEW version there.
    /// The rendition id rides along so a line switch voids
    /// the pin. One-shot: a paste consumes it; Esc / a blank
    /// click / an arming card drag / leaving the detail face
    /// clears it. A detail page holds ONE paste pin at a
    /// time across its two walls: pinning here releases the
    /// page wall's pinned_seam, and pinning there releases
    /// this one (last pin wins).
    pub(super) vh_pinned_seam: Option<(String, usize)>,
    /// A primary press that landed in a version-wall seam
    /// band, remembered until the release (the page wall's
    /// seam_press pattern): (press origin, seat).
    pub(super) vh_seam_press: Option<(egui::Pos2, usize)>,
    /// A primary press that landed on version-wall blank
    /// (inside the card row's extent but on no card and in
    /// no seam band), remembered until the release: a clean
    /// click there releases the pinned seam (the page wall's
    /// blank-click rule, scoped to the version wall).
    pub(super) vh_blank_press: Option<egui::Pos2>,
    /// History drag-add (user supplement 2026-12-01): a
    /// candidate press on a numbered card's thumbnail, and
    /// the (version id, slot) being dragged once the gate
    /// arms — the drop lands on the working card's strip
    /// through the governed insert channel.
    pub(super) hist_add_press: Option<HistAddPress>,
    pub(super) hist_add_drag: Option<(String, usize)>,
    /// Wall thumbnail cell height equalization per row.
    pub(super) thumb_cell_h: std::collections::HashMap<usize, f32>,
    pub(super) thumb_cell_w: f32,
    /// Which of the block's deck views the detail body
    /// shows: the detail face itself, or the native 缩略
    /// (#211) / 备注 (#212) view of the bar version. 普通视图
    /// (104) is NOT one of these — a unit target's 普通视图
    /// reroutes to the 大图预览 105 since the 31.1 abolition.
    /// Switching views never
    /// touches the detail's governance state (selection,
    /// drag, publish form all keep their values
    /// underneath).
    pub(super) deck_view: UnitDeckView,
    pub(super) scripts_for: Option<String>, // version id whose 讲稿 is being edited
    pub(super) scripts_edit: Vec<String>,
    /// The notes view's open editor (notes convergence,
    /// user ruling 2026-11-30 — the #212 standard's
    /// two-state discipline): the slot whose note is being
    /// edited in place; every other slot renders its buffer
    /// as display text, and a double-click on it opens the
    /// editor. None = all display.
    pub(super) notes_editing: Option<usize>,
    /// One-shot focus request for the freshly opened note
    /// editor (the #406 note_edit_focus pattern).
    pub(super) notes_edit_focus: bool,
    /// The open editor's buffer as it was when the editor
    /// opened: Esc restores the slot's buffer to exactly
    /// this (which may itself be an earlier failed commit's
    /// unsaved text — cancel discards only this session's
    /// typing, never an older leavings).
    pub(super) notes_edit_base: Option<String>,
    /// Dual-track note state for the notes view (org mode),
    /// keyed by page identity (version id + slot) — the
    /// #212 discipline (PresentNoteTrack, the 讲稿视图's own
    /// type): lazily loaded from the local KV on the row's
    /// first render in this view, cleared when the view
    /// re-seeds for another version.
    pub(super) notes_tracks:
        std::collections::HashMap<(String, usize), PresentNoteTrack>,
    /// Personal-track edit buffers for the notes view, by
    /// slot: a mine track's text lives here, never in
    /// scripts_edit — the official commit folds
    /// scripts_edit wholesale into the version's scripts
    /// array, and a personal note must never leak into it.
    pub(super) notes_mine_edit: std::collections::HashMap<usize, String>,
    /// The notes-view row whose last official commit did
    /// not file (a failed save): its editor stays open with
    /// its buffer — the #212 failure discipline.
    pub(super) notes_edit_failed: Option<usize>,
    pub(super) translate_to: String,
    /// Set by the frame's own close actions （返回 / 删除模块）;
    /// the dispatcher pops instead of putting the frame back.
    pub(super) closed: bool,
}

impl UnitState {
    pub(super) fn new(unit_id: &str, detail: Value) -> Self {
        Self {
            unit_id: unit_id.to_string(),
            detail,
            open_in_flight: false,
            reload_acc: None,
            entry_policy: None,
            publish_bump: 1, // default preselect: minor （小版本）, as at App::new before
            publish_form: String::new(),
            publish_lang: String::new(),
            publish_note: String::new(),
            publish_file: None,
            bindings: Vec::new(),
            selected_rendition: None,
            selected_version: None,
            wall_lang_pin: None,
            selected_working_card: false,
            selected_page: None,
            visual_sel: None,
            page_press: None,
            page_drag: None,
            page_anchor: None,
            page_sel: Vec::new(),
            wp_press: None,
            wp_drag: None,
            pinned_seam: None,
            seam_press: None,
            vh_pinned_seam: None,
            vh_seam_press: None,
            vh_blank_press: None,
            bind_pick: None,
            bind_panel: None,
            meta_edit: None,
            meta_edit_focus: false,
            renum_edit: None,
            renum_focus: false,
            vh_press: None,
            vh_drag: None,
            vh_drag_rid: None,
            vh_last_click: None,
            hist_card_h: std::collections::HashMap::new(),
            hist_card_w: 0.0,
            hist_card_rects: Vec::new(),
            hist_add_press: None,
            hist_add_drag: None,
            thumb_cell_h: std::collections::HashMap::new(),
            thumb_cell_w: 0.0,
            deck_view: UnitDeckView::Detail,
            scripts_for: None,
            scripts_edit: Vec::new(),
            notes_editing: None,
            notes_edit_focus: false,
            notes_edit_base: None,
            notes_tracks: std::collections::HashMap::new(),
            notes_mine_edit: std::collections::HashMap::new(),
            notes_edit_failed: None,
            translate_to: String::new(),
            closed: false,
        }
    }

}
