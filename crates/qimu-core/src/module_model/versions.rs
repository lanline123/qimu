//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

/// Create an independent draft or formal module version.
pub fn create_version(
    conn: &Connection,
    module_id: &str,
    kind: VersionKind,
    number: Option<&str>,
) -> rusqlite::Result<ModuleVersion> {
    if kind != VersionKind::Draft || number.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("module versions must be created as drafts; formal numbers are system-generated".into()));
    }
    let id = crate::auth::new_id("mv");
    let created_ms = crate::auth::now_ms();
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        params![module_id], |r| r.get(0)
    )?;
    conn.execute(
        "INSERT INTO module_versions(id,module_id,kind,number,created_ms,position) VALUES(?1,?2,'draft',NULL,?3,?4)",
        params![id, module_id, created_ms, position]
    )?;
    Ok(ModuleVersion { id, module_id: module_id.to_string(), kind: VersionKind::Draft, number: None, name: String::new(), created_ms, position, trashed_ms: None })
}

/// List the independent language contents owned by a module version.
/// Canonical language code (D12): display names through the
/// shared table, case/underscore folded, and the common
/// region spellings of a base language collapsed onto it
/// (zh-cn/zh-hans -> zh, en-us/en-gb -> en) so one language
/// never compares as two. Returns None for a malformed code.
pub(crate) fn normalize_language_code(raw: &str) -> Option<String> {
    let folded = crate::store::lang_code_of(raw.trim())
        .trim().to_ascii_lowercase().replace('_', "-");
    let code = match folded.as_str() {
        "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-hans-sg" => "zh",
        "en-us" | "en-gb" => "en",
        other => other,
    };
    let mut parts = code.split('-');
    let primary = parts.next()?;
    if !(2..=3).contains(&primary.len())
        || !primary.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    if parts.any(|part| !(2..=8).contains(&part.len())
        || !part.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return None;
    }
    Some(code.to_string())
}

pub fn list_languages(conn: &Connection, version_id: &str) -> rusqlite::Result<Vec<LanguageContent>> {
    let mut stmt = conn.prepare(
        "SELECT l.id,l.version_id,l.language,g.id
         FROM module_language_contents l
         JOIN module_page_groups g ON g.language_content_id=l.id
         WHERE l.version_id=?1 ORDER BY l.language"
    )?;
    let rows = stmt.query_map(params![version_id], |r| Ok(LanguageContent {
        id: r.get(0)?,
        version_id: r.get(1)?,
        language: r.get(2)?,
        page_group_id: r.get(3)?,
    }))?;
    rows.collect()
}

/// Every language that exists as canonical content: the distinct
/// languages of all module language contents (one per version and
/// language — the page groups' languages), normalized with the
/// base table's own rule (`lang_code_of`, the normalization
/// `stored_base_lang_order` applies) so the two sets compare like
/// with like, deduplicated and sorted for a deterministic
/// listing. This is the content-side language universe the
/// settings base-language card ranks alongside the configured
/// list: a language born inside a canonical import lives here
/// even when it was never registered in the `languages` setting.
/// A connection whose canonical schema was never installed
/// reads as empty, not an error.
pub fn list_content_languages(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let installed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='module_language_contents')",
        [],
        |r| r.get::<_, i64>(0),
    )? != 0;
    if !installed {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT DISTINCT language FROM module_language_contents")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out: Vec<String> = Vec::new();
    for raw in rows {
        let code = crate::store::lang_code_of(&raw?);
        if !code.is_empty() && !out.contains(&code) {
            out.push(code);
        }
    }
    out.sort();
    Ok(out)
}

/// Resolve the language to display without changing the requested language
/// or the version. The requested language wins when present; otherwise the
/// caller-supplied global base-language order is applied.
pub fn resolve_language(
    conn: &Connection,
    version_id: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<LanguageContent>> {
    let available = list_languages(conn, version_id)?;
    let requested = requested_language.trim().to_ascii_lowercase();
    if let Some(found) = available.iter().find(|item| item.language == requested) {
        return Ok(Some(found.clone()));
    }
    for base in base_languages {
        let code = base.trim().to_ascii_lowercase();
        if code.is_empty() || code == requested {
            continue;
        }
        if let Some(found) = available.iter().find(|item| item.language == code) {
            return Ok(Some(found.clone()));
        }
    }
    Ok(None)
}


/// Ensure the one and only language content/page group for this version.
pub fn ensure_language_group(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<(LanguageContent, PageGroup)> {
    let language = normalize_language_code(language)
        .ok_or_else(|| rusqlite::Error::InvalidParameterName("language is required".into()))?;
    if resolve_version_id(conn, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName("cannot edit a consumed version".into()));
    }
    let proposed_language_id = crate::auth::new_id("lc");
    conn.execute(
        "INSERT INTO module_language_contents(id,version_id,language) VALUES(?1,?2,?3)
         ON CONFLICT(version_id,language) DO NOTHING",
        params![proposed_language_id, version_id, language],
    )?;
    let language_id: String = conn.query_row(
        "SELECT id FROM module_language_contents WHERE version_id=?1 AND language=?2",
        params![version_id, language],
        |r| r.get(0),
    )?;
    let proposed_group_id = crate::auth::new_id("pg");
    conn.execute(
        "INSERT INTO module_page_groups(id,language_content_id) VALUES(?1,?2)
         ON CONFLICT(language_content_id) DO NOTHING",
        params![proposed_group_id, language_id],
    )?;
    let group_id: String = conn.query_row(
        "SELECT id FROM module_page_groups WHERE language_content_id=?1",
        params![language_id],
        |r| r.get(0),
    )?;
    Ok((
        LanguageContent {id: language_id.clone(), version_id: version_id.to_string(), language, page_group_id: group_id.clone()},
        PageGroup {id: group_id, language_content_id: language_id}
    ))
}


/// Copy a version into another module while preserving page-entity identity.
/// Only language groups and page references are copied; page entities are shared.
pub fn copy_version(
    conn: &mut Connection,
    source_version_id: &str,
    target_module_id: &str,
    kind: VersionKind,
    number: Option<&str>,
) -> rusqlite::Result<ModuleVersion> {
    copy_version_mode(conn, source_version_id, target_module_id, kind, number, false)
}

pub(super) fn copy_version_mode(
    conn: &mut Connection, source_version_id: &str, target_module_id: &str,
    kind: VersionKind, number: Option<&str>, independent: bool,
) -> rusqlite::Result<ModuleVersion> {
    if kind != VersionKind::Draft || number.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("copying a module version creates a draft; formalize it separately".into()));
    }
    let tx = conn.transaction()?;
    let copied = copy_version_in_tx(&tx, source_version_id, target_module_id, independent)?;
    tx.commit()?;
    Ok(copied)
}

/// The copy itself, inside the caller's transaction:
/// a fresh DRAFT in the target module whose language
/// groups reference the source's page entities (shared,
/// or duplicated entity-by-entity when `independent`).
/// Split out of `copy_version_mode` so the republish
/// door (`republish_version`) can copy and formalize
/// under an exact number in ONE transaction -- the
/// copied version is never observable as a draft, and
/// a refused number rolls the copy back with it. The
/// draft-only guard stays in `copy_version_mode`: this
/// kernel always creates a draft, and formalizing it
/// is the caller's explicit next step, never a flag
/// smuggled through the copy.
pub(super) fn copy_version_in_tx(
    conn: &Connection, source_version_id: &str, target_module_id: &str,
    independent: bool,
) -> rusqlite::Result<ModuleVersion> {
    if resolve_version_id(conn, source_version_id)? != source_version_id {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a consumed version".into()));
    }
    let source = get_version(conn, source_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if source.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a version in the recycle bin".into()));
    }
    let copied = create_version(conn, target_module_id, VersionKind::Draft, None)?;
    let mut copies = std::collections::HashMap::<String,String>::new();
    for language in list_languages(conn, &source.id)? {
        let (_, target_group) = ensure_language_group(conn, &copied.id, &language.language)?;
        let refs = {
            let mut stmt = conn.prepare("SELECT page_id FROM module_page_references WHERE group_id=?1 ORDER BY position")?;
            { let rows = stmt.query_map(params![language.page_group_id], |r| r.get::<_, String>(0))?; rows.collect::<Result<Vec<_>, _>>()? }
        };
        for page_id in refs {
            let page_id = if !independent {
                page_id
            } else if let Some(copy) = copies.get(&page_id) {
                copy.clone()
            } else {
                let copy = crate::auth::new_id("page");
                conn.execute("INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
                    SELECT ?1,content_hash,title,description,created_ms,updated_ms FROM module_pages WHERE id=?2", params![copy,page_id])?;
                conn.execute("INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                    SELECT ?1,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms FROM module_page_contents WHERE page_id=?2", params![copy,page_id])?;
                copies.insert(page_id,copy.clone());
                copy
            };
            let position: i64 = conn.query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
                params![target_group.id], |r| r.get(0)
            )?;
            // A version copy is a user gesture: the copied
            // references are born 'manual' (design V2 §5,
            // amendment note 4).
            conn.execute(
                "INSERT INTO module_page_references(id,group_id,page_id,position,created_ms,provenance)
                 VALUES(?1,?2,?3,?4,?5,'manual')",
                params![crate::auth::new_id("pref"), target_group.id, page_id, position, crate::auth::now_ms()]
            )?;
        }
    }
    if independent {
        // Translation associations whose BOTH ends were copied
        // travel with the draft, remapped onto the copied
        // entities: the draft is independent of the source
        // version, but its own language groups keep the
        // declared associations between them (a shared copy
        // keeps them through the shared entities). Links to
        // pages outside this version do not travel -- they
        // name the source entities, not the copies.
        let links = {
            let mut stmt = conn.prepare(
                "SELECT source_page_id,target_page_id,source_stamp,created_ms,reviewed_ms
                 FROM module_page_translation_links",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (source_page, target_page, stamp, created_ms, reviewed_ms) in links {
            if let (Some(new_source), Some(new_target)) =
                (copies.get(&source_page), copies.get(&target_page))
            {
                if new_source != new_target {
                    conn.execute(
                        "INSERT OR IGNORE INTO module_page_translation_links
                             (id,source_page_id,target_page_id,source_stamp,created_ms,reviewed_ms)
                         VALUES(?1,?2,?3,?4,?5,?6)",
                        params![
                            crate::auth::new_id("tlink"),
                            new_source,
                            new_target,
                            stamp,
                            created_ms,
                            reviewed_ms
                        ],
                    )?;
                }
            }
        }
    }
    Ok(copied)
}

/// Republish an active formal version under a new formal
/// number (ruling 2026-12-21: 旧版重新发布为新版本 --
/// re-importing the old deck reuses the old version and
/// mints nothing, so making old content the newest again
/// is this explicit door, never an import side effect).
/// The new version stands in the SAME module, shares the
/// source's page entities and language-group structure
/// (the copy kernel above, `independent=false`), and the
/// source version stays exactly as it was; follow-latest
/// entries move only if the chosen number actually
/// becomes the module's effective latest (the standing
/// auto-update ledger inside `formalize_version_with_number`
/// judges that, as for every exact-number landing).
///
/// This is deliberately its own path, not a relaxation of
/// `copy_version_mode`'s draft-only guard: that guard is
/// what keeps every ordinary copy from minting a formal
/// number as a side effect. Here the copy kernel creates
/// a draft and `formalize_version_with_number` formalizes
/// it under the caller's exact number inside the same
/// transaction, so the version is never observable as a
/// draft and a refused number (malformed, or already
/// carried by an active formal version of the module --
/// consumed/trashed numbers are free again, the standing
/// uniqueness caliber) rolls the copy back whole. The
/// number format caliber is that function's: full SemVer,
/// with the two-component form padded ("1.0" -> 1.0.0).
/// A number below the current latest is allowed: it
/// republishes without becoming latest, and nothing
/// following latest moves.
///
/// Only an ACTIVE formal version may be republished: a
/// draft, a version in the recycle bin, a consumed
/// version, and a version whose module is in the bin are
/// all refused. Pending page revisions are NOT published
/// by this door -- republishing presents the formal
/// content as it stands, and unpublished edits stay
/// pending for their own publish act. The new version is
/// born unnamed, like every copy; the source's card name
/// is its own label and does not travel.
pub fn republish_version(
    conn: &mut Connection,
    source_version_id: &str,
    number: &str,
) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    if resolve_version_id(&tx, source_version_id)? != source_version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "a consumed version cannot be republished".into(),
        ));
    }
    let source = get_version(&tx, source_version_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if source.kind != VersionKind::Formal {
        return Err(rusqlite::Error::InvalidParameterName(
            "only a formal version can be republished; a draft formalizes instead".into(),
        ));
    }
    if source.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "a version in the recycle bin cannot be republished; restore it first".into(),
        ));
    }
    let module_trashed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_trash WHERE module_id=?1)",
        params![source.module_id],
        |r| r.get(0),
    )?;
    if module_trashed {
        return Err(rusqlite::Error::InvalidParameterName(
            "a version of a module in the recycle bin cannot be republished".into(),
        ));
    }
    let copied = copy_version_in_tx(&tx, source_version_id, &source.module_id, false)?;
    let republished = formalize_version_with_number(&tx, &copied.id, number)?;
    tx.commit()?;
    Ok(republished)
}

/// Load a module version and reject malformed legacy-style combinations.
pub fn get_version(conn: &Connection, id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    conn.query_row(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.id=?1",
        params![id],
        |r| {
            let kind: String = r.get(2)?;
            Ok(ModuleVersion {
                id: r.get(0)?,
                module_id: r.get(1)?,
                kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
                number: r.get(3)?,
                created_ms: r.get(4)?,
                position: r.get(5)?,
                trashed_ms: r.get(6)?,
                name: r.get(7)?,
            })
        },
    ).optional()
}

/// Rename a version: write its card name (schema 20, user
/// ruling 2026-12-11). The name is a display label only —
/// the id stays the identity and the number stays the
/// business label; formalizing, moving, merging and the
/// recycle bin never touch it. An empty name is refused
/// (the assembly rename's caliber): unnamed is the state a
/// version is born in, not a rename target.
pub fn rename_version(
    conn: &Connection,
    version_id: &str,
    name: &str,
) -> rusqlite::Result<ModuleVersion> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "version name is required".into(),
        ));
    }
    let changed = conn.execute(
        "UPDATE module_versions SET name=?2 WHERE id=?1",
        params![version_id, name],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "version not found: {version_id}"
        )));
    }
    get_version(conn, version_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("version not found: {version_id}"))
    })
}

/// Whether a version currently sits in the recycle bin. Trashed versions
/// keep their content but are not active stock (rulings 2026-12-05
/// 23:46-23:48).
pub fn is_version_trashed(conn: &Connection, version_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_version_trash WHERE version_id=?1)",
        params![version_id],
        |r| r.get(0),
    )
}

/// Count a module's active formal versions: formal kind, not consumed by
/// a merge, and not in the recycle bin.
pub(crate) fn active_formal_count(conn: &Connection, module_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM module_versions
         WHERE module_id=?1 AND kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)",
        params![module_id],
        |r| r.get(0),
    )
}

pub(crate) fn active_formal_ids(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM module_versions
         WHERE module_id=?1 AND kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=module_versions.id)
           AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=module_versions.id)"
    )?;
    let rows = stmt.query_map(params![module_id], |r| r.get::<_, String>(0))?;
    rows.collect()
}


/// Resolve a consumed historical version identity to its surviving version.
/// Consumption rows are tombstones, not independently manageable versions:
/// they keep immutable historical index commits resolvable without retaining
/// the consumed object as an active module version.
pub fn resolve_version_id(conn: &Connection, version_id: &str) -> rusqlite::Result<String> {
    let mut current = version_id.to_string();
    for _ in 0..64 {
        let next: Option<String> = conn.query_row(
            "SELECT survivor_version_id FROM module_version_consumptions WHERE version_id=?1",
            params![current],
            |r| r.get(0),
        ).optional()?;
        match next {
            Some(id) if id != current => current = id,
            Some(_) => return Err(rusqlite::Error::InvalidParameterName("version consumption cycle detected".into())),
            None => return Ok(current),
        }
    }
    Err(rusqlite::Error::InvalidParameterName("version consumption chain is too deep".into()))
}

/// Load the active version reached by a possibly historical version identity.
/// A chain that ends on a trashed version lands on the module's latest
/// active formal version instead: trashed versions count as gone for
/// resolution (rulings 2026-12-05 23:43/23:47).
pub fn get_resolved_version(conn: &Connection, version_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    let resolved = resolve_version_id(conn, version_id)?;
    match get_version(conn, &resolved)? {
        Some(version) if version.trashed_ms.is_none() => Ok(Some(version)),
        Some(version) => latest_active_formal_version(conn, &version.module_id),
        None => Ok(None),
    }
}

/// All active formal versions of a module: formal, not consumed
/// (tombstoned), and not in the recycle bin (rulings 2026-12-05
/// 23:26/23:47).
pub(crate) fn active_formal_versions(conn: &Connection, module_id: &str) -> rusqlite::Result<Vec<ModuleVersion>> {
    let mut stmt = conn.prepare(
        "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position,t.trashed_ms,v.name
         FROM module_versions v
         LEFT JOIN module_version_trash t ON t.version_id=v.id
         WHERE v.module_id=?1 AND v.kind='formal'
           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c WHERE c.version_id=v.id)
           AND t.version_id IS NULL"
    )?;
    let rows = stmt.query_map(params![module_id], |r| {
        let kind: String = r.get(2)?;
        Ok(ModuleVersion {
            id: r.get(0)?,
            module_id: r.get(1)?,
            kind: if kind == "draft" { VersionKind::Draft } else { VersionKind::Formal },
            number: r.get(3)?,
            created_ms: r.get(4)?,
            position: r.get(5)?,
            trashed_ms: r.get(6)?,
            name: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// The greatest-numbered version in a set under the lenient parse:
/// versions whose stored number cannot be parsed are skipped rather
/// than failing the lookup, and ties break by creation time, then
/// id, so the answer is deterministic (ruling 2026-12-05 23:26).
pub(crate) fn greatest_numbered_version(versions: &[ModuleVersion]) -> Option<ModuleVersion> {
    let mut best: Option<(SemVer, &ModuleVersion)> = None;
    for version in versions {
        let Some(parsed) = version.number.as_deref().and_then(SemVer::parse_lenient) else { continue };
        let replace = match &best {
            None => true,
            Some((best_number, best_version)) => {
                parsed > *best_number
                    || (parsed == *best_number
                        && (version.created_ms, version.id.as_str())
                            > (best_version.created_ms, best_version.id.as_str()))
            }
        };
        if replace { best = Some((parsed, version)); }
    }
    best.map(|(_, version)| version.clone())
}

/// Whether one version carries a page group in one language —
/// the carrier test the per-language resolution walks with.
fn version_carries_language(
    conn: &Connection,
    version_id: &str,
    language: &str,
) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM module_language_contents l
         JOIN module_page_groups g ON g.language_content_id=l.id
         WHERE l.version_id=?1 AND l.language=?2)",
        params![version_id, language],
        |r| r.get(0),
    )
}

/// The module's pinned in-use version, resolved against the
/// module's active formal set (line YC): the pin stands only
/// while the version it names is in that set — formal,
/// unconsumed, untrashed, and this module's own (the set is
/// queried per module, so membership proves all four). Every
/// mutation that can break the pin refreshes it in its own
/// transaction (`refresh_in_use_pin_tx`), so a stale pin
/// should never be observed; if one somehow is, it reads as
/// no pin here rather than failing the resolution — this
/// function is the single road every in-use read travels,
/// and it never fails on a pin.
fn pinned_in_use_version(
    conn: &Connection,
    module_id: &str,
    formals: &[ModuleVersion],
) -> rusqlite::Result<Option<ModuleVersion>> {
    let pinned: Option<String> = conn
        .query_row(
            "SELECT pinned_in_use_version_id FROM modules WHERE id=?1",
            params![module_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(pinned) = pinned else {
        return Ok(None);
    };
    Ok(formals.iter().find(|v| v.id == pinned).cloned())
}

/// The module's in-use version, language aside — THE single
/// resolution point every language-free "current version"
/// read travels (line YC, user ruling 2026-12-07 12:37,
/// the dual mode): the pinned version while a pin stands
/// (`set_module_in_use_pin`), otherwise the derived
/// 保持最新 — the active formal version with the greatest
/// version number (§15.6). Index follow-latest entries no
/// longer use this global form — they resolve per language
/// (`latest_active_formal_version_for_language`, ruling
/// 2026-12-06 00:09), whose pin interaction is defined
/// there. This form serves the language-free callers:
/// trash-time re-anchoring of live index heads (K line),
/// the resolved-read fallbacks, the wall seat. Number
/// *generation* never reads here (`next_module_number`
/// computes from the active formal set directly), so a
/// pin can never skew a fresh number.
pub fn latest_active_formal_version(conn: &Connection, module_id: &str) -> rusqlite::Result<Option<ModuleVersion>> {
    let versions = active_formal_versions(conn, module_id)?;
    if let Some(pinned) = pinned_in_use_version(conn, module_id, &versions)? {
        return Ok(Some(pinned));
    }
    Ok(greatest_numbered_version(&versions))
}

/// The outcome of resolving follow-latest for one display language:
/// the winning version, the language it was actually resolved in,
/// and whether that language is a fallback rather than the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageLatestResolution {
    pub version: ModuleVersion,
    pub language: String,
    pub fell_back: bool,
}

/// Follow-latest resolved per language (ruling 2026-12-06 00:09,
/// superseding the §15.6 "globally greatest number first" reading
/// for index entries): among the module's active formal versions
/// that carry a page group in the requested language, the greatest
/// version number wins — the greatest-number rule applies *inside*
/// each language. Only when no active formal version carries the
/// requested language is the base-language order walked, one
/// language at a time, repeating the same rule; the first language
/// with any candidate wins and is reported with `fell_back` set.
/// Drafts never participate (they carry no number), and neither do
/// consumed or trashed versions. Different languages may land on
/// different versions of the same module.
///
/// The module's in-use version stands in front of this walk
/// (user ruling 2026-12-25: 设了旧版为在用后，#20.1.1
/// 「保持最新」用的就是这个在用版 — follow-latest follows
/// the in-use version, which outranks the globally newest;
/// the #30 module card and the #20.1.1 follow-latest entry
/// share this one resolution). While an in-use version
/// stands (#31 使用 seat), it IS the presented version in
/// every language: the reported language is the first
/// candidate it carries; when it carries none of the
/// candidates, its own first language (the `list_languages`
/// order) is reported with `fell_back` set — the mismatch
/// surfaces as the standing missing-translation mark. An
/// in-use version carrying no language group at all has
/// nothing to present and falls through to the derived
/// walk. With no in-use version set, the walk below
/// presents the newest formal per language. The entry
/// toggle stays two-way (2026-12-24): clicking 保持最新
/// follows this resolution, clicking again locks onto the
/// version it presents.
pub fn latest_active_formal_version_for_language(
    conn: &Connection,
    module_id: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Option<LanguageLatestResolution>> {
    let requested = requested_language.trim().to_ascii_lowercase();
    let mut candidates: Vec<String> = Vec::new();
    if !requested.is_empty() {
        candidates.push(requested.clone());
    }
    for base in base_languages {
        let code = base.trim().to_ascii_lowercase();
        if !code.is_empty() && !candidates.contains(&code) {
            candidates.push(code);
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let versions = active_formal_versions(conn, module_id)?;
    if versions.is_empty() {
        return Ok(None);
    }
    if let Some(pinned) = pinned_in_use_version(conn, module_id, &versions)? {
        for candidate in &candidates {
            if version_carries_language(conn, &pinned.id, candidate)? {
                return Ok(Some(LanguageLatestResolution {
                    version: pinned,
                    language: candidate.clone(),
                    fell_back: *candidate != requested,
                }));
            }
        }
        let own = list_languages(conn, &pinned.id)?;
        if let Some(first) = own.first() {
            return Ok(Some(LanguageLatestResolution {
                version: pinned,
                language: first.language.clone(),
                fell_back: true,
            }));
        }
    }
    for candidate in &candidates {
        let mut carriers: Vec<ModuleVersion> = Vec::new();
        for version in &versions {
            if version_carries_language(conn, &version.id, candidate)? {
                carriers.push(version.clone());
            }
        }
        if let Some(version) = greatest_numbered_version(&carriers) {
            return Ok(Some(LanguageLatestResolution {
                version,
                language: candidate.clone(),
                fell_back: *candidate != requested,
            }));
        }
    }
    Ok(None)
}

/// Interpret an index entry's stored policy. Only an explicit latest policy
/// ({"mode":"latest"}) follows the module's latest formal version; every
/// other shape ({"mode":"locked"}, a missing mode, malformed JSON) is a
/// fixed reference resolved by stable version ID (handover §8.1/§8.2).
/// The version slot an index entry occupies for its module
/// (rulings 2026-12-06 02:15/02:19): the follow-latest policy
/// takes the module's single latest slot; a fixed entry takes
/// the slot of the version it pins, keyed by the stable version
/// ID — never the display number string.
pub(crate) fn entry_slot_key(is_latest: bool, version_id: &str) -> String {
    if is_latest { "latest".to_string() } else { format!("fixed:{version_id}") }
}

pub fn entry_policy_is_latest(policy_json: &str) -> bool {
    if policy_json.trim() == "latest" { return true; }
    serde_json::from_str::<serde_json::Value>(policy_json)
        .ok()
        .and_then(|value| {
            value.get("mode")
                .and_then(|mode| mode.as_str())
                .map(|mode| mode.trim().eq_ignore_ascii_case("latest"))
        })
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
pub struct VersionTransferBatch {
    pub source_module_id: String,
    pub version_ids: Vec<String>,
    pub card: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    #[serde(default)]
    pub at_gap: bool,
}

pub fn transfer_version(
    conn: &mut Connection,
    version_id: &str,
    target: &str,
) -> rusqlite::Result<ModuleVersion> {
    let version = get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.module_id == target {
        if version.kind == VersionKind::Formal || version.trashed_ms.is_some()
            || resolve_version_id(conn, version_id)? != version_id || is_module_trashed(conn, target)?
        {
            return Err(rusqlite::Error::InvalidParameterName("同模块正式版移动请使用改号排序".into()));
        }
        return Ok(version);
    }
    let request = VersionTransferBatch {
        source_module_id: version.module_id, version_ids: vec![version_id.into()],
        card: None, before: None, after: None, at_gap: false,
    };
    transfer_versions(conn, target, &request)?;
    get_version(conn, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Resolve the insertion point against the original target. Ownership, references,
/// numbering and the final block order commit together.
pub fn transfer_versions(
    conn: &mut Connection,
    target: &str,
    request: &VersionTransferBatch,
) -> rusqlite::Result<bool> {
    let invalid = |message: &str| rusqlite::Error::InvalidParameterName(message.into());
    let source = request.source_module_id.as_str();
    let ids = &request.version_ids;
    if source == target || ids.is_empty() {
        return Err(invalid("请选择其他模块中的版本"));
    }
    let tx = conn.transaction()?;
    for module in [source, target] {
        get_module(&tx, module)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if is_module_trashed(&tx, module)? {
            return Err(invalid("不能移动回收站模块中的版本"));
        }
    }
    super::paste_module::guard_cached_target(&tx, target)?;
    let original = list_versions(&tx, source)?;
    let selected: std::collections::HashSet<_> = ids.iter().map(String::as_str).collect();
    let remaining: Vec<_> = original.iter().filter(|v| !selected.contains(v.id.as_str())).collect();
    if original.len() - remaining.len() != ids.len() {
        return Err(invalid("剪贴板已失效，版本已移动、合并或删除，请重新剪切"));
    }
    let mut order: Vec<_> = list_versions(&tx, target)?.into_iter().map(|v| v.id).collect();
    let locate = |id: &String| order.iter().position(|v| v == id)
        .ok_or_else(|| invalid("目标版本已变化，请重新选择落点"));
    let at = if let Some(card) = &request.card {
        locate(card)? + 1
    } else if request.at_gap {
        let at = request.after.as_ref().map(locate).transpose()?.unwrap_or(order.len());
        if order.get(at.wrapping_sub(1)) != request.before.as_ref() {
            return Err(invalid("插入位置已变化，请重新选择"));
        }
        at
    } else {
        order.len()
    };
    let merge = remaining.is_empty() || (original.iter().any(|v| v.kind == VersionKind::Formal)
        && !remaining.iter().any(|v| v.kind == VersionKind::Formal));
    if merge {
        super::paste_module::guard_cached_source(&tx, source)?;
        super::merge::dissolve_module_into_tx(&tx, source, target)?;
        // Whole-module absorption has already placed all cards by revision time.
    } else {
        for id in ids {
            super::paste_module::guard_exact_departure(&tx, id)?;
        }
        for id in ids {
            tx.execute("UPDATE module_versions SET module_id=?2,kind='draft',number=NULL WHERE id=?1 AND module_id=?3",
                params![id, target, source])?;
        }
        refresh_in_use_pin_tx(&tx, source)?;
        let anchor = latest_active_formal_version(&tx, source)?
            .map(|v| v.id).unwrap_or_else(|| remaining[0].id.clone());
        reanchor_index_branch_heads(&tx, &anchor, source, ids)?;
        super::paste_module::refresh_latest_pins(&tx, source)?;
        order.splice(at..at, ids.iter().cloned());
        for (position, id) in order.iter().enumerate() {
            tx.execute("UPDATE module_versions SET position=?2 WHERE id=?1 AND module_id=?3",
                params![id, position as i64, target])?;
        }
    }
    refresh_in_use_pin_tx(&tx, target)?;
    tx.commit()?;
    Ok(merge)
}
