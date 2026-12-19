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
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("language is required".into()));
    }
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
    if resolve_version_id(&tx, source_version_id)? != source_version_id {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a consumed version".into()));
    }
    let source = get_version(&tx, source_version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if source.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName("cannot copy a version in the recycle bin".into()));
    }
    let copied = create_version(&tx, target_module_id, kind, number)?;
    let mut copies = std::collections::HashMap::<String,String>::new();
    for language in list_languages(&tx, &source.id)? {
        let (_, target_group) = ensure_language_group(&tx, &copied.id, &language.language)?;
        let refs = {
            let mut stmt = tx.prepare("SELECT page_id FROM module_page_references WHERE group_id=?1 ORDER BY position")?;
            { let rows = stmt.query_map(params![language.page_group_id], |r| r.get::<_, String>(0))?; rows.collect::<Result<Vec<_>, _>>()? }
        };
        for page_id in refs {
            let page_id = if !independent {
                page_id
            } else if let Some(copy) = copies.get(&page_id) {
                copy.clone()
            } else {
                let copy = crate::auth::new_id("page");
                tx.execute("INSERT INTO module_pages(id,content_hash,title,description,created_ms,updated_ms)
                    SELECT ?1,content_hash,title,description,created_ms,updated_ms FROM module_pages WHERE id=?2", params![copy,page_id])?;
                tx.execute("INSERT INTO module_page_contents(page_id,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms)
                    SELECT ?1,content_hash,fingerprint,text_fp,loose_fp,notes_text,updated_ms FROM module_page_contents WHERE page_id=?2", params![copy,page_id])?;
                copies.insert(page_id,copy.clone());
                copy
            };
            let position: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1,0) FROM module_page_references WHERE group_id=?1",
                params![target_group.id], |r| r.get(0)
            )?;
            // A version copy is a user gesture: the copied
            // references are born 'manual' (design V2 §5,
            // amendment note 4).
            tx.execute(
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
            let mut stmt = tx.prepare(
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
                    tx.execute(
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
    tx.commit()?;
    Ok(copied)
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
/// The in-use pin (line YC, ruling 2026-12-07 12:37) stands in
/// front of the walk: while a pin stands, the pinned version IS
/// the module's in-use version in every language, so this
/// resolution returns it unconditionally. The reported language
/// is the first candidate the pinned version carries; when it
/// carries none of the candidates, its own first language (the
/// `list_languages` order) is reported with `fell_back` set —
/// the presentation lands on the pinned version and the
/// mismatch surfaces as the standing missing-translation mark,
/// exactly as a fixed entry whose version lacks the requested
/// language presents (ruling 2026-12-06 00:18: one mark for both
/// fallback kinds). A pinned version carrying no language group
/// at all has nothing to present in any language and falls
/// through to the derived walk below.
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

/// Transfer a version to another module (line S3, user
/// ruling 2026-12-15: 版本剪切跨模块真过户，正式脱号变草
/// 稿): the version identity survives — same id, language
/// groups, page references and card name — only its home
/// module changes, and a formal version arrives as a DRAFT
/// with its number stripped (the number was the source
/// module's business label; the target formalizes it afresh
/// when the user says so). Guards, all refusing whole before
/// anything moves:
/// - a consumed tombstone or a version in the recycle bin
///   never transfers;
/// - the source module keeps at least one active formal
///   version: transferring its LAST formal away is refused
///   (任一模块至少保留一个正式版) — a draft may always leave;
/// - the target module must exist and not sit in the bin.
/// Transferring into the version's own module is not a
/// transfer: a formal version refuses whole (handover
/// §4.5, user ruling 2026-12-20 -- a same-list reseat is a
/// move and renumbers through `reorder_versions` with a
/// tier increment; it neither demotes silently nor keeps
/// its number as a placement shuffle), while a draft
/// lands home unchanged and the paste reseat reorders it
/// (draft moves carry no number side effect). Both modules'
/// in-use pins are refreshed in the same transaction (the
/// source pin may have named the departing version; a
/// demoted version can no longer stand pinned anywhere).
/// Follow-latest continues on the source module. Exact references
/// need an explicit replacement before the version can be moved.
pub fn transfer_version(
    conn: &mut Connection,
    version_id: &str,
    target_module_id: &str,
) -> rusqlite::Result<ModuleVersion> {
    let tx = conn.transaction()?;
    if resolve_version_id(&tx, version_id)? != version_id {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot transfer a consumed version".into(),
        ));
    }
    let version = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if version.trashed_ms.is_some() {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot transfer a version in the recycle bin".into(),
        ));
    }
    get_module(&tx, target_module_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    if is_module_trashed(&tx, target_module_id)? {
        return Err(rusqlite::Error::InvalidParameterName(
            "cannot transfer a version into a module in the recycle bin".into(),
        ));
    }
    if version.module_id == target_module_id {
        if version.kind == VersionKind::Formal {
            return Err(rusqlite::Error::InvalidParameterName(
                "同模块移动正式版须选改号档位（小修改/大修改/新版本），不能原样放置".into(),
            ));
        }
        return Ok(version);
    }
    if version.kind == VersionKind::Formal {
        let remaining = active_formal_versions(&tx, &version.module_id)?
            .iter()
            .filter(|v| v.id != version_id)
            .count();
        if remaining == 0 {
            return Err(rusqlite::Error::InvalidParameterName(
                "原模块至少保留一个正式版，不能移走最后一个正式版".into(),
            ));
        }
    }
    super::paste_module::guard_exact_departure(&tx, version_id)?;
    let position: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM module_versions WHERE module_id=?1",
        params![target_module_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE module_versions SET module_id=?2,kind='draft',number=NULL,position=?3 WHERE id=?1",
        params![version_id, target_module_id, position],
    )?;
    refresh_in_use_pin_tx(&tx, &version.module_id)?;
    refresh_in_use_pin_tx(&tx, target_module_id)?;
    let remaining = match latest_active_formal_version(&tx, &version.module_id)? {
        Some(version) => Some(version),
        None => list_versions(&tx, &version.module_id)?.into_iter().last(),
    };
    if let Some(anchor) = remaining {
        reanchor_index_branch_heads(&tx, &anchor.id, &version.module_id, &[version.id.clone()])?;
    } else {
        let used: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_index_entries e
             JOIN module_index_branches b ON b.head_commit_id=e.commit_id WHERE e.version_id=?1)",
            [version_id], |r| r.get(0),
        )?;
        if used {
            return Err(rusqlite::Error::InvalidParameterName(
                "原模块仍有索引引用，且没有剩余版本可跟随".into(),
            ));
        }
    }
    let moved = get_version(&tx, version_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(moved)
}
