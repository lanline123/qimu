use super::*;

// 墙封面派生：封面版本与语言助手（纯函数）。旧墙的文件夹流
// 派生结构（WallDerived / FlowMetrics）已随旧墙退役（线 R2）。

/// The rendition row a #30 wall card displays: the row of
/// the card's cover pair (see `wall_cover_row` — the walk
/// runs on the cover versions' OWN languages, per-version
/// model, user ruling 2026-12-03), or the lead row when no
/// line has a cover version (a draft-only block). Display
/// resolution only.
pub(crate) fn wall_display_rendition<'a>(order_codes: &[String], rends: &'a [Value]) -> Option<&'a Value> {
    wall_cover_row(order_codes, rends)
        .map(|(row, _)| row)
        .or_else(|| rends.first())
}

/// The version a #30 wall card may show for one rendition
/// row — its cover, version chip and page count source: the
/// line's IN-USE formal version, by the same three-key
/// derivation as #31's `row_using_version` (user ruling
/// 2026-12-03): among the row's published versions,
/// ① the highest-priority language present (priority =
/// `order_codes`; a version's language is its effective
/// one, `wall_cover_lang_code`), ② the user's use marker
/// (`use_sel`) when it names a published version OF that
/// language (ruling 甲: no cross-language effect), ③ the
/// highest number (payload order is semver-descending).
/// Drafts never qualify (user ruling 2026-12-03: a #31
/// draft must not appear on the #30 card): the unnumbered
/// working draft rides its own `working` field and is never
/// in `versions`, a numbered draft (status "draft") is
/// skipped both in the use-marker match and in the head
/// pick, and the payload `latest` — whose core derivation
/// counts a numbered draft as latest — is not consulted
/// while `versions` is filled. When `versions` is empty
/// (the server REST list face sends []), `latest` is the
/// fallback, still gated on the status the payload carries:
/// a "draft" latest yields no cover version (that face
/// cannot run the derivation — its payload carries no
/// version list to derive over).
pub(crate) fn wall_cover_version(row: &Value, order_codes: &[String]) -> Option<Value> {
    let versions = row
        .get("versions")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty());
    if let Some(versions) = versions {
        let rank = |code: &str| {
            order_codes
                .iter()
                .position(|c| c == code)
                .unwrap_or(usize::MAX)
        };
        let mut top: Option<(usize, String)> = None;
        for v in versions.iter().filter(|v| s(v, "status") == "normal") {
            let code = wall_cover_lang_code(row, v);
            let r = rank(&code);
            if top.as_ref().is_none_or(|(tr, _)| r < *tr) {
                top = Some((r, code));
            }
        }
        let (_, top_code) = top?;
        if let Some(sel) = row.get("use_sel").and_then(Value::as_str) {
            if let Some(v) = versions.iter().find(|v| {
                s(v, "id") == sel
                    && s(v, "status") == "normal"
                    && wall_cover_lang_code(row, v) == top_code
            }) {
                return Some(v.clone());
            }
        }
        return versions
            .iter()
            .find(|v| {
                s(v, "status") == "normal" && wall_cover_lang_code(row, v) == top_code
            })
            .cloned();
    }
    let latest = row.get("latest")?;
    if latest.is_object() && s(latest, "status") != "draft" {
        Some(latest.clone())
    } else {
        None
    }
}

/// The language a wall cover version wears, as a code: the
/// version's OWN stamped language (per-version model, user
/// ruling 2026-12-03), its row's birth language standing in
/// while the stamp is empty.
fn wall_cover_lang_code(row: &Value, version: &Value) -> String {
    let own = lang_code_of(&s(version, "lang"));
    if !own.is_empty() {
        return own;
    }
    row.get("rendition")
        .map(|rend| lang_code_of(&s(rend, "lang")))
        .unwrap_or_default()
}

/// The rendition row a #30 wall card takes its face from,
/// with the version it shows: the (row, in-use formal
/// version) pairs walked by the COVER VERSION's own language
/// priority — the global list in order, unlisted languages
/// keeping payload order at the back (the sort is stable) —
/// and the first pair taken (user rulings 2026-12-02 and
/// 2026-12-03: a line holding only drafts must not leave the
/// card coverless while a lower-priority language has a
/// formal version, and the walk must never land on a draft;
/// the draft gate lives in `wall_cover_version`, unchanged).
/// Row and version ride together so the card's cover,
/// version chip and page count stay on one version. None
/// when no line has a formal version in use (a draft-only
/// block: the card keeps its empty cover).
pub(crate) fn wall_cover_row<'a>(
    order_codes: &[String],
    rends: &'a [Value],
) -> Option<(&'a Value, Value)> {
    let mut pairs: Vec<(&'a Value, Value)> = rends
        .iter()
        .filter_map(|row| wall_cover_version(row, order_codes).map(|v| (row, v)))
        .collect();
    pairs.sort_by_key(|(row, version)| {
        let code = wall_cover_lang_code(row, version);
        order_codes
            .iter()
            .position(|c| *c == code)
            .unwrap_or(usize::MAX)
    });
    pairs.into_iter().next()
}
