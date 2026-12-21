//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ----------------------------------------------------------------
// Pure assembly (the testable half): route payloads in,
// render data out. Field names follow the core model's
// serde shapes verbatim (module_model.rs).
// ----------------------------------------------------------------

pub(crate) fn canonical_version_from(v: &Value) -> CanonicalVersion {
    CanonicalVersion {
        id: s(v, "id"),
        kind: s(v, "kind"),
        number: v
            .get("number")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string),
        name: s(v, "name"),
        position: i(v, "position"),
        languages: Vec::new(),
        page_counts: Vec::new(),
        review_mark: None,
    }
}

/// The version detail read's per-language page counts
/// (line UD): [{language, page_count}] in group order.
pub(crate) fn canonical_page_counts_from(
    resp: &Value,
) -> Vec<(String, usize)> {
    resp.get("page_counts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            (
                s(c, "language"),
                i(c, "page_count").max(0) as usize,
            )
        })
        .collect()
}

/// The version detail read's review mark (line UD): the
/// mark's source wording, None when the version carries
/// no mark.
pub(crate) fn canonical_review_mark_from(resp: &Value) -> Option<String> {
    resp.get("review_mark")
        .and_then(|m| m.get("source"))
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
}

/// The import-stats read's render data (ruling
/// 2026-12-21): every count defaults to 0 on a partial
/// payload, so the panel and the republish dialog read
/// one shape whatever answered.
pub(crate) fn canonical_import_stats_from(resp: &Value) -> ModuleImportStats {
    ModuleImportStats {
        batches: i(resp, "batches"),
        occurrences: i(resp, "occurrences"),
        reused: i(resp, "reused"),
        last_created_ms: i(resp, "last_created_ms"),
        latest_index_refs: i(resp, "latest_index_refs"),
        fixed_index_refs: i(resp, "fixed_index_refs"),
        latest_demo_refs: i(resp, "latest_demo_refs"),
        fixed_demo_refs: i(resp, "fixed_demo_refs"),
    }
}

/// The greatest active formal number (the module's
/// current formal head), or None with no formal version.
pub(crate) fn canonical_latest_formal_number(
    versions: &[CanonicalVersion],
) -> Option<qimu_core::semver::SemVer> {
    versions
        .iter()
        .filter(|v| v.is_formal())
        .filter_map(|v| v.number.as_deref())
        .filter_map(|n| qimu_core::semver::SemVer::parse(n).ok())
        .max()
}

/// The republish dialog's seeded number (ruling
/// 2026-12-21): the latest formal number's minor bump —
/// a republish becomes the newest formal version, and
/// the minor tier is the standing "new release" step.
pub(crate) fn canonical_republish_default_number(
    versions: &[CanonicalVersion],
) -> String {
    match canonical_latest_formal_number(versions) {
        Some(latest) => latest
            .bumped(qimu_core::semver::Increment::Minor)
            .to_string(),
        None => "1.0.0".to_string(),
    }
}

/// Why a typed republish number cannot submit, or the
/// normalized number when it can (ruling 2026-12-21):
/// strict X.Y.Z format, and no collision with an active
/// formal number — the dialog says which, and never
/// submits a number core would refuse.
pub(crate) fn canonical_republish_number_check(
    versions: &[CanonicalVersion],
    input: &str,
) -> Result<String, &'static str> {
    let parsed = qimu_core::semver::SemVer::parse(input.trim())
        .map_err(|_| "format")?;
    let taken = versions
        .iter()
        .filter(|v| v.is_formal())
        .filter_map(|v| v.number.as_deref())
        .filter_map(|n| qimu_core::semver::SemVer::parse(n).ok())
        .any(|n| n == parsed);
    if taken {
        Err("taken")
    } else {
        Ok(parsed.to_string())
    }
}

pub(crate) fn canonical_versions_from(resp: &Value) -> Vec<CanonicalVersion> {
    resp.get("versions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(canonical_version_from)
        .collect()
}

pub(crate) fn canonical_languages_from(resp: &Value) -> Vec<CanonicalLanguage> {
    resp.get("languages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| CanonicalLanguage {
            language: s(l, "language"),
            page_group_id: s(l, "page_group_id"),
        })
        .collect()
}

/// The pages read's render data: the resolved language, the
/// fallback flag and the page rows (entity fields and
/// reference fields kept apart, §2.2/§2.3).
pub(crate) fn canonical_pages_from(
    resp: &Value,
) -> (String, bool, Vec<CanonicalPage>) {
    let pages = resp
        .get("pages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| CanonicalPage {
            id: s(p, "id"),
            reference_id: s(p, "reference_id"),
            group_id: s(p, "group_id"),
            position: i(p, "position"),
            content_hash: s(p, "content_hash"),
            title: s(p, "title"),
            description: s(p, "description"),
            notes_text: s(p, "notes_text"),
            fingerprint: s(p, "fingerprint"),
            text_fp: s(p, "text_fp"),
            loose_fp: s(p, "loose_fp"),
            provenance: {
                let v = s(p, "provenance");
                if v.is_empty() { "auto".to_string() } else { v }
            },
            reference_count: i(p, "reference_count"),
            translation_link_count: i(p, "translation_link_count"),
            translation_stale: p
                .get("translation_stale")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .collect();
    (
        s(resp, "language"),
        resp.get("fallback").and_then(Value::as_bool).unwrap_or(false),
        pages,
    )
}

/// The face's default selection: the formal version with
/// the greatest number (the module's current formal head);
/// with no formal version, the first version in wall order.
/// Drafts never outrank a formal version here — a draft is
/// work in progress, not the module's face.
pub(crate) fn canonical_default_version(
    versions: &[CanonicalVersion],
) -> Option<String> {
    let mut best: Option<(&CanonicalVersion, qimu_core::semver::SemVer)> = None;
    for v in versions {
        if !v.is_formal() {
            continue;
        }
        let Some(number) = &v.number else { continue };
        let Ok(parsed) = qimu_core::semver::SemVer::parse(number) else {
            continue;
        };
        if best.is_none_or(|(_, b)| parsed > b) {
            best = Some((v, parsed));
        }
    }
    best.map(|(v, _)| v.id.clone())
        .or_else(|| versions.first().map(|v| v.id.clone()))
}

/// The module record's pinned in-use version ID (line YC),
/// read off the module payload the snapshot carries; None
/// in the automatic mode （保持最新） and on payloads that
/// predate the field.
pub(crate) fn canonical_pinned_in_use(module: &Value) -> Option<&str> {
    module
        .get("pinned_in_use_version_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

/// The module's in-use version on this face (line YC, user
/// ruling 2026-12-07 12:37): the pinned version while a pin
/// stands, the derived default above otherwise. Core's
/// resolution is the authority — it validates the pin
/// against the module's active formal set on every read —
/// and the listing this face holds is that same active set
/// (trashed and consumed rows never reach it), so a pin
/// naming a listed formal version IS core's answer; any
/// other pin value falls back to the derivation exactly as
/// core's read does.
pub(crate) fn canonical_in_use_version(
    versions: &[CanonicalVersion],
    pinned: Option<&str>,
) -> Option<String> {
    if let Some(pinned) = pinned {
        if versions.iter().any(|v| v.id == pinned && v.is_formal()) {
            return Some(pinned.to_string());
        }
    }
    canonical_default_version(versions)
}

/// The detail payload the shared frame chrome (header) reads
/// for a canonical frame: the module record under "unit" so
/// the standing header renders its name and description; no
/// "renditions" — the old body stays empty by construction.
pub(crate) fn canonical_detail_payload(cu: &CanonicalUnit) -> Value {
    let module = &cu.module;
    json!({
        "unit": {
            "id": s(module, "id"),
            "name": s(module, "name"),
            "description": s(module, "description"),
        },
        "module": module.clone(),
        "versions": cu.versions.iter().map(|v| json!({
            "id": v.id,
            "kind": v.kind,
            "number": v.number,
            "position": v.position,
            "languages": v.languages.iter().map(|l| l.language.clone()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// The bottom bar's view target for a canonical module
/// frame (line VB, user ruling 2026-12-06 22:53: the five
/// views' only entry is the bottom bar): the ACTIVE
/// version's shown-language pages as a Pages target, so
/// the bar's 缩略图 / 普通 seats — and the target's own
/// enablement — resolve the canonical face exactly as
/// they resolve a showroom deck. The legacy seat chain
/// (resolve_unit_bar_version) reads the frame detail's
/// renditions, which a canonical payload never carries,
/// so without this seat every bar view button stands
/// grey on #31. 播放 / 演示者 / 备注 take their canonical
/// channels in the bar's click arms (the hosted show
/// assembles from local material; the notes slot reads
/// the canonical pages) — this target is what lights
/// them.
/// The notes view's construction parts over one snapshot
/// (line WC, factored out of the top frame's seat): the
/// view title, the shown group's pages as view pages, the
/// page titles, and the note references keyed back to the
/// canonical pages — an edit in the notes view writes the
/// canonical page's notes. `None` when the snapshot has no
/// selected version or the shown group is empty.
pub(crate) fn canonical_notes_parts(
    cu: &CanonicalUnit,
) -> Option<(
    String,
    Vec<ShowroomPage>,
    Vec<String>,
    HashMap<(String, usize), CanonNoteRef>,
)> {
    let version = cu.selected()?;
    if cu.pages.is_empty() {
        return None;
    }
    let view_title = format!("{} · {}", s(&cu.module, "name"), version.label());
    let view_pages: Vec<ShowroomPage> = cu
        .pages
        .iter()
        .enumerate()
        .map(|(slot, p)| ShowroomPage {
            version_id: version.id.clone(),
            slot,
            note: p.notes_text.clone(),
            lang: cu.pages_language.clone(),
        })
        .collect();
    let titles: Vec<String> = cu.pages.iter().map(|p| p.title.clone()).collect();
    let mut canon_notes: HashMap<(String, usize), CanonNoteRef> = HashMap::new();
    for (slot, p) in cu.pages.iter().enumerate() {
        canon_notes.insert(
            (version.id.clone(), slot),
            CanonNoteRef {
                page_id: p.id.clone(),
                reference_id: p.reference_id.clone(),
                content_hash: p.content_hash.clone(),
                title: p.title.clone(),
                description: p.description.clone(),
            },
        );
    }
    Some((view_title, view_pages, titles, canon_notes))
}

pub(crate) fn canonical_pages_bar_target(
    cu: &CanonicalUnit,
) -> Option<crate::BarViewTarget> {
    let version = cu.selected()?;
    if cu.pages.is_empty() {
        return None;
    }
    Some(crate::BarViewTarget::Pages {
        host: Some(crate::CanonViewHost::Modules(vec![(
            s(&cu.module, "id"),
            version.id.clone(),
        )])),
        title: format!("{} · {}", s(&cu.module, "name"), version.label()),
        pages: cu
            .pages
            .iter()
            .enumerate()
            .map(|(slot, p)| crate::ShowroomPage {
                version_id: version.id.clone(),
                slot,
                note: p.notes_text.clone(),
                lang: cu.pages_language.clone(),
            })
            .collect(),
    })
}

// ----------------------------------------------------------------
// App side: probe, snapshot loading, act execution. Every
// call goes through call_work onto the canonical routes.
// ----------------------------------------------------------------
