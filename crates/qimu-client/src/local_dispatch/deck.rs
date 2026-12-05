use super::*;
use super::payload::str_field;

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

/// One version's page selection for a selection export
/// (#30 / #31 / #105, user ruling 2026-12-02): the version
/// pinned whole (`slots: None`) or the given page slots of
/// it, in ascending order. The deck bar resolves these from
/// the three faces' selections; the producers
/// (LocalStore::assemble_unit_pages_deck and the
/// /v1/units/export-pages dispatch arm) turn them into deck
/// bytes through the standing export funnel — never a
/// second assembler.
#[derive(Clone)]
pub(crate) struct UnitPagesSpec {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub slots: Option<Vec<usize>>,
}

/// The export entries behind a page selection: one locked
/// entry per spec, pinned to its exact version (the version
/// the face displays — a working draft or a non-latest
/// numbered version included, which only the locked arm
/// resolves verbatim), carrying the selected slots as
/// excerpt tokens in ascending order (the excerpt
/// resolution preserves token order, so the deck's page
/// order is the version's own order, never the click
/// order). A slot whose page carries no entity id (a
/// pre-migration row) falls back to its numeric token, the
/// excerpt resolution's compat read.
pub(crate) fn unit_pages_entries(
    store: &Store,
    specs: &[UnitPagesSpec],
) -> Result<Vec<qimu_core::model::IndexEntry>, String> {
    let mut entries = Vec::with_capacity(specs.len());
    for spec in specs {
        let version = store.get_version(&spec.version_id)?;
        let excerpt_slots = spec.slots.as_ref().map(|slots| {
            slots
                .iter()
                .map(|&slot| match version.pages.get(slot) {
                    Some(p) if !p.id.is_empty() => p.id.clone(),
                    _ => slot.to_string(),
                })
                .collect::<Vec<String>>()
        });
        // The entry's language stamp: the spec version's
        // own stamp, else its rendition's birth language
        // (the core `binding_lang_of` precedence). These
        // export entries are transient and locked, so the
        // stamp is never read back — it is filled for shape
        // fidelity, without the name normalization the
        // core's creation-time stamping applies.
        let lang = if !version.lang.is_empty() {
            version.lang.clone()
        } else {
            store
                .get_rendition(&spec.rendition_id)
                .map(|r| r.lang)
                .unwrap_or_default()
        };
        entries.push(qimu_core::model::IndexEntry {
            unit_id: qimu_core::model::Id(spec.unit_id.clone()),
            rendition_id: qimu_core::model::Id(spec.rendition_id.clone()),
            lang,
            policy: qimu_core::model::EntryPolicy::Locked {
                version_id: qimu_core::model::Id(spec.version_id.clone()),
            },
            locked_semver: None,
            excerpt_slots,
            provisional: None,
        });
    }
    Ok(entries)
}

/// The export-pages route body's targets as page-selection
/// specs (the deck bar's serialization of UnitPagesSpec).
pub(crate) fn unit_pages_specs_of(body: &Value) -> Vec<UnitPagesSpec> {
    body.get("targets")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| UnitPagesSpec {
                    unit_id: str_field(t, "unit_id").unwrap_or_default(),
                    rendition_id: str_field(t, "rendition_id").unwrap_or_default(),
                    version_id: str_field(t, "version_id").unwrap_or_default(),
                    slots: t.get("slots").and_then(|v| v.as_array()).map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_u64().map(|n| n as usize))
                            .collect()
                    }),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One displayed page of an explicit entry-set export
/// (langswitch follow-up, user ruling 2026-12-03): a page
/// of a switched index / deck detail's display sequence,
/// addressed by the version it is displayed FROM and its
/// position in that version. `unit_id` is the sending
/// face's best knowledge of the owning unit (an index
/// row's entry unit; a deck segment's source-entry unit);
/// the store derives the true owner from the version
/// record in entry_set_entries — a bound page's home unit
/// is whatever unit its version lives in, regardless of
/// what the face could name.
#[derive(Clone)]
pub(crate) struct EntrySetPage {
    pub unit_id: String,
    pub version_id: String,
    pub page_idx: usize,
}

/// The export-entries route body's display set as
/// entry-set pages (the faces' serialization of
/// EntrySetPage, in display order).
pub(crate) fn entry_set_pages_of(body: &Value) -> Vec<EntrySetPage> {
    body.get("entries")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| EntrySetPage {
                    unit_id: str_field(t, "unit_id").unwrap_or_default(),
                    version_id: str_field(t, "version_id").unwrap_or_default(),
                    page_idx: t
                        .get("page_idx")
                        .and_then(|v| v.as_u64())
                        .map(|n| n as usize)
                        .unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The export entries behind an explicit entry set: the
/// display pages grouped into locked entries on their
/// exact versions — one entry per run of consecutive
/// same-version pages, carrying the run's pages as
/// excerpt tokens in display order (the excerpt
/// resolution preserves token order, so the deck's page
/// order is the display order). A page the display shows
/// TWICE from one version (a deck segment whose source
/// pages paired onto the same counterpart page) closes
/// the current entry and opens a fresh one at the repeat:
/// excerpt_positions dedupes within a single entry only,
/// so the split keeps the duplicate exactly as displayed
/// while ordinary runs stay one entry. The owning unit
/// and rendition are read off the version record itself
/// (the page's standing home — for a bound page, the
/// counterpart's unit), and the language stamp follows
/// unit_pages_entries' precedence (the version's own
/// stamp, else its rendition's birth language); these
/// entries are transient and locked, so the stamp is
/// filled for shape fidelity only. A position outside
/// the version's pages is skipped, the excerpt
/// resolution's own compat read.
pub(crate) fn entry_set_entries(
    store: &Store,
    pages: &[EntrySetPage],
) -> Result<Vec<qimu_core::model::IndexEntry>, String> {
    // Per-version facts, read once: (unit_id, lang) — the
    // rendition's unit is the version's owning unit.
    let mut facts: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    let mut entries: Vec<qimu_core::model::IndexEntry> = Vec::new();
    // The open entry: its version, its excerpt tokens and
    // the positions they already cover.
    let mut open: Option<(String, Vec<String>, std::collections::HashSet<usize>)> = None;
    let close = |open: &mut Option<(String, Vec<String>, std::collections::HashSet<usize>)>,
                 entries: &mut Vec<qimu_core::model::IndexEntry>,
                 facts: &std::collections::HashMap<String, (String, String)>|
     -> Result<(), String> {
        if let Some((version_id, tokens, _)) = open.take() {
            let version = store.get_version(&version_id)?;
            let (unit_id, lang) = facts
                .get(&version_id)
                .cloned()
                .unwrap_or_default();
            entries.push(qimu_core::model::IndexEntry {
                unit_id: qimu_core::model::Id(unit_id),
                rendition_id: qimu_core::model::Id(version.rendition_id.clone()),
                lang,
                policy: qimu_core::model::EntryPolicy::Locked {
                    version_id: qimu_core::model::Id(version_id),
                },
                locked_semver: None,
                excerpt_slots: Some(tokens),
                provisional: None,
            });
        }
        Ok(())
    };
    for page in pages {
        let version = store.get_version(&page.version_id)?;
        if page.page_idx >= version.pages.len() {
            continue;
        }
        if !facts.contains_key(&page.version_id) {
            let rendition = store.get_rendition(&version.rendition_id);
            let unit_id = match &rendition {
                Ok(r) if !r.unit_id.is_empty() => r.unit_id.clone(),
                _ => page.unit_id.clone(),
            };
            let lang = if !version.lang.is_empty() {
                version.lang.clone()
            } else {
                rendition.map(|r| r.lang).unwrap_or_default()
            };
            facts.insert(page.version_id.clone(), (unit_id, lang));
        }
        let repeat = match &open {
            Some((vid, _, seen)) => {
                vid == &page.version_id && seen.contains(&page.page_idx)
            }
            None => false,
        };
        let same_version =
            matches!(&open, Some((vid, _, _)) if vid == &page.version_id);
        if repeat || !same_version {
            close(&mut open, &mut entries, &facts)?;
            open = Some((page.version_id.clone(), Vec::new(), Default::default()));
        }
        let token = match version.pages.get(page.page_idx) {
            Some(p) if !p.id.is_empty() => p.id.clone(),
            _ => page.page_idx.to_string(),
        };
        let (_, tokens, seen) = open.as_mut().unwrap();
        tokens.push(token);
        seen.insert(page.page_idx);
    }
    close(&mut open, &mut entries, &facts)?;
    Ok(entries)
}

pub(crate) fn build_deck_local(
    store: &Store,
    exporter: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    build_deck_local_asof(store, exporter, entries, source, kind, include_notes, None)
}

/// The snapshot wall's export funnel: identical to
/// `build_deck_local`, but every entry resolves as of
/// `as_of` (the source commit's creation time) when given,
/// so the assembled deck is the deck of that moment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_deck_local_asof(
    store: &Store,
    exporter: &UserRec,
    entries: &[qimu_core::model::IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    as_of: Option<i64>,
) -> Result<(Vec<u8>, Manifest, i64), String> {
    let mut pkgs: Vec<Package> = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut binding_scripts: Vec<Vec<String>> = Vec::new();
    for e in entries {
        let version = (match as_of {
            Some(t) => store.resolve_entry_version_at(e, t),
            None => store.resolve_entry_version(e),
        })?
        .ok_or_else(|| "有条目无法解析到版本（模块尚无已发布版本）".to_string())?;
        let singles = store.version_page_packages(&version)?;
        let chosen: Vec<usize> = match &e.excerpt_slots {
            Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
            None => (0..singles.len()).collect(),
        };
        let mut fps = Vec::new();
        let mut scripts = Vec::new();
        for i in &chosen {
            if let Some(p) = version.pages.get(*i) {
                fps.push(p.fp.clone());
            }
            scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
            pkgs.push(singles[*i].clone());
        }
        binding_scripts.push(scripts);
        bindings.push(Binding {
            unit_id: e.unit_id.0.clone(),
            rendition_id: e.rendition_id.0.clone(),
            version_id: version.id.clone(),
            version_semver: version.semver.clone(),
            page_fps: fps,
        });
    }
    if pkgs.is_empty() {
        return Err(tr("没有可导出的页面").into());
    }
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs)?;
    // Media compression (derivative line): registered
    // derivatives replace their originals in the assembled
    // copy — the library itself is never touched, and the
    // export gate below still runs on the result.
    store.apply_media_derivatives(&mut assembled)?;
    // Layout pruning (user ruling 2026-12-02): the assembled copy
    // keeps only the slide layouts its slides actually use — the
    // master family's unused layouts and their media stay in the
    // library but leave the exported file.
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    {
        use qimu_core::personalize;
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
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else {
            values.insert("name".to_string(), exporter.display_name.clone());
            for (k, v) in store.profile(&exporter.id)? {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            &[]
        };
        let missing = personalize::substitute(&mut assembled, &values, scrub);
        if !missing.is_empty() {
            return Err(format!(
                "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                missing.join("、")
            ));
        }
    }
    let deck = assembled.to_bytes()?;
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        bindings,
    };
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest)?;
    Ok((deck, manifest, page_count))
}

/// Attach the per-language name map (lang-names line B) to an
/// object payload: when the object carries names in other
/// languages (`Store::object_names_map` non-empty), the map
/// rides as a `names` key inside the object's own JSON object,
/// next to its base name. An empty map adds no key. The local
/// mirror of the server's `payload_with_names`.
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

/// The detail-face payload extras (server unit_json parity):
/// the derived header status badges and the explicit history
/// language mounts. Only the single-unit detail assembly pays
/// for them — list rows and kids rows carry empty arrays.
pub(super) fn unit_detail_extras(store: &Store, payload: &mut Value, unit: &qimu_core::store::UnitRec) {
    let badges: Vec<Value> = store
        .unit_status_badges(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(kind, text)| json!({ "kind": kind, "text": text }))
        .collect();
    let mounts = store.list_lang_mounts(&unit.id).unwrap_or_default();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("status_badges".into(), Value::Array(badges));
        obj.insert(
            "lang_mounts".into(),
            serde_json::to_value(mounts).unwrap_or(Value::Null),
        );
    }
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

/// One commit's entries resolved as of the commit's own
/// creation time — the historical snapshot wall's data
/// (snapshot design §1.3/§3), the local mirror of the
/// server's `resolved_entries_at`. Same JSON shape as
/// `resolved_entries`; only the resolution clock differs.
pub(crate) fn resolved_entries_at(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
) -> Vec<Value> {
    resolved_entries_at_impl(store, commit, None)
}

/// The snapshot face's language presentation (user
/// ruling 2026-12-04 01:01), the local mirror of the
/// server's `resolved_entries_at_lang`: the as-of rows
/// with each entry's anchor version presented by its
/// block counterpart in `target` — same number, else
/// nearest, else the `top` language's pick (core
/// `snapshot_lang_counterpart` carries the pick; this
/// layer only rewrites the row's presented version,
/// form and language, and flags the row
/// `lang_presented` (`lang_missing` too when the pick
/// fell back to the top language). Presentation only:
/// the commit's
/// stored entries are never rewritten.
pub(crate) fn resolved_entries_at_lang(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    target: &str,
    top: &str,
) -> Vec<Value> {
    resolved_entries_at_impl(store, commit, Some((target, top)))
}

fn resolved_entries_at_impl(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    lang_pick: Option<(&str, &str)>,
) -> Vec<Value> {
    commit
        .entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let mut resolved = store
                .resolve_entry_version_at(e, commit.created_ms)
                .ok()
                .flatten();
            let locked_id = match &e.policy {
                qimu_core::model::EntryPolicy::Locked { version_id } => {
                    Some(version_id.0.clone())
                }
                _ => None,
            };
            let mut substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            let mut form = rend.as_ref().map(|r| r.form.clone());
            let mut lang = rend.as_ref().map(|r| r.lang.clone());
            let mut lang_presented = false;
            let mut lang_missing = false;
            // The pick runs inside the anchor borrow's
            // scope and returns owned data; the rewrite
            // applies after the borrow ends.
            let pick = match (&resolved, lang_pick) {
                (Some(anchor), Some((target, top))) => {
                    store.snapshot_lang_counterpart(&anchor.id, target, top)
                }
                _ => None,
            };
            if let Some((v, f, l, fell_back)) = pick {
                let differs = resolved
                    .as_ref()
                    .map(|a| a.id != v.id)
                    .unwrap_or(false);
                if differs {
                    form = Some(f);
                    lang = Some(l);
                    substituted = false;
                    resolved = Some(v);
                }
                if fell_back {
                    // The block holds nothing in the
                    // target language: what presents is
                    // the first-priority language's
                    // content, and the row says so — the
                    // face marks it with the standing
                    // missing-translation chip (user
                    // correction 2026-12-04 01:09). The
                    // fallback can land on the anchor
                    // itself (it already stands in the
                    // top language); the mark rides
                    // either way.
                    lang_missing = true;
                }
                if fell_back || differs {
                    lang_presented = true;
                }
            }
            // unit_name presentation language: the row's own
            // presented rendition language — the `lang` local
            // after the snapshot language pick rewrote it.
            let unit_name = presented_unit_name(store, &unit, lang.as_deref());
            // The as-of version line of the presented
            // version's own rendition (the #20.1.6 quick
            // strip's data): the versions that stood as
            // published content at the commit's moment,
            // plus the presented version itself — never
            // the rendition's current line, so a version
            // born after the commit cannot leak into a
            // historical card. Empty when the entry
            // resolves to nothing.
            let line = match &resolved {
                Some(v) => store
                    .version_line_at(&v.rendition_id, commit.created_ms, Some(&v.id))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            let mut row = json!({
                "entry": e,
                "unit_name": unit_name,
                "form": form,
                "lang": lang,
                "resolved": resolved,
                "substituted": substituted,
                "line": line,
            });
            if lang_presented {
                row["lang_presented"] = Value::Bool(true);
            }
            if lang_missing {
                row["lang_missing"] = Value::Bool(true);
            }
            row
        })
        .collect()
}

/// One commit's entries resolved through a showroom item's
/// publish pins — the server's `resolved_entries_showroom`,
/// over an already-locked store. The unpinned sibling above is
/// the index face's follow-latest resolution; a showroom item
/// publishes its pinned formal version.
pub(crate) fn resolved_entries_pinned(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    pins: &[String],
) -> Vec<Value> {
    commit
        .entries
        .iter()
        .enumerate()
        .map(|(pos, e)| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store
                .resolve_showroom_entry(e, pins.get(pos).map(|s| s.as_str()))
                .ok()
                .flatten();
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
            // rendition language (`rend.lang`) — the publish
            // pins change the resolved version only, never
            // the rendition or its language line.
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

/// The showroom LIST face's language presentation (wall
/// language-follow fix point 3; user ruling 2026-12-04
/// 09:10), the local mirror of the server's
/// `resolved_entries_showroom_present`:
/// `resolved_entries_pinned` with a presentation language
/// laid over the pinned rows, so wall covers follow the
/// global content-language preference instead of standing
/// frozen on each entry's own language line. The model
/// split mirrors the deck detail face exactly — a live
/// item's rows (`published`) resolve through the published
/// model (core `lang_switch_resolve_published`: same
/// number, else nearest, else the priority-first
/// language), a not-yet-live item's rows through the
/// working-face resolver (`lang_switch_resolve`).
/// Presentation only, derived at assembly time like the
/// detail faces': the publish pins and the stored entries
/// are never rewritten, and every other caller (the pin
/// capture in `submit_index_to_local_showroom` above all)
/// keeps the unpresented assembly — its behavior is
/// unchanged. A row the presentation moved onto another
/// version carries that version as `resolved` (with its
/// rendition's form/lang and the unit name in the
/// presented language, and `substituted` cleared — the
/// presented version is no deletion stand-in); a row whose
/// block holds nothing in the target language keeps its
/// pinned version and gains `lang_fell_back: true`, and a
/// bound row that landed on the priority-first language
/// instead of the target carries the same flag — the wall
/// face marks both with the standing missing-translation
/// mark (user rulings 2026-12-04 01:09 and 09:10: wall
/// fallbacks carry the mark, unified with the detail
/// faces). The flag is sparse: absent means no fallback.
pub(crate) fn resolved_entries_pinned_present(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    pins: &[String],
    present: (&str, &str),
    published: bool,
) -> Vec<Value> {
    let mut rows = resolved_entries_pinned(store, commit, pins);
    present_pinned_rows(store, commit, &mut rows, present, published);
    rows
}

/// The presentation rewrite behind
/// `resolved_entries_pinned_present` (the local mirror of
/// the server's `present_showroom_rows`): one batch
/// resolution over the commit's entries (the resolvers
/// are batch-shaped, exactly as the detail faces call
/// them), then each outcome rewrites its row in place.
/// Entries whose pinned resolution produced no anchor
/// version, and excerpts that resolve to no page of their
/// anchor, keep their rows untouched — there is nothing
/// to present from.
fn present_pinned_rows(
    store: &Store,
    commit: &qimu_core::store::CommitRec,
    rows: &mut [Value],
    present: (&str, &str),
    published: bool,
) {
    let (target, top) = present;
    if target.is_empty() {
        return;
    }
    let mut items: Vec<qimu_core::store::LangSwitchItem> = Vec::new();
    let mut item_rows: Vec<usize> = Vec::new();
    for (pos, e) in commit.entries.iter().enumerate() {
        let Some(anchor_id) = rows
            .get(pos)
            .and_then(|r| r.get("resolved"))
            .and_then(|v| v.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Ok(anchor) = store.get_version(anchor_id) else {
            continue;
        };
        // The switch item names the entry's pages the same
        // way the detail face's switch source does: an
        // excerpt entry switches by its excerpted pages
        // (tokens resolved against the anchor), a plain
        // entry by the version's full page list.
        let pages = match &e.excerpt_slots {
            Some(tokens) if !tokens.is_empty() => {
                let ids: Vec<String> = qimu_core::store::excerpt_positions(&anchor, tokens)
                    .iter()
                    .map(|&i| anchor.pages[i].id.clone())
                    .filter(|s| !s.is_empty())
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                Some(ids)
            }
            _ => None,
        };
        items.push(qimu_core::store::LangSwitchItem {
            version_id: anchor_id.to_string(),
            pages,
            // The entry's own policy speaks (pin-by-number
            // model, user ruling 2026-12-05 13:51): a
            // follow-latest entry presents the target
            // language's own line head, never a bound
            // counterpart of its home head.
            follow_latest: matches!(
                e.policy,
                qimu_core::model::EntryPolicy::FollowLatest
            ),
        });
        item_rows.push(pos);
    }
    if items.is_empty() {
        return;
    }
    let outcome = if published {
        store.lang_switch_resolve_published(&items, target, top)
    } else {
        store.lang_switch_resolve(&items, target)
    };
    for (k, res) in outcome.entries.iter().enumerate() {
        let row = &mut rows[item_rows[k]];
        match res.state.as_str() {
            "bound" => {
                let Some(home) = &res.home else { continue };
                let Ok(v) = store.get_version(&home.version_id) else {
                    continue;
                };
                let rend = store.get_rendition(&v.rendition_id).ok();
                let unit = store.get_unit(&home.unit_id).ok();
                let lang = rend.as_ref().map(|r| r.lang.clone());
                row["unit_name"] = json!(presented_unit_name(store, &unit, lang.as_deref()));
                row["form"] = json!(rend.as_ref().map(|r| r.form.clone()));
                row["lang"] = json!(lang);
                row["resolved"] = json!(v);
                row["substituted"] = Value::Bool(false);
                // A bound row wearing a language other
                // than the target is the published
                // model's substitute pick — the
                // priority-first language stood in (the
                // detail face marks exactly this case,
                // user ruling 2026-12-04 01:09).
                let landed = res.entry.as_ref().map(|e| e.lang.as_str()).unwrap_or("");
                if !landed.is_empty() && landed != target {
                    row["lang_fell_back"] = Value::Bool(true);
                }
            }
            "missing" => {
                // Nothing in the target language anywhere:
                // the pinned version stands in, marked.
                row["lang_fell_back"] = Value::Bool(true);
            }
            _ => {}
        }
    }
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
                let pins = store.showroom_pins(&item.id).ok()?;
                let first = commit.entries.into_iter().next()?;
                store
                    .resolve_showroom_entry(&first, pins.first().map(|s| s.as_str()))
                    .ok()
                    .flatten()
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
