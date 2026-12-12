use super::*;
use super::payload::str_field;
use std::collections::BTreeMap;

/// Assemble a deck from commit entries entirely in-process —
/// the server's `build_export` with the library owner as the
/// exporter (P4; the showroom face keeps its own copy in
/// `assemble_showroom_deck`, T1). Personalization resolves exactly
/// like the server's: company tokens always, the exporter's
/// profile for a personal export, personal fields scrubbed for a
/// company export, and a valueless placeholder blocks the export.
/// Resolve chosen page positions of `version` to direct
/// spec pages, each with the single-page package it was
/// resolved from (the caller needs the packages for the
/// personalize token scan). `None` — never an error — when
/// ANY chosen page cannot be resolved to its page entity:
/// an empty entity id, no page row for the id, the
/// per-page package read failing, or its bytes not
/// serializing. Those are exactly the cases where the
/// byte road's `version_page_packages` serves the stored
/// fragment instead (whole-version or per-page legacy),
/// and the direct road's discipline is to step aside for
/// the whole deck rather than mix roads per page.
pub(crate) fn spec_pages_for(
    store: &Store,
    version: &qimu_core::store::VersionRec,
    chosen: &[usize],
) -> Option<Vec<(crate::direct_show::SpecPage, Package)>> {
    let mut out = Vec::with_capacity(chosen.len());
    for &pos in chosen {
        let info = version.pages.get(pos)?;
        if info.id.is_empty() {
            return None;
        }
        match store.get_page(&info.id) {
            Ok(Some(_)) => {}
            _ => return None,
        }
        let pkg = store.version_page_package(version, pos).ok()?;
        let bytes = pkg.to_bytes().ok()?;
        out.push((
            crate::direct_show::SpecPage {
                page_id: info.id.clone(),
                fp: info.fp.clone(),
                package: bytes,
            },
            pkg,
        ));
    }
    Some(out)
}

/// The "personal" binding's substitution values for
/// `owner`, built exactly as the deck builders build
/// them: company profile fields mapped to their
/// `company_*` tokens (non-empty values only), then
/// `name`, then the owner's own profile entries
/// (non-empty only).
fn personal_values(
    store: &Store,
    owner: &UserRec,
) -> Result<BTreeMap<String, String>, String> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in store.company_profile()? {
        let token = match k.as_str() {
            "phone" => "company_phone",
            "website" => "company_website",
            "address" => "company_address",
            "gongzhonghao" => "company_gongzhonghao",
            _ => continue,
        };
        if !v.is_empty() {
            values.insert(token.to_string(), v);
        }
    }
    values.insert("name".to_string(), owner.display_name.clone());
    for (k, v) in store.profile(&owner.id)? {
        if !v.is_empty() {
            values.insert(k, v);
        }
    }
    Ok(values)
}

/// The personalize refusal verdict over a set of page
/// packages, identical to running `substitute` on their
/// assembly: assembly keeps every fragment's slide parts
/// verbatim, so the assembled deck's token set is the
/// union over the packages, and the missing set (tokens
/// with no value, sorted and deduped as `substitute`
/// returns it) is this.
fn missing_placeholders(
    pkgs: &[Package],
    values: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for pkg in pkgs {
        for tok in qimu_core::personalize::find_tokens(pkg) {
            if !values.contains_key(&tok) && !missing.contains(&tok) {
                missing.push(tok);
            }
        }
    }
    missing.sort();
    missing.dedup();
    missing
}

/// Resolve commit entries to a direct spec, mirroring the
/// entry loop the deck builders run: per entry the
/// resolved version's chosen pages (excerpt positions or
/// all), each carrying its DB script, then the personal
/// binding's refusal verdict over the whole sequence.
/// `Ok(None)` = some page has no entity to resolve to —
/// the byte road may still serve the deck from stored
/// fragments, so the direct road steps aside whole-deck.
pub(crate) fn entries_deck_spec(
    store: &Store,
    owner: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
) -> Result<Option<crate::direct_show::ShowDeckSpec>, String> {
    let mut pages: Vec<crate::direct_show::SpecPage> = Vec::new();
    let mut scripts: Vec<String> = Vec::new();
    let mut pkgs: Vec<Package> = Vec::new();
    for e in entries {
        let version = store
            .resolve_entry_version(e)?
            .ok_or_else(|| "有条目无法解析到版本（模块尚无已发布版本）".to_string())?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..version.pages.len()).collect(),
        };
        let Some(resolved) = spec_pages_for(store, &version, &chosen) else {
            return Ok(None);
        };
        for (pos, (page, pkg)) in chosen.iter().zip(resolved) {
            scripts.push(version.scripts.get(*pos).cloned().unwrap_or_default());
            pages.push(page);
            pkgs.push(pkg);
        }
    }
    if pages.is_empty() {
        return Err(tr("没有可导出的页面").into());
    }
    let values = personal_values(store, owner)?;
    let missing = missing_placeholders(&pkgs, &values);
    if !missing.is_empty() {
        return Err(format!(
            "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
            missing.join("、")
        ));
    }
    Ok(Some(crate::direct_show::ShowDeckSpec {
        pages,
        scripts,
        personalize: Some(values),
    }))
}

pub(crate) fn payload_with_names(store: &Store, kind: &str, id: &str, mut v: Value) -> Value {
    if let Ok(map) = store.object_names_map(kind, id) {
        if !map.is_empty() {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("names".to_string(), Value::Object(map));
            }
        }
    }
    v
}

/// An entry row's `unit_name` in the face's presented
/// language (lang-names line B): the unit's name in `lang`
/// via `Store::object_name`, falling back to the unit's base
/// name when no name exists for that language. `lang = None`
/// lets core fall back to the first-priority language, then
/// the base column.
pub(crate) fn presented_unit_name(
    store: &Store,
    unit: &Option<qimu_core::store::UnitRec>,
    lang: Option<&str>,
) -> Option<String> {
    unit.as_ref().map(|u| {
        store
            .object_name("unit", &u.id, lang)
            .ok()
            .flatten()
            .unwrap_or_else(|| u.name.clone())
    })
}

/// The `unit_json` wrapper of the server, over an already-locked
/// store: `{unit, renditions: [{rendition, latest, versions}]}`.
/// The REST list endpoint sends `versions: []` and only the detail
/// endpoint fills it; the local face fills it in both (P1 — the
/// wall and detail version strips read it from the list data).
pub(crate) fn unit_json(store: &Store, unit: &qimu_core::store::UnitRec) -> Value {
    let mut rends = Vec::new();
    if let Ok(list) = store.list_renditions(&unit.id) {
        for r in &list {
            let all = store.list_versions(&r.id).unwrap_or_default();
            // The unnumbered working draft leaves the version
            // list and rides its own field (server unit_json
            // parity): the history line is numbered versions.
            let working = all.iter().find(|v| v.status == "working").cloned();
            let numbered: Vec<_> =
                all.into_iter().filter(|v| v.status != "working").collect();
            // `versions` itself keeps the payload (semver)
            // order every other consumer reads; the arranged
            // display order rides `line_order` alone.
            let line_order: Vec<String> = if numbered.iter().any(|v| v.line_pos.is_some()) {
                let mut arranged = numbered.clone();
                arranged.sort_by_key(|v| v.line_pos.unwrap_or(i64::MAX));
                arranged.iter().map(|v| v.id.clone()).collect()
            } else {
                numbered.iter().map(|v| v.id.clone()).collect()
            };
            let latest = store.latest_version(&r.id).ok().flatten();
            let use_sel = store.get_use_sel(&unit.id, &r.id).ok().flatten();
            rends.push(json!({
                "rendition": serde_json::to_value(r).unwrap_or(Value::Null),
                "latest": serde_json::to_value(latest).unwrap_or(Value::Null),
                "versions": serde_json::to_value(numbered).unwrap_or(Value::Null),
                "working": serde_json::to_value(working).unwrap_or(Value::Null),
                "line_order": line_order,
                "use_sel": use_sel,
            }));
        }
    }
    let mut obj = serde_json::Map::new();
    obj.insert(
        "unit".into(),
        payload_with_names(
            store,
            "unit",
            &unit.id,
            serde_json::to_value(unit).unwrap_or(Value::Null),
        ),
    );
    obj.insert("renditions".into(), Value::Array(rends));
    // Bound-language digest (user ruling 2026-12-02): the
    // #30 wall card's language labels read their bound set
    // from here — the wall never fetches per-unit bindings,
    // and this is the same set the #31 faces compute from
    // the unit's binding rows (see Store::bound_langs_by_version).
    let bound_langs: serde_json::Map<String, Value> = store
        .bound_langs_by_version(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(vid, langs)| {
            (
                vid,
                Value::Array(langs.into_iter().map(Value::String).collect()),
            )
        })
        .collect();
    obj.insert("bound_langs".into(), Value::Object(bound_langs));
    // Review marks (user ruling 2026-12-04): the #30 wall
    // card's chip and the #31 history cards read the mark
    // set from here — keyed by version id, the same shape
    // as `bound_langs` above. A pure reminder bit; nothing
    // downstream of this map gates on it.
    let review_marks: serde_json::Map<String, Value> = store
        .review_marks_by_version(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(vid, mark)| {
            (
                vid,
                json!({ "source": mark.source, "marked_ms": mark.marked_ms }),
            )
        })
        .collect();
    obj.insert("review_marks".into(), Value::Object(review_marks));
    Value::Object(obj)
}

/// One commit's entries with their resolved versions — the
/// server's `resolved_entries` helper, over an already-locked
/// store.
pub(crate) fn resolved_entries(store: &Store, commit: &qimu_core::store::CommitRec) -> Vec<Value> {
    commit
        .entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store.resolve_entry_version(e).ok().flatten();
            let locked_id = match &e.policy {
                qimu_core::model::EntryPolicy::Locked { version_id } => {
                    Some(version_id.0.clone())
                }
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            // unit_name presentation language: the entry's
            // rendition language (`rend.lang`).
            let unit_name =
                presented_unit_name(store, &unit, rend.as_ref().map(|r| r.lang.as_str()));
            json!({
                "entry": e,
                "unit_name": unit_name,
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

/// Origin label for a move-to-trash (the server's `trash_origin`):
/// the home folder's name, or the surface fallback.
pub(super) fn trash_origin(store: &Store, folder_id: Option<&str>, fallback: &str) -> String {
    match folder_id {
        Some(fid) => store
            .list_folders()
            .ok()
            .and_then(|fs| fs.into_iter().find(|f| f.id == fid))
            .map(|f| f.name)
            .unwrap_or_else(|| fallback.to_string()),
        None => fallback.to_string(),
    }
}

/// Cover for a trash row (the server's `trash_cover`): the version
/// whose first page represents the object (unit → latest version
/// of its first rendition; index → first resolved entry of the
/// main branch head), plus its page count.
pub(super) fn trash_cover(
    store: &Store,
    row: &qimu_core::store::TrashRec,
) -> (Option<String>, i64) {
    let ver = match row.kind.as_str() {
        "unit" => store
            .list_renditions(&row.object_id)
            .ok()
            .and_then(|rs| rs.into_iter().next())
            .and_then(|r| store.latest_version(&r.id).ok().flatten()),
        // A version row's cover is the version itself (read
        // directly — list_versions hides trashed versions, which
        // is exactly what this row is).
        "version" => store.get_version(&row.object_id).ok(),
        "index" => store
            .branch_head(&row.object_id, "main")
            .ok()
            .flatten()
            .and_then(|cid| store.get_commit(&cid).ok())
            .and_then(|c| c.entries.into_iter().next())
            .and_then(|e| store.resolve_entry_version(&e).ok().flatten()),
        "showroom" => store
            .get_showroom_any(&row.object_id)
            .ok()
            .flatten()
            .and_then(|item| {
                let commit = match &item.commit_id {
                    Some(cid) => store.get_commit(cid).ok(),
                    None => item
                        .source_index_id
                        .as_ref()
                        .and_then(|id| store.branch_head(id, "main").ok().flatten())
                        .and_then(|head| store.get_commit(&head).ok()),
                }?;
                let first = commit.entries.into_iter().next()?;
                store.resolve_entry_version(&first).ok().flatten()
            }),
        _ => None,
    };
    match ver {
        Some(v) => (Some(v.id), v.page_count),
        None => (None, 0),
    }
}

/// One query parameter of a request path, percent-decoded (the
/// client's `query_component` encodes everything outside
/// `[A-Za-z0-9-._~]` as %XX, so a literal '+' is data, never a
/// space).
pub(super) fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
