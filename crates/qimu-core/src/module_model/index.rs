//! Split from `module_model.rs` (converge batch 5, pure move).

use super::*;

pub fn create_index(conn: &mut Connection, name: &str) -> rusqlite::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name is required".into()));
    }
    let tx = conn.transaction()?;
    let id = crate::auth::new_id("idx");
    let now = crate::auth::now_ms();
    tx.execute("INSERT INTO module_indexes(id,name,created_ms) VALUES(?1,?2,?3)", params![id, name, now])?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![id, now],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Create a group-scoped index for the canonical module index model.
pub fn create_index_in_group(
    conn: &mut Connection,
    name: &str,
    group_id: &str,
    folder_id: &str,
) -> rusqlite::Result<ModuleIndex> {
    let name = name.trim();
    let group_id = group_id.trim();
    if name.is_empty() || group_id.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName("index name and group are required".into()));
    }
    let tx = conn.transaction()?;
    let index = ModuleIndex {
        id: crate::auth::new_id("idx"),
        name: name.to_string(),
        group_id: group_id.to_string(),
        folder_id: folder_id.trim().to_string(),
        note: String::new(),
        created_ms: crate::auth::now_ms(),
        seat: 0,
    };
    tx.execute(
        "INSERT INTO module_indexes(id,name,group_id,folder_id,created_ms) VALUES(?1,?2,?3,?4,?5)",
        params![index.id, index.name, index.group_id, index.folder_id, index.created_ms],
    )?;
    tx.execute(
        "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,'main',NULL,?2)",
        params![index.id, index.created_ms],
    )?;
    tx.commit()?;
    Ok(index)
}

/// Load an index by its stable identity. An index in the
/// recycle bin (user ruling 2026-12-21) reads as gone
/// here — every active face resolves through this door —
/// and is read back through `list_trashed_indexes`
/// instead.
pub fn get_index(conn: &Connection, index_id: &str) -> rusqlite::Result<Option<ModuleIndex>> {
    conn.query_row(
        "SELECT id,name,group_id,folder_id,note,created_ms,seat FROM module_indexes
         WHERE id=?1
           AND NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=module_indexes.id)",
        params![index_id],
        |r| {
            Ok(ModuleIndex {
                id: r.get(0)?,
                name: r.get(1)?,
                group_id: r.get(2)?,
                folder_id: r.get(3)?,
                note: r.get(4)?,
                created_ms: r.get(5)?,
                seat: r.get(6)?,
            })
        },
    )
    .optional()
}

/// List indexes, newest first. Indexes sitting in the
/// recycle bin are not listed: every wall, the canonical
/// search's index arm and the reference walks read
/// through active stock only, and a binned index counts
/// as gone for all of them.
pub fn list_indexes(conn: &Connection) -> rusqlite::Result<Vec<ModuleIndex>> {
    let mut stmt = conn.prepare(
        "SELECT id,name,group_id,folder_id,note,created_ms,seat FROM module_indexes
         WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=module_indexes.id)
         ORDER BY created_ms DESC,id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ModuleIndex {
            id: r.get(0)?,
            name: r.get(1)?,
            group_id: r.get(2)?,
            folder_id: r.get(3)?,
            note: r.get(4)?,
            created_ms: r.get(5)?,
            seat: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// One row of the canonical export ledger (line YQ, schema
/// 18): a canonical export of an index that actually
/// produced a file, recorded by the export seat after the
/// write. The index detail header's 导出记录 tab reads this
/// table and nothing else — there is no legacy export
/// ledger to consult.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexExport {
    pub id: String,
    pub index_id: String,
    /// "pptx" / "pdf".
    pub kind: String,
    pub file_name: String,
    pub byte_count: i64,
    pub created_ms: i64,
}

/// Append one export to the index's ledger. The caller is
/// the canonical export seat, which calls only after the
/// file has been written (PPTX) or the render job accepted
/// (PDF) — a cancelled save dialog leaves no row.
pub fn record_index_export(
    conn: &Connection,
    index_id: &str,
    kind: &str,
    file_name: &str,
    byte_count: i64,
) -> rusqlite::Result<ModuleIndexExport> {
    ensure_index_active(conn, index_id)?;
    let row = ModuleIndexExport {
        id: crate::auth::new_id("exp"),
        index_id: index_id.to_string(),
        kind: kind.to_string(),
        file_name: file_name.to_string(),
        byte_count,
        created_ms: crate::auth::now_ms(),
    };
    conn.execute(
        "INSERT INTO module_index_exports(id,index_id,kind,file_name,byte_count,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            row.id,
            row.index_id,
            row.kind,
            row.file_name,
            row.byte_count,
            row.created_ms
        ],
    )?;
    Ok(row)
}

/// The index's export ledger, newest first.
pub fn list_index_exports(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Vec<ModuleIndexExport>> {
    let mut stmt = conn.prepare(
        "SELECT id,index_id,kind,file_name,byte_count,created_ms
         FROM module_index_exports WHERE index_id=?1
         ORDER BY created_ms DESC,id DESC",
    )?;
    let rows = stmt.query_map(params![index_id], |r| {
        Ok(ModuleIndexExport {
            id: r.get(0)?,
            index_id: r.get(1)?,
            kind: r.get(2)?,
            file_name: r.get(3)?,
            byte_count: r.get(4)?,
            created_ms: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// One lightweight assembly (line ZC, schema 19): an
/// ordered handful of page-entity references saved under a
/// name — the 手工拼装 the retired library wall carried,
/// rebuilt on the canonical model. An assembly is NOT an
/// index: it holds no version slots, takes no part in
/// commits or branches, and is never submitted or landed.
/// Its whole life is build → view → reorder → export, and
/// its rows are pure references (§2.2): the same entity may
/// stand twice, and deleting the assembly deletes only the
/// reference rows — the entities live on (§2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssembly {
    pub id: String,
    pub name: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub page_count: i64,
}

/// One reference row of an assembly, in presentation
/// order: the entity's identity and its current title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssemblyPage {
    pub page_id: String,
    pub title: String,
    pub position: i64,
}

/// An assembly with its ordered references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAssemblyDetail {
    pub assembly: ModuleAssembly,
    pub pages: Vec<ModuleAssemblyPage>,
}

fn read_assembly(conn: &Connection, assembly_id: &str) -> rusqlite::Result<Option<ModuleAssembly>> {
    conn.query_row(
        "SELECT a.id,a.name,a.created_ms,a.updated_ms,
                (SELECT COUNT(*) FROM module_assembly_pages p WHERE p.assembly_id=a.id)
         FROM module_assemblies a WHERE a.id=?1",
        params![assembly_id],
        |r| {
            Ok(ModuleAssembly {
                id: r.get(0)?,
                name: r.get(1)?,
                created_ms: r.get(2)?,
                updated_ms: r.get(3)?,
                page_count: r.get(4)?,
            })
        },
    )
    .optional()
}

/// Every assembly in the library, most recently touched
/// first.
pub fn list_assemblies(conn: &Connection) -> rusqlite::Result<Vec<ModuleAssembly>> {
    let mut stmt = conn.prepare(
        "SELECT a.id,a.name,a.created_ms,a.updated_ms,
                (SELECT COUNT(*) FROM module_assembly_pages p WHERE p.assembly_id=a.id)
         FROM module_assemblies a ORDER BY a.updated_ms DESC,a.id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ModuleAssembly {
            id: r.get(0)?,
            name: r.get(1)?,
            created_ms: r.get(2)?,
            updated_ms: r.get(3)?,
            page_count: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// One assembly with its references in saved order.
pub fn get_assembly(
    conn: &Connection,
    assembly_id: &str,
) -> rusqlite::Result<Option<ModuleAssemblyDetail>> {
    let Some(assembly) = read_assembly(conn, assembly_id)? else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT p.page_id,pg.title,p.position
         FROM module_assembly_pages p
         JOIN module_pages pg ON pg.id=p.page_id
         WHERE p.assembly_id=?1 ORDER BY p.position",
    )?;
    let rows = stmt.query_map(params![assembly_id], |r| {
        Ok(ModuleAssemblyPage {
            page_id: r.get(0)?,
            title: r.get(1)?,
            position: r.get(2)?,
        })
    })?;
    Ok(Some(ModuleAssemblyDetail {
        assembly,
        pages: rows.collect::<Result<_, _>>()?,
    }))
}

/// Create an assembly from page entities in the given
/// order. Every named page must exist — a dangling
/// reference is refused whole, never silently dropped —
/// and the same entity may stand more than once, exactly
/// as a language group may reference one entity twice
/// (§15.4). One transaction: the assembly and all its
/// reference rows land together or not at all.
pub fn create_assembly(
    conn: &mut Connection,
    name: &str,
    page_ids: &[String],
) -> rusqlite::Result<ModuleAssembly> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "assembly name is required".into(),
        ));
    }
    if page_ids.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "an assembly needs at least one page".into(),
        ));
    }
    let tx = conn.transaction()?;
    for page_id in page_ids {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
            params![page_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "page not found: {page_id}"
            )));
        }
    }
    let now = crate::auth::now_ms();
    let assembly = ModuleAssembly {
        id: crate::auth::new_id("asm"),
        name: name.to_string(),
        created_ms: now,
        updated_ms: now,
        page_count: page_ids.len() as i64,
    };
    tx.execute(
        "INSERT INTO module_assemblies(id,name,created_ms,updated_ms) VALUES(?1,?2,?3,?4)",
        params![assembly.id, assembly.name, assembly.created_ms, assembly.updated_ms],
    )?;
    for (position, page_id) in page_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO module_assembly_pages(id,assembly_id,page_id,position,created_ms)
             VALUES(?1,?2,?3,?4,?5)",
            params![
                crate::auth::new_id("asp"),
                assembly.id,
                page_id,
                position as i64,
                now
            ],
        )?;
    }
    tx.commit()?;
    Ok(assembly)
}

/// Rename an assembly; the references are untouched.
pub fn rename_assembly(
    conn: &Connection,
    assembly_id: &str,
    name: &str,
) -> rusqlite::Result<ModuleAssembly> {
    let name = name.trim();
    if name.is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "assembly name is required".into(),
        ));
    }
    let changed = conn.execute(
        "UPDATE module_assemblies SET name=?2,updated_ms=?3 WHERE id=?1",
        params![assembly_id, name, crate::auth::now_ms()],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    read_assembly(conn, assembly_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("assembly not found: {assembly_id}"))
    })
}

/// Rewrite an assembly's order. The given sequence must be
/// exactly the assembly's current references as a
/// multiset — a reorder moves references, it never adds or
/// drops them (membership changes are a new assembly or a
/// future edit surface, not a reorder).
pub fn reorder_assembly(
    conn: &mut Connection,
    assembly_id: &str,
    ordered_page_ids: &[String],
) -> rusqlite::Result<ModuleAssemblyDetail> {
    let tx = conn.transaction()?;
    let mut current: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT page_id FROM module_assembly_pages WHERE assembly_id=?1 ORDER BY position",
        )?;
        let rows = stmt.query_map(params![assembly_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    if current.is_empty() && read_assembly(&tx, assembly_id)?.is_none() {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    let mut given: Vec<String> = ordered_page_ids.to_vec();
    current.sort();
    given.sort();
    if current != given {
        return Err(rusqlite::Error::InvalidParameterName(
            "reorder must name exactly the assembly's current pages".into(),
        ));
    }
    let now = crate::auth::now_ms();
    tx.execute(
        "DELETE FROM module_assembly_pages WHERE assembly_id=?1",
        params![assembly_id],
    )?;
    for (position, page_id) in ordered_page_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO module_assembly_pages(id,assembly_id,page_id,position,created_ms)
             VALUES(?1,?2,?3,?4,?5)",
            params![
                crate::auth::new_id("asp"),
                assembly_id,
                page_id,
                position as i64,
                now
            ],
        )?;
    }
    tx.execute(
        "UPDATE module_assemblies SET updated_ms=?2 WHERE id=?1",
        params![assembly_id, now],
    )?;
    tx.commit()?;
    get_assembly(conn, assembly_id)?.ok_or_else(|| {
        rusqlite::Error::InvalidParameterName(format!("assembly not found: {assembly_id}"))
    })
}

/// Delete an assembly and its reference rows. The page
/// entities are never touched (§2.6): the rows go away by
/// cascade, the entities and every other reference to them
/// stand.
pub fn delete_assembly(conn: &Connection, assembly_id: &str) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "DELETE FROM module_assemblies WHERE id=?1",
        params![assembly_id],
    )?;
    if changed == 0 {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "assembly not found: {assembly_id}"
        )));
    }
    Ok(())
}

/// One end of an index lineage relation, as the 派生关系
/// tab presents it (line YQ, schema 18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexLineageEntry {
    /// The OTHER index's id: the source for `source`, the
    /// derived index for `derived` rows.
    pub index_id: String,
    /// The other index's CURRENT name when it still lives
    /// in this library, else the name recorded at
    /// derivation time.
    pub name: String,
    /// True when the other index still lives in this
    /// library (the tab may offer to open it).
    pub exists: bool,
    /// The derivation kind: "frozen" (the local
    /// 固定到演示 copy) or "template" (line YW's
    /// create-from-template copy).
    pub kind: String,
    pub created_ms: i64,
}

/// An index's lineage, both directions (line YQ).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleIndexLineage {
    /// The index this one was derived FROM, when a lineage
    /// row names one.
    pub source: Option<ModuleIndexLineageEntry>,
    /// The indexes derived FROM this one, oldest first.
    pub derived: Vec<ModuleIndexLineageEntry>,
}

/// Record that `index_id` was derived from
/// `source_index_id` (one row per derived index; a
/// re-derivation replaces the row). The source's name is
/// recorded verbatim so the provenance survives the
/// source's rename or deletion.
pub fn record_index_lineage(
    conn: &Connection,
    index_id: &str,
    source_index_id: &str,
    source_index_name: &str,
    kind: &str,
) -> rusqlite::Result<()> {
    ensure_index_active(conn, index_id)?;
    conn.execute(
        "INSERT INTO module_index_lineage(index_id,source_index_id,source_index_name,kind,created_ms)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(index_id) DO UPDATE SET
            source_index_id=excluded.source_index_id,
            source_index_name=excluded.source_index_name,
            kind=excluded.kind,
            created_ms=excluded.created_ms",
        params![
            index_id,
            source_index_id,
            source_index_name,
            kind,
            crate::auth::now_ms()
        ],
    )?;
    Ok(())
}

/// Read an index's lineage in both directions, resolving
/// the other end's current name against the live index
/// table when it is still there.
pub fn index_lineage(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<ModuleIndexLineage> {
    let source = conn
        .query_row(
            "SELECT source_index_id,source_index_name,kind,created_ms
             FROM module_index_lineage WHERE index_id=?1",
            params![index_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?
        .map(|(source_id, recorded_name, kind, created_ms)| {
            let live = get_index(conn, &source_id)?;
            Ok::<_, rusqlite::Error>(ModuleIndexLineageEntry {
                name: live
                    .as_ref()
                    .map(|i| i.name.clone())
                    .unwrap_or(recorded_name),
                exists: live.is_some(),
                index_id: source_id,
                kind,
                created_ms,
            })
        })
        .transpose()?;
    let mut stmt = conn.prepare(
        "SELECT index_id,source_index_name,kind,created_ms
         FROM module_index_lineage WHERE source_index_id=?1
         ORDER BY created_ms ASC,index_id ASC",
    )?;
    let rows = stmt.query_map(params![index_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut derived = Vec::new();
    for row in rows {
        let (child_id, _recorded_name, kind, created_ms) = row?;
        let live = get_index(conn, &child_id)?;
        derived.push(ModuleIndexLineageEntry {
            name: live
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_default(),
            exists: live.is_some(),
            index_id: child_id,
            kind,
            created_ms,
        });
    }
    Ok(ModuleIndexLineage { source, derived })
}

/// One hit of the canonical search (line VL, VG item 23):
/// a module, an index, or a page entity of the canonical
/// model, as a first-class search result. The legacy store
/// search (`Store::search` over old units) is a different
/// funnel for a different model and is not consulted here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSearchHit {
    /// "module" / "index" / "page".
    pub kind: String,
    /// The hit object's own stable id (module / index /
    /// page entity).
    pub id: String,
    /// Display title: the module's name, the index's name,
    /// or the page entity's title.
    pub title: String,
    /// The secondary line: the module's description, the
    /// index's note, or — for a page — the owning module's
    /// name plus the descriptor of the version the chosen
    /// reference stands in ("{module} · v{number}" /
    /// "{module} · 草稿").
    pub detail: String,
    /// Page hits only: the module the chosen live
    /// reference's version belongs to (the drill target).
    /// Empty for module and index hits.
    pub module_id: String,
    /// Page hits only: the version the chosen reference
    /// stands in. Empty otherwise.
    pub version_id: String,
    /// Page hits only: the chosen live reference's own id
    /// (the clipboard / delete identity of the hit page —
    /// tail line B: a page hit copies and deletes as that
    /// reference, never as the bare entity). Empty otherwise.
    pub reference_id: String,
    /// The language the hit presents in: for a module, the
    /// language its cover version was resolved in; for a
    /// page, the language of the group the chosen
    /// reference stands in. Empty when nothing resolves.
    pub language: String,
    /// The version whose first page paints the hit card's
    /// cover: for a module, its follow-latest resolution
    /// for the requested language, or — with no formal
    /// resolution — its newest draft's resolution (the
    /// #30 wall's cover rule, lines A2/UH); for a page,
    /// the version the chosen reference stands in. Index
    /// hits carry none: an index cover is its first
    /// entry's resolution, which the #20 wall's own
    /// snapshot chain computes; the search does not
    /// re-derive it. Empty when nothing resolves.
    pub cover_version_id: String,
}

/// Case-insensitive substring test with the canonical
/// search's exact caliber — `text.to_lowercase()` contains
/// the already-trimmed, already-lowercased `needle` — but
/// without allocating a lowercased copy of every candidate
/// text (perf line P5): a verbatim hit and the pure-ASCII
/// case both answer allocation-free, and only a non-ASCII
/// text that misses verbatim pays the original
/// `to_lowercase` allocation. The result is identical to
/// the allocating form for every input: a verbatim
/// occurrence survives lowercasing (lowercase output is a
/// fixed point of `to_lowercase`), ASCII case folding is
/// exactly `eq_ignore_ascii_case`, and the fallback IS the
/// original expression. SQL `LIKE`/`lower()` are NOT a
/// substitute here — SQLite folds ASCII only, so pushing
/// this test into SQL would silently drop non-ASCII case
/// matches (e.g. query "ä" against a name carrying "Ä")
/// and change the result set.
pub fn search_text_contains(text: &str, needle: &str) -> bool {
    if needle.is_empty() || text.contains(needle) {
        return true;
    }
    if text.is_ascii() && needle.is_ascii() {
        if needle.len() > text.len() {
            return false;
        }
        return text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()));
    }
    text.to_lowercase().contains(needle)
}

/// The canonical search (line VL): modules and indexes
/// match on name (and description / note) by
/// case-insensitive substring, page entities match on the
/// text the canonical model persists for them — title,
/// description and speaker notes (`module_page_contents.
/// notes_text`). Full slide-body text is NOT persisted
/// for canonical pages (only its fingerprints are), so
/// body text is not searchable here; that is a named
/// gap, not a silent one (line VL report).
///
/// A page hit stands on ONE of the entity's live
/// references — a formal version's reference preferred,
/// then the newest version's — because a hit must have
/// somewhere to drill to: entities with no live reference
/// (in an active, unconsumed, untrashed version) do not
/// surface. `requested_language` / `base_languages` only
/// resolve module covers (the follow-latest rule); they
/// never filter hits. Each kind is capped at 50 hits.
///
/// Perf line P5 (search response): the search runs
/// synchronously on the client's UI thread (the local
/// dispatch seat), so its cost is frame time. The match
/// caliber, the hit order and the caps are unchanged;
/// what changed is only how the same answer is computed:
/// lean streamed scans instead of whole-list loads, the
/// allocation-free `search_text_contains` instead of a
/// lowercased copy per candidate, module covers resolved
/// for all hits from two batch queries instead of the
/// per-hit query fan-out (`latest_active_formal_version_
/// for_language` prepares 2 + candidates×versions
/// statements per module), and page anchors resolved one
/// chunk of candidate pages per query instead of one
/// prepared statement per candidate page. One log line
/// per search (hit counts + elapsed, never the query
/// text) so a real-device run can verify the cost.
pub fn search_module_model(
    conn: &Connection,
    query: &str,
    requested_language: &str,
    base_languages: &[String],
) -> rusqlite::Result<Vec<ModuleSearchHit>> {
    let started = std::time::Instant::now();
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let mut hits: Vec<ModuleSearchHit> = Vec::new();

    // Modules: the `list_modules` caliber (recycle-bin
    // modules are gone, creation order) read lean and
    // streamed — only the columns the search consumes,
    // and the scan stops once the 50-hit cap is full
    // instead of materializing the whole wall list first.
    struct MatchedModule {
        id: String,
        name: String,
        description: String,
        pinned_in_use_version_id: Option<String>,
    }
    let mut matched_modules: Vec<MatchedModule> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id,name,description,pinned_in_use_version_id FROM modules
             WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=modules.id)
             ORDER BY created_ms,id",
        )?;
        let mut rows = stmt.query([])?;
        while matched_modules.len() < 50 {
            let Some(row) = rows.next()? else { break };
            let name: String = row.get(1)?;
            let description: String = row.get(2)?;
            if !search_text_contains(&name, &needle)
                && !search_text_contains(&description, &needle)
            {
                continue;
            }
            matched_modules.push(MatchedModule {
                id: row.get(0)?,
                name,
                description,
                pinned_in_use_version_id: row.get(3)?,
            });
        }
    }
    let module_hit_count = matched_modules.len();

    // Module covers for every hit from two batch queries:
    // every active version (formal and draft, unconsumed,
    // untrashed — the `list_versions` / `active_formal_
    // versions` set) of the matched modules, and every
    // language group those versions carry (the
    // `list_languages` / `version_carries_language` set,
    // in `list_languages` order per version). The
    // resolution below then replays
    // `latest_active_formal_version_for_language` plus the
    // draft-cover fallback in memory, rule for rule: the
    // candidate walk (requested, then base order), the
    // in-use pin standing in front of it (a pin carrying
    // no candidate language reports its own first
    // language; a pin carrying no language at all falls
    // through to the walk), the greatest number inside
    // each language, and — with no formal resolution —
    // the newest draft resolved by `resolve_language`'s
    // candidate order.
    let mut covers: Vec<(String, String)> = Vec::with_capacity(matched_modules.len());
    if !matched_modules.is_empty() {
        let placeholders = matched_modules
            .iter()
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(",");
        let mut versions_by_module: std::collections::HashMap<String, Vec<ModuleVersion>> =
            std::collections::HashMap::new();
        let mut version_ids: Vec<String> = Vec::new();
        {
            let mut stmt = conn.prepare(&format!(
                "SELECT v.id,v.module_id,v.kind,v.number,v.created_ms,v.position
                 FROM module_versions v
                 WHERE v.module_id IN ({placeholders})
                   AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c
                                   WHERE c.version_id=v.id)
                   AND NOT EXISTS (SELECT 1 FROM module_version_trash t
                                   WHERE t.version_id=v.id)"
            ))?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(matched_modules.iter().map(|m| m.id.as_str())),
                |r| {
                    let kind: String = r.get(2)?;
                    Ok(ModuleVersion {
                        id: r.get(0)?,
                        module_id: r.get(1)?,
                        kind: if kind == "draft" {
                            VersionKind::Draft
                        } else {
                            VersionKind::Formal
                        },
                        number: r.get(3)?,
                        name: String::new(),
                        created_ms: r.get(4)?,
                        position: r.get(5)?,
                        trashed_ms: None,
                    })
                },
            )?;
            for row in rows {
                let version = row?;
                version_ids.push(version.id.clone());
                versions_by_module
                    .entry(version.module_id.clone())
                    .or_default()
                    .push(version);
            }
        }
        let mut languages_by_version: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if !version_ids.is_empty() {
            // Chunked so a library with very many versions
            // per module stays under SQLite's bound-variable
            // limit; the per-version language order is the
            // `list_languages` order (ORDER BY language)
            // either way.
            for chunk in version_ids.chunks(400) {
                let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let mut stmt = conn.prepare(&format!(
                    "SELECT l.version_id,l.language
                     FROM module_language_contents l
                     JOIN module_page_groups g ON g.language_content_id=l.id
                     WHERE l.version_id IN ({placeholders})
                     ORDER BY l.language"
                ))?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter().map(|id| id.as_str())), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (version_id, language) = row?;
                    languages_by_version
                        .entry(version_id)
                        .or_default()
                        .push(language);
                }
            }
        }
        let carries = |version_id: &str, language: &str| {
            languages_by_version
                .get(version_id)
                .is_some_and(|languages| languages.iter().any(|l| l == language))
        };
        // The follow-latest candidate walk, exactly as
        // `latest_active_formal_version_for_language`
        // builds it.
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
        for module in &matched_modules {
            let versions: &[ModuleVersion] = versions_by_module
                .get(&module.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let formals: Vec<ModuleVersion> = versions
                .iter()
                .filter(|v| v.kind == VersionKind::Formal)
                .cloned()
                .collect();
            let mut resolution: Option<(String, String)> = None;
            if !candidates.is_empty() && !formals.is_empty() {
                if let Some(pinned) = module
                    .pinned_in_use_version_id
                    .as_ref()
                    .and_then(|pin| formals.iter().find(|v| &v.id == pin))
                {
                    for candidate in &candidates {
                        if carries(&pinned.id, candidate) {
                            resolution = Some((pinned.id.clone(), candidate.clone()));
                            break;
                        }
                    }
                    if resolution.is_none() {
                        if let Some(first) = languages_by_version
                            .get(&pinned.id)
                            .and_then(|languages| languages.first())
                        {
                            resolution = Some((pinned.id.clone(), first.clone()));
                        }
                    }
                }
                if resolution.is_none() {
                    for candidate in &candidates {
                        let carriers: Vec<ModuleVersion> = formals
                            .iter()
                            .filter(|v| carries(&v.id, candidate))
                            .cloned()
                            .collect();
                        if let Some(version) = greatest_numbered_version(&carriers) {
                            resolution = Some((version.id, candidate.clone()));
                            break;
                        }
                    }
                }
            }
            let cover = match resolution {
                Some(resolved) => resolved,
                None => {
                    // Draft-cover rule (line UH): the newest
                    // draft lends the card its cover when it
                    // resolves in a language
                    // (`resolve_language`'s order: requested,
                    // then the base order skipping empties
                    // and the requested code itself).
                    let newest_draft = versions
                        .iter()
                        .filter(|v| v.kind == VersionKind::Draft)
                        .max_by(|a, b| {
                            (a.created_ms, a.position, a.id.as_str()).cmp(&(
                                b.created_ms,
                                b.position,
                                b.id.as_str(),
                            ))
                        });
                    let mut draft_cover = (String::new(), String::new());
                    if let Some(draft) = newest_draft {
                        let languages: &[String] = languages_by_version
                            .get(&draft.id)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        let mut resolved_language: Option<&String> =
                            languages.iter().find(|l| *l == &requested);
                        if resolved_language.is_none() {
                            for base in base_languages {
                                let code = base.trim().to_ascii_lowercase();
                                if code.is_empty() || code == requested {
                                    continue;
                                }
                                if let Some(found) =
                                    languages.iter().find(|l| *l == &code)
                                {
                                    resolved_language = Some(found);
                                    break;
                                }
                            }
                        }
                        if let Some(language) = resolved_language {
                            draft_cover = (draft.id.clone(), language.clone());
                        }
                    }
                    draft_cover
                }
            };
            covers.push(cover);
        }
    }
    for (module, (cover_version_id, language)) in matched_modules.into_iter().zip(covers) {
        hits.push(ModuleSearchHit {
            kind: "module".to_string(),
            id: module.id,
            title: module.name,
            detail: module.description,
            module_id: String::new(),
            version_id: String::new(),
            reference_id: String::new(),
            language,
            cover_version_id,
        });
    }

    // Indexes: the `list_indexes` order (newest first),
    // read lean and streamed to the same 50-hit cap.
    let mut index_hits = 0;
    {
        let mut stmt = conn.prepare(
            "SELECT id,name,note FROM module_indexes
             WHERE NOT EXISTS (SELECT 1 FROM module_index_trash t WHERE t.index_id=module_indexes.id)
             ORDER BY created_ms DESC,id",
        )?;
        let mut rows = stmt.query([])?;
        while index_hits < 50 {
            let Some(row) = rows.next()? else { break };
            let name: String = row.get(1)?;
            let note: String = row.get(2)?;
            if !search_text_contains(&name, &needle)
                && !search_text_contains(&note, &needle)
            {
                continue;
            }
            index_hits += 1;
            hits.push(ModuleSearchHit {
                kind: "index".to_string(),
                id: row.get(0)?,
                title: name,
                detail: note,
                module_id: String::new(),
                version_id: String::new(),
                reference_id: String::new(),
                language: String::new(),
                cover_version_id: String::new(),
            });
        }
    }

    // Page entities: SQL LIKE over the persisted text
    // (the legacy search's escaping discipline), then one
    // live reference per entity as the drill anchor. The
    // candidate pages stream in the standing order and
    // their anchors resolve a chunk at a time (one query
    // per chunk, the per-page anchor rule — formal first,
    // then newest version, then reference position —
    // ranked inside the query), stopping as soon as the
    // 50-hit cap fills: matching pages past the cap are
    // never materialized, and orphan entities (no live
    // reference) are skipped in the same order as before.
    let escaped = needle
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let like = format!("%{escaped}%");
    let mut page_hits = 0;
    {
        let mut stmt = conn.prepare(
            "SELECT p.id, p.title FROM module_pages p
             LEFT JOIN module_page_contents c ON c.page_id = p.id
             WHERE p.title LIKE ?1 ESCAPE '\\'
                OR p.description LIKE ?1 ESCAPE '\\'
                OR COALESCE(c.notes_text, '') LIKE ?1 ESCAPE '\\'
             ORDER BY p.created_ms DESC, p.id",
        )?;
        let mut rows = stmt.query(params![like])?;
        'pages: loop {
            if page_hits >= 50 {
                break;
            }
            // One chunk of candidate pages in standing
            // order; a chunk may over-read past the cap by
            // at most its own size, never the whole match
            // set.
            let mut chunk: Vec<(String, String)> = Vec::new();
            while chunk.len() < 64 {
                let Some(row) = rows.next()? else { break };
                chunk.push((row.get(0)?, row.get(1)?));
            }
            if chunk.is_empty() {
                break;
            }
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            // (module_id, module_name, version_id, kind,
            // number, language, reference_id) per page id.
            let mut anchors: std::collections::HashMap<
                String,
                (String, String, String, String, Option<String>, String, String),
            > = std::collections::HashMap::new();
            {
                let mut anchor_stmt = conn.prepare(&format!(
                    "SELECT page_id,module_id,module_name,version_id,kind,number,language,reference_id
                     FROM (
                         SELECT r.page_id AS page_id, m.id AS module_id,
                                m.name AS module_name, v.id AS version_id,
                                v.kind AS kind, v.number AS number,
                                lc.language AS language, r.id AS reference_id,
                                ROW_NUMBER() OVER (
                                    PARTITION BY r.page_id
                                    ORDER BY (v.kind = 'formal') DESC,
                                             v.created_ms DESC, r.position ASC
                                ) AS rn
                         FROM module_page_references r
                         JOIN module_page_groups g ON g.id = r.group_id
                         JOIN module_language_contents lc ON lc.id = g.language_content_id
                         JOIN module_versions v ON v.id = lc.version_id
                         JOIN modules m ON m.id = v.module_id
                         WHERE r.page_id IN ({placeholders})
                           AND NOT EXISTS (SELECT 1 FROM module_version_consumptions c
                                           WHERE c.version_id = v.id)
                           AND NOT EXISTS (SELECT 1 FROM module_version_trash t
                                           WHERE t.version_id = v.id)
                     ) WHERE rn = 1"
                ))?;
                let anchor_rows = anchor_stmt.query_map(
                    rusqlite::params_from_iter(chunk.iter().map(|(page_id, _)| page_id.as_str())),
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                        ))
                    },
                )?;
                for anchor_row in anchor_rows {
                    let (page_id, module_id, module_name, version_id, kind, number, language, reference_id) =
                        anchor_row?;
                    anchors.insert(
                        page_id,
                        (module_id, module_name, version_id, kind, number, language, reference_id),
                    );
                }
            }
            for (page_id, title) in chunk {
                if page_hits >= 50 {
                    break 'pages;
                }
                let Some((module_id, module_name, version_id, kind, number, language, reference_id)) =
                    anchors.remove(&page_id)
                else {
                    continue;
                };
                let version_label = match kind.as_str() {
                    "formal" => format!("v{}", number.unwrap_or_default()),
                    _ => "草稿".to_string(),
                };
                page_hits += 1;
                hits.push(ModuleSearchHit {
                    kind: "page".to_string(),
                    id: page_id,
                    title,
                    detail: format!("{module_name} · {version_label}"),
                    module_id,
                    version_id: version_id.clone(),
                    reference_id,
                    language,
                    cover_version_id: version_id,
                });
            }
        }
    }

    eprintln!(
        "[qimu] module-search hits={} module={} index={} page={} elapsed_ms={:.1}",
        hits.len(),
        module_hit_count,
        index_hits,
        page_hits,
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(hits)
}

/// Duplicate an index's structure (line S3, user ruling
/// 2026-12-15: 索引复制＝结构副本落缝）: a fresh index
/// identity carrying the source's note and EVERY branch's
/// head entry sequence verbatim — same modules, versions,
/// languages and policies, references only, nothing the
/// entries name is copied. Entry IDs are re-minted by the
/// commit's own parent-head rule (the copy's heads start
/// empty, so no incoming ID is honoured). The pin board,
/// export ledger and lineage do not travel: the copy is a
/// working index, unpublished, with no history of its own
/// beyond the duplicate commits. Files under `folder_id`
/// (None = the source's own folder), named with the standing
/// 副本 suffix, seat unseated — the caller reseats it at
/// the paste seam. One transaction: a head whose entries can
/// no longer commit (a fixed target since consumed or
/// trashed) fails the whole duplicate and leaves nothing.
pub fn duplicate_index(
    conn: &mut Connection,
    source_index_id: &str,
    folder_id: Option<&str>,
    author: &str,
) -> rusqlite::Result<ModuleIndex> {
    let tx = conn.transaction()?;
    let source = get_index(&tx, source_index_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let branches = list_index_branches(&tx, source_index_id)?;
    let mut heads: Vec<(String, Vec<ModuleIndexEntry>)> = Vec::new();
    for (branch, head) in &branches {
        let entries = match head {
            Some(commit_id) => read_index_entries(&tx, commit_id)?,
            None => Vec::new(),
        };
        heads.push((branch.clone(), entries));
    }
    let copy = ModuleIndex {
        id: crate::auth::new_id("idx"),
        name: format!("{} 副本", source.name),
        group_id: source.group_id.clone(),
        folder_id: folder_id
            .map(|f| f.trim().to_string())
            .unwrap_or_else(|| source.folder_id.clone()),
        note: source.note.clone(),
        created_ms: crate::auth::now_ms(),
        seat: 0,
    };
    tx.execute(
        "INSERT INTO module_indexes(id,name,group_id,folder_id,note,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![copy.id, copy.name, copy.group_id, copy.folder_id, copy.note, copy.created_ms],
    )?;
    // main always exists on the copy, even if the source
    // somehow lost it; every other source branch follows.
    let mut branch_names: Vec<String> = vec!["main".to_string()];
    for (branch, _) in &heads {
        if branch != "main" {
            branch_names.push(branch.clone());
        }
    }
    for branch in &branch_names {
        tx.execute(
            "INSERT INTO module_index_branches(index_id,name,head_commit_id,created_ms) VALUES(?1,?2,NULL,?3)",
            params![copy.id, branch, copy.created_ms],
        )?;
    }
    for (branch, entries) in &heads {
        if !entries.is_empty() {
            commit_index_entries_tx(&tx, &copy.id, branch, author, "复制索引", entries)?;
        }
    }
    let index = get_index(&tx, &copy.id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(index)
}
